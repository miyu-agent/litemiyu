//! 首页输入框下面的「最近会话」。
use super::side::anew;
use super::*;

/// 有 `n` 个会话的首页，近的在前，标题是 `titles` 轮着来，后面写第几个。
fn home(name: &str, n: usize, titles: &[&str]) -> (App, PathBuf) {
    let dir = fsx::test_dir(name);
    let now = fmt::now_ms();
    for i in 0..n {
        let at = dir.join("data/sessions").join(id_of(i));
        std::fs::create_dir_all(&at).unwrap();
        std::fs::write(at.join("log.jsonl"), "{\"k\":\"user\",\"text\":\"一句\",\"at\":1766233800000}\n{\"k\":\"end\",\"reason\":\"completed\",\"at\":1766233800000}\n").unwrap();
        // 隔三个有一个没有记着用量。
        let spent = if i % 3 == 2 { String::new() } else { format!(",\"spent\":{{\"rows\":2,\"tokens\":{},\"cost\":[]}}", 1_234_567 / (i + 1)) };
        let updated = now - i as u64 * 47 * 60_000 - 5000;
        std::fs::write(at.join("meta.json"), format!("{{\"preview\":\"{}{i}\",\"updated\":{updated}{spent}}}\n", titles[i % titles.len()])).unwrap();
    }
    let mut core = Core::at(dir.join("data"), String::new());
    let sid = core.new_session(&dir).unwrap();
    (began(core, sid, &dir), dir)
}

fn began(core: Core, sid: SessionId, dir: &Path) -> App {
    let mut app = App::new(core, Loop::new(), Term::none(), sid, dir);
    app.input = Input::default(); // 不碰真的输入历史
    app.size(100, 30);
    listed(&mut app);
    app
}

/// 等列好了、画出来。
fn listed(app: &mut App) {
    frame(app, 0, "");
    while app.recents.as_ref().is_some_and(|r| r.look.is_some()) {
        disk::wait();
        frame(app, 1, "");
    }
}

fn key(app: &mut App, k: Key) {
    app.on_input(term::Input::Key(k, 0));
    frame(app, 0, "");
}

/// 状态行下面写着的几行，去掉末尾空着的。
fn below(app: &mut App) -> Vec<String> {
    let mut all = anew(app).text(0).split_off(app.foot_y as usize + 1);
    all.truncate(all.iter().rposition(|l| !l.is_empty()).map_or(0, |i| i + 1));
    all
}

/// 一个会话都没有的、设成不列的，和以前的首页一个字不差；有的写在工作目录下面，近的在前，至多写设的那么多个。
#[test]
fn the_home_screen_lists_what_was_used_lately() {
    let _back = opt::Back;
    let (mut none, _) = home("recents-none", 0, &[""]);
    let bare = (none.input_y, below(&mut none).len());
    assert_eq!((bare.1, none.recents.is_none()), (2, true));
    let (mut app, _) = home("recents-some", 11, &["会话"]);
    let rows = below(&mut app);
    assert_eq!(app.input_y, bare.0, "放得下的，输入框不动");
    let x = app.geo.text_x as usize;
    assert_eq!((rows.len(), &*rows[0], &*rows[2], rows[3].trim()), (12, "", "", "最近会话"));
    let want = [("会话0", "1.2M", "刚刚"), ("会话1", "617.3k", "47 分钟前"), ("会话2", "", "1 小时前"), ("会话3", "308.6k", "2 小时前"), ("会话4", "246.9k", "3 小时前"), ("会话5", "", "3 小时前"), ("会话6", "", ""), ("会话7", "", "")];
    for (l, (title, used, when)) in rows[4..].iter().zip(want) {
        let when = if when == "刚刚" { tx::NOW.get() } else { when };
        assert!(l.trim_start().starts_with(title) && l.ends_with(when) && l.contains(used), "{l}");
        // 标题前面空着记号的两格，右边和框里的字对齐。
        assert_eq!((text::width(&l[..l.find(title).unwrap()]), text::width(l)), (x + 2, x + app.geo.text_w as usize), "{l}");
    }
    opt::HOME_SESSION_ROWS.set(3);
    app.renewed();
    app.size(100, 30);
    listed(&mut app);
    assert_eq!(below(&mut app).len(), 7);
    opt::HOME_SESSIONS.set(0);
    app.renewed();
    app.size(100, 30);
    listed(&mut app);
    assert!(app.recents.is_none() && below(&mut app).len() == 2 && app.input_y == bare.0);
    key(&mut app, Key::Down);
    assert_eq!(app.focus, Focus::Input);
}

