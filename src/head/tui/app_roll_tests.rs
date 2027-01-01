//! 会话列表只读看得见的那几个：总数、先后、勾选、删除、搜索和全部读过的一样，哪一段先到、硬盘多慢都一样。
use super::*;
use crate::base::disk;
use crate::core::Live;
use std::collections::BTreeSet;
use std::sync::mpsc;

const CTRL_KEYS: [char; 2] = ['A', 'D'];

/// 按一个键，不等硬盘。`v` 是 `PageDown`，`^` 是 `PageUp`，`$`、`<` 是按住它们到头；别的同 [`press`]。
fn tap(app: &mut App, c: char) {
    if let '$' | '<' = c {
        return (0..80).for_each(|_| tap(app, if c == '$' { 'v' } else { '^' }));
    }
    let key = match c {
        'v' => Key::PgDn,
        '^' => Key::PgUp,
        '↑' => Key::Up,
        '↓' => Key::Down,
        '\r' => Key::Enter,
        '\x1b' => Key::Esc,
        '\x7f' => Key::Back,
        _ if CTRL_KEYS.contains(&c) => return app.on_input(term::Input::Key(Key::Char(c.to_ascii_lowercase()), CTRL)),
        _ => Key::Char(c),
    };
    app.on_input(term::Input::Key(key, 0));
}

fn taps(app: &mut App, keys: &str) {
    for c in keys.chars() {
        tap(app, c);
        app.settle_list();
    }
}

fn menu(app: &App) -> &Menu {
    app.menu.as_ref().expect("列表没有开着")
}

/// 总数、勾着几个，照列表最上面写的。
fn count(app: &App) -> String {
    let (m, mut line) = (menu(app), Line::new());
    let h = m.height(20);
    (0..h).map(|r| (m.draw(&Geo::of(100, 30), r, h, &mut line), line.text.clone()).1).find(|l| l.contains("会话 ")).unwrap_or_default().split_once("会话 ").map_or(String::new(), |t| t.1.trim_matches(['│', '╮', '─', ' ']).into())
}

/// 底下问的那一句，没有问的是空的。
fn asks(app: &App) -> String {
    menu(app).question().map_or(String::new(), |t| t.text)
}

/// 读着的每一行，编号和标题说的都是同一个会话。
fn all_belong(app: &App) {
    let m = menu(app);
    for i in 0..m.keys().len() {
        let (id, title) = (m.pick_at(i), m.label_at(i));
        assert!(title.is_empty() || title.starts_with(&format!("第 {} 个", id[24..].trim_start_matches('0').parse::<usize>().unwrap_or(0))), "{id}：{title}");
    }
}

/// 打开以后读着几行。
fn held(app: &App) -> usize {
    menu(app).held()
}

/// 硬盘卡住：排在后面的都不做，放掉它才接着。
fn jam() -> mpsc::Sender<()> {
    let (go, stop) = mpsc::channel::<()>();
    disk::task(Box::new(move || _ = stop.recv()));
    go
}

fn reopen(app: &mut App) {
    app.menu = None;
    open_list(app);
    app.settle_list();
}

/// 七百个会话，只读看得见的和前后一屏：总数、先后、选中、翻到最后，和全部读过的一样。翻过的放掉，不越翻越多。
#[test]
fn only_what_can_be_seen_is_read() {
    let _back = opt::Back;
    let (mut app, root) = with_sessions("roll-seen", 700);
    app.settle_list();
    // 头一次没有记着的，全部过了一遍；以后照记着的。
    for _ in 0..2 {
        assert_eq!(count(&app), "700 个");
        assert!((10..=60).contains(&held(&app)), "{}", held(&app));
        all_belong(&app);
        reopen(&mut app);
    }
    for i in 1..=70 {
        taps(&mut app, "v");
        frame(&mut app, 0, "");
        all_belong(&app);
        assert!(!menu(&app).gaps(app.input_y) && held(&app) <= 60, "第 {i} 屏：{}", held(&app));
    }
    // 记着的只有五百个：翻到了末尾，其余的补在后面。
    taps(&mut app, "$$");
    assert_eq!((menu(&app).pick(), menu(&app).keys().len(), &*count(&app)), (id_of(699), 700, "700 个"));
    assert_eq!(menu(&app).label_at(699), "第 699 个");
    taps(&mut app, "<");
    assert_eq!(menu(&app).pick(), id_of(0));
    assert_eq!(left(&root).len(), 700);
}

/// 说过的都撤回了、没有标题的，记着的里面也有：不算在总数里，全选不勾，删的时候不碰；选中的不因为它们挪走。（以前全部读过，也过得了：防以后改坏。）
#[test]
fn what_has_no_title_is_never_counted_ticked_or_deleted() {
    let _back = opt::Back;
    opt::CONFIRM_MS.set(50);
    let (mut app, root) = with_sessions("roll-bare", 120);
    app.menu = None;
    disk::wait();
    let bare = [0, 3, 11, 40, 77, 119];
    for i in bare {
        std::fs::write(root.join(id_of(i)).join("meta.json"), "{\"cwd\":\"/\"}").unwrap();
        std::fs::write(root.join(id_of(i)).join("log.jsonl"), "{\"k\":\"note\"}\n").unwrap();
    }
    open_list(&mut app);
    app.settle_list();
    assert_eq!(menu(&app).pick(), id_of(1));
    taps(&mut app, "vv");
    let on = menu(&app).pick();
    taps(&mut app, "A");
    assert_eq!((menu(&app).pick(), &*count(&app)), (on, "114 个 · 已选 114"));
    // 不要这两个。
    taps(&mut app, " ↓ ");
    assert_eq!(count(&app), "114 个 · 已选 112");
    let doomed = menu(&app).doomed();
    taps(&mut app, "D");
    assert!(asks(&app).contains("112 个会话"), "{}", asks(&app));
    app.draw();
    taps(&mut app, "D");
    beat(&mut app, 60, None);
    let now = left(&root);
    assert!(now.len() == bare.len() + 2 && bare.iter().all(|&i| now.contains(&id_of(i))) && doomed.iter().all(|id| !now.contains(id)), "{now:?}");
    assert_eq!(told(&app), "已删除 112 个会话");
}

