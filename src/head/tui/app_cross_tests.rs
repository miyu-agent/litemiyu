//! 一次操作里记下的状态不活过它那个会话、那一次提交：编辑上一条、等粘贴完再发、`Ctrl+Enter`。
use super::*;
use crate::testkit::{Fake, clipboard};

#[path = "app_back_tests.rs"]
mod back;

fn press(app: &mut App, k: Key, m: u8) {
    app.on_input(term::Input::Key(k, m));
}

fn write(app: &mut App, s: &str) {
    s.chars().for_each(|c| press(app, Key::Char(c), 0));
}

/// 看着两个会话里后一个的界面：前一个说过两句，后一个一句。交回它们的编号、数据放在哪。头几次请求以外的都答一个字。
fn two(name: &str) -> (App, Fake, [String; 2], PathBuf) {
    let fake = serve(|_, _| {
        let said = r#"data: {"choices":[{"delta":{"content":"答😀"}}]}"#;
        let over = r#"data: {"choices":[{"delta":{},"finish_reason":"stop"}]}"#;
        Reply { parts: vec![format!("HTTP/1.1 200 OK\r\n\r\n{said}\n\n{over}\n\n").into_bytes()], gap_ms: 0, hold: false }
    });
    let dir = fsx::test_dir(name);
    let mut core = Core::at(dir.join("data"), fake.url());
    let sid = core.new_session(&dir).unwrap();
    let mut app = App::new(core, Loop::new(), Term::none(), sid, &dir);
    app.input = Input::default(); // 不碰真的输入历史
    app.geo = Geo::of(60, 20);
    app.scr.reset(60, 20);
    for s in ["甲一", "甲二"] {
        said(&mut app, s);
    }
    let one = app.core.id(app.view.sid).to_owned();
    enter(&mut app, "/new");
    said(&mut app, "乙一");
    let two = app.core.id(app.view.sid).to_owned();
    (app, fake, [one, two], dir.join("data"))
}

fn said(app: &mut App, s: &str) {
    enter(app, s);
    calm(app);
}

fn calm(app: &mut App) {
    frame(app, 2, "");
    while app.busy() {
        frame(app, 2, "");
    }
    frame(app, 0, "");
}

/// 换到编号是 `id` 的会话，等它换上来。
fn turn_to(app: &mut App, id: &str) {
    app.go(id);
    while app.core.id(app.view.sid) != id {
        frame(app, 2, "");
    }
    frame(app, 0, "");
}

fn log_of(data: &Path, id: &str) -> String {
    disk::wait();
    std::fs::read_to_string(data.join("sessions").join(id).join("log.jsonl")).unwrap()
}

/// 编辑着一个会话的上一条，换到别的会话：不编辑了，字留着，是平常的草稿，发出去接在这个会话的后面，两边都不撤。换过去的就是它自己、同一个会话里的，
/// 编辑照常；换过去按 Esc 什么都不发。
#[test]
fn an_edit_ends_where_its_session_does() {
    let (mut app, fake, [a, b], data) = two("cross-edit");
    let edit = |app: &mut App| {
        enter(app, "/edit");
        app.on_input(term::Input::Paste("改过😀".into()));
        assert_eq!((app.input.text(), app.input.editing.is_some()), ("乙一改过😀", true));
    };
    // 点的就是眼前这一个：接着编辑。
    edit(&mut app);
    turn_to(&mut app, &b);
    assert!(app.input.editing.is_some() && toast(&app).is_empty());
    let (was, n) = ([log_of(&data, &a), log_of(&data, &b)], fake.bodies().len());
    turn_to(&mut app, &a);
    assert_eq!((app.input.text(), app.input.editing.is_none()), ("乙一改过😀", true));
    assert_eq!(toast(&app), "已取消编辑，文字保留在输入框里");
    press(&mut app, Key::Esc, 0);
    assert_eq!((app.input.text(), app.busy(), fake.bodies().len()), ("乙一改过😀", false, n), "Esc 不清、不发");
    // 换回去也不是编辑了。
    turn_to(&mut app, &b);
    assert!(app.input.editing.is_none());
    turn_to(&mut app, &a);
    press(&mut app, Key::Enter, 0);
    calm(&mut app);
    let now = [log_of(&data, &a), log_of(&data, &b)];
    assert!(now[0].starts_with(&was[0]) && now[0].contains("乙一改过") && !now[0].contains("withdraw"), "{}", now[0]);
    assert_eq!(now[1], was[1]);
    // 换过来的时候框里删空了的，没有字可留，不说。
    turn_to(&mut app, &b);
    enter(&mut app, "/edit");
    (0..9).for_each(|_| press(&mut app, Key::Back, 0));
    turn_to(&mut app, &a);
    assert_eq!((app.input.editing.is_none(), toast(&app)), (true, ""));
    // 同一个会话里照常：撤掉原来的那一句，发改过的。
    turn_to(&mut app, &b);
    edit(&mut app);
    press(&mut app, Key::Enter, 0);
    calm(&mut app);
    assert!(log_of(&data, &b).contains("withdraw") && log_of(&data, &a) == now[0]);
}