/// 各种大小的窗口：一格不写到外面去，输入框、状态行、工作目录都还在；放不下的框先往上让，再少列几个；三个都放不下的不写「最近会话」，再去掉工作目录上面、下面的
/// 空行；列着的一个个挨着，最下面空一行。
#[test]
fn a_small_window_shows_as_many_as_it_can() {
    let _back = opt::Back;
    let titles = ["把去年写的那个用来统计阅读时间的小工具改成可以同时支持电子书和纸质书并且能导出成表格的版本", "短", "Refactor the event pipeline so that late-arriving records are merged without rewriting", "🎧👨‍👩‍👧整理歌单", "مرحبا بالعالم"];
    let (mut app, _) = home("recents-size", 11, &titles);
    let (mut plain, _) = home("recents-size-none", 0, &[""]);
    for w in [20, 24, 30, 40, 49, 50, 60, 80, 99, 100, 120, 200] {
        for h in 10..45 {
            app.size(w, h);
            plain.size(w, h);
            listed(&mut app);
            listed(&mut plain);
            let (y, foot, rows) = (app.input_y, app.foot_y, below(&mut app));
            let shown = app.recents.as_ref().unwrap().shown();
            let head = rows.iter().any(|l| l.trim() == "最近会话");
            // 上面留两行，下面空一行：3 行的框、状态行、工作目录和它上下空着的，一共 7 行。
            let room = (h as usize).saturating_sub(2 + 7 + 1);
            let (want, gap) = match h { 10 => (2, 1), 11 => (3, 1), 12 => (3, 2), _ => (8.min(room - (room > 3) as usize), 3) };
            assert_eq!((shown, head), (want, room > 3), "{w}×{h}");
            let dir = rows.iter().position(|l| !l.is_empty());
            assert_eq!(dir, Some((gap == 3) as usize), "{w}×{h}：{rows:?}");
            assert!(y >= 2 && y <= plain.input_y && foot == y + 3, "{w}×{h}：{y}");
            assert_eq!(rows.len(), gap + head as usize + shown, "{w}×{h}：{rows:?}");
            assert!(foot as usize + rows.len() < h as usize - 1, "{w}×{h}");
            assert!(y == plain.input_y || foot as usize + rows.len() == h as usize - 2, "{w}×{h}：让得多了");
            // 每一个都看得出标题，长的截短；窄的不写用量。
            for (l, i) in rows[gap + head as usize..].iter().zip(0..) {
                assert!(text::width(l) <= (app.geo.text_x + app.geo.text_w) as usize, "{w}×{h}：{l}");
                assert!(l.trim_start().chars().next() == titles[i % titles.len()].chars().next(), "{w}×{h}：{l}");
                assert!(w >= 52 || !l.contains("1.2M"), "{w}×{h}：{l}");
            }
        }
    }
}

/// 输入框空着按 ↓ 走到会话上，提示符跟着走；↑、Esc、← 回来；打字回到框里，一个字不丢；Enter、→ 进去。框里有字的时候 ↓ 照旧。
#[test]
fn the_keys_walk_to_a_session_and_open_it() {
    let _back = opt::Back;
    let (mut app, _) = home("recents-keys", 3, &["会话"]);
    let prompts = |app: &mut App| anew(app).text(0).iter().enumerate().filter(|l| l.1.contains('❯')).map(|l| l.0).collect::<Vec<_>>();
    let (first, input) = (app.foot_y as usize + 5, app.input_y as usize + 1);
    assert_eq!(prompts(&mut app), [input]);
    for (k, at) in [(Key::Down, 0), (Key::Down, 1), (Key::Down, 2), (Key::Down, 2), (Key::Up, 1)] {
        key(&mut app, k);
        assert_eq!((app.focus, prompts(&mut app)), (Focus::Seat(at), vec![first + at as usize]));
        assert!(app.cursor.is_some_and(|c| !c.2));
    }
    for k in [Key::Esc, Key::Left] {
        key(&mut app, k);
        assert_eq!((app.focus, prompts(&mut app)), (Focus::Input, vec![input]));
        key(&mut app, Key::Down);
    }
    key(&mut app, Key::Up);
    assert_eq!(app.focus, Focus::Input);
    key(&mut app, Key::Down);
    key(&mut app, Key::Char('好'));
    assert_eq!(prompts(&mut app), [input]);
    assert_eq!((app.focus, app.input.text()), (Focus::Input, "好"));
    // 框里有字，↓ 不过去；粘贴的也回到框里。
    key(&mut app, Key::Down);
    assert_eq!(app.focus, Focus::Input);
    app.input = Input::default();
    key(&mut app, Key::Down);
    app.on_input(term::Input::Paste("贴的😀".into()));
    frame(&mut app, 0, "");
    assert_eq!((app.focus, app.input.text()), (Focus::Input, "贴的😀"));
    assert_eq!(prompts(&mut app), [input]);
    app.input = Input::default();
    for (k, n) in [(Key::Enter, 1), (Key::Right, 2)] {
        listed(&mut app);
        (0..n).for_each(|_| key(&mut app, Key::Down));
        let id = app.recent(n - 1).unwrap();
        key(&mut app, k);
        while app.view.is_home() {
            frame(&mut app, 1, "");
        }
        assert_eq!((app.core.id(app.view.sid), app.focus, app.geo.home, app.recents.is_none()), (&*id, Focus::Input, false, true));
        app.command("new");
    }
}

