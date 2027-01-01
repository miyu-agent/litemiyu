//! 输入框下面的子代理（`app/crew.rs`）的测试（`app_tests.rs` 的一个子模块）。派出去的是假的，只占着一行；真派的见伪终端的场景。
use super::super::crew::window;
use super::*;

const SPIN: [char; 11] = ['⠋', '⠙', '⠹', '⠸', '⠼', '⠴', '⠦', '⠧', '⠇', '⠏', ' '];

/// 整屏重画一遍，交回屏幕上的每一行，去掉颜色和行尾的空格，盲文都写成头一格的。前三个子代理做了 14 秒，后面的 5 秒。
fn screen(app: &mut App) -> Vec<String> {
    painted(app).iter().map(|r| r.replace(&SPIN[..10], "⠋")).collect()
}

/// 同上，盲文转到哪一格就是哪一格。
fn painted(app: &mut App) -> Vec<String> {
    app.core.aged(|i| if i < 3 { 14_100 } else { 5_100 });
    let (w, h) = (app.geo.w, app.geo.h);
    app.scr.reset(w, h);
    app.dirty = true;
    app.draw();
    assert!(!app.dirty);
    lines(app)
}

/// 刚重画过整屏的，屏幕上的每一行，去掉颜色和行尾的空格。侧边栏的不在里面。
pub fn lines(app: &App) -> Vec<String> {
    halves(app).0
}

/// 同上，侧边栏的另在后一份里；没有侧边栏的，后一份都是空的。
pub fn halves(app: &App) -> (Vec<String>, Vec<String>) {
    let (raw, h) = (String::from_utf8(app.scr.last.clone()).unwrap(), app.geo.h as usize);
    let mut rows = vec![String::new(); 2 * h];
    // 每一行写成：挪到行首、清掉旧的、字。
    let mut at = 0;
    for seq in raw.split("\x1b[").skip(1) {
        let (code, said) = seq.split_at(seq.find(|c: char| c.is_ascii_alphabetic()).unwrap() + 1);
        if let Some((y, x)) = code.strip_suffix('H').and_then(|to| to.split_once(';')) {
            at = y.parse::<usize>().unwrap() - 1 + if app.scr.side > 0 && x.parse() == Ok(app.geo.w + 1) { h } else { 0 };
        }
        rows[at] += said;
    }
    rows.iter_mut().for_each(|r| r.truncate(r.trim_end().len()));
    let side = rows.split_off(h);
    (rows, side)
}

/// 状态行下面的几行；头一行空着。
fn under(app: &mut App) -> Vec<String> {
    let mut rows = screen(app).split_off(app.foot_y as usize + 1);
    assert!(rows.is_empty() || rows.remove(0).is_empty());
    // 紧凑版里左边总有两列是空的，不写。
    if app.geo.w < opt::COMPACT_BELOW.get() as u16 {
        rows.iter_mut().for_each(|r| *r = r.strip_prefix("  ").unwrap_or(r).to_owned());
    }
    rows
}

fn key(app: &mut App, k: Key) {
    app.on_input(term::Input::Key(k, 0));
}

/// 等到屏幕上换成会话 `sid`。
fn until_on(app: &mut App, sid: SessionId) {
    while app.view.sid != sid || app.core.loading(sid) || app.next.is_some() {
        frame(app, 2, "");
    }
    frame(app, 0, "");
}

/// 说过一轮的会话，窗口 `w` 列、`h` 行，派了三个，头一个又派了两个。
fn crewed(name: &str, w: u16, h: u16) -> (App, crate::testkit::Fake, [SessionId; 6]) {
    let (mut app, fake) = after_a_turn(name);
    app.geo = Geo::of(w, h);
    let s = app.view.sid;
    let [a, b, c] = [("找没有测试的函数", 1234), ("改 parser", 2000), ("查过时的命令", 0)].map(|(t, n)| app.core.enlist(s, t, 14_000, n));
    let [d, e] = [("看 src/core", 0), ("看 src/net", 200)].map(|(t, n)| app.core.enlist(a, t, 5_000, n));
    app.dirty = true;
    app.draw();
    (app, fake, [s, a, b, c, d, e])
}

