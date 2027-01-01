//! 回答、命令的输出怎么到的，屏上的字都一样：一次到齐、一个字一个字、随便断开、断了再叫它接着说、这时候才打开。
//! `MI_AGENT_TEST_SEED` 换一个种子就是另外一批。
use super::*;

const NOTE: &str = r#"{"k":"user","text":"<reply-cut>接着说</reply-cut>","cut":true,"at":6500}"#;
const LIMIT: &str = r#"{"k":"user","text":"<output-limit>拆小了再来</output-limit>","cut":true,"at":6500}"#;
const EMPTY: &str = r#"{"k":"user","text":"<reply-empty>上一条是空的</reply-empty>","cut":true,"at":6500}"#;

/// 随便拼的一篇：话、代码块、表格、列表、引用、标题，有的块很长。
fn paper(rnd: &mut dyn FnMut(usize) -> usize) -> String {
    const WORDS: [&str; 16] = ["中文的话，", "word ", "**粗 的** ", "`代 码`", "[这里](http://a.b/c) ", "![图 **粗**😀](a.png) ", "![](b/c.png)", "😀", "https://b.example/x ", "*斜* ", "\\* ", "很长的一截没有空格的话", "x ", "1.", "-", "# "];
    let some = |rnd: &mut dyn FnMut(usize) -> usize, n: usize| (0..rnd(n) + 1).map(|_| WORDS[rnd(WORDS.len())]).collect::<String>();
    let mut out = String::new();
    for _ in 0..rnd(6) + 2 {
        let many = if rnd(12) == 0 { 150 } else { 9 };
        let (head, rest) = [("", ""), ("", ""), ("", ""), ("- ", "  "), ("> ", "> "), ("1. ", "   ")][rnd(6)];
        match rnd(7) {
            0 | 1 => (0..rnd(3) + 1).for_each(|_| out += &format!("{}\n", some(rnd, 30))),
            2 | 3 => {
                let mark = ["```", "~~~~"][rnd(2)];
                out += &format!("{head}{mark}{}\n", ["rust", "", " 长的语言名字 x", "py", "C", "sh", "diff"][rnd(7)]);
                for _ in 0..rnd(many) {
                    // 后几样的颜色接着上一行：没有收尾的注释、字符串。
                    let l = ["let a = 1; // 结尾是中文", "", "\t缩进😀", "    - 不是列表", "```x", "| 不是 | 表 |", "很长的一行代码，", "/* 注释😀", "*/ fn f(\"串\")", "x = \"\"\"文档", "\"\"\" ''' 1"][rnd(11)];
                    out += &format!("{rest}{}\n", l.repeat(rnd(3) + 1));
                }
                if rnd(5) > 0 {
                    out += &format!("{rest}{mark}\n");
                }
            }
            4 | 5 => {
                let n = rnd(3) + 1;
                let row = |rnd: &mut dyn FnMut(usize) -> usize, m: usize| {
                    let cells: Vec<String> = (0..n).map(|_| some(rnd, m)).collect();
                    let edge = [("| ", " |"), ("  | ", " |"), ("| ", ""), ("", " |")][rnd(4)];
                    format!("{}{}{}\n", edge.0, cells.join(" | "), edge.1)
                };
                out += &format!("| {} |\n|{}\n", vec!["表头😀"; n].join(" | "), "---|".repeat(n));
                for _ in 0..rnd(many) {
                    let wide = [2, 2, 12][rnd(3)];
                    out += &row(rnd, wide);
                }
            }
            _ => (0..rnd(many) + 1).for_each(|k| out += &[format!("- {}\n", some(rnd, 9)), format!("{}. {}\n", k + 1, some(rnd, 9)), format!("## {}\n", some(rnd, 3)), "---\n".into()][rnd(4)]),
        }
        out += ["\n", "\n", "\n\n", ""][rnd(4)];
    }
    out + "最后一段，结尾是表情😀"
}

/// 正在收的这一截到现在是 `said`，刚来的是它末尾的 `new`。
fn hear(v: &mut View, said: &str, new: &str) {
    SAID.set(esc(said));
    v.update(&Update::AgentMessageChunk { text: new });
    v.live.note(SAID.with_borrow(|p| p.len()) as u32);
}

/// 停在回答第 `top` 行的一帧，和跟着底的一帧。
fn two(v: &mut View, log: &Log, said: &str, w: u16, top: u16) -> [Vec<u8>; 2] {
    SAID.set(esc(said));
    frame(v, log, w, 30);
    v.top = Some((1, top));
    let high = frame(v, log, w, 30);
    v.bottom();
    [high, frame(v, log, w, 30)]
}

/// 回答的每一行。
fn laid(v: &mut View, log: &Log, w: u16) -> Vec<Line> {
    frame(v, log, w, 30);
    let i = log.with(|s| v.lay(s, 1, (0, UNK - 1)));
    v.cache[i].rows.clone()
}