/// 点一下就进去，停在上面亮着。按下以后列表换了先后的，进的还是按下时指着的那一个。写了一半的话还在框里。
#[test]
fn a_click_opens_the_session_that_was_pointed_at() {
    let _back = opt::Back;
    let (mut app, dir) = home("recents-click", 4, &["会话"]);
    let at = |app: &App, i: u16| (app.geo.text_x + 4, app.foot_y + 5 + i);
    app.on_input(term::Input::Paste("写了一半".into()));
    let to = at(&app, 2);
    rest(&mut app, to);
    frame(&mut app, 0, "");
    assert_eq!((h(&app).lit, app.term.hand()), (Spot::Seat(2), true));
    let off = (to.0, app.foot_y + 4);
    mouse(&mut app, Act::Move, off);
    assert_eq!(h(&app).lit, Spot::None);
    // 旁边的空白点了什么都不做。
    click(&mut app, (0, to.1));
    assert!(app.view.is_home() && app.next.is_none());
    let id = app.recent(2).unwrap();
    mouse(&mut app, Act::Press, to);
    std::fs::remove_dir_all(dir.join("data/sessions").join(id_of(0))).unwrap();
    app.on_input(term::Input::Focus(true));
    frame(&mut app, 0, "");
    listed(&mut app);
    assert!(app.recent(2).unwrap() != id, "先后换了");
    mouse(&mut app, Act::Release, to);
    while app.view.is_home() {
        frame(&mut app, 1, "");
    }
    assert_eq!((app.core.id(app.view.sid), app.input.text()), (&*id, "写了一半"));
}

/// 窗口矮的，框高一行低一行、开关列表，只重画变了的几行：屏上的和整屏重画的一字不差，没有旧的留着。
#[test]
fn what_changes_leaves_nothing_old_on_the_screen() {
    let _back = opt::Back;
    let (mut app, _) = home("recents-stale", 9, &["会话"]);
    for h in 10..24 {
        app.input = Input::default();
        app.size(80, h);
        listed(&mut app);
        let mut seen = anew(&mut app);
        for step in 0..14 {
            match step {
                0 => app.on_input(term::Input::Key(Key::Down, 0)),
                7 => app.menu = Some(Menu::new(Kind::Sessions, "x1\t甲\t0 \t刚才\t \n".into(), tx::NO_MATCH)),
                8 => app.menu = None,
                1..7 => app.on_input(term::Input::Paste("\n".into())),
                _ => app.on_input(term::Input::Key(Key::Back, 0)),
            }
            app.dirty = true;
            app.draw();
            seen.feed(&app.scr.last);
            // 整屏重画的另看一份，不动这一屏的底子。
            let (was, now) = (seen.text(0), anew(&mut app));
            assert_eq!(was, now.text(0), "{h} 行，第 {step} 步");
            seen = now;
        }
    }
}

