//! 后台面板的测试：打开一个写好的会话（全都结束了的），在跑的那几条照样子改成在跑。真的在跑、停止、点击在 `tools/pty-drive.py` 里。

use super::*;
use crate::base::{ev::Loop, fsx, opt::Back};
use std::path::PathBuf;

const ID: &str = "00000000-0000-4000-8000-0000000000b2";

/// 一条命令、怎么结束的（`"reason":…` 那几格，空的是日志里没有回报）、输出。
type Ran<'a> = (&'a str, &'a str, &'a str);

/// 会话里依次启动了这几条，编号从 1 数。
fn session(name: &str, ran: &[Ran]) -> (Core, SessionId, PathBuf) {
    turns(name, &[ran])
}

/// 同上，一个回合一组。
fn turns(name: &str, all: &[&[Ran]]) -> (Core, SessionId, PathBuf) {
    let data = fsx::test_dir(name);
    let dir = data.join("sessions").join(ID);
    std::fs::create_dir_all(dir.join("jobs")).unwrap();
    let quoted = |s: &str| {
        let mut out = Vec::new();
        json::esc_inner(s, &mut out);
        String::from_utf8(out).unwrap()
    };
    let (mut log, mut n) = (String::new(), 0);
    for ran in all {
        log += "{\"k\":\"user\",\"text\":\"跑几条\",\"at\":1}\n";
        // 两条一次请求：一条回答里有几个调用时，各认各的命令。
        for (k, two) in ran.chunks(2).enumerate() {
            let call = |(i, r): (usize, &Ran)| {
                let args = format!(r#"{{"command":"{}","description":"第 {} 条","run_in_background":true}}"#, quoted(r.0), n + 2 * k + i + 1);
                format!(r#"{{"id":"c{i}","name":"shell","args":"{}"}}"#, quoted(&args))
            };
            log += &format!("{{\"k\":\"assistant\",\"calls\":[{}],\"model\":\"m\",\"at\":2}}\n", two.iter().enumerate().map(call).collect::<Vec<_>>().join(","));
            for i in 0..two.len() {
                log += &format!("{{\"k\":\"tool\",\"id\":\"c{i}\",\"name\":\"shell\",\"ok\":true,\"output\":\"起来了\",\"job\":\"j{}\",\"title\":\"t\",\"at\":3}}\n", n + 2 * k + i + 1);
            }
        }
        for r in *ran {
            n += 1;
            std::fs::write(dir.join(format!("jobs/j{n}.out")), r.2).unwrap();
            if !r.1.is_empty() {
                log += &format!("{{\"k\":\"user\",\"text\":\"x\",\"job\":\"j{n}\",\"title\":\"t\",{},\"at\":5}}\n", r.1);
            }
        }
        log += "{\"k\":\"end\",\"reason\":\"done\",\"at\":4}\n";
    }
    std::fs::write(dir.join("log.jsonl"), log).unwrap();
    std::fs::write(dir.join("meta.json"), "{\"cwd\":\"/\",\"turns\":1}").unwrap();
    let mut core = Core::at(data.clone(), String::new());
    let sid = core.load_session(ID, &mut Loop::new()).unwrap();
    // 套接字开好了，目录才好删。
    crate::base::disk::wait();
    (core, sid, data)
}

/// 画一帧，交回框里的每一行。选中的那一条写着记号的，左边的框线换成 `❯`：样子上只有底色不一样。
fn rows(p: &mut Panel, core: &Core, sid: SessionId, (w, room): (u16, u16)) -> Vec<String> {
    let g = Geo::of(w, room + 5);
    p.sid = sid;
    let (h, mut line) = (p.height(core, &g, room), Line::new());
    assert!(h <= room);
    (0..h)
        .map(|r| {
            p.draw(&g, r, h, 0, &mut line);
            assert_eq!(text::width(&line.text), (g.box_x + g.box_w) as usize, "{w}×{room}：{:?}", line.text);
            let said = &line.text[g.box_x as usize..];
            let plain = line.spans.iter().any(|s| s.1.bg == Bg::Picked) && !said.contains(opt::ICON_PROMPT.char());
            if plain { said.replacen('│', "❯", 1) } else { said.to_owned() }
        })
        .collect()
}

/// 编号是 `n` 的这几条改成在跑：核心里没有它们，照着排好的改。
fn run(p: &mut Panel, n: &[u32]) {
    let now = fmt::mono_ms();
    p.rows.iter_mut().filter(|r| n.contains(&r.at.n)).for_each(|r| r.at.since = Some(now.saturating_sub(2000)));
}

const OK: &str = r#""reason":"exited","exit":0,"ms":81234"#;

#[test]
fn every_way_of_ending_has_its_words_and_the_ended_ones_fold_into_one_row() {
    let (core, sid, dir) = session("panel-states", &[
        ("make 全部\nmake 测试", OK, ""),
        ("false", r#""reason":"exited","exit":3,"ms":10"#, ""),
        ("kill -9 $$", r#""reason":"exited","signal":9,"ms":10"#, ""),
        ("sleep 1", r#""reason":"stopped","ms":10"#, ""),
        ("sleep 2", r#""reason":"timed_out","ms":10"#, ""),
        ("yes", r#""reason":"too_large","ms":10"#, ""),
        ("sleep 3", "", ""),
        ("\u{1b}[31mecho\u{1b}[0m 一条很长的命令，长得一行里放不下，结尾是中文😀", OK, ""),
    ]);
    let mut p = Panel::default();
    // 没有回报的那一条重开时补了一条，还没进日志：它是最后结束的。
    let want = "╭─ 后台 · 0 个运行中的命令 ────────────────────────────────╮
│                                                          │
│❯ sleep 3                          （已停止 · mi 已退出） │
│  展开 7 个已结束的命令                                   │
│                                                          │
╰─ j/k 选择 · Enter 展开 · x 停止 · Esc 关闭 ──────────────╯";
    assert_eq!(rows(&mut p, &core, sid, (62, 20)).join("\n"), want);
    p.step(true);
    p.enter();
    let want = "╭─ 后台 · 0 个运行中的命令 ────────────────────────────────╮
│                                                          │
│  make 全部 …                             （完成 1m 21s） │
│✗ false                               （失败 · 退出码 3） │
│✗ kill -9 $$                            （失败 · 信号 9） │
│  sleep 1                                      （已停止） │
│  sleep 2                           （已停止 · 运行超时） │
│  yes                           （已停止 · 输出超出上限） │
│  sleep 3                          （已停止 · mi 已退出） │
│  echo 一条很长的命令，长得一行里放不下…  （完成 1m 21s） │
│❯ 收起已结束的命令                                        │
│                                                          │
╰─ j/k 选择 · Enter 展开 · x 停止 · Esc 关闭 ──────────────╯";
    assert_eq!(rows(&mut p, &core, sid, (62, 20)).join("\n"), want);
    let tones: Vec<Role> = p.rows.iter().filter_map(|r| Some(r.state.as_ref()?.1)).collect();
    use Role::{Error, Faint, Text, Warn};
    assert_eq!(tones, [Faint, Error, Error, Faint, Warn, Warn, Faint, Faint]);
    let marks: Vec<Role> = p.rows.iter().map(|r| r.mark.1).collect();
    assert_eq!(marks, [Text, Error, Error, Text, Text, Text, Text, Text, Text]);
    // 图标和分隔符照配置换。
    {
        let _back = Back;
        assert_eq!(opt::config(&[("icon.prompt", "»"), ("icon.separator", "｜"), ("keys.background_stop", "alt+d s")]), []);
        // 结束了的那几句是头一次画到时写好的。
        p.rows.iter_mut().for_each(|r| r.state = None);
        let got = rows(&mut p, &core, sid, (62, 20));
        assert!(got[0].starts_with("╭─ 后台｜0 个运行中的命令 ─") && got[10].starts_with("│» 收起已结束的命令 "), "{got:#?}");
        assert!(got[3].ends_with(" （失败｜退出码 3） │") && got[4].ends_with(" （失败｜信号 9） │"), "{got:#?}");
        assert!(got.last().unwrap().starts_with("╰─ j/k 选择 · Enter 展开 · Alt+D 停止 · Esc 关闭 ─"), "{got:#?}");
        // 花括号也能当按键，照写，不当成要换的键名；停止的那一个不分操作方式。
        let mut foot = |v: &[(&str, &str)]| {
            assert_eq!(opt::config(v), []);
            rows(&mut p, &core, sid, (62, 20)).pop().unwrap()
        };
        let got = foot(&[("keys.background_down", "{"), ("keys.background_up", "}"), ("keys.background_stop", "% d")]);
        assert!(got.starts_with("╰─ {/} 选择 · Enter 展开 · % 停止 · Esc 关闭 ─"), "{got}");
        // 方向键方式写方向键，不管配了什么。
        let got = foot(&[("tui.keys", "arrows"), ("keys.background_down", "alt+s"), ("keys.background_stop", "s alt+x")]);
        assert!(got.starts_with("╰─ ↑/↓ 选择 · Enter 展开 · s 停止 · Esc 关闭 ─"), "{got}");
    }
    // 收起来：选中的还是那一行；它前面的少了。
    p.enter();
    assert_eq!(rows(&mut p, &core, sid, (62, 20)).len(), 6);
    assert_eq!((p.sel, p.running()), (1, None));
    std::fs::remove_dir_all(dir).unwrap();
    // 只有一条结束了的，没有什么可收。
    let (core, sid, dir) = session("panel-one", &[("true", OK, "")]);
    for all in [false, true] {
        assert_eq!(rows(&mut Panel { all, ..Panel::default() }, &core, sid, (62, 20)).len(), 5);
    }
    std::fs::remove_dir_all(dir).unwrap();
}

/// 选中的跟着那一条命令走，不管它现在排第几；它自己收起来了就停在收起的那一行，不落到别的命令上。展开着的不收，一次只展开一条；上下不绕回。
#[test]
fn the_picked_one_stays_picked_when_others_end() {
    let all = [("sleep 1", OK, ""), ("sleep 2", OK, ""), ("sleep 3", OK, ""), ("sleep 4", OK, "")];
    let (core, sid, dir) = session("panel-pick", &all);
    let mut p = Panel { all: true, ..Panel::default() };
    rows(&mut p, &core, sid, (62, 20));
    run(&mut p, &[1, 2, 3, 4]);
    p.step(false);
    assert_eq!(p.sel, 0);
    for _ in 0..3 {
        p.step(true);
    }
    assert_eq!((p.sel, p.running()), (3, Some((sid, 4))));
    // 都结束了：前面的收起来，选中的还是第 4 条，它现在排在头一个。
    (p.all, p.seen) = (false, (9, 9, 9));
    rows(&mut p, &core, sid, (62, 20));
    assert_eq!((p.rows.iter().map(|r| r.at.n).collect::<Vec<_>>(), p.sel, p.running()), (vec![4, 0], 0, None));
    // 展开着的结束了也不收。
    (p.open, p.sel, p.seen) = (2, 1, (9, 9, 9));
    let got = rows(&mut p, &core, sid, (62, 30));
    assert_eq!(p.rows.iter().map(|r| r.at.n).collect::<Vec<_>>(), [2, 4, 0]);
    assert!(got[2].contains("sleep 2") && got[4].contains("（完成 1m 21s）"), "{got:#?}");
    p.sel = 1;
    p.enter();
    // 第 2 条收起来，选中的还是第 4 条。
    let got = rows(&mut p, &core, sid, (62, 30));
    assert_eq!(p.sel, 0);
    assert_eq!((p.open, p.rows.len(), got.iter().filter(|r| r.contains("没有输出")).count()), (4, 2, 1));
    p.enter();
    assert_eq!((p.open, rows(&mut p, &core, sid, (62, 30)).len()), (0, 6));
    // 选中的那一条自己收起来了：不管它原来排第几。
    for sel in 0..3 {
        (p.all, p.seen) = (true, (9, 9, 9));
        rows(&mut p, &core, sid, (62, 30));
        p.sel = sel;
        (p.all, p.seen) = (false, (9, 9, 9));
        rows(&mut p, &core, sid, (62, 30));
        assert_eq!((p.sel, p.rows[1].at.n), (1, 0), "{sel}");
    }
    for _ in 0..9 {
        p.step(true);
    }
    assert_eq!(p.sel, 1);
    // 选中的整条没了，也没有收起的那一行（日志被外面改过）：谁也不选，一直到人再按。
    (p.all, p.rows[0].at.n, p.sel, p.open) = (true, 77, 0, 0);
    let (one, only, dir2) = session("panel-gone", &[("sleep 9", OK, "")]);
    for _ in 0..2 {
        p.seen = (9, 9, 9);
        let got = rows(&mut p, &one, only, (62, 30));
        run(&mut p, &[1]);
        assert!(got.len() == 5 && !got.iter().any(|r| r.contains('❯')) && p.running().is_none(), "{got:#?}");
    }
    p.enter();
    assert_eq!(p.open, 0);
    p.step(false);
    assert_eq!(p.running(), Some((only, 1)));
    std::fs::remove_dir_all(dir2).unwrap();
    std::fs::remove_dir_all(dir).unwrap();
}

/// 鼠标停在哪一条上就选中哪一条，停在展开的几行上算它那一条，边框和空行不算；画面不为它滚。换回按键选，选中的又保持在正中。
#[test]
fn the_row_under_the_mouse_is_picked_and_stays_under_it() {
    let names: Vec<String> = (0..12).map(|i| format!("echo 第 {i} 条😀")).collect();
    let all: Vec<Ran> = names.iter().map(|n| (&**n, OK, "输出\n")).collect();
    let (core, sid, dir) = session("panel-point", &all);
    let mut p = Panel { sid, all: true, ..Panel::default() };
    // 一共十三行，露九行。
    let size = (62, 11);
    let draw = |p: &mut Panel| rows(p, &core, sid, size);
    let picked = |all: &[String]| all.iter().position(|l| l.contains('❯')).map(|i| i as u16);
    let before = draw(&mut p);
    assert_eq!((before.len(), picked(&before)), (11, Some(1)), "{before:#?}");
    for row in [8, 5, 8, 3] {
        assert!(p.point(row) && !p.point(row));
        let now = draw(&mut p);
        assert_eq!(picked(&now), Some(row), "{now:#?}");
        assert!(now.iter().zip(&before).all(|(a, b)| a.replace('❯', " ") == b.replace('❯', " ")), "画面滚了：{now:#?}");
    }
    assert!(!p.point(0) && !p.point(10), "边框");
    p.enter();
    draw(&mut p);
    p.step(true);
    let open = draw(&mut p);
    let body = open.iter().position(|l| l.contains("输出")).unwrap() as u16;
    assert!(p.point(body) && p.rows[p.sel].at.n == p.open, "停在展开的几行上，算那一条：{open:#?}");
    // 选中的那一条到了外面：滚到看得见它。
    p.sel = 11;
    let now = draw(&mut p);
    assert!(picked(&now).is_some(), "{now:#?}");
    std::fs::remove_dir_all(dir).unwrap();
}

/// 在跑的左边是转着的盲文，一拍一格，和时间线里的同一套；结束以后换成结果的记号，和时间线里那一行回报的一样。选中的也写记号，看底色认；展开的几行没有。
#[test]
fn a_running_command_turns_until_it_ends() {
    let _back = Back;
    let fails = r#""reason":"exited","exit":3,"ms":10"#;
    let (core, sid, dir) = session("panel-turns", &[("sleep 1", OK, "输出\n"), ("false", fails, ""), ("sleep 2", OK, "")]);
    let mut p = Panel { all: true, ..Panel::default() };
    let g = Geo::of(62, 25);
    rows(&mut p, &core, sid, (62, 20));
    run(&mut p, &[1, 2]);
    let h = p.height(&core, &g, 20);
    let mut line = Line::new();
    // 每一行的记号，和它的颜色。
    let mut marks = |p: &Panel, frame| {
        let of = |r| {
            p.draw(&g, r, h, frame, &mut line);
            let at = line.lead as usize;
            let icon = line.text[..at].trim_end().chars().last().unwrap();
            let sty = line.spans.iter().find(|s| s.0 as usize >= at).unwrap().1;
            (icon, sty.role, sty.bg)
        };
        (2..h - 2).map(of).collect::<Vec<_>>()
    };
    let frames = tx::SPINNER.chars().count();
    for (frame, c) in tx::SPINNER.chars().chain(tx::SPINNER.chars()).enumerate() {
        assert_eq!(marks(&p, frame), [(c, Role::OnAccent, Bg::Picked), (c, Role::Dim, Bg::None), ('│', Role::Text, Bg::None), ('│', Role::Text, Bg::None)], "{frame} / {frames}");
        assert_eq!((0..h).map(|r| p.turns(r)).collect::<Vec<_>>(), [false, false, true, true, false, false, false, false]);
    }
    // 展开的几行左边是空的，不跟着转。
    (p.open, p.fresh) = (1, true);
    let h2 = p.height(&core, &g, 20);
    assert!(h2 > h && (0..h2).filter(|&r| p.turns(r)).count() == 2, "{h2}");
    p.open = 0;
    p.rows.iter_mut().for_each(|r| r.at.since = None);
    p.height(&core, &g, 20);
    assert_eq!(marks(&p, 1), [('❯', Role::OnAccent, Bg::Picked), ('✗', Role::Error, Bg::None), ('│', Role::Text, Bg::None), ('│', Role::Text, Bg::None)]);
    assert!((0..h).all(|r| !p.turns(r)));
    // 图标照配置换；全部收起来的那一行选中了才写指针。
    assert_eq!(opt::config(&[("icon.spinner", "ab"), ("icon.background", "◆"), ("icon.error", "!"), ("icon.prompt", "»")]), []);
    p.rows.iter_mut().for_each(|r| r.state = None);
    run(&mut p, &[2]);
    p.sel = 3;
    p.height(&core, &g, 20);
    assert_eq!(marks(&p, 3).iter().map(|m| m.0).collect::<String>(), "│b│»");
    std::fs::remove_dir_all(dir).unwrap();
}

/// 按着、还有选中的字的时候一条都不挪：结束了的留在原地，只换记号和状态，不收起来；展开的一条有了新输出也不换掉眼前的几行。不选了再重排、再读。
#[test]
fn nothing_moves_while_something_is_picked() {
    let fails = r#""reason":"exited","exit":3,"ms":10"#;
    let (core, sid, dir) = session("panel-still", &[("sleep 1", OK, ""), ("false", fails, "第一行\n第二行\n"), ("sleep 2", OK, ""), ("sleep 3", OK, "")]);
    let mut p = Panel { all: true, open: 2, ..Panel::default() };
    let size = (62, 30);
    rows(&mut p, &core, sid, size);
    run(&mut p, &[1, 2, 3]);
    let before = rows(&mut p, &core, sid, size);
    // 收起结束了的：核心说它们都结束了，要是重排，只剩最后结束的、展开着的两条。
    (p.all, p.held, p.seen) = (false, Some((0, 0)), (9, 9, 9));
    std::fs::write(dir.join("sessions").join(ID).join("jobs/j2.out"), "第一行\n第二行\n第三行，结尾是中文😀\n").unwrap();
    p.fresh = true;
    let head = |rows: &[String]| rows.iter().map(|r| r.split(['（', '─']).next().unwrap().trim_start_matches(['│', '❯', ' ', '●', '✗', '⠋']).trim_end().to_owned()).collect::<Vec<_>>();
    for _ in 0..3 {
        let now = rows(&mut p, &core, sid, size);
        assert_eq!(head(&now), head(&before), "{before:#?}\n{now:#?}");
        assert!(now[2].contains("（完成 1m 21s）") && now[3].contains("✗") && !now.iter().any(|r| r.contains("运行中 ")), "{now:#?}");
    }
    p.held = None;
    let now = rows(&mut p, &core, sid, size);
    assert_eq!(p.rows.iter().map(|r| r.at.n).collect::<Vec<_>>(), [2, 4, 0], "{now:#?}");
    assert!(now.iter().any(|r| r.contains("第三行，结尾是中文😀")), "{now:#?}");
    // 展开、收起是人自己按的：选中的不作数了。
    p.held = Some((1, 2));
    p.enter();
    assert_eq!(p.held, None);
    std::fs::remove_dir_all(dir).unwrap();
}

/// 按着拖的时候滚动、复制滚出去的几行，都不用先画到它们：命令和怎么结束的现读；折下来的命令接回去还是原来的一行。选中的那一条总在露着的里面。
#[test]
fn rows_scrolled_out_can_be_read_and_folded_commands_join_up() {
    let long = "printf '%s ' 一条很长的命令，折成好几行 with some words and a_very_long_word_that_is_cut_in_the_middle_of_itself 结尾是中文😀";
    let two = format!("{long}\necho 第二行");
    let mut all: Vec<Ran> = vec![("echo 排在前面", OK, "输出\n"); 30];
    all[3].0 = &two;
    let (core, sid, dir) = session("panel-drag", &all);
    let mut p = Panel { sid, all: true, open: 4, ..Panel::default() };
    let (size, g) = ((40, 26), Geo::of(40, 31));
    rows(&mut p, &core, sid, size);
    let (total, h) = (p.rows.len() + p.body.len(), 26);
    let mut line = Line::new();
    let mut read = |p: &mut Panel, i: usize| {
        p.peek(&core, i);
        p.draw(&g, p.window().0, h, 0, &mut line);
        line.text[line.lead as usize..].trim_end_matches('│').trim_end().to_owned()
    };
    // 一行一行读：展开的那一条里，命令还是原来的两行。
    let was = p.window().1;
    let at = p.at + 1;
    let mut said = String::new();
    for i in at..at + p.body.len() {
        let text = read(&mut p, i);
        said += p.seam(i);
        said += &text;
    }
    assert!(said.contains(&two), "{said}");
    assert!((0..p.at).chain(at + p.body.len()..total).all(|i| p.seam(i) == "\n" && !read(&mut p, i).is_empty()));
    p.peek(&core, was);
    // 往下滚到底、往上滚到头：一次一行，选中的留在露着的里面，画面不自己跳回去。
    for (by, end) in [(1, total - p.window().2), (-1, 0)] {
        for _ in 0..total + 2 {
            let from = p.window().1;
            p.roll(by);
            let to = p.window().1;
            assert_eq!(to, if from == end { end } else { from.wrapping_add_signed(by) });
            let got = rows(&mut p, &core, sid, size);
            assert_eq!(p.window().1, to, "跳回去了：{got:#?}");
            assert_eq!(got.iter().filter(|l| l.contains('❯')).count(), 1, "{got:#?}");
        }
    }
    std::fs::remove_dir_all(dir).unwrap();
}

/// 撤掉一个回合：它启动的几条从面板里没了，展开着的那一条也收了，选中的不落到留下的那一条上。
#[test]
fn undoing_a_turn_takes_its_commands_out_of_the_panel() {
    let (mut core, sid, dir) = turns("panel-undo", &[&[("sleep 1", OK, "")], &[("sleep 2", OK, ""), ("sleep 3", OK, "")]]);
    let mut p = Panel { all: true, open: 2, ..Panel::default() };
    rows(&mut p, &core, sid, (62, 40));
    assert_eq!(p.rows.iter().map(|r| r.at.n).collect::<Vec<_>>(), [1, 2, 3, 0]);
    p.step(true);
    assert!(core.undo(sid, &mut crate::base::ev::Loop::new()).is_some());
    let got = rows(&mut p, &core, sid, (62, 40));
    run(&mut p, &[1]);
    assert_eq!((p.rows.iter().map(|r| r.at.n).collect::<Vec<_>>(), got.len(), p.running()), (vec![1], 5, None), "{got:#?}");
    p.step(false);
    assert_eq!(p.running(), Some((sid, 1)));
    // 撤回那一行、`meta.json` 写完了再删。
    crate::base::disk::wait();
    std::fs::remove_dir_all(dir).unwrap();
}

/// 展开的一条：状态、整条命令、输出的最后几行。来了新输出换成新的；放不下时命令写省略了几行、输出留最新的。
#[test]
fn an_opened_command_shows_itself_and_the_end_of_its_output() {
    let _back = Back;
    let command = (1..=30).map(|i| format!("echo 第{i}行命令")).collect::<Vec<_>>().join("\n");
    let output = |n| (1..=n).map(|i| format!("输出{i}😀\n")).collect::<String>();
    let (core, sid, dir) = session("panel-open", &[("sleep 1", OK, ""), (&command, OK, &output(20))]);
    let mut p = Panel::default();
    rows(&mut p, &core, sid, (62, 60));
    p.enter();
    let got = rows(&mut p, &core, sid, (62, 60));
    assert!(got[3].trim_matches(['│', ' ']).is_empty() && got[4].contains("│  （完成 1m 21s） "), "{got:#?}");
    let find = |got: &[String], what: &str| got.iter().position(|r| r.contains(what));
    assert_eq!((find(&got, "第2行命令"), find(&got, "第30行命令")), (Some(6), Some(34)));
    assert_eq!((find(&got, "输出8"), find(&got, "输出9"), find(&got, "输出20")), (None, Some(36), Some(47)), "默认最后 12 行");
    // 又写了两行：命令不重读（文件和日志都换掉也看不出来），输出换成新的。
    let file = dir.join("sessions").join(ID).join("jobs/j2.out");
    std::fs::write(&file, output(22)).unwrap();
    assert_eq!(rows(&mut p, &core, sid, (62, 60)), got, "没说有新的就不读");
    p.fresh = true;
    let now = rows(&mut p, &core, sid, (62, 60));
    assert_eq!((now.len(), find(&now, "输出10"), find(&now, "输出22")), (got.len(), None, Some(47)));
    // 24 行的终端：命令省略了几行写出来，最新的输出还在。
    let got = rows(&mut p, &core, sid, (62, 19));
    assert_eq!(got.len(), 19);
    assert!(got[1].contains("❯") && !got[17].contains("输出22"), "放不下时框里上下不空：{got:#?}");
    let cut = find(&got, "⋮ 已省略 ").unwrap();
    let left = got[4..cut].iter().filter(|r| r.contains("行命令")).count();
    assert!(got[cut].contains(&format!("已省略 {} 行", 30 - left)) && left >= 1, "{got:#?}");
    assert!(find(&got, "输出22").is_some() && find(&got, "make").is_none(), "{got:#?}");
    opt::JOB_ROWS.set(1);
    (p.size, p.seen) = ((0, 0), (9, 9, 9));
    let got = rows(&mut p, &core, sid, (62, 60));
    assert_eq!((find(&got, "输出21"), find(&got, "输出22")), (None, Some(36)));
    std::fs::remove_dir_all(dir).unwrap();
}

/// 展开的命令按词折行，不管多宽，一个字都不少（行尾的空格不算）；没有输出、有二进制的、文件没了的各写各的。
#[test]
fn an_opened_command_keeps_every_word_and_says_why_there_is_no_output() {
    let command = "cargo build --release --target x86_64-unknown-linux-musl --features one,two,three 2>&1 | grep -v 警告; sleep 40 # 都好了😀";
    let (core, sid, dir) = session("panel-words", &[(command, OK, ""), ("cat a", OK, "前面的字\na\0b\n"), ("echo", OK, "字")]);
    let mut p = Panel { all: true, open: 1, ..Panel::default() };
    for w in 40..=170 {
        let got = rows(&mut p, &core, sid, (w, 40));
        let end = got.iter().position(|r| r.contains("没有输出")).unwrap();
        let said: String = got[5..end].iter().flat_map(|r| r.trim_matches('│').chars()).filter(|c| *c != ' ').collect();
        assert_eq!(said, command.replace(' ', ""), "{w}：{got:#?}");
    }
    std::fs::remove_file(dir.join("sessions").join(ID).join("jobs/j3.out")).unwrap();
    for (n, why) in [(2, "│  输出包含二进制内容，无法显示 "), (3, "│  输出文件不存在 ")] {
        (p.open, p.size) = (n, (0, 0));
        let got = rows(&mut p, &core, sid, (62, 40));
        assert!(got.iter().any(|r| r.contains(why)) && !got.iter().any(|r| r.contains("没有输出")), "{got:#?}");
    }
    std::fs::remove_dir_all(dir).unwrap();
}

/// 任何大小的窗口里都画得下；选中的总露着，展开的一条露得出最新的一行输出；点哪一行就是哪一条。
#[test]
fn it_fits_any_window_and_clicks_land_on_the_row_that_is_drawn() {
    let long = "echo 一条很长很长的命令，里面有空格 and words，结尾是中文😀 ".repeat(8);
    let out: String = (1..=40).map(|i| format!("输出{i}：很长的一行，一直写到窗口外面去，结尾是表情😀\n")).collect();
    let mut all: Vec<Ran> = (0..9).map(|_| ("sleep 1", OK, "")).collect();
    all[4] = (&long, OK, &out);
    let (core, sid, dir) = session("panel-fits", &all);
    let mut p = Panel { all: true, ..Panel::default() };
    rows(&mut p, &core, sid, (62, 30));
    for open in [0, 5] {
        p.open = open;
        for w in (1..=130).chain([200, 1000]) {
            for room in [1, 2, 3, 4, 5, 6, 7, 8, 9, 12, 19, 40] {
                let g = Geo::of(w, room + 5);
                if g.small() {
                    p.height(&core, &g, room);
                    continue;
                }
                for sel in [0, 4, 5, 9] {
                    (p.sel, p.open) = (sel, open);
                    p.seen = (9, 9, 9);
                    let got = rows(&mut p, &core, sid, (w, room));
                    if room < 3 {
                        assert!(got.is_empty());
                        continue;
                    }
                    assert_eq!(got.iter().filter(|r| r.contains('❯')).count(), 1, "{w}×{room} 选中 {sel}：{got:#?}");
                    // 展开的那一条的状态总写着。
                    assert!(sel != 4 || open == 0 || room < 6 || got.iter().any(|r| r.contains("│  （完成") || r.contains("│   （完成")), "{w}×{room}：{got:#?}");
                    if sel == 4 && open == 5 && room >= 6 {
                        assert!(got.iter().any(|r| r.contains("输出40")), "{w}×{room}：{got:#?}");
                    }
                    for (y, r) in got.iter().enumerate() {
                        assert_eq!(p.spot(y as u16) == Some((sel, None)), r.contains('❯'), "{w}×{room} 第 {y} 行");
                    }
                }
            }
        }
    }
    // 点展开的那几行也算那一条：收起来。
    (p.sel, p.open, p.seen) = (0, 5, (9, 9, 9));
    let got = rows(&mut p, &core, sid, (62, 40));
    let y = got.iter().position(|r| r.contains("输出40")).unwrap() as u16;
    p.click(0);
    p.click(got.len() as u16 - 1);
    assert_eq!((p.sel, p.open), (0, 5), "点边框什么都不做");
    p.click(y);
    assert_eq!((p.sel, p.open), (4, 0));
    std::fs::remove_dir_all(dir).unwrap();
}
