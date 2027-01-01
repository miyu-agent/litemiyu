//! 后台命令在时间线里：那一步的标题和预览、点开的内容、回报的那一行、概要里的数，和什么时候才读输出文件。
use super::*;

/// 启动一条后台命令的那次请求和它的结果，后面跟着一次请求说的话。
fn started() -> Vec<String> {
    let ask = r#"{"k":"assistant","calls":[{"id":"c1","name":"shell","args":"{\"description\":\"编译，结尾是中文\",\"command\":\"make 全部\\nmake 测试😀\",\"run_in_background\":true}"}],"usage":{"input":10,"output":2,"cache_read":0,"cache_write":0},"model":"供应/模型","first":10,"ms":100,"at":2000}"#;
    let res = r#"{"k":"tool","id":"c1","name":"shell","ok":true,"output":"Started j1 in the background.\n","job":"j1","title":"编译，结尾是中文","at":2100}"#;
    vec![USER.into(), ask.into(), res.into()]
}

/// 又一次请求：看一眼图。
fn look(k: usize) -> [String; 2] {
    let ask = format!(r#"{{"k":"assistant","calls":[{{"id":"v{k}","name":"view","args":"{{\"path\":\"/w/图{k}.png\"}}"}}],"usage":{{"input":10,"output":2,"cache_read":0,"cache_write":0}},"model":"供应/模型","first":10,"ms":100,"at":3000}}"#);
    [ask, format!(r#"{{"k":"tool","id":"v{k}","name":"view","ok":true,"output":"图","at":3100}}"#)]
}

/// 回报的那一行，`how` 是原因那几格。
fn report(how: &str) -> String {
    format!(r#"{{"k":"user","text":"<command-ended job=\"j1\">\n一共两行，结尾是中文\n</command-ended>\n","job":"j1","title":"编译，\n结尾是中文",{how},"at":9000}}"#)
}

const DONE: &str = r#""reason":"exited","exit":0,"ms":81234"#;

/// 只有第 2 行（日志从 0 数）启动的这一条在跑，写了 `out`。
fn runs(out: &str) {
    JOBS.set(vec![(2, File { out: out.into(), runs: true, here: true })]);
    (JOB_READS.set(0), ENDED_READS.set(0));
}

fn file(f: impl FnOnce(&mut File)) {
    JOBS.with_borrow_mut(|j| f(&mut j[0].1));
}

/// 又写了这些；交回要不要重画。
fn writes(v: &mut View, more: &str) -> bool {
    file(|f| f.out.push_str(more));
    v.update(&Update::JobUpdate { job: 1, over: false }).0
}

fn ends(v: &mut View) -> bool {
    file(|f| f.runs = false);
    v.update(&Update::JobUpdate { job: 1, over: true }).0
}

fn numbered(r: core::ops::RangeInclusive<usize>, bar: &str) -> String {
    r.map(|i| format!("{bar}输出第{i}行，结尾是表情😀\n")).collect()
}

fn row(v: &mut View, log: &Log, what: &str) -> u16 {
    // 够高，点开的内容整块都在屏上。
    let rows = screen(v, log, 60, 200);
    rows.iter().position(|r| r.contains(what)).unwrap_or_else(|| panic!("屏上没有 {what}：{rows:#?}")) as u16
}

fn click(v: &mut View, log: &Log, what: &str) {
    let y = row(v, log, what);
    log.with(|s| v.click_src(s, y, 4));
}

/// 新开的界面画出来的（重开会话、切走再切回）。
fn afresh(log: &Log) -> String {
    shown(&mut View::new(SessionId(0)), log)
}

/// 跑着时标题带「后台运行中」，命令的预览一直在，输出的最后 10 行空一行接在它下面；结束以后留在那里，重开也是。
#[test]
fn a_background_command_previews_its_output_below_the_command_and_keeps_it() {
    let _shown = opt::previews();
    let log = Log(started(), true, 0);
    let mut v = View::new(SessionId(0));
    runs("");
    let quiet = shown(&mut v, &log);
    assert!(quiet.ends_with("⠋ $ 编译，结尾是中文 · 后台运行中\n  │ make 全部\n  │ make 测试😀"), "{quiet}");
    assert!(writes(&mut v, &numbered(1..=3, "")));
    let under = |r, end: &str| format!("  │ make 全部\n  │ make 测试😀\n  │\n{}{end}", numbered(r, "  │ "));
    assert!(shown(&mut v, &log).ends_with(under(1..=3, "").trim_end()), "{}", shown(&mut v, &log));
    // 画过的这一帧以后没有新的：一个字节都不读。
    JOB_READS.set(0);
    let (_, t) = tally(|| shown(&mut v, &log));
    assert!(t.is_empty() && JOB_READS.get() == 0, "{t:?}");
    assert!(writes(&mut v, &numbered(4..=12, "")));
    // 还没画的时候又来了：已经要重画了，不再说一遍。
    assert!(!writes(&mut v, "\u{1b}[31m带颜色的\t一行\u{1b}[0m\r\n\n"));
    let text = shown(&mut v, &log);
    assert!(text.ends_with(&format!("后台运行中\n{}", under(4..=12, "  │ 带颜色的    一行"))), "{text}");
    assert_eq!((JOB_READS.get(), &text), (1, &afresh(&log)));
    // 结束的那一刻又写了一行：留下的是最后几行，以后再画不再读文件。
    file(|f| f.out.push_str("末一行，结尾是中文\n"));
    assert!(ends(&mut v));
    JOB_READS.set(0);
    let text = shown(&mut v, &log);
    assert!(text.ends_with(&format!("$ 编译，结尾是中文\n{}", under(6..=12, "  │ 带颜色的    一行\n  │\n  │ 末一行，结尾是中文"))), "{text}");
    screen(&mut v, &log, 60, 12);
    assert_eq!((v.jobs.len(), JOB_READS.get(), &text), (0, 1, &afresh(&log)));
    // 输出文件被删了：只有命令。
    file(|f| f.here = false);
    assert_eq!(afresh(&log), quiet.replace(" · 后台运行中", "").replace('⠋', " "));
}

/// 正在跑的后台命令，那一步左边转着，有几条转几处，AI 自己的那一步也照样转；每一下只写那几格。结束了左边不留记号，结果写在回报
/// 那一行。滚出去了、整段收着就没有转的。
#[test]
fn a_background_command_spins_until_it_ends() {
    let _shown = opt::previews();
    let mut log = Log(vec![USER.into()], true, 0);
    for (j, name) in [(1, "甲"), (2, "乙😀"), (3, "丙"), (4, "丁")] {
        log.0.extend(started().drain(1..).map(|l| l.replace("c1", &format!("c{j}")).replace("j1", &format!("j{j}")).replace("编译", name)));
    }
    log.0.push(ASK.into());
    JOBS.set([2, 4, 6, 8].map(|l| (l, File { out: numbered(1..=2, ""), runs: true, here: true })).into());
    OWED.set(Vec::new());
    let mut v = View::new(SessionId(0));
    let left = |v: &mut View, log: &Log, w: u16| -> Vec<(char, String)> {
        let rows = screen(v, log, w, 60);
        rows.iter().filter_map(|r| r.split_once("$ ").filter(|r| !r.0.contains('│'))).map(|(a, b)| (a.chars().next().unwrap(), b.chars().take(3).collect())).collect()
    };
    for w in [100, 60, 20] {
        // 100 列的时候正文前面还有几格。
        let marks: String = screen(&mut v, &log, w, 60).iter().filter(|r| r.contains("$ ")).map(|r| r.trim_start().chars().next().unwrap()).collect();
        assert_eq!(marks, "⠋⠋⠋⠋⠋", "{w} 列");
        assert_eq!(v.spin.len(), 5);
    }
    assert_eq!(left(&mut v, &log, 60).iter().map(|l| l.0).collect::<String>(), "⠋⠋⠋⠋⠋");
    // 下一格：一处一个字，别的都不重写。
    let (mut scr, g) = (Screen::default(), Geo::flush(60, 65));
    scr.reset(60, 60);
    log.with(|s| v.draw_src(s, &mut scr, &g, (0, 60), 0, &mut Line::new()));
    scr.flush(None);
    // 被浮层盖住的不画：盖着底下三处，就只写上面两处。
    v.draw_spin(&mut scr, &g, v.spin[2].2, 1, &mut Line::new());
    let bytes = String::from_utf8(scr.pending()).unwrap();
    assert_eq!(bytes.matches('⠙').count(), 2, "{bytes:?}");
    v.draw_spin(&mut scr, &g, 60, 1, &mut Line::new());
    let bytes = String::from_utf8(scr.pending()).unwrap();
    assert!(bytes.matches('⠙').count() == 5 && !bytes.contains('$') && bytes.len() < 5 * 48 + 32, "{} {bytes:?}", bytes.len());
    scr.flush(None);
    // 整帧再画一遍，没有要写的：记着的就是屏上的样子。
    log.with(|s| v.draw_src(s, &mut scr, &g, (0, 60), 1, &mut Line::new()));
    assert!(scr.pending().is_empty(), "{:?}", String::from_utf8(scr.pending()));
    scr.flush(None);
    // 选中的反色、停在上面的亮，转一格仍然在；取消以后的那一帧变回平常的样子。
    let (i, k, _) = v.spin[1];
    let mut frame = |v: &mut View, spin: bool| {
        if spin {
            v.draw_spin(&mut scr, &g, 60, 1, &mut Line::new());
        } else {
            log.with(|s| v.draw_src(s, &mut scr, &g, (0, 60), 1, &mut Line::new()));
        }
        let bytes = String::from_utf8(scr.pending()).unwrap();
        scr.flush(None);
        bytes
    };
    (v.hand, v.sel) = (true, Some((pos(i, k, 0), pos(i, k, 40))));
    let picked = frame(&mut v, false);
    assert!(picked.contains("乙😀") && picked.contains("\x1b[0;7") && !picked.contains('甲'), "选中：{picked:?}");
    assert!(!frame(&mut v, true).contains("乙😀"));
    v.sel = None;
    let plain = frame(&mut v, false);
    assert!(plain.contains("乙😀") && !plain.contains("\x1b[0;7"), "取消以后：{plain:?}");
    // 结束了三条，AI 还在跑它自己的那一条：一条的回报进了日志，一条还没有交给模型，一条还没有回报。
    let of = |j: u32, how: &str| report(how).replace("j1", &format!("j{j}"));
    for job in 1..=3 {
        JOBS.with_borrow_mut(|f| f[job as usize - 1].1.runs = false);
        v.update(&Update::JobUpdate { job, over: true });
    }
    log.0.insert(9, of(1, DONE));
    log.2 += 1;
    OWED.set(vec![(2, of(2, r#""reason":"exited","exit":2,"ms":5"#))]);
    assert_eq!(left(&mut v, &log, 60).iter().map(|l| l.0).collect::<String>(), "   ⠋⠋", "结束了的左边什么都没有，结果在回报那一行");
    // 停掉的、重开的也一样。
    OWED.with_borrow_mut(|l| l.push((3, of(3, r#""reason":"stopped","signal":9,"ms":5"#))));
    v = View::new(SessionId(0));
    assert_eq!(left(&mut v, &log, 60).iter().map(|l| l.0).collect::<String>(), "   ⠋⠋");
    OWED.set(Vec::new());
    // AI 说完了：段收成一行，没有转的；展开又转，滚出去了不转。
    let mut log = Log(started(), false, 0);
    log.0.extend([ANSWER.to_string(), END.to_string()]);
    runs("");
    let mut v = View::new(SessionId(0));
    assert!(!shown(&mut v, &log).contains('⠋') && !v.spinning());
    click(&mut v, &log, " · 1s");
    assert!(shown(&mut v, &log).contains("⠋ $ 编译") && v.spinning());
    screen(&mut v, &log, 60, 6);
    v.bottom();
    assert!(!screen(&mut v, &log, 60, 6).join("").contains('⠋') && !v.spinning());
}

/// 往上翻着看的时候 AI 开了口，步骤先不收，里面的后台命令接着转；滚出画面就停。没有点开哪一步的收成概要；点开着的不收，上面多一行概要，翻回来
/// 在挪过的那一行接着转。
#[test]
fn a_background_command_goes_on_spinning_in_steps_that_stay() {
    for opened in [false, true] {
        let mut log = Log(started(), true, 0);
        log.0.extend((0..6).flat_map(look));
        runs("");
        SAID.set(String::new());
        let mut v = View::new(SessionId(0));
        // 转着的那一格在屏上第几行：记着的和画出来的是同一行。
        let turning = |v: &mut View, log: &Log| -> Option<usize> {
            let rows = screen(v, log, 60, 16);
            let y = rows.iter().position(|r| r.contains("⠋ $ 编译"));
            assert_eq!(v.spin.iter().map(|s| s.2 as usize).collect::<Vec<_>>(), y.into_iter().collect::<Vec<_>>(), "{rows:#?}");
            y
        };
        screen(&mut v, &log, 60, 16);
        log.with(|s| v.scroll_src(s, -100));
        let y = turning(&mut v, &log).unwrap();
        if opened {
            log.with(|s| v.click_src(s, y as u16, 4));
            assert_eq!(turning(&mut v, &log), Some(y));
        }
        say(&mut v, &"回答，结尾是表情😀\n\n".repeat(40));
        assert_eq!(turning(&mut v, &log), Some(y));
        assert!(v.stay != u32::MAX);
        log.0.extend([asst(&"回答，结尾是表情😀\n\n".repeat(40)), END.to_string()]);
        log.1 = false;
        v.update(&Update::TurnEnd { stop: StopReason::EndTurn, error: None });
        assert_eq!(turning(&mut v, &log), Some(y));
        v.bottom();
        assert!(turning(&mut v, &log).is_none() && !v.spinning() && v.stay == u32::MAX);
        log.with(|s| v.scroll_src(s, -1000));
        assert_eq!(turning(&mut v, &log), opened.then_some(y + 2));
        let rows = screen(&mut v, &log, 60, 16);
        assert!(rows[y].contains(" · 1s") && !rows[y].contains('$'), "{rows:#?}");
    }
}

/// 命令一结束，回报就画在末尾，只有一行，不管 AI 正在做什么：在跑命令、在想、在写回答、一个字都还没有来。随后来的一步、写下的字都在它上面。写进
/// 日志的时候还是那一行，和重开以后看到的一样；点开着的还点开着。
#[test]
fn a_report_shows_at_once_and_is_never_drawn_twice() {
    let count = |rows: &[String]| rows.iter().filter(|r| r.contains("后台命令完成")).count();
    let trim = |v: &mut View, log: &Log, w: u16| -> Vec<String> {
        let mut rows = screen(v, log, w, 60);
        while rows.last().is_some_and(String::is_empty) {
            rows.pop();
        }
        rows
    };
    for w in [100, 60, 20] {
        for doing in 0..5 {
            for open in [false, true] {
                (SAID.set(String::new()), PENDING.set(String::new()));
                let mut log = Log(started(), true, 0);
                runs("编译好了\n");
                OWED.set(Vec::new());
                let mut v = View::new(SessionId(0));
                let first = trim(&mut v, &log, w);
                match doing {
                    0 => {
                        log.0.push(ASK.into());
                        tool_up(&mut v, "1/c1", ToolStatus::InProgress, Some("跑一下"), None, None);
                    }
                    1 => {
                        PENDING.set("想一想😀".into());
                        v.update(&Update::AgentThoughtChunk { text: "想一想😀" });
                    }
                    2 => say(&mut v, "正在写的回答，结尾是中文\n\n"),
                    3 => _ = v.update(&Update::ToolCall { id: "c9", name: "view", title: "", kind: ToolKind::Other, raw_input: "" }),
                    _ => {}
                }
                let before = trim(&mut v, &log, w);
                assert!(doing == 4 || before != first);
                // 结束了：末尾多出一行（前面空的、接的线算一行），别的一个字都不挪。
                OWED.set(vec![(1, report(DONE))]);
                assert!(ends(&mut v));
                let rows = trim(&mut v, &log, w);
                assert!(count(&rows) == 1 && rows.last().unwrap().contains("● 后台命令完成") && rows.len() == before.len() + 2, "{doing} {rows:#?}");
                let calm = |r: &String| r.replace(" · 后台运行中", "").replace(['⠋', '●'], " ").trim_end().to_string();
                if w > 20 {
                    assert_eq!(rows[..before.len()].iter().map(calm).collect::<Vec<_>>(), before.iter().map(calm).collect::<Vec<_>>());
                }
                // 段在走的接一根线，和一步一样；正在写回答的空一行。
                assert_eq!(rows[before.len()].trim(), if doing == 2 { "" } else { "│" });
                assert_eq!(trim(&mut { let mut f = View::new(SessionId(0)); log.with(|s| f.sync(s)); f }, &log, w).last(), rows.last());
                if open {
                    let y = rows.len() as u16 - 1;
                    log.with(|s| v.click_src(s, y, 4));
                    assert!(trim(&mut v, &log, w).join("").contains("command-ended"));
                }
                let tail = |rows: &[String]| rows[rows.iter().position(|r| r.contains("后台命令完成")).unwrap()..].to_vec();
                let last = tail(&trim(&mut v, &log, w));
                // 再来的都在它上面。
                match doing {
                    0 | 4 => {}
                    1 => {
                        PENDING.set("想一想😀再想想".into());
                        v.update(&Update::AgentThoughtChunk { text: "再想想" });
                    }
                    2 => say(&mut v, "再写一段\n\n又一段😀\n\n"),
                    _ => _ = v.update(&Update::ToolCall { id: "c10", name: "view", title: "", kind: ToolKind::Other, raw_input: "" }),
                }
                assert_eq!(tail(&trim(&mut v, &log, w)), last);
                if doing == 2 {
                    v.update(&Update::ToolCall { id: "c1", name: "shell", title: "", kind: ToolKind::Other, raw_input: "" });
                    assert_eq!(tail(&trim(&mut v, &log, w)), last);
                }
                // 这一次请求的写进日志，回报跟着下一次请求走。
                (SAID.set(String::new()), PENDING.set(String::new()));
                let [ask, done] = look(1);
                match doing {
                    0 => log.0.extend([TOOL1, TOOL2].map(String::from)),
                    1 => log.0.extend([ask.replace("\"calls\"", "\"reasoning\":\"想一想😀再想想\",\"calls\""), done]),
                    2 => log.0.extend([ask.replace("\"calls\"", "\"text\":\"正在写的回答，结尾是中文\\n\\n再写一段\\n\\n又一段😀\\n\\n\",\"calls\""), done]),
                    3 => log.0.extend([ask, done]),
                    _ => {}
                }
                log.0.push(report(DONE));
                OWED.set(Vec::new());
                v.update(&Update::UserMessageChunk { text: "" });
                let rows = trim(&mut v, &log, w);
                assert!(count(&rows) == 1 && rows.join("").contains("command-ended") == open, "{doing} {rows:#?}");
                assert_eq!(tail(&rows)[..last.len()], last);
                if open {
                    let y = rows.iter().position(|r| r.contains("后台命令完成")).unwrap();
                    log.with(|s| v.click_src(s, y as u16, 4));
                }
                assert_eq!(trim(&mut v, &log, w), trim(&mut View::new(SessionId(0)), &log, w), "{doing}");
            }
        }
    }
}

/// 人往上翻着：回报来了、写进日志，屏上的字一行都不挪，只有「跳转到底部」亮起来；视口顶上正好是点开的回报，也留在原处。写进日志有三种先后：跟着
/// 下一次请求走；这一轮打断了，由它开一轮；打断了，还没有轮到它。
#[test]
fn a_report_does_not_move_what_is_being_read() {
    for how in 0..3 {
        let mut log = Log(started(), true, 0);
        log.0.extend((0..20).flat_map(look));
        log.0.push(ASK.into());
        runs("");
        OWED.set(Vec::new());
        let mut v = View::new(SessionId(0));
        screen(&mut v, &log, 60, 12);
        log.with(|s| v.scroll_src(s, -15));
        let before = screen(&mut v, &log, 60, 12);
        assert!(!v.fresh);
        OWED.set(vec![(1, report(DONE))]);
        assert!(ends(&mut v));
        assert!(screen(&mut v, &log, 60, 12) == before && v.fresh);
        // 点开它，视口顶是它的正文。
        let mut late = View::new(SessionId(0));
        screen(&mut late, &log, 60, 12);
        log.with(|s| late.click_src(s, 11, 4));
        late.top = Some((late.items.len() as u32 - 1, 2));
        let inside = screen(&mut late, &log, 60, 3);
        assert!(inside.join("").contains("command-ended") && late.top.is_some(), "{inside:#?}");
        log.0.extend([TOOL1.to_string(), TOOL2.into()]);
        let cut = r#"{"k":"end","reason":"interrupted","at":8000}"#.to_string();
        log.0.extend([vec![report(DONE)], vec![cut.clone(), report(DONE)], vec![cut]][how].clone());
        log.1 = how < 2;
        if how < 2 {
            OWED.set(Vec::new());
        }
        for v in [&mut v, &mut late] {
            if how > 0 {
                v.update(&Update::TurnEnd { stop: StopReason::Cancelled, error: None });
            }
            v.update(&Update::UserMessageChunk { text: "" });
        }
        assert_eq!(screen(&mut v, &log, 60, 12), before, "{how}");
        assert_eq!(screen(&mut late, &log, 60, 3), inside, "{how}");
        assert_eq!(seg_items(&late), seg_items(&{ let mut f = View::new(SessionId(0)); log.with(|s| f.sync(s)); f }), "{how}");
    }
    OWED.set(Vec::new());
}

/// 往上翻着看步骤，AI 答完了，步骤还没有收，这时后台命令结束：回报画在末尾、写进日志、又开一轮，屏上的字都不动。不看了步骤照样收成概要，回报还是一行；
/// 点开着的回报，AI 再开口、你再说一句，都不自己合上。
#[test]
fn a_report_below_steps_that_stay_moves_nothing_and_closes_nothing() {
    let mut log = Log(started(), true, 0);
    log.0.extend((0..12).flat_map(look));
    runs("");
    OWED.set(Vec::new());
    SAID.set(String::new());
    let mut v = View::new(SessionId(0));
    screen(&mut v, &log, 60, 12);
    log.with(|s| v.scroll_src(s, -5));
    let was = screen(&mut v, &log, 60, 12);
    assert!(was.iter().any(|r| r.contains("查看")) && !was.join("").contains("编译"), "{was:#?}");
    let answer = "回答，结尾是表情😀\n\n".repeat(20);
    say(&mut v, &answer);
    assert_eq!(screen(&mut v, &log, 60, 12), was);
    log.0.extend([asst(&answer), END.to_string()]);
    log.1 = false;
    v.update(&Update::TurnEnd { stop: StopReason::EndTurn, error: None });
    OWED.set(vec![(1, report(DONE))]);
    ends(&mut v);
    assert_eq!(screen(&mut v, &log, 60, 12), was);
    assert_eq!(v.due, 1);
    log.0.push(report(DONE));
    log.1 = true;
    OWED.set(Vec::new());
    v.update(&Update::UserMessageChunk { text: "" });
    assert_eq!(screen(&mut v, &log, 60, 12), was);
    assert!(v.due == 0 && v.stay != u32::MAX);
    v.bottom();
    screen(&mut v, &log, 60, 12);
    let all = screen(&mut v, &log, 60, 200);
    assert_eq!(v.stay, u32::MAX);
    assert!(!all.join("").contains("查看") && all.iter().filter(|r| r.contains("后台命令完成")).count() == 1, "{all:#?}");
    // 点开回报；AI 对它的回答、你的下一句都不合上它。
    click(&mut v, &log, "后台命令完成");
    SAID.set(String::new());
    say(&mut v, "知道了😀");
    screen(&mut v, &log, 60, 200);
    log.0.extend([asst("知道了😀"), END.to_string(), USER.to_string()]);
    v.update(&Update::UserMessageChunk { text: "" });
    v.bottom();
    assert!(screen(&mut v, &log, 60, 200).join("").contains("一共两行，结尾是中文"));
}

/// 停着看末尾一条点开着的回报（它长过一屏，或者下面还有别的回报）：另一条后台命令又有了输出、AI 在它上面接着写、写进日志、又做了一步，它的字都
/// 留在原处；这一轮打断了、由它开一轮的也一样。滚动以后标题还在上半截的也是，在下半截的，留在原处的是它上面的。
#[test]
fn an_opened_report_being_read_stays_while_more_is_written_above_it() {
    let _shown = opt::previews();
    let long = |n: usize| report(DONE).replace("一共两行，结尾是中文", &"输出一行，结尾是表情😀\\n".repeat(n));
    for (w, rows, more, cut) in [(60, 30, 0, false), (20, 30, 0, true), (60, 3, 8, false), (60, 3, 8, true), (60, 3, 2, false)] {
        let h = if more > 0 { 24 } else { 14 };
        let mut log = Log(started(), true, 0);
        log.0.extend(started().drain(1..).map(|l| l.replace("c1", "c2").replace("j1", "j2").replace("编译", "测试😀")));
        JOBS.set([2, 4].map(|l| (l, File { out: String::new(), runs: l == 4, here: true })).into());
        let owed: Vec<(u32, String)> = [(1, long(rows))].into_iter().chain((3..3 + more).map(|n| (n, report(DONE).replace("j1", &format!("j{n}"))))).collect();
        OWED.set(owed.clone());
        SAID.set(String::new());
        let mut v = View::new(SessionId(0));
        screen(&mut v, &log, w, h);
        let y = v.drawn.iter().position(|d| d.0 as usize == v.end() && d.1 == 0).unwrap();
        log.with(|s| v.click_src(s, y as u16, 4));
        let was = screen(&mut v, &log, w, h);
        let y = was.iter().position(|r| r.contains("后台命令完成")).unwrap();
        // 比一屏高的，标题就在固定的那句话下面，上面看不出在动。另一种的上面露着那条后台命令。
        assert!(v.top.is_some() && if more > 0 { was[..y].iter().any(|r| r.contains("$ 测试😀")) } else { y == 2 }, "{was:#?}");
        // 刚点开的，在下半截也一样。
        assert_eq!(y > h as usize / 2, more == 2, "{was:#?}");
        // 换了宽窄，它的字重新折行，标题还在那一行。
        assert!(screen(&mut v, &log, w + 5, h)[y].contains("后台命令完成"));
        assert_eq!(screen(&mut v, &log, w, h)[y..], was[y..]);
        let same = |v: &mut View, log: &Log, what: &str| {
            let now = screen(v, log, w, h);
            // 步骤之间的那根线随着是不是同一段来去，不算。
            let words = |r: &[String]| r[y..].iter().map(|r| if r.trim() == "│" { String::new() } else { r.clone() }).collect::<Vec<_>>();
            assert_eq!(words(&now), words(&was), "{what}");
            assert!(more == 0 || now[..y] != was[..y], "{what}");
        };
        JOBS.with_borrow_mut(|j| j[1].1.out = "甲\n乙😀\n".into());
        v.update(&Update::JobUpdate { job: 2, over: false });
        same(&mut v, &log, "又有了输出");
        for _ in 0..3 {
            say(&mut v, "回答，结尾是表情😀\n\n");
            same(&mut v, &log, "又写了一段");
        }
        // 一帧之内又写了两段、写进日志、又做了一步。
        say(&mut v, &"回答，结尾是表情😀\n\n".repeat(2));
        log.0.push(asst(&"回答，结尾是表情😀\n\n".repeat(5)));
        if cut {
            log.0.push(r#"{"k":"end","reason":"interrupted","at":8000}"#.into());
            v.update(&Update::TurnEnd { stop: StopReason::Cancelled, error: None });
        }
        log.0.extend(owed.into_iter().map(|l| l.1));
        OWED.set(Vec::new());
        v.update(&Update::UserMessageChunk { text: "" });
        log.0.extend(look(9));
        v.update(&Update::ToolCallUpdate { id: "", status: ToolStatus::Completed, title: None, raw_input: None, delta: None, text: None });
        same(&mut v, &log, "写进了日志");
        assert_eq!((v.due, v.eyed), (0, 0));
    }
    // 窗口很矮，刚重排过，下面还有别的，它有几行还没有数过，这时写进了日志：照日志里的数。
    let mut log = Log(started(), true, 0);
    runs("");
    file(|f| f.runs = false);
    let owed: Vec<(u32, String)> = (1..5).map(|n| (n, long(3).replace("j1", &format!("j{n}")))).collect();
    OWED.set(owed.clone());
    let mut v = View::new(SessionId(0));
    screen(&mut v, &log, 60, 3);
    let p = v.end();
    v.items[p].open = 1;
    v.touch(p as u32, 2);
    v.top = Some((p as u32, 1));
    let was = screen(&mut v, &log, 60, 3);
    log.with(|s| v.relay(s));
    assert!(was[0].contains("后台命令完成") && v.items[p].h == UNK, "{was:#?}");
    v.top = Some((p as u32, 1));
    log.0.extend(owed.into_iter().map(|l| l.1));
    OWED.set(Vec::new());
    v.update(&Update::UserMessageChunk { text: "" });
    assert_eq!(screen(&mut v, &log, 60, 3), was);
    // 点开以后又滚了几行，也滚出去过；还没有画就又写了的，也按滚动以后的算。
    let mut log = Log(started(), true, 0);
    log.0.extend((0..6).flat_map(look));
    runs("");
    OWED.set(vec![(1, long(30))]);
    SAID.set(String::new());
    let mut v = View::new(SessionId(0));
    screen(&mut v, &log, 60, 12);
    log.with(|s| v.click_src(s, 11, 4));
    screen(&mut v, &log, 60, 12);
    assert!(v.eyed > 0);
    let (mut said, mut met) = (String::new(), [0; 3]);
    for (n, by) in [3, -1, -3, -1, -2, -2, -3, 4, -1, -500, 0].into_iter().enumerate() {
        log.with(|s| v.scroll_src(s, by));
        let title = |rows: &[String]| rows.iter().position(|r| r.contains("后台命令完成"));
        let was = screen(&mut v, &log, 60, 12);
        let more = format!("第 {n} 句，结尾是中文😀\n\n");
        said += &more;
        say(&mut v, &more);
        let now = screen(&mut v, &log, 60, 12);
        let (kept, k) = match title(&was) { Some(y) if y < 6 => (y..12, 0), Some(y) => (0..y - 1, 1), None => (0..12, 2) };
        assert_eq!(now[kept.clone()], was[kept], "滚 {by}：{was:#?}{now:#?}");
        assert!(k != 1 || title(&now) != title(&was));
        met[k] += 1;
    }
    assert!(met.iter().all(|&n| n > 1), "{met:?}");
    // 回到了底部，还没有画它就写进了日志：接着跟，不再停回它的标题。
    let len = log.0.len();
    for key in [true, false] {
        log.0.truncate(len);
        log.2 += 1;
        OWED.set(vec![(1, long(30))]);
        screen(&mut v, &log, 60, 12);
        click(&mut v, &log, "后台命令完成");
        screen(&mut v, &log, 60, 12);
        log.with(|s| v.scroll_src(s, 5000));
        let up = (0..60).find(|_| {
            log.with(|s| v.scroll_src(s, -1));
            v.eyed > 0
        });
        assert!(up.is_some());
        if key { v.bottom() } else { log.with(|s| v.scroll_src(s, 5000)) }
        log.0.extend([asst(&said), long(30)]);
        OWED.set(Vec::new());
        v.update(&Update::UserMessageChunk { text: "" });
        screen(&mut v, &log, 60, 12);
        assert!(v.following(), "{key}");
    }
}

/// 正看着后台命令输出的中间，它结束了：字都留在原处，标题左边不再转，也不留记号；回报写进日志以后也一样。
#[test]
fn a_command_that_ends_while_its_output_is_read_stops_turning() {
    for how in [DONE, r#""reason":"exited","exit":2"#] {
        let mut log = Log(started(), true, 0);
        let mut v = View::new(SessionId(0));
        runs(&numbered(1..=60, ""));
        click(&mut v, &log, "$ 编译");
        screen(&mut v, &log, 60, 16);
        log.with(|s| v.scroll_src(s, -5000));
        let was = screen(&mut v, &log, 60, 16);
        let y = was.iter().position(|r| r.contains("$ 编译")).unwrap();
        assert!(was[y].contains("后台运行中") && v.jobs[0].read, "{was:#?}");
        OWED.set(vec![(1, report(how))]);
        ends(&mut v);
        let there = |v: &mut View, log: &Log| {
            let now = screen(v, log, 60, 16);
            assert!(now[y].trim_start().starts_with("$ 编译") && !now[y].contains("后台运行中"), "{now:#?}");
            assert_eq!(now[y + 1..], was[y + 1..]);
        };
        there(&mut v, &log);
        log.0.push(report(how));
        OWED.set(Vec::new());
        v.update(&Update::UserMessageChunk { text: "" });
        there(&mut v, &log);
    }
}

/// 停在最底部，点开着末尾的回报：它上面的回答写过一屏，也不跳去回答的开头，写进日志以后也一样。没有点开的照样停在开头。
#[test]
fn an_answer_above_an_opened_report_does_not_take_it_off_the_screen() {
    for open in [true, false] {
        let mut log = Log(started(), true, 0);
        runs("");
        file(|f| f.runs = false);
        OWED.set(vec![(1, report(DONE))]);
        SAID.set(String::new());
        let mut v = View::new(SessionId(0));
        screen(&mut v, &log, 60, 14);
        if open {
            log.with(|s| v.click_src(s, v.drawn.iter().position(|d| d.0 as usize == v.end() && d.1 == 0).unwrap() as u16, 4));
        }
        let was = screen(&mut v, &log, 60, 14);
        let at = was.iter().position(|r| r.contains("后台命令完成")).unwrap();
        let tail = was[at..].iter().filter(|r| !r.is_empty()).count();
        assert_eq!(tail > 2, open);
        for _ in 0..12 {
            say(&mut v, "回答，结尾是表情😀\n\n");
            screen(&mut v, &log, 60, 14);
        }
        let there = |v: &mut View, log: &Log| {
            let rows = screen(v, log, 60, 14);
            (v.following(), rows.iter().any(|r| r.contains("后台命令完成")), rows.iter().any(|r| r.contains("一共两行，结尾是中文")))
        };
        assert_eq!(there(&mut v, &log), (open, open, open));
        log.0.extend([asst(&"回答，结尾是表情😀\n\n".repeat(12)), report(DONE)]);
        OWED.set(Vec::new());
        v.update(&Update::UserMessageChunk { text: "" });
        assert_eq!(there(&mut v, &log), (open, open, open));
    }
}

/// 选中了末尾那一行回报里的字，这时来了新的一步，排在它上面：选中的还是那几个字。
#[test]
fn a_selection_in_a_report_moves_with_it() {
    let mut log = Log(started(), true, 0);
    log.0.extend([ANSWER.to_string(), END.to_string(), USER.to_string()]);
    runs("");
    file(|f| f.runs = false);
    OWED.set(vec![(1, report(DONE))]);
    let mut v = View::new(SessionId(0));
    let y = screen(&mut v, &log, 60, 40).iter().position(|r| r.contains("后台命令完成")).unwrap() as u16;
    v.sel = v.pos(y, 4).zip(v.pos(y, 16));
    let was = super::pick::copied(&mut v, &log);
    assert!(was.contains("命令完成"), "{was}");
    log.0.push(ASK.into());
    let rows = screen(&mut v, &log, 60, 40);
    assert!(rows.iter().position(|r| r.contains("后台命令完成")).unwrap() > y as usize && v.sel.is_some(), "{rows:#?}");
    assert_eq!(super::pick::copied(&mut v, &log), was);
    // 交给 AI 了，那一行换成日志里的：不再选着。
    OWED.set(Vec::new());
    log.0.extend([TOOL1.to_string(), TOOL2.into(), report(DONE)]);
    screen(&mut v, &log, 60, 40);
    assert!(v.sel.is_none());
}

/// 模型先发了调用才开口：那一步先拿掉，再接在这句话的后面。人在看点开着的回报，它里面的字不动。
#[test]
fn a_report_being_read_stays_when_the_steps_above_it_move() {
    let mut log = Log(started(), true, 0);
    log.0.extend([ANSWER.to_string(), END.to_string(), USER.to_string()]);
    runs("");
    file(|f| f.runs = false);
    OWED.set(vec![(1, report(DONE))]);
    let mut v = View::new(SessionId(0));
    log.with(|s| v.sync(s));
    super::call(&mut v, "c9", "view", "{");
    click(&mut v, &log, "后台命令完成");
    v.top = Some((v.items.len() as u32 - 1, 2));
    let inside = screen(&mut v, &log, 60, 3);
    assert!(inside.join("").contains("command-ended"), "{inside:#?}");
    say(&mut v, "先说一句，结尾是中文😀");
    assert_eq!(screen(&mut v, &log, 60, 3), inside);
    assert_eq!(v.items.iter().rev().map(|it| it.kind as u8).take(3).collect::<Vec<_>>(), [Kind::User as u8, Kind::Steps as u8, Kind::Reply as u8]);
    OWED.set(Vec::new());
}

/// 段在走的时候，段里的一步和末尾的回报一次只点开一处，和都在段里一样。
#[test]
fn a_report_and_the_steps_above_it_open_one_at_a_time() {
    let mut log = Log(started(), true, 0);
    log.0.extend(look(1));
    runs("");
    file(|f| f.runs = false);
    OWED.set(vec![(1, report(DONE))]);
    let mut v = View::new(SessionId(0));
    let open = |v: &View| v.items.iter().map(|it| (it.open > 0) as u8).collect::<Vec<_>>();
    click(&mut v, &log, "查看");
    assert_eq!(open(&v), [0, 1, 0]);
    click(&mut v, &log, "后台命令完成");
    assert_eq!(open(&v), [0, 0, 1]);
    assert!(shown(&mut v, &log).contains("  <command-ended job="));
    click(&mut v, &log, "查看");
    assert_eq!(open(&v), [0, 1, 0]);
    assert!(!shown(&mut v, &log).contains("command-ended"));
    OWED.set(Vec::new());
}

/// 接在提示符下面的，还没有交给 AI 的回报不画：写出去的改不了。交的时候照日志里的先后，在你的话下面。
#[test]
fn a_report_waits_for_the_log_at_the_prompt() {
    runs("");
    file(|f| f.runs = false);
    OWED.set(vec![(1, report(DONE))]);
    let mut log = Log(started(), false, 0);
    log.0.extend([ANSWER.to_string(), END.to_string()]);
    // 全屏里已经画着的，换到提示符下面时去掉。
    let mut v = View::new(SessionId(0));
    log.with(|s| v.sync(s));
    assert_eq!((v.due, v.items.last().unwrap().line), (1, LATE | 1));
    log.0.push(USER.into());
    log.1 = true;
    v.begin(false);
    assert_eq!((v.due, v.items.len()), (0, v.end()));
    let first = v.items.len() as u32 + 1;
    log.with(|s| v.sync(s));
    v.strip = Some(Strip { first, lead: true, item: first, from: Mark::default() });
    assert!(!at_the_prompt(&mut v, &log).contains("后台命令完成"));
    log.0.push(report(DONE));
    OWED.set(Vec::new());
    let text = at_the_prompt(&mut v, &log);
    assert!(text.contains("后台命令完成"), "{text}");
}

/// 每一条是什么、占日志的哪几行。
fn seg_items(v: &View) -> Vec<(u32, u16, u8)> {
    v.items.iter().map(|it| (it.line, it.n, it.kind as u8)).collect()
}

/// 和人的话一起送的回报，日志里跟在话后面，画在话上面：说话的时候它不往下跳，重开也一样。
#[test]
fn a_report_sent_with_what_you_say_stays_above_it() {
    let mut log = Log(started(), false, 0);
    log.0.extend([ANSWER.to_string(), END.to_string()]);
    runs("");
    // 你停的不叫醒 AI：空闲着，那一行已经在末尾。
    let gone = report(r#""reason":"stopped","ms":5"#);
    OWED.set(vec![(1, gone.clone())]);
    file(|f| f.runs = false);
    let mut v = View::new(SessionId(0));
    let rows = |v: &mut View, log: &Log| -> Vec<String> { screen(v, log, 60, 40).into_iter().filter(|r| !r.is_empty()).collect() };
    let was = rows(&mut v, &log);
    assert!(was.last().unwrap().contains("● 后台命令已停止"), "{was:#?}");
    log.0.push(r#"{"k":"user","text":"接着说一句😀","at":9000}"#.to_string());
    log.1 = true;
    v.update(&Update::UserMessageChunk { text: "接着说一句😀" });
    // 话画过一帧，回报才跟着写进日志，也一样。
    rows(&mut v, &log);
    log.0.push(gone);
    OWED.set(Vec::new());
    v.update(&Update::UserMessageChunk { text: "" });
    let now = rows(&mut v, &log);
    assert_eq!(now[..was.len()], was);
    assert!(now[was.len()..].join("").contains("接着说一句😀") && now.iter().filter(|r| r.contains("后台命令")).count() == 1, "{now:#?}");
    assert_eq!(rows(&mut View::new(SessionId(0)), &log), now);
    // 撤回了：回报还没有交给模型，又在末尾。
    let n = log.0.len();
    log.0[n - 2..].iter_mut().for_each(|l| *l = l.replacen("\"k\":\"user\"", "\"k\":\"-\"", 1));
    log.0.push(format!(r#"{{"k":"withdraw","skip":[[{},{n}]]}}"#, n - 2));
    (log.1, log.2) = (false, log.2 + 1);
    KEPT.set(n as u32 - 2);
    OWED.set(vec![(1, report(r#""reason":"stopped","ms":5"#))]);
    assert_eq!(rows(&mut v, &log), was);
    KEPT.set(0);
    OWED.set(Vec::new());
}

/// 接在提示符下面画出来的字节。
fn at_the_prompt(v: &mut View, log: &Log) -> String {
    let mut scr = Screen::default();
    scr.below(60);
    let g = Geo { cw: 57, ..Geo::default() };
    log.with(|s| {
        v.sync(s);
        v.print_src(s, &mut scr, &g, 39, 0, &mut Line::new())
    });
    String::from_utf8(scr.pending()).unwrap()
}

/// 接在提示符下面的写出去就不再改：后台命令的那一步左边一直空着，不转，也不画结果。
#[test]
fn a_background_step_keeps_no_mark_at_the_prompt() {
    let log = Log(started(), true, 0);
    let print = || {
        let mut v = View::new(SessionId(0));
        v.strip = Some(Strip { first: 1, lead: true, item: 1, from: Mark::default() });
        at_the_prompt(&mut v, &log)
    };
    OWED.set(Vec::new());
    runs("");
    let running = print();
    assert!(running.contains("后台运行中"), "{running}");
    file(|f| f.runs = false);
    let over = print();
    // AI 自己正在等的那一处照旧转。
    assert!(over.contains("编译") && running.matches('⠋').count() == over.matches('⠋').count(), "{running}\n{over}");
    OWED.set(vec![(1, report(r#""reason":"exited","exit":2,"ms":5"#))]);
    assert_eq!(print(), over);
    OWED.set(Vec::new());
}

/// 行数是配置项：3 就是最后三行；0 是只有命令的预览，不为它读输出文件，也不重画。
#[test]
fn the_rows_of_background_output_follow_the_setting_and_none_reads_nothing() {
    let _shown = opt::previews();
    let _back = opt::Back;
    let log = Log(started(), true, 0);
    opt::BACKGROUND_ROWS.set(3);
    runs(&numbered(1..=8, ""));
    let text = afresh(&log);
    // 命令有两行，比三行的一半多：输出让出一行。
    assert!(text.ends_with(format!("测试😀\n  │\n{}", numbered(7..=8, "  │ ")).trim_end()), "{text}");
    opt::BACKGROUND_ROWS.set(4);
    assert!(afresh(&log).ends_with(format!("测试😀\n  │\n{}", numbered(5..=8, "  │ ")).trim_end()));
    opt::BACKGROUND_ROWS.set(0);
    JOB_READS.set(0);
    let mut v = View::new(SessionId(0));
    let text = shown(&mut v, &log);
    assert!(text.ends_with("后台运行中\n  │ make 全部\n  │ make 测试😀"), "{text}");
    assert!(!writes(&mut v, "又一行\n"));
    assert_eq!((shown(&mut v, &log), JOB_READS.get()), (text, 0));
    // 点开的照样跟着输出走。
    click(&mut v, &log, "后台运行中");
    assert_eq!(shown(&mut v, &log).lines().last(), Some("    又一行"));
    assert!(writes(&mut v, "再一行\n"));
    assert_eq!(shown(&mut v, &log).lines().last(), Some("    再一行"));
    assert!(ends(&mut v));
    // 结束了、没有点开的也不读。
    JOB_READS.set(0);
    let text = afresh(&log);
    assert!(text.ends_with("$ 编译，结尾是中文\n  │ make 全部\n  │ make 测试😀") && JOB_READS.get() == 0, "{text}");
}

/// 那一步不在屏上（滚出去了、整段收着）：出输出、结束都不重画、不读输出文件；滚回来是现在的样子。
#[test]
fn a_background_command_off_the_screen_reads_nothing_and_asks_for_no_frame() {
    let _shown = opt::previews();
    let mut log = Log(started(), true, 0);
    log.0.extend((0..20).flat_map(look));
    let mut v = View::new(SessionId(0));
    runs(&numbered(1..=2, ""));
    let small = |v: &mut View| screen(v, &log, 60, 12).join("\n");
    assert!(!small(&mut v).contains("后台运行中"));
    let (mut before, mut read) = (small(&mut v), 0);
    let unseen = |v: &mut View, redraw: bool, before: &str| {
        assert!(!redraw, "不在屏上，不用重画");
        let (text, t) = tally(|| small(v));
        assert!(text == before && t.is_empty() && JOB_READS.get() == read, "{t:?} {}", JOB_READS.get());
    };
    let redraw = writes(&mut v, &numbered(3..=9, ""));
    unseen(&mut v, redraw, &before);
    // 滚到头：读一次，画的是现在的。
    log.with(|s| v.scroll_src(s, -200));
    assert!(small(&mut v).ends_with(&format!("测试😀\n  │\n{}", numbered(1..=3, "  │ ").trim_end())), "{}", small(&mut v));
    assert_eq!(JOB_READS.get(), 1);
    read = 1;
    // 再滚走，它又写、又结束：都不管；滚回来是结束了的样子。
    v.bottom();
    before = small(&mut v);
    let unseen = |v: &mut View, redraw: bool| {
        assert!(!redraw && small(v) == before && JOB_READS.get() == read);
    };
    let redraw = writes(&mut v, "没人看的一行\n");
    unseen(&mut v, redraw);
    // 要重画是为了末尾的那一行回报（这里没有）。
    assert!(ends(&mut v));
    unseen(&mut v, false);
    log.with(|s| v.scroll_src(s, -200));
    let text = small(&mut v);
    assert!(text.contains("$ 编译，结尾是中文\n  │ make 全部\n") && !text.contains("后台运行中") && text.ends_with(numbered(1..=3, "  │ ").trim_end()), "{text}");
    // 滚回来的那一帧读一次，留下最后几行。
    assert_eq!((JOB_READS.get(), v.jobs.len()), (read + 1, 0));

    // 走完、收成一行的段：里面的那一条留着，字不留；结束了就不留。
    let mut log = Log(started(), false, 0);
    log.0.extend([ANSWER.to_string(), END.to_string()]);
    runs(&numbered(1..=20, ""));
    let mut v = View::new(SessionId(0));
    let text = shown(&mut v, &log);
    assert!(text.contains(" · 1s\n") && !writes(&mut v, "一行\n") && shown(&mut v, &log) == text);
    assert_eq!((JOB_READS.get(), v.jobs.len()), (0, 1));
    // 展开就看得到，收起来字就放掉。
    click(&mut v, &log, " · 1s");
    assert!(shown(&mut v, &log).contains("测试😀\n  │\n  │ 输出第12行") && !v.jobs[0].text.is_empty());
    click(&mut v, &log, " · 1s");
    assert!(shown(&mut v, &log) == text && v.jobs[0].text.is_empty());
    assert!(ends(&mut v) && v.jobs.is_empty() && shown(&mut v, &log) == text);
}

/// 点开：命令全文和输出的最后一截（4 kB，从一行的开头起），跟着新的输出走；结束以后还是它。合上以后是预览。
/// 点的那一步一屏放不下，标题推到固定的那句话下面。文件被删了的，写启动时的那一句。
#[test]
fn an_opened_background_command_shows_the_end_of_its_output_before_and_after_it_ends() {
    let mut log = Log(started(), true, 0);
    log.0.extend(look(1));
    let mut v = View::new(SessionId(0));
    runs(&numbered(1..=400, ""));
    // 30 行的窗口里点预览的字。
    let rows = screen(&mut v, &log, 60, 30);
    let title = rows.iter().position(|r| r.contains("后台运行中")).unwrap();
    log.with(|s| v.click_src(s, title as u16 + 1, 4));
    assert!(title > 2 && screen(&mut v, &log, 60, 30)[2].contains("后台运行中"));
    let tall = |v: &mut View, log: &Log| screen(v, log, 60, 200);
    let rows = tall(&mut v, &log);
    let y = rows.iter().position(|r| r == "    make 测试😀").unwrap();
    assert!(rows[y - 1] == "    make 全部" && rows[y + 1].is_empty(), "{rows:#?}");
    let said: Vec<&String> = rows[y + 2..].iter().take_while(|r| !r.is_empty()).collect();
    assert!(said.iter().map(|r| r.len() - 3).sum::<usize>() <= 4096 && said.len() > 90 && said[0].starts_with("    输出第") && said.last().unwrap().contains("第400行"), "{said:?}");
    assert!(writes(&mut v, "最后一行，结尾是中文\n"));
    let rows = tall(&mut v, &log);
    assert!(rows.contains(&"    最后一行，结尾是中文".to_string()) && rows == tall(&mut { let mut f = View::new(SessionId(0)); tall(&mut f, &log); click(&mut f, &log, "后台运行中"); f }, &log));
    // 结束了：标题的字和转圈的去掉，内容不变。
    assert!(ends(&mut v));
    let over = tall(&mut v, &log);
    assert_eq!(over, rows.iter().map(|r| r.replace(" · 后台运行中", "").replace('⠋', " ")).collect::<Vec<_>>());
    assert!(v.jobs.is_empty());
    click(&mut v, &log, "$ 编译");
    assert_eq!(shown(&mut v, &log), afresh(&log));
    // 输出文件被删了。
    file(|f| f.here = false);
    click(&mut v, &log, "$ 编译");
    let text = shown(&mut v, &log);
    assert!(text.contains("    make 测试😀\n\n    Started j1 in the background.\n"), "{text}");
    // 点开着的时候删的：不崩，再点还认得。
    file(|f| f.here = true);
    (click(&mut v, &log, "$ 编译"), click(&mut v, &log, "$ 编译"));
    assert!(tall(&mut v, &log).iter().any(|r| r.contains("最后一行，结尾是中文")));
    file(|f| f.here = false);
    for h in [30, 5, 200] {
        screen(&mut v, &log, 40, h);
        screen(&mut v, &log, 60, h);
    }
    click(&mut v, &log, "$ 编译");
    assert_eq!(shown(&mut v, &log), afresh(&log));
}

/// 它的标题滚到视口上面去了、预览还露着一截：行数变了，下面的内容留在原处。
#[test]
fn rows_that_come_and_go_above_the_viewport_do_not_move_what_is_below() {
    let _shown = opt::previews();
    let mut log = Log(started(), true, 0);
    log.0.extend((0..20).flat_map(look));
    let mut v = View::new(SessionId(0));
    runs(&numbered(1..=6, ""));
    screen(&mut v, &log, 60, 12);
    log.with(|s| v.scroll_src(s, -200));
    screen(&mut v, &log, 60, 12);
    let title = v.drawn.iter().position(|d| d.2 > 1).unwrap() as isize;
    log.with(|s| v.scroll_src(s, title + 7));
    let rows = screen(&mut v, &log, 60, 12);
    // 头两行（输出的第 4、5 行）盖着固定的那句话。
    assert!(rows[0] == "┃ 你好" && rows[2].contains("输出第6行"), "{rows:#?}");
    let below = rows.iter().position(|r| r.contains("图0.png")).unwrap();
    // 多出四行（一共 10 行）；再结束，输出留着；文件也没了的，只剩命令的两行。
    assert!(writes(&mut v, &numbered(7..=10, "")));
    let rows = screen(&mut v, &log, 60, 12);
    assert_eq!(rows.iter().position(|r| r.contains("图0.png")), Some(below), "{rows:#?}");
    assert!(rows[below - 2].contains("输出第10行"), "{rows:#?}");
    let mut was = View::new(SessionId(0));
    screen(&mut was, &log, 60, 12);
    // 露过面才读它的输出。
    log.with(|s| was.scroll_src(s, -200));
    screen(&mut was, &log, 60, 12);
    was.top = v.top;
    assert_eq!(screen(&mut was, &log, 60, 12), rows);
    assert!(ends(&mut was));
    assert_eq!(screen(&mut was, &log, 60, 12), rows);
    runs(&numbered(1..=10, ""));
    file(|f| f.here = false);
    assert!(ends(&mut v));
    let rows = screen(&mut v, &log, 60, 12);
    assert!(rows[2].contains("make 测试") && rows.iter().position(|r| r.contains("图0.png")) == Some(below), "{rows:#?}");
    // 标题在视口的头两行里、被固定的那句话盖着的也一样。
    for y in [0, 1] {
        runs(&numbered(1..=5, ""));
        let mut log = Log(started(), true, 0);
        log.0.extend((0..20).flat_map(look));
        let mut v = View::new(SessionId(0));
        screen(&mut v, &log, 60, 12);
        log.with(|s| v.scroll_src(s, -200));
        screen(&mut v, &log, 60, 12);
        let title = v.drawn.iter().position(|d| d.2 > 1).unwrap() as isize;
        log.with(|s| v.scroll_src(s, title - y));
        let rows = screen(&mut v, &log, 60, 12);
        assert!(rows[0] == "┃ 你好" && rows.iter().all(|r| !r.contains("$ 编译")), "{rows:#?}");
        let below = rows.iter().position(|r| r.contains("图0.png")).unwrap();
        assert!(writes(&mut v, &numbered(6..=8, "")));
        let after = screen(&mut v, &log, 60, 12).iter().position(|r| r.contains("图0.png")).unwrap();
        assert_eq!(after, below, "标题在第 {y} 行");
    }
}

/// 选着的时候预览多出几行，选中的不作数了；只是换了几行、行数一样的，还选着。
#[test]
fn a_selection_over_background_output_goes_when_its_rows_grow() {
    for (lines, kept) in [(2, false), (40, true)] {
        let log = Log(started(), true, 0);
        let mut v = View::new(SessionId(0));
        runs(&numbered(1..=lines, ""));
        screen(&mut v, &log, 60, 30);
        let item = v.jobs[0].item;
        v.sel = Some((pos(item, 0, 0), pos(item, 2, 4)));
        assert!(writes(&mut v, &numbered(lines + 1..=lines + 2, "")));
        let rows = screen(&mut v, &log, 60, 30);
        assert!(rows.iter().any(|r| r.contains(&format!("输出第{}行", lines + 2))), "{rows:#?}");
        assert_eq!(v.picked(), kept, "原来 {lines} 行");
    }
}

/// 回合中间来的回报是这一段里的一步，段不断开；概要里数它。每一种原因写成什么、图标什么颜色；点开是原文。
#[test]
fn a_report_inside_a_turn_is_a_step_and_is_counted() {
    let _shown = opt::previews();
    let (good, bad, dim) = (Sty::of(Role::Good), theme::ERROR, theme::DIM);
    for (how, icon, sty, said) in [
        (DONE, "●", good, "后台命令完成 · 编译， 结尾是中文 · 1m 21s"),
        (r#""reason":"exited","exit":2,"ms":5"#, "✗", bad, "后台命令失败 · 编译， 结尾是中文 · 退出码 2"),
        (r#""reason":"exited","signal":9,"ms":5"#, "✗", bad, "后台命令失败 · 编译， 结尾是中文 · 信号 9"),
        (r#""reason":"stopped","signal":9,"ms":5"#, "●", dim, "后台命令已停止 · 编译， 结尾是中文"),
        (r#""reason":"timed_out","signal":9,"ms":5"#, "●", dim, "后台命令已停止 · 编译， 结尾是中文 · 运行超时"),
        (r#""reason":"too_large","signal":9,"ms":5"#, "●", dim, "后台命令已停止 · 编译， 结尾是中文 · 输出超出上限"),
        (r#""reason":"aborted""#, "●", dim, "后台命令已停止 · 编译， 结尾是中文 · mi 已退出"),
        (r#""reason":"restarted","ms":5"#, "●", dim, "后台命令已停止 · 编译， 结尾是中文 · mi 已退出"),
    ] {
        JOBS.set(Vec::new());
        let mut log = Log(started(), true, 0);
        log.0.push(report(how));
        log.0.extend(look(1));
        let mut v = View::new(SessionId(0));
        let text = shown(&mut v, &log);
        assert!(text.contains(&format!("  │ make 测试😀\n  │\n  {icon} {said}\n  │\n  ⚙ 查看 · /w/图1.png")), "{text}");
        let y = row(&mut v, &log, "后台命令");
        let (at, k) = (v.cache.iter().position(|l| l.item == v.drawn[y as usize].0).unwrap(), v.drawn[y as usize].1);
        let l = v.row_at(at, k as usize).unwrap().0;
        assert!(l.spans.iter().any(|s| s.1 == sty) && l.spans.last().unwrap().1 == dim, "{said} {:?}", l.spans);
        log.with(|s| v.click_src(s, y, 4));
        let text = shown(&mut v, &log);
        assert!(text.contains("    <command-ended job=\"j1\">\n    一共两行，结尾是中文\n    </command-ended>\n"), "{text}");
        // 走完了：收成一行，里面数着它；没有断成两段。
        log.1 = false;
        log.0.extend([ANSWER.to_string(), END.to_string()]);
        let text = afresh(&log);
        assert!(text.contains("  编译，… · 1 tool · 1 background command finished · 1s\n\n  好了。") && !text.contains("后台命令"), "{text}");
        log.0.insert(4, report(DONE));
        assert!(afresh(&log).contains(" · 1 tool · 2 background commands finished · 1s\n"), "{}", afresh(&log));
    }
}

/// 子代理的报告，`how` 是为什么报告、用时那几格。
fn told(how: &str) -> String {
    format!(r#"{{"k":"user","text":"<subagent-report job=\"j2\" title=\"数一数，结尾是中文\">\n一共三个文件😀\n</subagent-report>\n","job":"j2","title":"数一数，\n结尾是中文",{how},"at":9000}}"#)
}

/// 子代理的报告写明是子代理，为什么报告的各写各的：不说成后台命令，做完了的不说成停了。没有用时的是旧版写的，或者上次退出时没有做完的。
/// 点开是原文；概要里和后台命令的回报分开说。
#[test]
fn a_report_of_a_subagent_says_so() {
    let (good, bad, dim) = (Sty::of(Role::Good), theme::ERROR, theme::DIM);
    for (how, icon, sty, zh, en, more) in [
        (r#""report":"done","agent":true,"session":"子","ms":81234,"spent":[{"model":"p/m"}]"#, "●", good, "子代理完成", "Subagent done", " · 1m 21s"),
        (r#""report":"done","agent":true,"session":"子""#, "●", good, "子代理完成", "Subagent done", ""),
        (r#""report":"aborted","agent":true,"session":"子","ms":5"#, "✗", bad, "子代理出错", "Subagent stopped on an error", ""),
        (r#""report":"aborted","agent":true,"session":"子","quiet":true"#, "●", dim, "子代理已停止", "Subagent stopped", " · mi 已退出"),
        (r#""report":"stopped","agent":true,"session":"子","ms":5"#, "●", dim, "子代理已停止", "Subagent stopped", ""),
        (r#""report":"undone","agent":true,"session":"子""#, "●", dim, "子代理已停止", "Subagent stopped", ""),
        (r#""report":"waiting","agent":true,"session":"子","ms":5"#, "●", dim, "子代理等待回复", "Subagent waiting for a reply", ""),
        (r#""report":"scheduled","agent":true,"session":"子","ms":5"#, "●", dim, "子代理定时继续", "Subagent scheduled to continue", ""),
    ] {
        JOBS.set(Vec::new());
        let mut log = Log(started(), true, 0);
        log.0.push(told(how));
        log.0.extend(look(1));
        let mut v = View::new(SessionId(0));
        let text = shown(&mut v, &log);
        assert!(text.contains(&format!("\n  {icon} {zh} · 数一数， 结尾是中文{more}\n  │\n  ⚙ 查看 · /w/图1.png")), "{text}");
        let y = row(&mut v, &log, zh);
        let (at, k) = (v.cache.iter().position(|l| l.item == v.drawn[y as usize].0).unwrap(), v.drawn[y as usize].1);
        let l = v.row_at(at, k as usize).unwrap().0;
        assert!(l.spans.iter().any(|s| s.1 == sty) && l.spans.last().unwrap().1 == dim, "{zh} {:?}", l.spans);
        log.with(|s| v.click_src(s, y, 4));
        let text = shown(&mut v, &log);
        assert!(text.contains("    一共三个文件😀\n    </subagent-report>\n") && !text.contains("后台命令"), "{text}");
        for w in 4..60 {
            let rows = screen(&mut View::new(SessionId(0)), &log, w, 30);
            assert!(rows.iter().all(|r| text::width(r) <= w as usize), "{w} {rows:#?}");
        }
        // 走完了：概要行里后台命令、子代理的报告各数各的，命令的在前；没有的那一种不写。
        log.1 = false;
        log.0.extend([ANSWER.to_string(), END.to_string()]);
        let _back = opt::Back;
        let sum = |log: &Log, lang: &str, said: &str| {
            assert_eq!(opt::config(&[("ui.language", lang)]), []);
            let rows = screen(&mut View::new(SessionId(0)), log, 120, 40);
            assert!(rows.iter().any(|r| r.trim() == format!("编译，结尾是中文 · {said} · 1s")), "{said} {rows:#?}");
        };
        sum(&log, "en", "1 tool · 1 subagent report");
        sum(&log, "zh", "1 个工具 · 1 份子代理报告");
        log.0.insert(4, told(how));
        sum(&log, "en", "1 tool · 2 subagent reports");
        log.0.insert(4, report(DONE));
        sum(&log, "en", "1 tool · 1 background command finished · 2 subagent reports");
        sum(&log, "zh", "1 个工具 · 1 个后台命令完成 · 2 份子代理报告");
        for w in 4..60 {
            let rows = screen(&mut View::new(SessionId(0)), &log, w, 30);
            assert!(rows.iter().all(|r| text::width(r) <= w as usize), "{w} {rows:#?}");
        }
        // 自成一条的（它开的一轮）也是这样一行。
        opt::config(&[("ui.language", "en")]);
        let alone = Log([USER.to_string(), ANSWER.into(), END.into(), told(how), ANSWER.into(), END.into()].into(), false, 0);
        assert!(afresh(&alone).contains(&format!("\n\n  {icon} {en} · 数一数， 结尾是中文")), "{}", afresh(&alone));
    }
}

/// 启动它的那一行压缩掉了，后来才回报：对得上，点开是原文；启动的那一步照样点得开。
#[test]
fn a_report_after_a_compaction_still_goes_with_its_command() {
    runs("第一行，结尾是中文\n");
    let mut log = Log(started(), true, 0);
    log.0.push(format!(r#"{{"k":"compact","upto":{},"trigger":"auto","list":1,"context":"<active-command job=\"j1\" title=\"编译\">\n在跑😀\n</active-command>\n","summary":"","before":9000,"after":300,"at":2200}}"#, log.0.len()));
    log.0.extend(look(1));
    let mut v = View::new(SessionId(0));
    let text = shown(&mut v, &log);
    assert!(text.contains("  编译，结尾是中文 · 1s\n\n  ● 上下文已压缩：") && !text.contains("active-command"), "{text}");
    ends(&mut v);
    log.0.push(report(DONE));
    log.0.extend(look(2));
    v.update(&Update::UserMessageChunk { text: "" });
    let text = shown(&mut v, &log);
    assert!(text.contains("● 后台命令完成 · 编译， 结尾是中文 · 1m 21s"), "{text}");
    assert_eq!(text, afresh(&log));
    click(&mut v, &log, "后台命令完成");
    assert!(shown(&mut v, &log).contains("    <command-ended job=\"j1\">\n    一共两行，结尾是中文\n    </command-ended>\n"));
    // 前面那一段展开，再点开启动它的那一步。
    click(&mut v, &log, "编译，结尾是中文 · 1s");
    click(&mut v, &log, "$ 编译");
    let text = shown(&mut v, &log);
    assert!(text.contains("    make 测试😀\n\n    第一行，结尾是中文\n"), "{text}");
}

/// 空闲时来的回报自己开一个回合：和步骤的标题一样的一行，记号的颜色照结果，字暗；后面接着模型的话。点开是交给模型的原文，标题和原文
/// 铺在同一块底色里，点哪里都合上；窄到放不下的截掉。跟在人的话后面的也是这样。
#[test]
fn a_report_that_opens_a_turn_is_one_line() {
    JOBS.set(Vec::new());
    let mut log = Log(started(), false, 0);
    log.0.extend([ANSWER.to_string(), END.to_string(), report(DONE), ANSWER.to_string(), END.to_string()]);
    let mut v = View::new(SessionId(0));
    let text = shown(&mut v, &log);
    assert!(text.contains("\n\n  ● 后台命令完成 · 编译， 结尾是中文 · 1m 21s\n\n  好了。"), "{text}");
    assert!(!text.contains("command-ended") && !text.contains("background command finished"), "{text}");
    let block = ["  ● 后台命令完成 · 编译， 结尾是中文 · 1m 21s", "", "    <command-ended job=\"j1\">", "    一共两行，结尾是中文", "    </command-ended>", ""];
    for k in 0..block.len() as u16 {
        let y = row(&mut v, &log, "后台命令完成");
        let wide = text::width("● 后台命令完成 · 编译， 结尾是中文 · 1m 21s") as u16;
        assert!(v.target(y, 4).is_some() && v.target(y, wide - 1) == v.target(y, 4) && v.target(y, wide).is_none(), "字右边的空白不是它");
        log.with(|s| v.click_src(s, y, 4));
        let rows = screen(&mut v, &log, 60, 200);
        let top = rows.iter().position(|r| r.contains("后台命令完成")).unwrap();
        assert!(rows[top..top + block.len()] == block && rows[top + block.len()..].starts_with(&["".into(), "  好了。".into()]), "{rows:#?}");
        let at = v.cache.iter().position(|l| l.item == v.drawn[top].0).unwrap();
        assert!((0..block.len()).all(|k| v.row_at(at, k).unwrap().1.shade) && (v.target(top as u16 - 1, 4), v.target((top + block.len()) as u16, 4)) == (None, None));
        log.with(|s| v.click_src(s, top as u16 + k, 4));
        assert_eq!(shown(&mut v, &log), text, "点第 {k} 行合上");
    }
    // 和人的话一起送的，画在话上面；记号的颜色照结果。
    for (how, icon, sty, said) in [
        (DONE, "●", Sty::of(Role::Good), "完成 · 编译， 结尾是中文 · 1m 21s"),
        (r#""reason":"exited","exit":2,"ms":5"#, "✗", theme::ERROR, "失败 · 编译， 结尾是中文 · 退出码 2"),
        (r#""reason":"stopped","signal":9,"ms":5"#, "●", theme::DIM, "已停止 · 编译， 结尾是中文"),
    ] {
        let log = Log(vec![USER.into(), report(how), ANSWER.into(), END.into()], false, 0);
        let mut v = View::new(SessionId(0));
        let text = shown(&mut v, &log);
        assert!(text.starts_with(&format!("  {icon} 后台命令{said}\n\n┃\n┃ 你好\n")) && text.contains("┃\n\n  好了。"), "{text}");
        let spans = &v.row_at(v.cache.iter().position(|l| l.item == 0).unwrap(), 0).unwrap().0.spans;
        assert_eq!((spans[0].1, spans.last().unwrap().1), (sty, theme::DIM));
    }
    // 正文很长，两次读的交界落在后面那几格里的随便哪里：写的一样。
    let len = log.0[5].len();
    for pad in 2 * CHUNK - len..2 * CHUNK - len + 160 {
        let mut log = Log(log.0.clone(), false, 0);
        log.0[5] = log.0[5].replace("一共两行", &("x".repeat(pad) + "一共两行"));
        assert!(afresh(&log).contains("  ● 后台命令完成 · 编译， 结尾是中文 · 1m 21s\n"), "{pad} {}", afresh(&log));
    }
    for w in 4..60 {
        assert!(screen(&mut View::new(SessionId(0)), &log, w, 40).iter().all(|r| text::width(r) <= w as usize));
    }
}

/// 窄的窗口：标题截短，「后台运行中」留着；连它也放不下就不写。它前面的分隔符照配置里的。
#[test]
fn a_narrow_window_cuts_the_title_before_the_note() {
    let _back = opt::Back;
    let log = Log(started(), true, 0);
    runs("一行，结尾是表情😀\n");
    for (sep, from) in [(" · ", 18), ("／", 17), (" —— 结尾是表情😀 —— ", 37)] {
        assert_eq!(opt::config(&[("icon.separator", sep)]), []);
        for w in 4..60 {
            let rows = screen(&mut View::new(SessionId(0)), &log, w, 30);
            assert!(rows.iter().all(|r| text::width(r) <= w as usize), "{w} {rows:#?}");
            let title = rows.iter().find(|r| r.contains('$')).unwrap();
            assert_eq!((title.contains("后台运行中"), title.contains(&format!("{sep}后台运行中"))), (w >= from, w >= from), "{w} {title}");
        }
    }
}

/// 回报那一步的图标和几处分隔符照配置里的；失败了的还是出错的图标。
#[test]
fn a_report_follows_the_icon_and_the_separator_of_the_config() {
    let _back = opt::Back;
    assert_eq!(opt::config(&[("icon.background", "#"), ("icon.separator", "／"), ("icon.error", "!")]), []);
    for (how, said) in [
        (DONE, "# 后台命令完成／编译， 结尾是中文／1m 21s\n"),
        (r#""reason":"exited","exit":2,"ms":5"#, "! 后台命令失败／编译， 结尾是中文／退出码 2\n"),
        (r#""reason":"exited","signal":9,"ms":5"#, "! 后台命令失败／编译， 结尾是中文／信号 9\n"),
        (r#""reason":"stopped","signal":9,"ms":5"#, "# 后台命令已停止／编译， 结尾是中文\n"),
        (r#""reason":"timed_out","signal":9,"ms":5"#, "# 后台命令已停止／编译， 结尾是中文／运行超时\n"),
    ] {
        JOBS.set(Vec::new());
        let mut log = Log(started(), true, 0);
        log.0.push(report(how));
        let text = afresh(&log) + "\n";
        assert!(text.ends_with(said) && !text.contains(" · "), "{text}");
    }
}

/// 点开着的后台命令，人往上翻着看它输出的中间：又来多少输出、它结束了，屏上的字都留在原处；末尾露出来的、滚出去再回来的、回到底部的是最新的。
#[test]
fn reading_the_middle_of_background_output_keeps_the_words_in_place() {
    let (mut seed, mut met) = (std::env::var(own!("TEST_SEED")).map_or(35, |s| s.parse::<u64>().unwrap()), [0; 4]);
    let mut rnd = |n: usize| {
        seed = seed.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
        (seed >> 33) as usize % n
    };
    for round in 0..150 {
        let mut log = Log(started(), true, 0);
        log.0.extend((0..[0, 3, 30][rnd(3)]).flat_map(look));
        let (mut v, mut n) = (View::new(SessionId(0)), [3, 60, 400][rnd(3)]);
        runs(&numbered(1..=n, ""));
        click(&mut v, &log, "$ 编译");
        let (mut w, mut h) = ([24, 60, 100][rnd(3)], [3, 6, 20, 45][rnd(4)]);
        for step in 0..40 {
            let was = screen(&mut v, &log, w, h);
            let Some(j) = v.jobs.first() else { break };
            let (held, over, lit) = (j.read, j.over, v.fresh);
            match rnd(6) {
                op @ 0..=2 if !over => {
                    let draw = if op == 2 && rnd(4) == 0 {
                        ends(&mut v)
                    } else {
                        let more = [1, 9, 300][rnd(3)];
                        n += more;
                        writes(&mut v, &numbered(n + 1 - more..=n, ""))
                    };
                    let now = screen(&mut v, &log, w, h);
                    if held {
                        met[0] += 1;
                        assert!(v.fresh && draw == (v.jobs[0].over || !lit), "第 {round} 轮第 {step} 步：没有变，「跳转到底部」刚亮起来的那一下才画");
                        // 结束了的，标题上的字去掉。
                        let same = |(a, b): (&String, &String)| a == b || v.jobs[0].over && a.contains("$ 编译");
                        assert!(was.iter().zip(&now).all(same), "第 {round} 轮第 {step} 步：{was:#?}{now:#?}");
                        assert!(!v.jobs[0].over || now.iter().all(|r| !r.contains("后台运行中")), "第 {round} 轮第 {step} 步：{now:#?}");
                    }
                }
                3 | 4 => log.with(|s| v.scroll_src(s, [-3, 3, -17, 17, -5000, 5000][rnd(6)])),
                5 => (w, h) = ([24, 60, 100][rnd(3)], [3, 6, 20, 45][rnd(4)]),
                _ => {}
            }
            // 露着的，不是先前就在看中间，就是最新的；结束了的换过就不留着。
            screen(&mut v, &log, w, h);
            if let Some(j) = v.jobs.first().filter(|j| !(held && j.read) && v.on_screen(0)) {
                met[1] += 1;
                assert!(!j.over && Some(&j.text) == log.with(|s| (s.job_out)(2, &mut Vec::new())).as_ref(), "第 {round} 轮第 {step} 步");
            }
            met[2] += v.jobs.is_empty() as usize;
            met[3] += (held && !v.jobs.first().is_some_and(|j| j.read)) as usize;
        }
    }
    assert!(met.iter().all(|&n| n > 20), "{met:?}");
}

/// 点开着正在跑的命令，跑到一半挪到后台：人往上翻着的，屏上的字留在原处，后来的输出也不挪它；回到底部是最新的，跟着底部的当场就是。
#[test]
fn a_command_moved_to_the_background_keeps_the_words_in_place() {
    for up in [0, 5, 30] {
        let mut log = Log(vec![USER.into(), ASK.into()], true, 0);
        let mut v = View::new(SessionId(0));
        tool_up(&mut v, "1/c1", ToolStatus::InProgress, Some("列目录"), None, None);
        click(&mut v, &log, "$ 列目录");
        screen(&mut v, &log, 60, 20);
        tool_up(&mut v, "1/c1", ToolStatus::InProgress, None, None, Some(&numbered(1..=400, "")));
        screen(&mut v, &log, 60, 20);
        log.with(|s| v.scroll_src(s, -up));
        let was = screen(&mut v, &log, 60, 20);
        tool_up(&mut v, "1/c1", ToolStatus::InProgress, None, None, Some(&numbered(401..=600, "")));
        log.0.push(r#"{"k":"tool","id":"c1","name":"shell","ok":true,"output":"Started j1 in the background.\n","job":"j1","title":"列目录","at":7000}"#.into());
        runs(&numbered(1..=600, ""));
        tool_up(&mut v, "1/c1", ToolStatus::Completed, None, None, None);
        for k in 0..5 {
            let now = screen(&mut v, &log, 60, 20);
            if up > 0 {
                assert_eq!(now, was, "往上翻了 {up} 行，第 {k} 次");
                assert!(!writes(&mut v, &numbered(601 + k * 9..=609 + k * 9, "")));
            } else {
                assert!(now.iter().any(|r| r.contains(&format!("第{}行", 600 + k))), "{now:#?}");
                writes(&mut v, &numbered(601 + k..=601 + k, ""));
            }
        }
        v.bottom();
        let last = 600 + if up > 0 { 45 } else { 5 };
        assert!(screen(&mut v, &log, 60, 20).iter().any(|r| r.contains(&format!("第{last}行"))));
    }
}

/// 点开着的后台命令，末一行字露在屏上的（点开时整块露得全、推到窗口最下面的，往下翻到末尾的）：跟着新的输出走，结束的时候看到的是最后几行。
#[test]
fn background_output_whose_last_words_show_keeps_up() {
    for n in [3, 8, 60] {
        let mut log = Log(started(), true, 0);
        log.0.extend((0..30).flat_map(look));
        // 标题以外，那一步占的行数：两行命令、`n` 行输出、三行空的。
        for h in [n as u16 + 7, n as u16 + 9, 20] {
            for low in 0..3 {
                let mut v = View::new(SessionId(0));
                runs(&numbered(1..=n, ""));
                screen(&mut v, &log, 60, h);
                log.with(|s| v.scroll_src(s, -5000));
                let y = screen(&mut v, &log, 60, h).iter().position(|r| r.contains("$ 编译")).unwrap();
                log.with(|s| v.click_src(s, y as u16, 4));
                let said = |v: &mut View, n: usize| screen(v, &log, 60, h).iter().position(|r| r.contains(&format!("第{n}行")));
                while said(&mut v, n).is_none_or(|y| y + 1 + low > h as usize) {
                    log.with(|s| v.scroll_src(s, 1));
                }
                // 末一行字在窗口最下面、它下面露着空的那一行、再露着一行。
                log.with(|s| v.scroll_src(s, low as isize));
                assert!(said(&mut v, n).is_some() && v.top.is_some() && !v.jobs[0].read, "{n} 行、窗口 {h}、{low}");
                assert!(writes(&mut v, &numbered(n + 1..=n + 1, "")) && !v.jobs[0].fresh);
                screen(&mut v, &log, 60, h);
                assert_eq!(v.jobs[0].text.lines().last(), Some(numbered(n + 1..=n + 1, "").trim_end()), "{n} 行、窗口 {h}、{low}");
            }
        }
    }
}

/// 上面一条的预览变矮的那一帧，正在看着中间的那一条照样停在原处：屏上哪一行是什么，要在重排别的以前认。
#[test]
fn a_preview_that_shrinks_does_not_end_the_reading_below_it() {
    let mut held = 0;
    for h in 90..130 {
        let mut log = Log(vec![USER.into()], true, 0);
        for (j, name) in [(1, "甲"), (2, "乙"), (3, "丙")] {
            log.0.extend(started().drain(1..).map(|l| l.replace("c1", &format!("c{j}")).replace("j1", &format!("j{j}")).replace("编译", name)));
        }
        log.0.extend((0..30).flat_map(look));
        JOBS.set([2, 4, 6].map(|l| (l, File { out: numbered(1..=400, ""), runs: true, here: true })).into());
        let mut v = View::new(SessionId(0));
        click(&mut v, &log, "$ 丙");
        let end = |v: &mut View, job: u32| {
            JOBS.with_borrow_mut(|j| j[job as usize - 1].1.runs = false);
            v.update(&Update::JobUpdate { job, over: true });
        };
        // 头一条结束了，末一条补到它的位子上：排在第二条的前面。
        end(&mut v, 1);
        let y = row(&mut v, &log, "$ 乙") as isize;
        assert_eq!(v.jobs.iter().map(|j| j.no).collect::<Vec<_>>(), [3, 2]);
        screen(&mut v, &log, 60, h);
        log.with(|s| v.scroll_src(s, -5000));
        // 第二条的预览只露着末两行。
        log.with(|s| v.scroll_src(s, y + 7));
        let was = screen(&mut v, &log, 60, h);
        if !v.jobs[0].read {
            continue;
        }
        held += 1;
        end(&mut v, 2);
        JOBS.with_borrow_mut(|j| j[2].1.out.push_str(&numbered(401..=405, "")));
        v.update(&Update::JobUpdate { job: 3, over: false });
        let now = screen(&mut v, &log, 60, h);
        let from = was.iter().position(|r| r.contains("$ 丙")).unwrap();
        assert_eq!(was[from..], now[from..], "窗口 {h} 行");
    }
    assert!(held > 20, "{held}");
}

/// 预览只露着下面几行的后台命令结束了，输出文件也没了，预览变矮，比露着的还矮：它下面的几步留在原处，上面多露出几行来。
#[test]
fn a_preview_that_shrinks_above_the_viewport_leaves_what_is_below_in_place() {
    let _shown = opt::previews();
    for up in 1..13 {
        let mut log = Log((0..9).flat_map(|k| if k == 0 { vec![USER.to_string()] } else { look(k).to_vec() }).collect(), true, 0);
        let line = log.0.len() as u32 + 1;
        log.0.extend(started().split_off(1));
        log.0.extend((20..40).flat_map(look));
        let mut v = View::new(SessionId(0));
        runs(&numbered(1..=30, ""));
        JOBS.with_borrow_mut(|j| j[0].0 = line);
        let y = row(&mut v, &log, "$ 编译") as isize;
        screen(&mut v, &log, 60, 24);
        log.with(|s| v.scroll_src(s, -5000));
        // 标题滚到固定的那句话上面 `up` 行。
        log.with(|s| v.scroll_src(s, y - 2 + up));
        let was = screen(&mut v, &log, 60, 24);
        assert!(!was.iter().any(|r| r.contains("$ 编译")) && (up < 4 || was[2].contains("输出第")), "{was:#?}");
        file(|f| f.here = false);
        assert!(ends(&mut v));
        let now = screen(&mut v, &log, 60, 24);
        let from = was.iter().position(|r| r.contains("图20.png")).unwrap();
        assert_eq!(was[from..], now[from..], "滚过 {up} 行");
    }
}

/// 点开末尾几条回报里的头一条，一行一行往下翻，翻过了它，再翻回来：每次只挪一行，不跳回它的标题。
#[test]
fn scrolling_past_an_opened_report_does_not_jump_back_to_it() {
    for w in [60, 20] {
        let mut log = Log(started(), true, 0);
        log.0.extend((0..4).flat_map(look));
        runs("");
        file(|f| f.runs = false);
        let of = |n: usize| report(DONE).replace("j1", &format!("j{n}")).replace("一共两行，结尾是中文", &"输出一行，结尾是表情😀\\n".repeat(n * 5 % 23 + 1));
        OWED.set((1..12).map(|n| (n as u32, of(n))).collect());
        SAID.set(String::new());
        let mut v = View::new(SessionId(0));
        screen(&mut v, &log, w, 14);
        log.with(|s| v.scroll_src(s, -14));
        let y = screen(&mut v, &log, w, 14).iter().position(|r| r.contains("后台命令完成")).unwrap();
        log.with(|s| v.click_src(s, y as u16, 4));
        let mut was = screen(&mut v, &log, w, 14);
        let i = v.items.iter().position(|it| it.open > 0).unwrap() as u32;
        let mut past = 0;
        for by in [1isize; 24].into_iter().chain([-1; 24]) {
            log.with(|s| v.scroll_src(s, by));
            let now = screen(&mut v, &log, w, 14);
            if v.following() {
                break;
            }
            // 头两行可能盖着固定的那句话。
            let same = if by > 0 { now[2..13] == was[3..14] } else { now[3..14] == was[2..13] };
            assert!(same, "宽 {w}，滚 {by}，视口顶 {:?}\n{was:#?}\n{now:#?}", v.top);
            past += v.top.is_some_and(|t| t.0 > i) as usize;
            was = now;
        }
        assert!(past > 1 && v.items[i as usize].open > 0, "宽 {w}：{past}");
    }
}

/// 点开着的一条回报，手里只有中间的一行，再要前后都多出来的一截：一趟就排全，前面补的、后面补的都还是点开的样子。
#[test]
fn an_opened_report_held_in_the_middle_is_laid_whole_in_one_go() {
    JOBS.set(Vec::new());
    let mut log = Log(started(), false, 0);
    log.0.extend([ANSWER.into(), END.into(), report(DONE).replace("一共两行，结尾是中文", r"甲\n乙\n丙\n丁\n戊😀"), ANSWER.into(), END.into()]);
    for w in [60, 20] {
        let mut v = View::new(SessionId(0));
        let y = screen(&mut v, &log, w, 24).iter().position(|r| r.contains("后台命令完成")).unwrap();
        log.with(|s| v.click_src(s, y as u16, 4));
        screen(&mut v, &log, w, 24);
        let i = v.items.iter().position(|it| it.open > 0).unwrap() as u32;
        assert!(v.items[i as usize].h > 8);
        v.touch(i, 2);
        log.with(|s| {
            v.lay(s, i, (4, 1));
            let at = v.lay(s, i, (2, 6));
            assert_eq!((v.cache[at].at, v.cache[at].rows.len()), (2, 6), "宽 {w}");
        });
    }
}
