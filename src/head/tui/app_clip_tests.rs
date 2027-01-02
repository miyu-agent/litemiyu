//! 按键粘贴：读剪贴板的时候光标那里占着一个块，打字、画面都不等它；回车等它读到了才发送。剪贴板是假的（见 `testkit::clipboard`）。
use super::super::super::term::ALT;
use super::*;
use crate::testkit::{clipboard, png};
use std::path::PathBuf;

/// 说过一轮的界面，和假剪贴板放在哪；`stuck` 是读的人先等着。
fn ready(name: &str, kinds: &[(&str, &[u8])], stuck: bool) -> (App, crate::testkit::Fake, PathBuf) {
    let (app, fake) = after_a_turn(name);
    let data = app.cwd.join("data");
    clipboard(&data, kinds);
    if stuck {
        std::fs::write(data.join("stuck"), "").unwrap();
    }
    (app, fake, data)
}

fn press(app: &mut App, k: Key, m: u8) {
    app.on_input(term::Input::Key(k, m));
}

fn write(app: &mut App, s: &str) {
    s.chars().for_each(|c| press(app, Key::Char(c), 0));
}

/// 等剪贴板读到，画一帧。
fn land(app: &mut App, data: &std::path::Path) {
    let _ = std::fs::remove_file(data.join("stuck"));
    for _ in 0..5000 {
        if app.clip.is_none() {
            return frame(app, 0, "");
        }
        frame(app, 2, "");
    }
    panic!("一直没有读到");
}

fn clear(app: &mut App) {
    press(app, Key::Char('c'), CTRL);
    app.toast = None;
}

/// 等提示那一拍过去；主循环到点做的事这里照做一遍。
fn hint(app: &mut App) -> String {
    if let Some(what) = app.waiting() {
        app.say(what, false);
    }
    toast(app).to_owned()
}