/// 保底的一道：编辑着的时候不知怎么换了会话（没有经过 `enter`），也绝不撤这一个会话的，字留在框里。
#[test]
fn an_edit_never_withdraws_from_another_session() {
    let (mut app, fake, [a, _], data) = two("cross-edit-last");
    let (was, n) = (log_of(&data, &a), fake.bodies().len());
    let sid = app.core.load_session(&a, &mut app.lp).unwrap();
    while app.core.loading(sid) {
        frame(&mut app, 2, "");
    }
    enter(&mut app, "/edit");
    app.view = View::new(sid);
    app.view.sync_core(&app.core);
    press(&mut app, Key::Enter, 0);
    assert_eq!((app.input.text(), app.busy(), fake.bodies().len()), ("乙一", false, n));
    assert_eq!(log_of(&data, &a), was);
}

/// 按了回车在等粘贴的，换了会话就不发了，贴的字照样补进框里：换到别处的、换过去又换回来的都是。没有换的读到了照发。
#[test]
fn words_waiting_for_a_paste_are_not_sent_to_another_session() {
    let (mut app, fake, [a, b], data) = two("cross-paste");
    clipboard(&data, &[("text/plain", "贴的😀".as_bytes())]);
    let land = |app: &mut App| {
        std::fs::remove_file(data.join("stuck")).unwrap();
        while app.clip.is_some() {
            frame(app, 2, "");
        }
        frame(app, 0, "");
    };
    let n = fake.bodies().len();
    for (mods, path) in [(0, &[&a][..]), (CTRL, &[&a]), (0, &[&a, &b])] {
        turn_to(&mut app, &b);
        std::fs::write(data.join("stuck"), "").unwrap();
        write(&mut app, "只给乙");
        press(&mut app, Key::Char('v'), CTRL);
        press(&mut app, Key::Enter, mods);
        path.iter().for_each(|id| turn_to(&mut app, id));
        assert_ne!(app.waiting(), Some(tx::CLIP_WAIT.get()), "不再说读到了就发");
        land(&mut app);
        assert_eq!((app.input.seen(), app.busy(), fake.bodies().len()), ("只给乙贴的😀|".into(), false, n), "{path:?}");
        press(&mut app, Key::Char('c'), CTRL);
    }
    // 要换的还没有读完、又换回来的也一样：这时屏幕一直是同一个。
    std::fs::write(data.join("stuck"), "").unwrap();
    write(&mut app, "只给乙");
    press(&mut app, Key::Char('v'), CTRL);
    press(&mut app, Key::Enter, 0);
    let (sa, sb) = (app.core.load_session(&a, &mut app.lp).unwrap(), app.view.sid);
    app.next = None;
    app.show(sa);
    app.show(sb);
    land(&mut app);
    assert_eq!((app.input.seen(), app.busy(), fake.bodies().len()), ("只给乙贴的😀|".into(), false, n));
    press(&mut app, Key::Char('c'), CTRL);
    turn_to(&mut app, &b);
    std::fs::write(data.join("stuck"), "").unwrap();
    write(&mut app, "给乙");
    press(&mut app, Key::Char('v'), CTRL);
    press(&mut app, Key::Enter, 0);
    land(&mut app);
    calm(&mut app);
    assert!(log_of(&data, &b).contains("给乙贴的😀") && fake.bodies().len() == n + 1);
}