/// 全选以后翻、搜、去掉几个，再删：没有读过的、记着的五百个以外的也在里面；删掉的正是勾着的，问的数目也正是这么多。
#[test]
fn everything_ticked_and_then_some_let_go_is_deleted_to_the_one() {
    let _back = opt::Back;
    opt::CONFIRM_MS.set(50);
    let (mut app, root) = with_sessions("roll-all", 620);
    reopen(&mut app);
    // 不等过完就翻、就按：过完以前不问。
    let go = jam();
    "Avv".chars().for_each(|c| tap(&mut app, c));
    tap(&mut app, 'D');
    assert_eq!((menu(&app).ask, told(&app), left(&root).len()), (0, "", 620), "还数不出来，不问");
    // 再按别的，不删了。
    tap(&mut app, '↓');
    drop(go);
    app.settle_list();
    assert_eq!((menu(&app).ask, &*count(&app)), (0, "620 个 · 已选 620"));
    let mut keep = vec![menu(&app).pick()];
    taps(&mut app, " $");
    keep.push(menu(&app).pick());
    assert_eq!(keep[1], id_of(619));
    taps(&mut app, " /");
    // 搜 7：标题、短编号里有 7 的。去掉头一个，别的照旧勾着。
    taps(&mut app, "57");
    keep.push(menu(&app).pick());
    assert_eq!(keep[2], id_of(57));
    app.menu.as_mut().unwrap().tick();
    taps(&mut app, "\x1b");
    assert_eq!(count(&app), "620 个 · 已选 617");
    taps(&mut app, "D");
    assert!(asks(&app).contains("617 个会话"), "{}", asks(&app));
    assert_eq!(left(&root).len(), 620);
    app.draw();
    taps(&mut app, "D");
    beat(&mut app, 60, None);
    keep.sort();
    assert_eq!(left(&root), keep);
}

/// 搜到的才删：勾着的筛掉了的留着。全选是搜到的全部，没有找完的先等着。
#[test]
fn a_search_deletes_only_what_it_found() {
    let _back = opt::Back;
    opt::CONFIRM_MS.set(50);
    let (mut app, root) = with_sessions("roll-find", 560);
    reopen(&mut app);
    taps(&mut app, " ↓ /");
    // 一口气按完，硬盘才动。
    let go = jam();
    "55AD".chars().for_each(|c| tap(&mut app, c));
    assert_eq!((menu(&app).ask, &*count(&app)), (0, "560 个 · 搜索：55▏ · 已选 2"), "画着的还是原来的");
    drop(go);
    app.settle_list();
    // 55、155、255、355、455，550 到 559。
    let want: Vec<_> = (0..560).filter(|i| i.to_string().contains("55")).map(id_of).collect();
    let mut doomed = menu(&app).doomed();
    doomed.sort();
    assert_eq!((&doomed, menu(&app).ask), (&want, 1), "{}", told(&app));
    assert!(asks(&app).contains("15 个会话"), "{}", asks(&app));
    app.draw();
    taps(&mut app, "D");
    beat(&mut app, 60, None);
    let now = left(&root);
    assert!(now.len() == 545 && want.iter().all(|id| !now.contains(id)));
    taps(&mut app, "\x1b");
    assert_eq!(count(&app), "545 个 · 已选 2");
}

/// 翻得比读得快：旧的一段后到，盖不掉新的那一屏，行和字对得上。（以前全部读过，也过得了：防以后改坏。）
#[test]
fn a_page_that_comes_late_lands_on_its_own_rows() {
    let _back = opt::Back;
    let (mut app, _) = with_sessions("roll-late", 480);
    reopen(&mut app);
    let mut x = 0x9E37_79B9u32;
    for round in 0..40 {
        let go = jam();
        for _ in 0..6 {
            (x ^= x << 13, x ^= x >> 17, x ^= x << 5);
            tap(&mut app, ['v', '^', '$', '<', '↓', '↑'][x as usize % 6]);
            frame(&mut app, 0, "");
            all_belong(&app);
        }
        let on = menu(&app).pick();
        drop(go);
        // 读到了就画，画着的每一帧都对得上。
        for _ in 0..3 {
            frame(&mut app, 1, "");
            all_belong(&app);
        }
        app.settle_list();
        frame(&mut app, 0, "");
        assert_eq!((menu(&app).pick(), menu(&app).gaps(app.input_y), &*count(&app)), (on, false, "480 个"), "第 {round} 遍");
        all_belong(&app);
    }
}

/// 硬盘一动不动：打字、选择、翻页、关掉都当场见效；没有读到的写着编号，按 `Enter` 切过去的正是这个编号的。
#[test]
fn with_the_disk_stuck_every_key_still_answers() {
    let _back = opt::Back;
    let (mut app, _) = with_sessions("roll-stuck", 300);
    reopen(&mut app);
    let go = jam();
    let t0 = fmt::mono_ms();
    tap(&mut app, '$');
    assert_eq!((menu(&app).sel, menu(&app).pick()), (299, id_of(299)));
    // 头一帧先不画，等过了那一会儿画编号，不画标题。
    app.draw();
    assert!(app.dirty);
    while app.dirty && fmt::mono_ms() - t0 < 60_000 {
        frame(&mut app, 5, "");
    }
    assert!(menu(&app).gaps(app.input_y) && menu(&app).label_at(299).is_empty());
    // 不知道是谁的，不勾。
    tap(&mut app, ' ');
    assert_eq!(count(&app), "300 个");
    // 搜索：字当场在，画着的不变；关掉搜索回到原来的那一条。
    "/29".chars().for_each(|c| tap(&mut app, c));
    assert_eq!((menu(&app).typed.as_str(), menu(&app).keys().len()), ("29", 300));
    tap(&mut app, '\x1b');
    assert_eq!((menu(&app).typed.as_str(), menu(&app).pick()), ("", id_of(299)));
    tap(&mut app, '↑');
    tap(&mut app, '\r');
    assert!(app.menu.is_none());
    drop(go);
    while app.next.is_some() {
        frame(&mut app, 1, "");
    }
    assert_eq!(app.core.id(app.view.sid), id_of(298));
    // 列表还没有打开：接着打字，不弹出来。
    let go = jam();
    enter(&mut app, "/sessions");
    app.on_input(term::Input::Paste("先写着😀".into()));
    drop(go);
    while app.look.is_some() {
        frame(&mut app, 1, "");
    }
    assert!(app.menu.is_none() && app.input.text() == "先写着😀");
}

