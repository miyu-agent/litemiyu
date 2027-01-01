//! 窗口多大、框里几行、忙不忙，随便什么先后，每一步都画一帧：不崩，光标在输入框里，画不出来的列表、后台面板不留着。核心是真的，接着假的模型：
//! 等第一个字、说到一半、说完、正在运行命令、后台命令和定时都在，轮着来。`MI_AGENT_TEST_SEED` 换一个种子就是另外一批。
use super::super::term::SHIFT;
use super::*;
use crate::base::{disk, ev, fsx, sys};
use crate::core::acp::NO_CONTEXT;
use crate::core::log::{self, Cost};
use crate::testkit::{Reply, serve};
use std::sync::atomic::AtomicBool;

#[path = "app_crew_tests.rs"]
mod mates;
#[path = "app_cross_tests.rs"]
mod cross;
#[path = "app_mix_tests.rs"]
mod mix;
#[path = "app_recents_tests.rs"]
mod recents;
#[path = "app_side_tests.rs"]
mod side;

/// 参数里只有引号要转义，`{:?}` 写出来的和 JSON 一样。
fn call(k: u8, name: &str, args: &str) -> String {
    format!(r#"{{"choices":[{{"delta":{{"tool_calls":[{{"index":{k},"id":"c{k}","type":"function","function":{{"name":"{name}","arguments":{args:?}}}}}]}}}}]}}"#)
}

fn answer(n: usize) -> Reply {
    let said = format!(r#"{{"choices":[{{"delta":{{"content":{:?}}}}}]}}"#, "回答的一行[😀](https://a.example/长)\n\n".repeat(n % 7 + 1));
    let over = r#"{"choices":[{"delta":{},"finish_reason":"stop"}]}"#.to_owned();
    let shell = |rest: &str| format!(r#"{{"description":"跑一下😀",{rest}}}"#);
    let events = match n % 5 {
        0 => vec![],
        1 => vec![said],
        2 => vec![call(0, "shell", &shell(r#""command":"sleep 9""#)), over],
        3 => {
            // 一半很快结束，另一半一直开着：机器忙的时候，快的那种画到以前就结束了。
            let back = format!(r#""command":"echo 输出; sleep {}","run_in_background":true"#, if n % 2 == 0 { "0.2" } else { "60" });
            let wake = r#"{"delay_seconds":3600,"prompt":"看看😀","reason":"等一会儿"}"#;
            vec![call(0, "shell", &shell(&back)), call(1, "schedule_wakeup", wake), over]
        }
        _ => vec![said, over],
    };
    let body: String = events.iter().map(|e| format!("data: {e}\n\n")).collect();
    Reply { parts: vec![format!("HTTP/1.1 200 OK\r\n\r\n{body}").into_bytes()], gap_ms: 0, hold: n % 5 < 2 }
}

fn mouse(app: &mut App, act: Act, (x, y): (u16, u16)) {
    app.on_input(term::Input::Mouse(act, x, y));
}

/// 移到一格上停下来。
fn rest(app: &mut App, at: (u16, u16)) {
    mouse(app, Act::Move, at);
    app.rest();
}

/// 在一格上按下再松开。
fn click(app: &mut App, at: (u16, u16)) {
    mouse(app, Act::Press, at);
    mouse(app, Act::Release, at);
}

fn h(app: &App) -> &Hand {
    static NONE: Hand = Hand { press: None, said: String::new(), place: None, look: None, under: String::new(), opens: false, lit: Spot::None, last: None, calm: 0, key: String::new(), row: 0, wide: 0 };
    app.hand.as_deref().unwrap_or(&NONE)
}

/// 状态行右边写着用量的那几格。
fn on_usage(app: &App, (x, y): (u16, u16)) -> bool {
    y == app.foot_y && x >= app.usage_x && x < app.geo.text_x + app.geo.text_w
}

/// 侧边栏、开着的框里选中了字。
fn held(app: &App) -> bool {
    let ends = if let Some(s) = app.side.as_ref().filter(|s| s.held.is_some()) { s.held } else { app.panel.as_ref().map_or_else(|| app.menu.as_ref().and_then(|m| m.held), |p| p.held) };
    ends.is_some_and(|(a, b)| a != b)
}

/// 亮着的、指针的样子，和照现在屏上画的认的一样。
fn hover_holds(app: &mut App, did: &str) {
    let hit = matches!(app.spot(app.at), Spot::Side(y) if app.beside(y) != super::side::Hit::None);
    let app = &*app;
    // 还没有在像能点的东西上停过的，什么都不亮。
    let ((x, y), drag) = (if app.hand.is_some() { app.at } else { (u16::MAX, u16::MAX) }, h(app).press.as_ref().is_some_and(|p| app.view.picked() || held(app) || matches!(p.2, Spot::Input)));
    // 右边的滚动条：停在上面、按着的时候才有，底下的都不算。
    let bar = app.view.bar.is_some();
    assert!(!bar || !drag && !app.geo.small() && (app.view.held() || app.at.0 + 1 == app.geo.w), "鼠标在 {:?}，做过的：{did}", app.at);
    // 竖线和它右边都是侧边栏的。
    let aside = x >= app.geo.w;
    let body = !drag && !bar && !aside && !app.geo.small() && !app.jobs_at.has(x, y) && !(app.panel.is_some() && app.panel_at.has(x, y)) && y >= 1 && y <= app.body_h && y < app.cover;
    let over = body.then(|| app.view.target(y - 1, app.cell((x, y)))).flatten();
    let lit = match () {
        _ if drag || app.geo.small() => Spot::None,
        _ if bar => Spot::Bar,
        _ if aside => Spot::None,
        _ if app.jobs_at.has(x, y) => Spot::Jobs,
        _ if on_usage(app, (x, y)) => if x < app.compact_x { Spot::Usage } else { Spot::Compact },
        _ if app.below.1 > 0 && y.wrapping_add(1) == app.input_y => if (app.below.0..app.below.1).contains(&x) { Spot::Bottom } else { Spot::None },
        _ if y < app.panel_at.y && y.wrapping_sub(app.body_h + 3) < app.queued => {
            let k = y - app.body_h - 3;
            if (app.geo.text_x..app.ends[k as usize]).contains(&x) { Spot::Queued(k) } else { Spot::None }
        }
        _ if y != u16::MAX && y > app.foot_y => app.mate((x, y)),
        _ => Spot::None,
    };
    let link = if body && x >= app.geo.box_x + app.geo.indent + 2 { app.view.link(y - 1, app.col(x)) } else { "" };
    assert_eq!((app.view.over, app.term.hand()), (over, over.is_some() || lit != Spot::None || h(app).opens || hit && !drag), "鼠标在 {x}、{y}，做过的：{did}");
    assert_eq!(app.hand.as_ref().map_or(Spot::None, |h| h.lit), lit, "鼠标在 {x}、{y}，做过的：{did}");
    assert!(h(app).place.is_some() || h(app).said == link || h(app).press.is_some() && !drag, "{} 和 {link}，鼠标在 {x}、{y}，做过的：{did}", h(app).said);
    assert!(app.view.mark.is_none() || h(app).opens && h(app).place == app.view.mark, "鼠标在 {x}、{y}，做过的：{did}");
}

/// 等侧边栏里最近的会话列好、画出来。
fn seated(app: &mut App) {
    while app.side.as_ref().is_some_and(|s| s.look.is_some()) {
        disk::wait();
        app.seat();
        if app.dirty {
            let last = std::mem::take(&mut app.scr.last);
            app.draw();
            app.scr.last = [last, std::mem::take(&mut app.scr.last)].concat();
        }
        std::thread::yield_now();
    }
}

/// 侧边栏各行的哈希，转着圈的几行不算：那一格一直在变。
fn aside(app: &App) -> Vec<u64> {
    let mut all = app.scr.aside();
    app.side.iter().flat_map(|s| &s.spins).for_each(|&y| all[y as usize] = 0);
    all
}

/// 收下到现在为止的事（没有事就等 `ms` 毫秒），画一帧。
fn frame(app: &mut App, ms: u64, did: &str) {
    let mut events = Vec::new();
    app.lp.timer(ms, T_FRAME);
    app.lp.wait(&mut events);
    // 一个进程只有一个循环能接信号，核心的测试要用：写进了文件、子进程结束了，每次都当作来过。
    for e in [ev::LANDED, term::CHLD].map(|token| Event { token }).into_iter().chain(events) {
        match e.token {
            T_TICK => app.tick(),
            T_FRAME | T_TOAST | T_PANEL => {}
            T_CREW => app.count_on(),
            T_REST => app.rest(),
            T_ERASE => app.erase(),
            T_AGAIN => app.retry(),
            _ => app.on_core(e),
        }
    }
    app.draw();
    // 画面变了，鼠标底下的东西跟着换：至多再画一帧就停下。
    if app.dirty {
        app.draw();
    }
    // 看得见的几个会话还没有读到，这一帧先不画。
    if app.menu.as_ref().and_then(|m| m.roll.as_ref()).is_some_and(|r| r.blank > 0) {
        return;
    }
    assert!(!app.dirty, "停不下来，做过的：{did}");
    // 侧边栏里的东西变了才重排：没有重排的，重排一遍也一样。
    if app.scr.side > 0 && !app.geo.small() && app.child.is_none() {
        seated(app);
        let (was, last) = (aside(app), app.scr.last.clone());
        app.draw_side();
        app.scr.flush(app.cursor);
        assert!(was == aside(app), "侧边栏还是旧的，做过的：{did}\n{}", String::from_utf8_lossy(&app.scr.last).replace('\x1b', "␛"));
        app.scr.last = last;
    }
    // 终端借给了外部编辑器的，不往里写。
    if app.child.is_none() {
        hover_holds(app, did);
    }
    let g = app.geo;
    if app.view.picked() && !g.small() {
        app.view.pick_holds(&app.core, &g, did);
    }
    assert!(!app.view.still || h(app).press.is_some(), "没有按着还停着，做过的：{did}");
    if g.small() {
        return assert_eq!(app.cursor, None, "{did}");
    }
    assert!(app.body_h + 1 < app.input_y, "输入框盖住了上面的行，做过的：{did}");
    assert!(app.menu.as_ref().is_none_or(|m| m.height(app.input_y) > 0), "列表没地方画还留着，做过的：{did}");
    // 没说过话的才是首页：框窄一些，状态行跟着框走；别的时候状态行在最下面一行。
    let sub = app.core.boss(app.view.sid) != app.view.sid;
    assert_eq!(g.home, app.view.is_home() && !app.busy() && !app.core.loading(app.view.sid) && !sub, "{did}");
    // 状态行下面是子代理的几行，上面空一行。
    let under = app.crew.as_ref().map_or(0, |c| c.rows.len() as u16 + !c.rows.is_empty() as u16);
    assert!(app.input_y + 3 <= app.foot_y && app.foot_y < g.h && (g.home || app.foot_y + under == g.h - 1), "状态行在第 {} 行，做过的：{did}", app.foot_y);
    assert!(!matches!(app.focus, Focus::Row(_)) || under > 0, "选中着没有画出来的，做过的：{did}");
    assert!(app.input_y < 3 || app.toast.is_none() || app.menu.is_some() || app.panel.is_some() || app.cover < app.input_y, "提示没地方画，做过的：{did}");
    assert!(app.panel.is_none() || app.panel_at.h > 0, "面板没地方画还留着，做过的：{did}");
    match app.cursor {
        // 滚轮把光标滚到框外面去了。
        None => assert!(app.input.rolled(), "不知道光标在哪里，做过的：{did}"),
        // 在框的两道边中间，框下面是状态行；藏着的也在。
        Some((x, y, shown)) => {
            assert!(x < g.w && app.input_y < y && y < app.foot_y - 1, "光标在 {x}、{y}，窗口 {}x{}，做过的：{did}", g.w, g.h);
            assert!(shown || app.choosing() || app.panel.is_some() || app.focus != Focus::Input && app.input.is_empty(), "没有光标，做过的：{did}");
        }
    }
}

/// 还没说过话：输入框、状态行、空一行、工作目录一组，上下居中，框不宽过 80 列。上面放不下列表、提示的往下让；窗口矮得留不出地方的不写目录。
/// 说了第一句就到底下，铺满原来的宽度；撤回到一句都没有，又是首页。
#[test]
fn the_box_is_in_the_middle_until_something_is_said() {
    let fake = serve(|_, _| answer(4));
    let dir = fsx::test_dir("app-home");
    let mut core = Core::at(dir.join("data"), fake.url());
    let sid = core.new_session(&dir).unwrap();
    let mut app = App::new(core, Loop::new(), Term::none(), sid, &dir);
    app.input = Input::default(); // 不碰真的输入历史
    let at = |app: &mut App, w: u16, h: u16| {
        app.geo = Geo::of(w, h);
        app.scr.reset(w, h);
        frame(app, 0, "");
        (app.input_y, app.foot_y)
    };
    let key = |app: &mut App, c| app.on_input(term::Input::Key(c, 0));
    let sizes = || [20, 60, 79, 100, 200].into_iter().flat_map(|w| (10..60).map(move |h| (w, h)));
    for lines in [1, 3, 9] {
        for (w, h) in sizes() {
            let (y, foot) = at(&mut app, w, h);
            let g = app.geo;
            assert!(g.home && g.box_w == Geo::of(w, h).box_w.min(80) && g.box_x == (w - g.box_w) / 2, "{w}×{h}");
            // 工作目录和它上面空着的一行，上面要留的（列表、提示，至少两行）放得下才写；框最低到哪里。
            let ih = foot - y;
            let tail = |above: u16| if h - 1 - ih >= above.max(2) + 2 { 2 } else { 0 };
            let (above, below) = (y, h - 1 - foot - tail(0));
            assert!(above.abs_diff(below) <= 1 || above == 2 && below < 2, "{w}×{h}，{lines} 行：上面 {above}，下面 {below}");
            // 列表贴着框；放得下的话框不动，放不下的往下让，一直让到底。
            app.menu = Some(Menu::commands("", false));
            let (y2, foot2) = at(&mut app, w, h);
            let mh = y2 - app.cover;
            let low = h - 1 - ih - tail(mh);
            assert!((mh >= 3 || low < 3) && foot2 - y2 == ih && mh <= y2 && y2 <= low, "{w}×{h}，{lines} 行：{y}、{y2}，列表 {mh} 行");
            assert!(y2 == y.max(mh) || tail(0) > tail(mh), "{w}×{h}，{lines} 行：{y}、{y2}，列表 {mh} 行");
            // 列表先占，剩下的才写目录。
            assert!(mh == 7 || y2 == low && tail(mh) == 0, "{w}×{h}，{lines} 行：还有地方，列表却只有 {mh} 行");
            app.menu = None;
            // 提示也是。它在框的正上面，一行都不少。
            app.say("未设置模型，请在 config.toml 的 [models] 中填写 chat · 😀", false);
            let (y3, _) = at(&mut app, w, h);
            let need = app.toast.as_ref().unwrap().height(&g);
            let low = h - 1 - ih - tail(need);
            assert!(y3 == y.max(need).min(low) || tail(0) > tail(need), "{w}×{h}，{lines} 行：{y}、{y3}，提示 {need} 行");
            assert!(y3 - app.cover == need || low < need, "{w}×{h}，{lines} 行：{y}、{y3}，提示 {need} 行");
            app.toast = None;
        }
        app.on_input(term::Input::Paste("字\n".repeat(if lines == 1 { 2 } else { 6 })));
    }
    app.input = Input::default();
    at(&mut app, 100, 30);
    app.on_input(term::Input::Paste("说一句".into()));
    key(&mut app, Key::Enter);
    frame(&mut app, 0, "");
    assert!(!app.geo.home && app.foot_y == 29 && app.geo == Geo::of(100, 30));
    while app.busy() {
        frame(&mut app, 2, "");
    }
    app.command("undo");
    frame(&mut app, 0, "");
    assert!(app.geo.home && app.geo == Geo::home(100, 30) && app.foot_y < 28 && app.input.text() == "说一句");
    // 点的是跟着框走的那一行，不是最下面一行。这时还没有用量和后台命令，当它们有。
    let (x, foot) = (app.geo.text_x + 40, app.foot_y);
    app.usage_x = x;
    (app.jobs_at.x, app.jobs_at.w, app.jobs_at.h) = (x - 9, 8, 1);
    assert!(matches!(app.spot((x, foot)), Spot::Usage) && matches!(app.spot((x, 29)), Spot::None), "{x}、{foot}");
    assert!(matches!(app.spot((x - 9, foot)), Spot::Jobs) && matches!(app.spot((x - 9, 29)), Spot::None), "{x}、{foot}");
}

/// 大会话要读一会儿才换过去，这时还能开眼前这个会话的面板：换过去以后它关了，按钮也不算选中着，不会写着上一个会话的命令。
#[test]
fn the_panel_of_the_session_left_behind_closes() {
    let dir = fsx::test_dir("app-panel");
    let mut core = Core::at(dir.clone(), String::new());
    let (old, new) = (core.new_session(&dir).unwrap(), core.new_session(&dir).unwrap());
    let mut app = App::new(core, Loop::new(), Term::none(), old, &dir);
    app.next = Some(View::new(new));
    (app.panel, app.focus) = (Some(Panel::of(old)), Focus::Jobs);
    app.turn();
    assert!(app.view.sid == new && app.panel.is_none() && app.focus == Focus::Input);
}

/// 日志写不进去：结束行里写着原因，不另外弹一句，话回到输入框里；能写了再按一次回车就好。别的会话写不进去的弹一句，不切过去，不动
/// 正在打的字。
#[test]
fn words_that_cannot_be_written_come_back_with_the_reason() {
    let fake = serve(|_, _| answer(4));
    let dir = fsx::test_dir("app-unsaved");
    let data = dir.join("data");
    let mut core = Core::at(data.clone(), fake.url());
    let (sid, other) = (core.new_session(&dir).unwrap(), core.new_session(&dir).unwrap());
    let mut app = App::new(core, Loop::new(), Term::none(), sid, &dir);
    app.input = Input::default(); // 不碰真的输入历史
    app.geo = Geo::of(60, 20);
    app.scr.reset(60, 20);
    std::fs::write(&data, "占着").unwrap();
    app.core.prompt(other, "别的会话里的", &mut app.lp);
    app.on_input(term::Input::Paste("第一句，结尾是表情😀".into()));
    for told in ["别的会话的", "这一个的"] {
        while app.core.busy(other) || app.busy() {
            frame(&mut app, 2, "");
        }
        let said = app.toast.take().map(|t| t.text.to_string());
        let want = "无法写入会话日志，请检查磁盘空间和目录权限";
        assert_eq!((said.as_deref(), app.view.sid, app.input.text()), ((told == "别的会话的").then_some(want), sid, "第一句，结尾是表情😀"), "{told}");
        let rows = app.view.rows(&app.core, 60, 12);
        assert_eq!(rows.contains(&format!("  出错：{want}")), told == "这一个的", "{told}：{rows:?}");
        if told == "这一个的" {
            // 结束行也没有写成，要等写盘线程记下来：先拿掉文件的话，它没写成是再说一次以后才知道的，话又还回来。
            crate::base::disk::wait();
            std::fs::remove_file(&data).unwrap();
        }
        app.on_input(term::Input::Key(Key::Enter, 0));
    }
    while app.busy() {
        frame(&mut app, 2, "");
    }
    crate::base::disk::wait();
    let log = std::fs::read_to_string(data.join("sessions").join(app.core.id(sid)).join("log.jsonl")).unwrap();
    assert!(app.input.is_empty() && log.matches("第一句，结尾是表情😀").count() == 1 && log.contains("回答的一行"), "{log}");
}

/// 第一句刚说完就开新会话，写盘后来才失败：会话列表里照那一句找得到原来的会话，切回去话就在输入框里。
#[test]
fn words_left_behind_in_another_session_are_found_in_the_list() {
    let fake = serve(|_, _| answer(4));
    let dir = fsx::test_dir("app-left");
    let data = dir.join("data");
    let mut core = Core::at(data.clone(), fake.url());
    let first = core.new_session(&dir).unwrap();
    let mut app = App::new(core, Loop::new(), Term::none(), first, &dir);
    app.input = Input::default(); // 不碰真的输入历史
    app.geo = Geo::of(60, 20);
    app.scr.reset(60, 20);
    let say = |app: &mut App, text: &str| {
        app.on_input(term::Input::Paste(text.into()));
        app.on_input(term::Input::Key(Key::Enter, 0));
    };
    let stuck = crate::base::disk::tests::stall();
    say(&mut app, "第一句，结尾是表情😀");
    say(&mut app, "/new");
    assert!(app.view.sid != first && app.input.is_empty());
    std::fs::write(&data, "占着").unwrap();
    drop(stuck);
    while app.core.busy(first) {
        frame(&mut app, 2, "");
    }
    assert_eq!((app.toast.as_ref().map(|t| &*t.text), app.input.text()), (Some("无法写入会话日志，请检查磁盘空间和目录权限"), ""), "话留在原来的会话里");
    say(&mut app, "/sessions");
    while app.look.is_some() {
        frame(&mut app, 2, "");
    }
    let m = app.menu.as_ref().unwrap();
    assert!(m.kind == Kind::Sessions && m.named("第一句，结尾是表情😀") == Some(0));
    app.on_input(term::Input::Key(Key::Enter, 0));
    assert_eq!((app.view.sid, app.input.text()), (first, "第一句，结尾是表情😀"));
}

#[test]
fn a_window_of_any_size_is_drawn_in_any_order_of_events() {
    let given = std::env::var(own!("TEST_SEED")).ok().map(|s| s.parse::<u64>().unwrap());
    let from = given.unwrap_or(0) as usize;
    let fake = serve(move |_, n| answer(from % 5 + n));
    let dir = fsx::test_dir("app-order");
    let _back = opt::Back;
    let mut met = [0; 5];
    // 有的情形要后台命令正好还在跑，机器忙的时候碰得少：没有碰全就接着跑，至多 120 个种子。
    for first in given.map_or(0..120, |s| s..s + 1) {
        if first >= 30 && given.is_none() && met.iter().all(|&n| n > 0) {
            break;
        }
        let mut seed = first;
        let mut rnd = move |n: usize| {
            seed = seed.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
            (seed >> 33) as usize % n
        };
        assert_eq!(opt::config(&[("tui.max_rows", ["1", "8", "50"][rnd(3)])]), []);
        let mut core = Core::at(dir.join(first.to_string()), fake.url());
        let sid = core.new_session(&dir).unwrap();
        let mut app = App::new(core, Loop::new(), Term::none(), sid, &dir);
        app.input = Input::default(); // 不碰真的输入历史
        app.geo = Geo::of(60, 20);
        app.scr.reset(60, 20);
        let mut did = format!("种子 {first}：");
        for _ in 0..120 {
            let op = rnd(37);
            did += &format!("{op} ");
            let key = |app: &mut App, k: Key, mods: u8| app.on_input(term::Input::Key(k, mods));
            let clear = |app: &mut App| {
                if !app.input.is_empty() {
                    key(app, Key::Char('c'), CTRL);
                }
            };
            let back = |app: &mut App, n| _ = app.put_back(vec![Said { text: "退回的😀\n".repeat(n) + "尾", ..Said::default() }]);
            match op {
                0..2 => app.on_input(term::Input::Paste("字😀x ".repeat(rnd(30)))),
                2..5 => (0..rnd(12)).for_each(|_| {
                    key(&mut app, Key::Enter, SHIFT);
                    key(&mut app, Key::Char('行'), 0);
                }),
                5 => clear(&mut app),
                6..9 => {
                    clear(&mut app);
                    key(&mut app, Key::Char('说'), 0);
                    key(&mut app, Key::Enter, 0);
                }
                9 => (0..2).for_each(|_| key(&mut app, Key::Esc, 0)),
                10 => {
                    clear(&mut app);
                    key(&mut app, Key::Char('/'), 0);
                    key(&mut app, Key::Char(['u', 'r', 'h'][rnd(3)]), 0);
                }
                11 => {
                    clear(&mut app);
                    app.command("sessions");
                    // 在另一个线程里列，列好了才打开。
                    while app.look.is_some() {
                        frame(&mut app, 2, &did);
                    }
                    // 开着的时候话退回来，框可能高得列表没地方画。
                    if rnd(2) == 0 {
                        back(&mut app, rnd(12));
                    }
                }
                12..15 => key(&mut app, [Key::Up, Key::Down, Key::Home, Key::End, Key::Enter][rnd(5)], 0),
                15 => app.on_input(term::Input::Wheel(rnd(9) as i8 - 4)),
                16 => key(&mut app, [Key::PgUp, Key::PgDn][rnd(2)], 0),
                17 => click(&mut app, (rnd(60) as u16, rnd(20) as u16)),
                18 => back(&mut app, rnd(12)),
                19 => key(&mut app, Key::Char(['l', 's', 'v'][rnd(3)]), CTRL),
                20..23 => {
                    frame(&mut app, 2, &did);
                    // 最后收到的请求轮到带后台命令的回答：等它办完，会再来一次请求，不然机器忙的时候命令一直跑不起来。
                    // 被打断的那一次可能到得更晚，占了这个号，等的就不会来，所以只等这么多帧。
                    for _ in 0..100 {
                        if !app.busy() || (from % 5 + fake.requests.lock().unwrap().len()) % 5 != 4 {
                            break;
                        }
                        frame(&mut app, 2, &did);
                    }
                }
                // 右边的用量：打开 `/status`，再按一个键。
                23 => {
                    let at = (app.usage_x, app.foot_y);
                    click(&mut app, at);
                    key(&mut app, [Key::Down, Key::PgDn, Key::Enter, Key::Char('c')][rnd(4)], 0);
                }
                // 状态行正中的按钮：有后台命令在跑就开面板。
                24 | 25 => {
                    let at = (app.jobs_at.x, app.jobs_at.y);
                    click(&mut app, at);
                    // 同上面的列表，框高了面板没地方画。
                    if app.panel.is_some() && rnd(4) > 0 {
                        back(&mut app, 12);
                    }
                }
                // 派出、放开子代理，派它们的随便是谁：几层、几个都有。
                33 | 34 => {
                    let from = [app.view.sid, app.core.enlisted().last().copied().unwrap_or(sid), sid][rnd(3)];
                    let kid = app.core.enlist(from, &"看一看😀".repeat(rnd(5) + 1), rnd(9999) as u64 * 1000, rnd(99_999) as u64);
                    if rnd(4) == 0 {
                        app.core.pauses(kid);
                    }
                    app.dirty = true;
                }
                35 if app.core.leads() => {
                    let all = app.core.enlisted();
                    app.core.vanish(all[rnd(all.len())], &mut app.lp);
                    app.dirty = true;
                }
                // 按下、拖动、松开、移动，先后随便：松开的那一下可能收不到。
                29..33 => (0..rnd(6)).for_each(|_| {
                    // 四次里有一次在最右一列：滚动条。
                    let x = if rnd(4) == 0 { app.geo.w - 1 } else { rnd(60) as u16 };
                    mouse(&mut app, [Act::Press, Act::Drag, Act::Release, Act::Move][rnd(4)], (x, rnd(20) as u16))
                }),
                _ => {
                    // 太矮的不画界面，少来几次。
                    let h = if rnd(4) == 0 { 1 + rnd(20) } else { 10 + rnd(11) } as u16;
                    app.geo = Geo::of(1 + rnd(60) as u16, h);
                    app.scr.reset(app.geo.w, h);
                    app.unbar();
                }
            }
            let (listed, opened) = (app.menu.is_some(), app.panel.is_some());
            frame(&mut app, 0, &did);
            if !app.geo.small() {
                let none = app.body_h == 0;
                let (jobs, wake) = app.core.standing(app.view.sid);
                met[0] += (none && app.busy()) as usize;
                met[1] += (app.body_h == 1) as usize;
                met[2] += (none && jobs > 0 && wake.is_some()) as usize;
                met[3] += (listed && app.menu.is_none()) as usize;
                met[4] += (opened && app.panel.is_none()) as usize;
            }
        }
        // 停下来再走：不留下还在跑的命令。
        app.core.cancel(sid, &mut app.lp);
        // 换过去看着的子代理，和它说过话的也在工作。
        app.core.cancel(app.view.sid, &mut app.lp);
        for _ in 0..1000 {
            if !app.busy() {
                break;
            }
            frame(&mut app, 20, &did);
        }
        assert!(!app.busy(), "停不下来，做过的：{did}");
    }
    println!("碰到的：{met:?}");
    // 换种子跑的一次只有一个种子，不一定每种都碰得到。
    assert!(given.is_some() || met.iter().all(|&n| n > 0), "有一种情形没有碰到：{met:?}");
}

/// 一个界面，里面说完了一轮：两步（跑了两条命令），一句长回答。窗口 60 列、20 行。再说一句的话，模型一直不出声。
fn after_a_turn(name: &str) -> (App, crate::testkit::Fake) {
    after_saying(name, "回答的一行😀\n\n".repeat(20))
}

fn after_saying(name: &str, said: String) -> (App, crate::testkit::Fake) {
    after_running(name, r#"{"description":"第二条","command":"echo 二"}"#, said)
}

/// 头一次叫两件工具，第二件是 `args` 的命令。
fn after_running(name: &str, args: &'static str, said: String) -> (App, crate::testkit::Fake) {
    let fake = serve(move |_, n| {
        let events = match n {
            0 => vec![call(0, "shell", r#"{"description":"头一条","command":"echo 一"}"#), call(1, "shell", args)],
            1 => vec![format!(r#"{{"choices":[{{"delta":{{"content":{said:?}}}}}]}}"#)],
            _ => return Reply { parts: vec![b"HTTP/1.1 200 OK\r\n\r\n".to_vec()], gap_ms: 0, hold: true },
        };
        let body: String = events.iter().map(|e| format!("data: {e}\n\n")).collect();
        let over = r#"data: {"choices":[{"delta":{},"finish_reason":"stop"}]}"#;
        Reply { parts: vec![format!("HTTP/1.1 200 OK\r\n\r\n{body}{over}\n\n").into_bytes()], gap_ms: 0, hold: false }
    });
    let dir = fsx::test_dir(name);
    let mut core = Core::at(dir.join("data"), fake.url());
    let sid = core.new_session(&dir).unwrap();
    let mut app = App::new(core, Loop::new(), Term::none(), sid, &dir);
    app.input = Input::default(); // 不碰真的输入历史
    app.geo = Geo::of(60, 20);
    app.scr.reset(60, 20);
    app.on_input(term::Input::Paste("说一句".into()));
    app.on_input(term::Input::Key(Key::Enter, 0));
    while app.busy() {
        frame(&mut app, 2, "");
    }
    (app, fake)
}

/// 头一次请求的每一个字节：换一个字，所有人的缓存都从头来过。核心的测试用的是另一个名字，这里看的是真的那一个。
#[test]
fn the_first_request_does_not_change_by_a_byte() {
    let (app, fake) = after_saying("app-request", "好".into());
    let mut sent = fake.bodies().remove(0);
    // 每台机器、每一次都不一样的几处。
    for (from, to) in [("machine runs ", ".\\n"), ("time=", " cwd="), ("cwd=", "/>"), ("session id=", "/>")] {
        let at = sent.find(from).unwrap() + from.len();
        let end = at + sent[at..].find(to).unwrap();
        sent.replace_range(at..end, "…");
    }
    let want = concat!(
        r#"{"model":"供应商/模型","messages":[{"role":"user","content":"The local machine runs ….\nYou run in mi "#, env!("CARGO_PKG_VERSION"), r#".\n<env time=… cwd=…/>\n<session id=…/>\n<model provider=\"供应商\" name=\"模型\" effort=\"default\"/>\n"#,
        r#"Need the result of a background command or subagent? End your turn: it arrives as a message and starts your next turn. No sleep, no polling.\n\nBefore doing a job by hand: `\"$MI_AGENT_BIN\" tool list`, then `\"$MI_AGENT_BIN\" tool <name> --help`.\n说一句"}],"tools":["#,
        r#"{"type":"function","function":{"name":"schedule_wakeup","description":"Continue this session after a delay.","parameters":{"type":"object","properties":{"delay_seconds":{"type":"integer","description":"At least 60."},"prompt":{"type":"string","description":"What to continue with."},"reason":{"type":"string","description":"Why this delay, one short sentence."},"stop":{"type":"boolean","description":"Cancel the pending wakeup."}}}}},"#,
        r#"{"type":"function","function":{"name":"shell","description":"Run a shell command. Each call starts in the working directory. Other tools: \"$MI_AGENT_BIN\" tool list. Executables in .mi-agent/tools/ are tools too.","parameters":{"type":"object","properties":{"command":{"type":"string"},"description":{"type":"string","description":"Short title, a few words."},"timeout":{"type":"integer","description":"Milliseconds, up to 600000. Default 120000."},"run_in_background":{"type":"boolean","description":"Run in the background, up to 7200 seconds; reports when it ends."}},"required":["command","description"]}}},"#,
        r#"{"type":"function","function":{"name":"view","description":"View a file.","parameters":{"type":"object","properties":{"path":{"type":"string"},"offset":{"type":"integer","description":"First line to read, from 1."},"limit":{"type":"integer"}},"required":["path"]}}}],"stream":true,"stream_options":{"include_usage":true}}"#,
    );
    assert_eq!(sent, want);
    drop(app);
}

/// 正文里头一行画着这一种（[`Meta::hit`]）的，在屏幕的第几行。
fn line_of(app: &App, hit: u16) -> Option<u16> {
    (0..app.body_h).find(|&y| app.view.at(y).is_some_and(|d| d.2 == hit && d.1 != u16::MAX)).map(|y| y + 1)
}

/// 松开才算点击，要和按下时是同一格；中间拖出去又拖回来的也算。松开没有收到的（在窗口外面松的）不留到下一次。
#[test]
fn a_click_counts_when_the_button_comes_up_where_it_went_down() {
    let (mut app, _fake) = after_a_turn("app-click");
    app.on_input(term::Input::Wheel(-20));
    frame(&mut app, 0, "");
    let head = (6, line_of(&app, 1).unwrap());
    let open = |app: &mut App| {
        frame(app, 0, "");
        line_of(app, 2).is_some()
    };
    mouse(&mut app, Act::Press, head);
    assert!(!open(&mut app), "按下就展开了");
    mouse(&mut app, Act::Release, head);
    assert!(open(&mut app), "松开没有展开");
    // 拖到别处松开的不算，拖回来的算。
    mouse(&mut app, Act::Press, head);
    mouse(&mut app, Act::Drag, (9, head.1));
    mouse(&mut app, Act::Release, (9, head.1));
    assert!(open(&mut app));
    mouse(&mut app, Act::Press, head);
    mouse(&mut app, Act::Drag, (9, head.1 + 1));
    mouse(&mut app, Act::Drag, head);
    mouse(&mut app, Act::Release, head);
    assert!(!open(&mut app));
    // 中间没有拖动的事件、直接在别处松开：不算点击，也没有选中什么。
    clipped();
    mouse(&mut app, Act::Press, head);
    mouse(&mut app, Act::Release, (9, head.1));
    assert!(!open(&mut app) && clipped().is_none());
    // 单独来一个松开、按下以后没有按着键就动了，都不算。
    mouse(&mut app, Act::Release, head);
    assert!(!open(&mut app));
    mouse(&mut app, Act::Press, head);
    rest(&mut app, head);
    mouse(&mut app, Act::Release, head);
    assert!(!open(&mut app));
}

/// 按下以后画面挪了：松开时点的仍是按下时那里的东西；它已经不在屏上了的不算。
#[test]
fn a_click_lands_on_what_was_there_when_the_button_went_down() {
    let _back = opt::Back;
    opt::WHEEL_ROWS.set(1);
    let (mut app, _fake) = after_a_turn("app-click-moved");
    app.on_input(term::Input::Wheel(-100));
    frame(&mut app, 0, "");
    let head = (6, line_of(&app, 1).unwrap());
    mouse(&mut app, Act::Press, head);
    app.on_input(term::Input::Wheel(1));
    frame(&mut app, 0, "");
    assert_ne!(line_of(&app, 1), Some(head.1), "画面没有挪");
    mouse(&mut app, Act::Release, head);
    frame(&mut app, 0, "");
    assert!(line_of(&app, 2).is_some(), "没有点中按下时的那一行");
    app.on_input(term::Input::Wheel(-100));
    frame(&mut app, 0, "");
    let head = (6, line_of(&app, 1).unwrap());
    mouse(&mut app, Act::Press, head);
    app.on_input(term::Input::Wheel(100));
    frame(&mut app, 0, "");
    assert!(line_of(&app, 1).is_none());
    mouse(&mut app, Act::Release, head);
    app.on_input(term::Input::Wheel(-100));
    frame(&mut app, 0, "");
    assert!(line_of(&app, 2).is_some(), "滚出屏幕的也点中了");
}

/// 鼠标停在能点的东西上：它次要的字亮起来，指针换成手形；底下换了东西才画，在没有东西的地方移动一帧都不画。
#[test]
fn moving_the_mouse_draws_only_when_something_else_is_under_it() {
    let _shown = opt::previews();
    let (mut app, _fake) = after_a_turn("app-hover");
    app.on_input(term::Input::Wheel(-20));
    frame(&mut app, 0, "");
    let head = line_of(&app, 1).unwrap();
    click(&mut app, (6, head));
    frame(&mut app, 0, "");
    let (one, two) = (line_of(&app, 2).unwrap(), line_of(&app, 3).unwrap());
    let blank = one - 1; // 连接线那一行，字右边的空白点了是收起整段
    // 一步的标题和预览是一块：在里面挪不用再画。
    for (at, over, draws) in [((6, one), Some(2), true), ((8, one), Some(2), false), ((8, one + 1), Some(2), false), ((8, two), Some(3), true), ((50, blank), Some(1), true), ((51, blank), Some(1), false), ((3, 0), None, true)] {
        rest(&mut app, at);
        assert_eq!((app.dirty, app.view.over.map(|o| o.1), app.term.hand()), (draws, over, over.is_some()), "{at:?}");
        let was = app.scr.frames;
        frame(&mut app, 0, "");
        assert_eq!(app.scr.frames > was, draws, "{at:?}");
    }
    // 回答的字、空的地方、输入框里：什么都不亮，不画。最右一列是滚动条。
    let said = (one..app.body_h).find(|&y| app.view.at(y - 1).is_some_and(|d| d.2 == 0 && d.1 != u16::MAX && d.0 == app.view.at(app.body_h - 1).unwrap().0)).unwrap();
    for x in 0..59 {
        for y in [said, 0, app.input_y + 1, app.geo.h - 1] {
            rest(&mut app, (x, y));
        }
    }
    assert!(!app.dirty && app.view.over.is_none() && !app.term.hand());
    // 「跳转到底部」、状态行上的用量也亮起来；在里面挪不用再画，移开就灭了。
    app.view.usage = footer::Usage { input: 5000, output: 200, ..Default::default() };
    app.dirty = true;
    frame(&mut app, 0, "");
    let bottom = (30, app.input_y - 1);
    let foot = (app.usage_x, app.foot_y);
    for (at, on, draws) in [(bottom, Spot::Bottom, true), ((31, bottom.1), Spot::Bottom, false), (foot, Spot::Usage, true), ((foot.0 + 1, foot.1), Spot::Usage, false), ((3, 0), Spot::None, true), (bottom, Spot::Bottom, true)] {
        rest(&mut app, at);
        assert_eq!((app.dirty, app.term.hand()), (draws, on != Spot::None), "{at:?}");
        assert_eq!(h(&app).lit, on, "{at:?}");
        frame(&mut app, 0, "");
    }
    click(&mut app, bottom);
    frame(&mut app, 0, "");
    assert!(app.view.following() && !app.term.hand());
}

/// 滚动条平时藏着，停在正文最右一列才露出来；按在滑块外面的跳过去，拖着走，认像素的终端拖半格也动；松开还停在那里。
#[test]
fn the_bar_on_the_right_edge_scrolls_by_the_pixel() {
    let (mut app, _fake) = after_a_turn("app-bar");
    let x = app.geo.w - 1;
    let edge = |app: &App| app.view.bar.is_some();
    // 长回答停在开头：先到最新的那里。
    app.on_input(term::Input::Key(Key::End, CTRL));
    frame(&mut app, 0, "");
    // 划过去的不算，停下来才认；在这一列里挪不用再画，移开就藏起来。
    mouse(&mut app, Act::Move, (x, 3));
    assert!(!edge(&app));
    rest(&mut app, (x, 3));
    assert!(edge(&app) && app.dirty);
    frame(&mut app, 0, "");
    assert!(edge(&app) && app.term.hand());
    mouse(&mut app, Act::Move, (x, 4));
    assert!(edge(&app) && !app.dirty);
    mouse(&mut app, Act::Move, (x - 1, 4));
    assert!(!edge(&app) && app.dirty && !app.term.hand());
    frame(&mut app, 0, "");
    // 按在滑块的上面：跳到靠前的地方。
    let at = |app: &App| app.view.at(app.body_h - 1).unwrap();
    let low = at(&app);
    mouse(&mut app, Act::Press, (x, 5));
    frame(&mut app, 0, "");
    assert!(app.view.held() && at(&app) < low && !app.view.following());
    // 这个终端一格 10×20 像素，拖着的时候照像素报。
    app.term.1.cell = (10, 20);
    let was = at(&app);
    mouse(&mut app, Act::Drag, (x * 10 + 5, 5 * 20 + 19));
    frame(&mut app, 0, "");
    let half = at(&app);
    assert!(half > was, "拖不到半格也动了：{was:?} → {half:?}");
    // 拖出了那一列也接着拖，底下的东西不亮，也不选字。
    mouse(&mut app, Act::Drag, (55, 8 * 20));
    frame(&mut app, 0, "");
    assert!(at(&app) > half && app.view.held() && app.view.over.is_none() && app.view.sel.is_none());
    assert_eq!(app.at, (5, 8), "像素换回了格子");
    mouse(&mut app, Act::Release, (55, 8 * 20));
    assert!(!app.view.held() && app.term.1.cell == (0, 0) && !edge(&app));
    let kept = at(&app);
    frame(&mut app, 0, "");
    assert_eq!(at(&app), kept);
    // 在那一列上松开的，滑块留在原处，在那一列里再动也是；移开了再回来才重算。
    let kept = |app: &App| app.view.bar.as_ref().is_some_and(|b| b.kept());
    mouse(&mut app, Act::Press, (x, 6));
    frame(&mut app, 0, "");
    mouse(&mut app, Act::Release, (x, 6));
    frame(&mut app, 0, "");
    assert!(kept(&app) && !app.view.held());
    mouse(&mut app, Act::Move, (x, 7));
    frame(&mut app, 0, "");
    assert!(kept(&app));
    for to in [(x - 1, 7), (x, 7)] {
        mouse(&mut app, Act::Move, to);
    }
    frame(&mut app, 0, "");
    assert!(edge(&app) && !kept(&app));
    // 拖到最下面就跟着最新的。
    mouse(&mut app, Act::Press, (x, 6));
    let low_edge = app.geo.h - 1;
    mouse(&mut app, Act::Drag, (x, low_edge));
    frame(&mut app, 0, "");
    assert!(app.view.following() && at(&app) == low);
    // 松开的那一下没有收到：再动的时候没有按着键，就不拖了。
    mouse(&mut app, Act::Move, (x, 3));
    assert!(edge(&app) && !app.view.held());
    frame(&mut app, 0, "");
    // 在正文里按着选字、松开的那一下没有收到，就按到了这里：停住的画面放开。
    mouse(&mut app, Act::Press, (8, 3));
    mouse(&mut app, Act::Drag, (20, 6));
    assert!(app.view.still);
    // 按的是滑块自己，没有滚。按着的时候换了会话，不再照像素认。
    let thumb = app.body_h;
    mouse(&mut app, Act::Press, (x, thumb));
    assert!(app.view.held() && !app.view.still);
    app.term.1.cell = (10, 20);
    app.command("new");
    frame(&mut app, 0, "");
    assert!(app.term.1.cell == (0, 0) && !edge(&app) && !app.term.hand());
    // 从别处按着拖过来、在这里松开的，是选字。
    mouse(&mut app, Act::Press, (4, 3));
    mouse(&mut app, Act::Drag, (x, 3));
    mouse(&mut app, Act::Release, (x, 3));
    assert!(!edge(&app) && h(&app).press.is_none());
}

/// 只是从窗口上划过去的，路过链接、路径、点得开的一行都不认，一帧都不画；停在平常的字上也不认。真停在能点的上面才认，以后就不用再停。
#[test]
fn a_mouse_passing_over_the_window_leaves_no_trace() {
    let (mut app, _fake) = after_saying("app-pass", "[一😀](https://a.example/一)，平常的一句话。\n\n最后一行😀".into());
    let left = app.geo.box_x + app.geo.indent + 2;
    let one = (1..=app.body_h).find(|&y| app.view.at(y - 1).is_some_and(|d| (d.0, d.1) == (2, 0))).unwrap();
    let was = app.scr.frames;
    for (x, on) in [(left + 12, false), (left, true)] {
        for y in (0..app.geo.h).chain([one]) {
            for x in (0..app.geo.w).chain([x]) {
                mouse(&mut app, Act::Move, (x, y));
            }
        }
        assert!(app.hand.is_none() && !app.view.hand && !app.dirty && app.lp.armed(T_REST));
        // 等它自己到点。
        let mut got = Vec::new();
        while !got.iter().any(|e: &Event| e.token == T_REST) {
            app.lp.wait(&mut got);
        }
        app.rest();
        assert_eq!(app.scr.frames, was);
        assert_eq!((app.hand.is_some(), &*h(&app).under), (on, if on { "https://a.example/一" } else { "" }), "停在 {x}");
    }
    frame(&mut app, 0, "");
    mouse(&mut app, Act::Move, (left + 12, one));
    assert!(h(&app).under.is_empty() && !app.lp.armed(T_REST), "认过以后还要停下来才认");
}

/// 停下来那一刻的粗看不漏掉一样能点的：每一格都和细认的比（折行空出来的右边没有字，不是下一行的那个路径）。粗看多认的只有正文里带着点、斜杠又不是路径的几个词。
#[test]
fn a_glance_misses_nothing_that_can_be_clicked() {
    let said = "# 标题一 docs/甲.md\n\n一段很长的话，说到 src/head/tui/这是一个很长很长的目录/结尾是中文😀的一个文件.rs，还有[很长很长很长很长很长很长很长很长的标题 `代码`](https://a.example/x)和 https://b.example/y。\n\n\
                斜杠在头一行的 a/这个文件夹的名字特别特别长长到一行放不下要折成两行甚至三行才写得完结尾是中文，\
                在末一行的 这个文件夹的名字也特别特别长长到一行放不下要折成两行甚至三行才写得完结尾是中文/b。\n\n\
                - 列表里的 Cargo.toml\n- 平常的一项 1.2，又一项\n- 句末的点 end.\n\n> 引用 `a.sh` 和 ./b，还有 每一行开头都有竖线的文件夹的名字也特别特别长长到一行放不下要折成两三行/c\n\n| 甲 | 乙 |\n|---|---|\n| c/d.md | 平常 |\n\n```\nlet x = \"e/f.rs\"; // 注释\n```\n\n没有空格的一长段话折成了几行每一行都是从字的中间断开的所以要接着看它前后的几行直到找到一个断开的地方为止😀\n\n最后一行😀";
    let (mut app, _fake) = after_saying("app-glance", said.into());
    let left = app.geo.box_x + app.geo.indent + 2;
    // 从头滚到尾两遍：没有认过的时候粗看，认过以后细认。
    let mut seen = [Vec::new(), Vec::new()];
    for aimed in [false, true] {
        app.on_input(term::Input::Wheel(-100));
        for _ in 0..12 {
            frame(&mut app, 0, "");
            if aimed && !app.view.hand {
                app.view.aim(&app.core, &app.geo);
                frame(&mut app, 0, "");
            }
            assert_eq!(app.view.hand, aimed);
            for (x, y) in (1..=app.body_h).flat_map(|y| (0..app.geo.w).map(move |x| (x, y))) {
                let (c, near) = (app.col(x), app.view.maybe(y - 1, app.col(x)));
                let word = app.view.word(y - 1, c, &|_, _, _| None);
                let on = app.view.target(y - 1, app.cell((x, y))).is_some() || x >= left && (!app.view.link(y - 1, c).is_empty() || word.is_some());
                seen[aimed as usize].push((app.view.at(y - 1), (x, y), c, near, on, word));
            }
            app.on_input(term::Input::Wheel(1));
        }
    }
    let [glance, real] = seen;
    let (mut hits, mut more) = (0, std::collections::BTreeSet::new());
    for (g, r) in glance.iter().zip(&real) {
        assert_eq!((g.0, g.1), (r.0, r.1), "认过以后画面挪了");
        assert!(g.3 || !r.4, "漏了 {:?}：{:?}", r.1, r.5);
        hits += r.4 as usize;
        // 最底下一行折下去的路径，后半截不在手里，细认认不出：不算粗看多认。
        // 点得开的一行里字右边的空白也不算：那一行不用细看就知道。
        if g.3 && !r.4 && r.1.0 >= left && r.1.1 < app.body_h && r.0.is_none_or(|d| d.2 == 0) {
            more.insert((r.0, r.2));
        }
    }
    assert!(hits > 300 && real.last().unwrap().0.is_some_and(|l| l.0 > 2), "只有 {hits} 格能点，没有滚到最后");
    // 「平常的一项 1.2，又一项」里的那三格，和代码里的注释记号 `//`。
    assert_eq!(more.len(), 5, "{more:?}");
}

/// 鼠标停在链接的字上才算，它左边的留白不算；按着的时候正文滚走了，还是按下的那一个；拖起来了就是在选字。不打开的只显示地址。
#[test]
fn a_link_is_the_one_under_the_mouse_when_the_button_went_down() {
    let (mut app, _fake) = after_saying("app-link", "[一😀](https://a.example/一)\n\n[二](HTTP://b.example)\n\n[三](mailto:me@c.example)\n\n最后一行😀".into());
    let left = app.geo.box_x + app.geo.indent + 2;
    // 按过鼠标才记下地址。
    click(&mut app, (0, 0));
    frame(&mut app, 0, "");
    let plain = app.line.text.clone();
    let row = |app: &App, to: &str| (1..=app.body_h).find(|&y| app.view.link(y - 1, 0) == to).unwrap();
    let (one, two, three) = (row(&app, "https://a.example/一"), row(&app, "HTTP://b.example"), row(&app, "mailto:me@c.example"));
    for ((x, y), to, hand) in [
        ((left - 1, one), "", false),
        ((left, one), "https://a.example/一", true),
        ((left + 3, one), "https://a.example/一", true),
        ((left + 4, one), "", false),
        ((left, two), "HTTP://b.example", true),
        ((left, three), "mailto:me@c.example", false),
    ] {
        rest(&mut app, (x, y));
        frame(&mut app, 0, "");
        assert_eq!((&*h(&app).under, app.term.hand()), (to, hand), "({x}, {y})");
        assert!(app.line.text.trim_start().starts_with(to) && app.line.text.contains("example") != to.is_empty(), "状态行：{}", app.line.text);
        assert_eq!(app.line.text == plain, to.is_empty(), "没有停在链接上，状态行却变了");
        assert!(!web(to) || h(&app).look.is_none(), "拿网址去问文件在不在了");
    }
    assert!(!plain.trim().is_empty());
    mouse(&mut app, Act::Press, (left, one));
    app.view.scroll(&app.core, -1);
    frame(&mut app, 0, "");
    assert_eq!(app.view.link(one - 1, 0), "", "没有滚");
    assert_eq!((&*h(&app).under, app.term.hand()), ("https://a.example/一", true));
    mouse(&mut app, Act::Drag, (left + 2, one + 1));
    frame(&mut app, 0, "");
    assert_eq!((&*h(&app).under, app.term.hand()), ("", false));
}

/// 换到别的会话，鼠标没有动：底下的不再是链接，指针换回来，状态行也是；换回去又是了，不用先动一下鼠标。
#[test]
fn the_mouse_stays_where_it_is_when_the_session_changes() {
    let (mut app, _fake) = after_saying("app-mouse-turn", "[一😀](https://a.example/一)\n\n最后一行😀".into());
    let left = app.geo.box_x + app.geo.indent + 2;
    let one = (1..=app.body_h).find(|&y| app.view.at(y - 1).is_some_and(|d| (d.0, d.1) == (2, 0))).unwrap();
    let (old, new) = (app.view.sid, app.core.new_session(&fsx::test_dir("app-mouse-turn-2")).unwrap());
    // 按着的时候换过去：松开不算点击。
    mouse(&mut app, Act::Press, (left, one));
    frame(&mut app, 0, "");
    for (sid, to) in [(new, ""), (old, "https://a.example/一")] {
        app.next = Some(View::new(sid));
        app.turn();
        assert!(app.view.sid == sid);
        frame(&mut app, 0, "");
        assert_eq!((&*h(&app).under, app.term.hand(), app.at), (to, !to.is_empty(), (left, one)));
        assert!(h(&app).press.is_none() && app.line.text.contains("example") != to.is_empty(), "状态行：{}", app.line.text);
    }
}

/// 头一次动鼠标就是按下一个链接（不报告移动的终端，或者移过来马上就按）：松开就打开它，不用先画一帧，也不用先停一下。
#[test]
fn the_very_first_click_can_open_a_link() {
    let (mut app, _fake) = after_saying("app-first", "[一😀](https://a.example/一)\n\n最后一行😀".into());
    let left = app.geo.box_x + app.geo.indent + 2;
    let one = (1..=app.body_h).find(|&y| app.view.at(y - 1).is_some_and(|d| (d.0, d.1) == (2, 0))).unwrap();
    mouse(&mut app, Act::Move, (left, one));
    assert!(!app.view.hand);
    mouse(&mut app, Act::Press, (left, one));
    assert!(h(&app).opens && h(&app).said == "https://a.example/一");
    // 移过来的那一下到点了，键还按着。
    app.rest();
    assert!(h(&app).press.is_some());
    frame(&mut app, 0, "");
    assert_eq!((&*h(&app).under, app.term.hand()), ("https://a.example/一", true));
}

/// 鼠标不动、正文滚了：亮着的跟着底下的东西换。
#[test]
fn what_is_lit_follows_the_text_scrolling_under_a_still_mouse() {
    let (mut app, _fake) = after_a_turn("app-hover-scroll");
    app.on_input(term::Input::Wheel(-20));
    frame(&mut app, 0, "");
    let head = line_of(&app, 1).unwrap();
    rest(&mut app, (6, head));
    frame(&mut app, 0, "");
    assert_eq!(app.view.over.map(|o| o.1), Some(1));
    app.on_input(term::Input::Wheel(1));
    frame(&mut app, 0, "");
    assert_eq!((app.view.over, app.term.hand()), (None, false));
    app.on_input(term::Input::Wheel(-1));
    frame(&mut app, 0, "");
    assert_eq!((app.view.over.map(|o| o.1), app.term.hand()), (Some(1), true));
}

/// 终端收到的剪贴板内容（OSC 52）；没有写过的是空的。看过就清掉。
fn clipped() -> Option<String> {
    let got = String::from_utf8(term::CLIP.take()).unwrap();
    let raw = (!got.is_empty()).then(|| got.strip_prefix("\x1b]52;c;").unwrap().strip_suffix('\x07').unwrap().to_owned())?;
    let val = |c: u8| b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/".iter().position(|&t| t == c).unwrap() as u32;
    let mut out = Vec::new();
    for c in raw.as_bytes().chunks(4) {
        let n = c.iter().filter(|&&b| b != b'=').count();
        let v = c[..n].iter().fold(0, |v, &b| v << 6 | val(b)) << (6 * (4 - n));
        out.extend_from_slice(&v.to_be_bytes()[1..n]);
    }
    Some(String::from_utf8(out).unwrap())
}

fn toast(app: &App) -> &str {
    app.toast.as_ref().map_or("", |t| &t.text)
}

/// 整行放进输入框，不管弹出来的列表，按 Enter；像路径的等认完。
fn enter(app: &mut App, line: &str) {
    app.toast = None;
    app.on_input(term::Input::Paste(line.into()));
    app.menu = None;
    app.on_input(term::Input::Key(Key::Enter, 0));
    while app.clip.is_some() {
        frame(app, 1, "");
    }
}

/// 鼠标停在点得动的东西上，窗口缩到画不下、又正好换了会话：指针换回平常的样子。
#[test]
fn the_pointer_is_plain_where_the_window_is_too_small() {
    let (mut app, _fake) = after_a_turn("app-hand-small");
    app.view.usage = footer::Usage { used: 5000, ..Default::default() };
    app.dirty = true;
    app.draw();
    let at = (app.usage_x, app.foot_y);
    mouse(&mut app, Act::Move, at);
    app.rest();
    assert!(app.term.hand());
    (app.geo, app.view, app.dirty) = (Geo::of(20, 4), View::new(app.view.sid), true);
    app.scr.reset(20, 4);
    app.draw();
    assert!(!app.term.hand());
}

/// 窗口太小、什么都看不见的时候，鼠标点、拖、按到一半才缩小，都不动看不见的东西。
#[test]
fn the_mouse_does_nothing_where_the_window_is_too_small() {
    let (mut app, _fake) = after_a_turn("app-mouse-small");
    for kind in [Kind::Help, Kind::Status] {
        for (w, h) in [(15, 24), (19, 60), (1, 1), (60, 9)] {
            app.size(60, 24);
            app.open_sheet(kind);
            app.draw();
            mouse(&mut app, Act::Press, (6, 12));
            app.size(w, h);
            app.draw();
            for y in 0..h {
                mouse(&mut app, Act::Release, (w - 1, y));
                mouse(&mut app, Act::Press, (3.min(w - 1), y));
                mouse(&mut app, Act::Drag, (w - 1, (y + 3).min(h - 1)));
                app.draw();
            }
            mouse(&mut app, Act::Release, (w - 1, h - 1));
            assert!(app.menu.as_ref().is_some_and(|m| m.kind == kind) && app.toast.is_none(), "{w}×{h}");
        }
    }
    // 正在正文里拖选的时候变小、松开：停住的正文接着跟新的内容。
    app.menu = None;
    app.size(60, 24);
    app.view.bottom();
    app.draw();
    mouse(&mut app, Act::Press, (8, 5));
    mouse(&mut app, Act::Drag, (20, 7));
    assert!(app.view.still, "拖着的时候正文停住");
    app.size(60, 9);
    app.draw();
    mouse(&mut app, Act::Release, (20, 7));
    assert!(!app.view.still);
}

/// `/export` 没写成的不留半份；正在写的时候不另写一份；要退出的时候等它写完。开着面板、没有在跑的命令时不醒。
#[test]
fn an_export_is_whole_or_not_there() {
    let (mut app, _fake) = after_a_turn("app-export");
    let dir = app.cwd.clone();
    let made = || std::fs::read_dir(&dir).unwrap().filter(|e| e.as_ref().unwrap().file_name().to_str().unwrap().ends_with(".md")).count();
    let slow = export::Exporting::default();
    app.exporting = Some(slow.clone());
    enter(&mut app, "/export");
    assert_eq!((toast(&app), made()), (tx::EXPORTING.get(), 0));
    let late = std::thread::spawn(move || {
        std::thread::sleep(std::time::Duration::from_millis(60));
        *slow.lock().unwrap() = Some(Err(String::new()));
    });
    app.finish_export();
    assert!(app.exporting.as_ref().unwrap().lock().unwrap().is_some());
    late.join().unwrap();
    // 日志在外面被截短了：读到一半读不回来。
    app.exporting = None;
    let log = dir.join("data/sessions").join(app.core.id(app.view.sid)).join("log.jsonl");
    let len = std::fs::metadata(&log).unwrap().len();
    std::fs::File::options().write(true).open(&log).unwrap().set_len(len / 2).unwrap();
    enter(&mut app, "/export");
    app.finish_export();
    app.exported();
    assert!(toast(&app).contains(&words::told("cannot read the session log")) && made() == 0, "{}、{}", toast(&app), made());
    app.lp.timer_del(T_TICK);
    app.panel = Some(Panel::of(app.view.sid));
    app.tick();
    assert!(!app.lp.armed(T_TICK));
}

/// `/edit`：原话放进输入框，正文、日志都不动，上边框左边写着；按 Enter 才撤掉那一轮，发改过的。Esc、Ctrl+C 取消，字删光了的也能取消，什么都
/// 没变，改过的字按 ↑ 找得回；打错了命令接着编辑，办了别的命令就不编辑了；全是空白的发不出去，也不撤。
#[test]
fn a_message_being_edited_is_only_replaced_when_sent() {
    let (mut app, _fake) = after_a_turn("app-edit");
    enter(&mut app, "原话，结尾是中文😀");
    // 假模型不回答：打断它。日志现在是什么。
    let ends = |app: &mut App| {
        app.interrupt();
        while app.busy() {
            frame(app, 2, "");
        }
        frame(app, 0, "");
        crate::base::disk::wait();
        std::fs::read_to_string(app.cwd.join("data/sessions").join(app.core.id(app.view.sid)).join("log.jsonl")).unwrap()
    };
    let log = ends(&mut app);
    let key = |app: &mut App, k, mods| app.on_input(term::Input::Key(k, mods));
    for (k, mods, wiped) in [(Key::Esc, 0, false), (Key::Char('c'), CTRL, false), (Key::Esc, 0, true), (Key::Char('c'), CTRL, true)] {
        enter(&mut app, "/edit");
        assert_eq!((app.input.text(), toast(&app)), ("原话，结尾是中文😀", ""));
        assert!(app.input.editing.is_some() && ends(&mut app) == log);
        app.on_input(term::Input::Paste("加的".into()));
        while wiped && !app.input.is_empty() {
            key(&mut app, Key::Back, 0);
        }
        key(&mut app, k, mods);
        assert!(app.input.is_empty() && app.input.editing.is_none() && !app.quit);
        if !wiped {
            key(&mut app, Key::Up, 0);
            assert_eq!((app.input.text(), app.input.editing), ("原话，结尾是中文😀加的", None));
            app.input.clear();
        }
        assert_eq!(ends(&mut app), log);
    }
    // 接着的几样都还在编辑里。
    enter(&mut app, "/edit");
    app.input.replace("");
    enter(&mut app, " \n ");
    assert!(app.input.editing.is_some() && !app.busy() && ends(&mut app) == log, "全是空白的");
    app.input.replace("");
    enter(&mut app, "/nope");
    assert!(toast(&app) == tx::UNKNOWN_COMMAND.get() && app.input.editing.is_some());
    enter(&mut app, "/copy");
    assert!(app.input.editing.is_none());
    clipped();
    enter(&mut app, "/edit");
    app.input.replace("");
    enter(&mut app, "改过的，结尾是中文😀");
    assert!(app.busy() && app.input.editing.is_none());
    let now = ends(&mut app);
    let rest = now.strip_prefix(&log).unwrap();
    assert!(rest.starts_with(r#"{"k":"withdraw""#) && rest.matches("改过的").count() == 1, "{rest}");
    enter(&mut app, "/edit");
    assert_eq!(app.input.text(), "改过的，结尾是中文😀");
    app.input.clear();
    assert!(app.input.editing.is_none());
    // 改成 `/loop`：开不成的说为什么，接着改；`off` 和别的命令照办，不撤；开得成的才换掉原来的。
    let log = ends(&mut app);
    enter(&mut app, "/edit");
    let at = app.input.editing;
    for line in ["/loop 5m", "/loop 1h "] {
        app.input.replace("");
        enter(&mut app, line);
        assert!(!toast(&app).is_empty() && app.input.text() == line && app.input.editing == at && at.is_some(), "{line}：{}", toast(&app));
        assert_eq!(ends(&mut app), log, "{line}");
    }
    for line in ["/loop off", "/loop STOP", "/effort 没有这一档"] {
        app.input.replace("");
        enter(&mut app, line);
        app.menu = None;
        assert!(app.input.editing.is_none() && app.input.is_empty() && !app.busy(), "{line}");
        assert_eq!(ends(&mut app), log, "{line}");
        enter(&mut app, "/edit");
        assert_eq!(app.input.editing, at, "{line}");
    }
    app.input.replace("");
    enter(&mut app, "/loop 1h 改成循环😀");
    assert!(app.busy() && app.input.editing.is_none());
    let now = ends(&mut app);
    let rest = now.strip_prefix(&log).unwrap();
    assert!(rest.starts_with(r#"{"k":"withdraw""#) && rest.matches("改成循环").count() >= 1, "{rest}");
    enter(&mut app, "/loop off");
    // 回答进行中的不撤，字留着；头一下 Esc 是取消编辑，不是中断。
    enter(&mut app, "/edit");
    let at = app.input.editing;
    app.send(crate::core::acp::Said { text: "别处来的一句".into(), ..Default::default() });
    key(&mut app, Key::Enter, 0);
    assert!(app.busy() && toast(&app) == tx::TURN_RUNNING.get() && app.input.editing == at && !app.input.is_empty(), "字留着");
    key(&mut app, Key::Esc, 0);
    assert!(app.busy() && app.input.editing.is_none() && app.input.is_empty());
    enter(&mut app, "/edit");
    assert_eq!((toast(&app), app.input.editing), (tx::TURN_RUNNING.get(), None));
    ends(&mut app);
    let (mut empty, _fake) = after_a_turn("app-edit-none");
    enter(&mut empty, "/new");
    enter(&mut empty, "/edit");
    assert_eq!((toast(&empty), empty.input.is_empty()), (tx::NO_EDIT.get(), true));
}

/// `/clear`：清屏，「上下文已清空」在新的一屏里；上下文是空的、回答进行中的说一声。撤回一次说撤回的是清空，前面的又在屏上。
#[test]
fn clearing_the_context_is_said_once_and_can_be_undone() {
    let (mut app, _fake) = after_a_turn("app-clear");
    let users = |app: &App| app.core.log(app.view.sid).entries().iter().filter(|e| e.kind == log::USER).count();
    let rows = |app: &App| (0..app.body_h).map(|y| app.view.at(y)).collect::<Vec<_>>();
    // 刚说完的停在回答的开头，撤回以后停在最新的内容。
    app.view.bottom();
    frame(&mut app, 0, "");
    let before = rows(&app);
    for name in ["/clear", "/reset"] {
        enter(&mut app, name);
        frame(&mut app, 0, "");
        assert_eq!((toast(&app), app.view.folded()), ("", true));
        assert!(app.view.at(0).is_none_or(|d| d.0 > 0), "没有清屏");
        enter(&mut app, "/clear");
        assert_eq!((toast(&app), app.view.folded()), (&*words::told(NO_CONTEXT), true));
        for (cmd, said) in [("/redo", tx::NO_REDO), ("/edit", tx::NO_EDIT), ("/compact", tx::NO_COMPACT)] {
            enter(&mut app, cmd);
            assert!(toast(&app) == said.get() && !app.busy() && app.input.is_empty(), "{cmd}：{}", toast(&app));
        }
        enter(&mut app, "/undo");
        frame(&mut app, 0, "");
        assert!(toast(&app) == tx::UNCLEARED.get() && app.input.is_empty() && users(&app) == 1 && !app.view.folded());
        assert_eq!(rows(&app), before, "撤回以后和清空以前最新的一屏不一样");
    }
    enter(&mut app, "说一句😀");
    enter(&mut app, "/clear");
    assert!(app.busy() && toast(&app) == tx::TURN_RUNNING.get() && !app.view.folded());
    app.interrupt();
    while app.busy() {
        frame(&mut app, 2, "");
    }
    let (mut empty, _fake) = after_a_turn("app-clear-none");
    enter(&mut empty, "/new");
    enter(&mut empty, "/clear");
    assert_eq!((toast(&empty), empty.view.is_home()), (&*words::told(NO_CONTEXT), true));
}

/// 撤回没有写进日志的说一声，撤掉的照旧回到输入框里；写进去了的不说。
#[test]
fn an_undo_that_cannot_be_saved_is_told() {
    for bad in [true, false] {
        let (mut app, _fake) = after_a_turn(&format!("app-undo-lost-{bad}"));
        let path = app.cwd.join("data/sessions").join(app.core.id(app.view.sid)).join("log.jsonl");
        crate::base::disk::wait();
        crate::base::disk::tests::only_read(&app.core.log(app.view.sid).out(), &path, bad);
        settled(&mut app, "/undo");
        assert_eq!((toast(&app) == tx::UNDO_LOST.get(), app.input.text()), (bad, "说一句"), "{}", toast(&app));
        app.toast = None;
        app.on_core(Event { token: ev::LANDED });
        assert_eq!(toast(&app), "", "只说一次");
    }
}

/// 按 `Ctrl+L` 清的屏：以后说的一句撤回了、拿回来改了再说，清屏以前的内容都不回来；往上翻还看得到。
#[test]
fn what_ctrl_l_cleared_does_not_come_back_with_undo_or_edit() {
    let (mut app, _fake) = after_a_turn("app-clear-undo");
    let screen = |app: &mut App| {
        frame(app, 0, "");
        app.view.rows(&app.core, 60, app.body_h).join("\n").trim().to_owned()
    };
    let rest = |app: &mut App| {
        app.interrupt();
        while app.busy() {
            frame(app, 2, "");
        }
    };
    app.on_input(term::Input::Key(Key::Char('l'), CTRL));
    assert_eq!(screen(&mut app), "");
    enter(&mut app, "清屏以后说的😀");
    rest(&mut app);
    assert!(screen(&mut app).starts_with("┃\n┃ 清屏以后说的😀\n┃"), "{}", screen(&mut app));
    enter(&mut app, "/undo");
    assert_eq!((app.input.text().to_owned(), &*screen(&mut app)), ("清屏以后说的😀".into(), ""), "撤回以后清掉的内容又回来了");
    app.input.clear();
    enter(&mut app, "清屏以后又说的😀");
    rest(&mut app);
    enter(&mut app, "/edit");
    assert!(screen(&mut app).starts_with("┃\n┃ 清屏以后又说的😀\n┃") && app.input.editing.is_some());
    enter(&mut app, "，改过");
    let said = screen(&mut app);
    assert!(app.busy() && said.starts_with("┃\n┃ 清屏以后又说的😀，改过\n┃") && !said.contains("回答的一行"), "{said}");
    rest(&mut app);
    app.view.scroll(&app.core, -8);
    assert!(screen(&mut app).contains("回答的一行"));
}

/// `/` 开头的一行，像命令的才是命令。路径、`/你吃了吗`、不带参数的命令后面多写了字的，都照平常的话发出去，一个字都不丢。
#[test]
fn a_line_that_only_looks_like_a_command_is_said() {
    let (mut app, _fake) = after_a_turn("app-talk");
    let long = "/help 贴的\n".repeat(12) + "结尾是中文😀";
    let mut said = String::new();
    for line in ["/usr/bin 里有什么😀", "/你吃了吗", "/help 是做什么的", "/copy\n上面这一句，结尾是中文", "/nope 这样的命令呢", "/ help", "/1", "/a:b", "/help，然后呢", "/usr/bin/", "/config。", &long] {
        enter(&mut app, line);
        assert!(app.busy() && app.input.is_empty() && toast(&app).is_empty() && app.menu.is_none(), "{line:?} 没有发出去：{}", toast(&app));
        app.interrupt();
        while app.busy() {
            frame(&mut app, 2, "");
        }
        said.push_str(&format!("{line:?}"));
    }
    crate::base::disk::wait();
    let log = std::fs::read_to_string(app.cwd.join("data/sessions").join(app.core.id(app.view.sid)).join("log.jsonl")).unwrap();
    let mut from = 0;
    for l in log.lines().filter(|l| l.starts_with(r#"{"k":"user""#)).skip(1) {
        let text = crate::base::json::get(l, &["text"]).unwrap();
        let mut one = String::new();
        text.unescape_into(&mut one);
        let one = format!("{one:?}");
        assert!(said[from..].starts_with(&one), "{one} 不是接着的那一句：{}", &said[from..]);
        from += one.len();
    }
    assert_eq!(from, said.len());

    // 光一个不存在的命令弹一句，字按 ↑ 取得回来；带得了参数的命令，后面的字是参数；前后的空白不算。
    for (line, want, menu) in [
        ("/nope", tx::UNKNOWN_COMMAND.get(), None),
        ("/usrx", tx::UNKNOWN_COMMAND.get(), None),
        ("/", tx::UNKNOWN_COMMAND.get(), None),
        ("/copy ", "已复制", None),
        ("/new 没有这个😀", "没有这个😀", None),
        ("/model 模型", "", Some(Kind::Models)),
        ("/effort 没有", "", None),
    ] {
        enter(&mut app, line);
        assert!(!app.busy() && app.input.is_empty() && toast(&app).contains(want), "{line:?}：{}", toast(&app));
        assert!(menu.is_none() || app.menu.as_ref().map(|m| m.kind) == menu, "{line:?}");
        app.menu = None;
        app.on_input(term::Input::Key(Key::Up, 0));
        assert_eq!(app.input.text(), line);
        app.input.replace("");
    }
    // 打字的时候，列表也只在像命令的时候弹。
    for (line, up) in [("/", true), ("/he", true), ("/help ", false), ("/你", false), ("/usr/", false), ("/s/n", false)] {
        line.chars().for_each(|c| app.on_input(term::Input::Key(Key::Char(c), 0)));
        assert_eq!(app.menu.is_some(), up, "{line:?}");
        app.input.clear();
    }
}

/// 按着拖过几格是选中：松开就复制、提示复制了几个字符，不算点击，反色留着。`Ctrl+C` 再复制一次并取消选中，`Esc` 取消选中，再按下鼠标也取消；
/// 这几下都不清输入框、不当成停下 AI。
#[test]
fn letting_go_after_a_drag_copies_and_the_next_keys_only_touch_the_selection() {
    let (mut app, _fake) = after_a_turn("app-pick");
    app.on_input(term::Input::Wheel(-20));
    frame(&mut app, 0, "");
    app.on_input(term::Input::Paste("草稿".into()));
    let head = line_of(&app, 1).unwrap();
    let drag = |app: &mut App| {
        mouse(app, Act::Press, (app.geo.box_x + app.geo.indent + 2, head));
        mouse(app, Act::Drag, (12, head));
        frame(app, 0, "");
        assert!(app.view.picked() && app.view.over.is_none() && !app.term.hand(), "拖着的时候底下的亮了");
        mouse(app, Act::Drag, (30, head + 2));
        assert_eq!((clipped(), app.view.still || !app.view.following()), (None, true));
        mouse(app, Act::Release, (30, head + 2));
        frame(app, 0, "");
    };
    drag(&mut app);
    let want = clipped().unwrap();
    assert!(want.starts_with("Ran 2 commands") && want.ends_with("\n\n回答的一行😀"), "{want:?}");
    assert_eq!((toast(&app), app.view.picked()), (&*format!("已复制 {} 个字符", want.chars().count()), true));
    assert!(line_of(&app, 2).is_none(), "拖过的也当成了点击");
    let key = |app: &mut App, k, m| {
        app.on_input(term::Input::Key(k, m));
        frame(app, 0, "");
        (clipped(), app.view.picked(), app.input.text().to_owned())
    };
    assert_eq!(key(&mut app, Key::Char('字'), 0), (None, true, "草稿字".into()), "打字不取消");
    assert_eq!(key(&mut app, Key::Char('c'), CTRL), (Some(want), false, "草稿字".into()));
    // 按下了、还没有拖开：没有选中什么，两个键照原来的。
    mouse(&mut app, Act::Press, (12, 1));
    assert!(app.view.sel.is_some());
    assert_eq!(key(&mut app, Key::Char('c'), CTRL), (None, false, "".into()));
    mouse(&mut app, Act::Release, (12, 1));
    // AI 在工作：两个键都先管选中的字。
    app.on_input(term::Input::Paste("再说一句".into()));
    app.on_input(term::Input::Key(Key::Enter, 0));
    app.on_input(term::Input::Wheel(-100));
    frame(&mut app, 0, "");
    assert!(app.busy());
    for (k, m) in [(Key::Esc, 0), (Key::Char('c'), CTRL)] {
        drag(&mut app);
        clipped();
        assert!(!key(&mut app, k, m).1);
        assert!(app.busy() && app.esc_at == 0 && toast(&app) != tx::ESC_HINT.get(), "{}", toast(&app));
    }
    drag(&mut app);
    clipped();
    click(&mut app, (3, 0));
    assert!(app.dirty && !app.view.picked() && clipped().is_none());
    // 在回答的时候，提示框在「跳转到底部」上面，不盖着它。
    frame(&mut app, 0, "");
    assert!(app.cover < app.input_y - 1 && !app.view.following());
    let low = (30, app.input_y - 1);
    click(&mut app, low);
    assert!(app.view.following());
    // 松开以后又来一个拖动（按下的那一下没有收到）：选中的不变，画面接着跟。
    frame(&mut app, 0, "");
    for act in [Act::Press, Act::Drag, Act::Release] {
        mouse(&mut app, act, if act == Act::Press { (12, 2) } else { (20, 2) });
    }
    let picked = app.view.sel;
    mouse(&mut app, Act::Drag, (30, 3));
    assert!(app.view.picked() && app.view.sel == picked && !app.view.still);
    frame(&mut app, 0, "");
    clipped();
    app.core.cancel(app.view.sid, &mut app.lp);
    while app.busy() {
        frame(&mut app, 2, "");
    }
}

/// 停到按键为止的提示折成几行，盖着正文：点在它上面、停在它上面，碰不到底下的；点别处照样有用，它留着；拖到它上面算出了正文的下边。
#[test]
fn a_hint_that_stays_covers_what_is_under_it_and_nothing_else() {
    let (mut app, _fake) = after_a_turn("app-held");
    app.geo = Geo::of(60, 17);
    app.scr.reset(60, 17);
    app.on_input(term::Input::Wheel(-100));
    frame(&mut app, 0, "");
    let head = line_of(&app, 1).unwrap();
    click(&mut app, (6, head));
    app.say(&"配置里有一处写错了，".repeat(9), false);
    app.held = true;
    app.on_input(term::Input::Wheel(-100));
    frame(&mut app, 0, "");
    let (cover, help) = (app.cover, toast(&app).to_owned());
    assert!(cover + 3 < app.input_y && !app.view.following(), "提示没有折行");
    assert!((cover..=app.body_h).any(|y| app.view.at(y - 1).is_some_and(|d| d.2 > 0)), "底下没有能点的");
    rest(&mut app, (0, cover));
    frame(&mut app, 0, "");
    // 底边盖着「跳转到底部」。
    for y in cover..app.input_y {
        for x in 0..60 {
            rest(&mut app, (x, y));
            click(&mut app, (x, y));
            assert!(!app.dirty && app.view.over.is_none() && app.view.sel.is_none(), "({x}, {y}) 穿过了提示");
        }
    }
    click(&mut app, (6, head));
    frame(&mut app, 0, "");
    assert!(line_of(&app, 2).is_none() && app.held && toast(&app) == help, "点别处没有用，或者把提示点没了");
    mouse(&mut app, Act::Press, (6, head));
    mouse(&mut app, Act::Drag, (6, cover - 1));
    let top = app.view.at(0);
    mouse(&mut app, Act::Drag, (7, cover));
    frame(&mut app, 0, "");
    assert_ne!(app.view.at(0), top, "拖到提示上没有滚");
    mouse(&mut app, Act::Release, (7, cover));
    assert!(clipped().is_some() && !app.held && toast(&app).starts_with("已复制 "), "{}", toast(&app));
    // 命令列表也盖着「跳转到底部」。
    app.toast = None;
    app.on_input(term::Input::Paste("/".into()));
    frame(&mut app, 0, "");
    let low = (30, app.input_y - 1);
    click(&mut app, low);
    assert!(app.menu.is_some() && !app.view.following(), "点列表跳到了底部");
    app.input.clear();
    app.refresh_menu();
    frame(&mut app, 0, "");
    click(&mut app, low);
    assert!(app.view.following());
}

/// 两种操作方式里，每种列表的每个键：一行是按哪几个键、按完列表是什么样（第几条、几条、在不在收打的字、搜索的字），关了的是输入框里的字。
#[test]
fn every_key_of_a_list_works_the_same_way_in_every_list() {
    let _back = opt::Back;
    let (mut app, _fake) = after_a_turn("app-list-keys");
    let all = "01af\t甲 abc\t\t刚才\t \n02be\t乙 kj/s😀\t\t1 天前\t \n03ad\t丙 abd\t\t\t \n";
    let mut run = |vim: bool, kind: Kind, keys: &str| {
        opt::MODE.set(vim as u32);
        app.input.clear();
        (app.menu, app.toast) = (Some(Menu::new(kind, all.into(), tx::NO_MATCH)), None);
        for c in keys.chars() {
            app.on_input(match c {
                '粘' => term::Input::Paste("ABC\n".into()),
                '↑' => term::Input::Key(Key::Up, 0),
                '↓' => term::Input::Key(Key::Down, 0),
                '\r' => term::Input::Key(Key::Enter, 0),
                '\t' => term::Input::Key(Key::Tab, 0),
                '\x1b' => term::Input::Key(Key::Esc, 0),
                '\x7f' => term::Input::Key(Key::Back, 0),
                '\x01'..='\x1a' => term::Input::Key(Key::Char((c as u8 + b'`') as char), CTRL),
                _ => term::Input::Key(Key::Char(c), 0),
            });
        }
        match &app.menu {
            Some(m) if m.kind == kind => format!("{}/{} {}{}{}", m.sel, m.inside(m.height(99)), if m.typing { "打字 " } else { "" }, m.typed, toast(&app)),
            _ => format!("关 {}", app.input.text()),
        }
    };
    for (vim, keys, want) in [
        // Vim：单独的字移动，按 `/` 才搜索；别的字不起作用，也不关掉列表。
        (true, "", "0/3 "),
        (true, "jj", "2/3 "),
        (true, "jjj", "2/3 "),
        (true, "k\x0b\x0a", "1/3 "),
        (true, "↓s9 😀\x7f", "1/3 "),
        (true, "j/", "0/3 打字 "),
        (true, "/kj/s", "0/1 打字 kj/s"),
        // Enter 收起搜索，筛出来的留着，j、k 又是移动；再按一次才选中（没有这个会话，列表关了）。
        (true, "/ab\r", "0/2 ab"),
        (true, "/ab\rj", "1/2 ab"),
        (true, "/ab\r\r", "关 "),
        (true, "/ab\t", "关 "),
        // Esc 先恢复全部，再按一次才关。
        (true, "/ab\x1b", "0/3 "),
        (true, "/ab\r\x1b", "0/3 "),
        (true, "/ab\r\x1b\x1b", "关 "),
        (true, "/\x1b\x1b", "关 "),
        (true, "\x1b", "关 "),
        // 再按 `/` 重新搜索；删光了再按退格还在搜索。
        (true, "/ab\r/", "0/3 打字 "),
        (true, "/ab\x7f\x7f\x7f\x7f", "0/3 打字 "),
        (true, "/abd ab\x17", "0/1 打字 abd "),
        (true, "/没有的\r", "0/1 没有的"),
        // 一条都没有的，选中的键不起作用，列表留着，也不弹提示。
        (true, "/没有的\r\r\t", "0/1 没有的"),
        (true, "/没有的\t", "0/1 打字 没有的"),
        (false, "没有的\r\t", "0/1 打字 没有的"),
        // 搜索完了，改搜索的字的键都不起作用。
        (true, "/ab\r\x7f\x17", "0/2 ab"),
        // 会话的编号不找：几个十六进制的字，几乎总能散着对上哪个编号。
        (true, "/2e", "0/1 打字 2e"),
        (true, "粘", "0/1 打字 ABC"),
        // 方向键：一打开就在搜索，Enter、Esc 直接选中、关掉。
        (false, "", "0/3 打字 "),
        (false, "↓", "1/3 打字 "),
        (false, "\x0b\x0b", "0/3 打字 "),
        (false, "kj/s", "0/1 打字 kj/s"),
        (false, "ab↓", "1/2 打字 ab"),
        (false, "ab\r", "关 "),
        (false, "ab\x1b", "关 "),
        (false, "粘", "0/1 打字 ABC"),
    ] {
        assert_eq!(run(vim, Kind::Sessions, keys), want, "Vim：{vim}，{keys:?}");
        if keys.contains("没有的") || !keys.contains(['s', '\r', '\t', '2']) {
            // 会话的到头停住，模型的绕回去。
            let want = match keys {
                "jjj" => "0/3 ",
                "k\x0b\x0a" => "2/3 ",
                "\x0b\x0b" => "1/3 打字 ",
                _ => want,
            };
            assert_eq!(run(vim, Kind::Models, keys), want, "模型，Vim：{vim}，{keys:?}");
        }
    }
    // 不能搜索的，两种方式一样：单独的字移动，别的字不起作用；粘贴的进输入框，列表留着。预设的到头停住，思考强度的绕回去。
    for vim in [true, false] {
        for (keys, want) in [("jj", "2/3 "), ("j\x0b", "0/3 "), ("jh/\x7f", "1/3 "), ("\x1b", "关 "), ("粘j", "1/3 "), ("粘\x1b", "关 ABC\n")] {
            assert_eq!(run(vim, Kind::Efforts, keys), want, "思考强度，Vim：{vim}，{keys:?}");
            assert_eq!(run(vim, Kind::Presets, keys), want, "预设，Vim：{vim}，{keys:?}");
        }
        assert_eq!(["k", "jjj"].map(|keys| run(vim, Kind::Efforts, keys)), ["2/3 ", "0/3 "]);
        assert_eq!(["k", "jjj"].map(|keys| run(vim, Kind::Presets, keys)), ["0/3 ", "2/3 "]);
    }
}

/// 每一种窗口底下都可能有没写完的草稿：带着修饰键的 `Enter`、`Tab` 和单独按的一样，不会把它发出去，也不改它。配给了列表的照配置。
#[test]
fn enter_with_a_modifier_never_reaches_the_draft_under_a_window() {
    let _back = opt::Back;
    let (mut app, _fake) = after_a_turn("app-window-keys");
    app.view.usage = footer::Usage { used: 5000, ..Default::default() };
    let draft = "没写完的😀\n草稿";
    // `None` 是后台面板。`typed` 是正在搜索的字，空的没有在搜索。
    let mut run = |kind: Option<Kind>, typed: &str, key: Key, mods: u8| {
        app.input.replace(draft);
        (app.menu, app.panel) = (None, None);
        match kind {
            None => app.panel = Some(Panel::of(app.view.sid)),
            Some(Kind::Status) => {
                // 前面选过模型的，头一帧照核心说的再写一遍用量（没有报过，是 0）。
                frame(&mut app, 0, "");
                app.view.usage.used = 5000;
                frame(&mut app, 0, "");
                let at = (app.usage_x, app.geo.h - 1);
                click(&mut app, at);
            }
            Some(k) => {
                // 输入历史的键是从新的数第几条。
                let mut m = Menu::new(k, if k == Kind::History { "1\t甲 a\t\t\t\n2\t乙 a😀\t\t\t\n" } else { "a\t甲 a\t\t\t\nb\t乙 a😀\t\t\t\n" }.into(), tx::NO_MATCH);
                if !typed.is_empty() {
                    m.seek(true);
                    m.typed = typed.into();
                    m.filter();
                }
                app.menu = Some(m);
            }
        }
        assert!(app.panel.is_some() || app.menu.as_ref().is_some_and(|m| Some(m.kind) == kind));
        app.toast = None;
        app.on_input(term::Input::Key(key, mods));
        // 历史的是把选中的那条填进去，草稿按 ↓ 找得回来，见 `input_order_tests.rs`。
        assert!(!app.busy() && (app.input.text() == draft || kind == Some(Kind::History)), "{typed}，{mods}：{:?}", app.input.text());
        (app.panel.is_some(), app.menu.as_ref().map(|m| (m.kind as u8, m.sel, m.typing, m.typed.clone())), toast(&app).to_owned())
    };
    let mut kinds = vec![None];
    let mut next = Some(Kind::Sessions);
    while let Some(kind) = next {
        kinds.push(next);
        // 又有一种的时候，不写在这里就编不过。
        next = match kind {
            Kind::Commands => unreachable!(),
            Kind::Sessions => Some(Kind::Models),
            Kind::Models => Some(Kind::Presets),
            Kind::Presets => Some(Kind::Efforts),
            Kind::Efforts => Some(Kind::History),
            Kind::History => Some(Kind::Jump),
            Kind::Jump => Some(Kind::Status),
            Kind::Status => Some(Kind::Help),
            Kind::Help => Some(Kind::Ask),
            Kind::Ask => None,
        };
    }
    for vim in [1, 0] {
        opt::MODE.set(vim);
        for &kind in &kinds {
            for typed in if kind.is_some_and(Kind::finds) { &["", "a", "没有的"][..] } else { &[""] } {
                for key in [Key::Enter, Key::Tab] {
                    let want = run(kind, typed, key, 0);
                    for mods in [CTRL, SHIFT, term::ALT, CTRL | SHIFT] {
                        assert_eq!(run(kind, typed, key, mods), want, "第 {:?} 种，Vim：{vim}，{typed}，{mods}", kind.map(|k| k as u8));
                    }
                }
            }
        }
    }
    assert_eq!(opt::config(&[("keys.list_down", "alt+enter")]), []);
    for &kind in &kinds[1..] {
        let down = run(kind, "", Key::Down, 0);
        assert!(down.1.is_some() && run(kind, "", Key::Enter, term::ALT) == down, "第 {:?} 种：{down:?}", kind.map(|k| k as u8));
    }
}

/// 屏幕上 `/status` 每一行里的字：左边的名字、右边的内容。
fn status_rows(app: &App) -> Vec<(String, String)> {
    let (m, g) = (app.menu.as_ref().unwrap(), app.geo);
    let (h, mut line) = (m.height(app.input_y), Line::new());
    // 上下空着的两行不算。
    let air = (h - 2 - m.inside(h) as u16) / 2;
    let rows = (1 + air..h - 1 - air).map(|r| {
        m.draw(&g, r, h, &mut line);
        assert!(text::width(&line.text) <= g.w as usize, "{}", line.text);
        let inside = line.text.trim_matches(' ').trim_matches('│').to_owned();
        let at = inside.char_indices().scan(0, |w, (i, c)| {
            let was = *w;
            *w += text::width(c.encode_utf8(&mut [0; 4]));
            Some((i, was))
        });
        // 内容从名字最长的那一列后面空两格起；窗口很窄时名字让出五分之二。编号总有一行是满的，内容就有这么宽。
        let names = (0..9).map(|i| text::width(tx::ST_NAMES.at(i).get())).max().unwrap();
        let room = (g.box_x + g.box_w - 1 - g.text_x) as usize;
        let text = g.text_w as usize;
        let from = (g.text_x - g.box_x - 1) as usize + names.min(room - text.saturating_sub(names + 2).max(text * 2 / 5).min(room * 2 / 5) - 2) + 2;
        let cut = at.filter(|x| x.1 <= from).last().map_or(0, |x| x.0);
        (inside[..cut].trim().to_owned(), inside[cut..].trim_end().to_owned())
    });
    rows.collect()
}

/// `/help` 只看：命令、按键两段，各自对齐；哪一种窗口、哪一种语言都不截字、不画出界。↑ ↓、翻页、框上的滚轮滚动，两头停下；框外的滚轮滚正文。`Esc` 关掉，
/// 别的字不起作用。不留在硬盘上的会话没有的命令不写。
#[test]
fn help_lists_every_command_and_key_in_any_window() {
    let _back = opt::Back;
    let (mut app, _fake) = after_a_turn("app-help");
    let key = |app: &mut App, k: Key| {
        app.on_input(term::Input::Key(k, 0));
        frame(app, 0, "/help");
    };
    let size = |app: &mut App, w, h| {
        app.geo = Geo::of(w, h);
        app.scr.reset(w, h);
        app.dirty = true;
    };
    let tight = |s: &str| s.replace(' ', "");
    for name in ["zh", "en"] {
        opt::LANGUAGE.set(tx::language(name).unwrap());
        for (w, h) in [(100, 60), (80, 50), (40, 24), (24, 12), (20, 10), (200, 90)] {
            let did = format!("{name}，{w}×{h}");
            size(&mut app, w, h);
            app.command("help");
            frame(&mut app, 0, &did);
            let m = app.menu.as_ref().unwrap();
            let (high, mut line) = (m.height(app.input_y), Line::new());
            for r in 0..high {
                m.draw(&app.geo, r, high, &mut line);
                assert!(text::width(&line.text) <= w as usize && (r + 1 == high || !line.text.contains('…')), "{did}：{}", line.text);
            }
            let all: Vec<[String; 2]> = m.all().lines().map(|l| [1, 3].map(|k| base_opt::nth(l, '\t', k).to_owned())).collect();
            let (n, page) = (all.len(), m.inside(high));
            for i in 0..n + 2 {
                assert_eq!(app.menu.as_ref().unwrap().sel, i.min(n.saturating_sub(page)), "{did}");
                key(&mut app, Key::Down);
            }
            key(&mut app, Key::PgUp);
            assert_eq!(app.menu.as_ref().unwrap().sel, n.saturating_sub(2 * page), "{did}");
            let heads: Vec<usize> = (0..n).filter(|&i| !all[i][0].starts_with(' ')).collect();
            assert_eq!((heads.len(), heads[0], &*all[0][0], &*all[heads[1]][0]), (2, 0, tx::COMMANDS_HEAD.at(0).get(), tx::KEYS_TITLE.get()), "{did}");
            for (part, rows) in [(&all[1..heads[1]], tx::COMMANDS.lines().count() + 3), (&all[heads[1] + 1..], tx::KEYS.lines().count())] {
                let wide = text::width(&part[0][0]);
                assert!(part.iter().all(|l| text::width(&l[0]) == wide && wide + 2 + text::width(&l[1]) <= app.geo.text_w as usize), "{did}：{part:#?}");
                assert!(part.len() >= rows && (w < 200 || part.len() == rows), "{did}：{} 行，应为 {rows}：{part:#?}", part.len());
            }
            let [names, notes] = [0, 1].map(|k| tight(&all.iter().map(|l| &*l[k]).collect::<String>()));
            for (i, l) in tx::COMMANDS.lines().enumerate() {
                let about = tight(tx::ABOUT.at(i).get());
                assert!(l.split('\t').all(|n| names.contains(&format!("/{n}"))) && (l == "loop" || notes.contains(&about)), "{did}：没有 {l}");
            }
            for (i, l) in tx::KEYS.lines().enumerate() {
                assert!(names.contains(&tight(&keys::every(l))) && notes.contains(&tight(tx::KEYS_DO.at(i).get())), "{did}：没有 {l}");
            }
            app.menu = None;
        }
    }
    opt::LANGUAGE.set(tx::language("zh").unwrap());
    // 滚轮：在框上滚它，在框外滚正文。
    size(&mut app, 60, 16);
    app.command("help");
    frame(&mut app, 0, "");
    app.at = (30, app.panel_at.y + 2);
    [1, 1, -1].into_iter().for_each(|n| app.on_input(term::Input::Wheel(n)));
    assert_eq!(app.menu.as_ref().unwrap().sel, 1);
    app.at = (30, app.input_y + 1);
    app.on_input(term::Input::Wheel(1));
    assert_eq!(app.menu.as_ref().unwrap().sel, 1, "框外的滚轮滚了它");
    key(&mut app, Key::Esc);
    assert!(app.menu.is_none());
    // 没有用处的键不关掉它、不滚动，也不改底下没写完的话；只看的两种一样。
    for kind in [Kind::Help, Kind::Status] {
        app.input.replace("没写完的😀");
        app.open_sheet(kind);
        frame(&mut app, 0, "");
        key(&mut app, Key::Down);
        let at = app.menu.as_ref().unwrap().sel;
        for k in [Key::Char('x'), Key::Char('字'), Key::Char(' '), Key::Char('/'), Key::Char('s'), Key::Back, Key::Del, Key::Left, Key::Right, Key::Home, Key::End, Key::Tab, Key::Enter] {
            key(&mut app, k);
            assert!(app.menu.as_ref().is_some_and(|m| m.kind == kind && m.sel == at) && app.input.text() == "没写完的😀" && !app.busy(), "{k:?}：{:?}", app.input.text());
        }
        // 光标没有挪：关掉以后接着写在末尾。
        key(&mut app, Key::Esc);
        assert!(app.menu.is_none());
        key(&mut app, Key::Char('接'));
        assert_eq!(app.input.text(), "没写完的😀接");
        app.input.clear();
    }
    // 不留在硬盘上的会话。
    let mut names = String::new();
    help::each(true, 100, &mut |name, _, _| names.push_str(name));
    assert!(!names.contains("/sessions") && !names.contains("/config") && names.contains("/help"), "{names}");
}

/// `/help`、`/status` 里的字按着拖选，和正文一样：松开就复制、提示几个字符，反色留着；拖出下边，框跟着滚，复制的是全部。折下来的行接回去：窄的窗口里
/// 复制的和宽的一样。`Ctrl+C` 再复制一次并取消选中，`Esc`、再按一下鼠标取消选中，框都开着。在正文里按下的只选正文。
#[test]
fn dragging_in_a_box_copies_what_it_says() {
    let (mut app, _fake) = after_a_turn("app-sheet");
    app.view.usage = footer::Usage { input: 5000, output: 200, ..Default::default() };
    // 名字和内容之间隔几格不管。
    let plain = |s: &str| s.lines().map(|l| l.split_whitespace().collect::<Vec<_>>().join(" ")).collect::<Vec<_>>();
    for (kind, (wide, narrow), head, tail) in [(Kind::Help, (200, 84), tx::COMMANDS_HEAD.at(0).get(), tx::KEYS_DO.at(20).get()), (Kind::Status, (200, 36), "会话 ID", "输出 200")] {
        let mut got = Vec::new();
        for (w, h) in [(wide, 90), (narrow, 90), (narrow, 14)] {
            app.geo = Geo::of(w, h);
            app.scr.reset(w, h);
            app.open_sheet(kind);
            frame(&mut app, 0, "");
            let (x, y, low) = (app.geo.text_x, app.panel_at.y + 1, app.input_y - 1);
            let count = app.menu.as_ref().unwrap().all().lines().count();
            // 边上的空行也算头一行的开头。
            mouse(&mut app, Act::Press, (x, y));
            for i in 0..count as u16 + 2 {
                mouse(&mut app, Act::Drag, (x + i % 2, low));
                frame(&mut app, 0, "拖");
            }
            assert_eq!((clipped(), held(&app)), (None, true));
            mouse(&mut app, Act::Release, (x, low));
            frame(&mut app, 0, "松开");
            let text = clipped().unwrap();
            assert_eq!(toast(&app), fmt_num(tx::COPIED, text.chars().count()), "{text}");
            // 框占满了的，提示写在它的下边框里；上面有地方的照旧浮在上面。
            let all = app.panel_at.h;
            app.sheet(all - 1, all);
            assert!(app.line.text.contains(toast(&app)) == (h == 14) && (app.panel_at.y < 3) == (h == 14), "{h} {}", app.line.text);
            assert!(held(&app) && app.menu.is_some() && text.starts_with(head) && !text.contains('│') && !text.contains(" \n"), "{text}");
            got.push((count, plain(&text)));
        }
        assert!(got[1].0 > got[0].0, "窄的没有折行：{got:#?}");
        assert!(got[0].1 == got[1].1 && got[1] == got[2] && got[0].1.iter().any(|l| l.contains(tail)), "{got:#?}");
        // 选中一截；倒着拖的一样。
        app.menu = None;
        app.open_sheet(Kind::Help);
        frame(&mut app, 0, "");
        let (x, y) = (app.geo.text_x, app.panel_at.y + 1 + app.menu.as_ref().unwrap().window(app.panel_at.h).0 - 1);
        for (from, to) in [(x + 2, x + 5), (x + 5, x + 2)] {
            mouse(&mut app, Act::Press, (from, y + 1));
            mouse(&mut app, Act::Drag, (to, y + 1));
            frame(&mut app, 0, "");
            assert_eq!(app.at, (to, y + 1));
            mouse(&mut app, Act::Release, (to, y + 1));
            assert_eq!(clipped().as_deref(), Some("/new"));
        }
        // 打字、粘贴会关掉框；框里已经有字的（例如没送出去退回来的），`Ctrl+C` 先管选中的。
        app.input.replace("草稿");
        app.on_input(term::Input::Key(Key::Char('c'), CTRL));
        frame(&mut app, 0, "");
        assert_eq!((clipped().as_deref(), held(&app), app.menu.is_some(), app.input.text()), (Some("/new"), false, true, "草稿"));
        app.input.clear();
        for again in [false, true] {
            mouse(&mut app, Act::Press, (x + 2, y + 1));
            mouse(&mut app, Act::Drag, (x + 5, y + 1));
            mouse(&mut app, Act::Release, (x + 5, y + 1));
            clipped();
            if again {
                click(&mut app, (x + 9, y + 1));
            } else {
                app.on_input(term::Input::Key(Key::Esc, 0));
            }
            assert_eq!((clipped(), held(&app), app.menu.is_some()), (None, false, true));
        }
        // 名字和内容之间的空白：剪贴板里原来的留着。
        app.sheet(y + 1 - app.panel_at.y, app.panel_at.h);
        let row = app.line.text.clone();
        let name = row.find("/new").unwrap();
        let gap = text::width(&row[..name + row[name..].find("   ").unwrap()]) as u16;
        mouse(&mut app, Act::Press, (gap, y + 1));
        mouse(&mut app, Act::Drag, (gap + 1, y + 1));
        assert!(held(&app));
        mouse(&mut app, Act::Release, (gap + 1, y + 1));
        assert_eq!(clipped(), None);
        // 拖着的时候，经过的按钮不亮。
        mouse(&mut app, Act::Press, (x + 2, y + 1));
        mouse(&mut app, Act::Drag, (x + 5, y + 1));
        frame(&mut app, 0, "");
        let used = (app.usage_x, app.geo.h - 1);
        mouse(&mut app, Act::Drag, used);
        frame(&mut app, 0, "");
        assert!(matches!(app.spot(used), Spot::Usage) && app.hand.as_ref().unwrap().lit == Spot::None);
        mouse(&mut app, Act::Release, used);
        clipped();
        app.on_input(term::Input::Key(Key::Esc, 0));
        // 空的地方也一样。在正文里按下、拖进框里的，选的是正文。
        let edge = app.geo.w - 3;
        mouse(&mut app, Act::Press, (edge - 1, y + 1));
        mouse(&mut app, Act::Drag, (edge, y + 1));
        mouse(&mut app, Act::Release, (edge, y + 1));
        assert_eq!(clipped(), None);
        app.geo = Geo::of(200, 90);
        app.scr.reset(200, 90);
        frame(&mut app, 0, "");
        let (x, y) = (app.geo.text_x + 4, app.panel_at.y);
        assert!(y > 9, "框上面没有正文");
        mouse(&mut app, Act::Press, (x, y - 8));
        mouse(&mut app, Act::Drag, (x + 9, y + 1));
        assert!(!held(&app) && app.view.picked());
        mouse(&mut app, Act::Release, (x + 9, y + 1));
        clipped();
        app.on_input(term::Input::Key(Key::Esc, 0));
        app.menu = None;
    }
}

/// 按着、还有选中的字的时候，框里的内容停在原地：AI 说着话，`/status` 的数变了也不重写，`Ctrl+C` 复制的还是选中的那几个字。不选了再换成现在的。
/// 点在空的地方不算选中。宽度变了，选中的不作数。
#[test]
fn what_a_box_says_stays_put_while_it_is_picked() {
    let (mut app, _fake) = after_a_turn("app-sheet-still");
    app.geo = Geo::of(100, 40);
    app.scr.reset(100, 40);
    let used = |app: &mut App, n| app.view.usage = footer::Usage { used: n, input: n, output: 200, ..Default::default() };
    let text = |app: &App| app.menu.as_ref().unwrap().all().to_owned();
    used(&mut app, 5000);
    app.open_sheet(Kind::Status);
    frame(&mut app, 0, "");
    let (was, x, y) = (text(&app), app.geo.text_x, app.panel_at.y + 2);
    // 只按着，还没有拖。
    mouse(&mut app, Act::Press, (x, y));
    used(&mut app, 60_000);
    frame(&mut app, 0, "");
    assert_eq!(text(&app), was, "按着的时候换了");
    mouse(&mut app, Act::Drag, (x + 6, y));
    mouse(&mut app, Act::Release, (x + 6, y));
    assert_eq!(clipped().as_deref(), Some("会话 ID"));
    used(&mut app, 700_000);
    frame(&mut app, 0, "");
    assert_eq!(text(&app), was, "选着的时候换了");
    app.on_input(term::Input::Key(Key::Char('c'), CTRL));
    assert_eq!((clipped().as_deref(), held(&app), app.dirty), (Some("会话 ID"), false, true));
    frame(&mut app, 0, "");
    assert!(text(&app) != was && text(&app).contains("700k"), "{}", text(&app));
    // 点一下，什么都没有选中：接着跟。
    click(&mut app, (x, y));
    assert!(app.menu.as_ref().unwrap().held.is_none() && clipped().is_none());
    for kind in [Kind::Status, Kind::Help] {
        app.open_sheet(kind);
        frame(&mut app, 0, "");
        let y = app.panel_at.y + 3;
        mouse(&mut app, Act::Press, (x, y));
        mouse(&mut app, Act::Drag, (x + 6, y));
        mouse(&mut app, Act::Release, (x + 6, y));
        assert!(held(&app));
        app.settle(false);
        assert!(!held(&app), "窗口变了还选着");
        clipped();
    }
    app.menu = None;
    app.panel = Some(Panel::of(app.view.sid));
    frame(&mut app, 0, "");
    let at = (x, app.panel_at.y + 1);
    mouse(&mut app, Act::Press, at);
    assert!(app.panel.as_ref().unwrap().held.is_some());
    mouse(&mut app, Act::Release, at);
    assert!(app.panel.as_ref().unwrap().held.is_none());
}

/// `form` 里的 `%` 换成 `n`。
fn fmt_num(form: tx::T, n: usize) -> String {
    let mut out = String::new();
    form.num(n as u64, &mut out);
    out
}

/// `/status` 只看：↑ ↓ 那一组键滚动，两头停下，`c` 复制没有折行的整个框，`Enter`、别的字不起作用。哪一种窗口都不画出界，
/// 滚到哪里名字那一列都一样宽，折了行的一个字都不少，只在两段之间换行。
#[test]
fn the_status_only_scrolls_and_loses_no_word_in_any_window() {
    let _back = opt::Back;
    let (mut app, _fake) = after_a_turn("app-status");
    app.core.window_is(100_000);
    app.view.usage = footer::Usage { used: 31_300, input: 60_000, output: 2_400, cache: 45_000, breaks: 0 };
    let id = app.core.id(app.view.sid).to_owned();
    let dir = app.core.cwd(app.view.sid).to_string_lossy().into_owned();
    let key = |app: &mut App, k: Key, mods: u8| {
        app.on_input(term::Input::Key(k, mods));
        frame(app, 0, "/status");
    };
    app.command("status");
    frame(&mut app, 0, "");
    // 没有花费的没有那一行。
    key(&mut app, Key::Char('c'), 0);
    assert!(clipped().unwrap().ends_with("缓存命中      75%"));
    app.view.usage.breaks = 2;
    [(420, [0; 3]), (1300, *b"CNY")].iter().for_each(|&(n, unit)| app.view.cost.add(&Cost { n: n * 1_000_000_000, unit }));
    key(&mut app, Key::Char('c'), 0);
    let all = clipped().unwrap();
    let rows: Vec<&str> = all.lines().collect();
    let shown = if let Ok(h) = std::env::var("HOME") { dir.strip_prefix(&h).map_or(dir.clone(), |r| format!("~{r}")) } else { dir };
    assert_eq!(rows[..5], ["说一句", &format!("会话 ID       {id}"), &format!("当前工作目录  {shown}"), "预设          全部功能", ""]);
    // 平均速度照真的用时算，每次不一样。
    assert!(rows[5].starts_with("模型          供应商/模型 · 127.0.0.1 · 窗口 100k"), "{all}");
    assert_eq!(rows[6..], ["上下文        ▰▰▰▰▰▰▱▱▱▱▱▱▱▱▱▱▱▱▱▱  31.3k / 100k（31.3%）", "压缩          0 次 · 到 80k 自动压缩", "用量          共 62.4k token · 输入 60k · 输出 2.4k", "缓存命中      75% · 缓存断裂 2 次", "花费          $0.42 + ¥1.30"]);
    assert!(toast(&app).starts_with("已复制 ") && app.menu.is_some());
    // 和打开它的那一下同一批来的键，还没有画过：复制的一样，也滚得动。
    app.menu = None;
    app.command("status");
    app.on_input(term::Input::Key(Key::Char('c'), 0));
    assert_eq!(clipped().unwrap(), all);
    (app.menu, app.input_y) = (None, 6);
    app.command("status");
    app.on_input(term::Input::Key(Key::PgDn, 0));
    assert_eq!(app.menu.as_ref().unwrap().sel, 4);
    frame(&mut app, 0, "");

    // 那一根条窄的窗口里短一些，另外核对。
    let bare = |s: &str| s.replace([' ', '·', '▰', '▱'], "");
    for (w, h) in (20..=100).map(|w| (w, 14)).chain([(60, 10), (60, 40), (20, 10), (100, 40)]) {
        app.geo = Geo::of(w, h);
        app.scr.reset(w, h);
        frame(&mut app, 0, "");
        if app.menu.is_none() {
            app.command("status");
            frame(&mut app, 0, "");
        }
        (0..99).for_each(|_| app.on_input(term::Input::Key(Key::Up, 0)));
        frame(&mut app, 0, "");
        // 一行一行往下滚，每次只多露出一行，到头停下。
        let mut seen = status_rows(&app);
        loop {
            let was = app.menu.as_ref().unwrap().sel;
            key(&mut app, Key::Char('j'), 0);
            if app.menu.as_ref().unwrap().sel == was {
                break;
            }
            let now = status_rows(&app);
            assert_eq!(now[..now.len() - 1], seen[seen.len() - now.len() + 1..], "{w}×{h}");
            seen.push(now[now.len() - 1].clone());
        }
        let whole: String = rows[1..].iter().filter(|r| !r.is_empty()).map(|r| bare(&r[r.find("  ").unwrap()..])).collect();
        assert_eq!(seen.iter().map(|r| bare(&r.1)).collect::<String>(), whole, "{w}×{h}：{seen:?}");
        // 那一根条至多占三分之一，和后面的数在一行里；字的颜色只有它不一样。
        let cells = |s: &str| s.chars().filter(|c| "▰▱".contains(*c)).count();
        let (m, mut line, wide) = (app.menu.as_ref().unwrap(), Line::new(), app.geo.text_w as usize);
        let names = (0..9).map(|i| text::width(tx::ST_NAMES.at(i).get())).max().unwrap();
        let column = wide.saturating_sub(names + 2).max(wide * 2 / 5);
        let (want, whole) = ((column / 3).min(20), text::width("  31.3k / 100k（31.3%）"));
        let bars: Vec<_> = seen.iter().filter(|r| cells(&r.1) > 0).collect();
        assert!(bars.len() == 1 && cells(&bars[0].1) == want && (want + whole > column || bars[0].1.ends_with('）')), "{w}×{h}：{seen:?}");
        // 每一行头一段是亮的，后面几段是暗的，折下来的也是；一段自己折开的一样亮。命中率是绿的。
        let first: String = [1, 2, 3, 5, 6, 7, 8, 10].map(|i| bare(rows[i].split_once("  ").unwrap().1.split(" · ").next().unwrap())).concat();
        let mut bright = String::new();
        for r in 1..m.height(app.input_y) - 1 {
            m.draw(&app.geo, r, m.height(app.input_y), &mut line);
            let of = |role| {
                let from = [0].into_iter().chain(line.spans.iter().map(|s| s.0));
                line.spans.iter().zip(from).filter(|(s, _)| s.1 == Sty::of(role)).map(|(s, from)| &line.text[from as usize..s.0 as usize]).collect::<String>()
            };
            assert_eq!(of(Role::Warn), if cells(&line.text) == 0 { "" } else if want == 1 { "▰" } else { "▱" }, "{w}×{h}：{}", line.text);
            assert_eq!(of(Role::Good), if line.text.contains("75%") { "75%" } else { "" }, "{w}×{h}：{}", line.text);
            bright += &bare(&of(Role::Text));
        }
        if m.inside(m.height(app.input_y)) == seen.len() {
            assert_eq!(bright, first, "{w}×{h}");
        }
        // 一段放得下的不从中间断开。
        let room = seen.iter().map(|r| text::width(&r.1)).max().unwrap();
        let said = |i: usize| rows[i].split_once("  ").unwrap().1.trim_start().split(" · ");
        for part in said(5).chain(said(8)).filter(|p| text::width(p) <= room) {
            assert!(seen.iter().any(|r| r.1.split(" · ").any(|p| p == part)), "{w}×{h}：{part} 断开了：{seen:?}");
        }
        // 翻页也到头停下，和一行一行滚到的一样。
        let end = app.menu.as_ref().unwrap().sel;
        (0..99).for_each(|_| app.on_input(term::Input::Key(Key::PgUp, 0)));
        assert_eq!(app.menu.as_ref().unwrap().sel, 0);
        (0..99).for_each(|_| app.on_input(term::Input::Key(Key::PgDn, 0)));
        assert_eq!(app.menu.as_ref().unwrap().sel, end);
        // 窗口变高了，露出来的跟着多，不停在空的地方。
        app.geo = Geo::of(w, 60);
        app.scr.reset(w, 60);
        frame(&mut app, 0, "");
        assert!(app.menu.as_ref().unwrap().sel == 0 && status_rows(&app).len() == seen.len(), "{w}×{h}");
    }

    // 不知道窗口多大的没有那一根条，只写用了多少；不自动压缩的没有警示色的那一格。
    let row = |app: &mut App| {
        app.command("status");
        frame(app, 0, "");
        let (m, mut line) = (app.menu.as_ref().unwrap(), Line::new());
        let mut all = (1..m.height(app.input_y) - 1).map(|r| {
            m.draw(&app.geo, r, m.height(app.input_y), &mut line);
            (line.text.trim_matches([' ', '│']).to_owned(), line.spans.iter().any(|s| s.1 == Sty::of(Role::Warn)))
        });
        all.find(|r| r.0.starts_with("上下文 ")).unwrap()
    };
    assert_eq!(row(&mut app), ("上下文        ▰▰▰▰▰▰▱▱▱▱▱▱▱▱▱▱▱▱▱▱  31.3k / 100k（31.3%）".into(), true));
    app.core.folds_at(0);
    assert_eq!(row(&mut app), ("上下文        ▰▰▰▰▰▰▱▱▱▱▱▱▱▱▱▱▱▱▱▱  31.3k / 100k（31.3%）".into(), false));
    app.core.folds_at(80);
    app.core.window_is(0);
    assert_eq!(row(&mut app), ("上下文        31.3k".into(), false));
    app.core.window_is(100_000);
    // 换了格数、换了字的。
    assert_eq!(opt::config(&[("tui.context_bar_width", "8"), ("icon.bar_full", "#"), ("icon.bar_empty", " ")]), []);
    assert_eq!(row(&mut app), ("上下文        ###       31.3k / 100k（31.3%）".into(), true));

    // 两种操作方式一样：不能搜索，单独的字照旧滚动、复制。
    for vim in [1, 0] {
        opt::MODE.set(vim);
        for (k, mods, left) in [(Key::Enter, 0, None), (Key::Tab, 0, None), (Key::Char('c'), 0, None), (Key::Char('s'), 0, None), (Key::Esc, 0, Some(""))] {
            app.input.clear();
            app.command("status");
            frame(&mut app, 0, "");
            key(&mut app, k, mods);
            assert_eq!(app.menu.is_none().then(|| app.input.text()), left, "{vim}");
        }
        // 点状态行打开的，底下可能有没写完的草稿：带着修饰键的 `Enter`、`Tab` 一样不起作用，草稿不发出去，也不改。
        for (k, mods) in [Key::Enter, Key::Tab].into_iter().flat_map(|k| [CTRL, term::SHIFT, term::ALT].map(|m| (k, m))) {
            app.command("status");
            frame(&mut app, 0, "");
            app.input.replace("没写完的😀");
            app.on_input(term::Input::Key(k, mods));
            assert!(!app.busy() && app.menu.is_some() && app.input.text() == "没写完的😀", "{vim}，{mods}：{:?}", app.input.text());
            app.menu = None;
        }
    }
    app.input.clear();
    app.command("status");
    term::CLIP.take();
    app.toast = None;
    key(&mut app, Key::Char('c'), CTRL);
    assert_eq!((clipped(), app.menu.is_some(), toast(&app)), (None, true, ""));
}

/// 点状态行右边的用量打开 `/status`，左边的模型、右边的留白不算；后台命令的按钮选中着的时候也接得住键。开着的时候换到了别的会话，每一行都是新的那一个的。
#[test]
fn the_usage_in_the_status_line_opens_the_status_of_the_session_on_screen() {
    let (mut app, _fake) = after_a_turn("app-status-click");
    app.view.usage = footer::Usage { used: 5000, ..Default::default() };
    app.dirty = true;
    frame(&mut app, 0, "");
    let (y, from, to) = (app.geo.h - 1, app.usage_x, app.geo.text_x + app.geo.text_w);
    assert_eq!(to - from, 2);
    for (x, opens) in [(from - 1, false), (to, false), (app.geo.text_x, false), (from, true), (to - 1, true)] {
        (app.menu, app.focus) = (None, Focus::Jobs);
        click(&mut app, (x, y));
        assert_eq!((app.menu.as_ref().is_some_and(|m| m.kind == Kind::Status), app.focus == Focus::Jobs), (opens, !opens), "第 {x} 列");
        frame(&mut app, 0, "");
    }
    let other = fsx::test_dir("app-status-other");
    let new = app.core.new_session(&other).unwrap();
    app.next = Some(View::new(new));
    app.turn();
    frame(&mut app, 0, "");
    let rows = status_rows(&app);
    let m = app.menu.as_ref().unwrap();
    // 没有说过话的不写编号，它还打不开。
    assert!(m.about == "新会话" && rows[0].0.starts_with("当前工作") && rows.iter().map(|r| &*r.1).collect::<String>().contains("app-status-other"), "{rows:?}");
}

/// 上下文超出了窗口：状态行最右边的「压缩」点了同 `/compact`，左边的几个字还是打开 `/status`；忙的时候说为什么不行，压的时候不写它。
#[test]
fn the_button_of_a_stuck_session_compacts_it() {
    let _back = opt::Back;
    let (mut app, _fake) = after_running("app-stuck", r#"{"description":"第二条","command":"seq 1 2000"}"#, "回答😀".into());
    app.geo = Geo::of(80, 30);
    let over = |app: &mut App| {
        app.view.usage = footer::Usage { used: 5000, ..Default::default() };
        app.dirty = true;
        frame(app, 0, "");
        (app.compact_x, app.foot_y)
    };
    // 窗口有多大不知道的，没有这几个字。
    assert_eq!(over(&mut app).0, u16::MAX);
    app.core.window_is(4000);
    let (x, y) = over(&mut app);
    assert_eq!((app.geo.text_x + app.geo.text_w - x, app.usage_x < x), (4, true));
    // 停在上面的只亮它。
    rest(&mut app, (x, y));
    assert!(h(&app).lit == Spot::Compact && app.term.hand());
    rest(&mut app, (x - 1, y));
    assert!(h(&app).lit == Spot::Usage);
    click(&mut app, (x - 1, y));
    assert!(app.menu.take().is_some_and(|m| m.kind == Kind::Status));
    over(&mut app);
    let sid = app.view.sid;
    let folds = |app: &App| (0..app.core.log(sid).entries().len()).filter(|&n| app.core.log(sid).line(n).starts_with(br#"{"k":"compact""#)).count();
    assert_eq!(folds(&app), 0);
    click(&mut app, (x, y));
    assert!(app.menu.is_none() && app.toast.is_none(), "{}", toast(&app));
    assert!(app.core.compacting(sid) && over(&mut app).0 == u16::MAX, "正在压的时候不写");
    for n in 0.. {
        if !app.busy() && folds(&app) == 1 {
            break;
        }
        assert!(n < 2000, "没有压");
        frame(&mut app, 2, "压缩");
    }
    // 正在换到别的会话的时候不压，忙的时候也不压，和输入 `/compact` 一样。
    let (at, new) = (over(&mut app), app.core.new_session(&fsx::test_dir("app-stuck-2")).unwrap());
    app.next = Some(View::new(new));
    click(&mut app, at);
    assert_eq!((toast(&app), folds(&app)), (tx::SWITCHING.get(), 1));
    app.next = None;
    app.on_input(term::Input::Paste("再说一句".into()));
    app.on_input(term::Input::Key(Key::Enter, 0));
    let at = over(&mut app);
    assert!(app.busy());
    click(&mut app, at);
    assert_eq!(toast(&app), tx::TURN_RUNNING.get());
}

/// 选中的超过上限：一个字节都不写，只有提示；都是空白的不碰剪贴板，也不提示。按着的时候滚滚轮，接着选。
#[test]
fn a_selection_over_the_limit_or_of_blanks_leaves_the_clipboard_alone() {
    let (mut app, _fake) = after_a_turn("app-pick-big");
    app.view.bottom();
    frame(&mut app, 0, "");
    // 正文的第二行：滚到头，那里是你说的话，鼠标在它右边的空白上。
    let y = 2;
    mouse(&mut app, Act::Press, (30, y));
    mouse(&mut app, Act::Drag, (31, y));
    assert!(app.view.following() && app.view.still);
    for _ in 0..10 {
        app.on_input(term::Input::Wheel(-4));
        frame(&mut app, 0, "");
    }
    // 一共没有 1 MB，上限临时调成 0。
    let _back = opt::Back;
    opt::COPY_MAX_MB.set(0);
    mouse(&mut app, Act::Release, (31, y));
    assert!(!app.view.still);
    assert_eq!(clipped(), None);
    assert!(toast(&app).starts_with("内容超过 "), "{}", toast(&app));
    opt::COPY_MAX_MB.set(1);
    app.on_input(term::Input::Key(Key::Char('c'), CTRL));
    let all = clipped().unwrap();
    assert!(all.starts_with("Ran 2 commands · ") && all.matches("回答的一行😀").count() > 10, "{all}");
    app.toast = None;
    app.on_input(term::Input::Wheel(-100));
    frame(&mut app, 0, "");
    // 概要行末尾右边的空白，到它下面空着的一行。
    let head = line_of(&app, 1).unwrap();
    mouse(&mut app, Act::Press, (57, head));
    mouse(&mut app, Act::Drag, (20, head + 1));
    assert!(app.view.picked());
    mouse(&mut app, Act::Release, (20, head + 1));
    assert_eq!((clipped(), toast(&app)), (None, ""));
    // 末一行右边的空白上也按着拖了一格，还没有选到字，滚轮照样接着选。
    app.view.bottom();
    frame(&mut app, 0, "");
    let last = (0..app.body_h).rfind(|&y| app.view.at(y).is_some_and(|d| d.1 != u16::MAX)).unwrap() + 1;
    mouse(&mut app, Act::Press, (57, last));
    mouse(&mut app, Act::Drag, (58, last));
    app.on_input(term::Input::Wheel(-4));
    assert!(app.view.picked());
    mouse(&mut app, Act::Release, (58, last));
}

/// 几样默认一起写完，提示只有一条的位置：没有写成的留着，写成了的不盖掉它；别的会话里换好了不说，没有写成的照样说。
#[test]
fn a_default_that_could_not_be_written_is_never_covered_by_one_that_was() {
    let (mut app, _fake) = after_a_turn("app-kept");
    let dir = fsx::test_dir("app-kept-2");
    app.core.write_to(&dir);
    let (here, away) = (app.view.sid, app.core.new_session(&dir).unwrap());
    let bad = "已切换预设，但无法设为默认：";
    // 会话、默认换成哪一张、写的时候配置是不是坏的（不是 UTF-8）。
    for (all, said) in [
        (vec![(here, "bare", false)], "已切换并设为默认：无功能"),
        (vec![(here, "full", true), (here, "bare", false)], bad),
        (vec![(here, "full", false), (away, "bare", true)], bad),
        (vec![(away, "full", true), (here, "bare", false)], bad),
        (vec![(away, "bare", false)], ""),
    ] {
        app.toast = None;
        for &(sid, name, broken) in &all {
            let path = dir.join("config.toml");
            disk::task(Box::new(move || std::fs::write(path, if broken { b"# \xff\n" } else { &b""[..] }).unwrap()));
            app.core.set_preset(sid, name, true, &mut app.lp);
        }
        disk::wait();
        app.kept();
        assert!(toast(&app).starts_with(said) && toast(&app).is_empty() == said.is_empty() && !app.core.keeping(), "{said}：{}", toast(&app));
    }
}

/// `/preset` 里删除一张要按两次 `d`：头一次的提示停着，按了别的键就不算；删掉了还停在原来那一行，那一张不见了，别的配置不变。内置的不能编辑、
/// 不能删除。删不掉的说原因，那一张还在。
#[test]
fn a_preset_is_deleted_only_when_asked_twice() {
    let _back = opt::Back;
    let (mut app, _fake) = after_a_turn("app-drop");
    let dir = fsx::test_dir("app-drop-2");
    app.core.write_to(&dir);
    let path = dir.join("config.toml");
    let rest = "# 我的😀\n[presets.乙]\nunlisted = \"on\"\n";
    let all = format!("[sessions]\ndefault = \"甲\"\n[presets.甲]\nunlisted = \"off\"\n{rest}");
    std::fs::write(&path, &all).unwrap();
    let press = |app: &mut App, keys: &str| {
        for c in keys.chars() {
            app.on_input(term::Input::Key(Key::Char(c), 0));
        }
        let m = app.menu.as_ref().unwrap();
        (m.sel, m.key().to_owned(), toast(app).to_owned())
    };
    let is = |sel, key: &str, said: &str| (sel, key.to_owned(), said.to_owned());
    app.preset("");
    // 停在会话正在用的那一张；自己的照名字排，到头停住。
    assert_eq!(press(&mut app, ""), is(0, "full", ""));
    assert_eq!(press(&mut app, "kd"), is(0, "full", "无法删除内置预设"));
    assert_eq!(press(&mut app, "je"), is(1, "bare", "无法编辑内置预设"));
    let asked = "再按一次 d 删除「甲」";
    assert_eq!(press(&mut app, "jjjd"), is(3, "甲", asked));
    // 停到人动键盘；按了别的键就不算，配置没有变。
    assert!(app.held);
    assert_eq!(press(&mut app, "k"), is(2, "乙", ""));
    assert_eq!(press(&mut app, "jd"), is(3, "甲", asked));
    disk::wait();
    assert_eq!(std::fs::read_to_string(&path).unwrap(), all);
    // 硬盘还没有写，提示出来的时候那一行已经没有了，它是最后一张，停在前面一张；写完了什么都不动，接着删下一张的头一次按键也算数。
    let stuck = disk::tests::stall();
    assert_eq!(press(&mut app, "d"), is(2, "乙", "已删除「甲」"));
    assert!(app.menu.as_ref().unwrap().named("甲").is_none() && std::fs::read_to_string(&path).unwrap() == all);
    assert_eq!(press(&mut app, "d"), is(2, "乙", "再按一次 d 删除「乙」"));
    drop(stuck);
    disk::wait();
    app.kept();
    assert_eq!(std::fs::read_to_string(&path).unwrap(), format!("[sessions]\n{rest}"));
    assert_eq!(press(&mut app, "d"), is(1, "bare", "已删除「乙」"));
    disk::wait();
    app.kept();
    // 后面还有的停在原来那一行，后面一张顶上来。没有删成的回到列表里，人没有动过的停在它上面，移到别处了的不拉回来。
    std::fs::write(&path, &all).unwrap();
    let mut mode = std::fs::metadata(&path).unwrap().permissions();
    mode.set_readonly(true);
    std::fs::set_permissions(&path, mode).unwrap();
    app.relist(true);
    assert_eq!(press(&mut app, "d"), is(2, "乙", "再按一次 d 删除「乙」"));
    assert_eq!(press(&mut app, "d"), is(2, "甲", "已删除「乙」"));
    disk::wait();
    app.kept();
    let (sel, key, said) = press(&mut app, "");
    assert!((sel, &*key) == (2, "乙") && said.starts_with("无法删除："), "{sel} {key} {said}");
    for (keys, sel, key) in [("k", 1, "bare"), ("kj", 3, "甲"), ("d", 3, "甲")] {
        app.menu.as_mut().unwrap().sel = 2;
        assert_eq!(press(&mut app, "dd"), is(2, "甲", "已删除「乙」"));
        press(&mut app, keys);
        disk::wait();
        app.kept();
        let (at, now, said) = press(&mut app, "");
        assert!((at, &*now) == (sel, key) && said.starts_with("无法删除："), "{keys}：{at} {now} {said}");
    }
    assert_eq!(std::fs::read_to_string(&path).unwrap(), all);
    // 另一个窗口里刚建的一张：不是在这里建的，不跳过去；配置程序关了以后多出来的才是。
    let mut mode = std::fs::metadata(&path).unwrap().permissions();
    mode.set_readonly(false);
    std::fs::set_permissions(&path, mode).unwrap();
    for (made, sel, key) in [(false, 4, "甲"), (true, 2, "丁")] {
        std::fs::write(&path, &all).unwrap();
        app.relist(false);
        app.menu.as_mut().unwrap().sel = 3;
        std::fs::write(&path, format!("{all}[presets.丁]\nunlisted = \"on\"\n")).unwrap();
        app.relist(made);
        let (at, now, _) = press(&mut app, "");
        assert_eq!((at, &*now), (sel, key), "{made}");
    }
}

/// 按着拖的时候鼠标抖回了按下的那一格：已经选到了字的，滚轮照样接着选。
#[test]
fn the_wheel_goes_on_picking_back_where_it_was_pressed() {
    let (mut app, _fake) = after_a_turn("app-pick-back");
    app.view.bottom();
    frame(&mut app, 0, "");
    let y = 6;
    mouse(&mut app, Act::Press, (12, y));
    mouse(&mut app, Act::Drag, (13, y));
    app.on_input(term::Input::Wheel(-4));
    frame(&mut app, 0, "");
    mouse(&mut app, Act::Drag, (12, y));
    assert!(app.view.picked());
    let was = app.view.sel;
    app.on_input(term::Input::Wheel(-4));
    frame(&mut app, 0, "");
    assert_ne!(app.view.sel, was, "滚了，选中的没有跟着");
    mouse(&mut app, Act::Release, (12, y));
}

/// 命令列表里只打了一半的 `/loop`，Enter 是补全，等人往后写；打全了的才办。开着的时候再开，提示一句，正文里那一行要等下一次请求。
#[test]
fn enter_on_a_half_typed_loop_only_completes_it() {
    let (mut app, fake) = after_a_turn("app-loop");
    let asked = fake.bodies().len();
    let enter = |app: &mut App, keys: &str| {
        app.toast = None;
        keys.chars().for_each(|c| app.on_input(term::Input::Key(Key::Char(c), 0)));
        app.on_input(term::Input::Key(Key::Enter, 0));
    };
    let next = |app: &App| app.core.standing(app.view.sid).1;
    enter(&mut app, "/lo");
    assert_eq!((app.input.text(), app.menu.is_none(), app.busy(), next(&app)), ("/loop ", true, false, None));
    enter(&mut app, "off");
    assert_eq!((toast(&app), app.input.text()), ("没有运行中的循环", ""));
    enter(&mut app, "/loop 5m");
    assert_eq!((toast(&app), app.busy()), ("请在间隔后输入要做的事", false));
    // 假模型从第三次起一直不回：开了就一直在忙。
    enter(&mut app, "/loop 5m 看看😀");
    assert!(toast(&app).is_empty() && app.busy() && next(&app).is_some());
    let said = app.core.log(app.view.sid).entries().iter().rfind(|e| e.kind == log::USER).unwrap().flags;
    assert_eq!(log::said_in(said), "typed");
    enter(&mut app, "/loop");
    assert_eq!((toast(&app), next(&app)), ("循环已开始", Some(0)));
    enter(&mut app, "/loop off");
    assert_eq!((toast(&app), next(&app)), ("", None));
    while fake.bodies().len() == asked {
        frame(&mut app, 2, "");
    }
    assert_eq!(fake.bodies().len(), asked + 1);
}

/// 列表里的几行，去掉两边的框；窗口宽 `w`。上下各空着一行。
fn listed_rows(m: &Menu, w: u16) -> Vec<String> {
    let (high, mut line) = (m.height(20), Line::new());
    (2..high - 2)
        .filter_map(|r| {
            m.draw(&Geo::of(w, 20), r, high, &mut line);
            // 短编号每次都不一样，不要；窗口窄了没有它。
            let (name, rest) = line.text.split_once("  #").map_or((&*line.text, ""), |(name, rest)| (name, &rest[8..]));
            let row = [name, rest].concat().trim_matches([' ', '│']).to_string();
            (!row.is_empty()).then_some(row)
        })
        .collect()
}

/// 会话列表开着的时候跟着几个会话的动静变：有回合在跑的、只有后台命令在跑的都转圈，当前的那一个也是；停了当场换成圆点，打开看过就没有了。
/// 没有转着圈的就不再醒。
#[test]
fn the_session_list_follows_what_the_sessions_do_while_it_is_open() {
    let fake = serve(|_, n| match n {
        2 => {
            let args = r#"{"description":"一直开着","command":"sleep 60","run_in_background":true}"#;
            let body = format!("data: {}\n\ndata: {}\n\n", call(0, "shell", args), r#"{"choices":[{"delta":{},"finish_reason":"stop"}]}"#);
            Reply { parts: vec![format!("HTTP/1.1 200 OK\r\n\r\n{body}").into_bytes()], gap_ms: 0, hold: false }
        }
        0 | 3 => answer(4),
        _ => answer(1),
    });
    let dir = fsx::test_dir("app-live");
    let mut core = Core::at(dir.join("data"), fake.url());
    let first = core.new_session(&dir).unwrap();
    let mut app = App::new(core, Loop::new(), Term::none(), first, &dir);
    app.input = Input::default(); // 不碰真的输入历史
    app.geo = Geo::of(80, 24);
    app.scr.reset(80, 24);
    let say = |app: &mut App, text: &str| {
        app.on_input(term::Input::Paste(text.into()));
        app.on_input(term::Input::Key(Key::Enter, 0));
        app.view.sid
    };
    let rows = |app: &App| listed_rows(app.menu.as_ref().unwrap(), 80);
    let spun = |l: &str, app: &App| l.starts_with(words::nth_char(tx::SPINNER, app.menu.as_ref().unwrap().frame));
    let open = |app: &mut App, title: &str| {
        let m = app.menu.as_mut().unwrap();
        m.sel = m.named(title).unwrap();
        app.on_input(term::Input::Key(Key::Enter, 0));
    };
    say(&mut app, "头一个，说完了😀");
    while app.busy() {
        frame(&mut app, 2, "");
    }
    say(&mut app, "/new");
    let second = say(&mut app, "第二个，还在说😀");
    while app.core.pending_len(second, true) == 0 {
        frame(&mut app, 2, "");
    }
    say(&mut app, "/new");
    let third = say(&mut app, "第三个，只有后台命令😀");
    while app.busy() {
        frame(&mut app, 2, "");
    }
    open_list(&mut app);
    let got = rows(&app);
    // 照最后有过动静的先后。
    assert!(got.len() == 3 && spun(&got[0], &app) && got[0].ends_with("第三个，只有后台命令😀"), "{got:?}");
    assert!(spun(&got[1], &app) && got[1].contains("第二个") && got[1].ends_with("在后台运行中 · 刚才"), "{got:?}");
    assert!(got[2].starts_with("头一个") && got[2].ends_with("在后台 · 刚才"), "{got:?}");
    // 当前的会话空闲着，也一直转。
    let (was, drawn) = (app.beat(false).0, app.scr.frames);
    while app.beat(false).0 < was + 3 {
        frame(&mut app, 200, "");
    }
    assert!(app.scr.frames >= drawn + 3 && spun(&rows(&app)[1], &app));
    app.menu = None;
    say(&mut app, "/new");
    open_list(&mut app);
    assert!(rows(&app).iter().all(|l| l.contains("在后台运行中") == !l.contains("头一个")), "{:?}", rows(&app));
    // 停下来的当场换成圆点；都停了就不再醒。
    app.core.cancel(second, &mut app.lp);
    while app.core.busy(second) {
        frame(&mut app, 2, "");
    }
    let dots = |app: &App| rows(app).iter().filter(|l| l.starts_with('●') && l.contains("已完成 · ")).count();
    assert_eq!((dots(&app), app.lp.armed(T_TICK)), (1, true), "{:?}", rows(&app));
    app.core.stop(third, &mut app.lp);
    while app.core.works(third) {
        frame(&mut app, 2, "");
    }
    // 停下以后照盘上的再列一次，盘慢的时候晚一点才画：等到连着三拍都不画，一直画的过不去。
    let still = (0..50).any(|_| {
        let was = app.scr.frames;
        (0..3).for_each(|_| frame(&mut app, opt::TICK_MS.get() as u64, ""));
        app.scr.frames == was
    });
    assert_eq!((dots(&app), app.lp.armed(T_TICK), still), (2, false, true), "{:?}", rows(&app));
    // 看过的没有圆点了，它是当前的那一个，写箭头；又切走，什么都没有。
    open(&mut app, "第二个，还在说😀");
    assert_eq!(app.view.sid, second);
    open_list(&mut app);
    let got = rows(&app);
    assert!(got[1].starts_with("❱ 第二个，还在说😀") && got[1].ends_with('😀') && dots(&app) == 1, "{got:?}");
    open(&mut app, "头一个，说完了😀");
    open_list(&mut app);
    assert!(rows(&app).iter().any(|l| l.starts_with("第二个") && l.ends_with("在后台 · 刚才")) && dots(&app) == 1, "{:?}", rows(&app));
    app.menu = None;
    // 正在回答的是当前的那一个：转圈盖住箭头。
    say(&mut app, "再说一句");
    open_list(&mut app);
    assert!(app.busy() && spun(&rows(&app)[0], &app) && rows(&app)[0].ends_with("头一个，说完了😀"), "{:?}", rows(&app));
}

/// 会话列表里，过一会儿自己还会跑的（循环、定时触发）右边最前面有图标，窗口窄了也写全，再窄先裁掉的是它后面的字；停掉的没有。
#[test]
fn the_session_list_marks_those_that_will_go_on_by_themselves() {
    let (mut app, _fake) = after_a_turn("app-wakes");
    let first = app.view.sid;
    let say = |app: &mut App, text: &str| {
        app.on_input(term::Input::Paste(text.into()));
        app.on_input(term::Input::Key(Key::Enter, 0));
    };
    let listed = |app: &mut App, w: u16| {
        open_list(app);
        listed_rows(&app.menu.take().unwrap(), w).join("\n")
    };
    // 假模型从第三次起一直不回：开了就一直在忙。
    say(&mut app, "/new");
    say(&mut app, "/loop 5m 看看 CI 有没有跑完，跑完了把结果写进日志，结尾是表情😀");
    say(&mut app, "/new");
    let wide = listed(&mut app, 100);
    assert_eq!((wide.lines().count(), wide.matches('◷').count()), (2, 1), "{wide}");
    // 两个会话差不到一毫秒，谁在前面不一定。
    assert!(wide.lines().any(|l| l.contains("/loop 5m") && l.ends_with("  ◷ 在后台运行中 · 刚才")) && wide.lines().any(|l| l.contains("说一句") && l.ends_with("  在后台 · 刚才")), "{wide}");
    let narrow = listed(&mut app, 40);
    assert!(narrow.lines().any(|l| l.contains("/loop") && l.ends_with("◷ 在后台运行中 · 刚才")), "{narrow}");
    let narrow = listed(&mut app, 30);
    assert!(narrow.lines().any(|l| l.contains("/loop") && l.ends_with("◷ 在后台运行…")), "{narrow}");
    app.core.repeat(first, "5m 看看", &mut app.lp).unwrap();
    assert_eq!(listed(&mut app, 40).matches('◷').count(), 2);
    app.core.stop(first, &mut app.lp);
    assert_eq!(listed(&mut app, 40).matches('◷').count(), 1);
}

#[path = "app_path_tests.rs"]
mod path;

#[path = "app_jump_tests.rs"]
mod jumps;

#[path = "app_clip_tests.rs"]
mod clip;

#[path = "app_list_tests.rs"]
mod lists;

#[path = "app_roll_tests.rs"]
mod rolls;

/// 打一行字按回车，写盘的都写完。
fn settled(app: &mut App, text: &str) {
    app.on_input(term::Input::Paste(text.into()));
    app.on_input(term::Input::Key(Key::Enter, 0));
    crate::base::disk::wait();
    app.on_core(Event { token: ev::LANDED });
}

/// `/rename`：起名字、不要名字、怎么用、太长的、还没有说过话的、写不成的，各说一句；会话列表里跟着变。
#[test]
fn renaming_a_session_says_what_happened() {
    let _back = opt::Back;
    let (mut app, _fake) = after_a_turn("app-rename");
    let sid = app.view.sid;
    let ren = |app: &mut App, name: &str| {
        app.toast = None;
        settled(app, &["/rename", name].concat());
        assert!(app.input.is_empty() && told(app).chars().count() < 60, "{}", told(app));
        (told(app).to_string(), app.core.title(sid).to_string())
    };
    let is = |a: &str, b: &str| (a.to_string(), b.to_string());
    let usage = "用法：/rename <新名字>，/rename - 清除标题";
    assert_eq!(ren(&mut app, ""), is(usage, "说一句"));
    assert_eq!(ren(&mut app, "  \u{202e} \n"), is(usage, "说一句"), "洗掉以后什么都不剩");
    assert_eq!(ren(&mut app, " 迁移\n 数据库\t😀 "), is("已改名：迁移  数据库    😀", "迁移  数据库    😀"));
    open_list(&mut app);
    assert_eq!(app.menu.take().unwrap().named("迁移  数据库    😀"), Some(0));
    opt::NAME_CHARS.set(5);
    assert_eq!(ren(&mut app, " 六个字的名字"), is("标题最多 5 个字", "迁移  数据库    😀"));
    assert_eq!(ren(&mut app, " 五个字的名"), is("已改名：五个字的名", "五个字的名"));
    // 写不成。
    let meta = app.cwd.join("data/sessions").join(app.core.id(sid)).join("meta.json");
    std::fs::remove_file(&meta).unwrap();
    std::fs::create_dir(&meta).unwrap();
    assert_eq!(ren(&mut app, " 甲"), is("更改标题失败：是目录，不是文件", "五个字的名"));
    std::fs::remove_dir(&meta).unwrap();
    assert_eq!(ren(&mut app, " -"), is("已清除标题", "说一句"));
    // 还没有说过话的。
    settled(&mut app, "/new");
    settled(&mut app, "/rename 乙");
    assert_eq!((told(&app), app.core.title(app.view.sid)), ("会话尚未创建，无法重命名", ""));
}

/// 盘上有 `n` 个会话的，`/sessions` 打开着。第 `i` 个的标题是「第 i 个」，越靠后越旧。
fn with_sessions(name: &str, n: usize) -> (App, PathBuf) {
    let dir = fsx::test_dir(name);
    for i in 0..n {
        let at = dir.join("data/sessions").join(id_of(i));
        std::fs::create_dir_all(&at).unwrap();
        std::fs::write(at.join("log.jsonl"), format!("{{\"k\":\"user\",\"text\":\"第 {i} 个\",\"at\":1766233800000}}\n")).unwrap();
        std::fs::write(at.join("meta.json"), format!("{{\"preview\":\"第 {i} 个\",\"updated\":{}}}\n", 1766233800000 - i as u64 * 100_000)).unwrap();
    }
    let mut core = Core::at(dir.join("data"), String::new());
    let sid = core.new_session(&dir).unwrap();
    let mut app = App::new(core, Loop::new(), Term::none(), sid, &dir);
    app.input = Input::default(); // 不碰真的输入历史
    app.geo = Geo::of(60, 30);
    app.scr.reset(60, 30);
    open_list(&mut app);
    (app, dir.join("data/sessions"))
}

fn id_of(i: usize) -> String {
    format!("019b3bbc-fd40-7000-8000-{i:012}")
}

fn open_list(app: &mut App) {
    app.on_input(term::Input::Paste("/sessions".into()));
    app.on_input(term::Input::Key(Key::Enter, 0));
    while app.look.is_some() {
        frame(app, 1, "");
    }
}

/// 让给了别的窗口的会话，当场不再记着：它的位子给了下一个（新的、打开的、派出去的子代理），那一个不带着它的开始时刻、「还没有看过」。
#[test]
fn what_is_known_of_a_session_goes_with_it_to_another_window() {
    let (mut app, _) = with_sessions("app-give", 3);
    app.menu = None;
    let [s, here] = [1, 2].map(|i| {
        enter(&mut app, &format!("/sessions 第 {i} 个"));
        while app.look.is_some() || app.next.is_some() {
            frame(&mut app, 1, "");
        }
        assert_eq!(app.core.id(app.view.sid), id_of(i));
        app.view.sid
    });
    app.began.extend([(s, 7), (here, 8)]);
    // 门是写盘的线程开的。
    crate::base::disk::wait();
    let line = app.core.beg(&id_of(1)).unwrap();
    while sys::ready(sys::raw(&line), false, 0) == 0 {
        assert!(app.began.len() == 2 || !app.core.seated(s));
        frame(&mut app, 1, "");
    }
    assert_eq!((Core::begged(&line), app.began), (Ok([0, 0]), vec![(here, 8)]));
}

/// 日志还锁着，那边却没有人在听（正在退出）、问了没有答就断开（先给了别人）：隔一会儿自己再试，放开了就打开，不说「已在其他窗口打开」。起来时
/// （`--resume`）也是。
#[test]
fn a_session_in_a_closing_window_opens_as_soon_as_it_is_let_go() {
    let _back = opt::Back;
    opt::HANDOVER_MS.set(60_000);
    for cut in [false, true] {
        let (mut app, root) = with_sessions(&format!("app-closing-{cut}"), 3);
        app.menu = None;
        // 至少过三百毫秒，`seen`（这边已经画过等着的样子）、有人听着的还被请过两次放手，才放开；交回被请了几次。
        let closing = |i: usize, seen: &Arc<AtomicBool>| {
            let seen = seen.clone();
            let at = root.join(id_of(i));
            let log = std::fs::File::open(at.join("log.jsonl")).unwrap();
            fsx::lock(&log).unwrap();
            let ear = cut.then(|| sys::own(sys::listen(&at)));
            std::thread::spawn(move || {
                let (mut n, end) = (0, fmt::mono_ms() + 300);
                while fmt::mono_ms() < end || !seen.load(Relaxed) || cut && n < 2 {
                    let on = ear.as_ref().map_or(-1, sys::raw);
                    if sys::ready(on, false, 5) > 0 && let Ok((line, _)) = sys::accept(on) {
                        let mut buf = [0; 128];
                        sys::ready(sys::raw(&line), false, 1000);
                        let got = sys::recv(sys::raw(&line), &mut buf).max(0) as usize;
                        match std::str::from_utf8(&buf[..got]).unwrap() {
                            said if said.contains("_yujian/handover") => n += 1,
                            "" => {}
                            _ => _ = sys::send(sys::raw(&line), b"{\"jsonrpc\":\"2.0\",\"id\":1,\"error\":{\"code\":1,\"message\":\"\"}}\n"),
                        }
                    }
                }
                drop((log, ear));
                n
            })
        };
        let seen = Arc::new(AtomicBool::new(false));
        let there = closing(1, &seen);
        enter(&mut app, "/sessions 第 1 个");
        let mut asking = 0;
        while app.core.id(app.view.sid) != id_of(1) {
            frame(&mut app, 1, "");
            asking += (app.asking() && app.waiting() == Some(tx::SWITCHING.get())) as u32;
            seen.store(asking > 1, Relaxed);
            assert!(!told(&app).contains("其他窗口"), "{}", told(&app));
        }
        let n = there.join().unwrap();
        assert!(asking > 1 && if cut { n > 1 } else { n == 0 }, "{cut} {asking} {n}");
        let there = closing(2, &seen);
        let mut moved = None;
        let sid = super::handover::resume(&mut app.core, Some(&id_of(2)), None, true, &mut app.lp, &mut moved);
        assert_eq!((app.core.id(sid.unwrap()), moved), (&*id_of(2), None));
        assert_eq!(there.join().unwrap() > 1, cut);
    }
}

/// `--continue`：最近的那一个在别的窗口的后台。那边放开它的时候，自己眼前的那一个正好记下了更新的时刻：打开的还是请来的那一个。
#[test]
fn continuing_opens_the_one_that_was_asked_for() {
    let _back = opt::Back;
    opt::HANDOVER_MS.set(2_000);
    let (mut app, root) = with_sessions("app-continue", 3);
    app.menu = None;
    let lock = |i: usize| {
        let at = root.join(id_of(i));
        let log = std::fs::File::open(at.join("log.jsonl")).unwrap();
        fsx::lock(&log).unwrap();
        (log, sys::own(sys::listen(&at)))
    };
    let (a, b) = (lock(0), lock(1));
    let meta = root.join(id_of(1)).join("meta.json");
    let there = std::thread::spawn(move || {
        let ear = sys::raw(&a.1);
        loop {
            sys::ready(ear, false, 5000);
            let Ok((line, _)) = sys::accept(ear) else { return };
            let mut buf = [0; 128];
            sys::ready(sys::raw(&line), false, 1000);
            let n = sys::recv(sys::raw(&line), &mut buf).max(0) as usize;
            if std::str::from_utf8(&buf[..n]).unwrap().contains("handover") {
                std::fs::write(&meta, "{\"preview\":\"第 1 个\",\"updated\":1999999999999}\n").unwrap();
                drop(a.0);
                sys::send(sys::raw(&line), b"{\"jsonrpc\":\"2.0\",\"id\":1,\"result\":{\"jobs\":0,\"agents\":0}}\n");
                return;
            }
            sys::send(sys::raw(&line), b"{\"jsonrpc\":\"2.0\",\"id\":1,\"error\":{\"code\":1,\"message\":\"\"}}\n");
        }
    });
    let mut moved = None;
    let sid = super::handover::resume(&mut app.core, None, None, true, &mut app.lp, &mut moved);
    there.join().unwrap();
    assert_eq!((sid.map(|s| app.core.id(s).to_owned()), moved), (Ok(id_of(0)), Some([0, 0])));
    drop(b);
}

/// 日志一直锁着、又没有人在听的，等够 `tui.handover_ms` 说开在别的窗口里，不一直试下去；人留在原来的会话里。
#[test]
fn a_session_that_is_never_let_go_is_given_up_on() {
    let _back = opt::Back;
    opt::HANDOVER_MS.set(200);
    let (mut app, root) = with_sessions("app-never", 3);
    app.menu = None;
    let log = std::fs::File::open(root.join(id_of(1)).join("log.jsonl")).unwrap();
    fsx::lock(&log).unwrap();
    let t0 = fmt::mono_ms();
    enter(&mut app, "/sessions 第 1 个");
    while !told(&app).contains("其他窗口") {
        assert!(fmt::mono_ms() - t0 < 10_000);
        frame(&mut app, 1, "");
    }
    assert!(fmt::mono_ms() - t0 >= 200 && !app.asking() && app.core.id(app.view.sid) != id_of(1));
}

/// 旧版开着的（锁着 `lock`，不锁日志）不会放手：当场就说开在别的窗口里，不等 `tui.handover_ms`。起来时（`--resume`、`--continue`）也是。
#[test]
fn a_session_open_in_an_older_version_is_not_waited_for() {
    let _back = opt::Back;
    opt::HANDOVER_MS.set(60_000);
    let (mut app, root) = with_sessions("app-older", 3);
    app.menu = None;
    let theirs: Vec<_> = [0, 1].map(|i| std::fs::File::create(root.join(id_of(i)).join("lock")).unwrap()).into();
    theirs.iter().for_each(|f| fsx::lock(f).unwrap());
    let t0 = fmt::mono_ms();
    enter(&mut app, "/sessions 第 1 个");
    while !told(&app).contains("其他窗口") {
        assert!(fmt::mono_ms() - t0 < 30_000);
        frame(&mut app, 1, "");
    }
    assert!(!app.asking() && app.core.id(app.view.sid) != id_of(1));
    for id in [Some(id_of(1)), None] {
        let got = super::handover::resume(&mut app.core, id.as_deref(), None, true, &mut app.lp, &mut None);
        assert_eq!(got.err(), Some(crate::core::acp::ELSEWHERE));
    }
    assert!(fmt::mono_ms() - t0 < 30_000);
}

/// 请了放手、还没有回音的时候又新建了会话、选了别的、再选了一遍的：前一条连接断开，那边看得到；断开的不留在事件循环里，不会一直把程序叫醒。
#[test]
fn one_no_longer_waited_for_is_let_go_of() {
    let _back = opt::Back;
    opt::HANDOVER_MS.set(60_000);
    for (how, still) in [("/new", false), ("/sessions 第 2 个", false), ("/sessions 第 1 个", true), ("", true)] {
        let (mut app, root) = with_sessions("app-let-go", 3);
        app.menu = None;
        let at = root.join(id_of(1));
        let log = std::fs::File::open(at.join("log.jsonl")).unwrap();
        fsx::lock(&log).unwrap();
        let ear = sys::own(sys::listen(&at));
        // 连着没有断开的有几条。
        let lines = || std::iter::from_fn(|| sys::accept(sys::raw(&ear)).ok()).map(|l| l.0).collect::<Vec<_>>();
        let on = |l: &sys::Pipe| {
            let mut buf = [0; 256];
            sys::recv(sys::raw(l), &mut buf);
            sys::recv(sys::raw(l), &mut buf) != 0
        };
        // 应当是 `n` 条。别的测试正好在起命令的话，那个子进程换成命令以前也拿着这里的描述符，断开的过一会儿才看得出来：不对就再数。
        let left = |ls: &[sys::Pipe], n: usize| {
            let count = || ls.iter().filter(|l| on(l)).count();
            for _ in 0..200 {
                if count() == n {
                    break;
                }
                std::thread::sleep(std::time::Duration::from_millis(10));
            }
            count()
        };
        enter(&mut app, "/sessions 第 1 个");
        while !app.asking() {
            frame(&mut app, 1, "");
        }
        let first = lines();
        assert_eq!(left(&first, 1), 1);
        if how.is_empty() {
            // 列着会话的时候：删掉了当前的那一个，换过去的就是它。
            app.core.list();
            app.go(&id_of(1));
        } else {
            enter(&mut app, how);
        }
        while app.look.is_some() || app.next.is_some() {
            frame(&mut app, 1, "");
        }
        frame(&mut app, 1, "");
        let then = lines();
        assert_eq!([left(&first, 0), left(&then, still as usize)], [0, still as usize], "{how}");
        assert_eq!(app.asking(), still, "{how}");
        let mut events = Vec::new();
        [T_TICK, T_IDLE, T_TOAST].iter().for_each(|t| app.lp.timer_del(*t));
        app.lp.timer(30, T_FRAME);
        app.lp.wait(&mut events);
        assert!(events.iter().all(|e| e.token == T_FRAME), "{how}");
        // 正在读一个的时候改选了它：读完了也不换到那一个去。
        let (was, long) = (app.view.sid, root.join(id_of(0)).join("log.jsonl"));
        std::fs::write(&long, std::fs::read_to_string(&long).unwrap().repeat(20_000)).unwrap();
        app.go(&id_of(0));
        let reading = app.next.as_ref().unwrap().sid;
        assert!(!app.asking());
        app.go(&id_of(1));
        assert!(app.core.loading(reading));
        while app.core.loading(reading) {
            frame(&mut app, 1, "");
        }
        frame(&mut app, 1, "");
        assert!(app.asking() && app.next.is_none() && app.view.sid == was, "{how}");
        // 改选以后，那一个就只是留在后台的：别的窗口要得到它。
        crate::base::disk::wait();
        let line = app.core.beg(&id_of(0)).unwrap();
        while sys::ready(sys::raw(&line), false, 0) == 0 {
            frame(&mut app, 1, "");
        }
        assert_eq!(Core::begged(&line), Ok([0, 0]), "{how}");
    }
}

/// `/sessions` 后面写标题、短编号：正好说的是一个，直接切过去，不打开列表，等的时候打了字也切；对不上、对上几个的，打开列表拿它搜索。
#[test]
fn a_session_can_be_named_right_after_the_command() {
    let _back = opt::Back;
    let (mut app, _) = with_sessions("app-named", 12);
    app.menu = None;
    let here = app.view.sid;
    let list = |app: &mut App, word: &str, draft: &str| {
        app.toast = None;
        app.on_input(term::Input::Paste(format!("/sessions {word}")));
        app.on_input(term::Input::Key(Key::Enter, 0));
        app.on_input(term::Input::Paste(draft.into()));
        while app.look.is_some() || app.next.is_some() {
            frame(app, 1, "");
        }
        app.menu.take().map(|m| (m.typed.clone(), m.is_empty(), m.typing))
    };
    for (word, i) in [("第 3 个", 3), ("第5个", 5), ("#00000007", 7), ("00000008", 8), (&*id_of(9), 9)] {
        assert_eq!(list(&mut app, word, ""), None, "{word}");
        assert_eq!((app.core.id(app.view.sid), told(&app)), (&*id_of(i), ""), "{word}");
    }
    // 说的就是当前的；等的时候打了字。
    let sid = app.view.sid;
    assert_eq!((list(&mut app, "第 9 个", ""), app.view.sid), (None, sid));
    assert_eq!((list(&mut app, "第 1 个", "半句"), app.core.id(app.view.sid)), (None, &*id_of(1)));
    assert_eq!(app.input.text(), "半句");
    app.input.clear();
    let sid = app.view.sid;
    for (word, none) in [("第", false), ("0000", false), ("没有这个\n会话", true), ("#0", false)] {
        let (typed, empty, typing) = list(&mut app, word, "").unwrap();
        assert_eq!((typed, empty, typing, app.view.sid), (word.replace('\n', " "), none, false, sid), "{word}");
    }
    assert_eq!(list(&mut app, "第", "半句"), None, "又打了字的不打开");
    app.input.clear();
    // 接着的 `/sessions` 后面没写，照常打开。
    assert_eq!(list(&mut app, "", ""), Some((String::new(), false, false)));
    assert!(app.view.sid != here);
}

/// 说一句、打一条命令，等它办完。
fn settle(app: &mut App, text: &str) {
    settled(app, text);
    while app.look.is_some() || app.busy() || app.next.is_some() || app.core.loading(app.view.sid) {
        frame(app, 2, text);
    }
}

/// 约下的定时、循环没有随着会话重开恢复：换过去就说一声，说的和下一句话后面写的一样，留到按下一个键；还挂着的、已经告诉过 AI 的不说。从别的窗口移来的
/// 也先说它；没有这些可说的，才说移来了、停掉了几个，原来的提示让开。
#[test]
fn a_wakeup_lost_with_the_last_window_is_told_on_the_way_in() {
    let wake = r#"{"delay_seconds":900,"prompt":"到点😀","reason":"等着"}"#;
    for (first, lost) in [("等一等", "定时触发已停止 · mi 已退出"), ("/loop 9m 看看😀", "循环已停止 · mi 已退出 · 输入 /loop 重新开始")] {
        let looped = first.starts_with('/');
        let fake = serve(move |_, n| {
            let first = if n == 0 && !looped { call(0, "schedule_wakeup", wake) } else { r#"{"choices":[{"delta":{"content":"好"}}]}"#.into() };
            let over = r#"{"choices":[{"delta":{},"finish_reason":"stop"}]}"#;
            Reply { parts: vec![format!("HTTP/1.1 200 OK\r\n\r\ndata: {first}\n\ndata: {over}\n\n").into_bytes()], gap_ms: 0, hold: false }
        });
        let dir = fsx::test_dir(if looped { "app-loop-lost" } else { "app-wake-lost" });
        let open = || {
            let mut core = Core::at(dir.join("data"), fake.url());
            let sid = core.new_session(&dir).unwrap();
            let mut app = App::new(core, Loop::new(), Term::none(), sid, &dir);
            app.input = Input::default(); // 不碰真的输入历史
            app.geo = Geo::of(60, 20);
            app.scr.reset(60, 20);
            app
        };
        let mut app = open();
        settle(&mut app, first);
        assert!(app.core.standing(app.view.sid).1.is_some());
        let id = app.core.id(app.view.sid).to_owned();
        let back = format!("/sessions {id}");
        app.toast = None;
        settle(&mut app, "/new");
        settle(&mut app, &back);
        assert_eq!((app.core.id(app.view.sid), told(&app)), (&*id, ""), "还挂着");
        drop(app);
        let bring = |app: &mut App| {
            app.say("原来的提示", false);
            let sid = app.core.load_session(&id, &mut app.lp).unwrap();
            app.bring(sid, [1, 2]);
        };
        for taken in [false, false, true] {
            let mut app = open();
            if taken { bring(&mut app) } else { settle(&mut app, &back) }
            assert_eq!((app.core.id(app.view.sid), told(&app), app.held), (&*id, lost, true));
            press(&mut app, 'a');
            assert_eq!(told(&app), "");
        }
        let mut app = open();
        settle(&mut app, &back);
        settle(&mut app, "接着说，结尾是中文");
        drop(app);
        let mut app = open();
        settle(&mut app, &back);
        assert_eq!((app.core.id(app.view.sid), told(&app)), (&*id, ""), "告诉过 AI 了");
        drop(app);
        // 正编辑着原来那个会话的上一条的，也说这一句；字留着，不编辑了。
        for edits in [false, true] {
            let mut app = open();
            if edits {
                app.input.replace("改到一半😀");
                app.input.editing = Some((app.view.sid, (0, 0)));
            }
            bring(&mut app);
            assert_eq!((app.core.id(app.view.sid), told(&app)), (&*id, "会话已从其他窗口移到这里，1 个后台命令、2 个子代理已停止"));
            assert_eq!((app.input.text(), app.input.editing.is_none()), (if edits { "改到一半😀" } else { "" }, true));
        }
    }
}

/// 会话的日志一时读不了：说几秒后再试，到点自己打开；试够了才算了。等的时候打字、开列表、说话、换到别的会话的，不抢过去。
#[test]
fn a_session_whose_log_cannot_be_read_for_a_moment_opens_by_itself_later() {
    let _back = opt::Back;
    let (mut app, base) = with_sessions("app-again", 4);
    app.menu = None;
    let log = |i: usize| base.join(id_of(i)).join("log.jsonl");
    let bad = |i: usize, yes: bool| {
        // 文件换成目录：打得开、读不了，和硬盘出错一样。
        let aside = log(i).with_extension("aside");
        if yes {
            std::fs::rename(log(i), &aside).unwrap();
            std::fs::create_dir(log(i)).unwrap();
        } else {
            std::fs::remove_dir(log(i)).unwrap();
            std::fs::rename(&aside, log(i)).unwrap();
        }
    };
    assert_eq!(opt::config(&[("tui.session_retries", "2")]), []);
    let (soon, over) = ("会话暂时无法读取，5 秒后自动重试", "会话暂时无法读取，请稍后重试");
    let at = |app: &App| app.core.id(app.view.sid).to_owned();
    // 第二次好了。
    bad(1, true);
    let here = at(&app);
    settle(&mut app, "/sessions 第 1 个");
    assert_eq!((at(&app), told(&app)), (here.clone(), soon));
    app.retry();
    assert_eq!((at(&app), told(&app)), (here, soon));
    bad(1, false);
    app.retry();
    while app.next.is_some() {
        frame(&mut app, 1, "");
    }
    assert_eq!((at(&app), app.later.is_none()), (id_of(1), true));
    // 一直不好：试两次，算了。再选它，又从头数。
    bad(2, true);
    for _ in 0..2 {
        settle(&mut app, "/sessions 第 2 个");
        for want in [soon, soon, over] {
            assert_eq!((told(&app), app.later.is_some()), (want, want == soon));
            app.retry();
        }
        assert_eq!((told(&app), at(&app)), (over, id_of(1)));
    }
    // 等的时候用着别的。
    for busy in ["打字", "列表", "面板", "说话", "换走"] {
        settle(&mut app, "/sessions 第 2 个");
        assert_eq!(told(&app), soon);
        match busy {
            "打字" => app.on_input(term::Input::Paste("半句😀".into())),
            "列表" => open_list(&mut app),
            "面板" => app.panel = Some(Panel::of(app.view.sid)),
            "说话" => settled(&mut app, "说一句"),
            _ => settle(&mut app, "/sessions 第 3 个"),
        }
        let sid = app.view.sid;
        bad(2, false);
        app.retry();
        assert_eq!((app.view.sid, app.later.is_none()), (sid, true), "{busy}");
        assert_eq!(told(&app) == over, busy == "打字" || busy == "面板", "{busy}：{}", told(&app));
        bad(2, true);
        (app.menu, app.panel, app.toast) = (None, None, None);
        app.input.clear();
    }
    assert_eq!(opt::config(&[("tui.session_retries", "0")]), []);
    settle(&mut app, "/sessions 第 2 个");
    assert_eq!((told(&app), app.later.is_none()), (over, true));
}

/// 会话一行一个，不分组，每一行都写着多久以前；不在这里的工作目录写出来，家目录是 `~`，长的只写最后两层。
#[test]
fn sessions_tell_how_long_ago_and_their_directories() {
    let (mut app, root) = with_sessions("app-ago", 8);
    app.menu = None;
    let home = std::env::var("HOME").unwrap();
    let here = app.cwd.to_string_lossy().into_owned();
    let dirs = [&*here, "", "/别处", &format!("{home}/项目"), "/一个很长很长的目录/里面的一层/最里面", "/一个很长很长很长很长很长很长的目录", &here, "/别处"];
    for (i, (days, dir)) in [0, 1, 2, 7, 8, 30, 31, 400].into_iter().zip(dirs).enumerate() {
        let at = fmt::now_ms() - days * 86_400_000 - 1000;
        std::fs::write(root.join(id_of(i)).join("meta.json"), format!("{{\"preview\":\"第 {i} 个\",\"updated\":{at},\"cwd\":\"{dir}\"}}\n")).unwrap();
    }
    open_list(&mut app);
    let (m, mut line) = (app.menu.as_ref().unwrap(), Line::new());
    let h = m.height(40);
    let rows: Vec<String> = (2..h - 2)
        .map(|r| {
            m.draw(&Geo::of(120, 40), r, h, &mut line);
            line.text.trim_matches([' ', '│', '❯']).split("  ").filter(|s| !s.trim().is_empty()).map(str::trim).collect::<Vec<_>>().join("|")
        })
        .collect();
    let want = [
        "第 0 个|#00000000|未打开 · 刚才", "第 1 个|#00000001|未打开 · 1 天前",
        "第 2 个|#00000002|/别处|未打开 · 2 天前", "第 3 个|#00000003|~/项目|未打开 · 7 天前",
        "第 4 个|#00000004|…/里面的一层/最里面|未打开 · 8 天前", "第 5 个|#00000005|/一个很长很长很长很长很长很长的目录|未打开 · 30 天前",
        "第 6 个|#00000006|未打开 · 31 天前", "第 7 个|#00000007|/别处|未打开 · 400 天前",
    ];
    assert_eq!(rows, want);
}

/// 切到一个会话，一句不说又切走：它还在原来的位置。打开列表时选中的是当前的那一个；新开的不在列表里，选中头一个。说了一句的排到最前面。
#[test]
fn a_session_that_was_only_looked_at_stays_where_it_was_in_the_list() {
    let (mut app, _) = with_sessions("app-look", 4);
    let order = |app: &App| -> Vec<char> { listed_rows(app.menu.as_ref().unwrap(), 60).iter().map(|l| l.chars().find(char::is_ascii_digit).unwrap()).collect() };
    assert_eq!(order(&app), ['0', '1', '2', '3']);
    for title in ["第 2 个", "第 3 个", "第 1 个"] {
        let m = app.menu.as_mut().unwrap();
        m.sel = m.named(title).unwrap();
        app.on_input(term::Input::Key(Key::Enter, 0));
        while app.next.is_some() {
            frame(&mut app, 1, "");
        }
        crate::base::disk::wait();
        std::thread::sleep(std::time::Duration::from_millis(2));
        open_list(&mut app);
        let m = app.menu.as_ref().unwrap();
        assert_eq!((order(&app), m.titled(m.key())), (vec!['0', '1', '2', '3'], title));
    }
    app.on_input(term::Input::Key(Key::Esc, 0));
    app.menu = None;
    let here = app.view.sid;
    settled(&mut app, "/new");
    open_list(&mut app);
    assert_eq!((order(&app), app.menu.take().unwrap().sel), (vec!['0', '1', '2', '3'], 0));
    app.core.prompt(here, "再说一句，结尾是表情😀", &mut app.lp);
    open_list(&mut app);
    assert_eq!(order(&app), ['1', '0', '2', '3']);
}

/// 一个字符一个键，`D` 是 `Ctrl+D`，`A` 是 `Ctrl+A`，`粘` 是粘贴。
fn press(app: &mut App, c: char) {
    app.on_input(match c {
        '粘' => term::Input::Paste("第".into()),
        'D' => term::Input::Key(Key::Char('d'), CTRL),
        'A' => term::Input::Key(Key::Char('a'), CTRL),
        '↑' => term::Input::Key(Key::Up, 0),
        '↓' => term::Input::Key(Key::Down, 0),
        '\x1b' => term::Input::Key(Key::Esc, 0),
        '\r' => term::Input::Key(Key::Enter, 0),
        '\x7f' => term::Input::Key(Key::Back, 0),
        _ => term::Input::Key(Key::Char(c), 0),
    });
    // 列表要读的在另一个线程里读：平常一眨眼就到。
    app.settle_list();
}

/// 过 `ms` 毫秒再按 `key`（空格是不按），和主循环一样先办键盘、再办这一批里到点的。
fn beat(app: &mut App, ms: u64, key: Option<char>) {
    app.lp.timer(ms, T_FRAME);
    let mut events = Vec::new();
    loop {
        events.clear();
        app.lp.wait(&mut events);
        let over = events.iter().any(|e| e.token == T_FRAME);
        if over && let Some(c) = key {
            press(app, c);
        }
        for e in &events {
            match e.token {
                T_ERASE => app.erase(),
                T_AGAIN => app.retry(),
                T_FRAME | T_TOAST | T_TICK | T_CREW => {}
                _ => app.on_core(*e),
            }
        }
        crate::base::disk::wait();
        app.on_core(Event { token: ev::LANDED });
        app.draw();
        if over {
            return;
        }
    }
}

fn left(root: &std::path::Path) -> Vec<String> {
    let mut all: Vec<String> = std::fs::read_dir(root).unwrap().map(|e| e.unwrap().file_name().into_string().unwrap()).collect();
    all.sort();
    all
}

fn told(app: &App) -> &str {
    app.toast.as_ref().map_or("", |t| &t.text)
}

/// 按住 `Ctrl+D` 的，不管多久、第一次重复隔多久，一个都不删，松手以后停在问的时候；一下一下按的，隔多久都删得掉。
#[test]
fn holding_ctrl_d_deletes_nothing_and_two_presses_delete_one() {
    let _back = opt::Back;
    let (mut app, root) = with_sessions("app-hold", 6);
    let ask = |app: &App| app.menu.as_ref().map(|m| (m.ask, m.key().to_string()));
    // 每秒三十次的，和重复得慢的（隔 130、200 毫秒），连着来三秒。
    for (first, gap) in [(0, 33), (500, 33), (500, 130), (500, 200)] {
        press(&mut app, 'D');
        for i in 0..3000 / gap {
            beat(&mut app, if i == 0 { first } else { gap }, Some('D'));
        }
        assert_eq!((left(&root).len(), ask(&app).unwrap().0), (6, 3), "还按着");
        beat(&mut app, opt::CONFIRM_MS.get() as u64 + 50, None);
        assert_eq!((left(&root).len(), ask(&app)), (6, Some((1, id_of(0)))), "松手了，还问着");
        press(&mut app, '↓');
        press(&mut app, '↑');
    }
    opt::CONFIRM_MS.set(120);
    // 问了以后不限时间；两下挨着来的、隔 100 毫秒的、隔半秒的都算，删的是选中的那一条，下面的一条补上来。
    for (n, gap) in [0, 100, 500].into_iter().enumerate() {
        press(&mut app, 'D');
        if gap == 0 {
            press(&mut app, 'D');
        } else {
            beat(&mut app, gap, Some('D'));
        }
        assert_eq!((left(&root).len(), ask(&app).unwrap().0), (6 - n, 2), "隔了 {gap} 毫秒，还在等安静下来");
        beat(&mut app, 200, None);
        assert_eq!((left(&root).len(), told(&app)), (5 - n, &*format!("已删除「第 {n} 个」")), "隔了 {gap} 毫秒");
        assert_eq!(ask(&app), Some((0, id_of(n + 1))));
    }
    // 松手以后再按一下，算确认。
    press(&mut app, 'D');
    (0..5).for_each(|_| beat(&mut app, 33, Some('D')));
    beat(&mut app, 200, None);
    press(&mut app, 'D');
    beat(&mut app, 200, None);
    assert_eq!(left(&root), [id_of(4), id_of(5)]);
    // 等多久照配置里写的。
    opt::CONFIRM_MS.set(400);
    (press(&mut app, 'D'), press(&mut app, 'D'));
    beat(&mut app, 200, None);
    assert_eq!((left(&root).len(), ask(&app).unwrap().0), (2, 2));
    beat(&mut app, 300, None);
    assert_eq!(left(&root), [id_of(5)]);
    // 全删光了，列表还开着：接着按的 `Ctrl+D` 不会变成退出。
    (press(&mut app, 'D'), press(&mut app, 'D'));
    beat(&mut app, 500, None);
    (press(&mut app, 'D'), press(&mut app, 'D'));
    beat(&mut app, 500, None);
    assert!(left(&root).is_empty() && !app.quit && app.menu.as_ref().is_some_and(|m| m.ask == 0 && m.doomed().is_empty()));
}

/// 窗口小、列表占满了的时候，提示写在下边框里；问要不要删除的时候列表让出地方，问的那一句在上面，下边框照旧写按键。矮得让不出来的，下边框写的是
/// 问的那一句。
#[test]
fn a_question_is_never_covered_by_what_was_just_said() {
    let _back = opt::Back;
    let (mut app, _root) = with_sessions("app-ask-seen", 9);
    // 占满了没有，下边框写着什么。
    let edge = |app: &mut App| {
        app.draw();
        let h = app.panel_at.h;
        app.sheet(h - 1, h);
        (app.panel_at.y < 3, app.line.text.clone())
    };
    opt::CONFIRM_MS.set(50);
    for (h, i) in [(14, 0), (10, 1)] {
        // 再矮一行，让不出地方。
        if h == 10 {
            app.input.paste("一\n二".into());
        }
        app.geo = Geo::of(70, h);
        app.scr.reset(70, h);
        app.draw();
        (press(&mut app, 'D'), press(&mut app, 'D'));
        beat(&mut app, 100, None);
        let gone = format!("已删除「第 {i} 个」");
        assert_eq!(told(&app), gone);
        let (full, said) = edge(&mut app);
        assert!(full && said.contains(&gone), "{said}");
        for _ in 0..2 {
            press(&mut app, 'D');
            assert_eq!(told(&app), gone);
            let want = format!("再按一次 Ctrl+D 删除「第 {} 个」", i + 1);
            assert_eq!(app.menu.as_ref().unwrap().question().unwrap().text, want);
            let (full, said) = edge(&mut app);
            assert!(full == (h == 10) && said.contains(if full { &want } else { "Enter 切换" }) && !said.contains(&gone), "{said}");
        }
        press(&mut app, '↑');
    }
}

/// 问删不删的那一句在列表上方，底边照旧写按键。窗口再矮也看得见它和选中的那一条，别的提示盖不掉它；不问了就没有了。
#[test]
fn the_question_is_above_the_list_as_long_as_it_stands() {
    let _back = opt::Back;
    let (home, _) = with_sessions("app-asked", 30);
    let (mut said, _fake) = after_a_turn("app-asked-said");
    let all: String = (0..30).map(|i| format!("{}\t第 {i} 个，结尾是表情😀\t0 \t{} 天前\t \n", id_of(i), i * 3)).collect();
    said.menu = Some(Menu::new(Kind::Sessions, all, tx::NO_SUCH_SESSION));
    for mut app in [home, said] {
        for (w, h) in [(80, 40), (80, 24), (60, 16), (40, 12), (20, 10)] {
            app.geo = Geo::of(w, h);
            // 列表上面的提示占了几行。
            let above = |app: &mut App| {
                app.scr.reset(w, h);
                app.dirty = true;
                frame(app, 0, "");
                assert!(app.panel_at.h >= 3 && app.menu.as_ref().unwrap().inside(app.panel_at.h) > 0, "{w}x{h}");
                app.panel_at.y - app.cover
            };
            app.toast = None;
            assert_eq!(above(&mut app), 0);
            press(&mut app, 'D');
            app.say(&"别的提示，比问的那一句长。".repeat(12), false);
            let (got, asked) = (above(&mut app), app.menu.as_ref().unwrap().question().unwrap().height(&app.geo));
            assert!(got == asked || w < 40 && got >= 3, "{w}x{h}：{got} {asked}");
            press(&mut app, '↑');
            let other = app.toast.as_ref().unwrap().height(&app.geo);
            assert!(other > asked && app.menu.as_ref().unwrap().question().is_none());
            assert!(above(&mut app) != asked || h < 40, "{w}x{h}");
        }
    }
}

/// 问了、确认了以后按别的键，不管是哪一个都不删；到点的那一下和键盘同一批来的，先办键盘。
#[test]
fn any_other_key_takes_the_question_back() {
    let _back = opt::Back;
    let (mut app, root) = with_sessions("app-unask", 3);
    opt::CONFIRM_MS.set(120);
    for vim in [true, false] {
        opt::MODE.set(vim as u32);
        for c in ['↑', '↓', 'j', 'k', ' ', '/', 'x', '粘', '\x7f', '\x1b'] {
            for (n, late) in [(1, false), (2, false), (2, true), (3, true)] {
                if app.menu.is_none() {
                    open_list(&mut app);
                }
                let m = app.menu.as_mut().unwrap();
                m.seek(!vim);
                m.sel = 1;
                (0..n).for_each(|_| press(&mut app, 'D'));
                assert_eq!(app.menu.as_ref().unwrap().ask, n);
                if late {
                    // 已经到点了，还没有办：键先到。
                    std::thread::sleep(std::time::Duration::from_millis(opt::CONFIRM_MS.get() as u64 + 5));
                    beat(&mut app, 0, Some(c));
                } else {
                    press(&mut app, c);
                }
                assert!(app.menu.as_ref().is_none_or(|m| m.ask == 0), "{c:?}");
                beat(&mut app, 130, None);
                assert_eq!((left(&root).len(), told(&app)), (3, ""), "{c:?}，按了 {n} 次");
                // 再按一次是重新问；搜索得一个都不剩的，没有可问的。
                if app.menu.is_some() {
                    press(&mut app, 'D');
                    assert!(app.menu.as_ref().is_some_and(|m| m.ask == !m.doomed().is_empty() as u8), "{c:?}");
                }
                app.menu = None;
            }
        }
    }
    // 又一次 `Ctrl+D` 和到点同一批来的：重新等，不删。
    open_list(&mut app);
    (press(&mut app, 'D'), press(&mut app, 'D'));
    std::thread::sleep(std::time::Duration::from_millis(opt::CONFIRM_MS.get() as u64 + 5));
    beat(&mut app, 0, Some('D'));
    assert_eq!((left(&root).len(), app.menu.as_ref().unwrap().ask), (3, 3));
    // 到点的时候收到了一个 `Esc`、还没认出来：先等它。
    press(&mut app, '↓');
    (press(&mut app, 'D'), press(&mut app, 'D'));
    app.lp.timer_del(T_ERASE);
    app.lp.timer(30, T_ESC);
    app.erase();
    crate::base::disk::wait();
    assert_eq!((left(&root).len(), app.menu.as_ref().unwrap().ask, app.lp.armed(T_ERASE)), (3, 2, true));
}

/// 在列表里删了当前的：切到剩下的里最近用过的一个，列表关上；别的窗口开着的不算，搜不到的、没有勾的算。都切不过去的，留在新会话里，列表还开着。
#[test]
fn deleting_the_session_on_the_screen_goes_to_the_latest_one_left() {
    let _back = opt::Back;
    opt::CONFIRM_MS.set(50);
    let (mut app, root) = with_sessions("app-erase-next", 6);
    let sure = |app: &mut App| {
        (press(app, 'D'), press(app, 'D'));
        beat(app, 80, None);
    };
    app.on_input(term::Input::Key(Key::Esc, 0));
    app.menu = None;
    enter(&mut app, "/sessions 第 3 个");
    while app.look.is_some() || app.next.is_some() {
        frame(&mut app, 1, "");
    }
    let here = |app: &App| app.core.id(app.view.sid).to_string();
    assert_eq!(here(&app), id_of(3));
    // 最近的一个在别处开着：换到第二近的。
    let hold = std::fs::File::open(root.join(id_of(0)).join("log.jsonl")).unwrap();
    fsx::lock(&hold).unwrap();
    let _ear = crate::base::sys::own(crate::base::sys::listen(&root.join(id_of(0))));
    open_list(&mut app);
    app.menu.as_mut().unwrap().seek(true);
    press(&mut app, '3');
    app.menu.as_mut().unwrap().typing = false;
    sure(&mut app);
    assert_eq!((here(&app), told(&app), app.menu.is_none(), left(&root).len()), (id_of(1), "已删除「第 3 个」", true, 5));
    // 不是当前的：不换，列表开着。
    open_list(&mut app);
    press(&mut app, '↓');
    sure(&mut app);
    assert_eq!((here(&app), told(&app), app.menu.is_some(), left(&root).len()), (id_of(1), "已删除「第 2 个」", true, 4));
    // 一起勾上的不算剩下的。
    app.menu = None;
    open_list(&mut app);
    " ↓ ".chars().for_each(|c| press(&mut app, c));
    sure(&mut app);
    assert_eq!((here(&app), told(&app), app.menu.is_none(), left(&root)), (id_of(5), "已删除 2 个会话", true, vec![id_of(0), id_of(5)]));
    // 列表打开以后，剩下的那一个才在别处打开、才删掉的：不离开当前的，也不删。
    drop((hold, _ear));
    std::fs::remove_file(root.join(id_of(0)).join("sock")).unwrap();
    open_list(&mut app);
    let hold = std::fs::File::open(root.join(id_of(0)).join("log.jsonl")).unwrap();
    fsx::let_go(&hold);
    fsx::lock(&hold).unwrap();
    let _ear = crate::base::sys::own(crate::base::sys::listen(&root.join(id_of(0))));
    sure(&mut app);
    assert_eq!((here(&app), told(&app), app.menu.is_some(), left(&root).len()), (id_of(5), "会话已在其他窗口打开", true, 2));
    let (at, away) = (root.join(id_of(0)), root.join("挪开了"));
    std::fs::rename(&at, &away).unwrap();
    sure(&mut app);
    std::fs::rename(&away, &at).unwrap();
    assert_eq!((here(&app), told(&app), app.menu.is_some(), left(&root).len()), (id_of(5), "会话不存在", true, 2));
    // 剩下的一个在别处开着。
    app.menu = None;
    open_list(&mut app);
    sure(&mut app);
    assert_eq!((app.core.log(app.view.sid).len(), told(&app), app.menu.is_some(), left(&root)), (0, "已删除「第 5 个」", true, vec![id_of(0)]));
}

/// 单独打开过的子代理的会话也在列表里：删了派它的会话，它一起没了，不切过去。看着它的时候删派它的，也是这样，说的是派它的那一个的标题。
#[test]
fn deleting_a_session_never_goes_to_what_it_sent_out() {
    let _back = opt::Back;
    opt::CONFIRM_MS.set(50);
    for (name, seen) in [("app-erase-boss", &[0, 1][..]), ("app-erase-led", &[0])] {
        let (mut app, root) = with_sessions(name, 4);
        app.menu = None;
        let meta = format!("{{\"preview\":\"第 0 个\",\"updated\":1766233800000,\"parent\":\"{}\",\"job\":\"j1\"}}\n", id_of(1));
        std::fs::write(root.join(id_of(0)).join("meta.json"), meta).unwrap();
        for &at in seen {
            app.go(&id_of(at));
            while app.next.is_some() || app.core.id(app.view.sid) != id_of(at) {
                frame(&mut app, 1, "");
            }
        }
        open_list(&mut app);
        assert_eq!(app.menu.as_ref().unwrap().after(&|id| id != id_of(0)), Some(id_of(0)));
        if seen.len() == 1 {
            press(&mut app, '↓');
        }
        (press(&mut app, 'D'), press(&mut app, 'D'));
        beat(&mut app, 80, None);
        assert_eq!((app.core.id(app.view.sid), told(&app), app.menu.is_none(), left(&root)), (&*id_of(2), "已删除「第 1 个」", true, vec![id_of(2), id_of(3)]));
    }
}

/// 当前会话也能删：换到新会话以后再删。正在回答的不删；等着确认的时候它自己开始回答的也不删，一起勾的别的照删。
#[test]
fn the_current_session_gives_way_to_a_new_one_and_a_running_one_stays() {
    let _back = opt::Back;
    opt::CONFIRM_MS.set(120);
    let (mut app, _fake) = after_a_turn("app-erase-here");
    let (first, root) = (app.view.sid, app.cwd.join("data/sessions"));
    let id = app.core.id(first).to_string();
    app.input.paste("草稿😀".into());
    app.input.clear();
    open_list(&mut app);
    (press(&mut app, 'D'), press(&mut app, 'D'));
    // 确认以后、安静下来以前，它开始回答了。
    app.core.prompt(first, "又说一句", &mut app.lp);
    beat(&mut app, 200, None);
    assert_eq!((told(&app), left(&root), app.view.sid), ("无法删除：回答进行中，请中断或等待完成", vec![id.clone()], first));
    // 正在回答的，一开始就不问。
    press(&mut app, 'D');
    assert_eq!((told(&app), app.menu.as_ref().unwrap().ask), ("回答进行中，请中断或等待完成", 0));
    app.core.stop(first, &mut app.lp);
    while app.busy() {
        beat(&mut app, 1, None);
    }
    (press(&mut app, 'D'), press(&mut app, 'D'));
    beat(&mut app, 200, None);
    assert_eq!((told(&app), left(&root).len()), ("已删除「说一句」", 0));
    assert!(app.view.sid != first && app.core.log(app.view.sid).len() == 0 && app.menu.is_some() && !app.quit);
    // 正在换会话的时候不删。
    let other = app.core.new_session(&app.cwd.clone()).unwrap();
    app.menu = Some(Menu::new(Kind::Sessions, format!("{id}\t甲\t\t\t \n"), tx::NO_MATCH));
    app.next = Some(View::new(other));
    press(&mut app, 'D');
    assert_eq!((told(&app), app.menu.as_ref().unwrap().ask), ("正在切换会话", 0));
}

/// `/delete`：不问，删掉当前的会话，换到新会话，后台命令一起停；正在回答的不删，还没有说过话的说没有可删的，没删成的说为什么。
#[test]
fn delete_removes_the_session_on_the_screen_and_opens_a_new_one() {
    let (mut app, _fake) = after_a_turn("app-delete");
    let (first, root) = (app.view.sid, app.cwd.join("data/sessions"));
    let id = app.core.id(first).to_owned();
    app.core.prompt(first, "又说一句", &mut app.lp);
    settled(&mut app, "/delete");
    assert_eq!((told(&app), left(&root), app.view.sid), ("回答进行中，请先中断再删除当前会话", vec![id.clone()], first));
    app.core.cancel(first, &mut app.lp);
    while app.busy() {
        beat(&mut app, 1, None);
    }
    // 起过标题的照标题说。
    settled(&mut app, "/rename 迁移😀");
    settled(&mut app, "/delete");
    assert_eq!((told(&app), left(&root).len()), ("已删除「迁移😀」", 0));
    assert!(app.view.sid != first && app.core.log(app.view.sid).len() == 0 && app.input.is_empty() && !app.quit && app.gone.is_empty());
    // 新会话里没有可删的。
    let here = app.view.sid;
    settled(&mut app, "/delete");
    assert!(told(&app) == "没有可删除的会话" && app.view.sid == here && !app.core.erasing());
}

/// 删完了怎么说：几个的写个数，有没删成的写几个、为什么，留下了别的文件的写在哪里。没删成的留在列表里，还勾着；列表已经关了的只说个数。
#[test]
fn what_was_deleted_and_what_was_not_is_told() {
    let _back = opt::Back;
    opt::CONFIRM_MS.set(50);
    let (mut app, root) = with_sessions("app-erase-told", 9);
    let sure = |app: &mut App| {
        (press(app, 'D'), press(app, 'D'));
        beat(app, 80, None);
    };
    " ↓ ".chars().for_each(|c| press(&mut app, c));
    sure(&mut app);
    assert_eq!((told(&app), left(&root).len(), app.menu.as_ref().unwrap().key()), ("已删除 2 个会话", 7, &*id_of(2)));
    // 甲在别处开着，和乙一起勾上。
    let hold = std::fs::File::open(root.join(id_of(2)).join("log.jsonl")).unwrap();
    fsx::lock(&hold).unwrap();
    " ↓ ↓ ".chars().for_each(|c| press(&mut app, c));
    sure(&mut app);
    assert_eq!(told(&app), "已删除 2 个，1 个无法删除：会话已在其他窗口打开");
    assert_eq!((app.menu.as_ref().unwrap().doomed(), left(&root).len()), (vec![id_of(2)], 5));
    sure(&mut app);
    assert_eq!((told(&app), left(&root).len()), ("无法删除：会话已在其他窗口打开", 5));
    drop(hold);
    sure(&mut app);
    assert_eq!((told(&app), left(&root).len()), ("已删除「第 2 个」", 4));
    // 里面有别的文件：目录留着，说在哪里。
    std::fs::write(root.join(id_of(5)).join("我的.txt"), "别删").unwrap();
    press(&mut app, '↑');
    app.menu.as_mut().unwrap().sel = 0;
    sure(&mut app);
    assert_eq!((told(&app), left(&root).len()), (&*format!("已删除，其他文件仍在 sessions/{}", id_of(5)), 4));
    assert_eq!(std::fs::read_to_string(root.join(id_of(5)).join("我的.txt")).unwrap(), "别删");
    // 列表关了以后才删完。
    let stuck = crate::base::disk::tests::stall();
    (press(&mut app, 'D'), press(&mut app, 'D'));
    app.lp.timer_del(T_ERASE);
    app.erase();
    press(&mut app, '\x1b');
    assert!(app.menu.is_none() && app.core.erasing() && root.join(id_of(6)).exists());
    drop(stuck);
    beat(&mut app, 1, None);
    assert_eq!((told(&app), root.join(id_of(6)).exists()), ("已删除 1 个会话", false));
}

/// `Ctrl+A` 勾上露出来的全部，当前的那一个也勾；都勾着的都不勾了，筛掉了的照旧。上下选到头停住。
#[test]
fn ctrl_a_ticks_all_that_are_shown() {
    let _back = opt::Back;
    for mode in 0..2 {
        opt::MODE.set(mode);
        let (mut app, _) = with_sessions("app-tick-all", 12);
        let ticked = |app: &App| -> Vec<usize> {
            let m = app.menu.as_ref().unwrap();
            let mut all: Vec<_> = (0..12).filter(|&i| m.doomed().contains(&id_of(i))).collect();
            all.retain(|_| listed_rows(m, 60).iter().any(|l| l.contains(opt::ICON_TICKED.char())));
            all
        };
        press(&mut app, 'A');
        assert_eq!(ticked(&app), (0..12).collect::<Vec<_>>());
        press(&mut app, 'A');
        assert_eq!(ticked(&app), []);
        // 勾着一个的，按一下是都勾上。
        " A".chars().for_each(|c| press(&mut app, c));
        assert_eq!(ticked(&app).len(), 12);
        // 搜出来的几个才跟着变：1、10、11。
        app.menu.as_mut().unwrap().seek(true);
        press(&mut app, '1');
        press(&mut app, 'A');
        app.menu.as_mut().unwrap().seek(false);
        assert_eq!(ticked(&app), [0, 2, 3, 4, 5, 6, 7, 8, 9]);
        // 到头停住。
        press(&mut app, '↑');
        assert_eq!(app.menu.as_ref().unwrap().sel, 0);
        (0..20).for_each(|_| press(&mut app, '↓'));
        assert_eq!(app.menu.as_ref().unwrap().sel, 11);
    }
}

/// 随便勾、搜、移动、删、关了再开：只少该少的那几个目录，别的一个字节都不变；搜到的里勾着的几个和自己记的一样，筛掉了的不会删。
#[test]
fn only_what_was_ticked_is_ever_deleted() {
    let _back = opt::Back;
    opt::CONFIRM_MS.set(50);
    let seed = std::env::var(own!("TEST_SEED")).ok().map_or(7, |s| s.parse::<u64>().unwrap());
    let mut x = seed.wrapping_mul(0x9E37_79B9_7F4A_7C15) | 1;
    let mut rnd = |n: usize| {
        x ^= x << 13;
        x ^= x >> 7;
        x ^= x << 17;
        (x >> 20) as usize % n
    };
    opt::MODE.set(rnd(2) as u32);
    let (mut app, root) = with_sessions("app-erase-any", 24);
    let bytes = |id: &str| (std::fs::read(root.join(id).join("log.jsonl")).unwrap(), std::fs::read(root.join(id).join("meta.json")).unwrap());
    let (mut all, mut ticked) = ((0..24).map(id_of).collect::<Vec<_>>(), Vec::<String>::new());
    let was: Vec<_> = all.iter().map(|id| bytes(id)).collect();
    let mut did = String::new();
    while !all.is_empty() && did.chars().count() < 160 {
        if app.menu.is_none() {
            open_list(&mut app);
            ticked.clear();
        }
        let c = ['↑', '↓', '↓', ' ', ' ', ' ', '1', '2', '/', '\x7f', '\x1b', 'D', '粘'][rnd(13)];
        let at = app.menu.as_ref().unwrap().pick();
        let (typing, typed) = (app.menu.as_ref().unwrap().typing, app.menu.as_ref().unwrap().typed.clone());
        did.push(c);
        if c == 'D' {
            let shown = app.menu.as_ref().unwrap().keys();
            let doomed: Vec<_> = if ticked.is_empty() { (!at.is_empty()).then_some(at).into_iter().collect() } else { ticked.extract_if(.., |t| shown.contains(t)).collect() };
            press(&mut app, 'D');
            // 人看见了问的那一句再按第二下：刚搜到的几行、那一句还没有画出来的时候按的不算确认（`Roll::fresh`）。
            frame(&mut app, 1, &did);
            press(&mut app, 'D');
            beat(&mut app, 60, None);
            all.retain(|id| !doomed.contains(id));
        } else {
            press(&mut app, c);
            let ticks = c == ' ' && !at.is_empty() && (!typing || opt::MODE.get() == 0 && typed.is_empty());
            if ticks {
                match ticked.iter().position(|t| *t == at) {
                    Some(k) => drop(ticked.remove(k)),
                    None => ticked.push(at),
                }
            }
        }
        assert_eq!(left(&root), all, "种子 {seed}，做过的：{did}");
        if let Some(m) = app.menu.as_ref().filter(|_| !ticked.is_empty()) {
            let mut want = ticked.clone();
            want.retain(|id| m.keys().contains(id));
            want.sort();
            let mut got = m.doomed();
            got.sort();
            assert_eq!(got, want, "种子 {seed}，做过的：{did}");
        }
    }
    for i in (0..24).filter(|&i| all.contains(&id_of(i))) {
        assert!(bytes(&id_of(i)) == was[i], "种子 {seed}，做过的：{did}");
    }
}

/// AI 空着、只有后台命令在跑：它那一步在屏上，节拍才走；滚出去、窗口太小都停下，回来接着走。没了焦点的窗口多半还看得见，慢下来、不停。
/// 命令结束了就停。
#[test]
fn a_background_command_keeps_the_beat_only_while_it_can_be_seen() {
    let _shown = opt::previews();
    let fake = serve(|req, _| {
        let said = r#"{"choices":[{"delta":{"content":"好了，结尾是中文😀"}}]}"#.to_owned();
        let back = call(0, "shell", r#"{"description":"编译😀","command":"sleep 60","run_in_background":true}"#);
        let over = r#"{"choices":[{"delta":{},"finish_reason":"stop"}]}"#;
        let body = format!("data: {}\n\ndata: {over}\n\n", if fmt::find(req, b"\"role\":\"tool\"").is_some() { said } else { back });
        Reply { parts: vec![format!("HTTP/1.1 200 OK\r\n\r\n{body}").into_bytes()], gap_ms: 0, hold: false }
    });
    let dir = fsx::test_dir("app-spin");
    let mut core = Core::at(dir.join("data"), fake.url());
    let sid = core.new_session(&dir).unwrap();
    let mut app = App::new(core, Loop::new(), Term::none(), sid, &dir);
    app.input = Input::default(); // 不碰真的输入历史
    app.geo = Geo::of(100, 30);
    app.scr.reset(100, 30);
    app.on_input(term::Input::Paste("编译一下".into()));
    app.on_input(term::Input::Key(Key::Enter, 0));
    frame(&mut app, 0, "");
    while app.busy() {
        frame(&mut app, 2, "");
    }
    // 走着的节拍停下以后不再续。
    let beat = |app: &mut App| {
        app.lp.timer_del(T_TICK);
        app.tick();
        app.lp.armed(T_TICK)
    };
    // 说完了：这一段收成一行，没有转的。
    assert!(!app.view.spinning() && !beat(&mut app));
    let y = app.view.rows(&app.core, 100, 30).iter().position(|r| r.contains("编译😀")).unwrap() as u16;
    app.draw();
    let x = app.geo.box_x + 6;
    click(&mut app, (x, y + 1));
    frame(&mut app, 0, "展开");
    assert!(app.view.spinning() && app.lp.armed(T_TICK), "{:?}", app.view.rows(&app.core, 100, 30));
    app.draw();
    // 走到下一格，每一下只写那一格。
    let (was, frames) = (app.beat(false).0, app.scr.frames);
    while app.beat(false).0 == was {
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
    assert!(beat(&mut app) && app.scr.frames == frames + 1);
    // 走到第几格、什么时候走下一格照时刻算，一格 `ms` 毫秒。
    let every = |app: &App, ms: u64| {
        let now = || fmt::mono_ms() as u32 as u64 / ms;
        let (from, (at, left), to) = (now(), app.beat(app.busy()), now());
        assert!((from..=to).contains(&(at as u64)) && (1..=ms).contains(&left), "{ms}");
    };
    // 没了焦点：慢下来，照另一项的间隔走。换过来、换回去都马上走一格。
    let _back = opt::Back;
    opt::BLUR_TICK_MS.set(700);
    for (on, ms) in [(false, 700), (true, 120)] {
        app.lp.timer_del(T_TICK);
        app.on_input(term::Input::Focus(on));
        every(&app, ms);
        assert!(app.lp.armed(T_TICK) && beat(&mut app), "{on}");
    }
    // 窗口矮得只剩末尾：停；往上滚回来又走。
    let size = |app: &mut App, h: u16| {
        app.geo = Geo::of(100, h);
        app.scr.reset(100, h);
        app.view.bottom();
        app.draw();
    };
    size(&mut app, 11);
    assert!(!app.view.spinning() && !beat(&mut app));
    for _ in 0..40 {
        app.view.scroll(&app.core, -1);
        app.draw();
        if app.view.spinning() {
            break;
        }
    }
    assert!(app.view.spinning() && beat(&mut app));
    size(&mut app, 30);
    assert!(beat(&mut app));
    // 命令停了：换成结果，节拍跟着停。
    app.core.stop_jobs(sid, (1, 1), Some(true), &mut app.lp);
    while app.core.standing(sid).0 > 0 {
        frame(&mut app, 2, "停掉");
    }
    frame(&mut app, 0, "停掉以后");
    assert!(!app.view.spinning() && !beat(&mut app), "{:?}", app.view.rows(&app.core, 100, 30));
    // 回合在跑的时候有没有焦点都照平常的间隔：进度文字也在动。
    app.on_input(term::Input::Focus(false));
    every(&app, 700);
    app.on_input(term::Input::Paste("再说一句😀".into()));
    app.on_input(term::Input::Key(Key::Enter, 0));
    frame(&mut app, 0, "又开始了");
    assert!(app.busy());
    every(&app, 120);
    // 自己运行的命令不是 AI 在工作：没有焦点时「运行中」也慢下来，和别的走同一格。
    while app.busy() {
        frame(&mut app, 2, "说完");
    }
    app.core.say(sid, Said { text: "sleep 60 # 自己的😀".into(), bang: true, ..Said::default() }, &mut app.lp);
    for (on, ms) in [(false, 700), (true, 120)] {
        app.on_input(term::Input::Focus(on));
        frame(&mut app, 0, "自己运行的");
        assert!(app.busy() && app.view.spinning());
        every(&app, ms);
        app.scr.reset(100, 30);
        app.dirty = true;
        let from = app.beat(true).0;
        app.draw();
        let (to, raw) = (app.beat(true).0, String::from_utf8(app.scr.last.clone()).unwrap());
        assert!((from..=to).any(|at| raw.contains(&format!("{} 运行中", words::nth_char(tx::SPINNER, at)))), "{on} {raw:?}");
    }
    app.core.cancel(sid, &mut app.lp);
    while app.busy() {
        frame(&mut app, 2, "停掉自己的");
    }
}

/// 别的会话、子代理发来的，还没有交给模型的时候排在进度那一行下面，写法和进了正文以后一样；从排队到进正文，每一帧里都正好有一处。人排着的话在它们前面，
/// 点来信什么都不发生，点人的那一句撤回的就是它。
#[test]
fn letters_wait_below_the_progress_line_until_they_are_in_the_text() {
    let _shown = opt::previews();
    let fake = serve(|_, n| {
        let events = match n {
            0 => vec![call(0, "shell", r#"{"description":"等着","command":"touch up; while [ ! -e go ]; do sleep 0.02; done"}"#)],
            _ => vec![r#"{"choices":[{"delta":{"content":"知道了😀"}}]}"#.to_owned()],
        };
        let body: String = events.iter().map(|e| format!("data: {e}\n\n")).collect();
        let over = r#"data: {"choices":[{"delta":{},"finish_reason":"stop"}]}"#;
        Reply { parts: vec![format!("HTTP/1.1 200 OK\r\n\r\n{body}{over}\n\n").into_bytes()], gap_ms: 0, hold: false }
    });
    let dir = fsx::test_dir("app-letters");
    let mut core = Core::at(dir.join("data"), fake.url());
    let sid = core.new_session(&dir).unwrap();
    let mut app = App::new(core, Loop::new(), Term::none(), sid, &dir);
    app.input = Input::default(); // 不碰真的输入历史
    app.geo = Geo::of(80, 40);
    let screen = redrawn;
    enter(&mut app, "说一句");
    while !dir.join("up").exists() {
        frame(&mut app, 5, "");
    }
    let own = dir.join("data/sessions").join(app.core.id(sid));
    std::fs::create_dir_all(own.join("inbox")).unwrap();
    let post = |k: usize, from: &str, text: &str| {
        let head = format!("{{\"from\":\"{from}\",\"title\":\"写接口的那个\",\"hops\":1}}\n");
        std::fs::write(own.join(format!("inbox/{k}-1.json")), head + text).unwrap();
        drop(sys::dial(&own, true).unwrap());
    };
    let other = "019d0000-0000-7000-8000-0000abcd1234";
    post(1, other, "<session-message from=\"abcd1234\">\n接口改好了，\n结尾是表情😀\n</session-message>\n");
    post(2, other, &format!("<subagent-message job=\"j3\" title=\"查测试\">\n{}\n</subagent-message>\n", "很长的一句，放不下。".repeat(300)));
    while app.core.letters(sid).len() < 2 {
        frame(&mut app, 5, "");
    }
    enter(&mut app, "人说的，结尾是中文");
    let queue = |app: &mut App| screen(app).into_iter().filter(|l| l.contains('↳')).map(|l| l.trim().to_owned()).collect::<Vec<_>>();
    let got = queue(&mut app);
    assert_eq!(got[..2], ["↳ 人说的，结尾是中文", "↳ 会话 abcd1234 发来：接口改好了， 结尾是表情😀"]);
    assert!(got.len() == 3 && got[2].starts_with("↳ 子代理 j3 发来：很长的一句，放不下。") && got[2].ends_with('…') && text::width(&got[2]) <= 80, "{got:?}");
    // 走着的一步，标题、下面的预览都只有字能点；排着的话一样。
    edges(&mut app, "$ 等着");
    edges(&mut app, "│ touch up");
    edges(&mut app, "人说的，结尾是中文");
    // 停在排着的话上，后面多出来的「点击撤回」也能点，再往外一格不行。
    let (x, y) = (app.geo.text_x + 2 + text::width("人说的，结尾是中文") as u16, app.body_h + 3);
    rest(&mut app, (x - 1, y));
    redrawn(&mut app);
    let end = x + 2 + text::width("点击撤回") as u16;
    for (x, on) in [(end - 1, true), (end, false)] {
        rest(&mut app, (x, y));
        assert_eq!(h(&app).lit == Spot::Queued(0), on);
    }
    // 来信不亮，也撤不回来。
    let at = |app: &App, k: u16| (app.geo.text_x + 4, app.body_h + 3 + k);
    for k in [1, 2] {
        let to = at(&app, k);
        rest(&mut app, to);
        click(&mut app, to);
        assert!(!app.term.hand() && h(&app).lit == Spot::None && queue(&mut app) == got && app.input.is_empty());
    }
    // 按下以后，前面的一句走了：松开的地方是另一句，不撤。
    enter(&mut app, "第二句");
    screen(&mut app);
    let to = at(&app, 0);
    mouse(&mut app, Act::Press, to);
    app.core.unsay(sid, 0);
    mouse(&mut app, Act::Release, to);
    assert_eq!((app.core.waiting(sid).len(), queue(&mut app)[0].as_str()), (1, "↳ 第二句  点击撤回"));
    let to = at(&app, 0);
    click(&mut app, to);
    assert_eq!((queue(&mut app), app.input.text()), (got[1..].to_vec(), "第二句"));
    app.input = Input::default();
    // 交给模型：每一帧里正好有一处，进了正文就不再排着。
    std::fs::write(dir.join("go"), "").unwrap();
    let mut last = 1;
    while app.busy() || app.core.noted(sid) > 0 {
        frame(&mut app, 2, "");
        let all = screen(&mut app);
        let seen = |icon: &str| all.iter().filter(|l| l.contains("会话 abcd1234 发来：接口改好了") && l.trim_start().starts_with(icon)).count();
        assert_eq!((seen("↳") + seen("┃"), seen("")), (1, 1), "{}", all.join("\n"));
        assert!(seen("↳") <= last, "又排上了");
        last = seen("↳");
    }
    let all = screen(&mut app).join("\n");
    assert!(!all.contains('↳') && all.contains("┃ 子代理 j3 发来：很长的一句") && fake.bodies().len() == 2, "{all}");
}

/// 重新画一帧，交回屏上各行。
fn redrawn(app: &mut App) -> Vec<String> {
    app.dirty = true;
    app.scr.reset(app.geo.w, app.geo.h);
    app.draw();
    mates::lines(app)
}

/// 画着 `what` 的那一行只有字能点，照它画在屏上的样子数；交回它在第几行。最右边一列是滚动条的，不看。
fn edges(app: &mut App, what: &str) -> u16 {
    let (rows, w) = (redrawn(app), app.geo.w as usize);
    let y = rows.iter().position(|r| r.contains(what)).unwrap_or_else(|| panic!("{w}：没有 {what}：\n{}", rows.join("\n")));
    let (from, to) = (text::width(&rows[y]) - text::width(rows[y].trim_start()), text::width(rows[y].trim_end()));
    assert!(from > 0 && to < w - 1, "{what} 占满了整行，看不出两边");
    for x in 0..w - 1 {
        rest(app, (x as u16, y as u16));
        let on = app.view.over.is_some() || h(app).lit != Spot::None;
        assert_eq!((on, app.term.hand()), ((from..to).contains(&x), on), "{w}：{what} 从 {from} 到 {to}，第 {x} 列");
        // 停在排着的话上，后面多出「点击撤回」，它也能点：挪开再看下一格。
        if matches!(h(app).lit, Spot::Queued(_)) {
            rest(app, (0, y as u16));
        }
    }
    // 从一格空白走到另一格：不重画。
    for (x, next) in [(to, to + 1), (from - 1, from.saturating_sub(2))] {
        rest(app, (x as u16, y as u16));
        app.dirty = false;
        rest(app, (next as u16, y as u16));
        assert!(!app.dirty);
    }
    y as u16
}

/// 能点的只有画着字的那几格，照画在屏上的数：收着的概要行、几步、贴着长的字的话、顶上固定的那句话、跳转到底部、排着的话，字的头一格、末一格能点，再往外
/// 一格不行；字里有中文、表情，也折了行。窗口宽的、窄的都一样。鼠标走过空白，什么都不亮，不重画。
#[test]
fn only_the_cells_with_text_can_be_clicked() {
    for (w, tall) in [(100u16, 40u16), (44, 40), (32, 40)] {
        let (mut app, _fake) = after_running(&format!("app-ink-{w}"), r#"{"description":"第二条的说明很长，长到一行放不下，要折成两行，结尾是表情😀","command":"echo 二"}"#, "好了😀。".into());
        app.geo = Geo::of(w, tall);
        app.on_input(term::Input::Paste("长的一段😀\n".repeat(20)));
        app.on_input(term::Input::Paste("\n".into()));
        app.on_input(term::Input::Paste(format!("再说，{}结尾是表情😀", "后面接着说，".repeat(9))));
        app.on_input(term::Input::Key(Key::Enter, 0));
        frame(&mut app, 50, "");
        edges(&mut app, "Ran 2 commands");
        edges(&mut app, "[已粘贴 20 行]");
        edges(&mut app, "表情😀");
        let y = edges(&mut app, "Ran 2 commands");
        let x = app.geo.box_x + app.geo.indent + 3;
        click(&mut app, (x, y));
        let rows = redrawn(&mut app);
        assert!(rows.iter().any(|r| r.contains("$ 头一条")), "{}", rows.join("\n"));
        // 展开了：字右边的空白收起整段，左边的留白不算。
        let y = rows.iter().position(|r| r.contains("$ 头一条")).unwrap() as u16;
        let left = app.geo.box_x;
        click(&mut app, (left, y));
        assert!(redrawn(&mut app)[y as usize].contains("$ 头一条"));
        let right = left + app.geo.indent + app.geo.cw;
        click(&mut app, (right, y));
        assert!(!redrawn(&mut app).iter().any(|r| r.contains("$ 头一条")));
    }
    // 停在长的回答中间：顶上固定着那句话，输入框上面写着跳转到底部。
    for w in [60, 110] {
        let (mut app, _fake) = after_a_turn("app-ink-pin");
        app.geo = Geo::of(w, 20);
        frame(&mut app, 0, "");
        app.on_input(term::Input::Wheel(4));
        let y = edges(&mut app, "┃ 说一句");
        assert_eq!(y, 1);
        edges(&mut app, "跳转到底部");
        let to = (w / 2, app.input_y - 1);
        let right = app.geo.w - 2;
        click(&mut app, (right, to.1));
        assert!(!app.view.following());
        click(&mut app, to);
        assert!(app.view.following());
    }
}

/// 空闲的会话收到一封，马上就为它开回合：开以前的那一帧里它排着，开了以后在正文里，每一帧都正好有一处。撤回到一句都没有的首页也是。
#[test]
fn a_letter_to_an_idle_session_is_never_out_of_sight() {
    for empty in [false, true] {
        let (mut app, _fake) = after_a_turn("app-letter-idle");
        let sid = app.view.sid;
        while empty && app.core.undo(sid, &mut app.lp).is_some() {}
        app.view.bottom();
        frame(&mut app, 0, "");
        assert_eq!(app.geo.home, empty);
        let own = app.cwd.join("data/sessions").join(app.core.id(sid));
        std::fs::create_dir_all(own.join("inbox")).unwrap();
        let head = "{\"from\":\"019d0000-0000-7000-8000-0000abcd1234\",\"title\":\"别的\",\"hops\":1}\n";
        std::fs::write(own.join("inbox/1-1.json"), [head, "<session-message from=\"abcd1234\">\n来了😀\n</session-message>\n"].concat()).unwrap();
        drop(sys::dial(&own, true).unwrap());
        while app.core.noted(sid) == 0 {
            frame(&mut app, 1, "");
        }
        let seen = |app: &mut App, icon: &str| redrawn(app).iter().filter(|l| l.trim_start().starts_with(icon) && l.contains("会话 abcd1234 发来：来了😀")).count();
        assert_eq!((app.busy(), seen(&mut app, "↳")), (false, 1));
        while !app.busy() {
            frame(&mut app, 1, "");
            assert_eq!(seen(&mut app, "↳") + seen(&mut app, "┃"), 1);
        }
    }
}

/// `/context`：几种写法都认，说出现在多大、从哪里来；写错的、太小的只说怎么写，什么都不改。中英都有。
#[test]
fn the_context_command_tells_and_sets_the_window() {
    let _back = opt::Back;
    let (mut app, _fake) = after_a_turn("app-context");
    let sid = app.view.sid;
    let says = |app: &mut App, line: &str| {
        enter(app, line);
        (toast(app).to_owned(), app.core.window(sid))
    };
    let set = |s: &str| s.to_owned();
    assert_eq!(says(&mut app, "/context"), (set("上下文窗口未知，可用 /context 200k 设置"), 0));
    assert_eq!(says(&mut app, "/context 200k"), (set("上下文窗口 200k（本会话设置）"), 200_000));
    app.core.window_is(1_000_000);
    let use_ = "用法：/context 200k，最小 8k；/context default 恢复";
    for (typed, n, short) in [("1.5m", 1_500_000, "1.5M"), ("1M", 1_000_000, "1M"), ("8000", 8000, "8k"), ("12.5K", 12_500, "12.5k"), ("  128k  ", 128_000, "128k"), ("0200000", 200_000, "200k")] {
        assert_eq!(says(&mut app, &format!("/context {typed}")), (format!("上下文窗口 {short}（本会话设置，默认 1M）"), n), "{typed}");
    }
    for bad in ["7999", "7.9k", "0", "-1", "k", ".5m", "1.m", "1.5", "200 k", "200kb", "二十万😀", "99999999999999999999", "1000000m", "off", "１００k", "1e6", "+9000"] {
        assert_eq!(says(&mut app, &format!("/context {bad}")), (set(use_), 200_000), "{bad}");
    }
    assert_eq!(says(&mut app, "/context"), (set("上下文窗口 200k（本会话设置，默认 1M）"), 200_000));
    assert_eq!(says(&mut app, "/context default"), (set("上下文窗口 1M"), 1_000_000));
    opt::LANGUAGE.set(tx::language("en").unwrap());
    assert_eq!(says(&mut app, "/context 200k").0, "Context window 200k (set for this session; default 1M)");
    assert_eq!(says(&mut app, "/context x").0, "Usage: /context 200k, at least 8k, or /context default to reset");
    assert_eq!(says(&mut app, "/context default").0, "Context window 1M");
}
