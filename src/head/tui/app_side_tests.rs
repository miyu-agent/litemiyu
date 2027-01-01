//! 侧边栏：什么时候有、每一行写什么，出现以后每一帧只写变了的行、写完和整屏重画的一样，没有的时候一个字节都不多。
use super::super::side::Hit;
use super::*;

/// 照终端的样子认界面写的字：每一格是什么字、什么颜色。
pub struct Seen {
    w: usize,
    pub cells: Vec<Vec<(String, String)>>,
    at: (usize, usize),
    sty: String,
}

impl Seen {
    fn new(app: &App) -> Seen {
        let (w, h) = ((app.geo.w + app.scr.side) as usize, app.geo.h as usize);
        Seen { w, cells: vec![vec![(" ".into(), String::new()); w]; h], at: (0, 0), sty: String::new() }
    }

    /// 收下一帧，交回写过哪些列。
    pub fn feed(&mut self, bytes: &[u8]) -> Vec<(usize, usize)> {
        let (text, mut wrote) = (std::str::from_utf8(bytes).unwrap(), Vec::new());
        for (k, seq) in text.split("\x1b[").enumerate() {
            let said = if k == 0 {
                seq
            } else {
                let (code, said) = seq.split_at(seq.find(|c: char| c.is_ascii_alphabetic()).unwrap() + 1);
                let (args, last) = code.split_at(code.len() - 1);
                let blank = || (" ".to_owned(), String::new());
                match last {
                    "H" => {
                        let (y, x) = args.split_once(';').unwrap();
                        self.at = (x.parse::<usize>().unwrap() - 1, y.parse::<usize>().unwrap() - 1);
                    }
                    "K" => self.cells[self.at.1][self.at.0..].fill(blank()),
                    "X" => {
                        let n: usize = args.parse().unwrap();
                        assert!(self.at.0 + n <= self.w, "擦过了头");
                        self.cells[self.at.1][self.at.0..self.at.0 + n].fill(blank());
                    }
                    "J" => self.cells.iter_mut().for_each(|r| r.fill(blank())),
                    "m" if args == "0" => self.sty.clear(),
                    "m" => {
                        self.sty.push_str(args);
                        self.sty.push(';');
                    }
                    "h" | "l" => {}
                    _ => panic!("不认识 {code}"),
                }
                said
            };
            for (c, n) in text::clusters(said) {
                let (x, y) = self.at;
                assert!(x + n <= self.w, "第 {y} 行写到了窗口外面：{said}");
                self.cells[y][x] = (c.into(), self.sty.clone());
                if n == 2 {
                    self.cells[y][x + 1] = (String::new(), self.sty.clone());
                }
                wrote.push((x, y));
                self.at.0 += n;
            }
        }
        wrote
    }

    /// 第 `from` 列起的字，一行一行的。
    pub fn text(&self, from: usize) -> Vec<String> {
        self.cells.iter().map(|r| r[from..].iter().map(|c| &*c.0).collect::<String>().trim_end().to_owned()).collect()
    }
}

/// 整屏重画一遍。
pub fn anew(app: &mut App) -> Seen {
    app.scr.reset(app.geo.w, app.geo.h);
    app.dirty = true;
    app.draw();
    let mut s = Seen::new(app);
    s.feed(&app.scr.last);
    s
}

/// 侧边栏里写着的，去掉竖线、空行，行首的两格留着。
fn said(app: &mut App) -> Vec<String> {
    let s = anew(app);
    s.text(app.geo.w as usize).iter().map(|l| l.strip_prefix('│').unwrap().trim_start_matches(' ').to_owned()).filter(|l| !l.is_empty()).collect()
}

#[test]
fn the_side_bar_is_there_when_the_window_is_wide_and_something_was_said() {
    let _back = opt::Back;
    // 名字长：源码放在多短的路径里，工作区的路径都要折行。
    let (mut app, _fake) = after_a_turn("app-side-with-a-long-name");
    app.view.usage = footer::Usage { used: 52_000, input: 300_000, output: 12_000, cache: 246_000, breaks: 1 };
    app.view.cost.add(&Cost { n: 420_000_000_000, unit: [0; 3] });
    let short = app.core.id(app.view.sid)[28..].to_owned();
    app.size(120, 40);
    assert_eq!((app.scr.side, app.geo == Geo::of(81, 40)), (39, true));
    let dir = status::tilde(&app.core.cwd(app.view.sid).to_string_lossy());
    let all = said(&mut app);
    // 没有窗口大小的：没有那一根条。路径照 `/` 折，接回去一个字不差。
    let at = all.iter().position(|l| l == "上下文").unwrap();
    assert_eq!(all[..4], ["说一句".to_owned(), format!("#{short}"), "预设 全部功能".into(), "工作区".into()]);
    assert!(at > 5 && all[4..at].concat() == dir && all[4..at - 1].iter().all(|l| l.ends_with('/')) && all[4..at].iter().all(|l| text::width(l) <= 34), "{all:?}");
    assert_eq!(all[at..], ["上下文", "52k", "跳转消息", "❯ 说一句", "最近会话", "❱ 说一句"]);
    // 段和段之间空一行，标题前面一格、内容前面三格；竖线从顶到底。
    let rows = anew(&mut app).text(81);
    assert!(rows.iter().all(|r| r.starts_with('│')) && rows[0] == "│" && rows[1] == "│ 说一句" && rows[2] == format!("│   #{short}") && rows[4] == "│", "{rows:?}");

    // 窄一列就没有，写成 0 的多宽都没有，首页也没有；没有的时候版面和以前的一样。
    let none = |app: &mut App, w: u16, g: Geo| {
        app.size(w, 40);
        let shown = anew(app);
        assert!(app.scr.side == 0 && app.side.is_none() && app.geo == g, "{w}");
        // 擦掉几格的那一种：侧边栏才用。临时目录的名字里也可能有 `X`，只认控制序列。
        let wipes = String::from_utf8(app.scr.last.clone()).unwrap().split("\x1b[").skip(1).any(|s| s.trim_start_matches(|c: char| c.is_ascii_digit()).starts_with('X'));
        assert!(!wipes && shown.w == w as usize, "{w}");
    };
    none(&mut app, 119, Geo::of(119, 40));
    opt::SIDEBAR_FROM.set(0);
    none(&mut app, 200, Geo::of(200, 40));
    opt::SIDEBAR_FROM.set(120);
    app.size(200, 40);
    assert_eq!(app.scr.side, 39);
    app.command("undo");
    app.input = Input::default();
    frame(&mut app, 0, "");
    none(&mut app, 200, Geo::home(200, 40));
    // 宽度可以改，窗口再窄正文也至少有 [`geo::MIN_W`] 列。
    enter(&mut app, "再说一句");
    frame(&mut app, 0, "");
    assert_eq!((app.scr.side, app.geo == Geo::of(161, 40)), (39, true));
    (opt::SIDEBAR_FROM.set(1), opt::SIDEBAR_WIDTH.set(60));
    app.size(80, 40);
    assert_eq!(app.scr.side, 0);
    app.size(81, 40);
    assert_eq!((app.scr.side, app.geo.w), (61, 20));
    app.size(200, 9);
    assert_eq!(app.scr.side, 0, "窗口太矮");
}

