//! 正文里的本机路径：在的才加下划线、才打开，问的时候不等它。
use super::super::super::path::tests::HOLD;
use super::*;

/// 等正在问的那一个问完，画一帧。
fn settle(app: &mut App) {
    while h(app).look.as_ref().is_some_and(|l| l.found().is_none()) {
        app.lp.timer(1, T_FRAME);
        app.lp.wait(&mut Vec::new());
    }
    frame(app, 0, "");
}

/// 正文里第一处写着 `word` 的那一格。
fn cell(app: &App, word: &str) -> (u16, u16) {
    let left = app.geo.box_x + app.geo.indent + 2;
    (1..=app.body_h).flat_map(|y| (left..app.geo.w).map(move |x| (x, y))).find(|&(x, y)| app.view.word(y - 1, app.col(x), &|_, _, _| None).is_some_and(|w| w.0 == word)).unwrap_or_else(|| panic!("屏上没有 {word}"))
}

#[test]
fn only_a_path_that_exists_is_marked_and_opens() {
    let away = if cfg!(target_os = "macos") { "/System/Library/CoreServices/SystemVersion.plist" } else { "/proc/meminfo" };
    let said = &*"改好了（src/主😀.rs:12），另见 `run.desktop`、没有.md 和[说明](src/主😀.rs#L3)，还有[丢了](docs/丢了.md)、[家](file:///proc/meminfo)。\n\n最后一行😀".replace("/proc/meminfo", away);
    let (mut app, _fake) = after_saying("app-path", said.into());
    let dir = app.cwd.canonicalize().unwrap();
    std::fs::create_dir(dir.join("src")).unwrap();
    std::fs::write(dir.join("src/主😀.rs"), "").unwrap();
    std::fs::write(dir.join("run.desktop"), "").unwrap();
    let (dir, file) = (dir.to_str().unwrap().to_owned(), dir.join("src/主😀.rs").to_str().unwrap().to_owned());
    // 每一格都停一下：在路径上的，标出来的正好是那几格。
    let (mut seen, left) = (std::collections::BTreeMap::new(), app.geo.box_x + app.geo.indent + 2);
    for y in 1..=app.body_h {
        for x in left - 1..app.geo.w {
            rest(&mut app, (x, y));
            settle(&mut app);
            let (word, link) = (app.view.word(y - 1, app.col(x), &|_, _, _| None).filter(|_| x >= left), if h(&app).place.is_none() { h(&app).said.clone() } else { String::new() });
            let want = match (word.as_ref().map_or("", |w| &w.0), &*link) {
                ("", "src/主😀.rs#L3") | ("src/主😀.rs", "") => &file,
                ("run.desktop", "") => &dir,
                ("", link) if link.strip_prefix("file://") == Some(away) => away,
                (_, link) => link,
            };
            assert_eq!(h(&app).under, want, "({x}, {y}) {word:?}");
            assert_eq!((h(&app).opens, app.view.mark), (!matches!(want, "" | "docs/丢了.md"), word.filter(|_| !want.is_empty()).map(|w| (w.1, w.2))), "({x}, {y})");
            *seen.entry(want.to_owned()).or_insert(0) += 1;
        }
    }
    // 写在正文里 11 格；链接的标题四格。
    assert_eq!((seen[&file], seen[&dir], seen["docs/丢了.md"], seen[away]), (15, 11, 4, 2), "{seen:?}");
}

/// 问着的时候开了配置程序，终端是它的：问完了不往里写，拿回来再换指针。
#[test]
fn an_answer_that_comes_while_the_terminal_is_lent_waits_for_its_return() {
    let (mut app, _fake) = after_saying("app-path-lent", "看 甲.md，结尾是中文。".into());
    std::fs::write(app.cwd.join("甲.md"), "").unwrap();
    let one = cell(&app, "甲.md");
    let held = HOLD.lock().unwrap();
    rest(&mut app, one);
    app.child = Some(crate::base::sys::lend(if cfg!(target_os = "macos") { c"/usr/bin/true" } else { c"/bin/true" }, &[], c"A=1").unwrap());
    drop(held);
    settle(&mut app);
    assert!(!app.term.hand() && !h(&app).opens);
    app.child = None;
    frame(&mut app, 0, "");
    assert!(app.term.hand() && h(&app).opens);
}

/// 硬盘不回话的时候：没有下划线，点了是平常的点击，打字照旧；同时只问一个，它回来以后接着问鼠标现在底下的那一个。
#[test]
fn a_disk_that_does_not_answer_holds_nothing_up() {
    let (mut app, _fake) = after_saying("app-path-slow", "看 甲.md 和 乙.md，结尾是中文。".into());
    let dir = app.cwd.canonicalize().unwrap();
    for name in ["甲.md", "乙.md"] {
        std::fs::write(dir.join(name), "").unwrap();
    }
    let (one, two) = (cell(&app, "甲.md"), cell(&app, "乙.md"));
    let held = HOLD.lock().unwrap();
    click(&mut app, one);
    frame(&mut app, 0, "");
    assert_eq!((h(&app).under.as_str(), h(&app).opens, app.view.mark, app.term.hand()), ("", false, None, false));
    rest(&mut app, two);
    app.on_input(term::Input::Key(Key::Char('字'), 0));
    frame(&mut app, 0, "");
    assert_eq!((app.input.text(), &*h(&app).look.as_ref().unwrap().said), ("字", "甲.md"));
    drop(held);
    settle(&mut app);
    settle(&mut app);
    assert_eq!((h(&app).under.as_str(), app.term.hand()), (dir.join("乙.md").to_str().unwrap(), true));
    // 正文滚了、鼠标没有动：底下换成了别的路径也不问；按下的时候问，松开时已经有了就打开。
    let to = (two.0, two.1 - 1);
    app.at = to;
    frame(&mut app, 0, "");
    assert!(h(&app).look.is_none() && h(&app).under.is_empty());
    app.at = one;
    frame(&mut app, 0, "");
    assert!(h(&app).look.is_none() && h(&app).said == "甲.md");
    mouse(&mut app, Act::Press, one);
    settle(&mut app);
    assert_eq!(h(&app).under, dir.join("甲.md").to_str().unwrap());
    // 文件没了：移开再移回来重新问。
    mouse(&mut app, Act::Release, one);
    std::fs::remove_file(dir.join("甲.md")).unwrap();
    for (at, under) in [(two, "乙.md"), (one, "")] {
        rest(&mut app, at);
        settle(&mut app);
        assert!(h(&app).under.ends_with(under) && h(&app).under.is_empty() == under.is_empty(), "{}", h(&app).under);
    }
}
