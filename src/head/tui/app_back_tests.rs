//! 没送出去的几条退回来：话接在一起，命令不和别的字接上；放不进输入框的按 ↑ 翻得到。看的是真的交给 shell、模型的各是什么。
use super::*;

/// 放进框里：`!` 开头的是人自己运行的命令。
fn put(app: &mut App, line: &str) {
    let (first, rest) = line.split_at(line.starts_with('!') as usize);
    app.input.turn(!first.is_empty());
    app.on_input(term::Input::Paste(rest.into()));
    app.menu = None;
}

fn sent(app: &mut App, line: &str) {
    put(app, line);
    press(app, Key::Enter, 0);
}

/// 框里的，命令前面补上 `!`。
fn boxed(app: &App) -> String {
    [if app.input.bang() { "!" } else { "" }, app.input.text()].concat()
}

/// 按 ↑ 翻到上一份，几行的先走到头一行。
fn up(app: &mut App) -> String {
    let was = boxed(app);
    (0..9).find(|_| {
        press(app, Key::Up, 0);
        boxed(app) != was
    });
    boxed(app)
}

/// 日志里 `from` 行以后，运行过的命令（`!` 开头）、开的循环（`/loop` 开头）、交给模型的话，各写一条。
fn done(app: &App, from: usize) -> Vec<String> {
    let log = app.core.log(app.view.sid);
    let mut out = Vec::new();
    for i in (from..log.len()).filter(|&i| log.entries()[i].kind == log::USER) {
        let line = String::from_utf8(log.line(i).to_vec()).unwrap();
        let v = crate::base::json::root(&line).unwrap();
        let text = |k: &str| v.child(k).map(|v| {
            let mut s = String::new();
            v.unescape_into(&mut s);
            s
        });
        out.push(text("shell").map(|s| format!("!{s}")).or_else(|| text("typed")).or_else(|| text("text")).unwrap());
    }
    out
}

fn told(n: usize) -> String {
    let mut s = String::new();
    if n > 0 {
        tx::KEPT_BACK.num(n as u64, &mut s);
    }
    s
}

const CMD: &str = "!echo 甲😀";
const CMD2: &str = "!echo 乙";
const LOOP: &str = "/loop 1m 看看，结尾是中文";
const LOOP2: &str = "/loop 2m 再看";
const SAY: &str = "echo 说的话，不是命令";