/// 模型的窗口有多大，画出来以后才知道、后来变了的，下一帧就照新的写。
#[test]
fn the_size_of_the_window_shows_as_soon_as_it_is_known() {
    let _back = opt::Back;
    let (mut app, _fake) = after_a_turn("app-side-window");
    app.size(140, 40);
    app.view.usage = footer::Usage { used: 1000, ..Default::default() };
    let mut s = anew(&mut app);
    for (n, want) in [(4000, "1k / 4k · 25%"), (8000, "1k / 8k · 12.5%")] {
        app.core.window_is(n);
        app.dirty = true;
        app.scr.last.clear();
        app.draw();
        s.feed(&app.scr.last);
        assert!(s.text(101).iter().any(|l| l.contains(want)), "{:?}", s.text(101));
    }
}

/// 重新读过配置（`mi reload`、关了配置程序）：每一段几行、有多宽都照新的，和刚打开的一样；滚到的地方不动。
#[test]
fn what_was_changed_in_the_config_shows_at_once() {
    let _back = opt::Back;
    // 多窄都有：没有终端时读到的是 80 列，收起来又出现就等于重新打开了。
    (opt::SIDEBAR_SESSIONS.set(2), opt::SIDEBAR_JUMPS.set(0), opt::SIDEBAR_FROM.set(1));
    let mut app = among("app-side-renewed", 6, 5);
    let settle = |app: &mut App| {
        frame(app, 0, "");
        while app.side.as_ref().is_some_and(|s| s.look.is_some()) {
            frame(app, 1, "");
        }
        frame(app, 0, "");
    };
    // 没有终端，读到的大小不作数。
    let renew = |app: &mut App| {
        app.renewed();
        app.size(140, 44);
    };
    settle(&mut app);
    let few = part(&mut app, "最近会话");
    assert_eq!((few.len(), said(&mut app).contains(&"跳转消息".to_owned())), (2, false), "{few:?}");
    // 只变多了：窗口、宽度都没有变，也要重新列。
    (opt::SIDEBAR_SESSIONS.set(5), opt::SIDEBAR_JUMPS.set(8));
    renew(&mut app);
    settle(&mut app);
    let more = part(&mut app, "最近会话");
    assert_eq!((more.len(), &more[..2], said(&mut app).contains(&"跳转消息".to_owned())), (5, &few[..], true), "{more:?}");
    // 没有这一段的，又有了。
    opt::SIDEBAR_SESSIONS.set(0);
    renew(&mut app);
    settle(&mut app);
    assert!(part(&mut app, "最近会话").is_empty());
    (opt::SIDEBAR_SESSIONS.set(5), opt::SIDEBAR_WIDTH.set(30));
    renew(&mut app);
    settle(&mut app);
    let narrow = part(&mut app, "最近会话");
    assert_eq!((app.scr.side, narrow.len()), (31, 5), "{narrow:?}");
}

/// 侧边栏让状态行变窄以后，「上下文超出窗口」后面的「压缩」点击的位置和写着的字对得上，用量也是；侧边栏里的数不变红，同旧版。
#[test]
fn the_button_of_a_stuck_session_is_where_it_is_written() {
    let _back = opt::Back;
    let (mut app, _fake) = after_a_turn("app-side-stuck");
    app.core.window_is(4000);
    for w in [120, 125, 160, 200] {
        app.size(w, 40);
        app.view.usage = footer::Usage { used: 3000, ..Default::default() };
        let calm = anew(&mut app);
        assert_eq!(app.compact_x, u16::MAX, "{w}");
        app.view.usage.used = 5000;
        let s = anew(&mut app);
        let (x, y, g) = (app.compact_x as usize, app.foot_y as usize, app.geo.w as usize);
        assert_eq!((app.scr.side, s.cells[y][x..x + 4].iter().map(|c| &*c.0).collect::<String>()), (39, "压缩".into()), "{w}");
        assert!(x + 4 <= g && s.cells[y][g].0 == "│", "{w}");
        let at = |c: &(String, String)| c.1.clone();
        let find = |s: &Seen| (0..40).find(|&y| s.text(g)[y].contains("4k · ")).unwrap();
        assert_eq!(at(&calm.cells[find(&calm)][g + 4]), at(&s.cells[find(&s)][g + 4]), "{w}");
        for (at, spot) in [(x, Spot::Compact), (x + 3, Spot::Compact), (x - 1, Spot::Usage)] {
            rest(&mut app, (at as u16, y as u16));
            assert!(h(&app).lit == spot, "{w} {at}");
        }
        rest(&mut app, (g as u16 + 2, y as u16));
        assert!(h(&app).lit == Spot::None, "{w}");
    }
}

/// 标题是 `head` 的一段，带着记号；没有这一段的是空的。
fn part(app: &mut App, head: &str) -> Vec<String> {
    let all = anew(app).text(app.geo.w as usize);
    let from = all.iter().position(|l| l.strip_prefix('│').is_some_and(|l| l.trim() == head)).map_or(all.len(), |i| i + 1);
    all[from..].iter().take_while(|l| *l != "│").map(|l| l.strip_prefix("│ ").unwrap().to_owned()).collect()
}

