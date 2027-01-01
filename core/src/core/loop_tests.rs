//! `/loop`（[`Core::repeat`]）的测试（`session_tests.rs` 的一个子模块）：什么时候交、什么时候停，日志里是什么，撤回、压缩、重开以后怎样。
//! `/loop` 后面怎么认、交给模型的那一块怎么写在 `tools/wakeup.rs`。
use super::jobs::bg;
use super::*;

const NEXT: &str = "Call schedule_wakeup to set the next round, or with stop to end the loop. Without it, the next round runs in 25 minutes.";
const STOPPED: &str = "The user stopped this.";

/// 下一次由模型定的，交给它的那一块。
fn round(id: &str, prompt: &str) -> String {
    format!("<loop-wakeup id=\"{id}\">\n{prompt}\n{NEXT}\n</loop-wakeup>\n")
}

/// 照最后一句里有什么字调 `schedule_wakeup`；别的都回一句。
fn scheduler() -> Fake {
    serve(|req, _| {
        let (role, said) = last_message(&body_of(req));
        let calls = [
            ("约一次", r#"{"delay_seconds":99999,"prompt":"约好的😀"}"#),
            ("十分钟后", r#"{"delay_seconds":600}"#),
            ("换一句", r#"{"delay_seconds":600,"prompt":"换成这句，结尾是中文"}"#),
            ("够了", r#"{"stop":true}"#),
        ];
        Canned::whole(match calls.iter().find(|c| role == "user" && said.contains(c.0)) {
            Some(c) => call_reply(&[("w1", "schedule_wakeup", c.1)]),
            // 打断的那一句没有回答，和后面的一句合在一条消息里。
            None if said.contains("别回") && !said.contains("短一点") && role == "user" => return Canned { parts: vec![b"HTTP/1.1 200 OK\r\n\r\n".to_vec()], gap_ms: 0, hold: true },
            None if said.contains("出错") => b"HTTP/1.1 401 X\r\nContent-Length: 0\r\n\r\n".to_vec(),
            None if said.contains("想很久") => pondered("好"),
            None => text_reply("好，结尾是中文"),
        })
    })
}

impl Rig {
    /// 输入 `/loop <said>`，跑到停下。
    fn repeat(&mut self, s: SessionId, said: &str) {
        self.core.repeat(s, said, &mut self.lp).unwrap();
        self.settle(s);
    }

    /// 挂着的这就到点，跑到那一次做完。
    fn tick(&mut self, s: SessionId, fake: &Fake) {
        let n = fake.bodies().len();
        self.due(s);
        self.pump(|_| fake.bodies().len() > n);
        self.settle(s);
    }

    /// 离下一次还有多少「秒」，差几秒算一样。
    fn left(&self, s: SessionId, want: u64) {
        let at = self.core.standing(s).1.unwrap();
        let left = at.saturating_sub(fmt::now_ms()) / self.core.second_ms;
        assert!(self.waits(s) && (want - 5..=want).contains(&left), "还有 {left} 秒，应为 {want}");
    }

    /// 日志里人那一边的几行：正文，和 `woke`、`pace`、`typed`、`reason`。
    fn heard(&self, s: SessionId) -> Vec<[String; 5]> {
        let rows = self.log_lines(s).into_iter().filter(|l| l.starts_with(r#"{"k":"user""#));
        rows.map(|l| ["text", "woke", "pace", "typed", "reason"].map(|k| Some(field(&l, &[k])).filter(|v| v != "<none>").unwrap_or_default())).collect()
    }
}

/// 人那一边的每一行在索引里算谁说的。
fn whose(r: &Rig, s: SessionId) -> Vec<u8> {
    r.core.log(s).entries().iter().filter(|e| e.kind == log::USER).map(|e| e.flags & (log::TYPED | log::WOKE)).collect()
}

fn row(text: &str, woke: &str, pace: &str, typed: &str) -> [String; 5] {
    [text, woke, pace, typed, ""].map(String::from)
}

#[test]
fn a_fixed_loop_runs_at_once_and_then_every_so_often_until_told_to_stop() {
    let fake = scheduler();
    let mut r = rig("l-fixed", &fake, false);
    let s = r.new_session();
    r.repeat(s, " 5m 看看 CI，十分钟后也看😀 ");
    // 开的那一刻就交一次；间隔是人定的，模型改不了。
    let (typed, block) = ("/loop 5m 看看 CI，十分钟后也看😀", task("t1", "看看 CI，十分钟后也看😀"));
    let lines = r.log_lines(s);
    assert_eq!(kinds(&lines), ["user", "assistant", "tool", "assistant", "end"]);
    assert_eq!(r.heard(s), [row(&block, "t1", "fixed", typed)]);
    assert!(lines[0].contains(&format!(r#"</scheduled-task>\n","typed":{},"woke":"t1","pace":"fixed","at":"#, quote(typed))), "{}", lines[0]);
    assert!(last_message(&fake.bodies()[0]).1.ends_with(&block));
    assert_eq!(field(&lines[2], &["output"]), "Wakeups are not available in this session.");
    // 算人说的话：索引里没有到点的那一位，标题也是它。
    assert_eq!(whose(&r, s), [log::TYPED]);
    let meta = std::fs::read_to_string(r.dir.join("data/sessions").join(r.core.id(s)).join("meta.json")).unwrap();
    assert_eq!((field(&meta, &["preview"]), field(&meta, &["turns"])), (typed.into(), "1".into()));
    r.left(s, 300);
    let marked = |r: &mut Rig| super::meta::listed(&mut r.core)[0].wakes;
    assert!(marked(&mut r), "会话列表里看得出它还会自己跑");
    for n in 2..4 {
        r.tick(s, &fake);
        assert_eq!((r.heard(s).len(), &r.heard(s)[n - 1]), (n, &row(&block, "t1", "fixed", "")));
        assert_eq!(whose(&r, s).last(), Some(&log::WOKE));
        r.left(s, 300);
    }
    r.same_reopened(s);
    // 停下。大小写都认；没有了的说没有。
    r.core.repeat(s, "OFF", &mut r.lp).unwrap();
    assert!(!r.waits(s) && !marked(&mut r));
    for off in ["off", " Stop", "clear "] {
        assert_eq!(r.core.repeat(s, off, &mut r.lp), Err("no loop is running"));
    }
    let n = r.log_lines(s).len();
    // 模型照日志以为它还在：下一句话后面告诉它一次。停下的时候记过一行、当场撤掉了，重开以后才看它。
    assert_eq!(r.log_lines(s)[n - 1], r#"{"k":"withdraw","skip":[[A,B]]}"#.replace('A', &(n - 2).to_string()).replace('B', &(n - 1).to_string()));
    r.talk(s, "现在呢");
    r.talk(s, "又问");
    let gone = [format!("<scheduled-task id=\"t1\" reason=\"stopped\">\n{STOPPED}\n</scheduled-task>\n"), "t1".into(), "loop".into(), String::new(), "stopped".into()];
    assert_eq!(kinds(&r.log_lines(s)[n..]), ["user", "user", "assistant", "end", "user", "assistant", "end"]);
    assert_eq!(r.heard(s)[4..], [row("现在呢", "", "", ""), gone, row("又问", "", "", "")]);
    assert_eq!(r.core.repeat(s, "5m", &mut r.lp), Err("add a prompt after the interval"));
    assert!(!r.core.busy(s) && !r.waits(s));
}

/// 正忙的时候开的、到点的都不打断，跟着下一次请求走；一回合比间隔长，也只排一句。
#[test]
fn rounds_do_not_pile_up_behind_a_long_turn() {
    let cmd = wait_for("go");
    let fake = serve(move |_, n| Canned::whole(if n == 0 { call_reply(&[("c1", "shell", &shell_args(&cmd, ""))]) } else { text_reply("好😀") }));
    let mut r = rig("l-pile", &fake, false);
    let s = r.new_session();
    r.core.prompt(s, "跑一条", &mut r.lp);
    r.spin(|core, _| matches!(&core.sessions[0].st, St::Tool(run) if run.sh.is_some()));
    r.core.repeat(s, "1m 看看，结尾是中文", &mut r.lp).unwrap();
    assert_eq!(r.waiting(s), "", "不在「待送」里");
    for _ in 0..3 {
        r.due(s);
        let at = r.core.standing(s).1;
        r.spin(|core, _| core.standing(s).1 != at);
        assert_eq!((r.core.sessions[0].notes.len(), r.waits(s)), (1, true));
    }
    std::fs::write(r.dir.join("work/go"), "").unwrap();
    r.settle(s);
    let block = task("t1", "看看，结尾是中文");
    assert_eq!(kinds(&r.log_lines(s)), ["user", "assistant", "tool", "user", "assistant", "end"]);
    assert_eq!(r.heard(s), [row("跑一条", "", "", ""), row(&block, "t1", "fixed", "/loop 1m 看看，结尾是中文")]);
    assert_eq!(fake.bodies().len(), 2);
    r.tick(s, &fake);
    assert_eq!(r.heard(s).last(), Some(&row(&block, "t1", "fixed", "")));
}

/// 下一次由模型定的：定了的照它，没有定的（出错、被打断的也算）从回合结束起过 25 分钟；这一次还没做完时没有时刻。
#[test]
fn a_loop_paced_by_the_model_goes_on_until_it_says_stop() {
    let fake = scheduler();
    let mut r = rig("l-own", &fake, false);
    let s = r.new_session();
    r.core.repeat(s, "盯着 CI😀", &mut r.lp).unwrap();
    assert_eq!(r.core.standing(s), (0, Some(0)));
    r.settle(s);
    assert_eq!(r.heard(s), [row(&round("t1", "盯着 CI😀"), "t1", "dynamic", "/loop 盯着 CI😀")]);
    assert_eq!(last_message(&fake.bodies()[0]).1.split_once("<loop").unwrap().1, round("t1", "盯着 CI😀").split_once("<loop").unwrap().1);
    r.left(s, 25 * 60);
    // 人说的话里让它改时刻、换一句。
    r.talk(s, "十分钟后再来");
    r.left(s, 600);
    r.talk(s, "换一句");
    r.left(s, 600);
    r.tick(s, &fake);
    assert_eq!(r.heard(s).last(), Some(&row(&round("t1", "换成这句，结尾是中文"), "t1", "dynamic", "")));
    r.left(s, 25 * 60);
    // 出错的一次、打断的一次，都照样有下一次。
    r.repeat(s, "这一次出错");
    assert_eq!(field(r.log_lines(s).last().unwrap(), &["reason"]), "error");
    r.left(s, 25 * 60);
    r.tick(s, &fake);
    assert_eq!(field(r.log_lines(s).last().unwrap(), &["reason"]), "error");
    r.left(s, 25 * 60);
    r.core.repeat(s, "别回", &mut r.lp).unwrap();
    let n = fake.bodies().len();
    r.pump(|_| fake.bodies().len() > n);
    assert_eq!(r.core.standing(s).1, Some(0));
    r.core.cancel(s, &mut r.lp);
    r.settle(s);
    r.left(s, 25 * 60);
    let _back = Back;
    opt::LOOP_IDLE_MIN.set(7);
    r.repeat(s, "短一点");
    r.left(s, 7 * 60);
    // 一直是同一格，编号照开过几个数；模型说停才停，它自己知道，不用再告诉它。
    assert_eq!(r.core.sessions[0].woken, 4);
    r.talk(s, "够了");
    assert!(!r.waits(s) && r.log_lines(s).iter().any(|l| l.contains(r#""output":"Loop stopped.","woke":"","at":"#)));
    r.talk(s, "现在呢");
    assert!(!r.log_lines(s).iter().any(|l| l.contains(STOPPED)));
    r.same_reopened(s);
}

#[test]
fn a_bare_loop_leaves_what_to_do_to_the_model() {
    let fake = scheduler();
    let mut r = rig("l-auto", &fake, false);
    let s = r.new_session();
    r.repeat(s, "");
    let block = round("t1", "No new instructions. Continue on your own judgment, then schedule the next round or pass stop to end the loop.");
    assert_eq!(r.heard(s), [row(&block, "t1", "auto", "/loop")]);
    r.tick(s, &fake);
    assert_eq!(r.heard(s)[1], row(&block, "t1", "auto", ""));
    r.left(s, 25 * 60);
}

/// 新开的换掉原来的和挂着的定时触发；定时触发也能用 `/loop off` 取消。
#[test]
fn there_is_only_one_and_the_newest_wins() {
    let fake = scheduler();
    let mut r = rig("l-one", &fake, false);
    let s = r.new_session();
    r.talk(s, "约一次");
    r.repeat(s, "5m 甲");
    r.left(s, 300);
    r.repeat(s, "2h 乙");
    r.left(s, 7200);
    r.repeat(s, "丙");
    r.left(s, 25 * 60);
    r.tick(s, &fake);
    let woke: Vec<String> = r.heard(s).iter().map(|h| h[1].clone()).collect();
    assert_eq!(woke, ["", "t2", "t3", "t4", "t4"]);
    // 换掉的不用说：新的那一句在它们后面。
    assert!(!r.log_lines(s).iter().any(|l| l.contains(STOPPED)));
    r.repeat(s, "off");
    r.talk(s, "约一次");
    assert!(r.waits(s));
    r.repeat(s, "off");
    assert!(!r.waits(s));
    // 到了点、还没交出去的也停。
    r.repeat(s, "5m 丁");
    r.core.due(0, &mut r.lp);
    assert!(r.core.sessions[0].roused());
    let n = r.log_lines(s).len();
    r.repeat(s, "off");
    r.idle_for(30);
    assert_eq!(kinds(&r.log_lines(s)[n..]), ["user", "withdraw"], "只记下停了，没有开回合");
}

/// 撤掉开它的那一句，循环停下，敲的那一行还给人；撤掉后面的一次，照常。
#[test]
fn undoing_the_line_that_started_it_stops_the_loop() {
    let fake = scheduler();
    let mut r = rig("l-undo", &fake, false);
    let s = r.new_session();
    r.talk(s, "垫一句");
    r.repeat(s, "5m 看看😀");
    r.tick(s, &fake);
    r.talk(s, "十分钟后");
    assert_eq!([r.undo(s), r.undo(s)], [Some("十分钟后".into()), Some("".into())]);
    r.left(s, 300);
    assert_eq!(r.undo(s).as_deref(), Some("/loop 5m 看看😀"));
    assert!(!r.waits(s));
    r.talk(s, "现在呢");
    assert!(!r.log_lines(s).iter().any(|l| l.contains(STOPPED)), "模型看不到那个循环了");
    // 模型定过下一次的那一轮撤掉了，也照常；它停掉循环的那一轮撤掉了，它又以为还在。
    r.repeat(s, "盯着，十分钟后再来");
    r.left(s, 600);
    r.tick(s, &fake);
    assert_eq!(r.undo(s).as_deref(), Some(""));
    r.left(s, 600);
    r.talk(s, "够了");
    assert_eq!(r.undo(s).as_deref(), Some("够了"));
    r.talk(s, "现在呢");
    assert_eq!(r.log_lines(s).iter().filter(|l| l.contains(STOPPED)).count(), 1);
}

/// 重做开它的那一句，是照那一行再开一个；重做后面的一次，只多做一次。
#[test]
fn doing_the_line_over_starts_the_loop_again() {
    let fake = scheduler();
    let mut r = rig("l-redo", &fake, false);
    let s = r.new_session();
    r.repeat(s, "5m 看看😀");
    r.redo(s);
    assert_eq!(r.heard(s), [row(&task("t1", "看看😀"), "t1", "fixed", "/loop 5m 看看😀"), row(&task("t2", "看看😀"), "t2", "fixed", "/loop 5m 看看😀")]);
    r.left(s, 300);
    r.tick(s, &fake);
    r.redo(s);
    assert_eq!(r.heard(s)[2..], [row(&task("t2", "看看😀"), "t2", "fixed", ""), row(&task("t2", "看看😀"), "t2", "fixed", "")]);
    r.left(s, 300);
    // 模型在头一次里就停掉了的，重做又开起来。
    let s = r.new_session();
    r.repeat(s, "够了");
    assert!(!r.waits(s));
    r.redo(s);
    assert!(!r.waits(s));
    assert_eq!(r.heard(s)[1], row(&round("t2", "够了"), "t2", "dynamic", "/loop 够了"));
    // 和前面的一句一起送的，先后不变。
    let s = r.new_session();
    r.core.push_user(s.0 as usize, "前一句", "");
    r.repeat(s, "看看");
    r.redo(s);
    let texts: Vec<String> = r.heard(s).iter().map(|h| h[0].clone()).collect();
    assert_eq!(texts, ["前一句", &round("t1", "看看"), "前一句", &round("t2", "看看")]);
    assert_eq!(r.undo(s).as_deref(), Some("前一句\n\n/loop 看看"));
}

/// 刚开就打断，模型什么都没做的：连那一行一起撤，还给人；后面的一次不撤。
#[test]
fn a_loop_interrupted_before_the_model_did_anything_is_taken_back() {
    let fake = scheduler();
    let mut r = rig("l-withdraw", &fake, false);
    let s = r.new_session();
    let cut = |r: &mut Rig| {
        let n = fake.bodies().len();
        r.pump(|_| fake.bodies().len() > n);
        r.core.cancel(s, &mut r.lp);
        r.settle(s);
    };
    r.core.repeat(s, "5m 别回，结尾是中文", &mut r.lp).unwrap();
    cut(&mut r);
    r.left(s, 300);
    let before = r.log_lines(s);
    assert_eq!(r.core.withdraw(s, &mut r.lp).map(|w| w.flat()).as_deref(), Some("/loop 5m 别回，结尾是中文"));
    assert_eq!((r.undone(s, &before), r.waits(s)), (0, false));
    r.same_reopened(s);
    r.core.repeat(s, "5m 别回", &mut r.lp).unwrap();
    cut(&mut r);
    r.due(s);
    cut(&mut r);
    assert!(r.core.withdraw(s, &mut r.lp).is_none() && r.waits(s));
    // `/stop` 也停循环。
    assert!(r.core.stop(s, &mut r.lp) && !r.waits(s));
}

/// 压缩以后循环照常：开它的那一句留原文，后面的每一次一行。
#[test]
fn a_loop_goes_on_after_the_context_is_compacted() {
    let fake = scheduler();
    let mut r = rig("l-compact", &fake, false);
    let _back = Back;
    opt::TAIL_TOKENS.set(0);
    let s = r.new_session();
    r.repeat(s, "5m 看看，结尾是中文");
    r.tick(s, &fake);
    r.talk(s, "想很久");
    assert!(r.compact(s));
    assert_eq!(kinds(&r.log_lines(s)).last().unwrap(), "compact");
    // 多久一次、下一次几点，跟在检查点后面再说一遍。
    let mut at = String::new();
    fmt::local_minute(r.core.standing(s).1.unwrap(), &mut at);
    let block = format!("<active-loop id=\"t1\" every=\"300s\" at=\"{at}\">\n看看，结尾是中文\n</active-loop>\n");
    assert!(field(&r.row(s), &["context"]).ends_with(&block), "{}", r.row(s));
    r.tick(s, &fake);
    let first = field(fake.bodies().last().unwrap(), &["messages", "0", "content"]);
    assert_eq!((first.matches("看看，结尾是中文").count(), first.matches("scheduled-task t1").count()), (3, 1), "{first}");
    r.left(s, 300);
    r.same_reopened(s);
    r.repeat(s, "off");
    r.talk(s, "现在呢");
    assert_eq!(r.heard(s).last().unwrap()[4], "stopped", "压缩以前开的也告诉它");
}

/// 重开以后循环没有了，不自己接着；下一句话告诉模型程序退出过。旧版的日志里的也一样，它把 `typed` 写在后面。
#[test]
fn a_loop_does_not_outlive_the_program() {
    let fake = scheduler();
    let mut r = rig("l-reopen", &fake, false);
    let s = r.new_session();
    r.repeat(s, "看看😀");
    r.tick(s, &fake);
    let s = r.reopen(s);
    let n = fake.bodies().len();
    r.idle_for(30);
    assert_eq!((fake.bodies().len(), r.core.standing(s)), (n, (0, None)));
    r.talk(s, "现在呢");
    assert!(!r.core.sessions[s.0 as usize].awaits, "告诉过了，以后的请求不用再从头找");
    r.talk(s, "又问");
    let gone = ["<scheduled-task id=\"t1\" reason=\"aborted\">\n</scheduled-task>\n", "t1", "loop", "", "aborted"].map(String::from);
    assert_eq!(r.heard(s)[2..], [row("现在呢", "", "", ""), gone, row("又问", "", "", "")]);

    let block = quote(&round("t1", "看看"));
    let log = [
        format!(r#"{{"k":"user","text":{block},"woke":"t1","pace":"dynamic","shown":"看看","typed":"/loop 看看","at":1}}"#),
        r#"{"k":"assistant","text":"好"}"#.into(),
        r#"{"k":"end","reason":"completed"}"#.into(),
        format!(r#"{{"k":"user","text":{block},"woke":"t1","pace":"dynamic","shown":"看看","at":1}}"#),
        r#"{"k":"assistant","text":"好"}"#.into(),
        r#"{"k":"end","reason":"completed"}"#.into(),
        String::new(),
    ];
    let s = r.open_with(log.join("\n").as_bytes());
    r.spin(|core, _| !core.loading(s));
    assert_eq!((whose(&r, s), r.core.sessions[s.0 as usize].preview.as_str()), (vec![log::TYPED, log::WOKE], "/loop 看看"));
    r.talk(s, "现在呢");
    assert_eq!(r.heard(s).last().unwrap()[1..], ["t1", "loop", "", "aborted"]);
    assert_eq!([r.undo(s), r.undo(s), r.undo(s)], [Some("现在呢".into()), Some("".into()), Some("/loop 看看".into())]);
}

/// 换到关着定时的预设、撤回了改动它的那一句，也是人停的：重开以后照样说是人停的。
#[test]
fn a_loop_gone_with_a_preset_or_an_undo_is_still_stopped_after_reopening() {
    let fake = scheduler();
    let mut r = rig("l-by-other", &fake, false);
    let _back = Back;
    for (once, undo) in [(false, false), (true, false), (true, true)] {
        let what = format!("约的一次 {once}，撤回 {undo}");
        let s = r.new_session();
        if once { r.talk(s, "约一次") } else { r.repeat(s, "5m 看看😀") }
        if undo {
            r.talk(s, "十分钟后");
            assert_eq!(r.undo(s).as_deref(), Some("十分钟后"));
        } else {
            r.core.set_preset(s, "bare", false, &mut r.lp);
        }
        r.settle(s);
        assert!(!r.waits(s), "{what}");
        let s = r.reopen(s);
        r.talk(s, "短一点");
        assert_eq!(r.heard(s).last().unwrap()[4], "stopped", "{what}");
        // 真的跟着程序没了的，照旧说断了。
        r.core.set_preset(s, "full", false, &mut r.lp);
        r.repeat(s, "看看");
        let s = r.reopen(s);
        r.talk(s, "短一点");
        assert_eq!(r.heard(s).last().unwrap()[4], "aborted", "{what}");
    }
}

/// 人停了以后重开：还是「人停的」，不说成跟着程序没了，也不在界面上提。空闲时停的、正忙时停的、只停循环的都一样；告诉过了就不再说，后来又开的
/// 一个真的跟着程序没了，照旧说断了。
#[test]
fn a_loop_stopped_by_hand_is_still_stopped_after_reopening() {
    let fake = scheduler();
    let mut r = rig("l-by-hand", &fake, false);
    let gone = |id: &str, reason: &str, pace: &str| {
        let said = if reason == "stopped" { [STOPPED, "\n"].concat() } else { String::new() };
        [&*format!("<scheduled-task id=\"{id}\" reason=\"{reason}\">\n{said}</scheduled-task>\n"), id, pace, "", reason].map(String::from)
    };
    for (busy, once, all) in [(false, false, true), (false, false, false), (true, false, true), (true, false, false), (false, true, true), (false, true, false)] {
        let what = format!("正忙 {busy}，约的一次 {once}，全部停下 {all}");
        let s = r.new_session();
        if once { r.talk(s, "约一次") } else { r.repeat(s, "5m 看看😀") }
        if busy {
            let n = fake.bodies().len();
            r.core.prompt(s, "别回", &mut r.lp);
            r.pump(|_| fake.bodies().len() > n);
        }
        let n = r.log_lines(s).len();
        if all { assert!(r.core.stop(s, &mut r.lp)) } else { r.core.repeat(s, "off", &mut r.lp).unwrap() }
        if busy && !all {
            r.core.cancel(s, &mut r.lp);
        }
        r.settle(s);
        disk::wait();
        let lines = r.log_lines(s);
        assert_eq!(kinds(&lines[n..]).join(" "), if busy { "end user withdraw" } else { "user withdraw" }, "{what}");
        // 停第二次，一个字节都不多写。
        r.core.stop(s, &mut r.lp);
        disk::wait();
        assert_eq!(r.log_lines(s), lines, "{what}");
        let (sent, turns) = (fake.bodies().len(), r.core.log(s).turns().len());
        let s = r.reopen(s);
        r.idle_for(30);
        assert_eq!((fake.bodies().len(), r.core.log(s).turns().len(), r.core.stopped(s), r.log_lines(s) == lines), (sent, turns, None, true), "{what}");
        r.talk(s, "短一点");
        let pace = if once { "" } else { "loop" };
        assert_eq!(r.heard(s).last().unwrap(), &gone("t1", "stopped", pace), "{what}");
        r.talk(s, "又问");
        assert_eq!(r.heard(s).last().unwrap()[0], "又问");
        // 编号接着往下。再开一次程序，编号又从头来：前面停过的那一行说的不是它。
        r.repeat(s, "看看");
        assert_eq!(r.heard(s).last().unwrap()[1], "t2");
        let s = r.reopen(s);
        assert_eq!(r.core.stopped(s), Some(true));
        r.talk(s, "短一点");
        assert_eq!(r.heard(s).last().unwrap(), &gone("t2", "aborted", "loop"), "{what}");
        r.repeat(s, "看看");
        let s = r.reopen(s);
        r.talk(s, "短一点");
        assert_eq!(r.heard(s).last().unwrap(), &gone("t1", "aborted", "loop"), "{what}");
    }

    // 不是人停的（会话要关了、程序要退出了）：不记，重开以后说断了。
    let s = r.new_session();
    r.repeat(s, "5m 看看😀");
    let lines = r.log_lines(s);
    r.core.wind_down(s, &mut r.lp);
    disk::wait();
    assert_eq!(r.log_lines(s), lines);
    let s = r.reopen(s);
    assert_eq!(r.core.stopped(s), Some(true));

    // 没有循环、没有定时的，一个字节都不多写。
    let s = r.new_session();
    r.talk(s, "你好");
    let lines = r.log_lines(s);
    r.core.stop(s, &mut r.lp);
    disk::wait();
    assert_eq!(r.log_lines(s), lines);
}

/// 记下停止的那一行写好了，还没有撤掉就被强行结束的：重开不多出一轮，也不发请求，照旧说是人停的。
#[test]
fn cut_off_while_noting_that_a_loop_was_stopped_opens_no_turn() {
    let fake = scheduler();
    let mut r = rig("l-cut-note", &fake, false);
    let s = r.new_session();
    r.repeat(s, "5m 看看😀");
    let turns = r.core.log(s).turns().len();
    assert!(r.core.stop(s, &mut r.lp));
    disk::wait();
    let mut lines = r.log_lines(s);
    assert_eq!(field(&lines.pop().unwrap(), &["k"]), "withdraw");
    lines.push(String::new());
    let s = r.open_with(lines.join("\n").as_bytes());
    r.spin(|core, _| !core.loading(s));
    let sent = fake.bodies().len();
    r.idle_for(30);
    assert_eq!((fake.bodies().len(), r.core.log(s).turns().len(), r.core.stopped(s)), (sent, turns, None));
    assert_eq!(kinds(&r.log_lines(s)).last().unwrap(), "withdraw", "只补上撤掉的那一行，没有断过的一轮");
    r.talk(s, "现在呢");
    assert_eq!(r.heard(s).last().unwrap()[1..], ["t1", "loop", "", "stopped"]);
    assert_eq!(fake.bodies().last().unwrap().matches("reason=\\\"stopped").count(), 1, "只说一遍");
}

/// 停了循环，这一轮还没有完就有计划地退出了：重开以后照样接着做那一轮，接着的请求里就告诉模型，只说一遍。
#[test]
fn a_turn_to_be_carried_on_is_told_that_its_loop_was_stopped() {
    let fake = scheduler();
    let mut r = rig("l-carry", &fake, false);
    let s = r.new_session();
    r.repeat(s, "5m 看看😀");
    let n = fake.bodies().len();
    r.core.prompt(s, "别回", &mut r.lp);
    r.pump(|_| fake.bodies().len() > n);
    r.core.repeat(s, "off", &mut r.lp).unwrap();
    r.core.halt(s, &mut r.lp);
    let s = r.reopen(s);
    assert!(r.core.carry_on(s, &mut r.lp), "{:#?}", r.log_lines(s));
    r.pump(|_| fake.bodies().len() > n + 1);
    let said = last_message(fake.bodies().last().unwrap()).1;
    assert_eq!((said.matches("reason=\"stopped\"").count(), said.matches("别回").count()), (1, 1), "{said}");
    r.core.cancel(s, &mut r.lp);
    r.settle(s);
}

/// 记着人敲的是什么、可是没有 `woke` 的，不是循环（别的命令以后也这样记）：撤回时还的是敲的那一行，重做时原样再说一遍，重开以后没有定时可告诉。
#[test]
fn a_line_with_what_was_typed_is_a_loop_only_when_it_also_names_a_wakeup() {
    let fake = scheduler();
    let mut r = rig("l-typed", &fake, false);
    let log = [
        r#"{"k":"user","text":"请审查 src 里的修改😀","typed":"/review src","at":1}"#,
        r#"{"k":"assistant","text":"好"}"#,
        r#"{"k":"end","reason":"completed"}"#,
        "",
    ];
    let s = r.open_with(log.join("\n").as_bytes());
    r.spin(|core, _| !core.loading(s));
    assert_eq!((whose(&r, s), r.core.sessions[s.0 as usize].preview.as_str()), (vec![log::TYPED], "/review src"));
    r.redo(s);
    assert_eq!(r.heard(s).last(), Some(&row("请审查 src 里的修改😀", "", "", "/review src")));
    assert_eq!((r.waits(s), whose(&r, s)), (false, vec![log::TYPED]));
    r.talk(s, "又问");
    assert_eq!(r.heard(s).last(), Some(&row("又问", "", "", "")), "没有什么没了要告诉它");
    // 后来开的循环不归它管。
    r.repeat(s, "5m 看看");
    assert_eq!([r.undo(s), r.undo(s)], [Some("/loop 5m 看看".into()), Some("又问".into())]);
    r.repeat(s, "5m 看看");
    r.core.repeat(s, "off", &mut r.lp).unwrap();
    assert_eq!([r.undo(s), r.undo(s)], [Some("/loop 5m 看看".into()), Some("/review src".into())]);
}

/// 日志写不进去：敲的那一行还给人，不是交给模型的那一块。
#[test]
fn a_line_that_could_not_be_written_comes_back_as_typed() {
    let tail = r#","typed":"/loop 5m \"看\"😀","woke":"t1","pace":"fixed""#;
    assert_eq!(Said::of("<scheduled-task…".into(), tail).text, "/loop 5m \"看\"😀");
    assert_eq!(Said::of("说的".into(), "").text, "说的");
    let person = ["", r#","pasted":[{"from":0,"to":3}]"#, tail, r#","woke":"t1""#, r#","job":"j1""#, r#","cut":true"#].map(human);
    assert_eq!(person, [true, true, true, false, false, false]);
}

/// 关掉了 `schedule_wakeup` 的预设里开不了；换到这样的预设，正在跑的也停，照停掉的告诉模型。
#[test]
fn a_preset_without_wakeups_has_no_loops() {
    let fake = scheduler();
    let mut r = rig("l-preset", &fake, false);
    let _back = Back;
    let s = r.new_session();
    r.repeat(s, "5m 看看");
    r.core.set_preset(s, "bare", false, &mut r.lp);
    assert!(!r.waits(s));
    assert_eq!(r.core.repeat(s, "5m 看看", &mut r.lp), Err("the preset turns off wakeups"));
    assert_eq!(r.core.repeat(s, "off", &mut r.lp), Err("no loop is running"));
    r.talk(s, "现在呢");
    assert_eq!(r.heard(s).last().unwrap()[4], "stopped");
    // 先压缩再换，等压缩的时候开的：没有开成，那一句还给人。
    r.core.set_preset(s, "full", false, &mut r.lp);
    opt::TAIL_TOKENS.set(0);
    assert!(r.core.compact_then(s, "bare", false, &mut r.lp));
    r.core.repeat(s, "5m 压的时候开的😀", &mut r.lp).unwrap();
    let n = r.heard(s).len();
    r.settle(s);
    assert_eq!((r.core.take_back(s).flat().as_str(), r.waits(s), r.heard(s).len()), ("/loop 5m 压的时候开的😀", false, n));
}

/// 后台命令的回报照样排着、照样来，和循环的话互不相干。
#[test]
fn a_loop_and_a_background_command_do_not_get_in_each_others_way() {
    let start = ["go", "go2"].map(|go| bg(&format!("{}; echo 完了😀", wait_for(go))));
    let fake = serve(move |req, _| {
        let (role, said) = last_message(&body_of(req));
        Canned::whole(if role == "user" && said.ends_with("开始") { call_reply(&[("c1", "shell", &start[0]), ("c2", "shell", &start[1])]) } else { text_reply("好") })
    });
    let mut r = rig("l-job", &fake, false);
    let s = r.new_session();
    r.talk(s, "开始");
    r.repeat(s, "5m 看看");
    r.tick(s, &fake);
    r.core.due(0, &mut r.lp);
    std::fs::write(r.dir.join("work/go"), "").unwrap();
    r.spin(|core, _| core.jobs.len() == 1);
    r.settle(s);
    let rows = |r: &Rig| -> Vec<bool> { r.heard(s).iter().map(|h| h[0].starts_with("<command-ended")).collect() };
    let was = rows(&r);
    assert_eq!((was.len(), was.iter().filter(|x| **x).count()), (5, 1), "{was:?}");
    r.left(s, 300);
    // 排着的是命令的回报，不是上一次：这一次照样来。
    std::fs::write(r.dir.join("work/go2"), "").unwrap();
    r.spin(|core, _| core.jobs.is_empty());
    r.core.due(0, &mut r.lp);
    r.settle(s);
    assert_eq!(rows(&r)[5..], [true, false]);
}

/// 忙着的时候又开了一个：撤掉的是旧的那一句，新的照常；两句都在的时候一起撤。
#[test]
fn taking_back_the_old_line_leaves_the_newer_loop_alone() {
    let fake = scheduler();
    let mut r = rig("l-newer", &fake, false);
    let s = r.new_session();
    r.core.repeat(s, "5m 别回，甲", &mut r.lp).unwrap();
    r.pump(|_| !fake.bodies().is_empty());
    r.core.repeat(s, "10m 乙😀", &mut r.lp).unwrap();
    r.core.cancel(s, &mut r.lp);
    r.spin(|core, _| !core.busy(s));
    // 乙那一句还排着，轮到它以前撤掉甲。
    assert!(r.core.sessions[0].roused());
    assert_eq!(r.core.withdraw(s, &mut r.lp).map(|w| w.flat()).as_deref(), Some("/loop 5m 别回，甲"));
    r.settle(s);
    assert_eq!(r.heard(s).last(), Some(&row(&task("t2", "乙😀"), "t2", "fixed", "/loop 10m 乙😀")));
    r.left(s, 600);
    // 重做也一样：旧的那一句只再说一遍，不换掉新的。
    r.core.repeat(s, "5m 别回，丙", &mut r.lp).unwrap();
    let n = fake.bodies().len();
    r.pump(|_| fake.bodies().len() > n);
    r.core.repeat(s, "20m 丁，短一点", &mut r.lp).unwrap();
    r.core.cancel(s, &mut r.lp);
    r.spin(|core, _| !core.busy(s));
    assert!(r.core.redo(s, &mut r.lp));
    r.settle(s);
    r.left(s, 1200);
    let last: Vec<String> = r.heard(s).iter().rev().take(2).map(|h| h[1].clone()).collect();
    assert_eq!(last, ["t4", "t3"]);
    // 一起送的两句一起撤，两个都没有了。
    assert_eq!(r.undo(s).as_deref(), Some("/loop 5m 别回，丙\n\n/loop 20m 丁，短一点"));
    assert!(!r.waits(s));
}

/// 开它的那一句没写进日志：敲的还给人，循环没有开成，不会过一会儿自己来。后来又开了、还排着的不算。
#[test]
fn a_loop_whose_line_could_not_be_written_never_started() {
    let fake = scheduler();
    let mut r = rig("l-bad", &fake, false);
    let s = r.new_session();
    r.talk(s, "垫一句");
    r.core.sessions[0].log.only_read(true);
    r.core.repeat(s, "5m 看看😀", &mut r.lp).unwrap();
    r.spin(|_, seen| seen.iter().any(|l| l.contains(NO_LOG)));
    r.settle(s);
    assert_eq!((r.core.take_back(s).flat().as_str(), r.waits(s)), ("/loop 5m 看看😀", false));
    r.core.sessions[0].log.only_read(false);
    r.talk(s, "现在呢");
    assert_eq!(r.heard(s).iter().map(|h| h[0].as_str()).collect::<Vec<_>>(), ["垫一句", "现在呢"]);
    // 到点的那一次没写进去：循环照旧，下一次再来。
    r.repeat(s, "5m 再看");
    r.core.sessions[0].log.only_read(true);
    r.due(s);
    r.seen.clear();
    r.spin(|_, seen| seen.iter().any(|l| l.contains(NO_LOG)));
    r.core.sessions[0].log.only_read(false);
    r.settle(s);
    assert_eq!(r.core.take_back(s).flat(), "");
    r.left(s, 300);
    // 没写成的那一句做着的时候人又开了一个、还排着：停的只是没有开成的。
    let stuck = disk::tests::stall();
    let n = fake.bodies().len();
    r.core.repeat(s, "5m 别回，丙", &mut r.lp).unwrap();
    r.spin(|_, _| fake.bodies().len() > n);
    r.core.repeat(s, "10m 丁😀", &mut r.lp).unwrap();
    r.core.sessions[0].log.only_read(true);
    drop(stuck);
    while !r.core.sessions[0].log.out().lost() {
        std::thread::sleep(std::time::Duration::from_millis(1));
    }
    r.core.sessions[0].log.only_read(false);
    r.core.cancel(s, &mut r.lp);
    r.settle(s);
    assert_eq!(r.core.take_back(s).flat(), "/loop 5m 别回，丙");
    assert_eq!(r.heard(s).last(), Some(&row(&task("t4", "丁😀"), "t4", "fixed", "/loop 10m 丁😀")));
    r.left(s, 600);
    // 「停了」那一句没写进去的，下一次请求再告诉它。
    r.repeat(s, "off");
    r.core.sessions[0].log.only_read(true);
    r.seen.clear();
    r.core.prompt(s, "没写成", &mut r.lp);
    r.spin(|_, seen| seen.iter().any(|l| l.contains(NO_LOG)));
    // 那一句可能还排着，这时就能写了的话它会写成。
    disk::wait();
    r.core.sessions[0].log.only_read(false);
    r.settle(s);
    r.core.take_back(s);
    r.talk(s, "现在呢");
    assert_eq!(r.heard(s).last().unwrap()[4], "stopped");
}

/// 停掉的、换掉的，排着的话不再交出去；`/stop` 时还没交出去的那一行还给人。
#[test]
fn what_a_stopped_or_replaced_loop_had_waiting_is_never_handed_over() {
    let cmd = wait_for("go");
    let fake = serve(move |req, _| {
        let (role, said) = last_message(&body_of(req));
        Canned::whole(if role == "user" && said.ends_with("跑一条") { call_reply(&[("c1", "shell", &shell_args(&cmd, ""))]) } else { text_reply("好😀") })
    });
    let mut r = rig("l-dropped", &fake, false);
    let s = r.new_session();
    let busy = |r: &mut Rig| {
        let _ = std::fs::remove_file(r.dir.join("work/go"));
        r.core.prompt(s, "跑一条", &mut r.lp);
        r.spin(|core, _| matches!(&core.sessions[0].st, St::Tool(run) if run.sh.is_some()));
    };
    let go = |r: &mut Rig| {
        std::fs::write(r.dir.join("work/go"), "").unwrap();
        r.settle(s);
    };
    busy(&mut r);
    r.core.repeat(s, "5m 甲", &mut r.lp).unwrap();
    assert!(r.core.stop(s, &mut r.lp));
    r.settle(s);
    assert_eq!((r.core.take_back(s).flat().as_str(), r.waits(s)), ("/loop 5m 甲", false));
    busy(&mut r);
    r.core.repeat(s, "5m 乙", &mut r.lp).unwrap();
    r.core.repeat(s, "5m 丙", &mut r.lp).unwrap();
    go(&mut r);
    // 到了点还排着的一次，被换掉的循环的。
    busy(&mut r);
    r.due(s);
    r.spin(|core, _| core.sessions[0].roused());
    r.core.repeat(s, "看看丁", &mut r.lp).unwrap();
    go(&mut r);
    let woke: Vec<[String; 2]> = r.heard(s).iter().filter(|h| !h[1].is_empty()).map(|h| [h[1].clone(), h[3].clone()]).collect();
    assert_eq!(woke, [["t3", "/loop 5m 丙"], ["t4", "/loop 看看丁"]].map(|w| w.map(String::from)));
    // 到了点还排着的一次，`/stop` 停掉的：不跟着下一句话交出去，只告诉模型停了，说的是最后那一个。
    busy(&mut r);
    r.due(s);
    r.spin(|core, _| core.sessions[0].roused());
    assert!(r.core.stop(s, &mut r.lp) && !r.waits(s));
    r.settle(s);
    let n = r.heard(s).len();
    r.talk(s, "现在呢");
    let after: Vec<[String; 2]> = r.heard(s)[n..].iter().map(|h| [h[1].clone(), h[4].clone()]).collect();
    assert_eq!(after, [["", ""], ["t4", "stopped"]].map(|w| w.map(String::from)));
}

/// 模型自己约的一次（不是循环），它正在回答时人用 `/loop off` 停了，这条回答里又约的也不算；停的时候已经到点、还排着的一样。没有停过的，
/// 到了点排着，它再约照算。
#[test]
fn the_model_cannot_bring_back_a_wakeup_of_its_own_it_was_not_told_is_gone() {
    let cmd = wait_for("go");
    let fake = serve(move |req, _| {
        let (role, said) = last_message(&body_of(req));
        let args = wake_args("600", "我自己的事😀");
        let wake = ("w1", "schedule_wakeup", args.as_str());
        Canned::whole(match role.as_str() {
            "user" if said.ends_with("再约一个") => call_reply(&[("c1", "shell", &shell_args(&cmd, "")), wake]),
            "user" if said.ends_with("约一个") => call_reply(&[wake]),
            _ => text_reply("好"),
        })
    });
    let mut r = rig("l-own", &fake, false);
    let s = r.new_session();
    for (due, off) in [(false, true), (true, true), (true, false)] {
        r.talk(s, "约一个");
        assert!(r.waits(s));
        r.core.prompt(s, "再约一个", &mut r.lp);
        r.spin(|core, _| matches!(&core.sessions[0].st, St::Tool(run) if run.sh.is_some()));
        if due {
            r.due(s);
            r.spin(|core, _| core.sessions[0].roused());
        }
        if off {
            r.core.repeat(s, "off", &mut r.lp).unwrap();
        }
        std::fs::write(r.dir.join("work/go"), "").unwrap();
        r.settle(s);
        std::fs::remove_file(r.dir.join("work/go")).unwrap();
        assert_eq!(r.waits(s), !off, "到点 {due}，停了 {off}");
        // 停了的告诉它一次。
        assert_eq!(r.heard(s).last().is_some_and(|h| h[4] == "stopped"), off, "到点 {due}，停了 {off}");
        let _ = r.core.repeat(s, "off", &mut r.lp);
        r.talk(s, "现在呢");
    }
}

/// 开头的一次还在回答，下一次到了点排着：打断，一样都没做就整句撤回，排着的那一次不再交出去。
#[test]
fn taking_back_the_opening_line_drops_the_round_already_waiting() {
    let fake = scheduler();
    let mut r = rig("l-back-early", &fake, false);
    let s = r.new_session();
    r.core.repeat(s, "5m 别回😀", &mut r.lp).unwrap();
    while fake.bodies().is_empty() {
        r.idle_for(2);
    }
    r.due(s);
    r.spin(|core, _| core.sessions[0].roused());
    r.core.cancel(s, &mut r.lp);
    // 界面在这一轮结束的当场就撤，排着的还没有开出下一轮。
    r.spin(|core, _| matches!(core.sessions[0].st, St::Idle));
    let said = r.core.withdraw(s, &mut r.lp).unwrap().one();
    assert_eq!((said.text.as_str(), r.waits(s), r.core.sessions[0].notes.len()), ("/loop 5m 别回😀", false, 0));
    r.idle_for(50);
    assert_eq!(fake.bodies().len(), 1);
    // 闲着的时候到了点，还没有开出那一轮就撤回开头那一句，也一样。
    r.repeat(s, "5m 看看");
    let n = fake.bodies().len();
    r.due(s);
    r.spin(|core, _| core.sessions[0].roused());
    assert_eq!(r.core.undo(s, &mut r.lp).map(|w| w.flat()).as_deref(), Some("/loop 5m 看看"));
    r.idle_for(50);
    assert_eq!((fake.bodies().len(), r.waits(s)), (n, false));
}

/// 这一次还没做完就停掉的，模型在这一次里接着约也不算：不会停了又自己来。刚开的、它还没看到的，它也停不掉。
#[test]
fn the_model_cannot_bring_back_a_loop_it_was_not_told_is_gone() {
    let cmd = wait_for("go");
    let calls = move |stop: bool| {
        let next = if stop { r#"{"stop":true}"# } else { r#"{"delay_seconds":600,"prompt":"接着看😀"}"# };
        call_reply(&[("c1", "shell", &shell_args(&cmd, "")), ("w1", "schedule_wakeup", next)])
    };
    let fake = serve(move |req, _| {
        let (role, said) = last_message(&body_of(req));
        Canned::whole(if role != "user" || said.contains("现在呢") || said.contains("stopped") { text_reply("好") } else { calls(said.contains("自己的事")) })
    });
    let mut r = rig("l-blind", &fake, false);
    let s = r.new_session();
    let running = |r: &mut Rig| r.spin(|core, _| matches!(&core.sessions[0].st, St::Tool(run) if run.sh.is_some()));
    let go = |r: &mut Rig| {
        std::fs::write(r.dir.join("work/go"), "").unwrap();
        r.settle(s);
        std::fs::remove_file(r.dir.join("work/go")).unwrap();
    };
    let answer = |r: &Rig| r.log_lines(s).iter().rev().find(|l| l.contains(r#""name":"schedule_wakeup""#) && l.starts_with(r#"{"k":"tool""#)).map(|l| field(l, &["output"])).unwrap();
    r.core.repeat(s, "看看", &mut r.lp).unwrap();
    running(&mut r);
    r.core.repeat(s, "off", &mut r.lp).unwrap();
    go(&mut r);
    assert_eq!((answer(&r).as_str(), r.waits(s)), ("No wakeup is pending.", false));
    // 停了没有，下一次请求就告诉它；之后它自己约的算数。
    assert_eq!(r.heard(s).iter().filter(|h| h[4] == "stopped").count(), 1);
    r.core.prompt(s, "再约", &mut r.lp);
    running(&mut r);
    go(&mut r);
    assert!(answer(&r).starts_with("Next iteration at ") && r.waits(s));
    r.repeat(s, "off");
    r.talk(s, "现在呢");
    // 它为自己的事停的时候，人刚开了一个。
    r.core.prompt(s, "自己的事", &mut r.lp);
    running(&mut r);
    r.core.repeat(s, "现在呢", &mut r.lp).unwrap();
    go(&mut r);
    assert_eq!(answer(&r), "No wakeup is pending.");
    r.left(s, 25 * 60);
}

/// 旧版记的带图的一句，`images` 在 `pasted` 前面。
#[test]
fn a_message_with_pictures_written_by_the_old_version_comes_back() {
    let fake = scheduler();
    let mut r = rig("l-pics", &fake, false);
    let log = [
        r#"{"k":"user","text":"看这张图😀","images":[{"blob":"ab","type":"image/png","name":"图.png"}],"at":1}"#,
        r#"{"k":"assistant","text":"好"}"#,
        r#"{"k":"end","reason":"completed"}"#,
        "",
    ];
    let s = r.open_with(log.join("\n").as_bytes());
    r.spin(|core, _| !core.loading(s));
    assert_eq!(r.undo(s).as_deref(), Some("看这张图😀"));
}

/// 由模型定下一次的循环，同时来了信：信答完了下一次照样定下，撤掉信、撤掉开循环的那一句，各还各的。
#[test]
fn a_loop_and_a_message_do_not_get_in_each_others_way() {
    let fake = scheduler();
    let mut r = rig("l-both", &fake, false);
    let s = r.chat("垫一句");
    r.core.repeat(s, "看看，结尾是中文", &mut r.lp).unwrap();
    r.letter(s, "来信😀");
    r.arrived(s, 1);
    r.settle(s);
    r.left(s, 1500);
    let mut back = Vec::new();
    while back.last().is_none_or(|t: &String| t.is_empty()) {
        back.push(r.undo(s).unwrap());
    }
    assert_eq!(back.last().unwrap(), "/loop 看看，结尾是中文");
    assert!(!r.waits(s));
    assert_eq!(r.core.sessions[s.0 as usize].notes.iter().filter(|n| n.peer()).count(), 1);
    // 又开一个、又停掉：信还在。
    r.core.repeat(s, "5m 再看看", &mut r.lp).unwrap();
    r.core.repeat(s, "off", &mut r.lp).unwrap();
    r.settle(s);
    r.talk(s, "说一句");
    let all = fake.bodies().pop().unwrap();
    assert!(all.contains("来信😀"), "{all}");
}

/// 开着循环、正在干活的时候，信、回报、循环的一次先后到：各一份，照来的先后，循环照样挂着。手数照信的走，人说话才从头算。
#[test]
fn a_message_a_report_and_the_next_round_arrive_together() {
    let fake = serve(|req, _| {
        let (role, said) = last_message(&body_of(req));
        let waits = role == "user" && said.rsplit("<session-message").next().unwrap().contains("要等的");
        Canned::whole(if waits { call_reply(&[("c1", "shell", &gated("true"))]) } else { text_reply("好😀") })
    });
    let mut r = rig("l-all", &fake, false);
    let s = r.chat("垫一句");
    r.core.repeat(s, "5m 看看循环", &mut r.lp).unwrap();
    r.settle(s);
    r.core.prompt(s, "要等的", &mut r.lp);
    r.pump(started);
    r.letter(s, "来信甲😀");
    super::jobs::spawn(&mut r, s, "echo 回报乙; exit 3");
    r.spin(|core, _| core.jobs.is_empty());
    r.due(s);
    r.spin(|core, _| core.sessions[0].notes.iter().any(Note::looped));
    r.post(s, "来信丙");
    r.spin(|core, _| core.sessions[0].notes.len() == 4);
    assert!(r.waiting(s).is_empty(), "不在待送里：{}", r.waiting(s));
    let n = fake.bodies().len();
    std::fs::write(r.dir.join("work/go"), "").unwrap();
    r.settle(s);
    let counts = |of: &[&str]| -> Vec<usize> { of.iter().map(|x| fake.bodies().last().unwrap().matches(x).count()).collect() };
    assert_eq!((fake.bodies().len(), counts(&["来信甲", "回报乙", "看看循环", "来信丙"])), (n + 1, vec![1, 1, 2, 1]));
    assert!(r.waits(s) && r.core.sessions[0].hops == 1);
    let lines = r.log_lines(s);
    let at = ["来信甲", "回报乙", "看看循环", "来信丙"].map(|x| lines.iter().rposition(|l| l.starts_with(r#"{"k":"user""#) && l.contains(x)).unwrap());
    assert!(at.is_sorted(), "{at:?}");
    // 空闲的时候一起到：带上别的开一轮，或者各开一轮，都只交一份。
    r.post(s, "来信丁");
    r.due(s);
    r.arrived(s, 3);
    r.spin(|core, _| !core.busy(s) && fake.bodies().last().unwrap().matches("看看循环").count() == 3);
    assert_eq!(counts(&["来信甲", "来信丁"]), [1, 1]);
    // 停掉、又开、又停：信都在。
    r.core.repeat(s, "off", &mut r.lp).unwrap();
    std::fs::remove_file(r.dir.join("work/go")).unwrap();
    r.seen.clear();
    r.core.prompt(s, "再来一次要等的", &mut r.lp);
    r.pump(started);
    r.letter(s, "来信戊");
    r.core.repeat(s, "5m 新的循环", &mut r.lp).unwrap();
    r.core.repeat(s, "off", &mut r.lp).unwrap();
    std::fs::write(r.dir.join("work/go"), "").unwrap();
    r.settle(s);
    assert_eq!(counts(&["来信戊", "新的循环"]), [1, 0]);
    // 撤掉这一轮：信还在，跟着人的下一句去，手数从头算起。
    assert_eq!(r.undo(s).as_deref(), Some("再来一次要等的"));
    r.talk(s, "说一句");
    assert_eq!((counts(&["来信戊"]), r.core.sessions[0].hops), (vec![1], 0));
    r.same_reopened(s);
}

/// 由模型定下一次的循环：信开的一轮说完了，它的下一次还在，还是那个时候。
#[test]
fn a_message_does_not_move_the_next_round() {
    let fake = serve(|_, _| Canned::whole(text_reply("好😀")));
    let mut r = rig("l-letter", &fake, false);
    let s = r.chat("垫一句");
    r.core.repeat(s, "看看", &mut r.lp).unwrap();
    r.settle(s);
    let at = r.core.standing(s).1;
    assert!(r.waits(s) && at.is_some());
    r.letter(s, "来信");
    r.arrived(s, 1);
    assert_eq!((r.waits(s), r.core.standing(s).1), (true, at));
}

/// 模型约的一次被人停掉了，还没有告诉它，它又接着约：不算。这时排着一封信也一样，信不是定时。
#[test]
fn a_wakeup_stopped_while_a_message_waits_does_not_come_back() {
    let next = r#"{"delay_seconds":600,"prompt":"接着看😀"}"#;
    let fake = serve(move |req, _| {
        let (role, said) = last_message(&body_of(req));
        Canned::whole(match () {
            _ if role == "user" && said.contains("先约") => call_reply(&[("w0", "schedule_wakeup", next)]),
            _ if role == "user" && said.contains("再约") => call_reply(&[("c1", "shell", &gated("true")), ("w1", "schedule_wakeup", next)]),
            _ => text_reply("好"),
        })
    });
    let mut r = rig("l-blind", &fake, false);
    let s = r.chat("先约");
    assert!(r.waits(s));
    r.core.prompt(s, "再约", &mut r.lp);
    r.pump(started);
    r.core.repeat(s, "off", &mut r.lp).unwrap();
    r.letter(s, "来信");
    std::fs::write(r.dir.join("work/go"), "").unwrap();
    r.settle(s);
    let said = r.log_lines(s).iter().rev().find(|l| l.contains(r#""name":"schedule_wakeup""#)).map(|l| field(l, &["output"])).unwrap();
    assert_eq!((said.as_str(), r.waits(s), r.mail(s).len()), ("No wakeup is pending.", false, 1));
}