/// 排着几条、框里写着 `draft` 的时候停下来（`how` 是 `/stop` 的，框里原来的先清掉）：框里是什么，按 ↑ 依次翻到什么，回到框里按 Enter 真的做了什么。
#[test]
fn a_command_never_joins_other_words_on_the_way_back() {
    let _back = opt::Back;
    let both = "echo 说的话，不是命令\n\n第二句";
    let cases: &[(&[&str], &str, &str, &[&str], &[&str])] = &[
        // 一条、框空着的和以前一样。
        (&[CMD], "", CMD, &[], &[CMD]),
        (&[LOOP], "", LOOP, &[], &[LOOP]),
        (&[SAY], "", SAY, &[], &[SAY]),
        (&[SAY, "第二句"], "", both, &[], &[both]),
        (&[SAY], "草稿", "echo 说的话，不是命令\n\n草稿", &[], &["echo 说的话，不是命令\n\n草稿"]),
        // 有话有命令：话进框，命令不进，先后都一样。
        (&[CMD, SAY], "", SAY, &[CMD], &[SAY]),
        (&[SAY, CMD], "", SAY, &[CMD], &[SAY]),
        (&[LOOP, SAY], "", SAY, &[LOOP], &[SAY]),
        (&[SAY, LOOP], "", SAY, &[LOOP], &[SAY]),
        (&[SAY, CMD, "第二句", LOOP], "", both, &[CMD, LOOP], &[both]),
        // 都是命令：头一条进框。循环另外排着，不知道是先说的还是后说的，算在最前面。
        (&[CMD, CMD2], "", CMD, &[CMD2], &[CMD]),
        (&[CMD, LOOP2], "", LOOP2, &[CMD], &[LOOP2]),
        // 框里有草稿：命令不进；草稿自己是命令的，话也不进。
        (&[CMD], "草稿", "草稿", &[CMD], &["草稿"]),
        (&[LOOP], "草稿", "草稿", &[LOOP], &["草稿"]),
        (&[SAY], CMD2, CMD2, &[SAY], &[CMD2]),
        (&[CMD], CMD2, CMD2, &[CMD], &[CMD2]),
        (&[SAY, CMD], LOOP2, LOOP2, &[CMD, SAY], &[LOOP2]),
        // 只有一个 `!` 的算空着。
        (&[SAY], "!", SAY, &[], &[SAY]),
        // 一次比平常留的份数还多，都翻得到。
        (&[CMD, SAY, CMD2, LOOP, "!echo 丙", "!echo 丁"], "", SAY, &["!echo 丁", "!echo 丙", CMD2, CMD, LOOP], &[SAY]),
    ];
    for (k, &(wait, draft, want, kept, ran)) in cases.iter().enumerate() {
        for stop in [false, true] {
            // `/stop` 要用输入框。`/loop` 排着时只有它停得掉。
            if stop && !draft.is_empty() || !stop && wait.iter().any(|w| w.starts_with("/loop")) && draft.is_empty() {
                continue;
            }
            let what = format!("第 {k} 种，{wait:?}，草稿 {draft:?}，/stop {stop}");
            let (mut app, fake, _) = queued("cross-back");
            app.core.unsay(app.view.sid, 0);
            // 以前清掉的一份，先挤它。
            put(&mut app, "以前清掉的");
            app.input.clear();
            wait.iter().for_each(|w| sent(&mut app, w));
            app.toast = None;
            if stop {
                sent(&mut app, "/stop");
            } else {
                put(&mut app, draft);
                // 循环等的是这一轮结束，打断的不还它：在界面上停掉的同 `/stop`。
                if wait.iter().any(|w| w.starts_with("/loop")) { app.core.stop(app.view.sid, &mut app.lp); } else { app.interrupt() }
            }
            calm(&mut app);
            assert_eq!((boxed(&app).as_str(), toast(&app)), (want, told(kept.len()).as_str()), "{what}");
            let got: Vec<String> = kept.iter().map(|_| up(&mut app)).collect();
            assert_eq!(got, kept, "{what}");
            for _ in 0..20 {
                if boxed(&app) != want {
                    press(&mut app, Key::Down, 0);
                }
            }
            assert_eq!(boxed(&app), want, "{what}");
            let (from, n) = (app.core.log(app.view.sid).len(), fake.bodies().len());
            app.menu = None;
            press(&mut app, Key::Enter, 0);
            calm(&mut app);
            assert_eq!(done(&app, from), ran, "{what}");
            // 不管哪一种，模型那边都没有拼在一起的命令。
            for b in &fake.bodies()[n..] {
                assert!(!b.contains("\\n\\n!echo") && !b.contains("\\n\\n/loop"), "{what}：{b}");
            }
        }
    }
}

/// 鼠标点排着的一条，取回来也是这样。
#[test]
fn clicking_a_waiting_one_follows_the_same_rules() {
    for (wait, draft, want, kept) in [(CMD, "", CMD, None), (CMD, "草稿", "草稿", Some(CMD)), (SAY, "草稿", "echo 说的话，不是命令\n\n草稿", None), (SAY, CMD2, CMD2, Some(SAY)), (CMD, CMD2, CMD2, Some(CMD))] {
        let (mut app, _fake, _) = queued("cross-back-click");
        app.core.unsay(app.view.sid, 0);
        sent(&mut app, wait);
        app.toast = None;
        put(&mut app, draft);
        app.hand().key = wait.trim_start_matches('!').into();
        app.click(Spot::Queued(0), 0);
        assert_eq!((boxed(&app).as_str(), toast(&app), app.core.waiting(app.view.sid).len()), (want, told(kept.iter().len()).as_str(), 0), "{wait} {draft}");
        if let Some(kept) = kept {
            assert_eq!(up(&mut app), kept);
        }
        app.interrupt();
        calm(&mut app);
    }
}