/// 把 `text` 说完，说到 `cuts` 里的一处就断开、叫它接着说；一次全到（0）、一个字一个字（1）、随便切碎（2）。每一帧都要和另外两样一样：没有断过的，这时候才打开的。
fn tell(text: &str, cuts: &[usize], w: u16, way: usize, rnd: &mut dyn FnMut(usize) -> usize, name: &str) {
    let (mut log, mut plain) = (Log(vec![USER.into()], true, 0), Log(vec![USER.into()], true, 0));
    SAID.set(String::new());
    let (mut v, mut one) = (View::new(SessionId(0)), View::new(SessionId(0)));
    frame(&mut v, &log, w, 30);
    frame(&mut one, &plain, w, 30);
    let (mut at, mut from, mut k) = (0, 0, 0);
    for &cut in cuts.iter().chain([&text.len()]) {
        let (mut fresh, mut more) = (true, 0);
        while at < cut {
            let to = text.ceil_char_boundary((at + [text.len(), 1, rnd(40) + 1][way]).min(cut));
            hear(&mut v, &text[from..to], &text[at..to]);
            let (_, t) = tally(|| frame(&mut v, &log, w, 30));
            v.bottom();
            hear(&mut one, &text[..to], &text[at..to]);
            let (_, same) = tally(|| frame(&mut one, &plain, w, 30));
            one.bottom();
            // 头一帧要数前面几截有多长、把最后一个记号以后的读回来。以后没有断过的不读，它也不读，除了偶尔一回：长过一屏的那一帧要看前面
            // 几截自己有没有一屏，整条变矮了要把视口上面没有留着的几行补排出来。
            let texted = v.live.texted;
            more += (!fresh && same.is_empty() && !t.is_empty()) as usize;
            assert!(more <= 2, "{name}：说到第 {to} 字节，断了以后第 {more} 回读 {t:?}");
            fresh = !texted;
            (at, k) = (to, k + 1);
            if !texted || k % [1, text.len() / 60 + 1, 3][way] > 0 && at < cut {
                continue;
            }
            let top = one.items[1].h.min(9999) / 2;
            let now = two(&mut v, &log, &text[from..at], w, top);
            assert!(now == two(&mut one, &plain, &text[..at], w, top), "{name}：说到第 {at} 字节，和没有断过的不一样：\n{}", &text[..at]);
            let mut late = View::new(SessionId(0));
            log.with(|s| late.sync(s));
            hear(&mut late, &text[from..at], &text[from..at]);
            assert!(now == two(&mut late, &log, &text[from..at], w, top), "{name}：说到第 {at} 字节，和这时候才打开的不一样：\n{}", &text[..at]);
        }
        log.0.push(asst(&text[from..at]));
        if at < text.len() {
            // 断了的那一截写进了日志，过一会儿才叫它接着说。
            frame(&mut v, &log, w, 30);
            log.0.push(NOTE.into());
            frame(&mut v, &log, w, 30);
            v.bottom();
        }
        from = at;
    }
    plain.0.push(asst(text));
    // 写进日志以后停在中间：从半路的记号起排的也一样。
    for part in [2, 4] {
        let top = one.items[1].h.min(9999) / part;
        let now = two(&mut v, &log, "", w, top);
        assert!(now == two(&mut one, &plain, "", w, top) && now == two(&mut View::new(SessionId(0)), &log, "", w, top), "{name}：说完了，停在第 {top} 行的不一样：\n{text}");
    }
    let whole = laid(&mut one, &plain, w);
    assert!(whole == laid(&mut View::new(SessionId(0)), &plain, w), "{name}：说完了，和重开的不一样：\n{text}");
    assert!(whole == laid(&mut v, &log, w), "{name}：断过，说完了不一样：\n{text}");
    assert!(whole == laid(&mut View::new(SessionId(0)), &log, w), "{name}：断过，重开以后不一样：\n{text}");
    let copied = |log: &Log| {
        let mut v = View::new(SessionId(0));
        log.with(|s| {
            v.sync(s);
            v.answer_src(s, 1 << 20)
        })
    };
    assert_eq!(copied(&log), copied(&plain), "{name}");
}

fn roll(seed: u64) -> impl FnMut(usize) -> usize {
    let mut seed = std::env::var(own!("TEST_SEED")).map_or(seed, |s| s.parse::<u64>().unwrap());
    move |n| {
        seed = seed.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
        (seed >> 33) as usize % n
    }
}

/// 同一篇一次到齐、一个字一个字、随便断开，流着的每一帧都和这时候才打开的一样，说完了和重开的一样。
#[test]
fn an_answer_looks_the_same_however_it_arrives() {
    let mut rnd = roll(11);
    for round in 0..120 {
        let (text, w) = (paper(&mut rnd), [100u16, 60, 34, 20][rnd(4)]);
        for way in 0..3 {
            if way != 1 || text.len() < 3000 {
                tell(&text, &[], w, way, &mut rnd, &format!("第 {round} 篇，宽 {w}，第 {way} 种流法"));
            }
        }
    }
}

/// 断在随便哪里（代码块、表格、一句话、一个词的中间），断一次到三次，接着说完：和没有断过的一模一样。
#[test]
fn an_answer_cut_off_anywhere_and_continued_looks_like_one_that_was_not() {
    let mut rnd = roll(12);
    for round in 0..160 {
        let (text, w) = (paper(&mut rnd), [100u16, 60, 34, 20][rnd(4)]);
        let mut cuts: Vec<usize> = (0..rnd(3) + 1).map(|_| text.ceil_char_boundary(rnd(text.len()))).collect();
        cuts.sort();
        // 只有空白的一截不算说了话。
        let mut from = 0;
        cuts.retain(|&c| {
            let ok = has_text(&text[from..c]) && has_text(&text[c..]);
            from = if ok { c } else { from };
            ok
        });
        let way = if text.len() < 3000 { rnd(3) } else { 2 * rnd(2) };
        tell(&text, &cuts, w, way, &mut rnd, &format!("第 {round} 篇，宽 {w}，断在 {cuts:?}，第 {way} 种流法"));
    }
}