/// 鼠标停着的一行垫一层底色，和框里一样宽，两头的边框外面没有；键盘选中的不垫，两样能同时在。
#[test]
fn the_row_under_the_mouse_has_a_ground() {
    let _back = opt::Back;
    let (mut app, _) = home("recents-ground", 4, &["会话"]);
    key(&mut app, Key::Down);
    for w in [30, 100] {
        app.size(w, 30);
        listed(&mut app);
        let (g, y) = (app.geo, app.foot_y + 5 + 2);
        for x in [g.box_x + 1, g.box_x + g.box_w - 2] {
            rest(&mut app, (x, y));
            frame(&mut app, 0, "");
            assert_eq!(h(&app).lit, Spot::Seat(2), "{w}：{x}");
            let mut ground = Vec::new();
            theme::sgr(Sty { bg: crate::head::tui::style::Bg::Shade, ..theme::TEXT }, &mut ground);
            let ground = String::from_utf8(ground).unwrap();
            let part = ground.trim_end_matches('m').rsplit("48;").next().unwrap().to_owned();
            let seen = anew(&mut app);
            let has = |y: u16| (0..g.w).filter(|&x| seen.cells[y as usize][x as usize].1.contains(&format!("48;{part}"))).collect::<Vec<_>>();
            assert_eq!(has(y), (g.box_x + 1..g.box_x + g.box_w - 1).collect::<Vec<_>>(), "{w}：{ground:?}");
            assert_eq!((has(y - 1), has(y - 2)), (vec![], vec![]));
        }
        for x in [g.box_x, g.box_x + g.box_w - 1] {
            mouse(&mut app, Act::Move, (x, y));
            assert_eq!(app.spot((x, y)), Spot::None, "{w}：{x}");
        }
    }
}

/// 框空着按 ←：回到首页，选中着刚才的那个，→ 又回去；来回多少次也不多出会话来。框里有字、已经在首页的不走。
#[test]
fn left_goes_home_and_right_comes_back() {
    let _back = opt::Back;
    let (mut app, dir) = home("recents-back", 4, &["会话"]);
    let left = |app: &mut App| {
        key(app, Key::Left);
        listed(app);
    };
    let sid = app.view.sid;
    left(&mut app);
    assert_eq!((app.view.sid, app.focus), (sid, Focus::Input));
    let was = below(&mut app);
    key(&mut app, Key::Down);
    key(&mut app, Key::Down);
    let id = app.recent(1).unwrap();
    let mut many = 0;
    for step in 0..20 {
        key(&mut app, Key::Right);
        while app.view.is_home() {
            frame(&mut app, 1, "");
        }
        assert_eq!(app.core.id(app.view.sid), &*id, "{step}");
        // 有字的只移动光标。
        key(&mut app, Key::Char('字'));
        left(&mut app);
        assert!(!app.view.is_home() && app.input.seen() == "|字");
        key(&mut app, Key::Del);
        left(&mut app);
        assert_eq!((app.view.is_home(), app.geo.home, app.focus), (true, true, Focus::Seat(1)), "{step}");
        assert_eq!(app.recent(1).as_deref(), Some(&*id));
        many = many.max(app.core.seats());
    }
    assert!(many <= 3, "开着 {many} 个");
    // 只看过的不算用过，先后和原来一样。
    key(&mut app, Key::Esc);
    assert_eq!(below(&mut app), was);
    assert_eq!(std::fs::read_dir(dir.join("data/sessions")).unwrap().count(), 4);
    // 不列会话的也回得去。
    key(&mut app, Key::Down);
    key(&mut app, Key::Enter);
    while app.view.is_home() {
        frame(&mut app, 1, "");
    }
    opt::HOME_SESSIONS.set(0);
    left(&mut app);
    assert!(app.view.is_home() && app.recents.is_none() && app.focus == Focus::Input);
}

/// 框空着也不走的：写着 `!`、改着说过的话、应急模式里（走了就回不来），带着修饰键的。
#[test]
fn left_stays_where_leaving_would_lose_something() {
    let _back = opt::Back;
    let (mut app, _) = home("recents-stay", 2, &["会话"]);
    key(&mut app, Key::Down);
    key(&mut app, Key::Enter);
    while app.view.is_home() {
        frame(&mut app, 1, "");
    }
    let sid = app.view.sid;
    let stays = |app: &mut App, why: &str| {
        key(app, Key::Left);
        assert_eq!((app.view.sid, app.view.is_home()), (sid, false), "{why}");
    };
    app.input.turn(true);
    assert!(app.input.bang() && app.input.is_empty());
    stays(&mut app, "!");
    key(&mut app, Key::Esc);
    app.input.editing = Some(Default::default());
    stays(&mut app, "改着说过的话");
    app.input.editing = None;
    for m in [CTRL, term::SHIFT] {
        app.on_input(term::Input::Key(Key::Left, m));
        assert_eq!(app.view.sid, sid, "修饰键 {m}");
    }
    app.core.choose(None, None, true);
    stays(&mut app, "应急模式");
    let mut names = Vec::new();
    super::super::help::each(true, 100, &mut |l, _, _| names.push(l.trim().to_owned()));
    assert!(!names.iter().any(|n| n == "←") && names.iter().any(|n| n == "↓"));
    app.core.choose(None, None, false);
    key(&mut app, Key::Left);
    assert!(app.view.is_home());
}