/// 画哪几个：占的行数总是一样多，没有画的那一头写着；选中的总画着，本来就画着的不滚。
#[test]
fn the_one_in_focus_is_always_drawn_and_the_height_never_jumps() {
    for (total, most, top) in (1..12).flat_map(|t| (1..7).flat_map(move |m| (0..14).map(move |k| (t, m, k)))) {
        let still = window(total, most, top, None);
        for aim in (0..total).map(Some).chain([None]) {
            let (from, to, up) = window(total, most, top, aim);
            let did = format!("{total} 个，至多 {most}，从 {top}，选中 {aim:?}：{from}..{to} {up}");
            assert!(from < to && to <= total, "{did}");
            assert_eq!(to - from + up as usize + (to < total) as usize, if total <= most { total } else { most + 1 }, "{did}");
            // 只画得下一个的，前后只写得下一头。
            assert!(up == (from > 0) || most == 1 && from > 0 && to < total, "{did}");
            assert!(aim.is_none_or(|a| (from..to).contains(&a)), "{did}");
            assert!(aim.is_some_and(|a| !(still.0..still.1).contains(&a)) || (from, to, up) == still, "{did}");
            assert_eq!(window(total, most, from, aim), (from, to, up), "{did}");
        }
    }
}

/// 几种宽度的样子：名字一列、在做什么一列、用量靠右；中间放不下的不写，再窄的截名字。
#[test]
fn the_rows_line_up_in_any_window() {
    let (mut app, _fake, [_, a, _, c, d, _]) = crewed("crew-look", 84, 30);
    app.core.pauses(c);
    let wide = [
        "  ● 主会话",
        "  ○ 找没有测试的函数（+2）  思考中                                   1.2k · 14s",
        "  ○ 改 parser               思考中                                     2k · 14s",
        "  ○ 查过时的命令            等待回复",
    ];
    assert_eq!(under(&mut app), wide);
    app.geo = Geo::of(110, 30);
    let far: Vec<String> = under(&mut app);
    assert_eq!(far.iter().map(|r| r.split_whitespace().collect::<Vec<_>>()).collect::<Vec<_>>(), wide.map(|r| r.split_whitespace().collect::<Vec<_>>()));
    // 记号和状态行的字同一列，右边也和它对齐。
    let foot = screen(&mut app)[app.foot_y as usize].clone();
    let left = |r: &str| r.len() - r.trim_start().len();
    assert!(far.iter().all(|r| left(r) == left(&foot)) && text::width(&far[1]) == (app.geo.text_x + app.geo.text_w) as usize, "{foot}\n{}", far.join("\n"));
    app.geo = Geo::of(44, 30);
    let narrow = [
        "  ● 主会话",
        "  ○ 找没有测试的函数（+2）   1.2k · 14s",
        "  ○ 改 parser               …  2k · 14s",
        "  ○ 查过时的命令            等待回复",
    ];
    assert_eq!(under(&mut app), narrow);
    app.geo = Geo::of(34, 30);
    let least = [
        "  ● 主会话",
        "  ○ 找没有测试的…  1.2k · 14s",
        "  ○ 改 parser        2k · 14s",
        "  ○ 查过时的命令   等待回复",
    ];
    assert_eq!(under(&mut app), least);
    // 切进去：它派的展开，别的收着。上边框右边写着名字，放不下的截短。
    app.geo = Geo::of(84, 30);
    app.visit(a.0);
    until_on(&mut app, a);
    let open = [
        "  ○ 主会话",
        "  ● 找没有测试的函数  思考中                                         1.2k · 14s",
        "  ├ ○ 看 src/core     思考中                                                 5s",
        "  └ ○ 看 src/net      思考中                                           200 · 5s",
        "  ○ 改 parser         思考中                                           2k · 14s",
        "  ○ 查过时的命令      等待回复",
    ];
    assert_eq!(under(&mut app), open);
    let tag = |app: &mut App| screen(app)[app.input_y as usize].clone();
    assert_eq!(tag(&mut app), format!(" ╭{} 子代理 · 找没有测试的函数 ╮", "─".repeat(53)));
    app.geo = Geo::of(30, 30);
    assert_eq!(tag(&mut app), " ╭── 子代理 · 找没有测试的… ╮");
    app.geo = Geo::of(44, 30);
    app.visit(d.0);
    until_on(&mut app, d);
    assert_eq!(under(&mut app)[2], "  ├ ● 看 src/core     思考中         5s");
}

