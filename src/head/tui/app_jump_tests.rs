//! `/jump`：人说过的每一句都列得出来、跳得到，撤回的和不是人说的不列；很长的一句一块一块读，不整句拿在手里；等的时候打了字就不弹列表。
use super::super::jump::{Got, MOST, list};
use super::super::super::peek::HEAD;
use super::*;

/// 一轮：说的话，`n` 段回答。`{:?}` 写出来的和 JSON 一样。
pub(super) fn turn(said: &str, n: usize) -> [String; 3] {
    let answer = "回答的一段，结尾是中文😀\n\n".repeat(n);
    [
        format!(r#"{{"k":"user","context":"<env cwd=\"/工作\"/>\n","text":{said:?},"at":1766233800000}}"#),
        format!(r#"{{"k":"assistant","text":{answer:?},"model":"m","at":1766233801000}}"#),
        r#"{"k":"end","reason":"completed","at":1766233802000}"#.into(),
    ]
}

/// 打开着日志是这几行的会话，窗口 60 列、20 行。
pub(super) fn opened(name: &str, lines: &[String]) -> App {
    let dir = fsx::test_dir(name);
    let at = dir.join("data/sessions").join(id_of(0));
    std::fs::create_dir_all(&at).unwrap();
    std::fs::write(at.join("log.jsonl"), lines.join("\n") + "\n").unwrap();
    std::fs::write(at.join("meta.json"), "{\"preview\":\"😀\",\"updated\":1766233802000}\n").unwrap();
    let (mut core, mut lp) = (Core::at(dir.join("data"), String::new()), Loop::new());
    let sid = core.load_session(&id_of(0), &mut lp).unwrap();
    let mut app = App::new(core, lp, Term::none(), sid, &dir);
    app.input = Input::default(); // 不碰真的输入历史
    app.geo = Geo::of(60, 20);
    app.scr.reset(60, 20);
    // 第一帧和 `run` 里一样，换上了才画。大的这时还没读完，正文是空的，也不当成没说过话。
    app.show(sid);
    app.draw_frame();
    assert!(!app.geo.home);
    while app.core.loading(sid) {
        frame(&mut app, 1, "");
    }
    frame(&mut app, 0, "");
    app
}

fn run(app: &mut App, command: &str) {
    app.on_input(term::Input::Paste(command.into()));
    app.on_input(term::Input::Key(Key::Enter, 0));
}

/// 打 `/jump`，等另一个线程读完。
fn open(app: &mut App) {
    disk::wait();
    run(app, "/jump");
    app.list_read();
}

/// 列表画出来的几行，边框、多余的空格、空着的几行不要。
fn rows(app: &mut App) -> Vec<String> {
    let high = app.listed(20);
    let (m, mut line) = (app.menu.as_ref().unwrap(), Line::new());
    let mut row = |r| {
        m.draw(&app.geo, r, high, &mut line);
        line.text.trim_matches([' ', '─', '╭', '╮', '╰', '╯', '│', '├', '┤']).split_whitespace().collect::<Vec<_>>().join(" ")
    };
    (0..high).map(&mut row).filter(|r| !r.is_empty()).collect()
}

/// 这个线程自己列一遍（测试里排着没写的只有自己看得见），交回新的在前的几句、有没有列全、读了多少字节。
fn listed(app: &mut App) -> (Vec<String>, bool, u64) {
    let all = app.view.said(&app.core);
    let log = app.core.log(app.view.sid);
    let read = || crate::testkit::peek::eaten().0;
    let (out, rev, from) = (log.out(), log.rev(), read());
    let got = list(out, &all, rev);
    let n = read() - from;
    assert!(got.all.lines().all(|l| l.split('\t').nth(3).is_some_and(|at| !at.is_empty())), "有一句没有写什么时候说的");
    // 头一行，和后面几行里搜得到的。
    let said = |l: &str| [l.split('\t').nth(1).unwrap(), l.split('\t').nth(5).unwrap()].join(" ").trim_end().to_owned();
    (got.all.lines().map(said).collect(), got.cut, n)
}

/// 三十一句，长短、行数各不相同，夹着定时触发、别的会话发来的、压缩和撤回了的；只有最后一句连同它的回答不满一屏。
pub(super) fn talk() -> (Vec<String>, Vec<String>) {
    let (mut lines, mut said) = (Vec::new(), Vec::new());
    for i in 0..31 {
        let one = format!("第 {i} 句😀");
        let text = [one.clone(), format!("\n  \n{one}{}", "很长".repeat(200)), format!("{one}\n还有\n几行"), format!("{one}\t\\\"{{}}")][i % 4].clone();
        lines.extend(turn(&text, if i == 30 { 1 } else { i * 7 % 23 + 1 }));
        said.push(one);
        if i % 5 == 3 {
            lines.push(r#"{"k":"user","text":"<scheduled-task id=\"t1\">\n看看\n</scheduled-task>\n","woke":"t1","at":1766233803000}"#.into());
            lines.extend(turn("", 2)[1..].to_vec());
        }
        if i % 5 == 1 {
            let from = id_of(7);
            lines.push(format!(r#"{{"k":"user","text":"<session-message from=\"{0}\">\n接口改好了😀\n</session-message>\n","from":"{from}","title":"别的会话","hops":1,"at":1766233803000}}"#, &from[..8]));
            lines.extend(turn("", 2)[1..].to_vec());
        }
        if i == 12 {
            let n = lines.len();
            lines.push(format!(r#"{{"k":"compact","upto":{n},"trigger":"manual","summary":"说过的","before":9000,"after":300,"at":1766233804000}}"#));
        }
        if i == 20 {
            let n = lines.len();
            lines.extend(turn("撤回了的一句", 3));
            lines.push(format!(r#"{{"k":"withdraw","skip":[[{n},{}]]}}"#, n + 3));
        }
    }
    (lines, said)
}

/// 每一句都从列表里跳过去一次：它到正文的顶上；只有离末尾不满一屏的停在底部，这时它也在屏幕上。清过屏的，前面的也跳得到。
#[test]
fn every_message_can_be_jumped_to() {
    let _back = opt::Back;
    let (lines, said) = talk();
    let mut app = opened("jump-all", &lines);
    let mut low = 0;
    for (k, want) in said.iter().rev().enumerate() {
        if k == 25 {
            app.on_input(term::Input::Key(Key::Char('l'), CTRL));
            frame(&mut app, 0, "清屏");
        }
        open(&mut app);
        (0..k).for_each(|_| press(&mut app, '↑'));
        let all = rows(&mut app);
        assert_eq!(all[0], "跳转 31 条");
        assert!(all.iter().any(|r| r.starts_with('❯') && r.contains(&format!("天前 {want}"))), "{want}：{all:?}");
        // 下面写着它的全文，从头一行起。
        assert!(all[all.iter().position(|r| r.contains('❯')).unwrap() + 1..].iter().any(|r| r.starts_with(want)), "{want}：{all:?}");
        // 带着修饰键的一样，列表底下有退回来的话也不会发出去。
        app.on_input(term::Input::Key(Key::Enter, [0, CTRL][k % 2]));
        assert!(app.menu.is_none() && app.input.is_empty() && told(&app).is_empty());
        frame(&mut app, 0, "跳转");
        let body = app.view.rows(&app.core, 60, app.body_h);
        let at = body.iter().position(|r| r.starts_with('┃') && r.contains(want.as_str())).unwrap_or_else(|| panic!("{want} 不在屏幕上：{body:?}"));
        // 方框上面的一行、开头的空行也是这一句的。
        assert!(body[..at].iter().all(|r| r == "┃") || app.view.following(), "{want} 不在顶上：{body:?}");
        low += app.view.following() as usize;
    }
    assert_eq!(low, 1, "只有最后一句离末尾不满一屏");
}

/// 列表里写的：新的贴着输入框，多行的写头一行，左边是什么时候说的，下面是选中的那一句的全文；能搜索，方向键方式打开就能搜索；`Esc` 关掉，
/// 正文不动。
#[test]
fn the_list_can_be_searched_and_closed() {
    let _back = opt::Back;
    let (lines, _) = talk();
    let mut app = opened("jump-list", &lines);
    let was = app.view.rows(&app.core, 60, app.body_h);
    open(&mut app);
    let all = rows(&mut app);
    let ago = all[8].split(" 第").next().unwrap();
    assert!(ago.starts_with("❯ ") && ago.ends_with("天前"), "{all:?}");
    assert_eq!(all[8..], [&*format!("{ago} 第 30 句😀 · +2 行"), "第 30 句😀", "还有", "几行", "筛选你发过的消息…", "/ 搜索 · j/k 选择 · Enter 跳转 · Esc 关闭"]);
    for c in ['/', '2', '6', ' ', '几', '行'] {
        press(&mut app, c);
    }
    let all = rows(&mut app);
    assert!(all[0] == "跳转 1 条" && all[1].ends_with(" 第 26 句😀 · +2 行") && all[5] == "26 几行▏", "{all:?}");
    for c in ['\x1b', '\x1b'] {
        press(&mut app, c);
    }
    assert!(app.menu.is_none());
    frame(&mut app, 0, "关掉");
    assert_eq!(app.view.rows(&app.core, 60, app.body_h), was);
    opt::MODE.set(0);
    open(&mut app);
    "撤回".chars().for_each(|c| press(&mut app, c));
    assert_eq!(rows(&mut app)[1], "无匹配项", "撤回了的列出来了");
    // 一句都没有说过。
    let mut none = opened("jump-none", &[r#"{"k":"user","text":"到点了","woke":"t1","at":1}"#.into(), turn("", 1)[1].clone(), turn("", 1)[2].clone()]);
    open(&mut none);
    assert_eq!((none.menu.is_none(), told(&none)), (true, "这个会话里还没有你发过的消息"));
}

/// 自己运行的命令也列，前面写着 `! `，按它搜得到、跳得过去；正文里也这么写。
#[test]
fn a_command_of_ones_own_is_listed_with_its_mark() {
    let _back = opt::Back;
    let mut lines = Vec::new();
    for i in 0..12 {
        lines.extend(turn(&format!("第 {i} 句😀"), 3));
        if i == 5 {
            lines.push(r#"{"k":"user","text":"<user-shell reason=\"exited\">\n$ ls 目录\necho 完了😀\n甲\nExit status 2.\n</user-shell>\n","shell":"ls 目录\necho 完了😀","exit":2,"ms":1200,"output":"甲\n","at":1766233800000}"#.into());
            lines.extend(turn("", 2)[1..].to_vec());
        }
    }
    let mut app = opened("jump-bang", &lines);
    open(&mut app);
    "/目录".chars().for_each(|c| press(&mut app, c));
    let all = rows(&mut app);
    assert!(all[0] == "跳转 1 条" && all[1].ends_with("天前 ! ls 目录 · +1 行"), "{all:?}");
    assert_eq!(all[2..4], ["! ls 目录", "echo 完了😀"]);
    ['\r', '\r'].iter().for_each(|&c| press(&mut app, c));
    frame(&mut app, 0, "");
    let body = app.view.rows(&app.core, 60, app.body_h);
    let at = body.iter().position(|r| r.starts_with("┃ ! ls 目录")).unwrap();
    assert_eq!((at, &body[at..at + 4]), (1, &["┃ ! ls 目录", "┃   echo 完了😀", "┃ 甲", "┃ 退出码 2 · 1.2s"].map(String::from)[..]));
}

/// 鼠标停在列表的一条上就选中它，点一下和按 Enter 一样，搜索的时候也是；滚轮滚的是列表，正文不动；离开列表的滚正文。
#[test]
fn the_mouse_works_on_the_list() {
    let _back = opt::Back;
    let mut app = opened("jump-mouse", &(0..31).flat_map(|i| turn(&format!("第 {i} 句😀"), 9)).collect::<Vec<_>>());
    open(&mut app);
    frame(&mut app, 0, "");
    // 写着这一句的一行在屏幕的哪里；预览在列表下面。
    let at = |app: &App, said: &str| {
        let (m, mut line) = (app.menu.as_ref().unwrap(), Line::new());
        let high = m.height(20);
        let row = (0..high).find(|&r| (m.draw(&app.geo, r, high, &mut line), line.text.contains(&[said, "😀"].concat())).1);
        (30, app.input_y - high + row.unwrap())
    };
    let picked = |app: &App| app.menu.as_ref().map(|m| m.label(m.sel).to_owned()).unwrap_or_default();
    let body = app.view.rows(&app.core, 60, app.body_h);
    let to = at(&app, "第 29 句");
    rest(&mut app, to);
    frame(&mut app, 0, "");
    assert_eq!((picked(&app), at(&app, "第 29 句")), ("第 29 句😀".into(), to));
    (0..2).for_each(|_| app.on_input(term::Input::Wheel(-1)));
    frame(&mut app, 0, "");
    assert_eq!((picked(&app), at(&app, "第 27 句"), app.view.rows(&app.core, 60, app.body_h)), ("第 27 句😀".into(), to, body));
    click(&mut app, to);
    frame(&mut app, 0, "");
    let body = app.view.rows(&app.core, 60, app.body_h);
    assert!(app.menu.is_none() && body[1].starts_with("┃ 第 27 句"), "{body:?}");
    open(&mut app);
    app.hand().calm = 0;
    "/12".chars().for_each(|c| press(&mut app, c));
    frame(&mut app, 0, "");
    let to = at(&app, "第 12 句");
    // 点搜索那一行、预览，什么都不做。
    for up in [2, 6] {
        let there = (30, app.input_y - up);
        click(&mut app, there);
    }
    assert!(app.menu.is_some());
    click(&mut app, to);
    frame(&mut app, 0, "");
    let body = app.view.rows(&app.core, 60, app.body_h);
    assert!(app.menu.is_none() && body[1].starts_with("┃ 第 12 句"), "{body:?}");
    // 没有开着列表的，滚轮滚正文。
    app.on_input(term::Input::Wheel(-1));
    frame(&mut app, 0, "");
    assert_ne!(app.view.rows(&app.core, 60, app.body_h), body);
}

/// 贴的文件写成它的块，几个挨着的各是各的；旧版给长的字记的标签不用。
#[test]
fn a_pasted_file_is_listed_by_its_name() {
    let line = r#"{"k":"user","text":"/甲/a.md/乙/b😀看长\n字","pasted":[{"from":0,"to":9,"label":"[a.md]"},{"from":9,"to":19,"label":"[b😀/]"},{"from":22,"to":29,"label":"[已粘贴 % 行]"}],"at":1766233800000}"#;
    let (got, ..) = listed(&mut opened("jump-files", &[line.into(), r#"{"k":"end","reason":"end_turn","at":1766233801000}"#.into()]));
    assert!(got[0].contains("[a.md][b😀/]看[已粘贴 2 行]"), "{got:?}");
}

/// 贴的长的字写成块上的字，不管多长；图片也写它的名字；预览里也是。行数照看得见的数。
#[test]
fn what_was_pasted_is_written_as_its_label() {
    let _back = opt::Back;
    let pasted = "报错的一行😀\n".repeat(400);
    let (from, n) = ("看\n这里".len(), pasted.len());
    let lines = [
        vec![format!(r#"{{"k":"user","text":{:?},"pasted":[{{"from":{from},"to":{}}},{{"from":{},"to":{}}}],"at":1766233800000}}"#, format!("看\n这里{pasted}再看\n{pasted}\n\n"), from + n, from + n + 7, from + n + 7 + n)],
        turn("", 1)[1..].to_vec(),
    ];
    let mut app = opened("jump-pasted", &lines.concat());
    // 贴的从哪到哪在末尾就看得到，一句只读一遍。
    let (_, _, n) = listed(&mut app);
    assert!((n as usize) < 2 * pasted.len() + 12_000, "读了 {n} 个字节");
    open(&mut app);
    let all = rows(&mut app);
    assert!(all[1].ends_with("天前 看 · +2 行"), "{all:?}");
    assert_eq!(all[2..5], ["看", "这里[已粘贴 400 行]再看", "[已粘贴 400 行]"]);
    // 后面几行里的也搜得到。
    ['/', '再'].iter().for_each(|&c| press(&mut app, c));
    assert_eq!(rows(&mut app)[0], "跳转 1 条");
    // 贴了几百段的，位置在最后一块里写不下；话里写着 `"pasted":[` 的，不当成位置。
    let one = "贴的\n第二行";
    let (mut text, mut cuts) = (r#"看 ,"pasted":[{"from":0,"to":9}] "#.to_owned(), Vec::new());
    for _ in 0..300 {
        cuts.push(format!(r#"{{"from":{},"to":{}}}"#, text.len(), text.len() + one.len()));
        text += &[one, "，"].concat();
    }
    let user = |cuts: &str| format!(r#"{{"k":"user","text":{text:?},"pasted":[{cuts}],"at":1766233800000}}"#);
    let lines = [vec![user(&cuts.join(","))], turn("", 1)[1..].to_vec(), vec![user(&cuts[0])], turn("", 1)[1..].to_vec()];
    let (got, ..) = listed(&mut opened("jump-pasted-many", &lines.concat()));
    let head = r#"看 ,"pasted":[{"from":0,"to":9}] [已粘贴 2 行]，"#;
    assert!(got[1].starts_with(&[head, "[已粘贴 2 行]，"].concat()), "{}", got[1]);
    assert!(got[0].starts_with(&[head, "贴的 第二行，"].concat()), "{}", got[0]);
}

/// 一句不管多长，只列、只搜开头的 1 KB；说的话从一块的哪里开始都一样。还没写进文件的也列得出来。
#[test]
fn only_the_head_of_a_long_message_is_listed() {
    let mut app = opened("jump-long", &turn(&"很长的一句，结尾是中文😀".repeat(30000), 1));
    let (got, cut, n) = listed(&mut app);
    assert!((HEAD - 3..=HEAD).contains(&got[0].len()) && !cut, "{} 个字节", got[0].len());
    assert!((n as usize) < 37 * 30000 + 12_000, "读了 {n} 个字节");
    assert!("很长的一句，结尾是中文😀".repeat(40).starts_with(&got[0]));
    // 预览写着后面还有多少行。
    open(&mut app);
    let all = rows(&mut app);
    assert!(all.iter().any(|r| r.starts_with("⋮ 还有 ")), "{all:?}");
    // 前面的环境信息有多长，说的话就从这一块的哪里开始：正好跨过两块的都试。
    let text = "跨过两块的\"😀\"\n一句，后面还有很多很多字".repeat(21);
    let lines: Vec<String> = (3900..4110).flat_map(|n| [format!(r#"{{"k":"user","context":"{}","text":{text:?},"at":1766233800000}}"#, "c".repeat(n)), turn("", 1)[1].clone(), turn("", 1)[2].clone()]).collect();
    let mut app = opened("jump-edges", &lines);
    let (got, ..) = listed(&mut app);
    let want: String = text[..text.floor_char_boundary(HEAD)].chars().map(|c| if c == '\n' { ' ' } else { c }).collect();
    assert!(text.len() > HEAD);
    assert_eq!(got.len(), 210);
    got.iter().enumerate().for_each(|(i, g)| assert_eq!(*g, want, "倒数第 {i} 句"));
    let (mut app, _fake) = after_a_turn("jump-queued");
    let stuck = disk::tests::stall();
    run(&mut app, "刚说的，还没写进文件😀");
    assert_eq!(listed(&mut app).0, ["刚说的，还没写进文件😀", "说一句"]);
    drop(stuck);
}

/// 说过几千句的，只列最近的，标题里写明。
#[test]
fn only_the_latest_of_thousands_are_listed() {
    let _back = opt::Back;
    let lines: Vec<String> = (0..3000).flat_map(|i| turn(&format!("第 {i} 句{}", "长".repeat(100)), 1)).collect();
    let mut app = opened("jump-many", &lines);
    let (got, cut, _) = listed(&mut app);
    let size: usize = got.iter().map(String::len).sum();
    assert!(cut && got.len() < 1200 && size <= MOST && got[0].starts_with("第 2999 句"), "{} 句，{size} 个字节", got.len());
    assert!(got.iter().enumerate().all(|(i, g)| g.starts_with(&format!("第 {} 句", 2999 - i))));
    open(&mut app);
    assert_eq!(rows(&mut app)[0], format!("跳转 {} 条 · 仅列出最近的消息", got.len()));
}

/// 选中的那一句还不在内存里：预览先空着，隔一会儿自己再读，不用等人再按一个键。
#[test]
fn a_preview_still_on_disk_is_read_again() {
    let mut app = opened("jump-cold", &turn("头一行\n第二行😀", 1));
    open(&mut app);
    fn peek(app: &mut App) -> &mut super::super::super::peek::Peek {
        app.menu.as_mut().unwrap().peek.as_mut().unwrap()
    }
    let from = peek(&mut app).from.take();
    app.draw_frame();
    assert!(peek(&mut app).cold() && app.lp.armed(T_PANEL));
    peek(&mut app).from = from;
    app.draw_frame();
    assert!(!app.lp.armed(T_PANEL));
    assert!(rows(&mut app).contains(&"第二行😀".to_owned()));
}

/// 等着读的时候用鼠标开了别的列表、面板，换了会话，就不等了，提示也收起来；一直没读到的，提示一直在。打了字的见 `input_order_tests.rs`。
#[test]
fn opening_something_else_while_it_is_read_calls_it_off() {
    let mut app = opened("jump-wait", &turn("一句", 1));
    let sid = app.view.sid;
    for how in 0..4 {
        let got = std::sync::Arc::new(std::sync::Mutex::new(None));
        app.jumping = Some((Kind::Jump, sid, got.clone(), 0));
        app.say(tx::LOADING_SAID.get(), false);
        app.landed(&[], 0, 0);
        assert!(app.jumping.is_some() && app.waiting() == Some("正在加载消息列表") && told(&app) == "正在加载消息列表");
        // 这一批的五个键：刚按下的算新的，只有以前的两个是等的时候按下的；键盘没有来新的，是留着的到点了才交出来，都算。
        assert_eq!([T_KEYS, T_ESC].map(|token| app.landed(&[Event { token }], 2, 5).2), [2, 5]);
        match how {
            0 => app.panel = Some(Panel::of(sid)),
            1 => app.menu = Some(Menu::new(Kind::Efforts, "low\t低\t\t\t\n".into(), tx::NO_MATCH)),
            2 => app.jumping.as_mut().unwrap().1 = SessionId(9),
            _ => {}
        }
        // 读到了和还没读到，都一样。
        *got.lock().unwrap() = [0, 3].contains(&how).then(|| Got { all: "0 0\t一句\t0 1\t刚才\t\t\n".into(), ..Got::default() });
        app.landed(&[], 0, 0);
        let kind = app.menu.as_ref().map(|m| m.kind as u8);
        assert!(app.jumping.is_none() && kind == [None, Some(Kind::Efforts as u8), None, Some(Kind::Jump as u8)][how] && !told(&app).contains("消息列表"), "{how}");
        (app.menu, app.panel) = (None, None);
    }
}

/// 列着的时候日志变了：撤掉几句的，前面的照样跳得到，撤掉的那句说一声；整份重建过的，一句都不跳错。
#[test]
fn a_list_from_before_the_log_changed_goes_nowhere_wrong() {
    let lines: Vec<String> = (0..6).flat_map(|i| turn(&format!("第 {i} 句"), 12)).collect();
    let mut app = opened("jump-stale", &lines);
    let rev = app.core.log(app.view.sid).rev();
    run(&mut app, "/undo");
    app.input.clear();
    disk::wait();
    // 还没画这一帧，撤掉的已经不列了。
    assert_eq!(listed(&mut app).0.len(), 5);
    for (key, said) in [(format!("15 {rev}"), "没有可跳转的消息"), (format!("3 {rev}"), ""), ("3 99".into(), "没有可跳转的消息"), (format!("4 {rev}"), "没有可跳转的消息")] {
        app.toast = None;
        app.jump_to(&key);
        assert_eq!(told(&app), said, "{key}");
    }
    frame(&mut app, 0, "");
    let body = app.view.rows(&app.core, 60, app.body_h);
    assert!(body[0] == "┃" && body[1].starts_with("┃ 第 1 句"), "{body:?}");
}

/// 用 `/loop` 开循环的那一句列的是敲的那一行，不是交给 AI 的那一块，也跳得过去；它到点的一次次不列。要做的事很长的、旧版把 `typed`
/// 写在后面的，都一样。
#[test]
fn the_line_that_started_a_loop_is_listed_as_it_was_typed() {
    let round = |prompt: &str, more: &str| {
        let block = format!("<scheduled-task id=\"t1\">\n{prompt}\n</scheduled-task>\n");
        [vec![format!(r#"{{"k":"user","text":{block:?}{more},"at":1766233800000}}"#)], turn("", 9)[1..].to_vec()].concat()
    };
    let long = "很长的😀".repeat(1000);
    let lines = [
        turn("第一句", 9).to_vec(),
        round("看看😀", r#","typed":"/loop 5m 看看😀","woke":"t1","pace":"fixed""#),
        round("看看😀", r#","woke":"t1","pace":"fixed""#),
        round(&long, &format!(r#","typed":"/loop {long}","woke":"t1","pace":"dynamic""#)),
        round("看看", r#","woke":"t1","pace":"fixed","shown":"看看","typed":"/loop 1h 看看，结尾是中文""#),
        turn("最后一句", 9).to_vec(),
    ];
    let mut app = opened("jump-loop", &lines.concat());
    let (got, cut, _) = listed(&mut app);
    assert!(got[2].starts_with("/loop 很长的😀很长的") && !cut, "{}", got[2]);
    assert_eq!([&got[..2], &got[3..]].concat(), ["最后一句", "/loop 1h 看看，结尾是中文", "/loop 5m 看看😀", "第一句"]);
    open(&mut app);
    (0..3).for_each(|_| press(&mut app, '↑'));
    app.on_input(term::Input::Key(Key::Enter, 0));
    frame(&mut app, 0, "跳转");
    let body = app.view.rows(&app.core, 60, app.body_h);
    assert!(body.iter().take(3).any(|r| r.contains("/loop 5m 看看😀")), "{body:?}");
}

/// 花掉的只算一次，画面的合计、重开以后的、照日志一笔一笔加的（`session_usage` 用的）都是一个数：撤掉的回答和撤掉的报告都还在账里，币种各记各的；
/// 没有报用量的、旧版写的没有 `spent` 的报告不加；报告的正文里写着一样的几个字也不当真。
#[test]
fn what_was_paid_is_the_same_wherever_it_is_added() {
    let used = |n: u32, unit: &str| format!(r#""usage":{{"input":{n},"output":1,"cache_read":2,"cache_write":3,"cost":{n}0000000000{unit}}}"#);
    let report = |k: u32, spent: &str| format!(r#"{{"k":"user","text":"<subagent-report>\n\"spent\":[{{\"usage\":{{\"input\":9000000}}}}]，{}😀\n</subagent-report>\n","job":"{k}","report":"done","agent":true{spent},"at":1766233803000}}"#, "很长".repeat(k as usize * 2000));
    let share = |n: u32| format!(r#","spent":[{{"model":"p/a",{}}},{{"model":"p/b",{}}}]"#, used(n, ""), used(n * 10, r#","currency":"CNY""#));
    let answer = |n: u32| format!(r#"{{"k":"assistant","text":"答😀",{},"model":"p/m","at":1766233802000}}"#, used(n, r#","currency":"EUR""#));
    let end = r#"{"k":"end","reason":"completed","at":1766233804000}"#.to_owned();
    let ask = |text: &str| format!(r#"{{"k":"user","text":"{text}","at":1766233801000}}"#);
    let mut lines = vec![ask("甲"), answer(1), report(1, &share(100)), answer(2), end.clone(), ask("撤掉的"), answer(4), report(0, &share(300)), answer(8), end.clone()];
    lines.push(r#"{"k":"withdraw","skip":[[5,10]]}"#.into());
    lines.extend([report(0, ""), r#"{"k":"assistant","text":"断了，结尾是中文","at":1766233802000}"#.into(), end.clone()]);
    lines.push(format!(r#"{{"k":"compact","upto":4,"trigger":"manual","summary":"摘要",{},"before":90,"after":7,"at":1766233804000}}"#, used(16, "")));
    let app = opened("paid-same", &lines);
    let (mut all, mut told) = (log::Usage::default(), core::mem::take(&mut View::new(app.view.sid).cost));
    app.core.log(app.view.sid).bills(0, &mut [0; 4096], &mut |_, row, _| {
        let u = row.usage();
        (all.input, all.output, all.cache_read) = (all.input + u.input, all.output + u.output, all.cache_read + u.cache_read);
        told.add(&u.cost);
    });
    let said = |cost: &crate::head::cost::Spent| {
        let mut out = String::new();
        cost.put("", &mut out);
        out
    };
    let want = (1 + 2 + 4 + 8 + 16 + 1100 + 3300, 9, 18, "$4.16 + ¥40.00 + €0.15".to_owned());
    assert_eq!((all.input, all.output, all.cache_read, said(&told)), want);
    assert_eq!((app.view.usage.input, app.view.usage.output, app.view.usage.cache, said(&app.view.cost)), want);
}