/// 点进空着的框里，就不再选中着下面的。
#[test]
fn a_click_in_the_box_comes_back_to_it() {
    let _back = opt::Back;
    let (mut app, _) = home("recents-box", 3, &["会话"]);
    key(&mut app, Key::Down);
    let at = (app.geo.text_x + 3, app.input_y + 1);
    click(&mut app, at);
    assert_eq!(app.focus, Focus::Input);
}

/// 开着 `/sessions` 的时候下面不再列一遍，输入框不动；别的列表开着时照旧，关掉就回来。
#[test]
fn the_session_list_takes_its_place() {
    let _back = opt::Back;
    let (mut app, _) = home("recents-list", 3, &["会话"]);
    let (was, y) = (below(&mut app), app.input_y);
    for (kind, len) in [(Kind::Sessions, 2), (Kind::Commands, was.len())] {
        app.menu = Some(Menu::new(kind, "x1\t甲\t0 \t刚才\t \n".into(), tx::NO_MATCH));
        assert_eq!((below(&mut app).len(), app.input_y), (len, y));
        let at = (app.geo.text_x + 4, app.foot_y + 5);
        assert_eq!(app.spot(at) == Spot::Seat(0), len > 2);
        app.menu = None;
        assert_eq!(below(&mut app), was);
    }
}

/// 选中的已经删掉了：说一声，留在首页，列表里没有它了。
#[test]
fn a_session_that_is_gone_is_told_and_leaves_the_list() {
    let _back = opt::Back;
    let (mut app, dir) = home("recents-gone", 3, &["会话"]);
    std::fs::remove_dir_all(dir.join("data/sessions").join(id_of(1))).unwrap();
    key(&mut app, Key::Down);
    key(&mut app, Key::Down);
    key(&mut app, Key::Enter);
    listed(&mut app);
    assert!(app.view.is_home() && !toast(&app).is_empty() && app.focus == Focus::Input);
    let all = below(&mut app);
    assert!(all.len() == 6 && !all.iter().any(|l| l.contains("会话1")), "{all:?}");
}

/// 正选中着的时候别处删了一个、窗口重新得到焦点：不在手底下换，回到框里再排。
#[test]
fn the_order_waits_until_nothing_is_picked() {
    let _back = opt::Back;
    let (mut app, dir) = home("recents-wait", 3, &["会话"]);
    let was = below(&mut app);
    key(&mut app, Key::Down);
    std::fs::remove_dir_all(dir.join("data/sessions").join(id_of(1))).unwrap();
    app.on_input(term::Input::Focus(true));
    listed(&mut app);
    assert_eq!((app.focus, below(&mut app).len()), (Focus::Seat(0), was.len()));
    key(&mut app, Key::Esc);
    listed(&mut app);
    let all = below(&mut app);
    assert!(all.len() == was.len() - 1 && !all.iter().any(|l| l.contains("会话1")), "{all:?}");
}

