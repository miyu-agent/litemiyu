//! 能选的列表开着的时候：鼠标停在一条上就选中它，点一下和按 `Enter` 一样；粘贴、没有用处的组合键不关掉它。做法照旧版。
use super::*;

/// 开着的列表里写着 `said` 的那一行，在屏幕的哪一格。
fn at(app: &App, said: &str) -> (u16, u16) {
    let (m, r, mut line) = (app.menu.as_ref().unwrap(), app.panel_at, Line::new());
    let row = (0..r.h).find(|&k| (m.draw(&app.geo, k, r.h, &mut line), line.text.contains(said)).1);
    (app.geo.text_x + 3, r.y + row.unwrap_or_else(|| panic!("没有写着{said}的")))
}

fn picked(app: &App) -> &str {
    app.menu.as_ref().map_or("", |m| m.key())
}

fn open(app: &mut App, kind: Kind, all: &str) {
    app.menu = Some(Menu::new(kind, all.into(), tx::NO_MATCH));
    frame(app, 0, "");
}

fn press(app: &mut App, c: char, mods: u8) {
    app.on_input(term::Input::Key(Key::Char(c), mods));
}

/// 停上去就选中，列表不挪；滚轮归列表，正文不动，框外面的照旧滚正文。滚命令、强度、预设的，选中的跟着指针；滚会话、模型的，选中的留在原处。
#[test]
fn the_mouse_picks_and_the_wheel_rolls_in_every_list() {
    let _back = opt::Back;
    let (mut app, _fake) = after_a_turn("app-list-mouse");
    app.on_input(term::Input::Wheel(-1));
    frame(&mut app, 0, "");
    let all: String = (10..40).map(|i| format!("k{i}\t第 {i} 条😀\t\t\t \n")).collect();
    for kind in [Kind::Commands, Kind::Sessions, Kind::Models, Kind::Efforts, Kind::Presets] {
        open(&mut app, kind, &all);
        let body = app.view.at(0);
        let to = at(&app, "第 14 条");
        rest(&mut app, to);
        frame(&mut app, 0, "");
        assert_eq!((picked(&app), at(&app, "第 14 条")), ("k14", to));
        // 停在边框上，选中的不变。
        let edge = (to.0, app.panel_at.y);
        mouse(&mut app, Act::Move, edge);
        assert_eq!(picked(&app), "k14");
        mouse(&mut app, Act::Move, to);
        (0..3).for_each(|_| app.on_input(term::Input::Wheel(1)));
        frame(&mut app, 0, "");
        let stays = matches!(kind, Kind::Sessions | Kind::Models);
        assert_eq!((picked(&app), at(&app, "第 17 条"), app.view.at(0)), (if stays { "k14" } else { "k17" }, to, body));
        // 点下去的总是指着的那一条。
        mouse(&mut app, Act::Press, to);
        assert_eq!(picked(&app), "k17");
        // 动了键盘，选中的又到正中；窗口变了也是。
        app.on_input(term::Input::Key(Key::Down, 0));
        frame(&mut app, 0, "");
        let mid = at(&app, "第 18 条");
        assert_ne!(mid, to);
        mouse(&mut app, Act::Move, (mid.0, mid.1 + 1));
        frame(&mut app, 0, "");
        assert_eq!((picked(&app), at(&app, "第 19 条").1), ("k19", mid.1 + 1));
        app.resize();
        app.geo = Geo::of(60, 20);
        frame(&mut app, 0, "");
        assert_eq!(at(&app, "第 19 条").1, mid.1);
        app.at = (5, 1);
        app.on_input(term::Input::Wheel(-1));
        frame(&mut app, 0, "");
        assert!(app.view.at(0) != body && picked(&app) == "k19", "框外面的滚轮滚正文");
        app.on_input(term::Input::Wheel(1));
        app.menu = None;
        frame(&mut app, 0, "");
    }
}