/// 第几层太深的只画靠外的几层，记号前面写着第几层；后面还有别的，线接着往下画。
#[test]
fn deep_ones_say_how_deep_they_are() {
    let (mut app, _fake, [_, a, _, _, d, _]) = crewed("crew-deep", 80, 40);
    let mut last = d;
    for k in 3..7 {
        last = app.core.enlist(last, &format!("第 {k} 层"), 0, 0);
    }
    app.core.enlist(a, "再看一个", 0, 0);
    // 一层一层走进去很长，直接换过去。
    app.show(last);
    until_on(&mut app, last);
    let names: Vec<String> = under(&mut app).iter().map(|r| r.split("  思考").next().unwrap().trim_end().to_owned()).collect();
    // 只列五个：离开这一屏的写还有几个。
    assert_eq!(names, ["  ○ 主会话", "  上面还有 2 个", "  │ └ ○ 第 3 层", "  │   └ ○ 第 4 层", "  │   └ 5› ○ 第 5 层", "  │   └ 6› ● 第 6 层", "  还有 4 个"].map(String::from));
}

/// ↓ 从输入框走到底，↑ 走回来；Enter 切进去，焦点留着；别的键回输入框照打；x 停下选中的那一个。
#[test]
fn the_focus_walks_down_from_the_input_box_and_back() {
    let (mut app, _fake, [s, a, b, c, d, e]) = crewed("crew-walk", 80, 40);
    let row = |x: SessionId| Focus::Row(x.0);
    let walk = |app: &mut App, k: Key, want: &[Focus]| {
        for &to in want {
            key(app, k);
            frame(app, 0, "");
            assert_eq!(app.focus, to);
        }
    };
    walk(&mut app, Key::Down, &[row(s), row(a), row(b), row(c), row(c)]);
    assert!(under(&mut app)[3].starts_with("❯ ○ 查过时的命令") && !app.cursor.unwrap().2);
    walk(&mut app, Key::Up, &[row(b), row(a), row(s), Focus::Input]);
    // 输入框里有字的时候，↓ 归输入框。
    key(&mut app, Key::Char('字'));
    walk(&mut app, Key::Down, &[Focus::Input]);
    key(&mut app, Key::Back);
    walk(&mut app, Key::Down, &[row(s), row(a)]);
    key(&mut app, Key::Enter);
    until_on(&mut app, a);
    assert_eq!(app.focus, row(a));
    walk(&mut app, Key::Down, &[row(d), row(e), row(b)]);
    key(&mut app, Key::Char('好'));
    assert_eq!((app.focus, app.input.text()), (Focus::Input, "好"));
    key(&mut app, Key::Back);
    // 停下的是选中的，不是正在看的。
    walk(&mut app, Key::Down, &[row(s), row(a), row(d), row(e), row(b)]);
    key(&mut app, Key::Char('x'));
    assert_eq!((app.core.halted_ones(), app.input.text()), (vec![b], ""));
    // Esc 先离开这几行；输入框空着，看着的又没有在工作，再按一次回主会话。
    key(&mut app, Key::Esc);
    assert_eq!((app.focus, app.view.sid), (Focus::Input, a));
    key(&mut app, Key::Esc);
    until_on(&mut app, s);
}