/// 表格的一行，网络正好断在它开头的空格、或者看着像列表、标题的头一个字后面：列宽照整张表定，不会一字一行地折。
#[test]
fn a_table_row_that_arrives_in_pieces_does_not_keep_the_old_widths() {
    let head = "| 1 | 2 |\n|---|---|\n| 1 | 2 |\n| 1 | 2 |\n";
    for (first, rest) in [("  ", "| 很长的一格 | 很长的一格 |"), ("-", "5 度，很长的一格 | 很长的一格 |"), ("1.", "5 倍，很长的一格 | 很长的一格"), ("#", "标签，很长的一格 | 很长的一格")] {
        let log = Log(vec![USER.into()], true, 0);
        SAID.set(String::new());
        let mut v = View::new(SessionId(0));
        shown(&mut v, &log);
        for piece in [head, first, rest] {
            say(&mut v, piece);
            shown(&mut v, &log);
        }
        let text = shown(&mut v, &log);
        assert!(text.contains("很长的一格 │ 很长的一格 │"), "{first:?}：{text}");
    }
}

/// 断在代码块里，接着说以前又想了一会儿：两截之间隔着那一步，后半截的框重新画起来，收尾的围栏还是收尾，后面的话在框外面。断了两次、
/// 第二次整截都在代码块里的也是。别的地方断开的照平常排。
#[test]
fn code_cut_off_before_more_thinking_goes_on_in_a_box() {
    let think = |t: &str| asst(t).replacen(r#""text""#, r#""reasoning":"又想了想😀","text""#, 1);
    for (parts, want) in [
        (&["先看：\n\n```rust\nlet a = 1;\n", "let b = 2;\n\n// 中文😀\n```\n后面的 **话**"][..], "```rust\nlet b = 2;\n\n// 中文😀\n```\n后面的 **话**"),
        (&["~~~~\n第一截\n", "第二截 ```\n```\n", "第三截\n~~~~\n\n- 框外面😀"], "~~~~\n第三截\n~~~~\n\n- 框外面😀"),
        (&["```\n收了尾的\n```\n前半句，", "后半句\n```\n新的框😀"], "后半句\n```\n新的框😀"),
        (&["1. 甲\n2. 乙\n", "3. 丙😀"], "3. 丙😀"),
    ] {
        for w in [60, 24] {
            let mut log = Log(vec![USER.into(), asst(parts[0])], true, 0);
            let mut v = View::new(SessionId(0));
            screen(&mut v, &log, w, 30);
            for p in &parts[1..] {
                log.0.push(NOTE.into());
                screen(&mut v, &log, w, 30);
                super::think(&mut v, "又想了想😀");
                SAID.set(String::new());
                screen(&mut v, &log, w, 30);
                for c in p.chars() {
                    say(&mut v, c.encode_utf8(&mut [0; 4]));
                    screen(&mut v, &log, w, 30);
                }
                let live = last(&mut v, &log, w);
                log.0.push(think(p));
                assert!(live == last(&mut v, &log, w), "{p}");
            }
            let rows = boxed(want, v.width);
            assert!(last(&mut v, &log, w) == rows, "宽 {w}：{:#?}", last(&mut v, &log, w).iter().map(|l| l.text.clone()).collect::<Vec<_>>());
            assert!(last(&mut View::new(SessionId(0)), &log, w) == rows);
            assert_eq!(log.with(|s| v.answer_src(s, 1 << 20)), parts.concat());
            // 窗口改过大小、从头一行滚过去的也一样。
            screen(&mut v, &log, 90, 30);
            screen(&mut v, &log, w, 30);
            assert!(last(&mut v, &log, w) == rows);
        }
    }
}

/// 接着画的框：`want` 照平常排，只是上边框不写语言（里面的颜色接着上半截的语言）。
fn boxed(want: &str, w: u16) -> Vec<Line> {
    let (mut rows, mut top) = (Vec::new(), Vec::new());
    crate::head::tui::md::layout(want, w, &mut rows);
    crate::head::tui::md::layout("```", w, &mut top);
    if want.starts_with("```") {
        rows[0] = top.swap_remove(0);
    }
    rows
}

/// 末一条回答的每一行。
fn last(v: &mut View, log: &Log, w: u16) -> Vec<Line> {
    screen(v, log, w, 30);
    let i = v.items.iter().rposition(|it| it.kind == Kind::Reply).unwrap() as u32;
    let at = log.with(|s| v.lay(s, i, (0, UNK - 1)));
    v.cache[at].rows.clone()
}

/// 断在代码块里，接着说以前压缩过：两截之间隔着那一行，后半截的框也重新画起来。
#[test]
fn code_cut_off_before_a_compaction_goes_on_in_a_box() {
    let compact = r#"{"k":"compact","upto":1,"trigger":"auto","list":1,"context":"事实😀\n","summary":"","before":100,"after":50,"at":7600}"#;
    let log = Log(vec![USER.into(), asst("看：\n\n```rust\nlet a = 1;\n"), NOTE.into(), compact.into(), asst("let b = **2**;\n```\n完了😀")], true, 0);
    let mut v = View::new(SessionId(0));
    screen(&mut v, &log, 60, 30);
    assert!(last(&mut v, &log, 60) == boxed("```rust\nlet b = **2**;\n```\n完了😀", v.width));
}

/// 写到了上限、丢掉了调用的，叫它拆小了重来：那是另外一段话，不接在前面。跑完命令再说的、你插了话再说的，也不接。告诉它「上一条是空的」不算断过：
/// 前面停在代码块里的，是这一轮的还是上一轮的，都不接着画框；已经断过的照样接着说。
#[test]
fn what_is_said_after_a_dropped_call_is_a_new_paragraph() {
    let call = ASK.replacen(r#""reasoning":"先想\n再想","#, "", 1);
    for between in [&[LIMIT][..], &[NOTE, &call, TOOL1, TOOL2], &[NOTE, r#"{"k":"user","text":"插一句","at":6500}"#], &[&call, TOOL1, TOOL2, EMPTY], &[END, USER, EMPTY], &[NOTE, EMPTY]] {
        let (mut log, on) = (Log(vec![USER.into(), asst("前面的话\n\n```\n代码😀")], true, 0), between == [NOTE, EMPTY]);
        log.0.extend(between.iter().map(|l| l.to_string()));
        let mut live = View::new(SessionId(0));
        shown(&mut live, &log);
        SAID.set(String::new());
        say(&mut live, "后面的话");
        // `/copy` 的也一样分段：另说的隔一个空行，上一轮的不要。
        let copied = ["前面的话\n\n```\n代码😀\n\n后面的话", "前面的话\n\n```\n代码😀后面的话", "后面的话"][if on { 1 } else { 2 * between.contains(&END) as usize }];
        assert_eq!(log.with(|s| live.answer_src(s, 1 << 20)), copied, "{between:?}");
        log.0.push(asst("后面的话"));
        for v in [&mut live, &mut View::new(SessionId(0))] {
            let rows = last(v, &log, 60);
            assert!(if on { rows.iter().any(|l| l.text.contains("代码😀后面的话")) } else { rows.iter().map(|l| &l.text[..]).eq(["后面的话"]) }, "{between:?}");
            assert_eq!(log.with(|s| v.answer_src(s, 1 << 20)), copied, "{between:?}");
        }
    }
}

/// 断过的回答正在接着说，日志在外面被改过，前面几截读回来的是挪了地方的字，长短没有变：随便翻、改窗口大小、隔一阵才画都不崩，收完以后和
/// 重新打开的一样。
#[test]
fn a_continued_answer_whose_log_is_changed_outside_still_ends_whole() {
    let mut rnd = roll(14);
    for round in 0..60 {
        let (first, text) = (asst(&paper(&mut rnd)), paper(&mut rnd));
        let mut log = Log(vec![USER.into(), first.clone(), NOTE.into()], true, 0);
        let mut v = View::new(SessionId(0));
        SAID.set(String::new());
        let blind = [0, 0, 5][rnd(3)];
        let (mut at, mut step) = (0, 0);
        while at < text.len() {
            let to = text.ceil_char_boundary((at + rnd(200) + 1).min(text.len()));
            hear(&mut v, &text[..to], &text[at..to]);
            (at, step) = (to, step + 1);
            let (head, body) = first.split_at(first.find(r#""text":""#).unwrap() + 8);
            let cut = body.ceil_char_boundary(rnd(12).min(body.len()));
            log.0[1] = format!("{head}{}{}", &body[cut..], "x".repeat(cut));
            if step > blind && rnd(3) > 0 {
                if rnd(2) == 0 {
                    v.bottom();
                } else if let Some(i) = v.items.iter().rposition(|it| it.kind == Kind::Reply) {
                    v.top = Some((i as u32, rnd(v.items[i].h.clamp(1, 9999) as usize) as u16));
                }
                frame(&mut v, &log, [100, 60, 34][rnd(3)], 30);
            }
        }
        log.0[1] = first;
        log.0.extend([asst(&text), END.into()]);
        // 核心看出文件变了，重建过索引。
        (log.1, log.2) = (false, 1);
        v.update(&Update::TurnMeta { model: "m", ms: 2, usage: spent(1, 1, 0), first_ms: 1 });
        v.update(&Update::TurnEnd { stop: StopReason::EndTurn, error: None });
        v.bottom();
        assert!(frame(&mut v, &log, 60, 30) == frame(&mut View::new(SessionId(0)), &log, 60, 30), "第 {round} 篇");
    }
}

/// 接着说的长过一屏了才停在这条回答的开头。前半截已经比一屏长、人回到了底部的，接着说的时候照旧跟着最新的，不拉回去。
#[test]
fn a_continued_answer_stops_at_its_start_only_once() {
    let lines = |r: std::ops::Range<usize>| r.map(|i| format!("- 第{i}条，结尾是中文\n")).collect::<String>();
    // 前半截几行、接着说的一次来几行。
    for (first, by, stops) in [(3, 1, true), (3, 40, true), (60, 1, false)] {
        let mut log = Log(vec![USER.into()], true, 0);
        SAID.set(String::new());
        let mut v = View::new(SessionId(0));
        screen(&mut v, &log, 60, 20);
        say(&mut v, &lines(0..first));
        screen(&mut v, &log, 60, 20);
        assert_eq!(v.following(), stops);
        if !stops {
            v.bottom();
        }
        log.0.extend([asst(&lines(0..first)), NOTE.into()]);
        screen(&mut v, &log, 60, 20);
        SAID.set(String::new());
        for i in (first..first + 40).step_by(by) {
            say(&mut v, &lines(i..i + by));
            screen(&mut v, &log, 60, 20);
        }
        let rows = screen(&mut v, &log, 60, 20);
        assert_eq!((v.following(), rows.iter().any(|r| r.contains("第0条"))), (!stops, stops), "{rows:?}");
        // 还没有画过就接着说的也一样。
        let (mut v, more) = (View::new(SessionId(0)), lines(first..first + 40));
        log.with(|s| v.sync(s));
        hear(&mut v, &more, &more);
        screen(&mut v, &log, 60, 20);
        assert_eq!(v.following(), !stops);
    }
}

/// 回答还不满一屏，人就回到了底部（按 `Ctrl+End`、点「跳转到底部」，或者自己往下滚到底）：这一条算看过了，写过一屏也跟着最新的，断了又
/// 接着说的也是。没有离开过底部、在底部再往下滚、按着鼠标选字、点开了上面的又合上的不算，照样停在它的开头。下一条回答又照样停。
#[test]
fn an_answer_seen_to_the_bottom_is_followed_past_a_screenful() {
    let lines = |r: std::ops::Range<usize>| r.map(|i| format!("- 第{i}条，结尾是中文\n")).collect::<String>();
    // `cut`：说到第几条断的。前半截不满一屏的，接着说的才写过一屏，也不停。
    let ways = [("没有动过", false), ("往下滚", false), ("按着", false), ("拖过底边", false), ("点开又合上", false), ("按 Ctrl+End", true), ("滚回底部", true)];
    for ((way, seen), cut) in ways.map(|w| (w, 40)).into_iter().chain([(ways[5], 6), (ways[6], 6)]) {
        let mut log = Log(vec![USER.into(), asst(&lines(0..60)), END.into(), USER.replace("你好", "再说一句😀")], true, 0);
        if way == "点开又合上" {
            // 上一轮有一段步骤，这时还露着它的概要。
            log.0.splice(1..2, stay::step(1).into_iter().chain([asst("好了")]));
        }
        let mut v = View::new(SessionId(0));
        // 先说几条，按 `way` 做一件事，再说到比一屏长。
        let answer = |v: &mut View, log: &Log, way: &str, upto: usize| {
            SAID.set(String::new());
            screen(v, log, 60, 20);
            say(v, &lines(0..3));
            screen(v, log, 60, 20);
            assert!(v.following());
            match way {
                "往下滚" => log.with(|s| v.scroll_src(s, 3)),
                "按着" | "拖过底边" => {
                    v.sel = v.pos(5, 12).map(|p| (p, p));
                    let y = if way == "按着" { 5 } else { 20 };
                    log.with(|s| v.pull_src(s, &Geo::flush(60, 25), (16, y), 20, 0));
                    assert_eq!(v.let_go(), y == 5);
                    v.sel = None;
                }
                "点开又合上" => {
                    for open in [true, false] {
                        let y = screen(v, log, 60, 20).iter().position(|r| r.contains("命令1，结尾是中文")).unwrap();
                        log.with(|s| v.click_src(s, y as u16, 12));
                        assert!(v.following() != open);
                    }
                }
                "按 Ctrl+End" => v.bottom(),
                "滚回底部" => {
                    log.with(|s| v.scroll_src(s, -8));
                    screen(v, log, 60, 20);
                    assert!(!v.following());
                    log.with(|s| v.scroll_src(s, 8));
                }
                _ => {}
            }
            for i in 3..upto {
                say(v, &lines(i..i + 1));
                screen(v, log, 60, 20);
            }
        };
        answer(&mut v, &log, way, cut);
        assert_eq!(v.following(), seen, "{way}");
        if seen {
            log.0.extend([asst(&lines(0..cut)), NOTE.into()]);
            SAID.set(String::new());
            for i in cut..80 {
                say(&mut v, &lines(i..i + 1));
                screen(&mut v, &log, 60, 20);
                assert!(v.following(), "{way}：第 {cut} 条断的，接着说的第 {i} 条");
            }
        }
        log.0.extend([asst(&lines(0..40)), END.into(), USER.into()]);
        v.bottom();
        answer(&mut v, &log, "没有动过", 40);
        assert!(!v.following(), "{way}：下一条");
    }
}

/// 停在一条长回答的开头，这时它断了、又接着说：按一次 `End` 就到底，断几次都一样。
#[test]
fn one_press_of_end_reaches_the_bottom_of_a_continued_answer() {
    let lines = |r: std::ops::Range<usize>| r.map(|i| format!("- 第{i}条，结尾是中文\n")).collect::<String>();
    let mut log = Log(vec![USER.into()], true, 0);
    SAID.set(String::new());
    let mut v = View::new(SessionId(0));
    screen(&mut v, &log, 60, 20);
    say(&mut v, &lines(0..60));
    screen(&mut v, &log, 60, 20);
    assert!(!v.following());
    for k in 1..4 {
        log.0.extend([asst(&lines((k - 1) * 60..k * 60)), NOTE.into()]);
        screen(&mut v, &log, 60, 20);
        SAID.set(String::new());
        say(&mut v, &lines(k * 60..k * 60 + 1));
        screen(&mut v, &log, 60, 20);
        v.bottom();
        for i in 1..60 {
            screen(&mut v, &log, 60, 20);
            assert!(v.following(), "断了 {k} 次，又来了 {i} 行");
            say(&mut v, &lines(k * 60 + i..k * 60 + i + 1));
        }
        log.with(|s| v.scroll_src(s, -30));
    }
}

/// 点开着正在跑的命令，输出早过了 4 kB，人往上翻着看：又来多少输出，屏上的字都留在原处；结束了换成完整的输出，看着的几行也还在原处，再往上翻
/// 看得到它的开头。回到底部，看到的又是最新的。
#[test]
fn reading_back_through_a_running_command_keeps_the_words_in_place() {
    let some = |r: std::ops::Range<usize>| r.map(|i| format!("第{i}行{}\n", "，结尾是表情😀".repeat(i % 7))).collect::<String>();
    let mut rnd = roll(13);
    let _back = opt::Back;
    opt::OUTPUT_ROWS.set(2);
    for round in 0..100 {
        let (w, h, big) = ([100, 60, 30][rnd(3)], [12, 30, 45][rnd(3)], 300 + rnd(200));
        let mut log = Log(vec![USER.into(), ASK.into()], true, 0);
        let mut v = View::new(SessionId(0));
        fn up(v: &mut View, status: ToolStatus, title: Option<&str>, text: Option<&str>) {
            tool_up(v, "1/c1", status, title, None, text);
        }
        up(&mut v, ToolStatus::InProgress, Some("列目录"), None);
        screen(&mut v, &log, w, h);
        let y = screen(&mut v, &log, w, h).iter().position(|r| r.contains("$ 列目录")).unwrap();
        log.with(|s| v.click_src(s, y as u16, 4));
        let mut n = 0;
        while n < big {
            let more = rnd(90) + 1;
            up(&mut v, ToolStatus::InProgress, None, Some(&some(n..n + more)));
            n += more;
            screen(&mut v, &log, w, h);
        }
        assert!(v.following());
        log.with(|s| v.scroll_src(s, -((h + rnd(12) as u16) as isize)));
        let was = screen(&mut v, &log, w, h);
        let name = format!("第 {round} 轮，{w}×{h}");
        assert!(!v.following() && was.iter().filter(|r| r.contains("第") || r.contains("😀")).count() > 3, "{name}：{was:?}");
        for _ in 0..rnd(4) {
            let more = rnd(200) + 1;
            up(&mut v, ToolStatus::InProgress, None, Some(&some(n..n + more)));
            n += more;
            assert_eq!(screen(&mut v, &log, w, h), was, "{name}：又来了输出");
            // 翻开再翻回来也在。
            log.with(|s| v.scroll_src(s, 2));
            screen(&mut v, &log, w, h);
            log.with(|s| v.scroll_src(s, -2));
            assert_eq!(screen(&mut v, &log, w, h), was, "{name}：翻开又翻回来");
        }
        let has = |rows: &[String], n: usize| rows.iter().any(|r| r.contains(&format!("第{n}行")));
        // 自己回到底部；窗口变高，一屏放得下了；合上，又来几行，预览着最后两行。
        let how = rnd(5);
        if how < 3 {
            let tall = [h, 1000, h.max(30)][how];
            if how == 0 {
                v.bottom();
            } else if how == 2 {
                log.with(|s| v.scroll_src(s, -5000));
                let y = screen(&mut v, &log, w, h).iter().position(|r| r.contains("$ 列目录")).unwrap();
                log.with(|s| v.click_src(s, y as u16, 4));
                screen(&mut v, &log, w, h);
                up(&mut v, ToolStatus::InProgress, None, Some(&some(n..n + 5)));
                n += 5;
            }
            let rows = screen(&mut v, &log, w, tall);
            assert!(has(&rows, n - 1), "{name}：{how}，不是最新的：{rows:?}");
            v.touch_seg();
            assert_eq!(screen(&mut v, &log, w, tall), rows, "{name}：{how}，没有照最新的重排");
            continue;
        }
        log.0.push(format!(r#"{{"k":"tool","id":"c1","name":"shell","ok":true,"output":"{}","at":5000}}"#, esc(&some(0..n))));
        up(&mut v, ToolStatus::Completed, None, None);
        let now = screen(&mut v, &log, w, h);
        // 看着的每一行输出都还在那个高度；它们上面原来是标题、命令的几行，现在接着更早的输出。
        let kept = was.iter().zip(&now).filter(|(a, _)| !a.contains('┃') && (a.contains("第") || a.contains("😀"))).collect::<Vec<_>>();
        assert!(kept.len() > 3 && kept.iter().all(|(a, b)| a == b), "{name}：命令结束了：{was:#?}{now:#?}");
        log.with(|s| v.scroll_src(s, -5000));
        assert!(!v.following());
        let mut rows = Vec::new();
        for _ in 0..4 {
            rows.extend(screen(&mut v, &log, w, h));
            log.with(|s| v.scroll_src(s, 8));
        }
        assert!(has(&rows, 0), "{name}：{rows:?}");
    }
}

/// 输出还没有多到要去掉开头的，翻着看的时候照旧接着显示：新来的在下面，前面的不动。
#[test]
fn a_short_output_goes_on_below_while_you_read_back() {
    let log = Log(vec![USER.into(), ASK.into()], true, 0);
    let mut v = View::new(SessionId(0));
    fn up(v: &mut View, title: Option<&str>, text: Option<&str>) {
        tool_up(v, "1/c1", ToolStatus::InProgress, title, None, text);
    }
    up(&mut v, Some("列目录"), None);
    let y = screen(&mut v, &log, 60, 20).iter().position(|r| r.contains("$ 列目录")).unwrap();
    log.with(|s| v.click_src(s, y as u16, 4));
    up(&mut v, None, Some(&"一行😀\n".repeat(40)));
    screen(&mut v, &log, 60, 20);
    log.with(|s| v.scroll_src(s, -6));
    let was = screen(&mut v, &log, 60, 20);
    up(&mut v, None, Some("新的一行，结尾是中文\n"));
    assert_eq!(screen(&mut v, &log, 60, 20), was);
    // 往下翻同样多：多了一行，还没有到底，新的那一行已经在了。
    log.with(|s| v.scroll_src(s, 6));
    let now = screen(&mut v, &log, 60, 20);
    assert!(!v.following() && now.iter().any(|r| r.contains("新的一行")), "{now:?}");
}

/// 判了不换以后，新的一截又恰好和画着的一样开头（同一行重复很多遍）：照旧不换，中间重排过也一样；回到底部才换成最新的。
#[test]
fn an_output_that_repeats_itself_waits_for_the_bottom_too() {
    let log = Log(vec![USER.into(), ASK.into()], true, 0);
    let mut v = View::new(SessionId(0));
    fn up(v: &mut View, title: Option<&str>, text: Option<&str>) {
        tool_up(v, "1/c1", ToolStatus::InProgress, title, None, text);
    }
    up(&mut v, Some("列目录"), None);
    let y = screen(&mut v, &log, 60, 20).iter().position(|r| r.contains("$ 列目录")).unwrap();
    log.with(|s| v.click_src(s, y as u16, 4));
    up(&mut v, None, Some(&"同一行😀\n".repeat(40)));
    screen(&mut v, &log, 60, 20);
    log.with(|s| v.scroll_src(s, -6));
    let was = screen(&mut v, &log, 60, 20);
    for text in ["别的😀\n".repeat(900), "同一行😀\n".repeat(900)] {
        up(&mut v, None, Some(&text));
        v.cache.clear();
        assert_eq!(screen(&mut v, &log, 60, 20), was);
    }
    let all = v.items[v.seg.unwrap() as usize].h;
    v.bottom();
    screen(&mut v, &log, 60, 20);
    let now = v.items[v.seg.unwrap() as usize].h;
    v.touch_seg();
    screen(&mut v, &log, 60, 20);
    assert!(now > all && now == v.items[v.seg.unwrap() as usize].h, "{all} {now}");
}

/// 停着没换的时候把那一步合上，窗口矮得仍然没有到底：预览照旧跟着新的输出走。
#[test]
fn closing_a_held_output_lets_the_preview_go_on() {
    let _back = opt::Back;
    opt::OUTPUT_ROWS.set(2);
    let log = Log(vec![USER.into(), ASK.into()], true, 0);
    let mut v = View::new(SessionId(0));
    let more = |v: &mut View, r: std::ops::Range<usize>| {
        let text = r.map(|i| format!("第{i}行，结尾是表情😀\n")).collect::<String>();
        tool_up(v, "1/c1", ToolStatus::InProgress, None, None, Some(&text))
    };
    let row = |rows: &[String]| rows.iter().position(|r| r.contains("$ 列目录")).unwrap() as u16;
    tool_up(&mut v, "1/c1", ToolStatus::InProgress, Some("列目录"), None, None);
    let y = row(&screen(&mut v, &log, 60, 20));
    log.with(|s| v.click_src(s, y, 4));
    more(&mut v, 0..400);
    screen(&mut v, &log, 60, 20);
    log.with(|s| v.scroll_src(s, -30));
    screen(&mut v, &log, 60, 20);
    // 头一段来了要画一次才知道换不换，以后的不用画。
    more(&mut v, 400..600);
    screen(&mut v, &log, 60, 20);
    assert!(!more(&mut v, 600..601));
    // 标题正好在末一行：合上以后预览在它下面，还差两行到底。
    log.with(|s| v.scroll_src(s, -5000));
    assert_eq!(row(&screen(&mut v, &log, 60, y + 1)), y);
    log.with(|s| v.click_src(s, y, 4));
    screen(&mut v, &log, 60, y + 1);
    assert!(!v.following() && more(&mut v, 601..602));
}

/// 点开着正在跑的命令，已经来了 400 行输出，`h` 行高的窗口跟着底。
fn running(log: &Log, h: u16) -> View {
    let mut v = View::new(SessionId(0));
    tool_up(&mut v, "1/c1", ToolStatus::InProgress, Some("列目录"), None, None);
    let y = screen(&mut v, log, 60, 200).iter().position(|r| r.contains("$ 列目录")).unwrap();
    log.with(|s| v.click_src(s, y as u16, 4));
    screen(&mut v, log, 60, h);
    tool_up(&mut v, "1/c1", ToolStatus::InProgress, None, None, Some(&rows(0..400)));
    screen(&mut v, log, 60, h);
    v
}

fn rows(r: std::ops::Range<usize>) -> String {
    r.map(|i| format!("输出{i}，结尾是表情😀\n")).collect()
}

fn ended(n: usize) -> String {
    format!(r#"{{"k":"tool","id":"c1","name":"shell","ok":true,"output":"{}","at":5000}}"#, esc(&rows(0..n)))
}

/// 翻上去看前面的回答，底下露着点开的命令的几行输出（或者正好一行都没有露）：命令结束了，回答还在原处。
#[test]
fn a_command_that_ends_does_not_move_the_answer_above_it() {
    let old = (0..30).map(|i| format!("旧回答的第{i}段\n\n")).collect::<String>();
    for h in [8, 14, 30] {
        for peek in 0..h as usize / 2 {
            let mut log = Log(vec![USER.into(), asst(&old), END.into(), USER.into(), ASK.into()], true, 0);
            let mut v = running(&log, h);
            log.with(|s| v.scroll_src(s, -5000));
            // 往下翻到露出这么多行。
            let out = |rows: &[String]| rows.iter().filter(|r| r.contains("输出")).count();
            while out(&screen(&mut v, &log, 60, h)) <= peek {
                log.with(|s| v.scroll_src(s, 1));
            }
            log.with(|s| v.scroll_src(s, -1));
            let was = screen(&mut v, &log, 60, h);
            assert!(out(&was) == peek && !v.following());
            log.0.push(ended(400));
            tool_up(&mut v, "1/c1", ToolStatus::Completed, None, None, None);
            let now = screen(&mut v, &log, 60, h);
            // 标题在转的那个字停了；命令的全文、它上面的都不动。
            let at = was.iter().position(|r| r.contains("输出")).unwrap_or(was.len());
            assert!((0..at).all(|y| was[y] == now[y] || was[y].contains("列目录")), "{h} 行高，露着 {peek} 行：{was:#?}{now:#?}");
        }
    }
}

/// 选中了输出里的几行，命令结束了：视口挪过，原来的行号上是别的字，不再算选中。
#[test]
fn what_was_picked_in_the_output_is_let_go_when_the_command_ends() {
    let mut log = Log(vec![USER.into(), ASK.into()], true, 0);
    let mut v = running(&log, 20);
    log.with(|s| v.scroll_src(s, -30));
    screen(&mut v, &log, 60, 20);
    v.sel = Some((v.pos(9, 0).unwrap(), v.pos(11, 20).unwrap()));
    log.0.push(ended(400));
    tool_up(&mut v, "1/c1", ToolStatus::Completed, None, None, None);
    screen(&mut v, &log, 60, 20);
    assert!(!v.picked() && !v.following());
}

/// 点开着的时候日志在外面被改过：索引重建，那一步合上了。它结束的时候，正在看的后面几步留在原处。
#[test]
fn a_rebuilt_index_forgets_the_output_it_held() {
    let calls: Vec<String> = (1..41).map(|k| format!(r#"{{"id":"c{k}","name":"shell","args":"{{\"command\":\"echo {k}\",\"description\":\"第{k}步😀\"}}"}}"#)).collect();
    let ask = format!(r#"{{"k":"assistant","calls":[{}],"usage":{{"input":1,"output":1,"cache_read":0,"cache_write":0}},"model":"m","first":1,"ms":2,"at":4000}}"#, calls.join(","));
    let mut log = Log(vec![USER.into(), ask.replacen("第1步😀", "列目录", 1)], true, 0);
    let mut v = running(&log, 12);
    KEPT.set(0);
    log.2 += 1;
    screen(&mut v, &log, 60, 12);
    log.with(|s| v.scroll_src(s, -40));
    let was = screen(&mut v, &log, 60, 12);
    assert!(!v.following() && was.iter().filter(|r| r.contains("步😀")).count() > 3, "{was:#?}");
    log.0.push(ended(400));
    tool_up(&mut v, "1/c1", ToolStatus::Completed, None, None, None);
    let now = screen(&mut v, &log, 60, 12);
    let step = |r: &String| r.split_once("$ ").map(|r| r.1.to_string());
    assert!(was.iter().map(step).eq(now.iter().map(step)), "{was:#?}{now:#?}");
}

/// 换行是 `\r\n` 的输出，写进日志的那一份换成了 `\n`：命令结束的时候，看着的字照样留在原处。
#[test]
fn an_output_with_carriage_returns_stays_in_place_too() {
    for tail in ["", "\r"] {
        let mut log = Log(vec![USER.into(), ASK.into()], true, 0);
        let mut v = running(&log, 20);
        tool_up(&mut v, "1/c1", ToolStatus::InProgress, Some("列目录"), None, None);
        tool_up(&mut v, "1/c1", ToolStatus::InProgress, None, None, Some(&(rows(0..400).replace('\n', "\r\n") + "半行" + tail)));
        screen(&mut v, &log, 60, 20);
        log.with(|s| v.scroll_src(s, -30));
        let was = screen(&mut v, &log, 60, 20);
        log.0.push(format!(r#"{{"k":"tool","id":"c1","name":"shell","ok":true,"output":"{}","at":5000}}"#, esc(&(rows(0..400) + "半行\n" + &rows(400..900)))));
        tool_up(&mut v, "1/c1", ToolStatus::Completed, None, None, None);
        assert_eq!(screen(&mut v, &log, 60, 20), was);
    }
}
