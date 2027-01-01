//! 压缩（`/compact`，[`Core::compact`]）整条路的测试（`session_tests.rs` 的一个子模块）。清单怎么写在 `list_tests.rs`，请求怎么排在 `body_tests.rs`。
use super::jobs::bg;
use super::undo::{body, busy_model};
use super::*;

impl Rig {
    /// 压一次，跑到写好。有没有可压的。
    pub fn compact(&mut self, s: SessionId) -> bool {
        let did = self.core.compact(s, "", &mut self.lp);
        self.spin(|core, _| !counting(core, s));
        disk::wait();
        did
    }

    fn clear(&mut self, s: SessionId) -> Result<(), &'static str> {
        let before = self.log_lines(s).len();
        let did = self.core.clear(s, &mut self.lp);
        disk::wait();
        assert!(!self.core.busy(s) && !counting(&self.core, s), "当场就好");
        assert_eq!(self.log_lines(s).len(), before + did.is_ok() as usize, "只多一行");
        did
    }

    pub fn row(&self, s: SessionId) -> String {
        self.log_lines(s).into_iter().rfind(|l| l.starts_with(r#"{"k":"compact""#)).unwrap()
    }
}

/// 正在数清单，或者正在写那一行；`/compact` 的从头到尾都算。
fn counting(core: &Core, s: SessionId) -> bool {
    let s = &core.sessions[s.0 as usize];
    matches!(s.st, St::Fold(_) | St::Copy(_)) || s.hand.is_some()
}

/// 最近的一条也不留。
pub fn keep_nothing() {
    opt::TAIL_TOKENS.set(0);
}

/// 后一次请求的消息从头起和前一次的一样，只在末尾接着写：前缀缓存都还在。工具都关了的没有 `tools` 那一格。
pub fn cached(before: &str, after: &str) {
    let head = before.split_once("],\"tools\":").or_else(|| before.split_once("],\"stream\":")).unwrap().0;
    assert!(after.starts_with(head), "{before}\n\n{after}");
}

pub fn first(body: &str) -> String {
    field(body, &["messages", "0", "content"])
}

#[test]
fn finished_turns_become_a_checkpoint_and_the_session_goes_on() {
    let fake = busy_model();
    let mut r = rig("c-basic", &fake, false);
    keep_nothing();
    let s = r.new_session();
    r.talk(s, "第一句，结尾是中文");
    r.talk(s, "第二句😀");
    let facts = field(&r.log_lines(s)[0], &["context"]);
    r.seen.clear();
    assert!(r.core.compact(s, "", &mut r.lp) && !r.core.busy(s));
    assert!(!r.core.compact(s, "", &mut r.lp), "正在数，不再来一遍");
    r.spin(|core, _| !counting(core, s));
    // 写下的一行：换掉了几行、那时带过的事实、压以前和以后占多少。
    let lines = r.log_lines(s);
    assert_eq!((lines.len(), kinds(&lines)[10].as_str()), (11, "compact"));
    let row = &lines[10];
    let get = |k: &str| field(row, &[k]);
    assert_eq!([get("upto"), get("trigger"), get("list"), get("context"), get("summary"), get("early"), get("before")], ["10", "manual", "1", &facts, "", "0", "55"].map(String::from));
    let (after, at): (u64, u64) = (get("after").parse().unwrap(), get("at").parse().unwrap());
    assert!((1..55).contains(&after) && fmt::now_ms() - at < 60_000, "{row}");
    assert!(row.starts_with(r#"{"k":"compact","upto":10,"#) && json::valid(row));
    assert_eq!(r.seen, [format!("0 compacted 11 55 {after}")]);
    r.same_reopened(s);
    // 接着说：换掉的几轮只剩清单，环境事实接在它后面，没变的不再带一遍。
    let asked = fake.bodies().len();
    assert_eq!(asked, 4, "压缩不发请求");
    r.talk(s, "第三句，结尾是中文");
    let bodies = fake.bodies();
    let said = first(&bodies[4]);
    let list = "<history>\n#1 user\n第一句，结尾是中文\n#2-4 跑一下😀\n#4 assistant\n做完了😀\n#6 user\n第二句😀\n#7-9 跑一下😀\n#9 assistant\n做完了😀\n</history>\nLines 1-10 of ";
    assert!(said.starts_with("<conversation-checkpoint>\n") && said.contains(list), "{said}");
    assert!(said.ends_with(&format!("</conversation-checkpoint>\n{facts}第三句，结尾是中文")), "{said}");
    assert!(json::get(&bodies[4], &["messages", "1"]).is_none() && !said.contains("好\\n"));
    // 往后几次请求从头起都一样，重开以后也是。
    r.talk(s, "第四句");
    let s = r.reopen(s);
    r.talk(s, "重开以后😀");
    let bodies = fake.bodies();
    assert_eq!(bodies.len(), 10);
    bodies[4..].windows(2).for_each(|w| cached(&w[0], &w[1]));
    // 再压一次：上一次的清单接着往下写，从头一行起还是原来的字。
    assert!(r.compact(s));
    assert_eq!((field(&r.row(s), &["upto"]), field(&r.row(s), &["list"])), ("26".into(), "1".into()));
    let again = first(&body(r.core.log(s)));
    assert!(again.starts_with(said.split_once("</history>").unwrap().0) && again.contains("#22 user\n重开以后😀\n"), "{again}");
    assert!(!r.compact(s), "刚压过，没有新说完的");
}

/// 不留在硬盘上的会话：检查点里写的是日志在内存里的位置，照着读得回来。
#[test]
fn a_checkpoint_says_where_a_log_kept_in_memory_is() {
    let fake = busy_model();
    let mut r = rig("c-memory", &fake, false);
    keep_nothing();
    r.core.choose(None, None, true);
    let s = r.new_session();
    r.talk(s, "第一句，结尾是中文");
    assert!(r.compact(s));
    r.talk(s, "第二句😀");
    let said = first(&fake.bodies()[2]);
    let (_, rest) = said.split_once("</history>\nLines 1-5 of \"").unwrap();
    let (path, rest) = rest.split_once("\" were compacted. The numbers above are its lines. ").unwrap();
    assert!(path.starts_with(&format!("/proc/{}/fd/", std::process::id())), "{said}");
    disk::wait();
    let how = if fsx::sealed(path) { "; only `view` can open that file, shell commands cannot.\nCarry on " } else { ", for example with sed -n 2,4p.\nCarry on " };
    assert!(rest.contains(how), "{said}");
    let log = kept(path);
    assert_eq!(log.lines().collect::<Vec<_>>(), r.log_lines(s));
}

#[test]
fn only_turns_that_were_finished_go_and_the_latest_words_stay() {
    let fake = serve(|req, _| {
        let (role, said) = last_message(&body_of(req));
        match said.lines().last() {
            _ if role == "tool" => Canned::whole(text_reply("做完了😀")),
            Some("停住") => stalled(&[HALF_TEXT]),
            _ => Canned::whole(call_reply(&[("c1", "shell", &shell_args("echo 好", ""))])),
        }
    });
    let mut r = rig("c-some", &fake, false);
    keep_nothing();
    let s = r.new_session();
    assert!(!r.compact(s), "空会话");
    r.core.prompt(s, "停住", &mut r.lp);
    r.spin(|_, seen| seen.iter().any(|l| l.contains(" text ")));
    assert!(!r.compact(s), "正忙着");
    r.core.cancel(s, &mut r.lp);
    r.settle(s);
    assert!(!r.compact(s), "只有打断了的一轮");
    r.talk(s, "说完的，结尾是中文");
    r.core.prompt(s, "停住", &mut r.lp);
    r.spin(|_, seen| seen.iter().filter(|l| l.contains(" text ")).count() == 3);
    r.core.cancel(s, &mut r.lp);
    r.settle(s);
    // 打断的一轮在说完的以前，跟着换掉；在它以后的原样留着。
    assert!(r.compact(s));
    assert_eq!(field(&r.row(s), &["upto"]), "8");
    let all = body(r.core.log(s));
    assert!(first(&all).contains("#1 user\n停住\n#2 assistant\n说到一半😀\n#4 user\n说完的，结尾是中文\n"), "{all}");
    assert!(first(&all).ends_with("停住") && field(&all, &["messages", "1", "content"]) == "说到一半😀");

    // 最近的几条留着多少跟着配置走：一条回答和它的结果不拆开，窗口小的只留窗口的五分之一。
    let s = r.new_session();
    ["一", "二", "三，结尾是中文"].iter().for_each(|t| r.talk(s, t));
    let e: Vec<u64> = r.core.log(s).entries().iter().map(|e| e.enc as u64).collect();
    let tail = |from: usize| e[from..].iter().sum::<u64>().div_ceil(4) as u32;
    for (tokens, context, upto) in [(tail(13), 0, 13), (tail(12), 0, 13), (tail(11), 0, 11), (tail(11) - 1, 0, 13), (tail(11), 5 * tail(11) - 1, 13), (tail(11), 5 * tail(11), 11)] {
        opt::TAIL_TOKENS.set(tokens);
        opt::CONTEXT.set(context);
        r.core.conf.route_mut().window = 1;
        if context > 0 {
            assert!(r.compact(s));
            assert_eq!(field(&r.row(s), &["upto"]), upto.to_string(), "人写的盖过资料里的");
            r.undo(s);
        }
        // 没有写的照模型的资料。
        opt::CONTEXT.set(0);
        r.core.conf.route_mut().window = context;
        assert!(r.compact(s));
        assert_eq!(field(&r.row(s), &["upto"]), upto.to_string(), "{tokens} {context}");
        let all = body(r.core.log(s));
        assert_eq!(all.contains(r#""role":"tool""#), upto == 11, "{all}");
        assert_eq!(r.undo(s).as_deref(), Some(""), "撤的是压缩");
    }
    opt::TAIL_TOKENS.set(tail(0));
    r.core.conf.route_mut().window = 0;
    assert!(!r.compact(s), "都留得下");
    // 没有新的回答就再压一次（留得更少了）：压以前占多少，是上一次压完估的那个数。
    let mut after = "55".to_string();
    for (from, upto) in [(11, 11), (15, 15)] {
        opt::TAIL_TOKENS.set(if from == 11 { tail(11) } else { 0 });
        assert!(r.compact(s));
        let row = r.row(s);
        assert_eq!((field(&row, &["upto"]), field(&row, &["before"])), (upto.to_string(), after));
        after = field(&row, &["after"]);
    }
}

/// 撤到了一轮的中间再压缩：重开以后那一轮不算「没走完」，不补结束的记录。
#[test]
fn a_turn_undone_half_way_and_compacted_is_not_taken_for_a_dead_one() {
    let fake = serve(|req, _| match last_message(&body_of(req)) {
        (role, _) if role == "tool" => stalled(&[HALF_TEXT]),
        (_, said) if said.ends_with("插一句") => Canned::whole(text_reply("好")),
        _ => Canned::whole(call_reply(&[("c1", "shell", &shell_args("echo 好", ""))])),
    });
    let mut r = rig("c-half", &fake, false);
    keep_nothing();
    let log = format!("{{\"k\":\"user\",\"text\":\"早先\"}}\n{{\"k\":\"assistant\",\"reasoning\":\"{}\",\"text\":\"答\"}}\n{{\"k\":\"end\",\"reason\":\"completed\"}}\n", "想".repeat(1000));
    let s = r.open_with(log.as_bytes());
    r.spin(|core, _| !core.loading(s));
    r.core.prompt(s, "跑一下", &mut r.lp);
    r.pump(|seen| seen.iter().any(|l| l.contains(" text ")));
    r.core.prompt(s, "插一句", &mut r.lp);
    r.settle(s);
    assert_eq!(r.undo(s).as_deref(), Some("插一句"));
    assert!(r.compact(s));
    assert_eq!(kinds(&r.log_lines(s))[3..], ["user", "assistant", "tool", "assistant", "user", "assistant", "end", "withdraw", "compact"]);
    r.same_reopened(s);
    let s = r.reopen(s);
    assert_eq!(r.log_lines(s).len(), 12);
}

/// 换了模型、改了日志：检查点后面带的是换掉的那几行最后说过的环境，后来的变化还在留着的那一句里；日志在外面改过，检查点跟着重数。
#[test]
fn the_facts_and_the_length_go_with_what_was_replaced() {
    let fake = busy_model();
    let mut r = rig("c-facts", &fake, false);
    let s = r.new_session();
    r.talk(s, "第一句，结尾是中文");
    r.core.conf.route_mut().model = "供应商/新的".into();
    r.talk(s, "第二句😀");
    let tail: u64 = r.core.log(s).entries()[5..].iter().map(|e| e.enc as u64).sum();
    opt::TAIL_TOKENS.set(tail.div_ceil(4) as u32);
    opt::CONTEXT.set(0);
    assert!(r.compact(s));
    let context = field(&r.row(s), &["context"]);
    assert!(context.contains("name=\"模型\"") && !context.contains("新的") && context.lines().count() == 8 && context.ends_with(" --help`.\n"), "{context}");
    let said = first(&body(r.core.log(s)));
    assert!(said.ends_with(&format!("</conversation-checkpoint>\n{context}<model provider=\"供应商\" name=\"新的\" effort=\"high\"/>\n第二句😀")), "{said}");
    // 接着说，环境没有变，不再带一遍。
    r.talk(s, "第三句");
    let last = r.log_lines(s).into_iter().rfind(|l| l.contains("第三句")).unwrap();
    assert_eq!(field(&last, &["context"]), "<none>");
    let path = r.log_path(s);
    disk::wait();
    let old = std::fs::read_to_string(&path).unwrap();
    std::fs::write(&path, old.replacen("第一句", "在外面改过、长了很多的一句", 1)).unwrap();
    r.talk(s, "第四句");
    let sent = fake.bodies().pop().unwrap();
    assert!(first(&sent).contains("#1 user\n在外面改过、长了很多的一句，结尾是中文\n#2-4 跑一下😀\n") && first(&sent).contains("done.\n</conversation-checkpoint>\nThe local machine"), "{sent}");
    assert!(first(&sent).contains("name=\"新的\""), "{sent}");
}

/// `/undo` 先撤压缩，请求和没压过时一个字节都不差；再撤才是话。`/redo` 连压缩一起撤。
#[test]
fn undo_takes_the_compaction_back_first() {
    let fake = busy_model();
    let mut r = rig("c-undo", &fake, false);
    keep_nothing();
    let s = r.new_session();
    r.talk(s, "第一句，结尾是中文");
    r.talk(s, "第二句😀");
    let before = body(r.core.log(s));
    assert!(r.compact(s));
    assert_ne!(body(r.core.log(s)), before);
    assert_eq!(r.undo(s).as_deref(), Some(""));
    assert_eq!(body(r.core.log(s)), before);
    assert!(r.core.redo(s, &mut r.lp), "撤掉的是压缩，还能重做");
    r.settle(s);
    // 重做的前一轮照旧，压缩过也不在它前面。
    assert!(r.compact(s));
    r.redo(s);
    let bodies = fake.bodies();
    assert_eq!((bodies[2].clone(), bodies[4].clone()), (bodies[6].clone(), bodies[2].clone()));
    // 撤到压缩以前去：检查点跟着没了。
    assert!(r.compact(s));
    r.talk(s, "压缩以后说的");
    assert_eq!(r.undo(s).as_deref(), Some("压缩以后说的"));
    assert_eq!(r.undo(s).as_deref(), Some(""));
    assert_eq!(r.undo(s).as_deref(), Some("第二句😀"));
    assert_eq!(r.undo(s).as_deref(), Some("第一句，结尾是中文"));
    assert!(r.undo(s).is_none());
    // 事实也回到没说过话的时候。
    r.talk(s, "重新说");
    assert!(first(&fake.bodies()[10]).starts_with("The local machine runs "), "{:#?}", fake.bodies());
}

/// 一份大日志，一圈读不完。
fn long_session(name: &str, fake: &Fake) -> (Rig, SessionId) {
    let mut r = rig(name, fake, false);
    keep_nothing();
    let turn = format!("{{\"k\":\"user\",\"text\":\"问\"}}\n{{\"k\":\"assistant\",\"reasoning\":\"{}\",\"text\":\"{}😀\"}}\n{{\"k\":\"end\",\"reason\":\"completed\"}}\n", "想".repeat(300), "说".repeat(20_000));
    let s = r.open_with(turn.repeat(8).as_bytes());
    r.spin(|core, _| !core.loading(s));
    r.seen.clear();
    opt::SEND_KB.set(8);
    (r, s)
}

/// 数清单分好多圈：这时说的话等着，压缩那一行写在它前面；说完就打断的也不丢，压缩照样算数。
#[test]
fn what_is_said_while_counting_waits_for_it() {
    for esc in [false, true] {
        let fake = serve(|_, _| Canned::whole(text_reply("好，结尾是中文")));
        let (mut r, s) = long_session("c-say", &fake);
        assert!(r.core.compact(s, "", &mut r.lp));
        let mut turns = 0;
        while counting(&r.core, s) {
            if turns == 3 {
                r.core.prompt(s, "数的时候说的😀", &mut r.lp);
                r.core.prompt(s, "又一句", &mut r.lp);
                assert_eq!((r.core.busy(s), &*r.waiting(s)), (false, ""));
                if esc {
                    r.core.cancel(s, &mut r.lp);
                }
            }
            r.round();
            turns += 1;
        }
        assert!(turns > 40, "{turns}");
        r.settle(s);
        let lines = r.log_lines(s);
        let tail: Vec<_> = kinds(&lines).split_off(24);
        assert_eq!(field(&lines[25], &["text"]), "数的时候说的😀\n\n又一句");
        if esc {
            assert_eq!((tail, fake.bodies().len()), (vec!["compact".into(), "user".into(), "end".into()], 0));
            assert_eq!(r.core.withdraw(s, &mut r.lp).unwrap().flat(), "数的时候说的😀\n\n又一句");
            assert_eq!(r.undo(s).as_deref(), Some(""), "压缩还在");
        } else {
            assert_eq!(tail, ["compact", "user", "assistant", "end"]);
            assert!(first(&fake.bodies()[0]).ends_with("数的时候说的😀\n\n又一句"));
        }
    }
}

/// 重开以后头一次请求要先数清单：还没发，Esc 当场停，话还能撤回；没人打断就数完再发。
#[test]
fn a_request_waits_for_the_count_and_can_be_stopped_meanwhile() {
    let fake = serve(|_, _| Canned::whole(text_reply("好😀")));
    let (mut r, s) = long_session("c-wait", &fake);
    opt::SEND_KB.set(64);
    assert!(r.compact(s));
    opt::SEND_KB.set(8);
    let s = r.reopen(s);
    r.core.prompt(s, "接着说，结尾是中文", &mut r.lp);
    (0..3).for_each(|_| r.round());
    assert!(counting(&r.core, s) && r.core.busy(s) && !r.core.compact(s, "", &mut r.lp));
    r.core.cancel(s, &mut r.lp);
    r.round();
    assert!(!r.core.busy(s) && r.seen.last().unwrap() == "0 end Cancelled -", "{:?}", r.seen);
    assert_eq!(r.core.withdraw(s, &mut r.lp).unwrap().flat(), "接着说，结尾是中文");
    assert_eq!(fake.bodies().len(), 0);
    // 数的时候又说的，和前一句一起发（前一句已经在日志里了，各是一行）。
    r.core.prompt(s, "接着说", &mut r.lp);
    (0..3).for_each(|_| r.round());
    assert!(counting(&r.core, s));
    r.core.prompt(s, "补一句😀", &mut r.lp);
    r.settle(s);
    assert_eq!(fake.bodies().len(), 1);
    assert!(first(&fake.bodies()[0]).ends_with("接着说\n补一句😀"), "{:?}", kinds(&r.log_lines(s)));
}

/// 数的时候到点的、后台命令结束的、别的会话来信的，等数完再开回合；写在压缩那一行后面，照先后。
#[test]
fn a_wakeup_and_a_report_while_counting_come_after_it() {
    let fake = serve(|req, _| {
        let (role, said) = last_message(&body_of(req));
        let start = role == "user" && said.ends_with("开始");
        Canned::whole(if start { call_reply(&[("w1", "schedule_wakeup", &wake_args("600", "看看😀")), ("c1", "shell", &bg(&format!("{}; echo 完了，结尾是中文", wait_for("go"))))]) } else { text_reply("好") })
    });
    let (mut r, s) = long_session("c-wake", &fake);
    r.talk(s, "开始");
    opt::TAIL_TOKENS.set(20);
    opt::CONTEXT.set(0);
    assert!(r.core.compact(s, "", &mut r.lp));
    r.round();
    // 下一块晚一点再数：两样都落在数的中间。
    r.lp.timer(500, K_KICK | s.0);
    r.due(s);
    std::fs::write(r.dir.join("work/go"), "").unwrap();
    r.spin(|core, _| core.sessions[0].notes.len() == 2);
    r.letter(s, "来信，结尾是表情😀");
    assert!(counting(&r.core, s) && r.core.sessions[0].notes.len() == 3, "数完以前三样都到了");
    let n = r.log_lines(s).len();
    r.settle(s);
    let kinds = kinds(&r.log_lines(s));
    assert_eq!(kinds[n..], ["compact", "user", "user", "user", "assistant", "end"], "{kinds:?}");
    assert_eq!(field(&r.log_lines(s)[n + 3], &["text"]), super::mail::wrapped("bbccddee", "来信，结尾是表情😀"));
    r.same_reopened(s);
}

/// 旧版压过的会话再压：它的摘要还在最前面，清单从它后面写起；撤回以后又是它那一次的样子。
#[test]
fn a_session_compacted_by_the_old_version_keeps_its_summary() {
    let fake = busy_model();
    let mut r = rig("c-lite", &fake, false);
    keep_nothing();
    let log = [
        r#"{"k":"user","text":"很早说的"}"#,
        r#"{"k":"assistant","text":"很早答的"}"#,
        r#"{"k":"end","reason":"completed"}"#,
        r#"{"k":"compact","upto":3,"trigger":"auto","summary":"1. 早先做了甲\n2. 结尾是表情😀","notes":"Files read","before":9000,"after":300,"at":1}"#,
        "",
    ];
    let s = r.open_with(log.join("\n").as_bytes());
    r.spin(|core, _| !core.loading(s));
    assert_eq!(r.undo(s).as_deref(), Some(""), "它压的也能撤");
    assert!(body(r.core.log(s)).contains("很早答的"));
    let s = r.open_with(log.join("\n").as_bytes());
    r.spin(|core, _| !core.loading(s));
    assert!(!r.compact(s), "没有新说完的");
    r.talk(s, "后来说的，结尾是中文");
    let before = body(r.core.log(s));
    let old = "<history>\n#1-3 summary\n1. 早先做了甲\n2. 结尾是表情😀\n";
    assert!(first(&before).contains(&format!("{old}</history>\n")), "{before}");
    for n in [1, 2] {
        assert!(r.compact(s));
        let row = r.row(s);
        assert_eq!(["list", "early", "merged"].map(|k| field(&row, &[k])), ["4", "0", "4"], "{row}");
        let said = first(&body(r.core.log(s)));
        assert!(said.contains(&format!("{old}#5 user\n后来说的，结尾是中文\n#6-8 跑一下😀\n#8 assistant\n做完了😀\n")), "{said}");
        r.same_reopened(s);
        if n == 1 {
            r.talk(s, "又说一句");
        }
    }
    assert_eq!((r.undo(s).as_deref(), r.undo(s).as_deref(), r.undo(s).as_deref()), (Some(""), Some("又说一句"), Some("")));
    assert_eq!(body(r.core.log(s)), before);
}

/// 不能运行命令的会话读不了日志：怎么读回来的那几句不写，别的一个字不差。重开以后也一样。
#[test]
fn a_session_that_cannot_read_its_log_is_not_told_how_to() {
    let fake = serve(|_, _| Canned::whole(pondered("好😀")));
    let mut r = rig("c-sealed", &fake, false);
    keep_nothing();
    let mut told = Vec::new();
    let view = r#"{"name":"只看","unlisted":false,"features":{"view":true}}"#;
    let shell = r#"{"name":"没有时间","unlisted":true,"features":{"view":false,"env-time":false}}"#;
    for (preset, again) in [("", false), (r#"{"name":"bare"}"#, false), (r#"{"name":"bare"}"#, true), (view, false), (view, true), (shell, false)] {
        r.core.conf.preset = preset.into();
        let mut s = r.new_session();
        r.talk(s, "第一句，结尾是中文");
        assert!(r.compact(s));
        if again {
            r.core.conf.preset.clear();
            s = r.reopen(s);
        }
        r.talk(s, "接着说");
        let said = first(fake.bodies().last().unwrap());
        told.push(said[..said.find("</conversation-checkpoint>").unwrap()].to_owned());
    }
    // 关掉的是别的，能运行命令就照样说。
    let other = told.pop().unwrap();
    assert_eq!(other, told[0]);
    let (a, rest) = told[0].split_once("Lines 1-").unwrap();
    assert!(a.ends_with("</history>\n") && rest.contains("$TESTHOST_SESSION_LOG"));
    assert_eq!(told[1..], vec![format!("{a}{}", &rest[rest.find("Carry on from").unwrap()..]); 4]);
}

/// 旧版压缩的那一行不带环境事实，换掉的几行里的模型看不到了：接着说的头一句重新带上，各一次。日志长得要分几块读、自己又压过一次、
/// 又重开过，都一样；`meta.json` 没有了的，工作目录还照换掉的那几行里写的。
#[test]
fn facts_that_went_with_a_compaction_of_the_old_version_are_told_again() {
    let fake = busy_model();
    let mut r = rig("c-lite-facts", &fake, false);
    r.core.conf.user[1] = "写 Rust 的，\n结尾是表情😀".into();
    r.core.who = introduce(&mut r.core.conf);
    let s = r.new_session();
    r.talk(s, "看一眼事实");
    let facts = field(&r.log_lines(s)[0], &["context"]);
    let once = |told: &str| ["The local machine runs ", "You run in ", "<user>\nabout: 写 Rust 的，\n结尾是表情😀\n</user>\n", "<env ", "<session ", "<model ", "Need the result of a background command or subagent? ", "Before doing a job by hand: "].iter().for_each(|fact| assert_eq!(told.matches(fact).count(), 1, "{fact} {told}"));
    for (trigger, long) in [("auto", 0), ("clear", 0), ("auto", 60_000), ("clear", 60_000)] {
        let log = [
            format!(r#"{{"k":"user","context":{},"text":"很早说的"}}"#, quote(&facts)),
            format!(r#"{{"k":"assistant","text":"很早答的{}"}}"#, "垫".repeat(long)),
            r#"{"k":"end","reason":"completed"}"#.into(),
            format!(r#"{{"k":"compact","upto":3,"trigger":"{trigger}","summary":"","before":9000,"after":300,"at":1}}"#),
            String::new(),
        ];
        let s = r.open_with(log.join("\n").as_bytes());
        r.spin(|core, _| !core.loading(s));
        // 旧版里又说过的，这一版还没有带过事实就压：抄不到，重开以后照样重新带。
        let more = log.join("\n") + &format!("{{\"k\":\"user\",\"text\":\"在那边又说的\"}}\n{{\"k\":\"assistant\",\"reasoning\":\"{}\",\"text\":\"答\"}}\n{{\"k\":\"end\",\"reason\":\"completed\"}}\n", "想".repeat(1000));
        r.talk(s, "接着说😀");
        let n = fake.bodies().len();
        once(&first(&fake.bodies()[n - 2]));
        let s = r.open_with(more.as_bytes());
        std::fs::remove_file(r.log_path(s).with_file_name("meta.json")).unwrap();
        let mut s = r.reopen(s);
        assert_eq!(r.core.sessions[s.0 as usize].cwd, r.dir.join("work"));
        keep_nothing();
        assert!(r.compact(s));
        assert_eq!(field(&r.row(s), &["context"]), "");
        for again in [false, true] {
            if again {
                s = r.reopen(s);
            }
            r.talk(s, "接着说😀");
            let n = fake.bodies().len();
            once(&first(&fake.bodies()[n - 2]));
        }
    }
}

/// 在旧版里 `/clear` 过：清空的什么都不写，也不说读得回来；以后自己再压，只写清空以后的。
#[test]
fn what_was_cleared_in_the_old_version_is_not_mentioned() {
    let fake = busy_model();
    let mut r = rig("c-clear", &fake, false);
    keep_nothing();
    let log = [
        r#"{"k":"user","text":"清空以前说的"}"#,
        r#"{"k":"assistant","text":"清空以前答的"}"#,
        r#"{"k":"end","reason":"completed"}"#,
        r#"{"k":"compact","upto":3,"trigger":"clear","summary":"","before":0,"after":0,"at":1}"#,
        r#"{"k":"end","reason":"completed"}"#,
        "",
    ];
    let s = r.open_with(log.join("\n").as_bytes());
    r.spin(|core, _| !core.loading(s));
    assert!(!r.compact(s), "没有新说完的");
    r.talk(s, "清空以后说的，结尾是中文");
    let said = first(&fake.bodies()[0]);
    assert!(said.starts_with("The local machine runs ") && said.ends_with(" --help`.\n清空以后说的，结尾是中文"), "{said}");
    let before = body(r.core.log(s));
    for (n, end, list) in [(1, 10, ""), (2, 16, "#12 user\n又说一句\n#13-15 跑一下😀\n#15 assistant\n做完了😀\n")] {
        assert!(r.compact(s));
        assert_eq!(["list", "early", "gone"].map(|k| field(&r.row(s), &[k])), ["4", "0", "3"]);
        let said = first(&body(r.core.log(s)));
        let want = format!("<history>\n#6 user\n清空以后说的，结尾是中文\n#7-9 跑一下😀\n#9 assistant\n做完了😀\n{list}</history>\nLines 4-{end} of ");
        assert!(said.contains(&want) && !said.contains("清空以前"), "{said}");
        r.same_reopened(s);
        if n == 1 {
            r.talk(s, "又说一句");
        }
    }
    assert_eq!((r.undo(s).as_deref(), r.undo(s).as_deref(), r.undo(s).as_deref()), (Some(""), Some("又说一句"), Some("")));
    assert_eq!(body(r.core.log(s)), before);
}

/// `/clear`：以后的请求从这里起，前面的一句都不带，环境的事实和教学重新带一次；日志里的那一行和旧版写的一样。撤回一次就回到清空以前，
/// 清空过的不能重做、不能改了再发；上下文是空的不再清。
#[test]
fn clearing_starts_over_and_undo_brings_everything_back() {
    let fake = busy_model();
    let mut r = rig("c-clear-own", &fake, false);
    keep_nothing();
    let s = r.new_session();
    assert_eq!(r.clear(s), Err(NO_CONTEXT), "还没说过话");
    r.talk(s, "清空以前说的，结尾是中文");
    let before = body(r.core.log(s));
    let [had, size] = [r.core.used(s.0 as usize), r.core.route(s).size(0)];
    assert!(had > 0 && r.core.usage(s) == (had, size, [0; 3]), "{:?}", r.core.usage(s));
    for n in [6, 8] {
        r.seen.clear();
        assert_eq!(r.clear(s), Ok(()));
        let at = field(&r.row(s), &["at"]);
        assert_eq!(r.row(s), format!(r#"{{"k":"compact","upto":{},"trigger":"clear","summary":"","before":0,"after":0,"at":{at}}}"#, n - 1));
        r.idle_for(5);
        assert!(r.seen.is_empty(), "当场换好，不另报：{:?}", r.seen);
        r.same_reopened(s);
        assert_eq!((r.core.used(s.0 as usize), r.core.usage(s)), (0, (0, size, [0; 3])));
        assert_eq!(r.clear(s), Err(NO_CONTEXT), "清过了");
        assert!(!r.compact(s) && !r.core.redo(s, &mut r.lp) && r.core.latest(s).is_none());
        assert_eq!(r.undo(s).as_deref(), Some(""));
        assert_eq!(body(r.core.log(s)), before);
    }
    assert_eq!(r.clear(s), Ok(()));
    let had = fake.bodies().len();
    r.talk(s, "清空以后说的😀");
    let asked = fake.bodies().swap_remove(had);
    let said = first(&asked);
    assert!(said.starts_with("The local machine runs ") && said.ends_with(" --help`.\n清空以后说的😀") && !asked.contains("清空以前"), "{asked}");
    assert_eq!((r.undo(s).as_deref(), r.clear(s), r.undo(s).as_deref()), (Some("清空以后说的😀"), Err(NO_CONTEXT), Some("")));
    assert_eq!(body(r.core.log(s)), before);
}

/// 清空的那一行没写成：报出来，只报一次；和没清过一样，接着说的话带着前面的。
#[test]
fn a_clear_that_could_not_be_written_never_happened() {
    let fake = busy_model();
    let mut r = rig("c-clear-bad", &fake, false);
    let s = r.new_session();
    r.talk(s, "清空以前说的，结尾是中文");
    r.core.sessions[0].log.only_read(true);
    r.seen.clear();
    // 当场就知道没写成的交回来，还在写的过一会儿报。
    let now = r.core.clear(s, &mut r.lp) == Err(NO_LOG);
    if !now {
        r.pump(|seen| seen.iter().any(|l| l.contains(NO_LOG)));
    }
    r.idle_for(20);
    assert_eq!(r.seen.iter().filter(|l| l.contains(NO_LOG)).count(), !now as usize, "{:?}", r.seen);
    r.core.sessions[0].log.only_read(false);
    r.talk(s, "接着说😀");
    assert!(fake.bodies().last().unwrap().contains("清空以前说的，结尾是中文"));
    assert!(!r.log_lines(s).iter().any(|l| l.starts_with(r#"{"k":"compact""#)));
    assert_eq!(r.clear(s), Ok(()));
    r.same_reopened(s);
}

/// 说、压缩、清空、撤回、重做、改了再发、重开、换模型（窗口、看不看得了图都变）、贴图，随便什么先后：请求里有的正好是最后一次清空以后、没有撤掉的那几句，重开的也一样。
#[test]
fn clearing_in_any_order_leaves_what_was_said_since() {
    const FOLD: &str = "压";
    const CLEAR: &str = "清";
    let fake = serve(|_, _| Canned::whole(pondered("说完了，结尾是中文")));
    let mut r = rig("c-clear-any", &fake, false);
    keep_nothing();
    let mut seed = std::env::var("YUJIAN_TEST_SEED").map_or(5, |s| s.parse::<u64>().unwrap());
    let mut rnd = move |n: usize| {
        seed = seed.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
        (seed >> 33) as usize % n
    };
    let mut s = r.new_session();
    // 现在算数的，照先后；一共说过的。
    let (mut kept, mut all, mut met): (Vec<String>, Vec<String>, _) = (Vec::new(), Vec::new(), [0; 11]);
    for step in 0..150 {
        // 头一步说话：一行也没写过的没有日志可以重开。
        let op = if step == 0 { 0 } else { rnd(11) };
        let text = format!("第 {step} 句，结尾是中文😀");
        // 最近说的一句，压缩的越过。
        let last = kept.iter().rposition(|k| k != FOLD).filter(|&k| kept[k] != CLEAR);
        let folds = |r: &Rig| r.core.log(s).entries().iter().filter(|e| e.kind == log::COMPACT).count();
        match op {
            0..=2 => {
                r.talk(s, &text);
                all.push(text.clone());
                kept.push(text);
                met[op] += 1;
            }
            3 => {
                let had = folds(&r);
                r.compact(s);
                if folds(&r) > had {
                    kept.push(FOLD.into());
                    met[op] += 1;
                }
            }
            4 => {
                let empty = kept.last().is_none_or(|k| k == CLEAR);
                assert_eq!(r.clear(s), if empty { Err(NO_CONTEXT) } else { Ok(()) }, "{kept:?}");
                if !empty {
                    kept.push(CLEAR.into());
                    met[op] += 1;
                }
            }
            5 => {
                let gone = kept.pop();
                assert_eq!(r.undo(s), gone.clone().map(|k| if k == FOLD || k == CLEAR { String::new() } else { k }));
                met[op] += (gone.as_deref() == Some(CLEAR)) as usize;
            }
            6 => {
                assert_eq!(r.core.redo(s, &mut r.lp), last.is_some(), "{kept:?}");
                r.settle(s);
                if let Some(k) = last {
                    kept.truncate(k + 1);
                    met[op] += 1;
                }
            }
            7 => {
                let got = r.core.latest(s).map(|g| (g.0, g.1.flat()));
                assert_eq!(got.as_ref().map(|g| g.1.as_str()), last.map(|k| kept[k].as_str()));
                if let (Some(k), Some((at, _))) = (last, got) {
                    let before = r.log_lines(s);
                    assert!(r.core.edit(s, at, &mut r.lp));
                    r.undone(s, &before);
                    r.talk(s, &text);
                    all.push(text.clone());
                    kept.truncate(k);
                    kept.push(text);
                    met[op] += 1;
                }
            }
            8 => {
                let own = r.core.sessions[s.0 as usize].own.take();
                s = r.reopen(s);
                // 换过的没有写进日志（[`Core::set_model`] 才写）：照读回来的办。
                if own.is_some() {
                    let sess = &mut r.core.sessions[s.0 as usize];
                    sess.own = own;
                    sess.anew();
                }
                met[op] += 1;
            }
            9 => {
                let mut route = (**r.core.sessions[s.0 as usize].route(&r.core.conf)).clone();
                route.model = ["供应商/模型", "供应商/乙", "别家/模型"][rnd(3)].into();
                route.image.set([Image::Yes, Image::No, Image::Unsure][rnd(3)]);
                let sess = &mut r.core.sessions[s.0 as usize];
                sess.own = Some(Rc::new(route));
                sess.anew();
                met[op] += 1;
            }
            _ => {
                let n = r.ends(s) + 1;
                let images = auto::photo(&r, step as u32 + 1, (1500, 1000));
                r.core.say(s, Said { text: text.clone(), images, ..Said::default() }, &mut r.lp);
                let end = format!("{} end ", s.0);
                r.pump(|seen| seen.iter().filter(|l| l.starts_with(&end)).count() == n);
                all.push(text.clone());
                kept.push(text);
                met[op] += 1;
            }
        }
        let since = kept.iter().rposition(|k| k == CLEAR).map_or(0, |k| k + 1);
        let now = body(r.core.log(s));
        for w in &all {
            assert_eq!(now.contains(w.as_str()), kept[since..].contains(w), "第 {step} 步 {op}：{w} {kept:?}");
        }
        // 界面显示的，和 `/context`、压缩照着的对得上。
        let sess = &r.core.sessions[s.0 as usize];
        let own = super::super::reported(&sess.log, super::super::told(&sess.log).1, &sess.route(&r.core.conf).model);
        let mut shown = own.unwrap_or(7);
        r.core.shown(s, &mut shown);
        assert!(shown.abs_diff(own.unwrap_or_else(|| r.core.used(s.0 as usize))) <= 1, "第 {step} 步 {op}");
        r.same_reopened(s);
    }
    assert!(std::env::var_os("YUJIAN_TEST_SEED").is_some() || met.iter().all(|&n| n > 0), "有一种情形没有碰到：{met:?}");
}

/// 那一行没写成：报出来，和没压过一样；接着说的话不丢，下一次还能再压。
#[test]
fn a_compaction_that_could_not_be_written_never_happened() {
    let fake = busy_model();
    let mut r = rig("c-bad", &fake, false);
    keep_nothing();
    let s = r.new_session();
    r.talk(s, "第一句，结尾是中文");
    let before = body(r.core.log(s));
    r.core.sessions[0].log.only_read(true);
    r.seen.clear();
    assert!(r.compact(s));
    r.pump(|seen| seen.iter().any(|l| l.contains(NO_LOG)));
    assert_eq!(r.seen.iter().filter(|l| l.contains(NO_LOG)).count(), 1, "{:?}", r.seen);
    r.core.sessions[0].log.only_read(false);
    r.talk(s, "接着说😀");
    assert_eq!(kinds(&r.log_lines(s)), ["user", "assistant", "tool", "assistant", "end", "user", "assistant", "tool", "assistant", "end"]);
    assert!(body(r.core.log(s)).starts_with(before.split_once("],\"tools\":").unwrap().0));
    assert!(r.compact(s));
    assert_eq!(field(&r.row(s), &["upto"]), "10");
    // 写成了的不报，记着的也清掉。
    r.idle_for(20);
    assert_eq!((r.core.sessions[0].unsaved.len(), r.seen.iter().filter(|l| l.contains(NO_LOG)).count()), (0, 1), "{:?}", r.seen);
}

/// 别人留下的完整的一行，末尾没有换行：先补上再写，两行都是好的。
#[test]
fn the_last_line_without_a_newline_is_not_joined_by_the_compaction() {
    let fake = busy_model();
    let mut r = rig("c-mend", &fake, false);
    keep_nothing();
    let long = format!(r#"{{"k":"assistant","reasoning":"{}","text":"好"}}"#, "想".repeat(1000));
    let log = [r#"{"k":"user","text":"第一句😀"}"#, &long, r#"{"k":"end","reason":"completed","at":1}"#].join("\n");
    let s = r.open_with(log.as_bytes());
    r.spin(|core, _| !core.loading(s));
    assert!(r.compact(s));
    assert_eq!(kinds(&r.log_lines(s)).join(" "), "user assistant end compact");
    r.same_reopened(s);
}