/// 正看着子代理：状态行说的、「压缩」压的都是它，主会话不动。
#[test]
fn the_button_compacts_the_subagent_on_the_screen() {
    let _back = opt::Back;
    let (mut app, _fake) = after_running("crew-stuck", r#"{"description":"第二条","command":"seq 1 2000"}"#, "回答😀".into());
    let s = app.view.sid;
    let a = app.core.enlist(s, "找没有测试的函数", 14_000, 1234);
    app.geo = Geo::of(80, 40);
    app.core.window_is(4000);
    app.visit(a.0);
    until_on(&mut app, a);
    app.view.usage.used = 5000;
    app.dirty = true;
    frame(&mut app, 0, "");
    let at = (app.compact_x, app.foot_y);
    assert!(at.0 < app.geo.text_x + app.geo.text_w);
    // 它还没有说过话，没有可压的；主会话说过一轮，压的是它的话就压得动。
    let had = app.core.log(s).entries().len();
    click(&mut app, at);
    assert_eq!((told(&app), app.view.sid), (tx::NO_COMPACT.get(), a));
    assert_eq!((app.core.compacting(s), app.core.log(s).entries().len()), (false, had));
}

/// 看着子代理时 `/delete` 什么都不删，说一声怎么办；会话列表里当前的是主会话，不是它。
#[test]
fn delete_does_nothing_while_a_subagent_is_on_the_screen() {
    let (mut app, _fake, [s, a, ..]) = crewed("crew-delete", 80, 40);
    (0..2).for_each(|_| key(&mut app, Key::Down));
    key(&mut app, Key::Enter);
    until_on(&mut app, a);
    settled(&mut app, "/delete");
    assert_eq!((told(&app), app.view.sid), ("正在查看子代理，请回到主会话后再删除", a));
    assert!(!app.core.erasing() && app.core.enlisted().contains(&a) && !app.core.log(s).entries().is_empty());
    settled(&mut app, "/sessions");
    while app.look.is_some() {
        frame(&mut app, 2, "");
    }
    let m = app.menu.as_ref().unwrap();
    assert!(m.kind == Kind::Sessions && m.key() == app.core.id(s));
}

/// 在列表里确认了要删，这时它派的子代理又做起来了：不删，也不离开它。
#[test]
fn a_session_whose_subagent_went_back_to_work_is_neither_deleted_nor_left() {
    let (mut app, _fake, [s, ..]) = crewed("crew-erase", 80, 40);
    settled(&mut app, "/sessions");
    while app.look.is_some() {
        frame(&mut app, 2, "");
    }
    app.menu.as_mut().unwrap().ask = 2;
    app.erase();
    while app.core.erasing() {
        frame(&mut app, 2, "");
    }
    assert_eq!((told(&app), app.view.sid, app.menu.is_some()), ("无法删除：回答进行中，请中断或等待完成", s, true));
}

/// 焦点在的那一个没有了（按 `x` 停的、自己做完的）：留在同一行，也就是原来的下一个；它在最下面的，落到上面那个；一个都没有了，回输入框。别的没有了，
/// 焦点跟着原来那一个。
#[test]
fn the_focus_stays_on_its_line_when_that_subagent_is_gone() {
    let (mut app, _fake, [s, a, b, c, d, e]) = crewed("crew-gone", 80, 40);
    let more = [app.core.enlist(s, "第四个", 0, 0), app.core.enlist(s, "第五个", 0, 0)];
    let gone = |app: &mut App, x: SessionId| {
        app.core.vanish(x, &mut app.lp);
        app.dirty = true;
        frame(app, 0, "");
    };
    let on = |app: &mut App, x: SessionId, name: &str| {
        assert_eq!(app.focus, Focus::Row(x.0));
        let rows = under(app);
        assert!(rows.iter().any(|r| r.starts_with('❯') && r.contains(name)), "{rows:?}");
    };
    frame(&mut app, 0, "");
    (0..3).for_each(|_| key(&mut app, Key::Down));
    on(&mut app, b, "改 parser");
    // 停中间的。还没有重画就再按 ↓ 的，也从这一行往下走。
    key(&mut app, Key::Char('x'));
    assert_eq!(app.core.halted_ones(), [b]);
    gone(&mut app, b);
    on(&mut app, c, "查过时的命令");
    key(&mut app, Key::Char('x'));
    app.core.vanish(c, &mut app.lp);
    key(&mut app, Key::Down);
    app.dirty = true;
    frame(&mut app, 0, "");
    on(&mut app, more[1], "第五个");
    // 上面的自己做完了，焦点不换。派出来的跟着没有。
    [d, e, a].into_iter().for_each(|x| gone(&mut app, x));
    on(&mut app, more[1], "第五个");
    let last = app.core.enlist(s, "第六个", 0, 0);
    app.dirty = true;
    frame(&mut app, 0, "");
    // 选中的自己做完了，下面还有；停最后一个，下面没有了；停到一个不剩。
    gone(&mut app, more[1]);
    on(&mut app, last, "第六个");
    key(&mut app, Key::Char('x'));
    assert_eq!(app.core.halted_ones(), [last]);
    gone(&mut app, last);
    on(&mut app, more[0], "第四个");
    key(&mut app, Key::Char('x'));
    gone(&mut app, more[0]);
    assert!(app.focus == Focus::Input && app.crew.is_none() && app.cursor.unwrap().2);
    key(&mut app, Key::Char('好'));
    assert_eq!(app.input.text(), "好");
}

/// 窗口变矮，画得下的少了：选中的那一个照样画着，按 `x` 停的总是看得见的。
#[test]
fn the_one_in_focus_stays_on_screen_when_the_window_shrinks() {
    let (mut app, _fake, [s, ..]) = crewed("crew-shrink", 80, 40);
    for n in ["四", "五", "六", "七"] {
        app.core.enlist(s, n, 0, 0);
    }
    app.dirty = true;
    frame(&mut app, 0, "");
    (0..6).for_each(|_| key(&mut app, Key::Down));
    for h in [40, 16, 12, 16, 40] {
        app.geo = Geo::of(80, h);
        app.dirty = true;
        frame(&mut app, 0, "");
        let rows = under(&mut app);
        assert!(rows.iter().any(|r| r.starts_with('❯') && r.contains("五")), "{h} 行：{rows:?}");
    }
}

/// 鼠标：停在一行上亮一档，点一下切进去；滚轮只滚这几行；点「还有几个」翻一页。
#[test]
fn the_rows_can_be_clicked_and_scrolled() {
    let (mut app, _fake, [s, a, ..]) = crewed("crew-mouse", 60, 40);
    let more: Vec<SessionId> = (0..6).map(|k| app.core.enlist(s, &format!("第 {k} 个"), 0, 0)).collect();
    app.dirty = true;
    frame(&mut app, 0, "");
    let shown = |app: &mut App| -> Vec<String> { under(app)[1..].iter().map(|r| r.split("  ").nth(1).unwrap().replace(['○', ' '], "")).collect() };
    assert_eq!(shown(&mut app), ["找没有测试的函数（+2）", "改parser", "查过时的命令", "第0个", "第1个", "还有4个"]);
    let y = |app: &App, k: u16| app.foot_y + 2 + k;
    let at = (10, y(&app, 6));
    rest(&mut app, at);
    frame(&mut app, 0, "");
    assert_eq!(h(&app).lit, Spot::Mate(6));
    click(&mut app, at);
    frame(&mut app, 0, "");
    assert_eq!(shown(&mut app), ["上面还有4个", "第1个", "第2个", "第3个", "第4个", "第5个"]);
    let body = |app: &mut App| screen(app)[1..=app.body_h as usize].to_vec();
    let was = body(&mut app);
    app.on_input(term::Input::Wheel(-1));
    frame(&mut app, 0, "");
    assert_eq!(shown(&mut app), ["上面还有3个", "第0个", "第1个", "第2个", "第3个", "还有2个"]);
    assert_eq!(body(&mut app), was, "正文不动");
    let at = (10, y(&app, 1));
    click(&mut app, at);
    frame(&mut app, 0, "");
    assert_eq!(shown(&mut app)[0], "找没有测试的函数（+2）");
    // 用滚轮滚开以后，别的变了也不拉回来；换过去的那一个要看得见。
    let at = (10, y(&app, 5));
    app.at = at;
    app.on_input(term::Input::Wheel(3));
    frame(&mut app, 0, "");
    assert_eq!(shown(&mut app)[0], "上面还有3个");
    let at = (10, y(&app, 4));
    click(&mut app, at);
    until_on(&mut app, more[2]);
    assert_eq!(shown(&mut app)[3], "●第2个");
    // 焦点、正在看的都在别处，滚开了也不拉回来。
    app.at = at;
    app.on_input(term::Input::Wheel(-3));
    for _ in 0..2 {
        assert_eq!(shown(&mut app)[..2], ["找没有测试的函数（+2）", "改parser"]);
    }
    // 画着的时候还在，点的时候已经没有了的，不换过去。
    app.core.vanish(more[0], &mut app.lp);
    let at = (10, y(&app, 4));
    click(&mut app, at);
    assert!(app.next.is_none() && app.view.sid == more[2]);
    let at = (10, y(&app, 0));
    click(&mut app, at);
    until_on(&mut app, s);
    assert!(app.core.enlisted().contains(&a) && app.view.sid == s);
}

/// 有后台命令的时候，焦点先到状态行里的「1 个后台命令」，再到这几行，回来也经过它；在它上面按 Enter 打开面板。
#[test]
fn the_focus_passes_the_button_of_the_background_commands() {
    let (mut app, _fake) = after_running("crew-jobs", r#"{"description":"第二条","command":"sleep 1000","run_in_background":true}"#, "好".into());
    let s = app.view.sid;
    app.core.enlist(s, "甲", 0, 0);
    app.dirty = true;
    frame(&mut app, 0, "");
    let row = Focus::Row(s.0);
    for (k, to) in [(Key::Down, Focus::Jobs), (Key::Down, row), (Key::Up, Focus::Jobs), (Key::Up, Focus::Input), (Key::Down, Focus::Jobs), (Key::Enter, Focus::Jobs)] {
        assert!(app.panel.is_none());
        key(&mut app, k);
        frame(&mut app, 0, "");
        assert_eq!(app.focus, to);
    }
    assert!(app.panel.is_some());
    key(&mut app, Key::Esc);
    assert_eq!((app.panel.is_none(), app.focus), (true, Focus::Jobs));
    app.core.stop(s, &mut app.lp);
    while app.core.standing(s).0 > 0 {
        frame(&mut app, 2, "");
    }
    // 命令正好没有了，还没有重画。
    app.focus = Focus::Jobs;
    key(&mut app, Key::Enter);
    assert!(app.panel.is_none() && app.focus == Focus::Input);
}

/// 从子代理切回主会话，正文停在离开时的地方；看着的时候它没有了，离开以前还在。
#[test]
fn coming_back_lands_where_it_was_left() {
    let (mut app, _fake, [s, a, b, c, ..]) = crewed("crew-back", 60, 30);
    let body = |app: &mut App| screen(app)[1..=app.body_h as usize].to_vec();
    for up in [0, 1, 2] {
        app.view.bottom();
        (0..up).for_each(|_| key(&mut app, Key::PgUp));
        frame(&mut app, 0, "");
        let was = body(&mut app);
        app.visit(a.0);
        until_on(&mut app, a);
        assert!(body(&mut app) != was);
        // 做着、没有做着的，框空着按 ← 都回主会话，同 `homeward`；它的一行选中着的，先回到框里。
        if up == 0 {
            app.focus = Focus::Row(a.0);
            key(&mut app, Key::Left);
            assert_eq!((app.focus, app.view.sid), (Focus::Input, a));
            key(&mut app, Key::Left);
        } else {
            assert!(app.homeward());
        }
        until_on(&mut app, s);
        assert_eq!((body(&mut app), app.homeward()), (was, false), "翻上去 {up} 页");
    }
    app.visit(a.0);
    until_on(&mut app, a);
    [b, c, a].iter().for_each(|&k| app.core.vanish(k, &mut app.lp));
    app.dirty = true;
    frame(&mut app, 0, "");
    assert_eq!((app.core.enlisted(), app.crew.is_some(), app.input.agent.is_empty()), (vec![a], true, false));
    key(&mut app, Key::Esc);
    until_on(&mut app, s);
    assert!(!app.core.leads() && app.crew.is_none() && app.input.agent.is_empty() && app.foot_y == 29);
}

/// 用时在走的，一秒只画一次，没有别的醒来；换了一步当场画；都停下了、都没有了，不再醒。没有子代理的时候什么都没有。
#[test]
fn nothing_ticks_once_all_of_them_have_stopped() {
    let (mut app, _fake) = after_a_turn("crew-tick");
    // 刚完的那一回合还有一拍没有走完。
    while app.lp.armed(T_TICK) {
        frame(&mut app, 500, "");
    }
    assert!(app.crew.is_none() && !app.lp.armed(T_CREW));
    let s = app.view.sid;
    let [a, b] = ["甲", "乙"].map(|t| app.core.enlist(s, t, 0, 0));
    // 名字一列多宽只看子代理的，不看主会话那一行。
    let rows = under(&mut app);
    assert!(rows[0] == "  ● 主会话" && rows[1].starts_with("  ○ 甲  思考中  "), "{rows:?}");
    app.core.aged(|_| 5_600);
    app.dirty = true;
    frame(&mut app, 0, "");
    assert!(app.lp.armed(T_CREW) && !app.lp.armed(T_TICK));
    // 到了整秒画一次，两行一起走；画的只有这几行。
    let (t0, n) = (fmt::mono_ms(), app.scr.frames);
    for k in 0..2 {
        app.scr.last.clear();
        while app.scr.frames == n + k {
            frame(&mut app, 5_000, "");
        }
        let drawn = String::from_utf8(app.scr.last.clone()).unwrap();
        assert_eq!((drawn.matches(&format!("{}s", 6 + k)).count(), drawn.contains("主会话")), (2, false), "{drawn:?}");
    }
    assert!((1_300..5_000).contains(&(fmt::mono_ms() - t0)) && app.scr.frames == n + 2);
    // 窗口太小、什么都不画的时候醒过这一次就不再醒，放大以后接着走。
    let sized = |app: &mut App, w, h| {
        app.geo = Geo::of(w, h);
        app.scr.reset(w, h);
        app.dirty = true;
        frame(app, 0, "");
    };
    sized(&mut app, 12, 4);
    app.count_on();
    while app.lp.armed(T_CREW) {
        frame(&mut app, 5_000, "");
    }
    assert!(app.geo.small());
    sized(&mut app, 100, 30);
    assert!(app.lp.armed(T_CREW));
    // 只换了一步的不重画整屏，马上画这几行；停下了的整屏重画。
    app.heed();
    assert!(!app.dirty);
    app.lp.timer_del(T_CREW);
    app.crew.as_mut().unwrap().sign.1 += 1; // 上一次看的时候在做别的
    app.heed();
    assert!(!app.dirty && app.lp.armed(T_CREW));
    app.core.pauses(a);
    app.heed();
    assert!(app.dirty);
    app.core.vanish(b, &mut app.lp);
    frame(&mut app, 0, "");
    assert!(!app.lp.armed(T_CREW) && app.crew.is_some());
    app.core.vanish(a, &mut app.lp);
    app.dirty = true;
    frame(&mut app, 0, "");
    assert!(!app.lp.armed(T_TICK) && !app.lp.armed(T_CREW) && app.crew.is_none());
}

/// 焦点的那一行：第几行、写着什么（不算用时）。
fn pointed(app: &mut App) -> (usize, String) {
    let all = screen(app);
    let y = all.iter().rposition(|r| r.trim_start().starts_with('❯')).unwrap_or_else(|| panic!("{}", all.join("\n")));
    (y, all[y].trim_start().split("  ").next().unwrap().to_owned())
}

/// 人在这几行里选的时候，别的做完了：箭头留在屏幕上的同一行，选中的还是同一个；拿掉以后箭头会挪的先留着，暗的，焦点走开就收走。
#[test]
fn the_pointer_stays_put_while_the_others_finish() {
    let (mut app, _fake, [s, a, b, c, ..]) = crewed("crew-put", 80, 40);
    let names = |app: &mut App| under(app).iter().map(|r| r.trim_start_matches(['❯', ' ']).split("  ").next().unwrap().to_owned()).collect::<Vec<_>>();
    (0..2).for_each(|_| key(&mut app, Key::Down));
    key(&mut app, Key::Down);
    frame(&mut app, 0, "");
    let was = pointed(&mut app);
    assert_eq!((app.focus, &*was.1), (Focus::Row(b.0), "❯ ○ 改 parser"));
    // 上面的做完了：这几行少一行，输入框下来一行，箭头不动。
    app.core.finishes(a, &mut app.lp);
    assert_eq!((pointed(&mut app), names(&mut app).len()), (was.clone(), 3));
    // 下面的做完了：先留着，写着完成。
    app.core.finishes(c, &mut app.lp);
    assert_eq!((pointed(&mut app), names(&mut app)), (was.clone(), ["● 主会话", "○ 改 parser", "○ 查过时的命令"].map(String::from).to_vec()));
    assert!(under(&mut app)[2].contains("  完成  "));
    // 选中的自己做完了，留在原位；按 `Enter` 进去的就是它。
    app.core.finishes(b, &mut app.lp);
    assert_eq!((pointed(&mut app), app.focus), (was, Focus::Row(b.0)));
    // 做完了的走不过去。
    key(&mut app, Key::Down);
    frame(&mut app, 0, "");
    assert_eq!(app.focus, Focus::Row(b.0));
    key(&mut app, Key::Enter);
    until_on(&mut app, b);
    assert!(app.core.led(b) && under(&mut app)[1].starts_with("❯ ● 改 parser"));
    // 焦点走开：留着的收走；正看着的那一个，回到主会话、焦点回到输入框才收。
    key(&mut app, Key::Up);
    frame(&mut app, 0, "");
    assert!(app.core.led(b) && !app.core.led(c));
    key(&mut app, Key::Enter);
    until_on(&mut app, s);
    assert_eq!(names(&mut app), ["● 主会话", "○ 改 parser"]);
    key(&mut app, Key::Esc);
    frame(&mut app, 0, "");
    assert!(!app.core.leads() && app.crew.is_none());
}

/// 同上，列不完、滚着的：随便哪几个先做完，箭头都不动，直到它自己走开；打字、滚轮以后留着的都收走。收着的那几个不留。
#[test]
fn the_pointer_stays_put_in_a_long_list() {
    let mut x = std::env::var(own!("TEST_SEED")).ok().map_or(7, |s| s.parse::<u64>().unwrap());
    let mut below = |n: usize| {
        x = x.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
        (x >> 33) as usize % n
    };
    for round in 0..40 {
        let (mut app, _fake) = after_a_turn("crew-long");
        app.geo = Geo::of(80, [40, 24, 16][round % 3]);
        let s = app.view.sid;
        let mut left: Vec<SessionId> = (0..3 + below(9)).map(|k| app.core.enlist(s, &format!("第{k}个"), 0, 0)).collect();
        let hidden = app.core.enlist(left[0], "收着的", 0, 0);
        app.dirty = true;
        frame(&mut app, 0, "");
        let steps = 1 + below(left.len() + 1);
        for _ in 0..steps {
            key(&mut app, Key::Down);
            frame(&mut app, 0, "");
        }
        let (was, focus) = (pointed(&mut app), app.focus);
        let head = |s: &str| s.split('（').next().unwrap().to_owned();
        app.core.finishes(hidden, &mut app.lp);
        assert!(!app.core.led(hidden));
        while !left.is_empty() {
            let k = left.swap_remove(below(left.len()));
            app.core.finishes(k, &mut app.lp);
            let now = pointed(&mut app);
            assert_eq!((now.0, head(&now.1), app.focus), (was.0, head(&was.1), focus), "第 {round} 轮\n{}", screen(&mut app).join("\n"));
        }
        match round % 2 {
            0 => app.on_input(term::Input::Paste("字".into())),
            _ => key(&mut app, Key::Esc),
        }
        frame(&mut app, 0, "");
        assert!(!app.core.leads() && app.crew.is_none(), "第 {round} 轮");
    }
}

/// 两个子代理做完、放开了，它们的编号没有了；这时 `/delete` 当前的会话，照样删掉、换到新的。
#[test]
fn a_session_is_deleted_after_its_subagents_are_gone() {
    let (mut app, _fake, [s, a, b, ..]) = crewed("crew-gone", 80, 30);
    for kid in [a, b] {
        // 在别处说完的一轮，见 [`App::on_core`]。
        app.began.push((kid, 0));
    }
    app.began.push((s, 7));
    app.core.enlisted().into_iter().rev().for_each(|k| app.core.vanish(k, &mut app.lp));
    while app.core.leads() {
        frame(&mut app, 1, "");
    }
    let mut all = 0;
    app.core.each(&mut |_, _| all += 1);
    assert_eq!(all, 1, "它们的格子收走了");
    let id = app.core.id(s).to_owned();
    app.on_input(term::Input::Paste("/delete".into()));
    key(&mut app, Key::Enter);
    assert!(app.core.id(app.view.sid) != id && app.began.iter().all(|x| x.0 != s), "{:?}", app.began);
    while app.core.erasing() {
        frame(&mut app, 1, "");
    }
    assert!(app.toast.as_ref().is_some_and(|t| t.text.starts_with("已删除")));
}

/// 做完的子代理收走以后，记着它的一份也去掉：它的编号给了下一个会话，那一个不带着它的。看着派它们的会话、看着别的会话、看着它派的一个再离开，
/// 都一样。
#[test]
fn what_is_known_of_a_subagent_goes_with_it() {
    for from in 0..3 {
        let (mut app, _fake, [s, a, b, c, d, e]) = crewed(&format!("crew-forget-{from}"), 80, 30);
        let cwd = app.core.cwd(s).to_owned();
        if from > 0 {
            let other = app.core.new_session(&cwd).unwrap();
            app.show(if from == 1 { other } else { d });
        }
        frame(&mut app, 1, "");
        app.began.clear();
        app.began.extend([(a, 0), (b, 5), (s, 7)]);
        frame(&mut app, 1, "");
        assert_eq!(app.began.len(), 3, "{from} 还在的都记着");
        [e, d, c, b, a].into_iter().for_each(|k| app.core.doom(k, &mut app.lp));
        for _ in 0..50 {
            frame(&mut app, 1, "");
        }
        if from == 2 {
            assert!(app.core.leads(), "人看着的一个、派它的那个留着");
            app.show(s);
            // 按下去的那一下就画了，核心的下一件事在后面。
            app.draw();
            frame(&mut app, 1, "");
        }
        assert!(!app.core.leads(), "{from} 都收走了");
        let left: Vec<_> = app.began.iter().filter(|b| b.0 != s).collect();
        assert!(left.is_empty(), "{from} {left:?}");
        assert!(app.core.new_session(&cwd).unwrap().0 <= e.0, "{from} 编号又用上了");
    }
}

/// 开着模型、思考强度的列表时点了下面的子代理：换过去，列表关掉，不然选定改的是子代理。
#[test]
fn a_click_on_a_subagent_closes_what_was_chosen_for_the_session() {
    let (mut app, _fake, [s, a, ..]) = crewed("crew-list", 80, 40);
    for kind in [Kind::Models, Kind::Efforts] {
        app.choose(kind, "");
        frame(&mut app, 0, "");
        let row = app.crew.as_ref().unwrap().rows.iter().position(|r| *r == super::super::crew::Row::Talk(a.0)).unwrap();
        let at = (10, app.foot_y + 2 + row as u16);
        click(&mut app, at);
        until_on(&mut app, a);
        assert!(app.menu.is_none());
        app.show(s);
        until_on(&mut app, s);
    }
}
