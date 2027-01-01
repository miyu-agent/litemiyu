//! 人正看着的步骤不能自己没了：AI 开了口、回合结束、被打断、断线重试，都先不收成概要，不看了才收；点开着一步的由人自己收。
//! `MI_AGENT_TEST_SEED` 换一个种子就是另外一批。
use super::*;

const WOKE: &str = r#"{"k":"user","text":"<scheduled-task id=\"t1\">\n到点了😀\n</scheduled-task>\n","woke":"t1","at":7000}"#;
const FOLD: &str = r#"{"k":"compact","upto":9,"list":1,"summary":"摘要😀","usage":{"input":1,"output":1,"cache_read":0},"before":900,"after":90,"at":4}"#;
const OVER: &str = r#"{"k":"end","reason":"cancelled","at":6500}"#;

/// 走了一步：想一想，跑一条命令。
pub(super) fn step(k: usize) -> [String; 2] {
    let ask = format!(r#"{{"k":"assistant","reasoning":"想法{k}\n再想想😀","calls":[{{"id":"c{k}","name":"shell","args":"{{\"description\":\"命令{k}，结尾是中文\",\"command\":\"ls {k}\\necho 完😀\"}}"}}],"usage":{{"input":10,"output":2,"cache_read":0,"cache_write":0}},"model":"供应/模型","first":100,"ms":1100,"at":3000}}"#);
    [ask, format!(r#"{{"k":"tool","id":"c{k}","name":"shell","ok":true,"output":"结果{k}😀\n第二行\n","at":3100}}"#)]
}

fn lines(r: core::ops::Range<usize>) -> String {
    r.map(|i| format!("回答的第{i}行，结尾是表情😀\n\n")).collect()
}

/// 正在说的话到了 `text` 这么多。
fn speak(v: &mut View, text: &str) {
    let had = v.live.tail_at as usize + v.live.tail.len();
    SAID.set(esc(text));
    v.update(&Update::AgentMessageChunk { text: &text[if v.live.on { had } else { 0 }..] });
    v.live.note(SAID.with_borrow(|p| p.len()) as u32);
}

/// 说完的写进日志，回合结束。
fn finish(v: &mut View, log: &mut Log, text: &str, end: &str) {
    if v.live.on {
        log.0.push(asst(text));
    }
    log.0.push(end.into());
    log.1 = false;
    let stop = if end == OVER { StopReason::Cancelled } else { StopReason::EndTurn };
    v.update(&Update::TurnEnd { stop, error: None });
}

/// 前一轮，然后这一轮走了 `n` 步。
fn walked(n: usize) -> Log {
    let mut log = whole();
    log.0.push(r#"{"k":"user","text":"第二句😀","at":2000}"#.into());
    log.0.extend((0..n).flat_map(step));
    log.1 = true;
    log
}

fn has(rows: &[String], what: &str) -> bool {
    rows.iter().any(|r| r.contains(what))
}

/// 点开（合上）标题里有这几个字的一步。
fn click(v: &mut View, log: &Log, w: u16, h: u16, what: &str) {
    let y = screen(v, log, w, h).iter().position(|r| r.contains(what)).unwrap_or_else(|| panic!("屏上没有 {what}")) as u16;
    log.with(|s| v.click_src(s, y, 4));
}

/// 断线重试：写到一半的调用不留，这一轮照日志重建。
fn broken(v: &mut View) {
    call(v, "c9", "shell", "");
    v.update(&Update::Retry { attempt: 1, limit: 3, wait_ms: 1, message: "断了" });
    assert!(v.reindex);
    CALLS.set(Vec::new());
}

/// 打开一个新的，`v` 里点开的、展开的照样点开、展开；用量照 `v` 的，这里没有一路报。
fn anew(v: &View, log: &Log) -> View {
    let mut f = View::new(SessionId(0));
    log.with(|s| f.sync(s));
    assert_eq!(f.items.len(), v.items.len());
    for (a, b) in f.items.iter_mut().zip(&v.items) {
        (a.open, a.flags) = (b.open, a.flags & !EXPANDED | b.flags & EXPANDED);
    }
    (f.stats, f.models, f.shut) = (v.stats.clone(), v.models.clone(), v.shut.clone());
    f
}

/// 往上翻着看步骤：AI 开了口、说了很多、回合结束，屏上一个字都不变；下面的回答接在步骤后面；回到底部才收，和平常收的一样。
#[test]
fn steps_on_the_screen_of_someone_reading_back_stay_until_they_are_left() {
    let _shown = opt::previews();
    for (up, h) in [(1, 20), (9, 20), (30, 12), (200, 20)] {
        let mut log = walked(12);
        let mut v = View::new(SessionId(0));
        screen(&mut v, &log, 60, h);
        log.with(|s| v.scroll_src(s, -up));
        let was = screen(&mut v, &log, 60, h);
        for n in [1, 3, 40] {
            speak(&mut v, &lines(0..n));
            assert_eq!(screen(&mut v, &log, 60, h), was, "往上翻了 {up} 行，说了 {n} 行");
        }
        finish(&mut v, &mut log, &lines(0..40), END);
        assert_eq!(screen(&mut v, &log, 60, h), was, "往上翻了 {up} 行，结束了");
        assert!(v.fresh);
        // 停着的时候不再读日志，排过的几步留到收起来为止。
        let had = READS.get();
        screen(&mut v, &log, 60, h);
        assert!(READS.get() == had && !v.near.is_empty());
        // 往下翻：步骤后面就是回答，概要没有提前出现。
        let (mut all, mut last) = (was.clone(), was);
        while v.stay != u32::MAX && !v.following() {
            log.with(|s| v.scroll_src(s, 1));
            let mut now = screen(&mut v, &log, 60, h);
            // 收起来的那一下，露着的也只挪一行（头两行可能盖着固定的那句话）。
            assert!(v.following() || now[2..h as usize - 1] == last[3..], "{last:#?}{now:#?}");
            last = now.clone();
            all.extend(now.pop());
        }
        if up < 200 {
            let last = all.iter().rposition(|r| r.contains("echo 完")).unwrap();
            assert!(all[last + 2].contains("回答的第0行") && !has(&all, "Ran "), "{all:#?}");
        }
        v.bottom();
        assert_eq!(screen(&mut v, &log, 60, h), screen(&mut anew(&v, &log), &log, 60, h));
        assert_eq!((v.stay, v.near.capacity()), (u32::MAX, 0));
        log.with(|s| v.scroll_src(s, -200));
        assert!(!has(&screen(&mut v, &log, 60, 200), "echo 完"));
    }
}

/// 命令的预览下面接着输出的也一样：AI 开了口、回合结束，看着的命令和输出一行都不变，不看了才收。
#[test]
fn output_below_a_command_stays_with_its_step() {
    let _shown = opt::previews();
    let _back = opt::Back;
    opt::OUTPUT_ROWS.set(4);
    for (w, up) in [(60, 5), (60, 12), (20, 9)] {
        let mut log = walked(6);
        let mut v = View::new(SessionId(0));
        screen(&mut v, &log, w, 16);
        log.with(|s| v.scroll_src(s, -up));
        let was = screen(&mut v, &log, w, 16);
        assert!(was.windows(3).any(|r| r[0].contains("echo 完") && r[1].ends_with('│') && r[2].contains("│ 结果")), "{was:#?}");
        for n in [1, 40] {
            speak(&mut v, &lines(0..n));
            assert_eq!(screen(&mut v, &log, w, 16), was, "说了 {n} 行");
        }
        finish(&mut v, &mut log, &lines(0..40), END);
        assert_eq!(screen(&mut v, &log, w, 16), was);
        assert!(v.stay != u32::MAX);
        v.bottom();
        assert_eq!(screen(&mut v, &log, w, 16), screen(&mut anew(&v, &log), &log, w, 16));
        assert_eq!(v.stay, u32::MAX);
        assert!(!has(&screen(&mut v, &log, w, 200), "│ 结果"));
    }
}

/// 停在底部、点开着一步：一直不收，被回答推出去了以后上面多一行概要；合上了才收。没有点开过的当场收。
#[test]
fn an_opened_step_at_the_bottom_stays_while_it_shows() {
    for (open, shut) in [(false, false), (true, false), (true, true)] {
        let mut log = walked(3);
        let mut v = View::new(SessionId(0));
        if open {
            click(&mut v, &log, 60, 30, "$ 命令2");
            v.bottom();
        }
        assert!(has(&screen(&mut v, &log, 60, 30), "结果2") == open && v.following());
        speak(&mut v, &lines(0..1));
        let rows = screen(&mut v, &log, 60, 30);
        assert_eq!((has(&rows, "结果2"), has(&rows, "Ran 3 commands"), has(&rows, "回答的第0行")), (open, !open, true), "{rows:#?}");
        if shut {
            click(&mut v, &log, 60, 30, "$ 命令2");
            v.bottom();
            assert!(has(&screen(&mut v, &log, 60, 30), "Ran 3 commands"));
        }
        finish(&mut v, &mut log, &lines(0..1), END);
        assert_eq!(has(&screen(&mut v, &log, 60, 30), "结果2"), open && !shut);
        // 又来一轮，不是人说的：还在屏上的样子不变，说得多了推出去以后也还开着。
        log.0.push(WOKE.into());
        log.1 = true;
        v.update(&Update::UserMessageChunk { text: "" });
        assert_eq!(has(&screen(&mut v, &log, 60, 30), "结果2"), open && !shut);
        speak(&mut v, &lines(0..20));
        let rows = screen(&mut v, &log, 60, 30);
        assert!(!has(&rows, "结果2") && v.stay == u32::MAX, "{rows:#?}");
        log.0.push(asst(&lines(0..20)));
        v.bottom();
        assert_eq!(screen(&mut v, &log, 60, 30), screen(&mut anew(&v, &log), &log, 60, 30));
        let rows = screen(&mut v, &log, 60, 300);
        assert_eq!((has(&rows, "结果2"), has(&rows, "Ran 3 commands")), (open && !shut, true), "{rows:#?}");
    }
}

/// 人又说了一句（正忙的时候说的，过一会儿才写进日志）：点开着的不收，照日志重建也不收；没有点开的，回到了底部就收。
#[test]
fn the_next_thing_you_say_leaves_what_is_open() {
    for (up, busy) in [(0, false), (0, true), (1, true)] {
        let mut log = walked(3);
        let mut v = View::new(SessionId(0));
        click(&mut v, &log, 60, 40, "$ 命令2");
        v.bottom();
        screen(&mut v, &log, 60, 24);
        if !busy {
            finish(&mut v, &mut log, "", END);
            assert!(has(&screen(&mut v, &log, 60, 24), "结果2"));
        } else {
            // 正忙的时候说的，先停下这一轮。
            finish(&mut v, &mut log, "", OVER);
        }
        log.with(|s| v.scroll_src(s, -up));
        log.0.push(r#"{"k":"user","text":"第三句😀","at":7000}"#.into());
        log.1 = true;
        v.update(&Update::UserMessageChunk { text: "" });
        let rows = screen(&mut v, &log, 60, 24);
        assert!(has(&rows, "结果2"), "{up} {busy} {rows:#?}");
        // 停着的、回到了底部的都一样。
        for bottom in [false, true] {
            if bottom {
                v.bottom();
            }
            let rows = screen(&mut v, &log, 60, 24);
            broken(&mut v);
            assert!(has(&rows, "结果2") && screen(&mut v, &log, 60, 24) == rows);
        }
    }
}

/// 被打断、出错、断线重试以后照日志重建：点开着的还开着，看着的还在原处。
#[test]
fn a_turn_built_again_from_the_log_keeps_what_was_open() {
    for up in [0, 1] {
        for how in 0..3 {
            let mut log = walked(4);
            let mut v = View::new(SessionId(0));
            click(&mut v, &log, 60, 60, "$ 命令3");
            v.bottom();
            screen(&mut v, &log, 60, 16);
            log.with(|s| v.scroll_src(s, -up));
            let was = screen(&mut v, &log, 60, 16);
            assert!(has(&was, "结果3"));
            if how == 0 {
                broken(&mut v);
            } else {
                finish(&mut v, &mut log, "", OVER);
            }
            let now = screen(&mut v, &log, 60, 16);
            let n = if up > 0 { 16 } else { 9 };
            assert!(v.fresh == (up > 0));
            assert!(has(&now, "结果3") && (how > 0 && up == 0 || now[..n] == was[..n]), "{up} {how} {was:#?}{now:#?}");
            if how == 2 {
                v.bottom();
                click(&mut v, &log, 60, 60, "$ 命令3");
                v.bottom();
                assert!(has(&screen(&mut v, &log, 60, 16), "Ran 4 commands"));
            }
        }
    }
}

/// 这一轮里展开了的概要、来了新内容的提示，照日志重建以后也还在。
#[test]
fn what_was_unfolded_and_the_hint_survive_a_rebuild() {
    let _shown = opt::previews();
    for up in [true, false] {
        let mut log = walked(3);
        log.0.push(FOLD.into());
        let mut v = View::new(SessionId(0));
        click(&mut v, &log, 60, 60, "Ran 3 commands");
        v.bottom();
        speak(&mut v, &lines(0..3));
        assert!(has(&screen(&mut v, &log, 60, 60), "echo 完"));
        screen(&mut v, &log, 60, 12);
        log.with(|s| v.scroll_src(s, -(up as isize)));
        screen(&mut v, &log, 60, 12);
        assert!(v.top.is_some() == up && !v.fresh);
        finish(&mut v, &mut log, &lines(0..3), OVER);
        assert!(v.reindex);
        screen(&mut v, &log, 60, 12);
        assert!(v.top.is_some() == up && v.fresh == up);
        v.bottom();
        assert!(has(&screen(&mut v, &log, 60, 60), "echo 完"));
    }
}

/// 点开着的命令和回合一起停下（同一批事件里到的）：正看着的输出还在原处。后台命令的也是。
#[test]
fn output_being_read_when_the_turn_is_stopped_stays_in_place() {
    let out = |r: core::ops::Range<usize>| r.map(|i| format!("输出{i}，结尾是表情😀\n")).collect::<String>();
    let mut log = Log(vec![USER.into(), ASK.into()], true, 0);
    let mut v = View::new(SessionId(0));
    tool_up(&mut v, "1/c1", ToolStatus::InProgress, Some("列目录"), None, None);
    click(&mut v, &log, 60, 40, "$ 列目录");
    tool_up(&mut v, "1/c1", ToolStatus::InProgress, None, None, Some(&out(0..400)));
    screen(&mut v, &log, 60, 20);
    log.with(|s| v.scroll_src(s, -30));
    let was = screen(&mut v, &log, 60, 20);
    tool_up(&mut v, "1/c1", ToolStatus::InProgress, None, None, Some(&out(400..700)));
    log.0.push(format!(r#"{{"k":"tool","id":"c1","name":"shell","ok":false,"output":"{}\n[interrupted]","at":5000}}"#, esc(&out(0..700))));
    log.0.push(r#"{"k":"tool","id":"c2","name":"view","ok":false,"output":"[interrupted]","at":5000}"#.into());
    tool_up(&mut v, "1/c1", ToolStatus::Failed, None, None, None);
    finish(&mut v, &mut log, "", OVER);
    let now = screen(&mut v, &log, 60, 20);
    assert_eq!(now, was);

    let started = r#"{"k":"tool","id":"c1","name":"shell","ok":true,"output":"Started j1 in the background.\n","job":"j1","title":"列目录","at":5000}"#;
    let mut log = Log(vec![USER.into(), ASK.into(), started.into(), TOOL2.into()], true, 0);
    JOBS.set(vec![(2, File { out: out(0..400), runs: true, here: true })]);
    let mut v = View::new(SessionId(0));
    click(&mut v, &log, 60, 40, "$ 列目录");
    screen(&mut v, &log, 60, 20);
    v.bottom();
    screen(&mut v, &log, 60, 20);
    log.with(|s| v.scroll_src(s, -30));
    let was = screen(&mut v, &log, 60, 20);
    JOBS.with_borrow_mut(|j| j[0].1.out.push_str(&out(400..500)));
    v.update(&Update::JobUpdate { job: 1, over: false });
    finish(&mut v, &mut log, "", OVER);
    assert_eq!(screen(&mut v, &log, 60, 20), was);
}

/// 先不收的段里，后台命令照样跟着它的输出；后面一轮重建了也一样。撤到一轮的中间、早就收着的，不因为又开了一轮放出来。
#[test]
fn what_stays_goes_on_and_what_was_folded_stays_folded() {
    let started = r#"{"k":"tool","id":"c1","name":"shell","ok":true,"output":"Started j1 in the background.\n","job":"j1","title":"列目录","at":5000}"#;
    let mut log = Log(vec![USER.into(), ASK.into(), started.into(), TOOL2.into()], true, 0);
    JOBS.set(vec![(2, File { out: "输出一😀\n".into(), runs: true, here: true })]);
    let mut v = View::new(SessionId(0));
    screen(&mut v, &log, 60, 12);
    log.with(|s| v.scroll_src(s, -1));
    let told = |v: &mut View, more: &str| {
        JOBS.with_borrow_mut(|j| j[0].1.out.push_str(more));
        v.update(&Update::JobUpdate { job: 1, over: false });
    };
    speak(&mut v, &lines(0..30));
    finish(&mut v, &mut log, &lines(0..30), END);
    let rows = screen(&mut v, &log, 60, 12);
    assert!(has(&rows, "输出一😀") && v.stay == 1, "{:?} {rows:#?}", v.top);
    told(&mut v, "输出二😀\n");
    assert!(has(&screen(&mut v, &log, 60, 12), "输出二😀"));
    // 到点又开了一轮，断线重试。
    log.0.push(WOKE.into());
    log.1 = true;
    v.update(&Update::UserMessageChunk { text: "" });
    log.with(|s| v.scroll_src(s, 1));
    let was = screen(&mut v, &log, 60, 12);
    broken(&mut v);
    assert_eq!(screen(&mut v, &log, 60, 12), was);
    told(&mut v, "输出三😀\n");
    let rows = screen(&mut v, &log, 60, 12);
    assert!(has(&rows, "输出三😀") && v.stay == 1, "{} {:?} {rows:#?}", v.stay, v.top);

    let mut log = walked(3);
    log.0.push(r#"{"k":"withdraw","skip":[[90,91]]}"#.into());
    log.1 = false;
    let mut v = View::new(SessionId(0));
    click(&mut v, &log, 60, 40, "Ran 3 commands");
    click(&mut v, &log, 60, 40, "$ 命令2");
    click(&mut v, &log, 60, 40, "Ran 3 commands");
    v.bottom();
    assert!(has(&screen(&mut v, &log, 60, 40), "Ran 3 commands"));
    log.0.push(WOKE.into());
    log.1 = true;
    v.update(&Update::UserMessageChunk { text: "" });
    assert!(has(&screen(&mut v, &log, 60, 40), "Ran 3 commands"));
}

/// 先不收的时候照样点得开、合得上，选中的字还选着；翻到看不见它了才收，这不算来了新内容。
#[test]
fn steps_that_stay_can_be_opened_and_keep_what_is_picked() {
    let _shown = opt::previews();
    let mut log = walked(6);
    let mut v = View::new(SessionId(0));
    screen(&mut v, &log, 60, 30);
    log.with(|s| v.scroll_src(s, -8));
    let y = screen(&mut v, &log, 60, 30).iter().position(|r| r.contains("$ 命令3")).unwrap() as u16;
    v.sel = v.pos(y, 2).zip(v.pos(y, 12));
    let was = v.sel;
    speak(&mut v, &lines(0..40));
    finish(&mut v, &mut log, &lines(0..40), END);
    screen(&mut v, &log, 60, 30);
    assert!(was.is_some() && v.sel == was);
    click(&mut v, &log, 60, 30, "$ 命令3");
    let rows = screen(&mut v, &log, 60, 30);
    assert!(rows[y as usize].contains("$ 命令3") && has(&rows, "结果3"), "{y} {rows:#?}");
    // 回到底部，看不见它了：收了。
    v.bottom();
    screen(&mut v, &log, 60, 30);
    assert!(v.stay == u32::MAX && !v.fresh);
    let mut log = walked(3);
    let mut v = View::new(SessionId(0));
    click(&mut v, &log, 60, 30, "$ 命令2");
    v.bottom();
    screen(&mut v, &log, 60, 12);
    finish(&mut v, &mut log, "", END);
    let was = screen(&mut v, &log, 60, 12);
    assert!(v.stay != u32::MAX && v.following() && has(&was, "结果2"));
    log.with(|s| v.scroll_src(s, -40));
    let rows = screen(&mut v, &log, 60, 12);
    assert!(v.stay == u32::MAX && v.top.is_some() && !v.fresh, "{rows:#?}");
}

/// 按着拖的时候回合被打断：松开以后接着跟最新的。
#[test]
fn a_turn_stopped_while_the_mouse_is_down_still_follows_afterwards() {
    let mut log = walked(6);
    let mut v = View::new(SessionId(0));
    screen(&mut v, &log, 60, 20);
    v.sel = v.pos(5, 2).map(|p| (p, p));
    log.with(|s| v.pull_src(s, &Geo::flush(60, 25), (9, 6), 20, 0));
    assert!(v.still && v.top.is_some());
    finish(&mut v, &mut log, "", OVER);
    let rows = screen(&mut v, &log, 60, 20);
    assert!(v.top.is_none() && !v.still && has(&rows, "Ran 6 commands"), "{rows:#?}");
}

/// 一屏放得下，按着鼠标从步骤里拖选，这时 AI 开了口：选中的还在，松开以后才收。
#[test]
fn steps_under_a_held_mouse_stay_until_it_is_let_go() {
    let log = walked(2);
    let mut v = View::new(SessionId(0));
    let y = screen(&mut v, &log, 60, 40).iter().position(|r| r.contains("$ 命令1")).unwrap() as u16;
    v.sel = v.pos(y, 2).map(|p| (p, p));
    log.with(|s| v.pull_src(s, &Geo::flush(60, 45), (9, y as i32), 40, 0));
    let was = v.sel;
    speak(&mut v, &lines(0..1));
    let rows = screen(&mut v, &log, 60, 40);
    assert!(v.still && was.is_some_and(|s| s.0 != s.1) && v.sel == was && has(&rows, "$ 命令1"), "{rows:#?}");
    assert!(v.let_go());
    let rows = screen(&mut v, &log, 60, 40);
    assert!(has(&rows, "Ran 2 commands") && !has(&rows, "$ 命令1"), "{rows:#?}");
}

/// 随便走：走几步、说话、结束、打断、重试、压缩、到点自己开一轮、你又说一句、撤回；中间翻、点、改窗口、回到底部。往上翻着的时候，不是人做的事
/// 一个字都不挪；露着步骤的正是人在看的；收早了、收晚了都不行。
#[test]
fn whatever_happens_the_steps_someone_reads_stay_and_the_others_fold() {
    let (mut seed, mut met) = (std::env::var(own!("TEST_SEED")).map_or(8, |s| s.parse::<u64>().unwrap()), [0; 8]);
    let mut rnd = |n: usize| {
        seed = seed.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
        (seed >> 33) as usize % n
    };
    let _back = opt::Back;
    for round in 0..120 {
        // 一半的时候命令下面还预览输出。
        opt::OUTPUT_ROWS.set(round % 2 * 3);
        // 三分之一的时候走完了也不收成概要。
        opt::FOLD.set((round % 3 > 0) as u32);
        // 四分之一的时候思考都铺着全文。
        opt::EXPAND.set((round % 4 == 3) as u32);
        let mut log = walked(rnd(9));
        let mut v = View::new(SessionId(0));
        let (mut w, mut h, mut said, mut k) = (60, [5, 12, 24, 50][rnd(4)], String::new(), 20);
        // 结束了、还没有写进日志的回报。
        let mut owed: Vec<(u32, String)> = Vec::new();
        OWED.set(Vec::new());
        // 跟着请求走：写在你的话后面。
        let deliver = |v: &mut View, log: &mut Log, owed: &mut Vec<(u32, String)>| {
            OWED.set(Vec::new());
            for (_, raw) in owed.drain(..) {
                log.0.push(raw);
                v.update(&Update::UserMessageChunk { text: "" });
            }
        };
        let mut trail = Vec::new();
        for turn in 0..80 {
            let was = screen(&mut v, &log, w, h);
            let parked = v.top.is_some();
            // 到这时步骤都露着的几段。
            let out: Vec<u32> = (0..v.items.len() as u32).filter(|&i| v.running(i) || v.items[i as usize].flags & STAY != 0).collect();
            // 末尾的回报画在哪一行起，点开着的那一条的标题在哪一行（从 1 数）。
            let (late, eyed, top) = (v.drawn.iter().position(|d| d.0 as usize >= v.end()).unwrap_or(h as usize), v.eyed as usize, v.top);
            // 点开着的时候多写一些。
            let op = if eyed > 0 && rnd(3) > 0 { rnd(4) } else { rnd(19) };
            trail.push((op, v.top, w, h));
            let (mut moved, mut by) = (false, 0);
            match op {
                0 | 1 if log.1 => {
                    // 这次请求收完了，回报跟着下一次请求走。
                    if v.live.on {
                        log.0.push(asst(&said));
                    } else {
                        log.0.extend(step({ k += 1; k }));
                    }
                    said.clear();
                    deliver(&mut v, &mut log, &mut owed);
                    (0..rnd(3) + 1).for_each(|_| log.0.extend(step({ k += 1; k })));
                    // 回答写进日志以后，末尾的样子照日志重排。
                    v.update(&Update::ToolCallUpdate { id: "", status: ToolStatus::Completed, title: None, raw_input: None, delta: None, text: None });
                }
                2 | 3 if log.1 => {
                    said += &lines(0..[1, 2, 30][rnd(3)]);
                    speak(&mut v, &said);
                }
                4 if log.1 => finish(&mut v, &mut log, &core::mem::take(&mut said), [END, OVER][rnd(2)]),
                5 if log.1 && !v.live.on => {
                    broken(&mut v);
                }
                6 if log.1 && !v.live.on => {
                    log.0.push(FOLD.into());
                    v.update(&Update::Compacted { line: log.0.len() as u32 - 1, before: 900, after: 90 });
                }
                7 if !log.1 => {
                    log.1 = true;
                    if owed.is_empty() {
                        log.0.push(WOKE.into());
                        v.update(&Update::UserMessageChunk { text: "" });
                    }
                    deliver(&mut v, &mut log, &mut owed);
                }
                8 if !log.1 => {
                    // 正忙的时候说的，写进日志以前可能又翻上去了。
                    if rnd(3) > 0 {
                        v.bottom();
                    }
                    log.0.push(r#"{"k":"user","text":"又一句😀","at":7000}"#.into());
                    log.1 = true;
                    v.update(&Update::UserMessageChunk { text: "" });
                    moved = v.top.is_none();
                    deliver(&mut v, &mut log, &mut owed);
                }
                9 | 10 => {
                    by = [-1, 1, -4, 4, -(h as isize), h as isize, -500, 500][rnd(8)];
                    log.with(|s| v.scroll_src(s, by));
                    moved = true;
                }
                11..=13 => {
                    // 末尾的回报露着的时候不多：露着就常点它。
                    let from = if rnd(2) == 0 { v.end() as u32 } else { 0 };
                    let at: Vec<u16> = (0..h).filter(|&y| v.at(y).is_some_and(|d| d.2 > 0 && d.0 >= from)).collect();
                    if !at.is_empty() {
                        log.with(|s| v.click_src(s, at[rnd(at.len())], 4));
                    }
                    moved = true;
                }
                14 => {
                    (w, h) = ([60, 30][rnd(2)], [5, 12, 24, 50][rnd(4)]);
                    moved = true;
                }
                15 => {
                    v.bottom();
                    moved = true;
                }
                // 后台命令结束了，不管 AI 在做什么。
                17 | 18 if owed.len() < 3 => {
                    k += 1;
                    let text = lines(0..[1, 3, 40][rnd(3)]).replace('\n', "\\n").replace("回答的", "输出");
                    owed.push((k as u32, format!(r#"{{"k":"user","text":"<command-ended job=\"j{k}\">\n{text}</command-ended>\n","job":"j{k}","title":"编译{k}😀","reason":"exited","exit":0,"ms":1234,"at":9000}}"#)));
                    OWED.set(owed.clone());
                    v.update(&Update::JobUpdate { job: k as u32, over: true });
                }
                // 撤回，或者日志在外面被截短、整个重读。
                16 if !log.1 => {
                    // 一轮的开头；一轮中间的回报也是这样的一行，不从那里截。
                    let at = (0..log.0.len()).rfind(|&i| log.0[i].starts_with(r#"{"k":"user""#) && (i == 0 || log.0[i - 1].starts_with(r#"{"k":"end""#))).unwrap();
                    if at > 0 {
                        log.0.truncate(at);
                        log.2 += 1;
                        KEPT.set([at as u32, 0][rnd(2)]);
                        moved = true;
                    }
                }
                _ => {}
            }
            let now = screen(&mut v, &log, w, h);
            let name = format!("第 {round} 轮第 {turn} 步 {:?}\n{was:#?}\n{now:#?}", &trail[trail.len().saturating_sub(8)..]);
            // 末尾转圈的那一行没了，下面不满一屏，只好往上补的不算（没有回报的时候，补上来的正好是收尾的那一行）。
            if parked && !moved && (v.top.is_some() || late == h as usize) {
                met[0] += 1;
                // 停着的一行都不动。末尾还没有写进日志的回报例外：上面写了新的，它往下走；点开着看的那一条留在原处，上面的往上走。
                let kept = if eyed > 0 { eyed - 1..h as usize } else { 0..late };
                // 它并进了走着的那一段，步骤之间的空行里多一根线，不算。
                let words = |r: &[String]| r.iter().map(|r| if eyed > 0 && r.trim() == "│" { String::new() } else { r.clone() }).collect::<Vec<_>>();
                assert_eq!(words(&was[kept.clone()]), words(&now[kept]), "点开着的在第 {eyed} 行，末尾的从第 {late} 行起：{name}");
                met[7] += (eyed > 0 && v.top != top) as usize;
            }
            // 滚走以后收的，还露着的跟着滚，不多挪（到头的滚得少一些；头两行可能盖着固定的那句话）。
            if parked && v.top.is_some() && by.unsigned_abs() <= 4 && by != 0 && h > 5 {
                let (lead, h) = (2, h as usize);
                let same = |n: usize| if by > 0 { was[lead + n..] == now[lead..h - n] } else { was[lead..h - n] == now[lead + n..] };
                assert!((0..=by.unsigned_abs()).any(same), "{name}");
                met[6] += 1;
            }
            // 滚了以后，点开着的回报标题在上半截的才留它。
            if by != 0 && v.top.is_some() {
                let y = v.ajar().and_then(|i| v.drawn.iter().position(|d| (d.0, d.1) == (i, 0)));
                assert!(y.is_none_or(|y| v.eyed as usize == if y < h as usize / 2 { y + 1 } else { 0 }), "{y:?} {} {name}", v.eyed);
            }
            // 露着步骤的，正是人在看的。
            let looked = |v: &View, i: u32| {
                let open = v.items[i as usize].open;
                (v.top.is_some() || open > 0) && v.drawn.iter().any(|d| d.0 == i && d.1 != UNK)
            };
            let stay: Vec<u32> = (0..v.items.len() as u32).filter(|&i| v.items[i as usize].flags & STAY != 0).collect();
            assert_eq!(v.stay, stay.first().copied().unwrap_or(u32::MAX), "{name}");
            assert!(stay.iter().all(|&i| looked(&v, i) && !v.running(i) && i < v.items.len() as u32 && out.contains(&i)), "{name}");
            met[1 + v.top.is_some() as usize] += stay.len();
            // 画完那一下收的，再画一遍还是一样。
            assert_eq!(screen(&mut v, &log, w, h), now, "再画一遍：{name}");
            // 收了的，放出来再画一遍还是会收，画的也一样。你又说了一句时收的不算；另有没收的也不算，放出来会把它推出去。
            let shut: Vec<u32> = out.into_iter().filter(|&i| (i as usize) < v.items.len() && v.items[i as usize].kind == Kind::Steps && !v.running(i) && !stay.contains(&i)).collect();
            met[3] += shut.len();
            if op != 8 && !shut.is_empty() && stay.is_empty() {
                let top = v.top;
                for &i in &shut {
                    v.items[i as usize].flags |= STAY;
                    v.touch(i, 2);
                    v.stay = v.stay.min(i);
                }
                if top.is_none() {
                    assert_eq!(screen(&mut v, &log, w, h), now, "{name}");
                    assert!(shut.iter().all(|&i| v.items[i as usize].flags & STAY == 0), "收早了：{name}");
                } else {
                    // 停着的，视口顶是照收了以后的行数记的：只看它不在屏上。
                    met[4] += 1;
                    v.close(&|i, _| shut.contains(&i));
                }
            }
            // 没有先不收的、又跟着最新的，和新打开的一样。
            if v.stay == u32::MAX && v.top.is_none() && !v.live.on {
                met[5] += 1;
                let (a, b) = (screen(&mut v, &log, w, h), screen(&mut anew(&v, &log), &log, w, h));
                assert_eq!(a, b, "{name}");
            }
        }
        // 不会一直不收。
        v.bottom();
        v.items.iter_mut().for_each(|it| (it.open, it.h) = (0, UNK));
        v.cache.clear();
        screen(&mut v, &log, w, h);
        assert_eq!(v.stay, u32::MAX);
    }
    KEPT.set(0);
    OWED.set(Vec::new());
    assert!(met.iter().all(|&n| n > 20), "{met:?}");
    println!("{met:?}");
}

/// 点开着一步，AI 写的回答比视口高，画面停到回答的开头，或者人说了下一句：翻回去，那一步还开着，上面是概要。合上它、点概要才收。
#[test]
fn an_opened_step_is_for_the_person_to_close() {
    for (n, said) in [(40, false), (3, true), (40, true)] {
        let mut log = walked(3);
        let mut v = View::new(SessionId(0));
        click(&mut v, &log, 60, 40, "$ 命令2");
        v.bottom();
        screen(&mut v, &log, 60, 30);
        speak(&mut v, &lines(0..n));
        screen(&mut v, &log, 60, 30);
        finish(&mut v, &mut log, &lines(0..n), END);
        screen(&mut v, &log, 60, 30);
        if said {
            v.bottom();
            log.0.push(r#"{"k":"user","text":"第三句😀","at":7000}"#.into());
            log.1 = true;
            v.update(&Update::UserMessageChunk { text: "" });
        }
        assert!(has(&screen(&mut v, &log, 60, 300), "结果2"), "{n} {said}");
        click(&mut v, &log, 60, 300, "$ 命令2");
        if v.items.iter().any(|it| it.flags & EXPANDED != 0) {
            click(&mut v, &log, 60, 300, "Ran 3 commands");
        }
        v.bottom();
        let rows = screen(&mut v, &log, 60, 300);
        assert!(has(&rows, "Ran 3 commands") && !has(&rows, "$ 命令"), "{rows:#?}");
    }
}

/// 头一次请求想了、说了、又调了工具：想的、调的是日志同一行起的两段。照日志重建以后，点开的思考还开着，没有点开的一段不展开。
#[test]
fn two_segments_of_one_line_are_not_mixed_up() {
    for up in [0, 1] {
        for how in 0..2 {
            let mut log = walked(0);
            let [ask, out] = step(1);
            log.0.extend([ask.replacen(r#""calls""#, r#""text":"先看看😀","calls""#, 1), out]);
            log.0.extend(step(2));
            let mut v = View::new(SessionId(0));
            click(&mut v, &log, 60, 60, "Thought for");
            v.bottom();
            screen(&mut v, &log, 60, 40);
            log.with(|s| v.scroll_src(s, -up));
            let was: Vec<_> = v.items.iter().map(|it| (it.line, it.open, it.flags & EXPANDED)).collect();
            if how == 0 {
                broken(&mut v);
            } else {
                finish(&mut v, &mut log, "", OVER);
            }
            assert!(has(&screen(&mut v, &log, 60, 40), "再想想"), "{up} {how}");
            assert!(v.items.iter().map(|it| (it.line, it.open, it.flags & EXPANDED)).take(was.len()).eq(was), "{up} {how}");
        }
    }
}

/// 往上翻着看步骤，输入框长高，把正文区挤得只剩两行、一行不剩，再矮回来：看着的还在原处。
#[test]
fn steps_stay_while_the_input_box_covers_them() {
    for less in [2, 1, 0] {
        let mut log = walked(12);
        let mut v = View::new(SessionId(0));
        screen(&mut v, &log, 60, 20);
        log.with(|s| v.scroll_src(s, -9));
        speak(&mut v, &lines(0..40));
        finish(&mut v, &mut log, &lines(0..40), END);
        let was = screen(&mut v, &log, 60, 20);
        screen(&mut v, &log, 60, less);
        assert_eq!(screen(&mut v, &log, 60, 20), was, "{less}");
    }
}

/// 往上翻着，从步骤里开始拖选，拖出正文区的下边、自己往下滚到回答里：步骤滚出去了，选中的还从那里起。
#[test]
fn a_selection_that_starts_in_a_step_survives_scrolling_past_it() {
    let mut log = walked(4);
    let mut v = View::new(SessionId(0));
    screen(&mut v, &log, 60, 20);
    log.with(|s| v.scroll_src(s, -5));
    speak(&mut v, &lines(0..60));
    finish(&mut v, &mut log, &lines(0..60), END);
    let y = screen(&mut v, &log, 60, 20).iter().rposition(|r| r.contains("$ 命令")).unwrap() as u16;
    v.sel = v.pos(y, 4).map(|p| (p, p));
    let from = v.sel.unwrap().0;
    for _ in 0..60 {
        log.with(|s| v.pull_src(s, &Geo::flush(60, 25), (9, 21), 20, 0));
        let rows = screen(&mut v, &log, 60, 20);
        assert!(v.sel.is_some_and(|s| s.0 == from), "{rows:#?}");
    }
    // 取消选中以后收；只是点了一下、没有选中字的不算。
    assert!(v.stay != u32::MAX);
    v.sel = Some((from, from));
    screen(&mut v, &log, 60, 20);
    assert_eq!(v.stay, u32::MAX);
}

/// 停在最底部、点开着一步的时候 AI 开口，这几步都还留着：回答长过一屏，照样停在它的开头；人按过 `Ctrl+End` 的才一直跟着。
#[test]
fn a_long_answer_still_stops_at_its_start_under_steps_that_stay() {
    for pressed in [false, true] {
        let log = walked(3);
        let mut v = View::new(SessionId(0));
        click(&mut v, &log, 60, 20, "命令2");
        v.bottom();
        for n in 1..30 {
            speak(&mut v, &lines(0..n));
            screen(&mut v, &log, 60, 20);
            if n == 1 {
                assert!(v.stay != u32::MAX && v.following());
                if pressed {
                    v.bottom();
                }
            }
        }
        assert_eq!(v.following(), pressed);
    }
}

/// 派出了子代理的一行记在一轮的中间：后来插的一句话不另起一轮，正看着的步骤不收，用时、token 从开头算起，和没有派过的一样。
#[test]
fn a_subagent_sent_out_does_not_end_the_turn() {
    let sent = [log::SENT, r#"1","title":"数文件😀","session":"01a2"}},"at":3050}"#].concat();
    let see = |inner: bool| {
        let (mut log, mut v) = (walked(12), View::new(SessionId(0)));
        if inner {
            log.0.insert(log.0.len() - 1, sent.clone());
        }
        screen(&mut v, &log, 60, 20);
        log.with(|s| v.scroll_src(s, -12));
        let parked = screen(&mut v, &log, 60, 20);
        log.0.push(r#"{"k":"user","text":"插一句，结尾是中文","at":6000}"#.into());
        v.need_sync = true;
        assert_eq!(screen(&mut v, &log, 60, 20), parked, "派过 {inner}");
        log.0.push(asst("好了"));
        finish(&mut v, &mut log, "", END);
        v.bottom();
        let end = screen(&mut v, &log, 60, 20).into_iter().rfind(|r| r.contains('▣')).unwrap();
        (end, v.stats.last().map(|s| (s.ms, s.input)))
    };
    let plain = see(false);
    assert_eq!(plain.1.unwrap().0, 4500);
    assert_eq!(see(true), plain);
}