/// 边搜边选：头一批到以前按的，照到了的办；画出来以后，后到的不换选中的；不搜了回到搜索以前的那一条。
#[test]
fn a_search_keeps_the_row_that_was_picked() {
    let _back = opt::Back;
    let (mut app, _) = with_sessions("roll-pick", 530);
    reopen(&mut app);
    taps(&mut app, "vv↓");
    let was = menu(&app).pick();
    assert_ne!(was, id_of(0));
    let go = jam();
    "/52↓".chars().for_each(|c| tap(&mut app, c));
    // 选的是搜到的第二个，不是画着的第二行。
    assert_eq!((menu(&app).sel, menu(&app).keys().len()), (0, 500));
    drop(go);
    while menu(&app).stale() {
        app.reach(app.input_y);
        app.follow();
        std::thread::yield_now();
    }
    // 攒着的 ↓ 在头一批到了的时候办；机器忙的时候头一批可能只有一条，没有第二个可选，也可能一条都还没有搜到。
    let n = menu(&app).keys().len();
    assert_eq!(menu(&app).sel, 1.min(n.saturating_sub(1)), "{:?}", menu(&app).keys());
    while menu(&app).keys().is_empty() {
        app.reach(app.input_y);
        app.follow();
        std::thread::yield_now();
    }
    let first = menu(&app).pick();
    // 后到的可能排在它前面，选中的还是它。
    app.settle_list();
    assert!(menu(&app).keys().iter().all(|id| id.contains("52")) && menu(&app).pick() == first, "{:?}", menu(&app).keys());
    // 接着打长：还在搜到的里面，不用再等硬盘。
    let go = jam();
    tap(&mut app, '7');
    assert_eq!(menu(&app).keys(), [id_of(527)]);
    drop(go);
    taps(&mut app, "\x1b");
    assert_eq!((menu(&app).pick(), menu(&app).keys().len()), (was.clone(), 530));
    // 搜不到的说没有；还没有找完的不说。
    let go = jam();
    "/没有这个".chars().for_each(|c| tap(&mut app, c));
    assert!(menu(&app).keys().len() == 530);
    drop(go);
    app.settle_list();
    assert!(menu(&app).is_empty() && !menu(&app).finding());
    taps(&mut app, "\x1b");
    assert_eq!(menu(&app).pick(), was);
}

/// 硬盘慢的时候连着按完的删除、切换，不能在人看见搜到什么以前就办了：问出来就停下，看见了数目再按才算。
#[test]
fn nothing_is_confirmed_before_it_was_seen() {
    let _back = opt::Back;
    opt::CONFIRM_MS.set(50);
    for search in [true, false] {
        let (mut app, root) = with_sessions(&format!("roll-unseen-{search}"), 300);
        reopen(&mut app);
        let (all, here) = (left(&root), app.core.id(app.view.sid).to_owned());
        let go = jam();
        // 后面攒的一起丢掉：多按的几下也不算。
        if search { "/29ADDD↓D" } else { "$ADDD" }.chars().for_each(|c| tap(&mut app, c));
        assert_eq!(asks(&app), "");
        drop(go);
        app.settle_list();
        let want = menu(&app).doomed();
        assert_eq!(want.len(), if search { 13 } else { 300 });
        // 到了，还没有画出来的时候又按了两次，也不算。
        assert_eq!(menu(&app).ask, 1);
        "DD".chars().for_each(|c| tap(&mut app, c));
        assert!(menu(&app).ask == 1 && !app.lp.armed(T_ERASE));
        app.draw();
        assert!(asks(&app).contains(&format!("删除 {} 个", want.len())), "{}", asks(&app));
        assert_eq!(left(&root), all);
        tap(&mut app, 'D');
        beat(&mut app, 60, None);
        let now = left(&root);
        assert!(all.iter().all(|id| now.contains(id) != want.contains(id)), "搜索 {search}：删的不是数出来的那几个：剩 {}，要删 {}，{} {}", now.len(), want.len(), told(&app), app.menu.as_ref().map_or(9, |m| m.ask));
        if !search {
            continue;
        }
        // 切过去的也一样：看见了搜到的再按。
        reopen(&mut app);
        let go = jam();
        "/15↓\r".chars().for_each(|c| tap(&mut app, c));
        drop(go);
        app.settle_list();
        tap(&mut app, '\r');
        assert_eq!((app.menu.is_some(), app.core.id(app.view.sid)), (true, &*here));
        app.draw();
        let pick = menu(&app).pick();
        assert!(pick.contains("15"), "{pick}");
        tap(&mut app, '\r');
        while app.next.is_some() {
            frame(&mut app, 1, "");
        }
        assert_eq!(app.core.id(app.view.sid), pick);
    }
}

/// 开始搜索以前要的几个，搜索以后才到：不当作搜到的，画着的几行照旧，不闪一下「没有」。删掉的几个在搜索的时候才删完，也照旧画着剩下的。
#[test]
fn what_was_asked_for_before_the_search_is_not_a_result() {
    let _back = opt::Back;
    opt::CONFIRM_MS.set(50);
    let (mut app, root) = with_sessions("roll-before", 400);
    reopen(&mut app);
    for doomed in [false, true] {
        let all = menu(&app).keys().len();
        if doomed {
            taps(&mut app, " ↓ D");
        }
        let go = jam();
        if doomed {
            app.draw();
            tap(&mut app, 'D');
            app.lp.timer_del(T_ERASE);
            app.erase();
        }
        "vvv".chars().for_each(|c| tap(&mut app, c));
        app.draw();
        assert!(app.menu.as_ref().unwrap().roll.as_ref().unwrap().near.is_some());
        "/39".chars().for_each(|c| tap(&mut app, c));
        app.reach(20);
        drop(go);
        let t0 = fmt::mono_ms();
        while menu(&app).stale() {
            assert!(menu(&app).keys().len() >= all - 2, "{}", menu(&app).keys().len());
            all_belong(&app);
            assert!(fmt::mono_ms() - t0 < 60_000);
            frame(&mut app, 1, "");
        }
        app.settle_list();
        assert!(menu(&app).keys().iter().all(|id| id.contains("39")) && menu(&app).keys().len() == 14, "{:?}", menu(&app).keys());
        while doomed && left(&root).len() == 400 {
            frame(&mut app, 1, "");
        }
        while app.core.erasing() {
            frame(&mut app, 1, "");
        }
        taps(&mut app, "\x1b");
        assert_eq!(count(&app), if doomed { "398 个" } else { "400 个" });
    }
}

