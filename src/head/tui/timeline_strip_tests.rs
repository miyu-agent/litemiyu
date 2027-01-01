//! 接在提示符下面画的：终端里最后留下的字，和中间画过多少帧、窗口有多高没有关系，一行不少、一行不多。
use super::super::super::md_tests::{SAMPLES, big_answer};
use super::*;
use crate::core::log::tests::dice;

/// 一个窗口：滚出去的在 `rows` 的前面，认 [`Screen::below`] 会写的几样。
struct Tape {
    w: usize,
    h: usize,
    rows: Vec<String>,
    y: usize,
    x: usize,
}

impl Tape {
    fn new(w: u16, h: u16) -> Tape {
        Tape { w: w as usize, h: h as usize, rows: vec![String::new()], y: 0, x: 0 }
    }

    fn feed(&mut self, bytes: &[u8]) {
        let text = String::from_utf8(bytes.to_vec()).unwrap();
        let mut it = text.chars();
        while let Some(c) = it.next() {
            match c {
                '\r' => self.x = 0,
                '\n' => {
                    self.y += 1;
                    if self.y == self.rows.len() {
                        self.rows.push(String::new());
                    }
                }
                '\x1b' => {
                    assert_eq!(it.next(), Some('['));
                    let mut n = String::new();
                    let last = it.by_ref().find(|c| c.is_ascii_alphabetic() || { n.push(*c); false }).unwrap();
                    let k = n.parse().unwrap_or(1);
                    match last {
                        'A' => {
                            let top = self.rows.len().saturating_sub(self.h);
                            assert!(self.y >= top + k, "光标往上 {k} 行出了窗口：在第 {} 行，窗口从第 {top} 行起", self.y);
                            self.y -= k;
                        }
                        'C' => {
                            self.x += k;
                            let short = self.x.saturating_sub(text::width(&self.rows[self.y]));
                            self.rows[self.y].extend(std::iter::repeat_n(' ', short));
                        }
                        'K' => {
                            let keep = text::fit(&self.rows[self.y], self.x).0;
                            self.rows[self.y].truncate(keep);
                        }
                        'J' => {
                            assert_eq!(self.x, 0);
                            self.rows.truncate(self.y);
                            self.rows.push(String::new());
                        }
                        'm' | 'h' | 'l' => {}
                        _ => panic!("不认识的 {n}{last}"),
                    }
                }
                c => {
                    // 只有从头写起的一行。
                    let row = &mut self.rows[self.y];
                    if text::width(row) > self.x {
                        let keep = text::fit(row, self.x).0;
                        row.truncate(keep);
                    }
                    row.push(c);
                    // 几个字拼成一个表情的，合起来算。
                    self.x = text::width(row);
                    assert!(self.x < self.w, "写到了最后一列：{row}");
                }
            }
        }
    }

    /// 留在终端里的字。思考用了多久每次不一样，数字不比。
    fn text(&self) -> String {
        self.rows.iter().map(|l| if l.contains("思考") { l.chars().filter(|c| !c.is_ascii_digit()).collect() } else { l.trim_end().to_string() }).collect::<Vec<String>>().join("\n")
    }
}

struct Try {
    log: Log,
    v: View,
    scr: Screen,
    tape: Tape,
    room: u16,
    y: u16,
    /// 这时画不画一帧。
    coin: Box<dyn FnMut() -> bool>,
}

impl Try {
    fn new(w: u16, h: u16, room: u16, coin: impl FnMut() -> bool + 'static) -> Try {
        let mut t = Try { log: Log(vec![USER.to_string()], true, 0), v: View::new(SessionId(0)), scr: Screen::default(), tape: Tape::new(w, h), room, y: 0, coin: Box::new(coin) };
        SAID.with_borrow_mut(|p| p.clear());
        t.log.with(|s| t.v.sync(s));
        // 说的那一句已经在日志里了：照 [`View::begin`]，从它下面一条起。
        t.v.strip = Some(Strip { first: 1, lead: true, item: 1, from: Mark::default() });
        t.scr.below(w);
        t
    }

    fn draw(&mut self) {
        let g = Geo { cw: self.tape.w as u16 - 3, ..Geo::default() };
        let Try { log, v, scr, room, y, .. } = self;
        *y = log.with(|s| {
            v.sync(s);
            v.print_src(s, scr, &g, *room, 0, &mut Line::new())
        });
        assert!(*y <= *room, "还会变的画了 {y} 行，只有 {room} 行的地方");
        scr.end(*y);
        self.tape.feed(&scr.pending());
        scr.flush(None);
    }