/// 开着的会话还在做：转着圈，写着用时；做完了换成没有看过的记号，先后不动。
#[test]
fn a_session_still_at_work_shows_how_long_it_has_been() {
    let _back = opt::Back;
    let fake = serve(|_, n| Reply { parts: vec![format!("HTTP/1.1 200 OK\r\n\r\ndata: {{\"choices\":[{{\"delta\":{{\"content\":\"答{n}\"}}}}]}}\n\n").into_bytes(), b"data: [DONE]\n\n".to_vec()], gap_ms: 2500, hold: false });
    let dir = fsx::test_dir("recents-busy");
    let mut core = Core::at(dir.join("data"), fake.url());
    let sid = core.new_session(&dir).unwrap();
    let mut app = began(core, sid, &dir);
    for said in ["头一个", "后一个"] {
        enter(&mut app, said);
        frame(&mut app, 0, "");
        app.command("new");
        listed(&mut app);
    }
    // 正看着一个还在做的，按 ← 走开：它接着做，照旧写着用时。
    key(&mut app, Key::Down);
    key(&mut app, Key::Enter);
    assert!(app.busy() && !app.view.is_home());
    key(&mut app, Key::Left);
    listed(&mut app);
    assert_eq!((app.focus, app.view.is_home()), (Focus::Seat(0), true));
    key(&mut app, Key::Esc);
    let rows = below(&mut app);
    let spin = |l: &str| tx::SPINNER.contains(l.trim_start().chars().next().unwrap());
    assert!(rows.len() == 6 && rows[4].contains("后一个") && rows[5].contains("头一个"), "{rows:?}");
    assert!(rows[4..].iter().all(|l| spin(l) && l.ends_with('s')) && app.spinning(), "{rows:?}");
    key(&mut app, Key::Down);
    while app.spinning() {
        frame(&mut app, 20, "");
        app.tick();
    }
    listed(&mut app);
    let rows = below(&mut app);
    assert!(rows[4].contains("后一个") && rows[5].contains("头一个") && rows[4].contains('●') && rows[5].contains('●'), "{rows:?}");
    assert!(app.focus == Focus::Seat(0) && rows[4..].iter().all(|l| l.ends_with(tx::NOW.get())), "{rows:?}");
}

/// 随便按、随便点，别处同时改先后、改标题、删会话，窗口变大变小：进去的总是按键那一刻画着的那一个。
#[test]
fn rv_what_is_drawn_is_what_opens() {
    let _back = opt::Back;
    let (mut opened, mut missed, mut clicked) = (0, 0, 0);
    for seed in 1..=16u64 {
        let mut x = seed.wrapping_mul(0x9e37_79b9_7f4a_7c15);
        let mut rnd = |n: u64| {
            x ^= x << 13;
            x ^= x >> 7;
            x ^= x << 17;
            (x >> 8) % n
        };
        let (mut app, dir) = home(&format!("rv-fuzz-{seed}"), 12, &["号"]);
        let root = dir.join("data/sessions");
        let named = |l: &str| l.split('号').nth(1).map(|s| s.chars().take_while(char::is_ascii_digit).collect::<String>().parse::<usize>().unwrap());
        for step in 0..120 {
            let did = format!("种子 {seed} 第 {step} 步");
            assert!(app.view.is_home() && app.geo.home, "{did}：不在首页，{:?}，焦点 {:?}，框里 {:?}，{}x{}", app.core.id(app.view.sid), app.focus, app.input.text(), app.geo.w, app.geo.h);
            match rnd(16) {
                0..=3 => key(&mut app, Key::Down),
                4 => key(&mut app, Key::Up),
                5 => key(&mut app, Key::Left),
                6 | 7 => {
                    let i = rnd(12) as usize;
                    let at = root.join(id_of(i)).join("meta.json");
                    if at.exists() {
                        std::fs::write(dir.join("半份"), format!("{{\"preview\":\"号{i}{}\",\"updated\":{}}}\n", ["", "改过😀"][rnd(2) as usize], fmt::now_ms() - rnd(1000))).unwrap();
                        std::fs::rename(dir.join("半份"), at).unwrap();
                        let mut ids: Vec<_> = (0..12).filter(|k| *k != i).map(id_of).collect();
                        ids.insert(0, id_of(i));
                        std::fs::write(root.with_file_name("recent"), format!("-\n{}\n", ids.join("\n"))).unwrap();
                    }
                }
                // 先整个挪走再删：直接删，是一个个文件删的，正在列的会读到只剩日志的一个，照日志写成「一句」，认不出是第几个。
                8 if step % 9 == 0 => {
                    let gone = dir.join("删掉的");
                    if std::fs::rename(root.join(id_of(rnd(12) as usize)), &gone).is_ok() {
                        std::fs::remove_dir_all(gone).unwrap();
                    }
                }
                8 | 9 => app.on_input(term::Input::Focus(true)),
                10 => {
                    app.size(30 + rnd(90) as u16, 11 + rnd(25) as u16);
                    app.dirty = true;
                }
                11 => {
                    key(&mut app, Key::Char('字'));
                    key(&mut app, Key::Back);
                }
                12 | 13 => {
                    frame(&mut app, 0, "");
                    let (g, all) = (app.geo, anew(&mut app).text(0));
                    let y = app.foot_y + 1 + rnd((g.h - app.foot_y - 1).max(1) as u64) as u16;
                    assert!(y < g.h, "{did}：{}x{} 状态行 {}", g.w, g.h, app.foot_y);
                    let want = named(&all[y as usize]);
                    rest(&mut app, (g.text_x + 2, y));
                    mouse(&mut app, Act::Press, (g.text_x + 2, y));
                    if rnd(2) == 0 {
                        app.on_input(term::Input::Focus(true));
                        listed(&mut app);
                    }
                    mouse(&mut app, Act::Release, (g.text_x + 2, y));
                    clicked += check(&mut app, want, &did) as usize;
                }
                _ => {
                    frame(&mut app, 0, "");
                    if !matches!(app.focus, Focus::Seat(_)) {
                        continue;
                    }
                    let all = anew(&mut app).text(0);
                    let want = all[app.foot_y as usize..].iter().find(|l| l.contains('❯')).and_then(|l| named(l));
                    assert!(want.is_some(), "{did}：{all:#?}");
                    // 画完以后、按下以前，正好重新列好了，还没有画。
                    if rnd(2) == 0 {
                        std::fs::write(root.with_file_name("recent"), format!("-\n{}\n", (0..12).rev().map(id_of).collect::<Vec<_>>().join("\n"))).unwrap();
                        app.on_input(term::Input::Focus(true));
                        for _ in 0..3 {
                            app.on_core(Event { token: ev::LANDED });
                            disk::wait();
                            std::thread::sleep(std::time::Duration::from_millis(2));
                        }
                    }
                    app.on_input(term::Input::Key([Key::Enter, Key::Right][rnd(2) as usize], 0));
                    if check(&mut app, want, &did) { opened += 1 } else { missed += 1 }
                }
            }
            frame(&mut app, 0, "");
        }
    }
    println!("进去 {opened} 次，点进去 {clicked} 次，没有了的 {missed} 次");
    assert!(opened > 50 && clicked > 50);
}