/// 列表开着的时候别处把会话删了、改了名、排到了前面：翻到那里才知道。没有了的去掉，选中的、勾着的还是原来那几个。
#[test]
fn what_changes_behind_the_list_moves_nothing_that_is_ticked() {
    let _back = opt::Back;
    let (mut app, root) = with_sessions("roll-behind", 200);
    reopen(&mut app);
    taps(&mut app, " ↓↓ ");
    for i in [90, 91, 130] {
        std::fs::remove_dir_all(root.join(id_of(i))).unwrap();
    }
    std::fs::write(root.join(id_of(95)).join("meta.json"), "{\"title\":\"第 95 个改过的😀\",\"updated\":1766233900000}").unwrap();
    while menu(&app).sel < 89 {
        taps(&mut app, "v");
    }
    let on = menu(&app).pick();
    taps(&mut app, "vv^^");
    assert_eq!(menu(&app).pick(), on);
    let titles: Vec<_> = (0..menu(&app).keys().len()).map(|i| menu(&app).label_at(i).to_string()).collect();
    assert!(titles.iter().any(|t| t == "第 95 个改过的😀") && !titles.iter().any(|t| t == "第 90 个"), "{titles:?}");
    assert!(count(&app).starts_with("19") && count(&app).ends_with("已选 2"), "{}", count(&app));
    let mut doomed = menu(&app).doomed();
    doomed.sort();
    assert_eq!(doomed, [id_of(0), id_of(2)]);
    // 过一遍以后一个不差。
    taps(&mut app, "/第\x1b");
    assert_eq!(count(&app), "197 个 · 已选 2");
}

/// `/sessions` 后面写着是哪一个的：五百个以外的也找得到，等的时候打了字也切过去；对不上一个的拿它搜索。（以前全部读过，也过得了：防以后改坏。）
#[test]
fn a_session_named_after_the_command_is_found_however_old() {
    let _back = opt::Back;
    let (mut app, _) = with_sessions("roll-named", 610);
    app.menu = None;
    enter(&mut app, "/sessions 第 605 个");
    app.on_input(term::Input::Paste("还在写".into()));
    while app.look.is_some() || app.next.is_some() {
        frame(&mut app, 1, "");
    }
    assert_eq!((app.core.id(app.view.sid), app.input.text(), app.menu.is_none()), (&*id_of(605), "还在写", true));
    app.input.replace("");
    enter(&mut app, "/sessions 60");
    while app.look.is_some() {
        frame(&mut app, 1, "");
    }
    app.settle_list();
    assert!(menu(&app).typed == "60" && menu(&app).keys().len() == 16 && menu(&app).keys().iter().all(|id| id.contains("60")), "{:?}", menu(&app).keys());
    // 不搜了，全部都在。
    taps(&mut app, "\x1b");
    assert_eq!(menu(&app).keys().len(), 610);
}

/// 别的窗口说一个会话怎么样了：只换那一行，三千个会话里先后、选中的、勾着的、搜索的字都不动；翻不到的不管，等翻到了再读。隔一阵再读一遍的，读多少遍
/// 留着的字都一样长。
#[test]
fn what_another_window_says_changes_one_row_and_nothing_else() {
    let _back = opt::Back;
    let (mut app, root) = with_sessions("roll-told", 3000);
    reopen(&mut app);
    taps(&mut app, " ↓↓ v");
    let (on, count_was, keys, was) = (menu(&app).pick(), count(&app), menu(&app).keys().to_vec(), menu(&app).kept());
    let say = |app: &mut App, i: usize, live, unseen| {
        app.core.news.push((id_of(i), live, unseen));
        app.abreast();
    };
    let mark = |app: &App, i: usize| menu(app).mark_at(i);
    say(&mut app, 3, Live::BusyElsewhere, 0);
    say(&mut app, 2900, Live::BusyElsewhere, 0);
    assert_eq!((mark(&app, 3), mark(&app, 2900)), (menu::both(Live::BusyElsewhere, 0).to_vec(), vec![]));
    std::thread::sleep(std::time::Duration::from_millis(3));
    let doubts = |app: &mut App, ms| app.menu.as_mut().unwrap().doubts(ms);
    assert!(!doubts(&mut app, 3_600_000) && doubts(&mut app, 1) && !doubts(&mut app, 3_600_000));
    say(&mut app, 3, Live::Elsewhere, 1);
    assert_eq!(mark(&app, 3), [menu::UNSEEN, menu::THERE]);
    say(&mut app, 3, Live::Closed, 2);
    assert_eq!(mark(&app, 3), [menu::FAILED, b' ']);
    // 又读了一遍，是盘上写的。
    app.settle_list();
    assert_eq!((menu(&app).pick(), count(&app), menu(&app).keys().to_vec()), (on.clone(), count_was.clone(), keys.clone()));
    for n in 0..300 {
        put(&root, &id_of(5), &format!("第 5 个{}", "长😀".repeat(n % 7)), 1766233800000 + n as u64 * 61_000);
        app.recheck();
        app.settle_list();
    }
    assert!(menu(&app).kept() < was + 400, "{} → {}", was, menu(&app).kept());
    all_belong(&app);
    assert_eq!((menu(&app).pick(), count(&app), menu(&app).keys().to_vec()), (on, count_was, keys));
    // 可能漏了几句的：看得见的再读一遍。
    taps(&mut app, "<");
    say(&mut app, 4, Live::BusyElsewhere, 0);
    app.core.news.push(Default::default());
    app.abreast();
    app.settle_list();
    assert_eq!(mark(&app, 4), menu::both(Live::Closed, 0));
    // 搜着的也跟着变，搜到的还是那几个。
    taps(&mut app, "/第 7 个");
    let found = menu(&app).keys().to_vec();
    say(&mut app, 7, Live::BusyElsewhere, 0);
    app.recheck();
    app.settle_list();
    assert_eq!((menu(&app).keys().to_vec(), &*menu(&app).typed), (found, "第 7 个"));
}