/// 最近说过的几句，老的在上，一句一行；现在的那一句前面有箭头，往上翻着的是画面里最上面的内容回答的那一句；点一行就跳过去。
#[test]
fn the_last_things_said_are_listed_and_a_click_goes_there() {
    let _back = opt::Back;
    opt::SIDEBAR_SESSIONS.set(0);
    let (lines, said) = jumps::talk();
    let mut app = jumps::opened("app-side-jumps", &lines);
    app.size(140, 40);
    let marked = |at: Option<usize>| -> Vec<String> { said[23..].iter().enumerate().map(|(i, s)| format!("{} {s}", if at == Some(i + 23) { '❯' } else { ' ' })).collect() };
    // 头一行写不下的截掉，别的几行不写；定时触发、别的会话发来的、撤回了的不算。
    let short = |all: Vec<String>| -> Vec<String> { all.into_iter().map(|l| l.split("很长").next().unwrap().trim_end().trim_end_matches(['\t', '"', '{', '}', '\\']).trim_end().to_owned()).collect() };
    let now = part(&mut app, "跳转消息");
    assert!(now.iter().all(|l| text::width(l) <= 36), "{now:?}");
    assert_eq!(short(now), marked(Some(30)));
    // 一句一句地点过去：点的那一句到了正文的顶上，箭头跟着走。
    let first = (0..app.geo.h).find(|&y| matches!(app.beside(y), Hit::Jump(_))).unwrap();
    let want = app.view.lately(&app.core, 8);
    for (i, line) in want.iter().copied().enumerate().rev().skip(1) {
        assert_eq!(app.beside(first + i as u16), Hit::Jump(line));
        click(&mut app, (110, first + i as u16));
        frame(&mut app, 0, "");
        assert_eq!(app.view.place().unwrap().0, line);
        assert_eq!(short(part(&mut app, "跳转消息")), marked(Some(i + 23)));
    }
    // 标题、空着的行、竖线外面的点了没有事。
    let was = app.view.place();
    for y in (0..app.geo.h).filter(|y| !(first..first + 8).contains(y)) {
        if app.beside(y) == Hit::Id {
            continue;
        }
        assert_eq!(app.beside(y), Hit::None);
        click(&mut app, (110, y));
    }
    frame(&mut app, 0, "");
    assert!(app.view.place() == was);
    // 翻到比列着的都早的地方，没有箭头；回到最底部，又是最后一句。
    app.view.scroll(&app.core, -100_000);
    app.dirty = true;
    frame(&mut app, 0, "");
    assert_eq!(short(part(&mut app, "跳转消息")), marked(None));
    app.view.bottom();
    app.dirty = true;
    frame(&mut app, 0, "");
    assert_eq!(short(part(&mut app, "跳转消息")), marked(Some(30)));
    // 撤回一句：它没有了，前面的补上来。要几句照配置，0 是没有这一段。
    app.command("undo");
    app.input = Input::default();
    frame(&mut app, 0, "");
    let now = short(part(&mut app, "跳转消息"));
    assert!(now.len() == 8 && now[0] == format!("  {}", said[22]) && now[7] == format!("❯ {}", said[29]), "{now:?}");
    opt::SIDEBAR_JUMPS.set(2);
    app.unfix(false);
    assert_eq!(part(&mut app, "跳转消息").len(), 2);
    opt::SIDEBAR_JUMPS.set(0);
    app.unfix(false);
    assert!(part(&mut app, "跳转消息").is_empty());
}

/// 盘上有 `n` 个会话，一个比一个新，打开着的第 `now` 个最新，窗口 140 列、44 行。
fn among(name: &str, n: usize, now: usize) -> App {
    let dir = fsx::test_dir(name);
    for i in 0..n {
        let at = dir.join("data/sessions").join(id_of(i));
        std::fs::create_dir_all(&at).unwrap();
        let said = jumps::turn(&format!("第 {i} 个会话😀"), 1).join("\n") + "\n";
        std::fs::write(at.join("log.jsonl"), said.replace("/工作", "/工作/很长的一级目录名字😀/再来一级目录/最里面的一级")).unwrap();
        std::fs::write(at.join("meta.json"), format!("{{\"preview\":\"第 {i} 个会话😀\",\"cwd\":\"{}\",\"updated\":{}}}\n", if i == 7 { "/别处😀" } else { "" }, 1_766_233_802_000 + if i == now { n } else { i } as u64 * 1000)).unwrap();
    }
    let (mut core, mut lp) = (Core::at(dir.join("data"), String::new()), Loop::new());
    let sid = core.load_session(&id_of(now), &mut lp).unwrap();
    let mut app = App::new(core, lp, Term::none(), sid, &dir);
    app.input = Input::default(); // 不碰真的输入历史
    app.size(140, 44);
    app.show(sid);
    while app.core.loading(app.view.sid) {
        frame(&mut app, 1, "");
    }
    frame(&mut app, 0, "");
    app
}