/// 真的截图程序要现编一张图，几百毫秒是常有的：这时打的字立刻出来，光标跟着走，图到了原地换上去。
#[test]
fn typing_goes_on_while_the_clipboard_is_read() {
    let shot = png(3, 2, 900);
    let (mut app, _fake, data) = ready("app-clip", &[("image/png", &shot)], true);
    write(&mut app, "看");
    press(&mut app, Key::Char('v'), CTRL);
    assert_eq!(app.input.seen(), "看⋯|");
    write(&mut app, "这张😀");
    // 又按一下：前一下还没有读到，不再读一次。
    press(&mut app, Key::Char('v'), ALT);
    frame(&mut app, 0, "");
    assert_eq!((app.input.seen(), app.clip.is_some()), ("看⋯这张😀|".into(), true));
    // 这时框里的字不交给编辑器：交出去以后，读到的图接不回来。
    press(&mut app, Key::Char('g'), CTRL);
    assert_eq!((toast(&app), app.draft.is_none(), app.input.seen()), (tx::CLIP_FIRST.get(), true, "看⋯这张😀|".into()));
    app.toast = None;
    (0..3).for_each(|_| press(&mut app, Key::Left, 0));
    press(&mut app, Key::Left, 0);
    assert_eq!(app.input.seen(), "看|⋯这张😀", "块当成一个字");
    press(&mut app, Key::Right, 0);
    press(&mut app, Key::Right, 0);
    land(&mut app, &data);
    assert_eq!((app.input.seen(), toast(&app)), ("看[图片 1]这|张😀".into(), ""));
    assert_eq!(std::fs::read_to_string(data.join("clip/asked")).unwrap().lines().count(), 2, "一次问有哪几种，一次要图");
    // 再贴一张，编号接着往下；说出去以后点得开，从头数的下一张也不重。
    press(&mut app, Key::End, 0);
    press(&mut app, Key::Char('v'), CTRL);
    land(&mut app, &data);
    assert_eq!(app.input.seen(), "看[图片 1]这张😀[图片 2]|");
    press(&mut app, Key::Enter, 0);
    frame(&mut app, 0, "");
    disk::wait();
    let log = std::fs::read_to_string(data.join("sessions").join(app.core.id(app.view.sid)).join("log.jsonl")).unwrap();
    let blob = std::fs::read_dir(data.join("blobs")).unwrap().flat_map(|d| std::fs::read_dir(d.unwrap().path()).unwrap()).map(|e| e.unwrap().path()).collect::<Vec<_>>();
    let [blob] = &blob[..] else { panic!("{blob:?}") };
    let blob = blob.to_str().unwrap();
    assert!(log.contains(r#""text":"看[图片 1]这张😀[图片 2]","images":[{"name":"图片 1","path":""#) && log.contains(r#"{"name":"图片 2","path":""#), "{log}");
    let spots = |app: &App| {
        let (mut all, sid): (Vec<(u16, u16)>, _) = (Vec::new(), app.view.sid);
        for y in 1..=app.body_h {
            for x in app.geo.box_x + app.geo.indent + 2..app.geo.w {
                let image = |(row, ..): (u32, _, _), name: &str, _| app.core.image(sid, row, name);
                if app.view.word(y - 1, app.col(x), &image).is_some_and(|w| w.0 == blob) {
                    all.push((x, y));
                }
            }
        }
        all
    };
    let all = spots(&app);
    assert_eq!(all.len(), 16, "两张各八格：{all:?}");
    for at in [all[0], all[7], all[8], all[15]] {
        rest(&mut app, at);
        while h(&app).look.as_ref().is_some_and(|l| l.found().is_none()) {
            frame(&mut app, 2, "");
        }
        frame(&mut app, 0, "");
        assert!(h(&app).under == blob && h(&app).opens, "{at:?} {}", h(&app).under);
    }
    // 窗口窄得名字折成两行，照样认得出。
    app.geo = Geo::of(20, 20);
    app.scr.reset(20, 20);
    frame(&mut app, 0, "");
    let all = spots(&app);
    assert!(all.len() == 16 && all.iter().any(|a| a.1 != all[0].1), "{all:?}");
    press(&mut app, Key::Char('v'), CTRL);
    land(&mut app, &data);
    assert_eq!(app.input.seen(), "[图片 3]|");
}

/// 按了回车才等：读到了接着发；按 `Esc`、再改字都是不发了，AI 不受影响；没有读到的不发，话留在框里。
#[test]
fn only_sending_waits_for_the_clipboard() {
    let (mut app, fake, data) = ready("app-clip-send", &[("text/plain", "贴的字😀".as_bytes())], true);
    let sent = || fake.requests.lock().unwrap().iter().filter(|r| !r.is_empty()).count();
    let was = sent();
    let start = |app: &mut App, s: &str| {
        write(app, s);
        press(app, Key::Char('v'), CTRL);
        press(app, Key::Enter, 0);
        frame(app, 0, "");
        assert!(app.input.sending.is_some() && !app.busy());
        assert_eq!((app.input.seen(), toast(app)), (format!("{s}⋯|"), ""), "一眨眼就读到的不说在等");
        assert_eq!(hint(app), tx::CLIP_WAIT.get());
    };
    // 按 Esc、打字都不发了。
    start(&mut app, "甲");
    press(&mut app, Key::Esc, 0);
    assert_eq!((app.input.sending.is_some(), toast(&app), app.esc_at), (false, "", 0));
    land(&mut app, &data);
    assert_eq!((app.input.seen(), app.busy()), ("甲贴的字😀|".into(), false));
    clear(&mut app);
    std::fs::write(data.join("stuck"), "").unwrap();
    start(&mut app, "乙");
    write(&mut app, "丙");
    assert_eq!((app.input.sending.is_some(), toast(&app)), (false, ""));
    land(&mut app, &data);
    assert_eq!((app.input.seen(), app.busy(), sent()), ("乙贴的字😀丙|".into(), false, was));
    clear(&mut app);
    // 打开输入历史的列表：要换成别的话，不发了。
    std::fs::write(data.join("stuck"), "").unwrap();
    app.input.insert("说过的😀");
    app.input.take();
    start(&mut app, "寅");
    press(&mut app, Key::Char('r'), CTRL);
    app.list_read();
    assert!(app.menu.is_some() && !app.input.sending.is_some());
    press(&mut app, Key::Esc, 0);
    land(&mut app, &data);
    assert_eq!((app.input.seen(), app.busy(), sent()), ("寅贴的字😀|".into(), false, was));
    clear(&mut app);
    // 剪贴板是空的：说为什么，不发。
    clipboard(&data, &[]);
    std::fs::write(data.join("stuck"), "").unwrap();
    start(&mut app, "丁");
    land(&mut app, &data);
    assert_eq!((app.input.seen(), toast(&app), app.busy()), ("丁|".into(), tx::CLIP_EMPTY.get(), false));
    clear(&mut app);
    // 一直等着：读到了就发，正好是贴好的那一句。
    clipboard(&data, &[("text/plain", "贴的字😀".as_bytes())]);
    std::fs::write(data.join("stuck"), "").unwrap();
    start(&mut app, "戊");
    press(&mut app, Key::Left, 0);
    assert_eq!((app.input.sending.is_some(), toast(&app)), (true, tx::CLIP_WAIT.get()), "移动光标不改要发的话，照旧等着");
    land(&mut app, &data);
    assert_eq!((app.input.seen(), toast(&app), app.busy()), ("|".into(), "", true));
    while sent() == was {
        frame(&mut app, 2, "");
    }
    assert!(fake.bodies().last().unwrap().contains("戊贴的字😀"));
    // AI 在回答的时候也一样：这一下 Esc 只管不发，不算停下它的头一下。
    std::fs::write(data.join("stuck"), "").unwrap();
    write(&mut app, "己");
    press(&mut app, Key::Char('v'), CTRL);
    press(&mut app, Key::Enter, 0);
    press(&mut app, Key::Esc, 0);
    assert!(app.busy() && app.esc_at == 0 && !app.input.sending.is_some());
    app.core.cancel(app.view.sid, &mut app.lp);
    while app.busy() {
        frame(&mut app, 2, "");
    }
}

/// 块跟着字走：删掉它就是不贴了；清掉了、暂存起来了的，读到了换在那一份里，翻回来就是贴好的。
#[test]
fn the_block_goes_where_the_words_go() {
    let shot = png(3, 2, 900);
    let (mut app, _fake, data) = ready("app-clip-block", &[("image/png", &shot)], true);
    let again = || std::fs::write(data.join("stuck"), "").unwrap();
    write(&mut app, "甲");
    press(&mut app, Key::Char('v'), CTRL);
    press(&mut app, Key::Back, 0);
    land(&mut app, &data);
    assert_eq!((app.input.seen(), toast(&app)), ("甲|".into(), ""));
    // 按 Esc 也是。一眨眼就读到的不说在读；说了的，不贴了、读到了就收掉。
    for esc in [true, false] {
        again();
        press(&mut app, Key::Char('v'), CTRL);
        assert_eq!((app.input.seen(), toast(&app)), ("甲⋯|".into(), ""));
        assert_eq!(hint(&mut app), tx::CLIP_READ.get());
        write(&mut app, "😀");
        assert_eq!(toast(&app), tx::CLIP_READ.get(), "打字不碍着它");
        if esc {
            press(&mut app, Key::Esc, 0);
            assert_eq!((app.input.seen(), toast(&app), app.esc_at), ("甲😀|".into(), "", 0));
        }
        land(&mut app, &data);
        assert_eq!((app.input.seen(), toast(&app)), (if esc { "甲😀|" } else { "甲[图片 1]😀|" }.into(), ""));
        press(&mut app, Key::Back, 0);
    }
    press(&mut app, Key::Back, 0);
    again();
    press(&mut app, Key::Char('v'), CTRL);
    press(&mut app, Key::Char('c'), CTRL);
    write(&mut app, "甲");
    land(&mut app, &data);
    assert_eq!(app.input.seen(), "甲|");
    press(&mut app, Key::Up, 0);
    assert_eq!(app.input.seen(), "甲[图片 1]|");
    press(&mut app, Key::Down, 0);
    // 清掉了以后又按一下：贴在这里，清掉的那一份不等了。
    again();
    write(&mut app, "丙");
    press(&mut app, Key::Char('v'), CTRL);
    press(&mut app, Key::Char('c'), CTRL);
    press(&mut app, Key::Char('v'), CTRL);
    assert_eq!(app.input.seen(), "⋯|");
    land(&mut app, &data);
    assert_eq!(app.input.seen(), "[图片 2]|");
    press(&mut app, Key::Char('c'), CTRL);
    press(&mut app, Key::Up, 0);
    press(&mut app, Key::Up, 0);
    assert_eq!(app.input.seen(), "甲丙|");
    // 暂存的。清掉的那两张还找得回来，号不能重。
    clear(&mut app);
    write(&mut app, "新的");
    again();
    press(&mut app, Key::Char('v'), CTRL);
    press(&mut app, Key::Char('s'), CTRL);
    assert_eq!(app.input.seen(), "|");
    land(&mut app, &data);
    press(&mut app, Key::Char('s'), CTRL);
    assert_eq!(app.input.seen(), "新的[图片 3]|");
    // 暂存里只有它的，没有读到就是没有暂存；这时开着的列表不受影响。
    clear(&mut app);
    clipboard(&data, &[]);
    again();
    press(&mut app, Key::Char('v'), CTRL);
    press(&mut app, Key::Char('s'), CTRL);
    assert!(app.input.stashed());
    app.command("preset");
    assert!(app.menu.is_some());
    land(&mut app, &data);
    assert_eq!((app.input.stashed(), app.menu.is_some(), toast(&app)), (false, true, tx::CLIP_EMPTY.get()));
}

/// `/undo` 放回来的话整段选着：贴的替换掉它。带着图的话放回来还是块，再说一遍图还在。
#[test]
fn undone_words_come_back_with_their_images() {
    let shot = png(3, 2, 900);
    let (mut app, _fake, data) = ready("app-clip-undo", &[("image/png", &shot)], false);
    press(&mut app, Key::Char('v'), CTRL);
    land(&mut app, &data);
    write(&mut app, "是什么😀");
    press(&mut app, Key::Enter, 0);
    frame(&mut app, 0, "");
    app.core.cancel(app.view.sid, &mut app.lp);
    while app.busy() {
        frame(&mut app, 2, "");
    }
    if app.input.is_empty() {
        app.command("undo");
    }
    frame(&mut app, 0, "");
    assert!(app.input.seen().starts_with("[图片 1]是什么😀"), "{}", app.input.seen());
    let images = app.input.images();
    assert!(images.starts_with(r#"{"name":"图片 1","path":""#) && images.ends_with(r#""size":900}"#), "{images}");
    app.input.pick();
    press(&mut app, Key::Char('v'), CTRL);
    land(&mut app, &data);
    assert_eq!(app.input.seen(), "[图片 2]|");
    press(&mut app, Key::Up, 0);
    assert!(app.input.seen().starts_with("[图片 1]是什么😀"));
}

/// 能搜索的列表开着时，读到的字是搜索的字；命令列表开着时照常贴进框里。图在列表里没有用处，说没有可以粘贴的。
#[test]
fn an_open_list_searches_for_what_was_copied() {
    let (mut app, _fake, data) = ready("app-clip-list", &[("text/plain", "说一\n".as_bytes())], false);
    app.command("new");
    app.command("sessions");
    while app.look.is_some() {
        frame(&mut app, 2, "");
    }
    press(&mut app, Key::Char('v'), CTRL);
    assert_eq!(app.input.seen(), "|");
    land(&mut app, &data);
    assert_eq!((app.menu.as_ref().map(|m| m.typed.trim().to_owned()), app.input.seen()), (Some("说一".into()), "|".into()));
    clipboard(&data, &[("image/png", &png(3, 2, 900))]);
    press(&mut app, Key::Char('v'), CTRL);
    land(&mut app, &data);
    assert_eq!((toast(&app), app.input.seen()), (tx::CLIP_EMPTY.get(), "|".into()));
    // 读着的时候关掉了列表：没有地方放，不要了。
    std::fs::write(data.join("stuck"), "").unwrap();
    app.toast = None;
    press(&mut app, Key::Char('v'), CTRL);
    app.menu = None;
    land(&mut app, &data);
    assert_eq!((toast(&app), app.input.seen()), ("", "|".into()));
    // 贴在框里、又删掉了，再打开列表：不是给它搜索的。
    clipboard(&data, &[("text/plain", "说一".as_bytes())]);
    std::fs::write(data.join("stuck"), "").unwrap();
    press(&mut app, Key::Char('v'), CTRL);
    press(&mut app, Key::Back, 0);
    app.command("sessions");
    while app.menu.is_none() {
        frame(&mut app, 2, "");
    }
    land(&mut app, &data);
    assert_eq!((app.menu.as_ref().map(|m| m.typed.clone()), app.input.seen()), (Some(String::new()), "|".into()));
    app.menu = None;
    clipboard(&data, &[("image/png", &png(3, 2, 900))]);
    write(&mut app, "/");
    assert!(app.menu.is_some());
    press(&mut app, Key::Char('v'), CTRL);
    land(&mut app, &data);
    assert_eq!((app.input.seen(), app.menu.is_some()), ("/[图片 1]|".into(), false));
}

/// 后台面板、没有地方打字的列表开着的时候，按键粘贴的也进输入框，和终端自己的粘贴一样，框留着。
#[test]
fn what_was_copied_goes_into_the_box_under_a_window() {
    let _back = opt::Back;
    let (mut app, _fake, data) = ready("app-clip-under", &[("text/plain", "复制的😀".as_bytes())], false);
    for panel in [true, false] {
        app.input.clear();
        if panel {
            app.panel = Some(Panel::of(app.view.sid));
        } else {
            app.menu = Some(Menu::new(Kind::Efforts, "low\tlow\t\t\t \n".into(), tx::NO_MATCH));
        }
        press(&mut app, Key::Char('v'), CTRL);
        land(&mut app, &data);
        assert_eq!((app.input.seen(), app.panel.is_some(), app.menu.is_some()), ("复制的😀|".into(), panel, !panel));
        (app.panel, app.menu) = (None, None);
    }
    // 面板自己用着这个按键的，照面板的。
    assert_eq!(opt::config(&[("keys.background_stop", "ctrl+v")]), []);
    app.input.clear();
    app.panel = Some(Panel::of(app.view.sid));
    press(&mut app, Key::Char('v'), CTRL);
    assert!(app.clip.is_none() && app.input.is_empty());
}

/// 从文件管理器复制的几个：图一张一块，别的文件也是一块；里面有一张太大的，收成文件，不提示，等着发送的照发。
#[test]
fn copied_files_come_in_together() {
    let (mut app, _fake, data) = ready("app-clip-files", &[], false);
    let at = |name: &str| data.join(name).to_str().unwrap().to_owned();
    std::fs::write(at("a.png"), png(3, 2, 900)).unwrap();
    std::fs::write(at("b.png"), png(9000, 2, 900)).unwrap();
    std::fs::write(at("c.md"), "字").unwrap();
    clipboard(&data, &[("text/uri-list", ["a.png", "b.png", "c.md", "a.png"].map(|n| format!("file://{}\r\n", at(n))).concat().as_bytes())]);
    press(&mut app, Key::Char('v'), CTRL);
    if cfg!(target_os = "macos") {
        // 那里问得到的只有头一个。
        land(&mut app, &data);
        assert_eq!(app.input.seen(), "[图片 1]|");
    } else {
        press(&mut app, Key::Enter, 0);
        land(&mut app, &data);
        // 发出去了；这里的模型看不了图，另外说一声。
        assert!(app.input.is_empty() && !toast(&app).starts_with("图片超出限制"), "{}", toast(&app));
        press(&mut app, Key::Up, 0);
        assert_eq!(app.input.seen(), "[图片 1] [b.png] [c.md] [图片 2]|");
        // 图自己在剪贴板里、没有文件的，没有东西可以收：照样说为什么。
        clear(&mut app);
        clipboard(&data, &[("image/png", &png(9000, 2, 900))]);
        press(&mut app, Key::Char('v'), CTRL);
        land(&mut app, &data);
        assert!(app.input.is_empty() && toast(&app).starts_with("图片超出限制"), "{}", toast(&app));
    }
    // 粘贴的是它的路径，也一样。
    clear(&mut app);
    app.on_input(term::Input::Paste(at("b.png")));
    land(&mut app, &data);
    assert_eq!((app.input.seen(), toast(&app)), ("[b.png]|".into(), ""));
    // 磁盘满了，图存不下：说的是这个，不是没有内容。
    clear(&mut app);
    std::fs::write(data.join("full"), "").unwrap();
    clipboard(&data, &[("image/png", &png(3, 2, 900))]);
    press(&mut app, Key::Char('v'), CTRL);
    land(&mut app, &data);
    assert_eq!((app.input.seen(), toast(&app)), ("|".into(), tx::CLIP_LOST.get()));
}

/// `/loop`、`/compact` 后面的字是交给模型的，图带不过去：当场说，命令留在框里；按回车时图还没有读到的，读到了再说。删掉图就照办。
#[test]
fn a_command_never_drops_an_image_in_silence() {
    let shot = png(3, 2, 900);
    let (mut app, fake, data) = ready("app-clip-command", &[("image/png", &shot)], false);
    let sent = || fake.requests.lock().unwrap().iter().filter(|r| !r.is_empty()).count();
    let (was, sid) = (sent(), app.view.sid);
    for (n, (cmd, early)) in [("/loop 5m 看看😀", false), ("/compact 记住", false), ("/loop 看", true)].into_iter().enumerate() {
        write(&mut app, cmd);
        if early {
            std::fs::write(data.join("stuck"), "").unwrap();
        }
        press(&mut app, Key::Char('v'), CTRL);
        if early {
            press(&mut app, Key::Enter, 0);
            assert!(app.input.sending.is_some());
        }
        land(&mut app, &data);
        if !early {
            press(&mut app, Key::Enter, 0);
        }
        frame(&mut app, 0, "");
        assert_eq!((app.input.seen(), toast(&app)), (format!("{cmd}[图片 {}]|", n + 1), tx::NO_IMAGES.get()));
        assert_eq!((app.busy(), app.input.sending.is_some(), app.core.standing(sid).1, sent()), (false, false, None, was));
        if !early {
            clear(&mut app);
        }
    }
    press(&mut app, Key::Back, 0);
    press(&mut app, Key::Enter, 0);
    assert!(app.input.text().is_empty() && app.busy() && app.core.standing(sid).1.is_some());
}

/// 过了 [`CLIP_MS`] 还没有读到才说在读；这时正写着别的提示的，那一句照旧写满它的时间，读到了也不收掉它。
#[test]
fn a_notice_is_not_cut_short_by_a_paste() {
    let _back = opt::Back;
    opt::NOTICE_MS.set(700);
    for (stuck, said) in [(true, ""), (true, "已复制😀"), (false, "已复制😀")] {
        let (mut app, _fake, data) = ready("app-clip-notice", &[("text/plain", "字😀".as_bytes())], stuck);
        if !said.is_empty() {
            app.say(said, true);
        }
        let t0 = fmt::mono_ms();
        press(&mut app, Key::Char('v'), CTRL);
        if !stuck {
            land(&mut app, &data);
            assert_eq!((app.input.seen(), toast(&app)), ("字😀|".into(), said));
        }
        let mut events = Vec::new();
        while !events.iter().any(|e: &Event| e.token == T_TOAST) {
            events.clear();
            app.lp.wait(&mut events);
        }
        let (took, least) = (fmt::mono_ms() - t0, if said.is_empty() { CLIP_MS } else { 700 });
        assert!((least - 5..least + 5_000).contains(&took), "{stuck} {said}：{took}");
        assert_eq!(hint(&mut app), if stuck { tx::CLIP_READ.get() } else { said });
        let _ = std::fs::remove_file(data.join("stuck"));
    }
}

fn drop_in(app: &mut App, s: &str) {
    app.on_input(term::Input::Paste(s.into()));
}

/// 拖进来的文件收成块，和复制的一样；放好、认出来以前字照打，回车等它。发出去的是路径，正文、历史、撤回里都还是块，点得开。
#[test]
fn files_dragged_in_become_blocks() {
    let (mut app, fake, data) = ready("app-drop", &[], false);
    let at = |name: &str| data.join(name).to_str().unwrap().to_owned();
    std::fs::write(at("图 一.png"), png(3, 2, 900)).unwrap();
    std::fs::write(at("a b]#1😀.md"), "字").unwrap();
    std::fs::create_dir_all(at("子/src")).unwrap();
    std::fs::create_dir_all(at("丑/src")).unwrap();
    write(&mut app, "看");
    drop_in(&mut app, &format!("{}\n{}\r\n\n{}\n{}\n", at("图 一.png"), at("a b]#1😀.md"), at("子/src"), at("丑/src")));
    write(&mut app, "这几个😀");
    assert_eq!(app.input.seen(), "看⋯这几个😀|");
    press(&mut app, Key::Enter, 0);
    assert!(app.input.sending.is_some() && !app.busy());
    let was = fake.requests.lock().unwrap().len();
    land(&mut app, &data);
    assert!(app.input.is_empty() && fake.requests.lock().unwrap().len() >= was);
    disk::wait();
    let sid = app.view.sid;
    let log = std::fs::read_to_string(data.join("sessions").join(app.core.id(sid)).join("log.jsonl")).unwrap();
    let said = format!("看[图片 1] '{}' {} {} 这几个😀", at("a b]#1😀.md"), at("子/src"), at("丑/src"));
    assert!(log.contains(&format!("\"text\":\"{said}\"")), "{log}");
    assert!(log.contains(r#""label":"[a b]#1😀.md]"}"#) && log.contains(r#""label":"[src/]"}"#), "{log}");
    app.interrupt();
    for _ in 0..5000 {
        frame(&mut app, 1, "");
        if !app.busy() {
            break;
        }
    }
    assert!(!app.busy());
    let shows = |app: &mut App, path: &str| {
        let (left, w) = (app.geo.box_x + app.geo.indent + 2, app.geo.w);
        let all = (1..=app.body_h).flat_map(|y| (left..w).map(move |x| (x, y)));
        all.filter(|&(x, y)| app.under(y - 1, app.col(x), &mut Hand::default()).is_some_and(|w| w.0 == path)).collect::<Vec<_>>()
    };
    for w in [80, 24] {
        app.geo = Geo::of(w, 24);
        app.scr.reset(w, 24);
        frame(&mut app, 0, "");
        for (name, n) in [("a b]#1😀.md", 13), ("子/src", 6), ("丑/src", 6)] {
            let on = shows(&mut app, &at(name));
            assert!(on.len() >= n, "{w} {name} {on:?}");
            rest(&mut app, on[n - 1]);
            while h(&app).look.as_ref().is_some_and(|l| l.found().is_none()) {
                frame(&mut app, 2, "");
            }
            frame(&mut app, 0, "");
            assert_eq!((h(&app).under.as_str(), h(&app).opens), (at(name).as_str(), true));
        }
    }
    app.command("undo");
    assert_eq!(app.input.seen(), "看[图片 1] [a b]#1😀.md] [src/] [src/] 这几个😀|");
    assert_eq!(app.input.chosen().as_deref(), Some(&*said), "复制得到路径");
    clear(&mut app);
    clear(&mut app);
}

/// 不是文件的一个字都不改，长的照旧收成块；认的时候又拖、又按粘贴、按 Esc、换草稿，先后不乱，字不丢。
#[test]
fn what_is_not_a_file_stays_as_it_was() {
    let (mut app, _fake, data) = ready("app-drop-words", &[("text/plain", "复制的😀".as_bytes())], false);
    let at = |name: &str| data.join(name).to_str().unwrap().to_owned();
    std::fs::write(at("甲.md"), "字").unwrap();
    let (one, long) = (at("甲.md"), "/没有的 一行😀\n".repeat(30));
    for s in ["/help", "/没有的/a.md  ", "/ 😀", "'/tmp", "~/没有的😀/x", "\"带引号的话\"", "f(x)", "//注释", &format!("{one} 😀"), &format!("{one}\n./甲.md")] {
        write(&mut app, "前");
        drop_in(&mut app, s);
        write(&mut app, "后");
        land(&mut app, &data);
        assert_eq!(app.input.seen(), format!("前{s}后|"));
        clear(&mut app);
    }
    drop_in(&mut app, &long);
    land(&mut app, &data);
    assert_eq!(app.input.seen(), "[已粘贴 30 行]|");
    clear(&mut app);
    // 接着拖、接着按粘贴，一件一件来；等着发送的等到都读完。
    let two = format!("{one}\n{one}");
    write(&mut app, "起");
    for s in [&*one, "/没有的", &two] {
        drop_in(&mut app, s);
        write(&mut app, "和");
    }
    press(&mut app, Key::Char('v'), CTRL);
    assert_eq!(app.input.seen(), "起⋯和⋯和⋯和⋯|");
    press(&mut app, Key::Home, 0);
    drop_in(&mut app, &one);
    land(&mut app, &data);
    assert_eq!(app.input.seen(), "[甲.md]|起[甲.md]和/没有的和[甲.md] [甲.md]和复制的😀");
    clear(&mut app);
    // 等着的时候按 Esc、清掉、暂存：都换回原文，或者认好了还在原来那一份里。
    drop_in(&mut app, &one);
    drop_in(&mut app, "/没有的");
    press(&mut app, Key::Esc, 0);
    assert_eq!(app.input.seen(), format!("{one}/没有的|"));
    land(&mut app, &data);
    assert_eq!(app.input.seen(), format!("{one}/没有的|"));
    clear(&mut app);
    std::fs::write(data.join("stuck"), "").unwrap();
    press(&mut app, Key::Char('v'), CTRL);
    drop_in(&mut app, &one);
    press(&mut app, Key::Char('c'), CTRL);
    write(&mut app, "新的");
    drop_in(&mut app, &one);
    land(&mut app, &data);
    assert_eq!(app.input.seen(), "新的[甲.md]|");
    app.input.clear();
    press(&mut app, Key::Up, 0);
    press(&mut app, Key::Up, 0);
    assert_eq!(app.input.seen(), "复制的😀[甲.md]|");
    app.input.clear();
}

/// 有的终端一次拖几个是分几次贴的，每次一条路径带一个空格；有的不带，接着拖就连在一起：都要隔开，`--file=` 后面的照旧连着。
#[test]
fn files_dragged_in_one_after_another_stay_apart() {
    let (mut app, _fake, data) = ready("app-drop-apart", &[], false);
    let at = |name: &str| data.join(name).to_str().unwrap().to_owned();
    let (a, b) = (at("甲.md"), at("乙 二.md"));
    for p in [&a, &b] {
        std::fs::write(p, "字").unwrap();
    }
    for (end, last) in [(" ", " "), ("\n", " "), ("", "")] {
        for (cmd, seen) in [("", format!("[甲.md]{last}[乙 二.md]{last}|")), ("cat ", format!("cat {a} '{b}'{last}|")), ("x --file=", format!("x --file={a} '{b}'{last}|"))] {
            // 头一轮认好一个再拖下一个，第二轮接着拖。
            for wait in [true, false] {
                app.input.turn(!cmd.is_empty());
                write(&mut app, cmd);
                for p in [&a, &b] {
                    drop_in(&mut app, &format!("{p}{end}"));
                    if wait {
                        land(&mut app, &data);
                    }
                }
                land(&mut app, &data);
                assert_eq!(app.input.seen(), seen, "{end:?} {wait}");
                app.input.clear();
                app.input.turn(false);
            }
        }
    }
    // 同一个拖两次也隔开；自己打的字后面、后面打的字前面不补。
    app.input.turn(true);
    for p in [&a, &a, "删", &a] {
        if p == "删" { write(&mut app, "-") } else { drop_in(&mut app, p) }
        land(&mut app, &data);
    }
    assert_eq!(app.input.seen(), format!("{a} {a}-{a}|"));
    app.input.clear();
}

/// 一份草稿里的块满了：多出来的写成路径，占不下位置的留着原文，一个都不少。
#[test]
fn files_past_the_last_block_are_written_out() {
    let (mut app, _fake, data) = ready("app-drop-many", &[], false);
    let shot = data.join("图 一.png").to_str().unwrap().to_owned();
    std::fs::write(&shot, png(3, 2, 900)).unwrap();
    for s in ["/usr\n".repeat(6900) + &shot, shot.clone(), "/没有的".into()] {
        drop_in(&mut app, &s);
        land(&mut app, &data);
    }
    // 剪贴板里的没有地方放：框里不动，说一声。
    let was = app.input.text().len();
    app.pend("");
    land(&mut app, &data);
    assert_eq!((toast(&app), app.input.text().len()), (tx::PASTE_FULL.get(), was));
    app.input.pick();
    let said = app.input.chosen().unwrap();
    let blocks = app.input.text().chars().filter(|&c| c as u32 >= 0x10_0000).count();
    app.input = Input::default();
    assert!((6300..6900).contains(&blocks), "{blocks}");
    assert_eq!(said, format!("{}'{shot}'{shot}/没有的", "/usr ".repeat(6900)));
}

/// 这条线程到现在读了几次。
#[cfg(target_os = "linux")]
fn reads() -> u64 {
    let io = std::fs::read_to_string("/proc/thread-self/io").unwrap();
    io.lines().find_map(|l| l.strip_prefix("syscr: ")).unwrap().parse().unwrap()
}

/// 鼠标停在贴的长的字上不读日志：那句话可能有好几 MB。文件的块上只在移进来的时候读一次，出去再进来才再读。
#[cfg(target_os = "linux")]
#[test]
fn resting_on_pasted_words_reads_nothing() {
    let (mut app, _fake, data) = ready("app-drop-hover", &[], false);
    let one = data.join("甲.md").to_str().unwrap().to_owned();
    std::fs::write(&one, "字").unwrap();
    drop_in(&mut app, &one);
    land(&mut app, &data);
    write(&mut app, " ");
    drop_in(&mut app, &"很长的一行😀\n".repeat(9000));
    press(&mut app, Key::Enter, 0);
    frame(&mut app, 0, "");
    disk::wait();
    app.interrupt();
    for _ in 0..5000 {
        frame(&mut app, 1, "");
        if !app.busy() {
            break;
        }
    }
    frame(&mut app, 0, "");
    let (left, w) = (app.geo.box_x + app.geo.indent + 2, app.geo.w);
    let row = (1..=app.body_h).find(|&y| (left..w).any(|x| app.under(y - 1, app.col(x), &mut Hand::default()).is_some_and(|w| w.0 == one))).unwrap();
    // 头一次动鼠标要核对一遍画着的是哪些。
    rest(&mut app, (left, row + 1));
    frame(&mut app, 0, "");
    let mut cost = |x: u16| {
        app.hand().look = None;
        let was = reads();
        let idle = reads() - was;
        let was = reads();
        mouse(&mut app, Act::Move, (x, row));
        (reads() - was - idle, h(&app).said.clone())
    };
    // `[甲.md] [已粘贴 9000 行]`
    let (none, file) = ((0, String::new()), (0, one.clone()));
    assert_eq!(cost(left + 12), none);
    assert_eq!(cost(left + 14), none);
    let first = cost(left + 1);
    assert!(first.0 > 0 && first.1 == one, "{first:?}");
    assert_eq!([cost(left + 2), cost(left + 6), cost(left + 1)], [file.clone(), file.clone(), file]);
    assert_eq!(cost(left + 12), none);
    assert!(cost(left + 3).0 > 0);
}

/// 鼠标停着不动、窗口变了宽度：记着的是现在在它底下的那个文件，不是原来的。
#[test]
fn a_file_under_a_resting_mouse_is_the_one_on_the_screen() {
    let (mut app, _fake, data) = ready("app-drop-width", &[], false);
    app.size(80, 24);
    let all: String = (0..12).map(|i| data.join(format!("f{i:02}.rs"))).inspect(|p| std::fs::write(p, "x").unwrap()).map(|p| format!("{}\n", p.display())).collect();
    drop_in(&mut app, &all);
    land(&mut app, &data);
    press(&mut app, Key::Enter, 0);
    frame(&mut app, 0, "");
    app.interrupt();
    for _ in 0..5000 {
        frame(&mut app, 1, "");
        if !app.busy() {
            break;
        }
    }
    let mut met = 0;
    for w in [40, 48, 56, 64, 72] {
        for x in (6..70).step_by(5) {
            for y in 1..=app.body_h {
                app.size(80, 24);
                app.forget_hand();
                frame(&mut app, 0, "");
                rest(&mut app, (x, y));
                app.size(w, 24);
                frame(&mut app, 0, "");
                app.looked();
                let real = app.under(y - 1, app.col(x), &mut Hand::default()).map_or(String::new(), |w| w.0);
                let said = h(&app).said.clone();
                if !real.is_empty() && !said.is_empty() {
                    met += 1;
                    assert_eq!(said, real, "80 → {w}，鼠标在 {x},{y}");
                }
            }
        }
    }
    assert!(met > 20, "{met}");
}

/// 复制的文件，名字里有终端的控制序列：在命令里还是一个词，后面的一个字都不会执行。
#[test]
fn an_escape_in_a_file_name_does_not_open_the_quotes() {
    let (mut app, _fake, data) = ready("app-clip-escape", &[], false);
    let names = ["x\u{1b}]0;t", "y;echo 坏了;", "z\u{1b}]0;t"].map(|n| data.join(n).to_str().unwrap().to_owned());
    for n in &names {
        std::fs::write(n, "字").unwrap();
    }
    clipboard(&data, &[("text/uri-list", names.iter().map(|n| format!("file://{}\r\n", n.replace('\u{1b}', "%1B"))).collect::<String>().as_bytes())]);
    app.input.turn(true);
    write(&mut app, "printf '<%s>' ");
    press(&mut app, Key::Char('v'), CTRL);
    land(&mut app, &data);
    let out = std::process::Command::new("sh").args(["-c", app.input.text()]).output().unwrap();
    app.input.clear();
    app.input.turn(false);
    // macOS 上问得到的只有头一个。
    let met = if cfg!(target_os = "macos") { &names[..1] } else { &names };
    assert_eq!(String::from_utf8_lossy(&out.stdout), met.iter().map(|n| format!("<{}>", n.replace('\u{1b}', "?"))).collect::<String>());
}

/// 要运行的命令、`/命令` 后面，拖进来的、复制的文件都写成路径，图也是。
#[test]
fn a_command_gets_the_path_of_a_file() {
    let (mut app, _fake, data) = ready("app-drop-command", &[], false);
    let at = data.join("图 一.png").to_str().unwrap().to_owned();
    std::fs::write(&at, png(3, 2, 900)).unwrap();
    clipboard(&data, &[("text/uri-list", format!("file://{at}\n").as_bytes())]);
    for (cmd, seen) in [("!cat ", "cat "), ("/loop 5m 看 ", "/loop 5m 看 ")] {
        for key in [true, false] {
            app.input.turn(cmd.starts_with('!'));
            write(&mut app, cmd.trim_start_matches('!'));
            if key { press(&mut app, Key::Char('v'), CTRL) } else { drop_in(&mut app, &at) }
            land(&mut app, &data);
            assert_eq!(app.input.seen(), format!("{seen}'{at}'|"));
            app.input.clear();
            app.input.turn(false);
        }
    }
    // `/tmp` 一整段是文件夹，不是命令。
    drop_in(&mut app, "/tmp");
    land(&mut app, &data);
    assert_eq!((app.input.seen(), app.menu.is_none()), ("[tmp/]|".into(), true));
    app.input.clear();
}