/// 点一下和按 `Enter` 一样：命令执行，模型、强度换上，会话切换过去。
#[test]
fn a_click_does_what_enter_does() {
    let _back = opt::Back;
    // 一下一下分开点的，不是双击。
    let click = |app: &mut App, to| {
        app.hand().calm = 0;
        click(app, to);
    };
    let (mut app, _fake) = after_a_turn("app-list-click");
    press(&mut app, '/', 0);
    press(&mut app, 's', 0);
    frame(&mut app, 0, "");
    let to = at(&app, "/status");
    click(&mut app, to);
    assert!(app.menu.as_ref().is_some_and(|m| m.kind == Kind::Status) && app.input.is_empty());
    for vim in [0, 1] {
        opt::MODE.set(vim);
        // Vim 正在输入搜索的字，点一下就换，不用再点一次。
        open(&mut app, Kind::Models, "a/b\tb\t\t\t \nmine/c\tc😀\t\t\t \n");
        press(&mut app, '/', 0);
        press(&mut app, 'c', 0);
        frame(&mut app, 0, "");
        assert!(vim == 0 || app.menu.as_ref().unwrap().typing);
        app.menu.as_mut().unwrap().typed.clear();
        app.menu.as_mut().unwrap().filter();
        frame(&mut app, 0, "");
        let to = at(&app, "c😀");
        click(&mut app, to);
        assert_eq!((app.menu.is_none(), app.core.chosen(app.view.sid).0), (true, "mine/c"), "{}", toast(&app));
        app.toast = None;
        open(&mut app, Kind::Efforts, "low\tlow\t\t\t \nhigh\thigh😀\t\t\t \n");
        let to = at(&app, "high");
        // 按下以后挪开的不算。
        mouse(&mut app, Act::Press, to);
        mouse(&mut app, Act::Release, (to.0, to.1 - 1));
        assert_eq!(picked(&app), "high");
        click(&mut app, to);
        assert!(app.menu.is_none());
        // 没有这个会话：列表关了。
        open(&mut app, Kind::Sessions, "x1\t甲\t0 \t刚才\t \nx2\t乙😀\t0 \t刚才\t \n");
        let (one, two, g) = (at(&app, "甲"), at(&app, "乙"), app.geo);
        press(&mut app, ' ', 0);
        frame(&mut app, 0, "");
        // 勾着的时候名字左边多一格，点它是勾上、取消；问着的不再问。
        app.menu.as_mut().unwrap().ask = 1;
        click(&mut app, (g.text_x, two.1));
        assert_eq!((app.menu.as_ref().unwrap().doomed(), app.menu.as_ref().unwrap().ask), (vec!["x1".to_string(), "x2".into()], 0));
        click(&mut app, (g.box_x + 1, one.1));
        assert_eq!((app.menu.as_ref().unwrap().doomed(), picked(&app)), (vec!["x2".to_string()], "x1"));
        click(&mut app, two);
        assert!(app.menu.is_none());
        app.toast = None;
    }
}

/// 问要不要删的时候，鼠标停到别的一条上就不再问；确认了、在等安静的时候只移动鼠标换不了：删的是问的那一条。按下、滚动的都不删了。
#[test]
fn the_mouse_never_changes_what_is_about_to_be_deleted() {
    let _back = opt::Back;
    let (mut app, _fake) = after_a_turn("app-list-ask");
    open(&mut app, Kind::Sessions, "x1\t甲\t0 \t刚才\t \nx2\t乙😀\t0 \t刚才\t \n");
    let (one, two) = (at(&app, "甲"), at(&app, "乙"));
    let ask = |app: &App| app.menu.as_ref().unwrap().ask;
    for step in [2, 3] {
        app.menu.as_mut().unwrap().ask = step;
        rest(&mut app, two);
        assert_eq!((picked(&app), ask(&app)), ("x1", step));
        // 按下、滚动是在做别的了：一个也不删。
        app.on_input(term::Input::Wheel(1));
        assert_eq!(ask(&app), 0);
        app.menu.as_mut().unwrap().ask = step;
        mouse(&mut app, Act::Press, one);
        assert_eq!((picked(&app), ask(&app)), ("x1", 0));
        mouse(&mut app, Act::Release, (0, 0));
    }
    app.menu.as_mut().unwrap().ask = 1;
    rest(&mut app, one);
    assert_eq!((picked(&app), ask(&app)), ("x1", 1), "还停在问的那一条上，接着问");
    rest(&mut app, two);
    assert_eq!((picked(&app), ask(&app)), ("x2", 0));

    open(&mut app, Kind::Presets, "mine\tmine\t\t\t \nother\tother😀\t\t\t \n");
    let (one, two) = (at(&app, "mine"), at(&app, "other"));
    press(&mut app, 'd', 0);
    assert!(toast(&app).contains("mine") && ask(&app) == 1 && app.held);
    rest(&mut app, one);
    assert!(toast(&app).contains("mine") && ask(&app) == 1);
    rest(&mut app, two);
    assert_eq!((toast(&app), ask(&app), app.held), ("", 0, false));
    press(&mut app, 'd', 0);
    assert!(toast(&app).contains("other") && ask(&app) == 1, "重新问，问的是新的一条");
}