fn check(app: &mut App, want: Option<usize>, did: &str) -> bool {
    for _ in 0..2000 {
        if !app.view.is_home() || app.next.is_none() {
            break;
        }
        frame(app, 1, "");
    }
    let at = app.core.id(app.view.sid).to_owned();
    if app.view.is_home() {
        assert!(want.is_none() || !toast(app).is_empty(), "{did}：没有进去，也没有说");
        app.toast = None;
        return false;
    }
    assert_eq!(Some(at), want.map(id_of), "{did}");
    app.toast = None;
    let was = app.core.id(app.view.sid).to_owned();
    frame(app, 0, "");
    key(app, Key::Left);
    // 回来以后选中着的是刚才的，或者它不在列着的里面。
    listed(app);
    if let Focus::Seat(i) = app.focus {
        assert_eq!(app.recent(i), Some(was), "{did}");
    }
    assert!(app.core.seats() <= 14, "{did}");
    true
}

/// 硬盘写不动的时候按 ←：不等它；列不出来以前按的 → 不进错，也不崩；好了以后列出来。
#[test]
fn rv_left_does_not_wait_for_the_disk() {
    let _back = opt::Back;
    let (mut app, _) = home("rv-stuck", 4, &["会话"]);
    key(&mut app, Key::Down);
    key(&mut app, Key::Enter);
    while app.view.is_home() {
        frame(&mut app, 1, "");
    }
    let id = app.core.id(app.view.sid).to_owned();
    let stuck = disk::tests::stall();
    let t = fmt::mono_ms();
    key(&mut app, Key::Left);
    println!("← 用了 {} ms", fmt::mono_ms() - t);
    assert!(app.view.is_home());
    let t = fmt::mono_ms();
    key(&mut app, Key::Right);
    key(&mut app, Key::Down);
    key(&mut app, Key::Enter);
    println!("接着三个键 {} ms，焦点 {:?}", fmt::mono_ms() - t, app.focus);
    assert!(app.view.is_home() && app.next.is_none());
    for n in 0..5 {
        let t = fmt::mono_ms();
        app.on_input(term::Input::Focus(true));
        frame(&mut app, 0, "");
        println!("得焦点 {n}：{} ms", fmt::mono_ms() - t);
    }
    { drop(stuck); disk::wait(); };
    listed(&mut app);
    assert!(matches!(app.focus, Focus::Seat(_)), "{:?}", app.focus);
    key(&mut app, Key::Right);
    while app.view.is_home() {
        frame(&mut app, 1, "");
    }
    assert_eq!(app.core.id(app.view.sid), id);
}