/// 一起送的一句话和 `/loop`，`/undo`、`/edit` 放回来也不接在一起。改好了发出去，两句都撤。
#[test]
fn undo_and_edit_keep_a_loop_apart_from_the_words_sent_with_it() {
    for name in ["/undo", "/edit"] {
        let (mut app, fake, _) = queued("cross-back-undo");
        app.core.unsay(app.view.sid, 0);
        sent(&mut app, LOOP);
        sent(&mut app, SAY);
        app.core.send_now(app.view.sid, &mut app.lp);
        calm(&mut app);
        let from = app.core.log(app.view.sid).len();
        assert_eq!(app.input.text(), "");
        enter(&mut app, name);
        assert_eq!((app.input.text(), toast(&app), app.input.editing.is_some()), (SAY, told(1).as_str(), name == "/edit"));
        assert_eq!(app.input.chosen().is_some(), name == "/undo");
        assert_eq!(up(&mut app), LOOP);
        press(&mut app, Key::Down, 0);
        press(&mut app, Key::Enter, 0);
        calm(&mut app);
        assert_eq!(done(&app, 0).last().map(String::as_str), Some(SAY), "{from}");
        assert_eq!(app.core.standing(app.view.sid).1, None, "撤掉了开它的那一句");
        assert!(!fake.bodies().last().unwrap().contains("看看，结尾是中文"));
    }
}

/// 外部编辑器开着的时候退回来的，等它退出一次收齐：命令不会先占了空着的框，也不接在写好的字后面。
#[test]
fn what_comes_back_while_the_editor_is_open_is_sorted_together() {
    let (mut app, _fake, dir) = queued("cross-back-editor");
    app.core.unsay(app.view.sid, 0);
    let file = dir.join("草稿.md");
    std::fs::write(&file, "写好的").unwrap();
    app.draft = Some(Box::new(compose::Loan { file, back: Vec::new() }));
    sent(&mut app, CMD);
    sent(&mut app, SAY);
    app.interrupt();
    calm(&mut app);
    assert_eq!((boxed(&app), toast(&app)), (String::new(), ""));
    app.composed();
    assert_eq!((boxed(&app).as_str(), toast(&app)), ("echo 说的话，不是命令\n\n写好的", told(1).as_str()));
    assert_eq!(up(&mut app), CMD);
}

/// 输入历史里没有整条的（历史关着，或者它太长），收着的就是唯一的一份：一条一条点回来、发出别的话、又清掉几份以后都还翻得到，发出去的是整条。
#[test]
fn what_the_history_cannot_hold_stays_until_it_is_sent() {
    let _back = opt::Back;
    let long = "长😀".repeat(20_000) + "结尾是中文";
    for (kb, wait) in [(0, [SAY, CMD, "话二", CMD2, "话三"]), (32, [&long, CMD, "话二", CMD2, "话三"])] {
        opt::HISTORY_KB.set(kb);
        let (mut app, _fake, _) = queued("cross-back-only");
        app.core.unsay(app.view.sid, 0);
        for w in wait {
            app.input.replace(w.trim_start_matches('!'));
            app.input.turn(w.starts_with('!'));
            press(&mut app, Key::Enter, 0);
        }
        put(&mut app, "!echo 草稿");
        for w in wait {
            app.hand().key = w.trim_start_matches('!').into();
            app.click(Spot::Queued(0), 0);
        }
        app.interrupt();
        calm(&mut app);
        // 先运行框里的命令，再清掉几份。
        press(&mut app, Key::Enter, 0);
        calm(&mut app);
        for k in 0..4 {
            put(&mut app, &format!("清掉的{k}"));
            app.input.clear();
        }
        // 很长的一条先走到它的开头，再往上翻。
        let up = |app: &mut App| {
            press(app, Key::Char('a'), CTRL);
            up(app)
        };
        let got: Vec<String> = (0..20).map(|_| up(&mut app)).collect();
        for w in wait {
            assert!(got.iter().any(|g| g == w), "{kb} {:.20}", w);
        }
        for _ in 0..40 {
            if boxed(&app) != wait[0] {
                press(&mut app, Key::Down, 0);
            }
        }
        let from = app.core.log(app.view.sid).len();
        press(&mut app, Key::Enter, 0);
        calm(&mut app);
        assert!(done(&app, from) == [wait[0]], "{kb}");
        // 发出去了就不再留着。
        assert_eq!((0..20).filter(|_| up(&mut app) == wait[0]).count().min(1), 0, "{kb}");
    }
}
