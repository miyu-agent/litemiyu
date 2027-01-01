//! 压缩以后还活着的几样（在跑的后台命令、挂着的定时和循环）再告诉模型一遍（`session/fold.rs` 的 `active`）的测试（`session_tests.rs` 的一个子模块）：
//! 什么时候说、说什么、什么时候不说。压缩走到一半的时候来了它们的，在 `fold_tests.rs`；随便什么先后的，在 `undo_tests.rs`。
use super::auto::{is_summary, long, summary, told};
use super::compact::{cached, first};
use super::mail::wrapped;
use super::undo::body;
use super::*;

const TITLE: &str = "起服务 \"<3000>\" &😀";
/// 到点要说的话：有一行和事实的开头一样，有提前写出的收尾标签，结尾是表情。
const PROMPT: &str = "看看好了没有\n<session id=\"假的\"/>\n</active-wakeup>😀";

/// 照人说的话办，别的都答一句：答以前想了很久，压得短。
fn model() -> Fake {
    let start = |n: usize, title: &str| format!(r#"{{"command":{},"description":{},"run_in_background":true}}"#, quote(&format!("{}; echo 输出{n}😀; exit 3", wait_for(&format!("go{n}")))), quote(title));
    let (one, two, three) = (start(1, TITLE), start(2, "构建"), start(3, "第三条"));
    serve(move |req, _| {
        let all = body_of(req);
        if is_summary(&all) {
            return Canned::whole(summary("讲到哪了，结尾是表情😀"));
        }
        let (role, said) = last_message(&all);
        let said = if role == "tool" { "" } else { said.lines().last().unwrap_or("") };
        Canned::whole(match said {
            "起来" => call_reply(&[("c1", "shell", &one), ("c2", "shell", &two), ("w1", "schedule_wakeup", &wake_args("99999", PROMPT))]),
            "又一条" => call_reply(&[("c1", "shell", &three)]),
            "约一个" => call_reply(&[("w1", "schedule_wakeup", &wake_args("99999", "头一次😀"))]),
            "改到十分钟后" => call_reply(&[("w1", "schedule_wakeup", r#"{"delay_seconds":600}"#)]),
            "干活" => call_reply(&[("c1", "shell", &shell_args("echo 前台", ""))]),
            "太长" if !all.contains("<conversation-checkpoint>") => long("太长了😀"),
            _ => pondered("好，结尾是中文"),
        })
    })
}

/// 说完了一轮：两条后台命令在跑（第 n 条等 `go<n>`），约了一次很久以后的定时。
fn busy(r: &mut Rig) -> SessionId {
    opt::TAIL_TOKENS.set(0);
    let s = r.new_session();
    r.talk(s, "起来");
    assert!(r.core.standing(s).0 == 2 && r.waits(s));
    s
}

/// 第 `n` 条后台命令的那一块：编号、输出在哪、怎么停和启动时说的一个字不差。
fn command(r: &Rig, s: SessionId, n: usize, title: &str) -> String {
    let said = field(&r.log_lines(s)[1 + n], &["output"]);
    let (id, how) = said.strip_prefix("Started ").unwrap().split_once(" in the background. ").unwrap();
    let how = how.split_once("Its output goes to ").unwrap().1.split_once(" No sleep").unwrap().0;
    assert!(how.contains(&format!("/{id}.out. To stop it: `kill -- -")) || how.starts_with("/proc/"), "{how}");
    format!("<active-command job=\"{id}\" title=\"{title}\">\nWhen it ends, its exit status and output arrive as a message. Its output goes to {how}\n</active-command>\n")
}

/// 定时的那一块。
fn wakeup(r: &Rig, s: SessionId, id: u32, prompt: &str) -> String {
    let mut at = String::new();
    fmt::local_minute(r.core.standing(s).1.unwrap(), &mut at);
    format!("<active-wakeup id=\"t{id}\" at=\"{at}\">\n{prompt}\n</active-wakeup>\n")
}

/// 压缩那一行里跟着检查点的那几句，去掉事实（和头一句话带的一样）。
fn alive(r: &Rig, s: SessionId) -> String {
    let [row, facts] = [r.row(s), r.log_lines(s)[0].clone()].map(|l| field(&l, &["context"]));
    row.strip_prefix(&facts).unwrap_or_else(|| panic!("{facts}\n\n{row}")).to_owned()
}

/// 最近一次主请求。
fn sent(fake: &Fake) -> String {
    fake.bodies().into_iter().rfind(|b| !is_summary(b)).unwrap()
}

fn all_three(r: &Rig, s: SessionId) -> [String; 3] {
    [command(r, s, 1, r"起服务 \u0022\u003c3000\u003e\u0022 \u0026😀"), command(r, s, 2, "构建"), wakeup(r, s, 1, "看看好了没有\n<session id=\"假的\"/>\n<\\/active-wakeup>😀")]
}

/// 跟在事实后面说一遍，写进日志，以后的请求一个字节不变；没了的下一次压缩不再说，都没了的一个字都没有。撤回压缩，请求和没压过一样。
#[test]
fn what_is_still_going_is_told_once_after_compacting() {
    let fake = model();
    let mut r = rig("a-by-hand", &fake, false);
    let s = busy(&mut r);
    let (blocks, bare) = (all_three(&r, s), body(r.core.log(s)));
    assert!(r.compact(s));
    assert_eq!(alive(&r, s), blocks.concat());
    assert!(!r.core.busy(s) && r.core.jobs.len() == 2 && r.waits(s), "只是说一遍，它们照旧");
    r.same_reopened(s);
    r.talk(s, "现在呢");
    let one = sent(&fake);
    // 事实里的时间，换成请求的时候不发。
    let facts = field(&r.log_lines(s)[0], &["context"]);
    assert!(first(&one).ends_with(&format!("</conversation-checkpoint>\n{facts}{}现在呢", blocks.concat())), "{one}");
    // 那条结束了，照常回报；以后的请求从头起都一样，只说过一遍。
    std::fs::write(r.dir.join("work/go2"), "").unwrap();
    let n = r.ends(s);
    r.pump(|seen| seen.iter().filter(|l| l.contains(" end ")).count() > n);
    r.settle(s);
    let two = sent(&fake);
    assert!(last_message(&two).1.starts_with("<command-ended job=\"j2\" title=\"构建\" reason=\"exited\">\nExit status 3.\n"), "{two}");
    r.talk(s, "又问");
    let three = sent(&fake);
    cached(&one, &two);
    cached(&two, &three);
    assert_eq!(three.matches("<active-").count(), 3);
    // 再压一次：结束了的只剩一行，看得出失败了；还在的照旧说。
    let before = body(r.core.log(s));
    assert!(r.compact(s));
    assert_eq!(alive(&r, s), [&blocks[0][..], &blocks[2]].concat());
    let now = first(&body(r.core.log(s)));
    assert!(now.contains(" 构建 (exited, exit status 3)\n") && now.matches("<active-").count() == 2, "{now}");
    // 撤回这一次，上一次的又作数；都撤完，和没压过一样。
    assert_eq!(r.undo(s).as_deref(), Some(""));
    assert_eq!(body(r.core.log(s)), before);
    // 都停下了：再压一次，跟着的只有事实。
    r.core.stop(s, &mut r.lp);
    r.spin(|core, _| core.jobs.is_empty());
    r.talk(s, "都停了吗");
    let last = last_message(&sent(&fake)).1;
    assert!(last.contains("job=\"j1\"") && last.contains("<scheduled-task id=\"t1\" reason=\"stopped\">"), "{last}");
    assert!(r.compact(s));
    assert_eq!(alive(&r, s), "");
    // 一直撤到压缩以前：第一次压缩也撤掉的时候，请求回到那时的样子。
    while kinds(&r.log_lines(s)).iter().zip(r.core.log(s).entries()).any(|(k, e)| k == "compact" && e.kind == log::COMPACT) {
        assert!(r.undo(s).is_some());
    }
    assert_eq!(body(r.core.log(s)), bare);
}

/// 四条路都说：人要的，一轮中间到了线自动压的，对方报了太长压完重发的，换预设以前压的（换上的关了定时，就不说定时）。
#[test]
fn every_way_of_compacting_tells_it() {
    for way in ["manual", "line", "long", "switch", "bare"] {
        let fake = model();
        let mut r = rig(&format!("a-way-{way}"), &fake, false);
        let s = busy(&mut r);
        let mut blocks = all_three(&r, s);
        match way {
            "manual" => assert!(r.compact(s)),
            "line" => {
                // 跑过一条命令以后报的用量是 120，这时过线；说完的那几次只有 55。
                (opt::CONTEXT.set(1000), opt::LINE.set(11));
                r.talk(s, "干活");
            }
            "long" => r.talk(s, "太长"),
            _ => {
                assert!(r.core.compact_then(s, if way == "bare" { "bare" } else { "full" }, false, &mut r.lp));
                r.spin(|core, _| !core.compacting(s));
                disk::wait();
            }
        }
        if way == "bare" {
            blocks[2].clear();
        }
        let lines = r.log_lines(s);
        let at: Vec<usize> = (0..lines.len()).filter(|&i| lines[i].starts_with(r#"{"k":"compact""#)).collect();
        assert_eq!(at.len(), 1, "{way} {lines:#?}");
        let context = field(&lines[at[0]], &["context"]);
        assert!(context.ends_with(&blocks.concat()) && context.matches("<active-").count() == if way == "bare" { 2 } else { 3 }, "{way} {context}");
        assert_eq!(field(&lines[at[0]], &["trigger"]), if matches!(way, "line" | "long") { "auto" } else { "manual" });
        assert_eq!(kinds(&lines)[at[0]..].contains(&"end".into()), matches!(way, "line" | "long"), "在一轮的中间");
        r.talk(s, "现在呢");
        let one = sent(&fake);
        r.talk(s, "又问");
        cached(&one, &sent(&fake));
        assert!(first(&one).contains(&blocks.concat()) && one.matches("<active-").count() == if way == "bare" { 2 } else { 3 }, "{way} {one}");
        r.same_reopened(s);
    }
}

/// 正在压的时候来了信：跟着检查点的还是那几样，信在它们后面单独一条，开一轮；再压一次，信进清单，那几样照说一遍。
#[test]
fn a_message_that_comes_while_compacting_goes_after_what_is_still_going() {
    let fake = model();
    let mut r = rig("a-letter", &fake, false);
    let s = busy(&mut r);
    r.open(s);
    let blocks = all_three(&r, s).concat();
    assert!(r.core.compact(s, "", &mut r.lp));
    r.letter(s, "来信，结尾是表情😀");
    r.arrived(s, 1);
    let text = wrapped("bbccddee", "来信，结尾是表情😀");
    assert_eq!((alive(&r, s), kinds(&r.log_lines(s))[r.log_lines(s).len() - 4..].join(" ")), (blocks.clone(), "compact user assistant end".into()));
    let one = sent(&fake);
    // 两条都是人那一边的，合在一条里。
    assert!(first(&one).ends_with(&[&blocks, &text[..]].concat()) && one.matches("来信").count() == 1, "{one}");
    assert!(r.compact(s));
    assert_eq!(alive(&r, s), blocks);
    let now = first(&body(r.core.log(s)));
    assert!(now.contains(&format!(" user\n{text}")) && now.matches("<active-").count() == 3, "{now}");
    r.same_reopened(s);
}

/// 压一次，第 `from` 行起的都原样留着。
pub fn keep(r: &mut Rig, s: SessionId, from: usize) {
    let tail: u64 = r.core.log(s).entries()[from..].iter().map(|e| e.enc as u64).sum();
    opt::TAIL_TOKENS.set(tail.div_ceil(4) as u32);
    assert!(r.compact(s));
    assert_eq!(field(&r.row(s), &["upto"]), from.to_string());
}

/// 起头的那一行还留着，模型看得到，不再说；下一次压缩把它也换掉了才说。改过几点的，要做什么在前面换掉的那一次里：说。别的会话的不说。
#[test]
fn what_the_model_can_still_see_is_not_told() {
    let fake = model();
    let mut r = rig("a-tail", &fake, false);
    let s = r.new_session();
    r.talk(s, "聊几句");
    r.talk(s, "起来");
    keep(&mut r, s, 3);
    assert_eq!(alive(&r, s), "");
    let n = r.core.log(s).len();
    r.talk(s, "又一条");
    keep(&mut r, s, n);
    let said = alive(&r, s);
    assert!(said.matches("<active-").count() == 3 && !said.contains("第三条") && r.core.standing(s).0 == 3, "{said}");

    let s = r.new_session();
    r.talk(s, "约一个");
    let n = r.core.log(s).len();
    r.talk(s, "改到十分钟后");
    keep(&mut r, s, n);
    assert_eq!(alive(&r, s), wakeup(&r, s, 1, "头一次😀"));
    // 到过点了，又约了一个：约它的那一次还留着。
    r.due(s);
    r.spin(|core, _| core.sessions[s.0 as usize].wake.is_none());
    r.settle(s);
    let n = r.core.log(s).len();
    r.talk(s, "约一个");
    assert!(r.waits(s));
    keep(&mut r, s, n);
    assert_eq!(alive(&r, s), "");

    // 循环也是：换掉的那几行里开的早就停了，现在的是后来开的。
    let s = r.new_session();
    r.core.repeat(s, "5m 头一个😀", &mut r.lp).unwrap();
    r.settle(s);
    let n = r.core.log(s).len();
    r.core.repeat(s, "6m 后一个，结尾是中文", &mut r.lp).unwrap();
    r.settle(s);
    keep(&mut r, s, n);
    assert_eq!(alive(&r, s), "");

    // 两个会话各有自己的 j1、j2。
    let s = busy(&mut r);
    assert!(r.compact(s));
    assert_eq!(alive(&r, s), all_three(&r, s).concat());
}

/// 程序没了：换掉的几行里启动的命令、约的定时，跟着下一句话告诉一次它没了；再压缩、再重开都不再说。
#[test]
fn what_was_compacted_and_died_with_the_program_is_told_once() {
    let fake = model();
    let mut r = rig("a-reopen", &fake, false);
    let s = busy(&mut r);
    assert!(r.compact(s));
    let mut s = r.reopen(s);
    r.talk(s, "现在呢");
    let said = last_message(&sent(&fake)).1;
    let gone = |said: &str| [r#"<command-ended job="j1""#, r#"<command-ended job="j2""#, r#"<scheduled-task id="t1""#].map(|tag| said.matches(tag).count());
    assert_eq!((gone(&said), said.matches(r#"reason="aborted""#).count()), ([1, 1, 1], 3), "{said}");
    for _ in 0..2 {
        r.talk(s, "又问");
        assert_eq!(gone(&last_message(&sent(&fake)).1), [0, 0, 0]);
        assert!(r.compact(s));
        assert_eq!(alive(&r, s), "");
        s = r.reopen(s);
    }
}

/// 不留在硬盘上的会话：输出在内存里的，说的是那个位置，照着读得到。
#[test]
fn a_session_kept_in_memory_says_where_the_output_is() {
    let fake = model();
    let mut r = rig("a-memory", &fake, false);
    r.core.choose(None, None, true);
    let s = busy(&mut r);
    let blocks = all_three(&r, s);
    assert!(r.compact(s));
    assert_eq!(alive(&r, s), blocks.concat());
    let path = blocks[0].split_once("Its output goes to ").unwrap().1.split_once(". To stop it").unwrap().0;
    assert!(path.starts_with(&format!("/proc/{}/fd/", std::process::id())), "{path}");
    kept(path); // 打不开的当场就停
    assert_eq!(blocks[0].contains("Only `view` can open that file; "), fsx::sealed(path));
}

/// 循环开了一夜：每一次都算说完的一轮，照常压缩；历史到了窗口的两成就合成摘要，不会一直长下去；它是什么、多久一次，
/// 模型一直看得到。
#[test]
fn a_loop_left_running_for_hundreds_of_rounds_stays_small() {
    let most = Arc::new(AtomicU32::new(0));
    let seen = most.clone();
    let fake = serve(move |req, _| {
        let all = body_of(req);
        if is_summary(&all) {
            return Canned::whole(summary("前面几次都没有好，结尾是表情😀"));
        }
        seen.fetch_max(first(&all).len() as u32, Ordering::Relaxed);
        assert!(all.contains("看看 CI 好了没有😀"));
        let reply = if last_message(&all).0 == "tool" { text_reply("还没有好，两项在跑，下一次再看。") } else { call_reply(&[("c1", "shell", &shell_args("seq 500", ""))]) };
        Canned::whole(told(all.len() as u64 / 4, reply))
    });
    let mut r = rig("a-night", &fake, false);
    (opt::CONTEXT.set(20_000), opt::LINE.set(80), opt::HISTORY.set(20));
    let s = r.new_session();
    r.core.repeat(s, "1m 看看 CI 好了没有😀", &mut r.lp).unwrap();
    r.settle(s);
    for _ in 0..200 {
        let n = r.ends(s);
        r.due(s);
        r.pump(|seen| seen.iter().filter(|l| l.contains(" end ")).count() > n);
        r.settle(s);
    }
    let kinds = kinds(&r.log_lines(s));
    let count = |k: &str| kinds.iter().filter(|x| *x == k).count();
    println!("压了 {} 次，合了 {} 次，检查点最长 {} 字节", count("compact"), count("early"), most.load(Ordering::Relaxed));
    assert!(count("compact") >= 5 && count("early") >= 1 && count("end") == 201, "{} {}", count("compact"), count("early"));
    assert!(most.load(Ordering::Relaxed) < 20_000 * 4 / 2, "{most:?}");
    assert!(alive(&r, s).starts_with("<active-loop id=\"t1\" every=\"60s\" at=\""), "{}", alive(&r, s));
}

/// 人让它干一件很久的事，循环照样到点，一次一次落在同一轮里：只留最后一次的原文，历史不会一直长到窗口装不下。
#[test]
fn a_loop_that_keeps_landing_inside_one_long_turn_stays_small() {
    const STEPS: usize = 150;
    for said in ["1m 看看 CI 好了没有，没有好就把红的那一项的日志抄最后二十行给我😀", "盯着 CI，没有好就把红的那一项的日志抄最后二十行给我😀"] {
        let _back = Back;
        // 发了几次；最长的一份历史。
        let (n, most) = (Arc::new(AtomicU32::new(0)), Arc::new(Mutex::new(String::new())));
        let (n1, m1) = (n.clone(), most.clone());
        let fake = serve(move |req, _| {
            let all = body_of(req);
            if is_summary(&all) {
                return Canned::whole(summary("做到一半，结尾是表情😀"));
            }
            let (past, mut most) = (first(&all), m1.lock().unwrap());
            if past.len() > most.len() {
                *most = past;
            }
            let k = n1.fetch_add(1, Ordering::Relaxed) as usize;
            let reply = if (1..=STEPS).contains(&k) { call_reply(&[("c1", "shell", &shell_args("seq 300", ""))]) } else { text_reply("好") };
            Canned::whole(told(all.len() as u64 / 4, reply))
        });
        let mut r = rig("a-long-turn", &fake, false);
        (opt::CONTEXT.set(20_000), opt::LINE.set(80), opt::HISTORY.set(20));
        let s = r.new_session();
        r.core.repeat(s, said, &mut r.lp).unwrap();
        r.settle(s);
        r.core.prompt(s, "干一件很久的事", &mut r.lp);
        let mut last = 0;
        while r.core.busy(s) || r.core.sessions[s.0 as usize].roused() {
            r.idle_for(1);
            // 每发一次请求就到点一次。
            let now = n.load(Ordering::Relaxed);
            if now > last && now as usize <= STEPS {
                last = now;
                r.core.due(s.0 as usize, &mut r.lp);
            }
        }
        let rows = r.log_lines(s);
        let (came, folds) = (rows.iter().filter(|l| l.contains(",\"woke\":")).count(), kinds(&rows).iter().filter(|k| *k == "compact").count());
        let most = most.lock().unwrap();
        let words = most.matches("抄最后二十行给我😀").count();
        println!("来了 {came} 次，压了 {folds} 次，历史最长 {} 字节，里面有 {words} 份", most.len());
        assert!(came > STEPS / 3 && folds > 3, "{came} {folds}");
        // 开循环的那一句、清单里最近的一次、还开着的循环、刚到的这一次。
        assert!(most.len() < 12_000 && words <= 4, "{words} {most}");
    }
}