/// 说过的话撤到空的会话，它的循环、名字还在；从别的会话按 ← 不把它放掉。
#[test]
fn rv_a_session_taken_back_to_nothing_is_not_let_go() {
    let _back = opt::Back;
    let fake = serve(|_, _| Reply { parts: vec![b"HTTP/1.1 200 OK\r\n\r\ndata: {\"choices\":[{\"delta\":{\"content\":\"\xe7\xad\x94\"}}]}\n\ndata: [DONE]\n\n".to_vec()], gap_ms: 0, hold: false });
    let dir = fsx::test_dir("rv-undone");
    let mut core = Core::at(dir.join("data"), fake.url());
    let sid = core.new_session(&dir).unwrap();
    let mut app = began(core, sid, &dir);
    let settle = |app: &mut App| {
        while app.busy() || app.view.is_home() {
            frame(app, 5, "");
        }
    };
    enter(&mut app, "甲");
    settle(&mut app);
    app.command("undo");
    app.input.clear();
    frame(&mut app, 0, "");
    let first = app.core.id(app.view.sid).to_owned();
    println!("撤到空：首页 {}，日志 {} 行", app.view.is_home(), app.core.log(app.view.sid).len());
    app.command("new");
    enter(&mut app, "乙");
    settle(&mut app);
    let n = app.core.seats();
    key(&mut app, Key::Left);
    listed(&mut app);
    let mut there = false;
    app.core.each(&mut |_, id| there |= id == first);
    println!("还开着：{there}，{n} → {}；下面：{:?}", app.core.seats(), below(&mut app));
}

/// 头一句话还在等读记忆、日志里还没有的时候走开，再从别的会话按 ←：那句话照样发出去。
#[test]
fn rv_a_first_word_on_its_way_is_not_lost() {
    let _back = opt::Back;
    let fake = serve(|_, _| Reply { parts: vec![b"HTTP/1.1 200 OK\r\n\r\ndata: {\"choices\":[{\"delta\":{\"content\":\"\xe7\xad\x94\"}}]}\n\ndata: [DONE]\n\n".to_vec()], gap_ms: 0, hold: false });
    let dir = fsx::test_dir("rv-first");
    let mut core = Core::at(dir.join("data"), fake.url());
    let sid = core.new_session(&dir).unwrap();
    let mut app = began(core, sid, &dir);
    enter(&mut app, "乙");
    while app.busy() || app.view.is_home() {
        frame(&mut app, 5, "");
    }
    let old = app.core.id(app.view.sid).to_owned();
    for (what, said) in [("话", "头一句😀"), ("命令", "!echo 好😀"), ("循环", "/loop 1h 看看")] {
        app.command("new");
        frame(&mut app, 0, "");
        let stuck = disk::tests::stall();
        if let Some(cmd) = said.strip_prefix('!') {
            app.on_input(term::Input::Key(Key::Char('!'), 0));
            enter(&mut app, cmd);
        } else {
            enter(&mut app, said);
        }
        let (sid, id) = (app.view.sid, app.core.id(app.view.sid).to_owned());
        println!("{what}：日志 {} 行，忙 {}", app.core.log(sid).len(), app.busy());
        app.go(&old);
        { drop(stuck); disk::wait(); };
        while app.core.id(app.view.sid) != old {
            frame(&mut app, 1, "");
        }
        key(&mut app, Key::Left);
        listed(&mut app);
        let mut there = false;
        app.core.each(&mut |_, x| there |= x == id);
        assert!(there, "{what} 没了");
        let t = fmt::mono_ms();
        while !std::fs::read_to_string(dir.join("data/sessions").join(&id).join("log.jsonl")).is_ok_and(|s| s.contains("\"k\":\"end\"")) {
            assert!(fmt::mono_ms() - t < 9000, "{what}：没有做完");
            frame(&mut app, 5, "");
        }
    }
}

/// 回来时它不在列着的几个里：→ 不进别的。
#[test]
fn rv_outside_the_list_nothing_is_picked() {
    let _back = opt::Back;
    let (mut app, _) = home("rv-outside", 12, &["会话"]);
    app.go(&id_of(11));
    while app.view.is_home() {
        frame(&mut app, 1, "");
    }
    key(&mut app, Key::Left);
    listed(&mut app);
    println!("第 12 个：焦点 {:?}", app.focus);
    let sid = app.view.sid;
    key(&mut app, Key::Right);
    assert_eq!((app.view.sid, app.next.is_none()), (sid, true));
}