/// 别的窗口建的、改过名字的会话。
fn put(root: &std::path::Path, id: &str, title: &str, updated: u64) {
    let at = root.join(id);
    std::fs::create_dir_all(&at).unwrap();
    std::fs::write(at.join("log.jsonl"), format!("{{\"k\":\"user\",\"text\":\"{title}\",\"at\":1766233800000}}\n")).unwrap();
    // 和真的一样，换上去的：读到一半的不算没有标题。
    std::fs::write(at.join("meta.new"), format!("{{\"preview\":\"{title}\",\"updated\":{updated}}}\n")).unwrap();
    std::fs::rename(at.join("meta.new"), at.join("meta.json")).unwrap();
}

fn chmod(mode: &str, of: &[&std::path::Path]) {
    assert!(std::process::Command::new("chmod").arg(mode).args(of).status().unwrap().success());
}

/// 短编号里有字母的，大写、小写都搜得到。
#[test]
fn a_short_id_is_found_in_capitals_too() {
    let _back = opt::Back;
    let (mut app, root) = with_sessions("roll-upper", 120);
    put(&root, "019b3bbc-fd40-7000-8000-0000abcdef12", "字母编号", 1766233800000 - 9_000_000);
    app.menu = None;
    std::fs::remove_file(root.parent().unwrap().join("recent")).unwrap_or_default();
    for word in ["/ef12", "/EF12"] {
        reopen(&mut app);
        taps(&mut app, word);
        assert_eq!(menu(&app).keys(), ["019b3bbc-fd40-7000-8000-0000abcdef12"], "{word}");
    }
}

/// 只勾了一个，翻远了再按 `Ctrl+D`：问的那一句、删完说的那一句，都写着它的标题。
#[test]
fn the_question_always_names_what_goes() {
    let _back = opt::Back;
    opt::CONFIRM_MS.set(50);
    let (mut app, _) = with_sessions("roll-blank", 400);
    let (mut bad, mut x) = (Vec::new(), 77u32);
    for round in 0..24 {
        reopen(&mut app);
        app.draw();
        let mut go = |app: &mut App, n: u32| {
            for _ in 0..n {
                (x ^= x << 13, x ^= x >> 17, x ^= x << 5);
                let c = if round % 2 == 0 { "v" } else { "↓" };
                for _ in 0..=x % 7 {
                    taps(app, c);
                    app.draw();
                    app.settle_list();
                }
            }
        };
        go(&mut app, 3 + round % 3);
        let at = menu(&app).label_at(menu(&app).sel).to_string();
        taps(&mut app, " ");
        go(&mut app, 3 + round % 11);
        tap(&mut app, 'D');
        app.settle_list();
        for _ in 0..3 {
            app.draw();
            app.settle_list();
        }
        let q = asks(&app);
        tap(&mut app, 'D');
        beat(&mut app, 60, None);
        if !q.contains(&at) || told(&app) != format!("已删除「{at}」") {
            bad.push((round, at, q, told(&app).to_string()));
        }
    }
    assert!(bad.is_empty(), "{} 次：{bad:?}", bad.len());
}

/// 删的里面有当前的：换到剩下的里最近用过的那一个，翻得离它再远也是。
#[test]
fn the_latest_one_left_is_the_one_gone_to() {
    let _back = opt::Back;
    opt::CONFIRM_MS.set(50);
    let mut bad = Vec::new();
    for far in [137, 147] {
        let (mut app, root) = with_sessions("roll-next", 300);
        app.menu = None;
        enter(&mut app, "/sessions 第 100 个");
        while app.look.is_some() || app.next.is_some() {
            frame(&mut app, 1, "");
        }
        open_list(&mut app);
        taps(&mut app, "A<");
        for c in "↓".repeat(60).chars().chain([' ']).chain("↓".repeat(far).chars()).chain([' ']) {
            taps(&mut app, &c.to_string());
            app.draw();
            app.settle_list();
        }
        assert_eq!(count(&app), "300 个 · 已选 298");
        tap(&mut app, 'D');
        for _ in 0..3 {
            app.settle_list();
            app.draw();
        }
        tap(&mut app, 'D');
        beat(&mut app, 60, None);
        while app.next.is_some() || app.core.erasing() {
            frame(&mut app, 1, "");
        }
        assert_eq!(left(&root).into_iter().filter(|x| x.starts_with("019b3bbc")).collect::<Vec<_>>(), [id_of(60), id_of(60 + far)]);
        if app.core.id(app.view.sid) != id_of(60) {
            bad.push((far, app.core.id(app.view.sid).to_string()));
        }
    }
    assert!(bad.is_empty(), "{bad:?}");
}

/// 日志写不进硬盘的会话只在内存里：从哪里打开列表它都排在最前，翻远了再翻回来还在，勾着的还勾着。
#[test]
fn what_is_only_in_memory_stays_listed() {
    let _back = opt::Back;
    let fake = serve(|_, _| answer(4));
    let dir = fsx::test_dir("roll-mem");
    let root = dir.join("data/sessions");
    (0..300).for_each(|i| put(&root, &id_of(i), &format!("第 {i} 个"), 1766233800000 - i as u64 * 100_000));
    let mut core = Core::at(dir.join("data"), fake.url());
    let first = core.new_session(&dir).unwrap();
    let mut app = App::new(core, Loop::new(), Term::none(), first, &dir);
    app.input = Input::default();
    app.geo = Geo::of(60, 30);
    app.scr.reset(60, 30);
    let stuck = crate::base::disk::tests::stall();
    app.on_input(term::Input::Paste("只在内存里😀".into()));
    app.on_input(term::Input::Key(Key::Enter, 0));
    app.on_input(term::Input::Paste("/new".into()));
    app.on_input(term::Input::Key(Key::Enter, 0));
    assert!(app.view.sid != first && app.input.is_empty());
    chmod("500", &[&root]);
    drop(stuck);
    while app.core.busy(first) {
        frame(&mut app, 2, "");
    }
    let mem = app.core.id(first).to_string();
    assert!(!root.join(&mem).exists());
    // 看着第 150 个。
    enter(&mut app, "/sessions 第 150 个");
    while app.look.is_some() || app.next.is_some() {
        frame(&mut app, 1, "");
    }
    app.menu = None;
    open_list(&mut app);
    app.settle_list();
    let at = |app: &App| menu(app).keys().iter().position(|k| *k == mem);
    assert_eq!(at(&app), Some(0));
    taps(&mut app, "<");
    let far = menu(&app).pick() == mem;
    taps(&mut app, " ");
    for keys in ["vvvvvvvvvvvvvv", "^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^"] {
        for c in keys.chars() {
            tap(&mut app, c);
            app.settle_list();
            app.draw();
        }
    }
    app.settle_list();
    chmod("700", &[&root]);
    assert!(far && !root.join(&mem).exists());
    assert_eq!((at(&app), menu(&app).pick(), menu(&app).doomed()), (Some(0), mem.clone(), vec![mem.clone()]), "翻了一圈");
    assert_eq!((menu(&app).label_at(0), &*count(&app)), ("只在内存里😀", "301 个 · 已选 1"));
}