/// 双击一张预设：头一下弹出询问，第二下落在它上面，不算回答；过一会儿再点才算，等多久照双击的那一项配置。询问换成手写的：要问的会话得说过很多。
#[test]
fn a_double_click_does_not_answer_the_question_it_opened() {
    let _back = opt::Back;
    // 改长了，机器忙的时候也不会等过头。
    opt::DOUBLE_CLICK_MS.set(5000);
    let (mut app, _fake) = after_a_turn("app-list-double");
    let kind = |app: &App| app.menu.as_ref().map(|m| m.kind as u8);
    let ask = |app: &mut App| {
        open(app, Kind::Ask, "yes\t确认\t\t\t\nno\t取消\t\t\t\n");
        app.menu.as_mut().unwrap().typed = "full".into();
    };
    enter(&mut app, "/preset");
    frame(&mut app, 0, "");
    let to = at(&app, words::preset("bare"));
    click(&mut app, to);
    assert_eq!((kind(&app), &*app.core.preset(app.view.sid)), (None, "bare"));
    assert!(app.hand().calm > fmt::mono_ms() + 2000, "没有照双击的那一项等");
    ask(&mut app);
    for said in ["确认", "取消"] {
        let to = at(&app, said);
        click(&mut app, to);
        assert_eq!((kind(&app), &*app.core.preset(app.view.sid)), (Some(Kind::Ask as u8), "bare"));
    }
    app.hand().calm = 0;
    let to = at(&app, "取消");
    click(&mut app, to);
    frame(&mut app, 0, "");
    assert_eq!((kind(&app), picked(&app)), (Some(Kind::Presets as u8), "full"));
    ask(&mut app);
    app.hand().calm = 0;
    let to = at(&app, "确认");
    click(&mut app, to);
    assert_eq!((kind(&app), &*app.core.preset(app.view.sid)), (None, "full"));
}

/// 开着哪一种列表、面板都一样：没有用处的组合键不理会，粘贴的进搜索或者输入框，清空输入框的键照常；没有字可清的时候不叫人按退出的键，它在这时不退出。框都留着。
#[test]
fn no_list_closes_because_of_a_key_that_does_nothing_there() {
    let _back = opt::Back;
    let (mut app, _fake) = after_a_turn("app-list-stays");
    app.view.usage = footer::Usage { used: 5000, ..Default::default() };
    let draft = "没写完的😀 草稿";
    let all = "a\t甲 a\t\t\t\nb\t乙 a😀\t\t\t\n";
    for vim in [0, 1] {
        opt::MODE.set(vim);
        for kind in [None, Some(Kind::Sessions), Some(Kind::Models), Some(Kind::Presets), Some(Kind::Efforts), Some(Kind::Jump), Some(Kind::Status), Some(Kind::Help), Some(Kind::Ask)] {
            app.input.replace(draft);
            (app.menu, app.panel) = (None, None);
            match kind {
                None => app.panel = Some(Panel::of(app.view.sid)),
                Some(k) if k.shows() => app.open_sheet(k),
                Some(k) => app.menu = Some(Menu::new(k, all.into(), tx::NO_MATCH)),
            }
            frame(&mut app, 0, "");
            app.toast = None;
            // `/status` 把里面写的几样记在这里。
            let typed = app.menu.as_ref().map(|m| m.typed.clone()).unwrap_or_default();
            let now = |app: &App| (app.panel.is_some(), app.menu.as_ref().map(|m| m.kind as u8));
            let was = now(&app);
            for (key, mods) in [('w', CTRL), ('o', CTRL), ('u', CTRL), ('y', CTRL), ('x', term::ALT), ('b', term::ALT), ('t', CTRL | term::ALT)] {
                press(&mut app, key, mods);
                assert_eq!((now(&app), app.input.text(), toast(&app)), (was, draft, ""), "{was:?} {key} {mods}");
            }
            for (key, mods) in [(Key::Left, CTRL), (Key::Back, CTRL), (Key::Del, term::ALT), (Key::Home, SHIFT)] {
                app.on_input(term::Input::Key(key, mods));
                assert_eq!((now(&app), app.input.text()), (was, draft), "{was:?} {mods}");
            }
            // 打开输入历史的键在别的列表里也不起作用。
            if kind.is_some() {
                press(&mut app, 'r', CTRL);
                assert_eq!((now(&app), app.input.text(), app.jumping.is_some()), (was, draft, false), "{was:?}");
            }
            app.on_input(term::Input::Paste("贴的\n字".into()));
            let finds = kind.is_some_and(Kind::finds);
            assert_eq!((now(&app), app.input.text() == draft), (was, finds), "{was:?}：{}", app.input.text());
            assert_eq!(app.menu.as_ref().map_or("", |m| &m.typed), if finds { "贴的 字" } else { &typed });
            press(&mut app, 'c', CTRL);
            assert_eq!((now(&app), app.input.text(), toast(&app)), (was, "", tx::INPUT_CLEARED.get()), "{was:?}");
            app.toast = None;
            press(&mut app, 'c', CTRL);
            assert_eq!((now(&app), toast(&app)), (was, ""), "{was:?}");
            press(&mut app, 'd', CTRL);
            assert_eq!((now(&app), app.quit), (was, false), "{was:?}");
        }
    }
    (app.menu, app.panel) = (None, None);
    press(&mut app, 'c', CTRL);
    assert_eq!(toast(&app), "按 Ctrl+D 退出");
    press(&mut app, 'd', CTRL);
    assert!(app.quit, "关了以后照常退出");
}