/// 最近的会话，近的在前；当前的在原来的位置，前面有箭头，排在名额以外的接在最后。点一个就切过去，先后不变。
#[test]
fn the_latest_sessions_are_listed_and_a_click_opens_one() {
    let _back = opt::Back;
    let mut app = among("app-side-seats", 12, 3);
    let want = |all: &[usize], here: usize| all.iter().map(|&i| format!("{} 第 {i} 个会话😀", if i == here { '❱' } else { ' ' })).collect::<Vec<_>>();
    assert_eq!(part(&mut app, "最近会话"), want(&[3, 11, 10, 9, 8, 7, 6, 5], 3));
    let first = (0..app.geo.h).find(|&y| app.beside(y) == Hit::Go(0)).unwrap();
    let open = |app: &mut App, row: u16| {
        click(app, (110, first + row));
        frame(app, 0, "");
        while app.next.is_some() || app.core.loading(app.view.sid) {
            frame(app, 1, "");
        }
        frame(app, 0, "");
    };
    for (row, n) in [(3, 9), (7, 5), (0, 3), (3, 9)] {
        open(&mut app, row);
        assert_eq!((app.core.id(app.view.sid).to_owned(), part(&mut app, "最近会话")), (id_of(n), want(&[3, 11, 10, 9, 8, 7, 6, 5], n)));
    }
    // 点当前的没有事。
    let was = app.view.sid;
    app.toast = None; // 换过去的时候说了它原来的模型用不了
    open(&mut app, 3);
    assert!(app.view.sid == was && app.toast.is_none());
    // 从 `/sessions` 打开一个没有列着的：接在最后，看过它不算有过动静。
    app.go(&id_of(0));
    while app.next.is_some() || app.core.loading(app.view.sid) {
        frame(&mut app, 1, "");
    }
    frame(&mut app, 0, "");
    assert_eq!(part(&mut app, "最近会话"), want(&[3, 11, 10, 9, 8, 7, 6, 0], 0));
    // 几个照配置。
    opt::SIDEBAR_SESSIONS.set(3);
    app.side.as_mut().unwrap().stale = true;
    app.unfix(false);
    app.dirty = true;
    frame(&mut app, 0, "");
    assert_eq!(part(&mut app, "最近会话"), want(&[3, 11, 0], 0));
    // 在别的窗口里跑着的转圈，过一阵再看一次：跑完了就不转了，也不再醒。
    app.side.as_mut().unwrap().seats[1].live = menu::BUSY_ELSEWHERE;
    app.unfix(false);
    app.draw();
    let spun = |app: &mut App| part(app, "最近会话")[1].chars().next().unwrap();
    assert!(tx::SPINNER.contains(spun(&mut app)) && app.lp.armed(T_TICK));
    app.side.as_mut().unwrap().asked = 0;
    let drawn = app.side.as_ref().unwrap().step;
    while app.beat(false).0 == drawn {
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
    app.tick();
    assert!(app.side.as_ref().unwrap().look.is_some());
    frame(&mut app, 0, "");
    frame(&mut app, opt::TICK_MS.get() as u64, "");
    assert_eq!((spun(&mut app), app.lp.armed(T_TICK)), (' ', false));
}

/// 切走以后还在说的转圈，只有那一格在变；说完了是圆点，看过以后没有了。
#[test]
fn a_session_left_working_turns_until_it_is_done_and_seen() {
    let fake = serve(|req, _| if String::from_utf8_lossy(req).contains("第二个") { answer(4) } else { Reply { parts: vec![b"HTTP/1.1 200 OK\r\n\r\n".to_vec()], gap_ms: 0, hold: true } });
    let dir = fsx::test_dir("app-side-turns");
    let mut core = Core::at(dir.join("data"), fake.url());
    let first = core.new_session(&dir).unwrap();
    let mut app = App::new(core, Loop::new(), Term::none(), first, &dir);
    app.input = Input::default(); // 不碰真的输入历史
    app.size(140, 44);
    enter(&mut app, "头一个，还在说😀");
    frame(&mut app, 2, "");
    let marks = |app: &mut App| -> Vec<char> { part(app, "最近会话").iter().map(|l| if tx::SPINNER.contains(l.chars().next().unwrap()) { '⠋' } else { l.chars().next().unwrap() }).collect() };
    // 当前的在跑：转圈盖过箭头。
    assert_eq!(marks(&mut app), ['⠋']);
    enter(&mut app, "/new");
    enter(&mut app, "第二个，说完了😀");
    while app.busy() {
        frame(&mut app, 2, "");
    }
    frame(&mut app, 0, "");
    assert_eq!(marks(&mut app), ['❱', '⠋']);
    // 空着的时候照样走，写的只有那一格。符号照钟走：上一帧画得晚、已经是新的一格了的，紧跟着的一拍一个字节都不写。
    let mut shown = anew(&mut app);
    let y = app.side.as_ref().unwrap().spins[0] as usize;
    std::thread::sleep(std::time::Duration::from_millis(250));
    app.dirty = true;
    app.draw();
    shown.feed(&app.scr.last);
    let mut moved = 0;
    while moved < 4 {
        app.lp.timer(200, T_FRAME);
        let mut events = Vec::new();
        while events.is_empty() || !events.iter().any(|e: &Event| e.token == T_TICK) {
            events.clear();
            app.lp.wait(&mut events);
        }
        app.scr.last.clear();
        let was = app.side.as_ref().unwrap().step;
        app.tick();
        if app.side.as_ref().unwrap().step == was {
            assert!(app.scr.last.is_empty(), "{:?}", app.scr.last);
            continue;
        }
        assert_eq!(shown.feed(&app.scr.last), [(103, y)]);
        moved += 1;
    }
    app.core.cancel(first, &mut app.lp);
    while app.core.busy(first) {
        frame(&mut app, 2, "");
    }
    frame(&mut app, 0, "");
    let now = marks(&mut app);
    assert!(now.contains(&'●') && now.contains(&'❱'), "{now:?}");
    app.show(first);
    frame(&mut app, 0, "");
    let now = marks(&mut app);
    assert!(now.contains(&' ') && now.contains(&'❱'), "{now:?}");
}

/// 第 `y` 行写着的，去掉竖线、行首的空格。
fn beside(s: &Seen, app: &App, y: u16) -> String {
    s.text(app.geo.w as usize)[y as usize].trim_matches(['│', ' ', '█', '▔', '▀']).to_owned()
}

/// 放不下的时候，鼠标在上面用滚轮滚它，正文不动；这时最右一列有滚动条，离开就没有了。点的是滚到那里的那一行。内容少了往上收。
#[test]
fn it_scrolls_where_the_window_is_too_short() {
    let _back = opt::Back;
    let mut app = among("app-side-scroll", 12, 3);
    app.size(140, 12);
    let bar = |s: &Seen| s.cells.iter().map(|r| r[139].0.clone()).collect::<String>().trim_end().to_owned();
    let mut s = anew(&mut app);
    let all = app.side.as_ref().unwrap().total;
    assert!(all > 11 + 6 && bar(&s).is_empty() && beside(&s, &app, 0).is_empty(), "{all}");
    let first = beside(&s, &app, 1);
    // 鼠标来到上面：只多了滚动条。
    app.at = (110, 9);
    app.rest();
    app.scr.last.clear();
    app.draw();
    assert!(s.feed(&app.scr.last).iter().all(|p| p.0 >= 101));
    assert!(bar(&s).starts_with([' ', '█']) && bar(&s).contains('│') && s.cells[0][139].0 == " ", "{:?}", bar(&s));
    let body = s.text(0).iter().map(|r| r.chars().take(60).collect::<String>()).collect::<Vec<_>>();
    let mut last = Vec::new();
    for n in 1..9 {
        app.on_input(term::Input::Wheel(1));
        app.scr.last.clear();
        app.draw();
        s.feed(&app.scr.last);
        assert_eq!(app.side.as_ref().unwrap().top, (n * 3).min(all - 11));
        let now = s.text(0).iter().map(|r| r.chars().take(60).collect::<String>()).collect::<Vec<_>>();
        assert!(now == body && beside(&s, &app, 0).is_empty(), "正文也动了");
        last = (1..12).map(|y| beside(&s, &app, y)).collect();
    }
    assert!(!last.contains(&first) && last[3].starts_with("❱ 第 3 个会话") && last[10].starts_with("第 5 个会话") && s.cells[11][139].0 == "█", "{last:?}");
    // 点的是露着的那一行。
    let y = last.iter().position(|l| l.starts_with("第 9 个会话")).unwrap() as u16 + 1;
    click(&mut app, (110, y));
    assert!(app.next.is_some() || app.core.id(app.view.sid) == id_of(9));
    while app.next.is_some() || app.core.loading(app.view.sid) {
        frame(&mut app, 1, "");
    }
    frame(&mut app, 0, "");
    let s = anew(&mut app);
    assert_eq!((app.core.id(app.view.sid), &*beside(&s, &app, y)), (&*id_of(9), "❱ 第 9 个会话😀"));
    // 离开了：滚动条没有了，滚到的地方不变。
    let top = app.side.as_ref().unwrap().top;
    mouse(&mut app, Act::Move, (20, 9));
    let s = anew(&mut app);
    assert!(bar(&s).is_empty() && app.side.as_ref().unwrap().top == top);
    app.on_input(term::Input::Wheel(-1));
    assert_eq!(app.side.as_ref().unwrap().top, top);
    // 少了一段。
    opt::SIDEBAR_SESSIONS.set(0);
    app.unfix(false);
    let s = anew(&mut app);
    let side = app.side.as_ref().unwrap();
    assert!(side.top == side.total.saturating_sub(11) && side.top < top, "{} {}", side.top, side.total);
    assert!(side.total < 11 || !beside(&s, &app, 11).is_empty());
}

/// 窗口变窄、没有侧边栏了，鼠标还没有动过：记着的位置在窗口右边以外，滚轮照样滚正文。
#[test]
fn the_wheel_scrolls_the_text_after_the_window_got_narrow() {
    let _back = opt::Back;
    let (mut app, _fake) = after_running("app-side-narrow", r#"{"description":"第二条","command":"seq 1 2000"}"#, "一段回答😀\n\n".repeat(30));
    for from in [120, 0] {
        opt::SIDEBAR_FROM.set(from);
        app.size(200, 50);
        frame(&mut app, 0, "");
        mouse(&mut app, Act::Move, (190, 4));
        app.size(60, 14);
        frame(&mut app, 0, "");
        let was = app.view.rows(&app.core, 60, app.body_h);
        app.on_input(term::Input::Wheel(-1));
        frame(&mut app, 0, "");
        assert_ne!(app.view.rows(&app.core, 60, app.body_h), was, "从 {from} 列起");
        app.on_input(term::Input::Wheel(1));
        frame(&mut app, 0, "");
        assert_eq!(app.view.rows(&app.core, 60, app.body_h), was, "从 {from} 列起");
    }
}

/// 按着拖是选字，松开就复制：折下来的路径接回一行，空的一行不要，记号选不中。点短编号复制完整的编号。
#[test]
fn what_is_dragged_over_is_copied() {
    let _back = opt::Back;
    let mut app = among("app-side-pick", 12, 3);
    let s = anew(&mut app);
    let all = s.text(101).iter().map(|l| l.trim_start_matches(['│', ' ']).to_owned()).collect::<Vec<_>>();
    let row = |what: &str| all.iter().position(|l| l == what).unwrap() as u16;
    let sent = |app: &mut App, from: (u16, u16), to: (u16, u16)| {
        clipped();
        mouse(app, Act::Press, from);
        mouse(app, Act::Drag, to);
        mouse(app, Act::Release, to);
        clipped()
    };
    // 反色的：样式和没有选着的时候不一样的格子。
    let lit = |app: &mut App| -> usize { anew(app).cells.iter().flatten().zip(s.cells.iter().flatten()).enumerate().filter(|(i, (a, b))| i % 140 > 101 && a.0 == b.0 && a.1 != b.1).count() };
    assert_eq!(lit(&mut app), 0);
    // 从标题拖到路径的末尾。
    let (dir, path) = (row("工作区"), status::tilde(&app.core.cwd(app.view.sid).to_string_lossy()));
    let end = (dir + 1..).find(|&y| all[y as usize].is_empty()).unwrap();
    assert!(end > dir + 2, "没有折行：{all:?}");
    assert_eq!(sent(&mut app, (102, dir), (139, end)).unwrap(), format!("工作区\n{path}"));
    let on = lit(&mut app);
    assert!(on > text::width(&path), "{on}");
    // 再按一次 Ctrl+C 再复制一次，不当成停下或者退出；接着就不选了。
    app.on_input(term::Input::Key(Key::Char('c'), CTRL));
    assert_eq!((clipped().unwrap(), lit(&mut app)), (format!("工作区\n{path}"), 0));
    // 倒着拖，从半个宽字的地方起：碰到的整个算。
    assert_eq!(sent(&mut app, (105, dir), (102, dir)).as_deref(), Some("工作"));
    app.on_input(term::Input::Key(Key::Esc, 0));
    assert!(lit(&mut app) == 0 && !app.quit);
    // 记号不算，跨两段的中间空行不要。
    let jump = row("❯ 第 3 个会话😀");
    assert_eq!(sent(&mut app, (101, jump), (139, jump + 3)).unwrap(), "第 3 个会话😀\n最近会话\n第 3 个会话😀");
    // 按在正文上就不选了。
    mouse(&mut app, Act::Press, (20, 9));
    mouse(&mut app, Act::Release, (20, 9));
    assert_eq!(lit(&mut app), 0);
    // 选的都是空的：剪贴板里原来的留着。
    assert_eq!(sent(&mut app, (110, 43), (130, 42)), None);
    // 点编号；指针是手。
    let id = row(&format!("#{}", menu::short(&id_of(3))));
    mouse(&mut app, Act::Move, (110, id));
    assert!(app.term.hand());
    clipped();
    click(&mut app, (110, id));
    assert_eq!((clipped().as_deref(), app.core.id(app.view.sid)), (Some(&*id_of(3)), &*id_of(3)));
    assert_eq!(toast(&app), "已复制 36 个字符");
    // 拖着的时候滚：滚出去的也抄上。
    app.size(140, 12);
    anew(&mut app);
    clipped();
    mouse(&mut app, Act::Press, (102, 1));
    mouse(&mut app, Act::Drag, (139, 11));
    (0..20).for_each(|_| app.on_input(term::Input::Wheel(1)));
    mouse(&mut app, Act::Release, (139, 11));
    let got = clipped().unwrap();
    assert!(got.starts_with(&format!("第 3 个会话😀\n#{}\n", menu::short(&id_of(3)))) && got.ends_with("第 5 个会话😀"), "{got}");
    assert_eq!(got.lines().count(), 3 + 2 + 2 + 9, "{got}");
}

/// 随便什么先后，每一帧写完以后，屏幕上和整屏重画的一样；侧边栏里没有变的，它那边一个字都不写。
#[test]
fn every_frame_leaves_the_window_as_if_it_were_drawn_anew() {
    let given = std::env::var(own!("TEST_SEED")).ok().map(|s| s.parse::<u64>().unwrap());
    let _back = opt::Back;
    let (mut app, _fake) = after_a_turn("app-side-any");
    let mut met = [0; 5];
    for first in given.map_or(0..30, |s| s..s + 1) {
        let mut seed = first;
        let mut rnd = move |n: usize| {
            seed = seed.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
            (seed >> 33) as usize % n
        };
        let mut did = format!("种子 {first}：");
        for _ in 0..80 {
            let mut shown = anew(&mut app);
            let op = rnd(16);
            did += &format!("{op} ");
            match op {
                0 => app.view.scroll(&app.core, [-3, 3, -9][rnd(3)]),
                1 => app.on_input(term::Input::Paste(["字", "一行\n又一行😀", "word"][rnd(3)].into())),
                2 => app.input = Input::default(),
                3 => app.on_input(term::Input::Paste("/".into())),
                4 => (app.menu, app.panel) = (None, None),
                5 => app.command(["status", "help"][rnd(2)]),
                6 => app.say("提示，结尾是表情😀", rnd(2) == 0),
                7 => app.toast = None,
                8 => (app.view.usage.used, app.view.usage.input) = ([0, 900, 52_000][rnd(3)], app.view.usage.input + 1),
                9 => opt::SIDEBAR_FROM.set([0, 120, 90][rnd(3)]),
                // 鼠标在哪里都有：滚、按住、拖、松开；四次里有三次在侧边栏上。
                10..=13 => (0..1 + rnd(5)).for_each(|_| {
                    let x = if app.scr.side > 0 && rnd(4) > 0 { app.geo.w + rnd(app.scr.side as usize) as u16 } else { rnd(app.geo.w as usize) as u16 };
                    let y = rnd(app.geo.h as usize) as u16;
                    did += &format!("{x}:{y} ");
                    mouse(&mut app, [Act::Move, Act::Press, Act::Drag, Act::Drag, Act::Release][rnd(5)], (x, y));
                    if rnd(3) == 0 {
                        app.on_input(term::Input::Wheel([-1, 1][rnd(2)]));
                    }
                }),
                _ => {
                    let (w, h) = ([60, 90, 119, 120, 121, 160][rnd(6)], [12, 25, 40][rnd(3)]);
                    app.size(w, h);
                    shown = Seen::new(&app);
                }
            }
            let same = op < 8 || op == 9;
            app.dirty = true;
            app.scr.last.clear();
            app.draw();
            let mut wrote = shown.feed(&app.scr.last);
            // 画完才看鼠标底下是什么：换了的，下一帧跟上。
            if app.dirty {
                app.draw();
                wrote.extend(shown.feed(&app.scr.last));
            }
            let edge = app.geo.w as usize;
            assert!(!same || wrote.iter().all(|&(x, _)| x < edge), "没有变，还在写：{:?}，做过的：{did}\n{}", wrote.iter().find(|p| p.0 >= edge), String::from_utf8_lossy(&app.scr.last).replace('\x1b', "␛"));
            let new = anew(&mut app);
            for (y, (a, b)) in shown.cells.iter().zip(&new.cells).enumerate() {
                let odd = a.iter().zip(b).position(|(a, b)| a != b).map(|x| (x, a[x].clone(), b[x].clone()));
                assert!(a == b, "第 {y} 行不一样 {odd:?}，做过的：{did}\n{}\n---\n{}", shown.text(0).join("\n"), new.text(0).join("\n"));
            }
            met[0] += (app.scr.side > 0) as usize;
            met[1] += (app.scr.side > 0 && app.panel_at.h > 0) as usize;
            met[2] += (app.scr.side == 0) as usize;
            met[3] += app.side.as_ref().is_some_and(|s| s.top > 0) as usize;
            met[4] += app.aside() as usize;
        }
    }
    assert!(given.is_some() || met.iter().all(|&n| n > 20), "{met:?}");
}

/// 回答一个字一个字来的时候，竖线右边一个字节都不写；用量变了才写变了的几行。
#[test]
fn nothing_beside_the_line_is_written_while_an_answer_arrives() {
    let part = |s: &str| format!("data: {{\"choices\":[{{\"delta\":{{\"content\":{s:?}}}}}]}}\n\n").into_bytes();
    let fake = serve(move |_, _| {
        let mut parts = vec![b"HTTP/1.1 200 OK\r\n\r\n".to_vec()];
        parts.extend((0..40).map(|n| part(&format!("第 {n} 句，结尾是中文。{}", if n % 5 == 4 { "\n\n" } else { "" }))));
        parts.push(b"data: {\"choices\":[{\"delta\":{},\"finish_reason\":\"stop\"}],\"usage\":{\"prompt_tokens\":900,\"completion_tokens\":70}}\n\ndata: [DONE]\n\n".to_vec());
        Reply { parts, gap_ms: 5, hold: false }
    });
    let dir = fsx::test_dir("app-side-live");
    let mut core = Core::at(dir.join("data"), fake.url());
    let sid = core.new_session(&dir).unwrap();
    let mut app = App::new(core, Loop::new(), Term::none(), sid, &dir);
    app.input = Input::default(); // 不碰真的输入历史
    app.size(140, 40);
    assert!(app.scr.side == 0 && app.geo.home);
    let turning = |app: &App| app.side.as_ref().map_or(Vec::new(), |s| s.spins.clone());
    app.on_input(term::Input::Paste("说一句".into()));
    app.on_input(term::Input::Key(Key::Enter, 0));
    app.draw();
    assert_eq!(app.scr.side, 39);
    let (mut shown, mut frames, mut beside) = (Seen::new(&app), 0, Vec::new());
    shown.feed(&app.scr.last);
    while app.busy() {
        let (was, was_turning) = (app.view.usage.used, turning(&app));
        app.scr.last.clear();
        frame(&mut app, 2, "");
        // 「最近会话」里转圈的那一格不算，除它以外的都算。
        let spins = [was_turning, turning(&app)].concat();
        let right = shown.feed(&app.scr.last).iter().filter(|p| p.0 >= 101 && !(p.0 == 103 && spins.contains(&(p.1 as u16)))).count();
        frames += !app.scr.last.is_empty() as usize;
        // 头一帧里右边照例再排一次：机器忙的时候，转圈的正好走了一格，那一行就整行重写。
        if right > 0 && frames > 1 {
            beside.push((was, app.view.usage.used));
        }
    }
    // 用量变了写一次，说完了转圈换回箭头写一次；机器忙的时候两件落在同一帧里，只写一次。
    assert!(frames > 20 && matches!(beside[..], [(0, 970)] | [(0, 970), (970, 970)]), "{frames} 帧，竖线右边写过 {beside:?}");
    let now = shown.text(101);
    assert!(now.iter().any(|l| l == "│   970"), "{now:?}");
}

/// 没有「最近会话」那一段的，核心办完一件事，什么都没变就不重画。
#[test]
fn nothing_is_drawn_for_what_did_not_change() {
    let _back = opt::Back;
    let fake = serve(|_, _| Reply { parts: vec![b"HTTP/1.1 200 OK\r\n\r\n".to_vec()], gap_ms: 0, hold: true });
    for most in [8, 0] {
        opt::SIDEBAR_SESSIONS.set(most);
        let dir = fsx::test_dir("app-side-same");
        let mut core = Core::at(dir.join("data"), fake.url());
        let first = core.new_session(&dir).unwrap();
        let mut app = App::new(core, Loop::new(), Term::none(), first, &dir);
        app.input = Input::default(); // 不碰真的输入历史
        app.size(140, 44);
        for words in ["头一个，还在说😀", "/new", "第二个😀"] {
            enter(&mut app, words);
            frame(&mut app, 2, "");
        }
        for _ in 0..20 {
            frame(&mut app, 2, "");
        }
        app.dirty = false;
        app.on_core(Event { token: ev::LANDED });
        assert!(!app.dirty, "最多列 {most} 个");
    }
}

/// 正文、面板里选中了字，或者只点过一下：滚轮在侧边栏上，滚的还是侧边栏。侧边栏里选好了的，滚的时候不跟着鼠标变。
#[test]
fn the_wheel_scrolls_what_is_under_the_mouse_after_something_was_picked() {
    let _back = opt::Back;
    let mut app = among("app-side-picked", 12, 3);
    app.size(140, 12);
    frame(&mut app, 0, "");
    for (help, to) in [(false, 10), (false, 30), (true, 30)] {
        if help {
            app.command("help");
            frame(&mut app, 0, "");
        }
        let y = if help { app.panel_at.y + 2 } else { 3 };
        for (act, x) in [(Act::Press, 10), (Act::Drag, to), (Act::Release, to)] {
            mouse(&mut app, act, (x, y));
        }
        rest(&mut app, (120, 5));
        frame(&mut app, 0, "");
        let (was, place) = (app.side.as_ref().unwrap().top, app.view.place());
        app.on_input(term::Input::Wheel(1));
        frame(&mut app, 0, "");
        assert!(app.side.as_ref().unwrap().top > was && app.view.place() == place, "{help} {to}");
    }
    // 从正文按着拖过来、还没有松开的，滚的还是正文。
    app.menu = None;
    app.side.as_mut().unwrap().top = 0;
    app.unfix(false);
    frame(&mut app, 0, "");
    mouse(&mut app, Act::Press, (10, 3));
    mouse(&mut app, Act::Drag, (120, 5));
    app.on_input(term::Input::Wheel(1));
    assert_eq!(app.side.as_ref().unwrap().top, 0);
    mouse(&mut app, Act::Release, (120, 5));
    let s = anew(&mut app);
    let y = (0..12).find(|&y| beside(&s, &app, y) == "工作区").unwrap();
    for (act, x) in [(Act::Press, 102), (Act::Drag, 130), (Act::Release, 130)] {
        mouse(&mut app, act, (x, y));
    }
    let was = app.side.as_ref().unwrap().held;
    mouse(&mut app, Act::Move, (125, 9));
    app.on_input(term::Input::Wheel(1));
    assert!(was.is_some() && app.side.as_ref().unwrap().held == was);
}

/// 当前的会话在跑，转圈是强调色，别的是暗的；换一格以后也是。
#[test]
fn the_session_shown_turns_in_its_own_colour() {
    let fake = serve(|_, _| Reply { parts: vec![b"HTTP/1.1 200 OK\r\n\r\n".to_vec()], gap_ms: 0, hold: true });
    let dir = fsx::test_dir("app-side-colour");
    let mut core = Core::at(dir.join("data"), fake.url());
    let first = core.new_session(&dir).unwrap();
    let mut app = App::new(core, Loop::new(), Term::none(), first, &dir);
    app.input = Input::default(); // 不碰真的输入历史
    app.size(140, 44);
    for words in ["头一个，还在说😀", "/new", "第二个，也在说😀"] {
        enter(&mut app, words);
        frame(&mut app, 2, "");
    }
    let mut shown = anew(&mut app);
    let head = shown.cells[1][103].1.clone();
    for _ in 0..3 {
        let rows = app.side.as_ref().unwrap().spins.clone();
        assert_eq!(rows.len(), 2);
        for y in rows {
            assert_eq!(shown.cells[y as usize][103].1 == head, beside(&shown, &app, y).contains("第二个"));
        }
        let was = app.side.as_ref().unwrap().step;
        while app.beat(false).0 == was {
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        app.scr.last.clear();
        app.tick();
        app.dirty = true;
        app.draw();
        shown.feed(&app.scr.last);
    }
}

/// 删掉的当场不再列着。
#[test]
fn a_deleted_session_is_gone_from_the_next_frame() {
    let mut app = among("app-side-gone", 6, 3);
    app.core.erase(&id_of(5), &mut app.lp);
    while app.core.erasing() {
        std::thread::yield_now();
        app.erased();
    }
    app.draw();
    assert_eq!(part(&mut app, "最近会话")[1], "  第 4 个会话😀");
}

/// 滚下去以后，反色的是选中的那一行。换到另一个会话：工作区跟着换，选中的取消，点一行认的是现在写在那里的。
#[test]
fn everything_beside_belongs_to_the_session_shown() {
    let mut app = among("app-side-other", 12, 3);
    app.size(140, 12);
    rest(&mut app, (120, 5));
    app.on_input(term::Input::Wheel(1));
    frame(&mut app, 0, "");
    let (was, top) = (anew(&mut app), app.side.as_ref().unwrap().top);
    assert!(top == 3 && beside(&was, &app, 3).starts_with("/工作") && app.beside(3) == Hit::None);
    for (act, x) in [(Act::Press, 104), (Act::Drag, 110), (Act::Release, 110)] {
        mouse(&mut app, act, (x, 3));
    }
    app.unfix(false);
    let now = anew(&mut app);
    assert_eq!((0..12).filter(|&y| was.cells[y][101..139] != now.cells[y][101..139]).collect::<Vec<_>>(), [3]);
    assert!(app.aside());
    app.size(140, 44);
    frame(&mut app, 0, "");
    let hit = app.beside(3);
    app.go(&id_of(7));
    while app.next.is_some() || app.core.loading(app.view.sid) {
        frame(&mut app, 1, "");
    }
    frame(&mut app, 0, "");
    assert_eq!(part(&mut app, "工作区"), ["  /别处😀"]);
    assert!(!app.aside() && hit == Hit::None && app.beside(2) == Hit::Id);
}

/// 在后台出错停下、还没有看过的写叉，`/sessions` 和侧边栏一样；看过就没有了。上次退出时没有做完的写「已暂停」，打开就没有了。
#[test]
fn a_session_that_failed_or_was_left_unfinished_is_marked_in_the_list() {
    let fake = serve(|req, _| match crate::testkit::body_of(req) {
        said if said.contains("出错") => Reply { parts: vec![b"HTTP/1.1 400 Bad Request\r\nContent-Length: 2\r\n\r\n{}".to_vec()], gap_ms: 0, hold: false },
        said if said.contains("第三句") => Reply { parts: vec![b"HTTP/1.1 200 OK\r\n\r\n".to_vec()], gap_ms: 0, hold: true },
        _ => answer(4),
    });
    let dir = fsx::test_dir("app-failed");
    let mut core = Core::at(dir.join("data"), fake.url());
    let first = core.new_session(&dir).unwrap();
    let mut app = App::new(core, Loop::new(), Term::none(), first, &dir);
    app.input = Input::default(); // 不碰真的输入历史
    app.geo = Geo::of(130, 24);
    app.scr.reset(130, 24);
    let say = |app: &mut App, text: &str| {
        app.on_input(term::Input::Paste(text.into()));
        app.on_input(term::Input::Key(Key::Enter, 0));
        app.view.sid
    };
    let row = |app: &mut App, title: &str| {
        open_list(app);
        listed_rows(&app.menu.take().unwrap(), 80).into_iter().find(|l| l.contains(title)).unwrap()
    };
    let bad = say(&mut app, "头一个出错😀");
    say(&mut app, "/new");
    while app.core.busy(bad) {
        frame(&mut app, 2, "");
    }
    say(&mut app, "第二个，做完");
    while app.busy() {
        frame(&mut app, 2, "");
    }
    let one = row(&mut app, "头一个");
    assert!(one.starts_with("✗ 头一个出错😀") && one.ends_with("出错 · 刚才"), "{one}");
    while app.side.as_ref().unwrap().look.is_some() {
        frame(&mut app, 2, "");
    }
    frame(&mut app, 0, "");
    let all = said(&mut app);
    assert!(all.contains(&"✗ 头一个出错😀".to_string()), "{all:?}");
    let second = app.view.sid;
    app.show(bad);
    frame(&mut app, 0, "");
    app.show(second);
    frame(&mut app, 0, "");
    let all = said(&mut app);
    assert!(all.contains(&"头一个出错😀".to_string()), "{all:?}");
    let one = row(&mut app, "头一个");
    assert!(one.starts_with("头一个出错😀") && one.ends_with("在后台 · 刚才"), "{one}");
    // 说到一半退出，再起来。
    say(&mut app, "第三句，做到一半😀");
    while !app.core.busy(second) {
        frame(&mut app, 2, "");
    }
    app.core.halt(second, &mut app.lp);
    drop(app);
    disk::wait();
    let mut core = Core::at(dir.join("data"), fake.url());
    let new = core.new_session(&dir).unwrap();
    let mut app = App::new(core, Loop::new(), Term::none(), new, &dir);
    app.input = Input::default();
    app.geo = Geo::of(130, 24);
    app.scr.reset(130, 24);
    let two = row(&mut app, "第二个");
    assert!(two.starts_with("▣ 第二个，做完") && two.ends_with("已暂停 · 刚才"), "{two}");
}