/// 「还有几个」写错了的：翻到最后一个都不少；写成 0 的、大得不像话的，当作不知道，打开的时候就数对了。
#[test]
fn a_wrong_number_of_the_rest_mends() {
    let _back = opt::Back;
    let (mut app, root) = with_sessions("roll-beyond", 560);
    app.settle_list();
    app.menu = None;
    disk::wait();
    let file = root.parent().unwrap().join("recent");
    let good = std::fs::read_to_string(&file).unwrap();
    let (head, n) = good.trim_end().rsplit_once('\n').unwrap();
    assert_eq!(n, "60");
    let mut bad = Vec::new();
    for n in ["1", "5000", "0", "-3", "007x", "99999999999999999999999", "4294967295", "18446744073709551615"] {
        std::fs::write(&file, format!("{head}\n{n}\n")).unwrap();
        reopen(&mut app);
        let first = count(&app);
        taps(&mut app, "$$$");
        app.draw();
        app.settle_list();
        if count(&app) != "560 个" || !["1", "5000", "4294967295"].contains(&n) && first != "560 个" {
            bad.push((n, first, count(&app)));
        }
    }
    assert!(bad.is_empty(), "{bad:?}");
}

/// 读的那一刻读不了的（没有权限、网络盘断了一下），好了以后还列得出来，不用再搜索一次。
#[test]
fn what_could_not_be_read_for_a_moment_comes_back() {
    let _back = opt::Back;
    let (mut app, root) = with_sessions("roll-moment", 40);
    app.settle_list();
    let mut bad = Vec::new();
    // 甲：打开的时候读不了；乙：搜索（全部过一遍）的时候读不了。文件的权限、目录的权限。
    for (how, search, deep) in [("打开、文件", false, true), ("打开、目录", false, false), ("搜索、文件", true, true), ("搜索、目录", true, false)] {
        app.menu = None;
        std::fs::remove_file(root.parent().unwrap().join("recent")).unwrap_or_default();
        reopen(&mut app);
        assert_eq!(count(&app), "40 个", "{how}");
        let at = root.join(id_of(3));
        let of = if deep { vec![at.join("meta.json"), at.join("log.jsonl")] } else { vec![at] };
        let of: Vec<_> = of.iter().map(|p| &**p).collect();
        if search {
            app.menu = None;
            open_list(&mut app);
        }
        chmod("0", &of);
        if search { taps(&mut app, "/第") } else { reopen(&mut app) }
        chmod("700", &of);
        reopen(&mut app);
        if count(&app) != "40 个" {
            bad.push((how, count(&app)));
        }
    }
    assert!(bad.is_empty(), "{bad:?}");
}

/// 读着的时候 `sessions` 整个没了（网络盘断了一下），再回来：没有的时候不问删不删，回来以后一个不少。
#[test]
fn the_whole_directory_goes_away_for_a_while() {
    let _back = opt::Back;
    let (mut app, root) = with_sessions("roll-away", 700);
    let aside = root.with_extension("aside");
    for keys in ["/第", "A", "$"] {
        reopen(&mut app);
        assert_eq!(count(&app), "700 个", "{keys}");
        let go = jam();
        keys.chars().for_each(|c| tap(&mut app, c));
        app.reach(20);
        std::fs::rename(&root, &aside).unwrap();
        drop(go);
        app.settle_list();
        app.draw();
        tap(&mut app, 'D');
        app.settle_list();
        assert!(app.menu.as_ref().is_none_or(|m| m.ask == 0), "{keys}：{}", count(&app));
        app.menu = None;
        std::fs::rename(&aside, &root).unwrap();
    }
    reopen(&mut app);
    assert_eq!((count(&app).as_str(), left(&root).len()), ("700 个", 700));
}

/// 打字、清空、重来、关掉再开五十遍，每一遍都有一个会话读起来停住：放行以后，在读的线程都退了，拿着的都放了。
#[test]
fn a_list_closed_fifty_times_leaves_no_thread() {
    let _back = opt::Back;
    let (mut app, root) = with_sessions("roll-fifty", 700);
    app.settle_list();
    let slow = root.join(id_of(350)).join("meta.json");
    std::fs::remove_file(&slow).unwrap();
    assert!(std::process::Command::new("mkfifo").arg(&slow).status().unwrap().success());
    let mut all = Vec::new();
    // 别的测试也在这个进程里跑，数不了线程：看每一份还有没有人拿着，线程退了才放。
    let mut note = |app: &App| {
        let r = menu(app).roll.as_ref().unwrap();
        all.extend([&r.near, &r.pass].into_iter().flatten().map(std::sync::Arc::downgrade));
    };
    for k in 0..50 {
        app.menu = None;
        open_list(&mut app);
        "/第5".chars().for_each(|c| tap(&mut app, c));
        app.reach(20);
        note(&app);
        disk::wait();
        if k % 2 == 0 {
            "\x7f\x7f5".chars().for_each(|c| tap(&mut app, c));
            app.reach(20);
            note(&app);
            disk::wait();
        }
    }
    app.menu = None;
    assert!(all.len() >= 75);
    let t0 = fmt::mono_ms();
    // 不停地给停着的线程写一份。
    while all.iter().any(|a| a.strong_count() > 0) {
        // 又读又写地打开，没有人在读也不会停住。
        let mut f = std::fs::OpenOptions::new().read(true).write(true).open(&slow).unwrap();
        std::io::Write::write_all(&mut f, b"{\"preview\":\"x\",\"updated\":1}").unwrap();
        assert!(fmt::mono_ms() - t0 < 60_000, "还有 {} 份没有放", all.iter().filter(|a| a.strong_count() > 0).count());
        std::thread::sleep(std::time::Duration::from_millis(2));
        drop(f);
    }
}