    /// 收完了一批更新：头每次都接着读新写下的行，画不画另说。
    fn now(&mut self) {
        let Try { log, v, .. } = self;
        log.with(|s| v.sync(s));
        if (self.coin)() {
            self.draw();
        }
    }

    fn say(&mut self, text: &str) {
        say(&mut self.v, text);
    }

    /// 说的这一段写进日志。
    fn land(&mut self, fields: &str) {
        self.log.0.push(format!(r#"{{"k":"assistant",{fields}"usage":{{"input":1,"output":1,"cache_read":0,"cache_write":0}},"model":"m","first":1,"ms":2,"at":6400}}"#));
        self.v.update(&Update::TurnMeta { model: "m", ms: 2, usage: spent(1, 1, 0), first_ms: 1 });
        SAID.with_borrow_mut(|p| p.clear());
    }

    fn leave(&mut self) -> String {
        self.scr.leave(self.y);
        self.tape.feed(&self.scr.pending());
        self.tape.text()
    }

    fn end(&mut self) -> String {
        self.log.0.push(END.to_string());
        self.log.1 = false;
        self.v.update(&Update::TurnEnd { stop: StopReason::EndTurn, error: None });
        self.draw();
        self.leave()
    }
}

/// 一轮：想、说 `one`、跑两条命令、再说 `two`。`cut` 给出下一截有多长。
fn turn(t: &mut Try, one: &str, two: &str, cut: &mut dyn FnMut() -> usize) -> String {
    let mut parts = |t: &mut Try, s: &str, f: &mut dyn FnMut(&mut Try, &str)| {
        let mut at = 0;
        while at < s.len() {
            let to = (at + cut().max(1)..).find(|&i| i >= s.len() || s.is_char_boundary(i)).unwrap().min(s.len());
            f(t, &s[at..to]);
            t.now();
            at = to;
        }
    };
    // 自动展开的，长过窗口。
    let thought = "先看看目录，\n再说。结尾是表情😀\n".repeat(if opt::EXPAND.get() > 0 { 20 } else { 1 });
    let thought = thought.trim_end();
    parts(t, thought, &mut |t, p| think(&mut t.v, p));
    parts(t, one, &mut |t, p| t.say(p));
    let args = [r#"{"description":"列目录😀","command":"ls -la\necho 完"}"#, r#"{"path":"/w/图.png"}"#];
    call(&mut t.v, "1/c1", "shell", "");
    parts(t, args[0], &mut |t, p| {
        tool_up(&mut t.v, "1/c1", ToolStatus::InProgress, None, Some(p), None);
    });
    call(&mut t.v, "1/c2", "view", args[1]);
    t.now();
    t.land(&format!(r#""reasoning":"{}","text":"{}","calls":[{{"id":"c1","name":"shell","args":"{}"}},{{"id":"c2","name":"view","args":"{}"}}],"#, esc(thought), esc(one), esc(args[0]), esc(args[1])));
    t.now();
    tool_up(&mut t.v, "1/c1", ToolStatus::InProgress, Some("列目录😀"), None, None);
    t.now();
    t.log.0.push(TOOL1.into());
    tool_up(&mut t.v, "1/c1", ToolStatus::Completed, None, None, Some("a.txt"));
    t.now();
    tool_up(&mut t.v, "1/c2", ToolStatus::InProgress, Some("查看"), None, None);
    t.now();
    t.log.0.push(TOOL2.into());
    tool_up(&mut t.v, "1/c2", ToolStatus::Failed, None, None, Some("No such file."));
    t.now();
    parts(t, two, &mut |t, p| t.say(p));
    t.land(&format!(r#""text":"{}","#, esc(two)));
    t.now();
    t.end()
}

/// 随便切成多少截、中间画多少帧、窗口多高，最后留在终端里的都和只在末了画一帧的一样；往上挪光标从不出窗口（出了的那几行改不到）。
/// 只画一帧的又和全屏里排的一样。
#[test]
fn what_stays_in_the_terminal_does_not_depend_on_the_frames_in_between() {
    let mut rnd = dice(41);
    let big = big_answer();
    let long: String = big.chars().take(9000).collect();
    let texts: Vec<&str> = SAMPLES.iter().copied().chain([&*long, "好", "第一段，中文结尾。\n\n第二段😀\n\n- 一\n- 二\n\n第三段"]).filter(|s| !s.trim().is_empty()).collect();
    let _back = opt::Back;
    for k in 0..texts.len() * 4 {
        opt::EXPAND.set(rnd(2) as u32);
        let (one, two) = (texts[k % texts.len()], texts[rnd(texts.len())]);
        let w = [100, 40, 24][rnd(3)];
        let want = turn(&mut Try::new(w, 9999, 9998, || false), one, two, &mut || 9999);
        let room = 1 + rnd(20) as u16;
        let (most, often) = ([3, 40, 600][rnd(3)], 1 + rnd(4));
        let mut coin = dice(k as u64 * 31 + 5);
        let mut t = Try::new(w, room + 1, room, move || coin(often) == 0);
        let mut die = dice(k as u64 * 77 + rnd(1000) as u64);
        let got = turn(&mut t, one, two, &mut || 1 + die(most));
        if got != want {
            let at = got.lines().zip(want.lines()).position(|(a, b)| a != b).unwrap_or(0);
            let near = |s: &str| s.lines().skip(at.saturating_sub(4)).take(12).collect::<Vec<_>>().join("\n");
            panic!("第 {k} 遍，宽 {w}、{room} 行的地方，第 {at} 行起不一样：\n{}\n---- 应当是\n{}", near(&got), near(&want));
        }
        // 回答的每一行都在，照着先后。
        let mut rows = Vec::new();
        super::super::super::md::layout(two.trim_matches('\n'), w - 3, &mut rows);
        assert_eq!(got.matches("再说。结尾是表情😀").count(), if opt::EXPAND.get() > 0 { 20 } else { 1 }, "第 {k} 遍\n{got}");
        let mut at = 0;
        for l in rows.iter().map(|l| l.text.trim_end()).filter(|l| !l.is_empty() && !two.contains("](")) {
            at += got[at..].find(l).unwrap_or_else(|| panic!("第 {k} 遍少了一行 {l:?}：\n{got}")) + l.len();
        }
    }
}

/// 没有画着的时候后台做了事：接着画的从那里起，上面不空行，画过的不再画；这时又说了一句的，那一句也画出来。都看过了的，没有要画的。
#[test]
fn what_happened_while_away_is_drawn_from_where_it_was_left() {
    let mut t = Try::new(60, 30, 29, || true);
    let was = turn(&mut t, "先说一段。", "好了😀", &mut || 5);
    t.v.begin(false);
    assert!(!t.v.unseen());
    let report = r#"{"k":"user","text":"<command-ended job=\"j1\">\n好\n</command-ended>\n","job":"j1","title":"编译😀","reason":"exited","exit":0,"ms":5,"at":9000}"#;
    let answer = |text: &str| format!(r#"{{"k":"assistant","text":"{text}","usage":{{"input":1,"output":1,"cache_read":0,"cache_write":0}},"model":"m","first":1,"ms":2,"at":9400}}"#);
    let more = |t: &mut Try, lines: &[String], said: bool| {
        t.log.0.extend_from_slice(lines);
        t.log.with(|s| t.v.sync(s));
        assert!(t.v.unseen());
        t.v.begin(said);
        (t.scr, t.y) = (Screen::default(), 0);
        t.scr.below(60);
        t.draw();
        assert!(!t.v.unseen());
        t.leave()
    };
    let now = more(&mut t, &[report.into(), answer("编译完了😀"), END.into()], false);
    let new = now.strip_prefix(&was).unwrap();
    assert!(!new.starts_with('\n') && new.contains("编译😀") && new.contains("编译完了😀") && !new.contains("先说一段"), "{new}");
    let last = more(&mut t, &[report.into(), answer("又完了一条"), END.into(), USER.into(), answer("第二句的回答"), END.into()], true);
    let new = last.strip_prefix(&now).unwrap();
    let at = ["又完了一条", "你好", "第二句的回答"].map(|s| new.find(s).unwrap_or_else(|| panic!("没有 {s}：{new}")));
    assert!(new.starts_with('\n') && at.is_sorted(), "{new}");
}

/// 后台命令的回报在提示符下面和全屏里是同一种画法，也只有一行：记号的颜色照结果，没有竖线和底色。到点交进来的那一句还是竖线的三行。
#[test]
fn a_report_is_one_line_at_the_prompt_too() {
    let sgr = |s: Sty| {
        let mut out = Vec::new();
        theme::sgr(s, &mut out);
        String::from_utf8(out).unwrap()
    };
    let shade = sgr(Sty { bg: Bg::Shade, ..theme::DIM });
    let timed = r#"{"k":"user","text":"<scheduled-task>\n看看 CI😀\n</scheduled-task>\n","woke":"w1","at":9000}"#;
    for w in [60, 34] {
        let mut t = Try::new(w, 40, 39, || true);
        turn(&mut t, "先说一段。", "好了😀", &mut || 99);
        for (end, icon, sty, said) in [
            (r#""exited","exit":0,"ms":12000"#, '●', Sty::of(Role::Good), "后台命令完成 · 编译😀 · 12s"),
            (r#""exited","exit":2,"ms":5"#, '✗', theme::ERROR, "后台命令失败 · 编译😀 · 退出"),
            (r#""stopped","ms":5"#, '●', theme::DIM, "后台命令已停止 · 编译😀"),
            ("", '┃', theme::DIM, "定时触发"),
        ] {
            t.v.begin(false);
            t.log.0.push(if end.is_empty() { timed.into() } else { format!(r#"{{"k":"user","text":"<command-ended job=\"j1\">\n原文😀\n</command-ended>\n","job":"j1","title":"编译😀","reason":{end},"at":9000}}"#) });
            t.log.0.extend([ANSWER.into(), END.into()]);
            t.log.with(|s| t.v.sync(s));
            (t.scr, t.y, t.tape) = (Screen::default(), 0, Tape::new(w, 40));
            t.scr.below(w);
            let g = Geo { cw: w - 3, ..Geo::default() };
            t.y = t.log.with(|s| t.v.print_src(s, &mut t.scr, &g, 39, 0, &mut Line::new()));
            t.scr.end(t.y);
            let raw = String::from_utf8(t.scr.pending()).unwrap();
            t.tape.feed(raw.as_bytes());
            t.scr.flush(None);
            let rows = t.tape.rows.clone();
            assert!(raw.contains(&format!("{}{icon} ", sgr(sty))) && !raw.contains(&shade) && !raw.contains("原文"), "{w} {raw:?}");
            let y = rows.iter().position(|r| r.contains(said)).unwrap_or_else(|| panic!("{w} {said} {rows:?}"));
            let bars = rows.iter().filter(|r| r.contains('┃')).count();
            assert_eq!((y, bars, rows[y].trim_start().starts_with(icon)), if end.is_empty() { (1, 3, true) } else { (0, 0, true) }, "{w} {rows:?}");
            assert!(end.is_empty() || rows[1].trim().is_empty() && rows[2].contains("好了。"), "{w} {rows:?}");
        }
    }
}

/// 断在代码块里又接着说的：前一截写出去了就不再改，后一截画在它下面，框重新画一遍，一行不少。中间画多少帧都一样。
#[test]
fn an_answer_cut_off_in_a_code_block_goes_on_below_in_a_box_of_its_own() {
    let half = |t: &mut Try, parts: &[&str]| {
        for p in parts {
            t.say(p);
            t.now();
        }
        t.land(&format!(r#""text":"{}","#, esc(&parts.concat())));
    };
    let all = |often: bool| {
        let mut t = Try::new(60, 30, 29, move || often);
        half(&mut t, &["看代码：\n\n```rust\nlet a = 1;\n", "let b", " = 2;\n"]);
        t.v.update(&Update::Retry { attempt: 1, limit: 8, wait_ms: 1000, message: "断了" });
        t.now();
        t.log.0.push(r#"{"k":"user","text":"<reply-cut>接着说</reply-cut>","cut":true,"at":6500}"#.into());
        t.now();
        half(&mut t, &["let c", " = 3;\n", "```\n", "框外面的话，结尾是表情😀"]);
        t.now();
        t.end()
    };
    let text = all(true);
    assert_eq!(text, all(false));
    let mut at = 0;
    for l in ["看代码：", "╭─ code rust", "let a = 1;", "let b = 2;", "──────", "╭─ code ──", "let c = 3;", "──────", "框外面的话，结尾是表情😀"] {
        at += text[at..].find(l).unwrap_or_else(|| panic!("少了 {l:?}，或者先后不对：\n{text}")) + l.len();
    }
    assert_eq!(text.matches("╭─ code").count(), 2, "{text}");
}

/// 印在 shell 里的点不了，也没有悬浮：链接和图片后面都写地址，标题就是地址的不重复写。窗口里的不写，见 `md_tests`。
#[test]
fn addresses_are_written_out_in_the_shell() {
    let mut t = Try::new(80, 24, 20, || true);
    t.say("看![猫😀](a.png)和![](b/c.png)，[标题](https://a.example/x)，[https://b.example](https://b.example)。");
    t.draw();
    t.land(r#""text":"看![猫😀](a.png)和![](b/c.png)，[标题](https://a.example/x)，[https://b.example](https://b.example)。","#);
    let all = t.end().replace('\n', "");
    for want in ["看[图片: 猫😀] <a.png>和[图片: c.png] <b/c.png>，", "标题 <https://a.example/x>，", "https://b.example。"] {
        assert!(all.replace(' ', "").contains(&want.replace(' ', "")), "{want}：{all}");
    }
}