/// 选了别的会话、它还没有读完的时候按回车：等粘贴的和没有在等的一样不办，读到了、换过去了也不发。
#[test]
fn enter_while_another_session_is_being_read_sends_nothing() {
    // 机器忙的时候那边要读好几秒：等剪贴板的时限先到的话，贴的就不要了。
    let _back = opt::Back;
    opt::CLIP_S.set(60);
    for mods in [0, CTRL] {
        let (mut app, fake, [a, _], data) = two("cross-reading");
        clipboard(&data, &[("text/plain", "贴的😀".as_bytes())]);
        std::fs::write(data.join("stuck"), "").unwrap();
        app.core.put_away(&a, &mut app.lp);
        let log = data.join("sessions").join(&a).join("log.jsonl");
        let held = std::fs::File::open(&log).unwrap();
        while fsx::lock(&held).is_err() {
            frame(&mut app, 1, "");
        }
        drop(held);
        // 多出来的是认不得的行，只为了读得久一点。
        let more = "{\"k\":\"zzz\",\"x\":\"xxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxx\"}\n".repeat(300_000);
        std::fs::write(&log, std::fs::read_to_string(&log).unwrap() + &more).unwrap();
        let n = fake.bodies().len();
        write(&mut app, "只给乙");
        press(&mut app, Key::Char('v'), CTRL);
        app.go(&a);
        assert!(app.switching());
        press(&mut app, Key::Enter, mods);
        assert_eq!((app.input.sending, toast(&app)), (None, tx::SWITCHING.get()));
        while app.core.id(app.view.sid) != a {
            frame(&mut app, 2, "");
        }
        std::fs::remove_file(data.join("stuck")).unwrap();
        while app.clip.is_some() {
            frame(&mut app, 2, "");
        }
        frame(&mut app, 0, "");
        assert_eq!((app.input.seen(), app.busy(), fake.bodies().len()), ("只给乙贴的😀|".into(), false, n));
    }
}