struct Shot {
    ask: u8,
    question: String,
    doomed: Vec<String>,
    pick: String,
    stale: bool,
}

fn shot(app: &App) -> Shot {
    let m = menu(app);
    let mut doomed = m.doomed();
    doomed.sort();
    Shot { ask: m.ask, question: asks(app), doomed, pick: m.pick(), stale: m.stale() }
}

/// 别的窗口改 `recent`：`f` 改编号的几行。
fn recent(root: &std::path::Path, f: impl FnOnce(&mut Vec<String>)) {
    let file = root.parent().unwrap().join("recent");
    let was = std::fs::read_to_string(&file).unwrap_or_default();
    let mut lines = was.lines();
    let head = lines.next().unwrap_or("-").to_string();
    let mut ids: Vec<String> = lines.map(String::from).collect();
    f(&mut ids);
    std::fs::write(file.with_extension("test"), format!("{head}\n{}\n", ids.join("\n"))).unwrap();
    std::fs::rename(file.with_extension("test"), file).unwrap();
}

/// 每一步随机按键、随机放行读盘、随机由别的窗口新建、删掉、改名、撤空；真的删掉的必须正是最后一次画出来的那一问说的那几个，数目也对；
/// 勾选对照一份最笨的账：照画着的那一行的编号记。
#[test]
fn what_goes_is_what_was_last_asked_on_the_screen() {
    let _back = opt::Back;
    opt::CONFIRM_MS.set(50);
    let first = std::env::var(own!("TEST_SEED")).ok().map_or(1, |s| s.parse::<u64>().unwrap());
    let (mut asked, mut erased, mut odd) = (0, 0, Vec::new());
    for seed in first * 100..first * 100 + 12 {
        let mut x = seed.wrapping_mul(0x9E37_79B9_7F4A_7C15) | 1;
        let mut rnd = |n: usize| {
            (x ^= x << 13, x ^= x >> 7, x ^= x << 17);
            (x >> 20) as usize % n
        };
        opt::MODE.set(rnd(2) as u32);
        let total = [30, 130, 540][rnd(3)];
        let (mut app, root) = with_sessions(&format!("roll-any-{seed}"), total);
        app.settle_list();
        app.draw();
        let mut new = 0;
        let mut there: BTreeSet<String> = left(&root).into_iter().collect();
        let mut book: BTreeSet<String> = BTreeSet::new(); // 勾着的，照人看见的记
        let mut sure = true; // 账还跟得上：攒着的键办的结果要等到了才知道
        let mut jams: Vec<mpsc::Sender<()>> = Vec::new();
        let mut bare: BTreeSet<String> = BTreeSet::new(); // 撤空过的：列表看见过它空着，就去掉了，后来又有了字也不再勾着
        let (mut did, mut last) = (String::new(), shot(&app));
        for _ in 0..160 {
            if app.menu.is_none() {
                jams.clear();
                disk::wait();
                reopen(&mut app);
                if app.menu.is_none() {
                    break;
                }
                app.draw();
                (book.clear(), sure = true);
                did.push('开');
                last = shot(&app);
            }
            let c = ['v', '^', '$', '<', '↑', '↓', '↓', ' ', ' ', ' ', '1', '5', '第', '/', '\x7f', '\x1b', 'A', 'D', 'D', 'D', '停', '动', '等', '等', '新', '删', '改', '空', '鼠', '贴'][rnd(30)];
            // 几百个一起删很慢（每删一个都把目录看一遍，以前就是），少来几次。
            let c = if c == 'D' && last.ask == 1 && last.doomed.len() > 60 && rnd(6) > 0 { '↓' } else { c };
            did.push(c);
            let (m, before) = (menu(&app), shot(&app));
            let types = m.typing && !(opt::MODE.get() == 0 && m.typed.is_empty());
            let read = !m.label_at(m.sel).is_empty();
            match c {
                '停' => jams.push(jam()),
                '动' => _ = (!jams.is_empty()).then(|| jams.remove(0)),
                '等' => {
                    jams.clear();
                    app.settle_list();
                }
                '新' => {
                    new += 1;
                    let mut id = String::new();
                    fmt::uuid_v7(&mut id);
                    put(&root, &id, &format!("新 {new} 第 5 个"), fmt::now_ms());
                    recent(&root, |ids| ids.insert(0, id.clone()));
                    there.insert(id);
                }
                '删' | '空' | '改' => {
                    let at = rnd(there.len().max(1));
                    let near = menu(&app).keys();
                    let near = near.get((menu(&app).sel + rnd(9)).saturating_sub(4)).cloned();
                    let Some(id) = near.filter(|id| rnd(2) == 0 && there.contains(id)).or_else(|| there.iter().nth(at).cloned()) else { continue };
                    if c == '删' {
                        // 和真的一样，日志最后删。
                        std::fs::remove_dir_all(root.join(&id)).unwrap();
                        recent(&root, |ids| ids.retain(|x| *x != id));
                        there.remove(&id);
                    } else if c == '空' {
                        bare.insert(id.clone());
                        std::fs::write(root.join(&id).join("meta.json"), "{\"cwd\":\"/\"}").unwrap();
                        std::fs::write(root.join(&id).join("log.jsonl"), "{\"k\":\"note\"}\n").unwrap();
                    } else {
                        put(&root, &id, "改过名字的 15 😀", 1766233800000);
                    }
                }
                '鼠' => {
                    let at = app.panel_at;
                    let y = at.y + rnd(at.h.max(1) as usize) as u16;
                    app.on_input(term::Input::Mouse(Act::Move, at.x + 9, y));
                }
                '贴' => app.on_input(term::Input::Paste("第".into())),
                _ => tap(&mut app, c),
            }
            // 结果到了、还没有画的那一帧里按的空格和第一下 `Ctrl+D`，落在新选中的一行上，不查：勾的、问的都看得见，确认的那一下另外查。
            let Some(m) = app.menu.as_ref() else { continue };
            // 确认的那一下：那一问要已经画出来了，说的正是现在要删的这几个。
            if c == 'D' && before.ask == 1 && m.ask == 2 && (last.ask == 0 || last.doomed != before.doomed) {
                odd.push(format!("种子 {seed} {did}：画着的问「{}」{} 个，确认的是「{}」{} 个", last.question, last.doomed.len(), before.question, before.doomed.len()));
            }
            // 当场问出来的，主循环马上就画。
            let at_once = c == 'D' && m.ask == 1 && !m.roll.as_ref().unwrap().fresh;
            match c {
                ' ' if types => {}
                ' ' if before.stale => sure = false,
                ' ' if !read && !book.contains(&before.pick) => {}
                ' ' if !before.pick.is_empty() => {
                    if !book.remove(&before.pick) {
                        book.insert(before.pick.clone());
                    }
                }
                'A' => sure = false,
                _ => {}
            }
            // 一问出来就再按、有时画、有时不画。
            let _ = m;
            if at_once || rnd(4) > 0 {
                app.follow();
                app.draw();
                if !app.dirty && app.menu.is_some() {
                    last = shot(&app);
                    if last.ask == 1 && rnd(3) > 0 && (last.doomed.len() < 60 || rnd(6) == 0) {
                        tap(&mut app, 'D');
                        did.push('认');
                        assert!(menu(&app).ask == 2, "种子 {seed} {did}：画出来了还按不动");
                    }
                    if last.ask > 0 {
                        asked += 1;
                        let n = last.doomed.len();
                        assert!(n == 1 || last.question.contains(&format!("{n} 个")), "种子 {seed} {did}：{} / {n}", last.question);
                    }
                }
            }
            let Some(m) = app.menu.as_ref() else { continue };
            // 都到了、没有在搜索：勾着的和账一样（别处删掉的、撤空的除外）。
            let quiet = jams.is_empty() && !m.waits() && !m.owing() && m.roll.as_ref().is_some_and(|r| !r.need && r.pass.is_none());
            if quiet {
                let now: BTreeSet<String> = m.all_ticked().into_iter().collect();
                if !sure {
                    (book, sure) = (now, true);
                } else {
                    book.retain(|id| now.contains(id) || !bare.contains(id));
                    let more: Vec<_> = now.difference(&book).collect();
                    let less: Vec<_> = book.difference(&now).filter(|id| there.contains(*id) && !bare.contains(*id) && std::fs::read_to_string(root.join(id).join("meta.json")).unwrap().contains("preview")).collect();
                    assert!(more.is_empty() && less.is_empty(), "种子 {seed} {did}\n多勾 {more:?}\n少勾 {less:?}");
                }
            }
            // 确认了的：等到安静，中间照样随机放行、画。
            if m.ask > 1 {
                let mut want = None;
                for _ in 0..400 {
                    let mut events = Vec::new();
                    app.lp.timer(5, T_FRAME);
                    app.lp.wait(&mut events);
                    for e in &events {
                        match e.token {
                            T_ERASE => {
                                let on = app.menu.as_ref().is_some_and(|m| m.ask == 2) && !app.lp.armed(T_ERASE);
                                if on {
                                    let now = shot(&app);
                                    if now.doomed != last.doomed || last.ask == 0 {
                                        odd.push(format!("种子 {seed} {did}：画着的问「{}」{} 个，要删 {} 个", last.question, last.doomed.len(), now.doomed.len()));
                                    }
                                    want = Some(now.doomed);
                                }
                                app.erase();
                            }
                            T_FRAME | T_TOAST | T_TICK | T_CREW => {}
                            _ => app.on_core(*e),
                        }
                    }
                    if want.is_some() || app.menu.as_ref().is_none_or(|m| m.ask < 2) {
                        break;
                    }
                    app.follow();
                    app.draw();
                    if !app.dirty && app.menu.is_some() {
                        last = shot(&app);
                    }
                }
                jams.clear();
                if let Some(want) = want {
                    erased += 1;
                    let t0 = fmt::mono_ms();
                    while app.core.erasing() {
                        frame(&mut app, 1, &did);
                        assert!(fmt::mono_ms() - t0 < 200_000);
                    }
                    // 等的时候画过了：画着的是删完以后的。
                    if !app.dirty && app.menu.is_some() {
                        last = shot(&app);
                    }
                    let now: BTreeSet<String> = left(&root).into_iter().collect();
                    let gone: BTreeSet<_> = there.difference(&now).cloned().collect();
                    let said: BTreeSet<_> = want.iter().filter(|id| there.contains(*id)).cloned().collect();
                    assert_eq!(gone, said, "种子 {seed} {did}");
                    there = now;
                    book.retain(|id| !said.contains(id));
                }
            }
            // 除了确认过的，一个都没有少。
            let now: BTreeSet<String> = left(&root).into_iter().collect();
            assert!(there.is_subset(&now), "种子 {seed} {did}：少了 {:?}", there.difference(&now).collect::<Vec<_>>());
            there = now;
        }
        // 收尾：都放行、画出来以后，Ctrl+D 一定问得出来，不会一直按不动。
        jams.clear();
        disk::wait();
        if app.menu.is_some() {
            app.settle_list();
            app.draw();
            app.settle_list();
            app.draw();
            app.settle_list();
            let m = app.menu.as_mut().unwrap();
            m.ask = 0;
            let (n, wait) = (m.doomed().len(), m.roll.as_ref().unwrap().fresh);
            tap(&mut app, 'D');
            app.settle_list();
            app.draw();
            assert!(!wait && (n == 0 || menu(&app).ask == 1), "种子 {seed} {did}：按不动，{n} 个，{}", told(&app));
        }
    }
    assert!(asked > 0 && erased > 0, "一次也没有问过、删过");
    assert!(odd.is_empty(), "{}", odd.join("\n"));
}
