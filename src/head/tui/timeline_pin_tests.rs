//! 往上翻过以后固定在正文第一行的那句话：什么时候有、写的是哪一句、点它跳回去、它盖住的两行怎么让出来、什么时候读日志。
use super::*;

/// 一轮：你说的话、`n` 段回答、结束行。
fn turn(said: &str, n: usize) -> [String; 3] {
    let answer: String = (0..n).map(|i| format!("第{i}段，结尾是中文😀\n\n")).collect();
    [format!(r#"{{"k":"user","context":"<env cwd=\"/工作\"/>\n","text":"{}","at":1000}}"#, esc(said)), asst(&answer), END.into()]
}

fn woke() -> String {
    format!(r#"{{"k":"user","text":"{}","woke":"t1","at":9000}}"#, esc("<scheduled-task id=\"t1\">\n看看\n</scheduled-task>\n"))
}

fn report() -> String {
    format!(r#"{{"k":"user","text":"{}","job":"j1","title":"编译","reason":"exited","exit":0,"ms":5,"at":9000}}"#, esc("<command-ended job=\"j1\">\n好\n</command-ended>\n"))
}

fn letter() -> String {
    format!(r#"{{"k":"user","text":"{}","from":"outside","at":9000}}"#, esc("<session-message from=\"outside\">\n看看\n</session-message>\n"))
}

/// 几轮，中间有定时触发、后台命令的回报、别处发来的消息开的回合，和一轮里又说的一句。
fn talk() -> Log {
    let mut lines = Vec::new();
    lines.extend(turn("第一句", 12));
    lines.extend(turn("\n  \n\t第二句，结尾是表情😀\n还有一行", 1));
    lines.extend([woke(), asst("到点了。"), END.into()]);
    lines.extend([turn("第三句", 0)[0].clone(), asst("说到一半"), turn("插一句😀", 0)[0].clone(), asst("好的。"), END.into()]);
    lines.extend([report(), asst("命令好了。"), END.into()]);
    lines.extend([letter(), asst("收到了。"), END.into()]);
    lines.extend(turn("第四句", 30));
    Log(lines, false, 0)
}

/// 视口从整篇的第 `at` 行起时该固定哪一句：第一行往前最近的一句你说的话，从整篇排出来的字里认。它（和它前面的空行）还露着的
/// 没有；只剩末尾那行空的竖线，不算露着。
fn above(doc: &[String], at: usize) -> Option<String> {
    let bar = |y: usize| doc[y].starts_with('┃');
    let mut y = if doc[at].is_empty() && bar(at + 1) { at + 1 } else { at };
    loop {
        // 往前最近的一块竖线，从头到尾。
        y = (0..=y).rev().find(|&y| bar(y))?;
        let from = (0..y).rev().find(|&y| !bar(y)).map_or(0, |y| y + 1);
        let end = (y..).find(|&y| !bar(y)).unwrap();
        let said = doc[from..end].iter().map(|r| r[3..].trim()).find(|r| !r.is_empty()).unwrap();
        if !["定时触发", "外部发来"].iter().any(|s| said.starts_with(s)) {
            return (end <= at + 1).then(|| said.to_string());
        }
        // 这一块不是你说的：接着往前找。
        y = from - 1;
    }
}

/// 每一处、几种高度：固定的那句话是不是这一句，它下面空一行，再往下就是整篇里的那几行。
#[test]
fn the_last_thing_you_said_stays_on_top_wherever_you_scroll() {
    let log = talk();
    let doc = whole_doc(&log, &|_| {});
    let mut seen = Vec::new();
    for h in [3, 4, 5, 20] {
        let mut v = View::new(SessionId(0));
        screen(&mut v, &log, 60, h as u16);
        for at in (0..=doc.len() - h).rev() {
            let rows = screen(&mut v, &log, 60, h as u16);
            let want = above(&doc, at).filter(|_| h >= 4 && at < doc.len() - h);
            let k = if want.is_some() { 2 } else { 0 };
            assert_eq!(rows[k..], doc[at + k..at + h], "高 {h}，从第 {at} 行起");
            if let Some(said) = want {
                assert_eq!(rows[..2], [format!("┃ {said}"), String::new()], "高 {h}，从第 {at} 行起");
                seen.push(said);
            }
            log.with(|s| v.scroll_src(s, -1));
        }
    }
    seen.dedup();
    // 定时触发、回报开的那一轮里还是更早的那一句。
    assert_eq!(seen[..5], ["第四句", "插一句😀", "第三句", "第二句，结尾是表情😀", "第一句"]);
}

/// 它的样子：竖线和字都是次要的颜色，一整行铺浅底，从输入框的左边铺到右边；换了竖线的图标跟着换。
#[test]
fn it_is_dim_on_a_shaded_row() {
    let _back = opt::Back;
    let log = talk();
    for (bar, w) in [("┃", 100), ("▌", 100), ("┃", 200), ("┃", 60), ("┃", 22)] {
        opt::ICON_USER_BAR.set(bar.chars().next().unwrap() as u32);
        let mut v = View::new(SessionId(0));
        screen(&mut v, &log, w, 20);
        log.with(|s| v.scroll_src(s, -10));
        let (g, mut scr) = (Geo::flush(w, 25), Screen::default());
        scr.reset(w, 20);
        log.with(|s| v.draw_src(s, &mut scr, &g, (0, 20), 0, &mut Line::new()));
        let raw = String::from_utf8(scr.pending()).unwrap();
        let first = raw.split("\x1b[1;1H").nth(1).unwrap().split("\x1b[2;1H").next().unwrap();
        let sgr = |s: Sty| {
            let mut out = Vec::new();
            theme::sgr(s, &mut out);
            String::from_utf8(out).unwrap()
        };
        let (dim, shade) = (sgr(Sty { bg: Bg::Shade, ..theme::DIM }), sgr(Sty { bg: Bg::Shade, ..theme::TEXT }));
        let blank = " ".repeat(g.box_w as usize - 2 - text::width("第四句"));
        let plain = " ".repeat(g.box_x as usize);
        let (before, after) = first.split_once(&format!("{dim}{bar} 第四句{shade}{blank}")).unwrap_or_else(|| panic!("{w} {first:?}"));
        assert!(before.ends_with(&plain) && !before.ends_with(&format!(" {plain}")) && !after.contains(&shade) && !after.starts_with(' '), "{w} {first:?}");
    }
}

/// 撤回了的那一句不算；跟着最新的时候没有。
#[test]
fn a_message_taken_back_is_not_the_one() {
    let mut log = talk();
    log.0.extend(turn("撤回的那一句", 9));
    let mut v = View::new(SessionId(0));
    let scrolled = |v: &mut View, log: &Log| {
        assert!(!screen(v, log, 60, 10)[0].starts_with('┃') && v.following());
        log.with(|s| v.scroll_src(s, -4));
        screen(v, log, 60, 10)[0].clone()
    };
    assert_eq!(scrolled(&mut v, &log), "┃ 撤回的那一句");
    let n = log.0.len();
    log.0[n - 3..].iter_mut().for_each(|l| *l = l.replacen(r#"{"k":""#, r#"{"k":"没有了-"#, 1));
    log.0.push(format!(r#"{{"k":"withdraw","skip":[[{},{n}]]}}"#, n - 3));
    log.2 += 1;
    assert_eq!(scrolled(&mut v, &log), "┃ 第四句");
    // 日志在外面改过：同一行写着别的话，照新的。
    let l = log.0.iter().position(|l| l.contains("第四句")).unwrap();
    log.0[l] = log.0[l].replace("第四句", "改过的第四句😀");
    log.2 += 1;
    log.with(|s| v.sync(s));
    v.bottom();
    assert_eq!(scrolled(&mut v, &log), "┃ 改过的第四句😀");
}

/// 开循环的那一句是敲的那一行，后面的每一次不算你说的。
#[test]
fn a_loop_is_the_line_that_was_typed() {
    let row = |more: &str| format!(r#"{{"k":"user","text":"<loop-wakeup id=\"t1\">\n看看\nCall schedule_wakeup to\n</loop-wakeup>\n"{more},"woke":"t1","pace":"dynamic","at":9000}}"#);
    let mut log = talk();
    log.0.extend([row(r#","typed":"/loop 看看，结尾是中文""#), asst("看过了"), END.into()]);
    for _ in 0..12 {
        log.0.extend([row(""), asst("又看过了"), END.into()]);
    }
    let mut v = View::new(SessionId(0));
    screen(&mut v, &log, 60, 10);
    log.with(|s| v.scroll_src(s, -4));
    assert_eq!(screen(&mut v, &log, 60, 10)[0], "┃ /loop 看看，结尾是中文");
    // 只读这一行开头的一块；话太长、敲的那一格落在这一块以外的，用交给模型的那一块里的话。
    let long = "很长的一句😀".repeat(3000);
    let l = log.0.iter().position(|l| l.contains("typed")).unwrap();
    log.0[l] = log.0[l].replace("看看\\n", &format!("{long}\\n")).replace("看看，结尾是中文", &long);
    log.2 += 1;
    log.with(|s| v.sync(s));
    v.bottom();
    log.with(|s| v.scroll_src(s, -4));
    let first = screen(&mut v, &log, 60, 10).swap_remove(0);
    assert!(first.starts_with("┃ 很长的一句😀很长的"), "{first}");
}

/// 点它：那句话的头一行到正文的第一行，固定的没有了。点它下面空的那一行没有用；还没重画又点一下和点一下一样。
#[test]
fn a_click_on_it_goes_back_to_what_you_said() {
    let log = talk();
    let mut v = View::new(SessionId(0));
    screen(&mut v, &log, 60, 20);
    log.with(|s| v.scroll_src(s, -14));
    let rows = screen(&mut v, &log, 60, 20);
    assert_eq!(rows[0], "┃ 第四句");
    log.with(|s| v.click_src(s, 1, 4));
    assert_eq!(screen(&mut v, &log, 60, 20), rows);
    log.with(|s| v.click_src(s, 0, 4));
    log.with(|s| v.click_src(s, 0, 4));
    let rows = screen(&mut v, &log, 60, 20);
    assert_eq!(rows[..5], ["┃", "┃ 第四句", "┃", "", "  第0段，结尾是中文😀"]);
    // 再往上一行就是上一轮；头一句在最上面，点得到。
    log.with(|s| v.scroll_src(s, -2));
    assert_eq!(screen(&mut v, &log, 60, 20)[0], "┃ 插一句😀");
    log.with(|s| v.scroll_src(s, -100));
    screen(&mut v, &log, 60, 20);
    log.with(|s| v.scroll_src(s, 9));
    assert_eq!(screen(&mut v, &log, 60, 20)[0], "┃ 第一句");
    log.with(|s| v.click_src(s, 0, 0));
    assert_eq!(screen(&mut v, &log, 60, 20)[..2], ["┃", "┃ 第一句"]);
}

/// 放不下的截断在字的边界上，正好用满这一行；很长的一句话只读开头一块。前面的空行、只有空白的行跳过去；
/// 开头一块全是空白的没有字可写，照平常画。
#[test]
fn a_long_message_is_cut_to_the_row_and_only_its_head_is_read() {
    let wide = "中文和表情😀混着abc，👨‍👩‍👧家人，".repeat(400);
    for (said, long) in [(wide.clone(), true), (format!("\n \n\u{1b}[31m{wide}"), true), ("\n\n\t 短的😀 \n第二行".into(), false)] {
        let mut lines = turn(&said, 0).to_vec();
        lines[1] = asst(&"一段，结尾是中文。\n\n".repeat(60));
        let log = Log(lines, false, 0);
        for w in 20..100 {
            let mut v = View::new(SessionId(0));
            screen(&mut v, &log, w, 20);
            log.with(|s| v.scroll_src(s, -40));
            HEADS.take();
            let row = screen(&mut v, &log, w, 20)[0].trim_start().to_string();
            let (got, cw) = (row.strip_prefix("┃ ").unwrap(), v.width as usize);
            assert!(HEADS.get().0 == 1 && HEADS.get().1 <= CHUNK, "{:?}", HEADS.get());
            if !long {
                assert_eq!(got, "短的😀");
                continue;
            }
            // 点它，马上画出来的是整句话，不是手里开头的那一块。
            log.with(|s| {
                painted(&mut v, s, &Geo::flush(w, 25), 20);
                v.pinned.0 = u32::MAX;
                painted(&mut v, s, &Geo::flush(w, 25), 20);
                v.click_src(s, 0, 0);
                painted(&mut v, s, &Geo::flush(w, 25), 20);
                assert!(v.items[0].h as usize > text::width(&wide) / cw, "只有 {} 行", v.items[0].h);
            });
            // 最后一个字放得下，再多一个就放不下。
            let kept = got.strip_suffix('…').unwrap();
            assert!(wide.starts_with(kept) && text::width(got) <= cw && text::width(got) + 2 >= cw.min(text::width(&wide)), "宽 {cw}：{got}");
        }
    }
    let mut lines = turn(&"\n".repeat(5000), 0).to_vec();
    lines[1] = asst(&"一段，结尾是中文。\n\n".repeat(60));
    let log = Log(lines, false, 0);
    let mut v = View::new(SessionId(0));
    screen(&mut v, &log, 60, 20);
    log.with(|s| v.scroll_src(s, -41));
    let rows = screen(&mut v, &log, 60, 20);
    assert!(rows.iter().all(|r| r.is_empty() || r == "  一段，结尾是中文。"), "{rows:?}");
}

/// 换到一句新的才读一次，照样画的、在同一轮里滚的不读；不在内存里的那一帧照平常画，下一帧有了就画上。日志的别的读一次也不多。
#[test]
fn it_is_read_once_for_each_message_and_never_waited_for() {
    let mut lines = Vec::new();
    (0..30).for_each(|i| lines.extend(turn(&format!("第 {i} 句😀"), 8)));
    let log = Log(lines, false, 0);
    let mut v = View::new(SessionId(0));
    HEADS.take();
    screen(&mut v, &log, 60, 20);
    assert_eq!(HEADS.get().0, 0, "跟着最新的时候不读");
    let mut tops = Vec::new();
    for _ in 0..100 {
        log.with(|s| v.scroll_src(s, -3));
        let row = screen(&mut v, &log, 60, 20)[0].clone();
        assert_eq!(screen(&mut v, &log, 60, 20)[0], row);
        tops.extend(row.strip_prefix("┃ 第").map(|_| row.clone()));
    }
    tops.dedup();
    assert!(tops.len() > 10 && HEADS.get().0 == tops.len(), "经过 {} 句，读了 {:?}", tops.len(), HEADS.get());
    // 往下滚回到没读过的一句，这时日志不在内存里：底下的两行照平常画，字没有丢。
    COLD.set(true);
    log.with(|s| v.scroll_src(s, 200));
    let (rows, t) = tally(|| screen(&mut v, &log, 60, 20));
    assert!(!v.following() && !rows[0].starts_with('┃') && v.cold, "{rows:?}");
    assert!(t.iter().all(|l| (v.drawn.iter()).any(|d| v.items[d.0 as usize].line as usize == l.0)), "只读画得到的几行：{t:?}");
    COLD.set(false);
    let warm = screen(&mut v, &log, 60, 20);
    assert!(warm[0].starts_with("┃ 第") && warm[1].is_empty() && warm[2..] == rows[2..] && !v.cold, "{warm:?}");
}

/// 日志在外面被截短了、这一行读不全：剩下多少字写多少，没有字就照平常画。不当成还在硬盘上，以后的每一帧也不再读。
#[test]
fn a_message_that_is_gone_from_the_log_is_not_asked_for_again() {
    let log = talk();
    let whole = log.0.iter().rfind(|l| l.contains("第四句")).unwrap();
    let text = whole.find("第四句").unwrap();
    for (left, want) in [(0, ""), (9, ""), (text, ""), (text + "第四".len(), "┃ 第四"), (whole.len(), "┃ 第四句")] {
        TORN.set(left);
        let mut v = View::new(SessionId(0));
        screen(&mut v, &log, 60, 20);
        log.with(|s| v.scroll_src(s, -7));
        HEADS.take();
        for _ in 0..3 {
            let rows = screen(&mut v, &log, 60, 20);
            assert!(!v.cold && if want.is_empty() { !rows[0].starts_with('┃') } else { rows[0] == want }, "剩 {left} 字节：{rows:?}");
        }
        assert!(HEADS.get().0 <= 2, "剩 {left} 字节，读了 {} 次", HEADS.get().0);
    }
}

/// 回答还在出的时候往上翻：固定的是这一轮的话，新到的字不挪动画面；回到底部就没有了。
#[test]
fn it_stays_while_the_answer_is_still_arriving() {
    let mut log = talk();
    log.0.push(turn("这一轮😀", 0)[0].clone());
    log.1 = true;
    let mut v = View::new(SessionId(0));
    SAID.set(String::new());
    screen(&mut v, &log, 60, 12);
    say(&mut v, &"出着的一段，结尾是中文。\n\n".repeat(20));
    // 停在回答的开头，上面就是这句话。
    let rows = screen(&mut v, &log, 60, 12);
    assert!(rows[..2] == ["┃ 这一轮😀", ""] && rows[2].contains("出着的一段"), "{rows:?}");
    log.with(|s| v.scroll_src(s, 5));
    let rows = screen(&mut v, &log, 60, 12);
    assert_eq!(rows[0], "┃ 这一轮😀");
    say(&mut v, &"又一段😀\n\n".repeat(9));
    assert_eq!(screen(&mut v, &log, 60, 12), rows);
    v.bottom();
    assert!(!screen(&mut v, &log, 60, 12)[0].starts_with('┃'));
}

/// 正在出的回答加上让给它的两行比正文区高，就停在回答的开头：开头在第三行。放得下的一直跟着最新的。
#[test]
fn an_answer_stops_at_its_start_when_it_does_not_fit_below_the_two_rows() {
    for n in 10..26 {
        let mut v = View::new(SessionId(0));
        let log = Log(vec![USER.to_string()], true, 0);
        SAID.set(String::new());
        screen(&mut v, &log, 60, 20);
        say(&mut v, &(0..n).map(|i| format!("- 第{i}项，结尾是中文😀\n")).collect::<String>());
        let rows = screen(&mut v, &log, 60, 20);
        assert_eq!((v.following(), rows[2].contains("第0项")), (n <= 18, n >= 18), "{n} 项：{rows:?}");
    }
}

/// 换了宽度、换了配置：视口里头一行看得见的内容那一条从第三行排起，来回换多少次都停在这一条上。
#[test]
fn changing_the_width_does_not_hide_the_first_row_or_drift() {
    let log = talk();
    let mut v = View::new(SessionId(0));
    screen(&mut v, &log, 60, 20);
    log.with(|s| v.scroll_src(s, -20));
    screen(&mut v, &log, 60, 20);
    let item = v.drawn[2].0;
    for w in [40, 60, 33, 90, 61, 60].repeat(4) {
        assert_eq!(screen(&mut v, &log, w, 20)[2].trim_start(), "第0段，结尾是中文😀");
        assert_eq!(v.drawn[2], (item, 0, 0));
    }
    log.with(|s| v.relay(s));
    screen(&mut v, &log, 60, 20);
    assert_eq!(v.drawn[2], (item, 0, 0));
    // 换宽度以前又滚走了、还没有画：照滚到的地方。
    log.with(|s| v.scroll_src(s, -100));
    let rows = screen(&mut v, &log, 50, 20);
    assert_eq!((v.top, rows[1].as_str()), (Some((0, 0)), "┃ 第一句"));
}

/// 正文区矮到没有固定的那句话：换宽度照旧回到画面第一行那一条的开头，不往下跳过一两条。
#[test]
fn changing_the_width_of_a_short_window_stays_on_the_item_at_its_top() {
    let log = talk();
    for h in 1..PIN_MIN {
        for up in 1..60 {
            let mut v = View::new(SessionId(0));
            screen(&mut v, &log, 60, h);
            log.with(|s| v.scroll_src(s, -up));
            screen(&mut v, &log, 60, h);
            let top = v.top.unwrap().0;
            screen(&mut v, &log, 40, h);
            assert_eq!(v.top, Some((top, 0)), "{h} 行，往上滚了 {up} 行");
            // 滚了还没有画就换宽度：照滚到的那一条。
            log.with(|s| v.scroll_src(s, -1));
            let top = v.top.unwrap().0;
            screen(&mut v, &log, 60, h);
            assert_eq!(v.top, Some((top, 0)), "{h} 行，往上滚了 {up} 行，再滚一行");
        }
    }
}

/// 一页翻一整屏的时候，被它盖住的两行在下一页看得到：从底翻到顶，再翻回底，一行也不漏。
#[test]
fn paging_by_a_whole_screen_misses_no_row() {
    let _back = opt::Back;
    opt::PAGE_PERCENT.set(100);
    let log = talk();
    let doc = whole_doc(&log, &|_| {});
    let mut v = View::new(SessionId(0));
    screen(&mut v, &log, 60, 20);
    let mut at = doc.len() - 20;
    for up in [true, false] {
        let mut seen = std::collections::BTreeSet::new();
        loop {
            screen(&mut v, &log, 60, 20);
            seen.extend((0..20).filter(|&y| y > 1 || v.drawn[0].2 != 1).map(|y| at + y));
            if at == if up { 0 } else { doc.len() - 20 } {
                break;
            }
            let by = v.page() as usize;
            log.with(|s| v.scroll_src(s, if up { -(by as isize) } else { by as isize }));
            at = if up { at.saturating_sub(by) } else { (at + by).min(doc.len() - 20) };
        }
        assert!(seen.into_iter().eq(0..doc.len()));
    }
}

/// 滚进展开的段里，它收成一行概要：概要行到第三行，头两行是固定的那句话；概要和它下面的不到一屏，就跟着最新的，不为让两行停住。
#[test]
fn a_run_that_folds_under_the_viewport_leaves_room_or_follows() {
    let mut last = [0; 2];
    for n in 1..30 {
        let mut lines = long_turn(40);
        lines.extend([asst(&"一段，结尾是中文😀\n\n".repeat(n)), END.into()]);
        let log = Log(lines, false, 0);
        let doc = whole_doc(&log, &|_| {});
        let at = doc.iter().position(|r| r.starts_with("  Ran 40 commands")).unwrap();
        let mut v = View::new(SessionId(0));
        screen(&mut v, &log, 60, 20);
        v.items[1].flags |= EXPANDED;
        v.touch(1, 2);
        v.top = Some((1, 90));
        screen(&mut v, &log, 60, 20);
        v.items[1].flags &= !EXPANDED;
        v.touch(1, 2);
        let rows = screen(&mut v, &log, 60, 20);
        let (follow, k) = (at + 20 >= doc.len(), doc.len().min(20));
        assert_eq!(v.following(), follow, "{n} 段");
        if follow {
            assert_eq!(rows[..k], doc[doc.len() - k..], "{n} 段");
        } else {
            assert_eq!((&rows[..2], &rows[2..]), (&["┃ 你好".to_string(), String::new()][..], &doc[at..at + 18]), "{n} 段");
        }
        last[follow as usize] += 1;
    }
    assert!(last[0] > 5 && last[1] > 5, "{last:?}");
}

/// 跟着最新的时候点了画在头两行的一步：它的标题让到第三行，不被固定的那句话盖住。
#[test]
fn a_step_opened_on_the_first_rows_keeps_its_title_in_view() {
    let log = Log(long_turn(30), true, 0);
    for want in [0, 1] {
        let mut v = View::new(SessionId(0));
        // 换着高度，让一步的标题正好落在这一行。
        let h = (10..30).find(|&h| screen(&mut v, &log, 60, h)[want].starts_with("  $ 第")).unwrap();
        let title = screen(&mut v, &log, 60, h)[want].clone();
        assert!(v.following());
        log.with(|s| v.click_src(s, want as u16, 4));
        let rows = screen(&mut v, &log, 60, h);
        assert!(rows[0] == "┃ 你好" && rows[1].is_empty() && rows[2] == title, "{rows:?}");
        assert!(rows[4].starts_with("    echo 第"), "{rows:?}");
    }
}