/// 一条命令在运行，后面排着一句「排着的😀」；被打断以后那一句接着发的话，会多一次请求。
fn queued(name: &str) -> (App, Fake, PathBuf) {
    let fake = serve(|_, n| {
        let said = if n == 0 { call(0, "shell", r#"{"description":"等着","command":"sleep 25"}"#) } else { r#"{"choices":[{"delta":{"content":"答😀"}}]}"#.into() };
        let over = r#"data: {"choices":[{"delta":{},"finish_reason":"stop"}]}"#;
        Reply { parts: vec![format!("HTTP/1.1 200 OK\r\n\r\ndata: {said}\n\n{over}\n\n").into_bytes()], gap_ms: 0, hold: false }
    });
    let dir = fsx::test_dir(name);
    let mut core = Core::at(dir.join("data"), fake.url());
    let sid = core.new_session(&dir).unwrap();
    let mut app = App::new(core, Loop::new(), Term::none(), sid, &dir);
    app.input = Input::default();
    app.geo = Geo::of(60, 20);
    app.scr.reset(60, 20);
    clipboard(&dir.join("data"), &[("text/plain", "贴的😀".as_bytes())]);
    enter(&mut app, "运行一条命令");
    while app.core.log(sid).entries().iter().all(|e| e.kind != log::ASSISTANT) {
        frame(&mut app, 2, "");
    }
    enter(&mut app, "排着的😀");
    assert_eq!(app.core.waiting(sid).len(), 1);
    (app, fake, dir.join("data"))
}

/// `Ctrl+Enter` 的「立即发送」只给平常的话、`!` 命令和空的输入框：斜杠命令（写错的也是）不带着它，命令接着运行，排着的照旧排着；`/stop` 停下以后，
/// 排着的退回输入框，不接着发。
#[test]
fn a_command_never_sends_what_is_waiting() {
    for line in ["/status", "/xyzzy", "/help", "/stop"] {
        let (mut app, fake, _) = queued("cross-now");
        app.on_input(term::Input::Paste(line.into()));
        press(&mut app, Key::Enter, CTRL);
        if line != "/stop" {
            for _ in 0..50 {
                frame(&mut app, 2, "");
            }
            assert!(app.busy() && app.core.waiting(app.view.sid).len() == 1, "{line}");
            app.menu = None;
            app.interrupt();
        }
        calm(&mut app);
        assert_eq!((app.input.text().trim_start_matches(line), fake.bodies().len()), ("排着的😀", 1), "{line}");
    }
    // 没有命令的照旧：框里空着、写着一句话的、`!` 命令，都打断这一条，排着的马上发。
    for line in ["", "再说一句", "!true"] {
        let (mut app, fake, _) = queued("cross-now-plain");
        write(&mut app, line);
        press(&mut app, Key::Enter, CTRL);
        calm(&mut app);
        assert!(fake.bodies().len() == 2 && fake.bodies()[1].contains("排着的😀"), "{line}");
    }
}

/// 按了 `Ctrl+Enter`、还在等粘贴的，「立即发送」跟着这一次走：取消、清空、改了字的一起不要了，不留给下一条命令；没有取消的，读到了马上发。
#[test]
fn sending_now_belongs_to_the_press_that_asked_for_it() {
    for how in ["esc", "clear", "type", "wait"] {
        let (mut app, fake, data) = queued("cross-now-paste");
        std::fs::write(data.join("stuck"), "").unwrap();
        press(&mut app, Key::Char('v'), CTRL);
        press(&mut app, Key::Enter, CTRL);
        match how {
            "esc" => press(&mut app, Key::Esc, 0),
            "clear" => press(&mut app, Key::Char('c'), CTRL),
            "type" => write(&mut app, "改"),
            _ => {}
        }
        std::fs::remove_file(data.join("stuck")).unwrap();
        while app.clip.is_some() {
            frame(&mut app, 2, "");
        }
        if how == "wait" {
            calm(&mut app);
            let sent = fake.bodies();
            assert!(sent.len() == 2 && sent[1].contains("排着的😀") && sent[1].contains("贴的😀"), "{how}");
            continue;
        }
        app.input.clear();
        // 从命令列表里按 Enter，是平常的提交。
        write(&mut app, "/sto");
        assert!(app.menu.is_some());
        press(&mut app, Key::Enter, 0);
        calm(&mut app);
        assert_eq!((app.input.text(), fake.bodies().len()), ("排着的😀", 1), "{how}");
    }
}

/// 会话列表问着删不删的时候按 `Ctrl+V`：当场不再问，不管剪贴板读到什么、读到了没有；第二次确认已经按过、还在等安静的也不删。别的键、终端自己贴进来的
/// 照旧也是。预设的列表里一样，前一下粘贴还没有读到的也是。
#[test]
fn pasting_takes_back_the_question_of_deleting() {
    let (mut app, root) = with_sessions("cross-ask", 3);
    let data = root.parent().unwrap().to_path_buf();
    let left = || std::fs::read_dir(&root).unwrap().filter(|d| d.as_ref().unwrap().file_name().to_str().unwrap().starts_with("019b3bbc-fd40")).count();
    let ask = |app: &App| app.menu.as_ref().unwrap().ask;
    let quiet = |app: &mut App| {
        let t0 = fmt::mono_ms();
        while fmt::mono_ms() < t0 + opt::CONFIRM_MS.get() as u64 + 100 {
            frame(app, 20, "");
        }
    };
    app.settle_list();
    for (kinds, stuck) in [(&[][..], false), (&[("text/plain", "第".as_bytes())], false), (&[("text/plain", "第".as_bytes())], true)] {
        clipboard(&data, kinds);
        for times in [1, 2] {
            if stuck {
                std::fs::write(data.join("stuck"), "").unwrap();
            }
            frame(&mut app, 0, "");
            for n in 1..=times {
                press(&mut app, Key::Char('d'), CTRL);
                app.settle_list();
                frame(&mut app, 0, "");
                assert_eq!(ask(&app), n, "{kinds:?} {stuck} {times}");
            }
            press(&mut app, Key::Char('v'), CTRL);
            assert_eq!(ask(&app), 0, "{kinds:?} {stuck} {times}");
            quiet(&mut app);
            // 这时再按，是重新问。
            press(&mut app, Key::Char('d'), CTRL);
            app.settle_list();
            quiet(&mut app);
            assert_eq!((ask(&app), left()), (1, 3), "{kinds:?} {stuck} {times}");
            let _ = std::fs::remove_file(data.join("stuck"));
            while app.clip.is_some() {
                frame(&mut app, 2, "");
            }
            // 读到的当成搜索的字，也不接着问。
            press(&mut app, Key::Back, 0);
            app.settle_list();
        }
    }
    // 没有别的键打断的，照旧删得掉。
    frame(&mut app, 0, "");
    for _ in 0..2 {
        press(&mut app, Key::Char('d'), CTRL);
        app.settle_list();
        frame(&mut app, 0, "");
    }
    quiet(&mut app);
    disk::wait();
    assert_eq!(left(), 2);

    let (mut app, _fake) = after_a_turn("cross-ask-preset");
    let dir = fsx::test_dir("cross-ask-preset-2");
    app.core.write_to(&dir);
    let all = "[presets.甲]\nunlisted = \"off\"\n[presets.乙]\nunlisted = \"on\"\n";
    std::fs::write(dir.join("config.toml"), all).unwrap();
    let data = app.cwd.join("data");
    clipboard(&data, &[]);
    std::fs::write(data.join("stuck"), "").unwrap();
    app.preset("");
    write(&mut app, "jj");
    for _ in 0..2 {
        write(&mut app, "d");
        assert_eq!(ask(&app), 1);
        press(&mut app, Key::Char('v'), CTRL);
        assert_eq!((ask(&app), toast(&app)), (0, ""));
    }
    std::fs::remove_file(data.join("stuck")).unwrap();
    disk::wait();
    assert_eq!(std::fs::read_to_string(dir.join("config.toml")).unwrap(), all);
}

/// 命令列表里没有打全的 `/delete`，Enter 只补全，会话还在；松开以后再按一次就删；一开始就打全了的，当场删。
#[test]
fn enter_on_a_half_typed_delete_only_completes_it() {
    for (typed, half) in [("/d", true), ("/del", true), ("/dlt", true), ("/delete", false)] {
        let (mut app, _fake, [a, b], data) = two("cross-delete");
        let there = |id: &str| data.join("sessions").join(id).exists();
        write(&mut app, typed);
        assert_eq!(app.menu.as_ref().unwrap().pick(), "delete", "{typed}");
        if half {
            press(&mut app, Key::Enter, 0);
            frame(&mut app, 0, "");
            assert_eq!((app.input.text(), app.core.id(app.view.sid)), ("/delete", &*b), "{typed}");
            assert_eq!(app.menu.as_ref().unwrap().pick(), "delete", "列表还在，说明看得到：{typed}");
            quiet(&mut app);
        }
        assert!(there(&b), "{typed}");
        press(&mut app, Key::Enter, 0);
        while !toast(&app).starts_with("已删除") {
            frame(&mut app, 2, "");
        }
        assert!(!there(&b) && there(&a) && app.input.is_empty() && app.core.id(app.view.sid) != b, "{typed}");
    }
}

/// 一直转到最后一次 Enter 以后安静够久。
fn quiet(app: &mut App) {
    while app.lp.armed(T_ERASE) {
        frame(app, 2, "");
    }
}

/// `/d` 补全成 `/delete` 以后，Enter 按着不放、连着按都不删，不管头一次重复隔多久；松开以后再按才删。确认了、还在等安静的时候按别的键、点一下、换会话
/// 都不删了；一条命令的列表都画不下的窗口里也一样。
#[test]
fn holding_enter_never_deletes_what_it_just_completed() {
    let _back = opt::Back;
    opt::CONFIRM_MS.set(100);
    // 头一次重复以前安静过没有。
    for (late, bare) in [(false, false), (true, false), (true, true)] {
        let (mut app, _fake, [_, b], data) = two("cross-held");
        let there = || data.join("sessions").join(&b).exists();
        let hit = |app: &mut App, n: usize| {
            for _ in 0..n {
                // 列表画不下的，画那一帧时就收了。
                app.menu.take_if(|_| bare);
                press(app, Key::Enter, 0);
                frame(app, 5, "");
            }
        };
        write(&mut app, "/d");
        press(&mut app, Key::Enter, 0);
        for _ in 0..2 {
            if late {
                quiet(&mut app);
            }
            hit(&mut app, 9);
            quiet(&mut app);
            assert_eq!((app.input.text(), there(), app.core.id(app.view.sid)), ("/delete", true, &*b), "{late} {bare}");
        }
        // 确认了又反悔。
        hit(&mut app, 1);
        press(&mut app, Key::Esc, 0);
        quiet(&mut app);
        assert_eq!((app.input.text(), there()), ("/delete", true), "{late} {bare}");
        press(&mut app, Key::Back, 0);
        press(&mut app, Key::Enter, 0);
        assert_eq!(app.input.text(), "/delete");
        quiet(&mut app);
        hit(&mut app, 1);
        app.on_input(term::Input::Mouse(Act::Press, 0, 0));
        app.on_input(term::Input::Mouse(Act::Release, 0, 0));
        quiet(&mut app);
        assert!(there(), "{late} {bare}");
        hit(&mut app, 1);
        quiet(&mut app);
        while !toast(&app).starts_with("已删除") {
            frame(&mut app, 2, "");
        }
        assert!(!there() && app.input.is_empty() && app.brink == 0, "{late} {bare}");
        // 自己打全的，刚按过 Enter 也当场删。
        enter(&mut app, "丙一");
        calm(&mut app);
        let c = app.core.id(app.view.sid).to_owned();
        write(&mut app, "/delete");
        press(&mut app, Key::Enter, 0);
        assert_ne!(app.core.id(app.view.sid), c);
    }
}

/// 确认了删当前的会话，还在等安静的时候换成了别的会话：换过去的那一个不删。
#[test]
fn a_delete_that_was_confirmed_is_not_carried_to_another_session() {
    let (mut app, _fake, [a, b], data) = two("cross-held-other");
    write(&mut app, "/d");
    press(&mut app, Key::Enter, 0);
    quiet(&mut app);
    press(&mut app, Key::Enter, 0);
    turn_to(&mut app, &a);
    quiet(&mut app);
    for _ in 0..20 {
        frame(&mut app, 2, "");
    }
    assert!([&a, &b].iter().all(|id| data.join("sessions").join(id).exists()) && app.core.id(app.view.sid) == a);
}

/// 选了甲、它还在读的时候打 `/d`、按着 Enter 不放：甲换上来以后，还按着的不能当成自己打全的，把甲当场删掉。
#[test]
fn holding_enter_across_a_switch_deletes_neither() {
    let _back = opt::Back;
    opt::CONFIRM_MS.set(100);
    let (mut app, _fake, [a, b], data) = two("cross-held-switch");
    app.core.put_away(&a, &mut app.lp);
    let log = data.join("sessions").join(&a).join("log.jsonl");
    let held = std::fs::File::open(&log).unwrap();
    while fsx::lock(&held).is_err() {
        frame(&mut app, 1, "");
    }
    drop(held);
    // 多出来的是认不得的行，只为了读得久一点。
    let more = "{\"k\":\"zzz\",\"x\":\"xxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxx\"}\n".repeat(300_000);
    std::fs::write(&log, std::fs::read_to_string(&log).unwrap() + &more).unwrap();
    app.go(&a);
    write(&mut app, "/d");
    assert!(app.switching());
    let mut after = 0;
    while after < 9 {
        press(&mut app, Key::Enter, 0);
        frame(&mut app, 5, "");
        after += (app.core.id(app.view.sid) != b) as usize;
    }
    quiet(&mut app);
    assert!([&a, &b].iter().all(|id| data.join("sessions").join(id).exists()));
    assert_eq!((app.core.id(app.view.sid), app.input.text()), (&*a, "/delete"));
}

/// 确认了、还在等安静的时候，停下来退回了话：框里还是那一条 `/delete`，照删；话没有连同它发出去，另外收着，按 ↑ 找得到。
#[test]
fn words_that_come_back_never_go_out_with_the_delete() {
    let (mut app, fake, [_, b], data) = two("cross-held-back");
    write(&mut app, "/d");
    press(&mut app, Key::Enter, 0);
    quiet(&mut app);
    press(&mut app, Key::Enter, 0);
    let n = fake.bodies().len();
    assert!(!app.put_back(vec![Said { text: "退回来的😀".into(), ..Said::default() }]));
    assert_eq!(app.input.text(), "/delete");
    quiet(&mut app);
    calm(&mut app);
    // 目录由写盘的线程删。
    disk::wait();
    assert_eq!((app.input.text(), fake.bodies().len(), data.join("sessions").join(&b).exists()), ("", n, false));
    press(&mut app, Key::Up, 0);
    assert_eq!(app.input.text(), "退回来的😀");
}

/// 列表问着删不删的时候，除了问它的那个键，按什么、点哪里、滚滚轮都当场不再问，确认过了、在等安静的也不删；正文里有选中的字的，`Esc`、`Ctrl+C`
/// 照旧先管选中的字。预设的列表里一样，问的那一句一起收掉。
#[test]
fn anything_else_takes_back_the_question_of_deleting() {
    use term::Input::{Key as K, Mouse, Wheel};
    let (mut app, _fake, [a, b], data) = two("cross-anything");
    turn_to(&mut app, &b);
    let ask = |app: &App| app.menu.as_ref().map_or(0, |m| m.ask);
    let list = |app: &mut App| {
        app.menu = None;
        app.on_input(term::Input::Paste("/sessions".into()));
        press(app, Key::Enter, 0);
        while app.look.is_some() {
            frame(app, 1, "");
        }
        app.settle_list();
        frame(app, 0, "");
    };
    let ways = |click| [K(Key::Esc, 0), K(Key::Char('c'), CTRL), K(Key::Char('v'), CTRL), K(Key::Char('g'), CTRL), K(Key::Char('t'), CTRL), K(Key::Char('x'), 0), Mouse(Act::Press, 5, 2), click, Wheel(1)];
    for (n, picked) in (0..9).flat_map(|n| [(n, false), (n, true)]) {
        if picked {
            mouse(&mut app, Act::Press, (5, 2));
            mouse(&mut app, Act::Drag, (9, 2));
            mouse(&mut app, Act::Release, (9, 2));
            assert!(app.view.picked());
        }
        for times in [1, 2] {
            list(&mut app);
            for i in 1..=times {
                press(&mut app, Key::Char('d'), CTRL);
                app.settle_list();
                frame(&mut app, 0, "");
                assert_eq!(ask(&app), i, "{n} {picked} {times}");
            }
            let at = Mouse(Act::Press, app.panel_at.x + 5, app.panel_at.y + 1);
            let how = ways(at).into_iter().nth(n).unwrap();
            app.on_input(how);
            assert_eq!(ask(&app), 0, "{n} {picked} {times}");
            // 选中的字照旧先管。
            assert!(app.menu.is_some() || n == 0, "{n} {picked}");
            let t0 = fmt::mono_ms();
            while times == 2 && fmt::mono_ms() < t0 + opt::CONFIRM_MS.get() as u64 + 60 {
                frame(&mut app, 20, "");
            }
            disk::wait();
            assert!([&a, &b].iter().all(|id| data.join("sessions").join(id).exists()), "{n} {picked} {times}");
            app.on_input(Mouse(Act::Release, 0, 0));
        }
        app.menu = None;
        press(&mut app, Key::Esc, 0);
    }

    let dir = fsx::test_dir("cross-anything-preset");
    app.core.write_to(&dir);
    std::fs::write(dir.join("config.toml"), "[presets.甲]\nunlisted = \"off\"\n[presets.乙]\nunlisted = \"on\"\n").unwrap();
    for n in 0..9 {
        app.menu = None;
        app.preset("");
        write(&mut app, "jjd");
        frame(&mut app, 0, "");
        assert!(ask(&app) == 1 && toast(&app).contains("删除"), "{n} {}", toast(&app));
        let at = Mouse(Act::Press, app.panel_at.x + 5, app.panel_at.y + 1);
        app.on_input(ways(at).into_iter().nth(n).unwrap());
        assert!(ask(&app) == 0 && !toast(&app).contains("删除"), "{n} {}", toast(&app));
        app.on_input(Mouse(Act::Release, 0, 0));
        // 剪贴板另有一条线程在读：读完说的那句别落到下一样头上。
        while app.clip.is_some() {
            frame(&mut app, 2, "");
        }
    }
}

/// 换了会话，办在上一个会话上的列表关掉：模型、思考强度、预设、换预设以前问的、`/jump`。命令、会话的列表留着。换过来的是自己选的，还是别的窗口
/// 这时才放手的，都一样。
#[test]
fn a_list_for_one_session_does_not_stay_for_the_next() {
    let _back = opt::Back;
    opt::HANDOVER_MS.set(60_000);
    let (mut app, _fake, [a, b], data) = two("cross-list");
    let (mut from, mut to) = (b, a);
    for (n, far) in (0..7).flat_map(|n| [(n, false), (n, true)]) {
        turn_to(&mut app, &from);
        let held = far.then(|| {
            // 在别的窗口里开着，那边正在退出：没有人在听。
            app.core.put_away(&to, &mut app.lp);
            let log = std::fs::File::open(data.join("sessions").join(&to).join("log.jsonl")).unwrap();
            while fsx::lock(&log).is_err() {
                frame(&mut app, 1, "");
            }
            log
        });
        if far {
            app.go(&to);
            assert!(app.asking());
        }
        match n {
            0 => app.choose(Kind::Models, ""),
            1 => app.choose(Kind::Efforts, ""),
            2 => app.preset(""),
            3 => {
                app.preset("");
                app.menu.as_mut().unwrap().kind = Kind::Ask;
            }
            4 => {
                app.menu = None;
                app.jump();
                while app.jumping.is_some() {
                    app.landed(&[], 0, 0);
                    frame(&mut app, 1, "");
                }
            }
            5 => write(&mut app, "/m"),
            _ => {
                app.list("");
                while app.look.is_some() {
                    frame(&mut app, 1, "");
                }
                // 列会话的时候不再等别的窗口。
                if far {
                    app.go(&to);
                }
            }
        }
        assert!(app.menu.is_some(), "{n} {far}");
        drop(held);
        turn_to(&mut app, &to);
        assert_eq!(app.menu.is_some(), n >= 5, "{n} {far}");
        app.menu = None;
        app.input.clear();
        core::mem::swap(&mut from, &mut to);
    }
}

/// 保底的一道：列表开着的时候不知怎么换了会话（没有经过 `enter`），选定也不改这一个会话的。
#[test]
fn a_list_never_acts_on_another_session() {
    let (mut app, _fake, [a, _], _) = two("cross-list-last");
    let sid = app.core.load_session(&a, &mut app.lp).unwrap();
    while app.core.loading(sid) {
        frame(&mut app, 2, "");
    }
    let was = app.core.preset(sid);
    app.preset("");
    press(&mut app, Key::Down, 0);
    app.view = View::new(sid);
    app.view.sync_core(&app.core);
    press(&mut app, Key::Enter, 0);
    disk::wait();
    assert!(app.menu.is_none() && app.core.preset(sid) == was && app.core.soon(sid).is_empty());
}

/// `/sessions 名字` 还没有列好的时候选了别的会话：不再换到那个名字的。
#[test]
fn a_named_session_is_forgotten_once_another_is_chosen() {
    let (mut app, _fake, [a, b], _) = two("cross-named");
    enter(&mut app, "/new");
    app.on_input(term::Input::Paste("/sessions 甲一".into()));
    press(&mut app, Key::Enter, 0);
    assert!(app.look.is_some());
    app.go(&b);
    for _ in 0..100 {
        frame(&mut app, 2, "");
    }
    assert_eq!((app.core.id(app.view.sid), toast(&app)), (&*b, ""));
    // 没有选别的，照旧换过去。
    app.on_input(term::Input::Paste("/sessions 甲一".into()));
    press(&mut app, Key::Enter, 0);
    while app.core.id(app.view.sid) != a {
        frame(&mut app, 2, "");
    }
}

/// 会话删掉以后，它的位置给了下一个：编辑着的、开着的列表不会算到那一个头上。
#[test]
fn a_session_in_the_same_place_is_another_one() {
    let (mut app, fake, [_, b], data) = two("cross-place");
    let sid = app.view.sid;
    enter(&mut app, "/edit");
    assert!(app.input.editing.is_some_and(|e| e.0 == sid));
    app.input.replace("/delete");
    press(&mut app, Key::Enter, 0);
    while !toast(&app).starts_with("已删除") {
        frame(&mut app, 2, "");
    }
    assert!(!data.join("sessions").join(&b).exists());
    enter(&mut app, "/new");
    assert_eq!((app.view.sid, app.input.editing.is_none()), (sid, true));
    let n = fake.bodies().len();
    said(&mut app, "丙一");
    let id = app.core.id(sid).to_owned();
    assert!(fake.bodies().len() == n + 1 && !log_of(&data, &id).contains("withdraw"));
}