/// 按下以后、松开以前列表变了，指着的换了一条：不算点。双击一条命令，第二下落在刚打开的列表上，也不算。
#[test]
fn a_click_only_takes_what_was_under_the_press() {
    let _back = opt::Back;
    let (mut app, _fake) = after_a_turn("app-list-moved");
    let all = |ids: &[&str]| ids.iter().map(|i| format!("mine/{i}\t{i}😀\t\t\t \n")).collect::<String>();
    open(&mut app, Kind::Models, &all(&["a", "b", "c"]));
    let to = at(&app, "a😀");
    let was = app.core.chosen(app.view.sid).0.to_owned();
    mouse(&mut app, Act::Press, to);
    app.menu.as_mut().unwrap().fill(all(&["b", "c", "a"]), "mine/a");
    frame(&mut app, 0, "");
    mouse(&mut app, Act::Release, to);
    assert!(app.menu.is_some() && app.core.chosen(app.view.sid).0 == was, "{}", app.core.chosen(app.view.sid).0);
    let to = at(&app, "c😀");
    click(&mut app, to);
    assert_eq!((app.menu.is_none(), app.core.chosen(app.view.sid).0), (true, "mine/c"));
    app.hand().calm = 0;
    app.input.replace("/preset");
    app.refresh_menu();
    frame(&mut app, 0, "");
    let to = at(&app, "/preset");
    click(&mut app, to);
    frame(&mut app, 0, "");
    let used = app.core.preset(app.view.sid);
    for name in ["bare", "full"] {
        let to = at(&app, words::preset(name));
        click(&mut app, to);
        assert!(app.menu.is_some() && app.core.preset(app.view.sid) == used, "{name}");
    }
}

/// 问要不要删一张预设，贴了字以后那一句收起来了：再按 `d` 是重新问。
#[test]
fn pasting_stops_asking_whether_to_delete_a_preset() {
    let _back = opt::Back;
    let (mut app, _fake) = after_a_turn("app-list-ask-paste");
    open(&mut app, Kind::Presets, "mine\tmine\t\t\t \n");
    press(&mut app, 'd', 0);
    assert!(toast(&app).contains("mine"));
    app.on_input(term::Input::Paste("贴的😀".into()));
    assert_eq!((toast(&app), app.menu.as_ref().unwrap().ask), ("", 0));
    press(&mut app, 'd', 0);
    assert!(toast(&app).contains("mine") && app.menu.as_ref().unwrap().ask == 1);
}

/// 窗口宽度变了，框里的行重新折过，选中的字不作数；只变了高度的留着。
#[test]
fn what_is_selected_in_a_box_is_let_go_when_its_lines_fold_again() {
    let (mut app, _fake) = after_a_turn("app-list-refit");
    let (w, _) = Term::size();
    for kind in [Kind::Status, Kind::Help] {
        for (was, kept) in [(w, true), (w + 1, false)] {
            app.geo = Geo::of(was, 21);
            app.scr.reset(was, 21);
            app.open_sheet(kind);
            frame(&mut app, 0, "");
            let (x, y) = (app.panel_at.x + 4, app.panel_at.y + 2);
            mouse(&mut app, Act::Press, (x, y));
            mouse(&mut app, Act::Drag, (x + 6, y));
            assert!(app.holds(), "{was} 没有选中");
            app.resize();
            assert_eq!(app.holds(), kept, "{was}");
            mouse(&mut app, Act::Release, (x + 6, y));
            clipped();
        }
    }
}
