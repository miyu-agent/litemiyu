//! 时间线的样子照旧版的几处：展开的段概要行下面的竖线，命令的预览折行，看图写宽高。
use super::*;

/// 展开了的整篇，第 `open` 步点开着（0 是没有）；另起一个界面排的。
fn spread(log: &Log, w: u16, open: u16) -> Vec<String> {
    let mut v = View::new(SessionId(0));
    log.with(|s| v.sync(s));
    v.items[1].flags |= EXPANDED;
    v.items[1].open = open;
    let mut rows = screen(&mut v, log, w, 2000);
    rows.truncate(rows.iter().rposition(|r| !r.is_empty()).map_or(0, |i| i + 1));
    rows
}

/// 上一帧里画着第 1 条的 `hit` 的头一行。
fn y_of(v: &View, hit: u16) -> Option<u16> {
    v.drawn.iter().position(|d| (d.0, d.2) == (1, hit)).map(|y| y as u16)
}

/// 展开走完的段：概要行和第一步之间也有一根竖线，只有一步的也有；还没走完的段没有概要，第一步上面没有。每一步都点得开、合得上，标题
/// 留在原处（点开以后一屏露不全的不留，见 [`an_opened_block_is_moved_up_until_all_of_it_shows`]），滚到哪都和另起一个界面排的一样；跳回一句话，停的地方也对。
#[test]
fn a_line_joins_the_summary_to_the_first_step() {
    for w in [60, 22] {
        let one = Log(vec![USER.into(), TOOL_ONLY.into(), TOOL2.into(), ANSWER.into(), END.into()], false, 0);
        let rows = spread(&one, w, 0);
        let y = rows.iter().position(|r| r.contains("Used 1 tool")).unwrap();
        assert_eq!((rows[y + 1].as_str(), rows[y + 2].starts_with("  ✗ 查看")), ("  │", true), "{w} {rows:?}");
        let mut v = View::new(SessionId(0));
        let running = Log(one.0[..2].to_vec(), true, 0);
        let rows = screen(&mut v, &running, w, 20);
        assert!(!rows.contains(&"  │".to_string()) && rows.iter().any(|r| r.contains("⚙ 查看")), "{w} {rows:?}");

        let mut lines = long_turn(12);
        lines.extend([ANSWER.into(), END.into()]);
        lines.extend([USER.replace("你好", "再问一句😀"), ANSWER.into(), END.into()]);
        let log = Log(lines, false, 0);
        let mut v = View::new(SessionId(0));
        screen(&mut v, &log, w, 30);
        log.with(|s| v.scroll_src(s, -100_000));
        screen(&mut v, &log, w, 30);
        let sum = y_of(&v, 1).unwrap();
        log.with(|s| v.click_src(s, sum, 0));
        let (rows, doc) = (screen(&mut v, &log, w, 30), spread(&log, w, 0));
        assert_eq!((&rows[..], rows[sum as usize + 1].as_str()), (&doc[..30], "  │"), "{w}");
        assert_eq!(v.items[1].h as usize, doc.iter().position(|r| r == "  好了。").unwrap() - sum as usize - 1, "{w}");
        let line = steps_laid(&v).rows[1].clone();
        assert!(line.lead == DECOR && line.spans.iter().all(|s| s.1 == theme::DIM), "{line:?}");
        // 一步一步往下点：点开、合上，标题都留在原来的那一行；画面是整篇里接着的那一截。
        let mut seen = 0;
        for step in 1..=v.items[1].n {
            if y_of(&v, step + 1).is_none_or(|y| y < 2) {
                break;
            }
            for open in [step, 0] {
                let y = y_of(&v, step + 1).unwrap();
                log.with(|s| v.click_src(s, y, 2));
                let (rows, doc) = (screen(&mut v, &log, w, 30), spread(&log, w, open));
                let end = v.drawn.iter().rposition(|d| (d.0, d.2) == (1, step + 1)).unwrap();
                assert!(v.items[1].open == open && (y_of(&v, step + 1) == Some(y) || open > 0 && end == 29), "宽 {w}，第 {step} 步");
                assert_eq!(v.items[1].h as usize, doc.iter().position(|r| r == "  好了。").unwrap() - 6, "宽 {w}，第 {step} 步");
                assert!(doc.windows(28).any(|d| d == &rows[2..]), "宽 {w}，第 {step} 步 {rows:?}");
                seen += 1;
            }
            log.with(|s| v.scroll_src(s, 2));
            screen(&mut v, &log, w, 30);
        }
        assert!(seen >= 8, "{seen}");
        // 跳到后面那句话（`/jump` 做的就是这两步）：后面不满一屏，停在底部；再跳回头一句。
        let doc = spread(&log, w, 0);
        let last = v.items.iter().rposition(|it| it.kind == Kind::User).unwrap() as u32;
        for (to, at) in [(last, doc.len() - 30), (0, 0)] {
            v.top = Some((to, (to > 0) as u16));
            log.with(|s| v.scroll_src(s, 0));
            assert_eq!(screen(&mut v, &log, w, 30), doc[at..at + 30], "宽 {w}，第 {to} 条");
        }
    }
}

/// 只看了一张图的那次请求（没有思考）。
const TOOL_ONLY: &str = r#"{"k":"assistant","calls":[{"id":"c2","name":"view","args":"{\"path\":\"/w/图😀.png\"}"}],"usage":{"input":1000,"output":200},"model":"供应/模型","first":500,"ms":2500,"at":4000}"#;

/// 命令的一行放不下就折行，折出来的也算在十行里，再多的写省略了几行；正在写、正在跑、跑完了都一样，和点开看到的头几行也一样。折下来的行
/// 记着是接着上一行的（复制的时候接回去），宽窄都是。
#[test]
fn a_long_command_line_is_folded_in_the_preview() {
    let _shown = opt::previews();
    let line = "cd /工作/目录 && cargo build --release && echo 一条命令写了很长很长，后面的几条也要看得到😀 && ".repeat(3);
    for w in [120u16, 60, 22] {
        for cmd in [format!("{line}true\n第二行，结尾是表情😀"), line.repeat(12), "ls 😀".to_string()] {
            let ask = ASK.replace("ls -la\\\\necho 完", &esc(&esc(&cmd)));
            assert!(ask != ASK);
            let (width, mut wrap, mut want) = (Geo::flush(w, 45).cw as usize - 2, Vec::new(), Vec::new());
            for l in cmd.split('\n') {
                text::wrap(l, width, &mut wrap);
                want.extend(wrap.iter().map(|&(a, b)| (a > 0, l[a as usize..b as usize].trim_end().to_string())));
            }
            while want.last().is_some_and(|r| r.1.is_empty()) {
                want.pop();
            }
            let more = want.len().saturating_sub(PREVIEW);
            // 屏上第 `hit` 块里标题下面的几行；末一行写省略了几行的，拿出那个数。
            let look = |v: &View, hit: u16| {
                let l = steps_laid(v);
                let mut rows: Vec<(bool, String)> = (0..l.rows.len()).filter(|&k| l.meta[k].hit == hit).skip(1).map(|k| (l.rows[k].joined, l.rows[k].text.trim_end().to_string())).collect();
                assert!(rows.iter().all(|r| text::width(&r.1) <= width + 2), "{w} {rows:?}");
                let said = rows.pop_if(|r| r.1.starts_with('⋮')).map_or(0, |r| r.1.chars().filter(char::is_ascii_digit).collect::<String>().parse().unwrap());
                (rows.into_iter().map(|r| (r.0, r.1.strip_prefix("│ ").unwrap().to_string())).collect::<Vec<_>>(), said)
            };
            // 跑着的、走完了展开的（思考是第 1 步，命令是第 2 步）。
            let mut log = Log(vec![USER.into(), ask.clone()], true, 0);
            let mut v = View::new(SessionId(0));
            screen(&mut v, &log, w, 60);
            assert_eq!(look(&v, 3), (want[..want.len().min(PREVIEW)].to_vec(), more), "宽 {w}，跑着");
            log.0.extend([TOOL1.into(), TOOL2.into(), ANSWER.into(), END.into()]);
            log.1 = false;
            let mut v = View::new(SessionId(0));
            log.with(|s| v.sync(s));
            v.items[1].flags |= EXPANDED;
            screen(&mut v, &log, w, 60);
            assert_eq!(look(&v, 3), (want[..want.len().min(PREVIEW)].to_vec(), more), "宽 {w}，走完了");
            // 点开：头几行就是预览的那几行。
            let y = y_of(&v, 3).unwrap();
            log.with(|s| v.click_src(s, y, 2));
            log.with(|s| v.lay(s, 1, (0, UNK - 1)));
            let l = steps_laid(&v);
            let opened: Vec<&str> = (0..l.rows.len()).filter(|&k| l.meta[k].hit == 3).skip(2).map(|k| l.rows[k].text.trim()).collect();
            assert_eq!(opened[..want.len()], want.iter().map(|r| r.1.as_str()).collect::<Vec<_>>()[..], "宽 {w}，点开");
            // 正在写的：到了多少折多少。
            let log = Log(vec![USER.into()], true, 0);
            let mut v = View::new(SessionId(0));
            screen(&mut v, &log, w, 60);
            let part = &cmd[..keep(&cmd, 700)];
            call(&mut v, "1/c1", "shell", &format!(r#"{{"description":"长","command":"{}"#, esc(part)));
            screen(&mut v, &log, w, 60);
            let mut want = Vec::new();
            for l in part.split('\n') {
                text::wrap(l, width, &mut wrap);
                want.extend(wrap.iter().map(|&(a, b)| (a > 0, l[a as usize..b as usize].trim_end().to_string())));
            }
            let more = want.len().saturating_sub(PREVIEW);
            want.truncate(PREVIEW);
            assert_eq!(look(&v, 2), (want, more), "宽 {w}，正在写");
        }
    }
}

/// 正在写的命令很长：界面只看它开头的一截，收满以后再来的画出来不变，不重画，也不再向核心读。点开着的也一样；窗口宽了要看得更多的接着画。
/// 几个调用的参数交错着来，前面那个没有收满的照旧画。写进日志以后照整条数省略了几行。
#[test]
fn a_command_past_what_is_looked_at_is_not_folded_again() {
    let _shown = opt::previews();
    let cmd = "echo 一条命令写了很长很长，后面的几条也要看得到😀 && cargo build --release\n".repeat(90);
    let said = format!(r#"{{"description":"长命令😀","command":"{}"}}"#, esc(&cmd));
    let raw: Vec<char> = said.chars().collect();
    assert!(said.len() > 2 * KEEP_MAX);
    // 命令那一步：从标题起到省略了几行为止。标题前面是转圈的还是 `$`，不比。
    let step = |rows: &[String]| {
        let at = rows.iter().position(|r| r.contains("长命令😀")).unwrap();
        let n = rows[at..].iter().position(|r| r.contains('⋮')).unwrap();
        rows[at..=at + n].iter().map(|r| r[r.find("长命令").unwrap_or(0)..].to_string()).collect::<Vec<_>>()
    };
    for w in [120u16, 60, 22] {
        for open in [false, true] {
            let mut log = Log(vec![USER.into()], true, 0);
            let mut v = View::new(SessionId(0));
            screen(&mut v, &log, w, 40);
            think(&mut v, "想");
            call(&mut v, "1/c1", "shell", "");
            screen(&mut v, &log, w, 40);
            if open {
                let y = y_of(&v, 3).unwrap();
                log.with(|s| v.click_src(s, y, 2));
            }
            let (mut sent, mut still, mut rows) = (0, 0, Vec::new());
            for piece in raw.chunks(200) {
                let piece: String = piece.iter().collect();
                let had = sent;
                sent += piece.len();
                let redraw = tool_up(&mut v, "1/c1", ToolStatus::InProgress, None, Some(&piece), None);
                assert_eq!(redraw, had < KEEP_MAX, "宽 {w}，到了 {had}");
                CALL_READS.set(0);
                let now = screen(&mut v, &log, w, 40);
                assert_eq!(CALL_READS.get() > 0, redraw, "宽 {w}，到了 {had}");
                if !redraw {
                    // 没有重画的，重排一遍也还是这样。
                    v.touch_seg();
                    assert_eq!((&now, &screen(&mut v, &log, w, 40)), (&rows, &rows), "宽 {w}，到了 {had}");
                    still += 1;
                }
                rows = now;
            }
            assert!(still > 5);
            if open {
                continue;
            }
            // 写进日志：和从日志打开的一样，省略的行数是整条的。
            let live = step(&rows);
            let [desc, rest] = [r#"{\"desc"#, r#"],"usage"#].map(|s| ASK.find(s).unwrap());
            log.0.push([&ASK[..desc], &esc(&said), r#""}"#, &ASK[rest..]].concat());
            let mut fresh = View::new(SessionId(0));
            let want = step(&screen(&mut fresh, &log, w, 40));
            assert_ne!(want, live, "宽 {w}");
            assert_eq!(step(&screen(&mut v, &log, w, 40)), want, "宽 {w}，写进日志");
        }
    }
    // 窗口很宽，要看的比 4 kB 多：变宽、变窄以后照新的宽度算。
    let log = Log(vec![USER.into()], true, 0);
    let mut v = View::new(SessionId(0));
    screen(&mut v, &log, 100, 40);
    call(&mut v, "1/c1", "shell", &said[..keep(&said, KEEP_MAX + 100)]);
    let more = |v: &mut View| tool_up(v, "1/c1", ToolStatus::InProgress, None, Some("再来一截"), None);
    assert!(!more(&mut v));
    screen(&mut v, &log, 700, 40);
    assert!(more(&mut v));
    screen(&mut v, &log, 100, 40);
    assert!(!more(&mut v));
    // 又来一个调用，从头数；前面那个的参数后到的，照旧画。
    call(&mut v, "1/c2", "shell", r#"{"description":"第二条","command":"ls"#);
    for (id, redraw) in [("1/c1", true), ("1/c2", true), ("1/c2", false), ("1/c1", true), ("1/c2", false)] {
        let delta = Some(&said[..keep(&said, KEEP_MAX)]);
        assert_eq!(v.update(&Update::ToolCallUpdate { id, status: ToolStatus::InProgress, title: None, raw_input: None, delta, text: None }).0, redraw, "{id}");
    }
}

/// 压缩完的那一行：等过摘要的后面写等了多久；没有等的（0，或者没有这一格）不写。放不下就截掉，分隔符照配置里的。
#[test]
fn a_compaction_that_waited_says_how_long() {
    let _back = opt::Back;
    let row = |more: &str| format!(r#"{{"k":"compact","upto":1,"trigger":"auto","list":1,"summary":"摘要里写着 \"ms\":9 和表情😀"{more},"before":83642,"after":82500,"at":9000}}"#);
    let said = |log: &Log, w: u16| screen(&mut View::new(SessionId(0)), log, w, 30).into_iter().find(|r| r.contains('●')).unwrap();
    let usage = r#","usage":{"input":80000,"output":1200,"cache_read":0,"cache_write":0}"#;
    for (ms, want) in [("", ""), (r#","ms":0"#, ""), (r#","ms":4660"#, " · 4.7s"), (r#","ms":81000"#, " · 1m 21s")] {
        for usage in [usage, ""] {
            let log = Log(vec![USER.into(), row(&format!("{usage}{ms}"))], false, 0);
            assert_eq!(said(&log, 80), format!("  ● 上下文已压缩：83.6k → 82.5k token{want}"));
            assert!(text::width(&said(&log, 30)) <= 30 && !said(&log, 30).contains("4.7s"));
        }
    }
    assert_eq!(opt::config(&[("icon.separator", "／"), ("ui.language", "en")]), []);
    let log = Log(vec![USER.into(), row(r#","ms":4660"#)], false, 0);
    assert_eq!(said(&log, 80), "  ● Context compacted: 83.6k → 82.5k tokens／4.7s");
}

/// 看完的是图片，标题后面写它的宽和高：放不下的时候截的是路径，窄得连它也放不下就不写。这两个数从日志行尾的一小块里读，标题要画出来的
/// 才读，不变的一帧不读。文件、没看成的、还没看完的、写坏了的都不写。旧版写的那一行也认。
#[test]
fn a_picture_says_how_large_it_is() {
    let ask = |k: usize| format!(r#"{{"k":"assistant","calls":[{{"id":"v{k}","name":"view","args":"{{\"path\":\"/工作/第{k}张图，路径很长结尾是表情😀.png\"}}"}}],"model":"m","at":{}}}"#, 2000 + k);
    let done = |k: usize, ok: bool, more: &str| format!(r#"{{"k":"tool","id":"v{k}","name":"view","ok":{ok},"output":"图里写着 \",\"width\":7,\"height\":8"{more},"at":{}}}"#, 2001 + k);
    let ours = r#","images":[{"type":"image/png","path":"/工作/图😀.png","width":1920,"height":1080,"size":68,"blob":"ab12"}]"#;
    let theirs = r#","images":[{"blob":"ab12","type":"image/png","width":64,"height":32}]"#;
    let lines = vec![USER.into(), ask(1), done(1, true, ours), ask(2), done(2, true, theirs), ask(3), done(3, true, ""), ask(4), done(4, false, ""), ask(5), done(5, true, r#","images":[{"width":"宽"}]"#), ask(6)];
    let log = Log(lines, true, 0);
    let titles = |rows: &[String]| rows.iter().filter(|r| r.contains("查")).map(|r| r.trim_start_matches(['⠋', ' ']).to_string()).collect::<Vec<_>>();
    let mut v = View::new(SessionId(0));
    let whole = |k: usize| format!("/工作/第{k}张图，路径很长结尾是表情😀.png");
    let rows = titles(&screen(&mut v, &log, 100, 30));
    assert_eq!(rows, [
        format!("⚙ 查看 · {} · 图片 1920×1080", whole(1)),
        format!("⚙ 查看 · {} · 图片 64×32", whole(2)),
        format!("⚙ 查看 · {}", whole(3)),
        format!("✗ 查看 · {}", whole(4)),
        format!("⚙ 查看 · {}", whole(5)),
        format!("⚙ 查看 · {}", whole(6)),
    ]);
    for w in [60u16, 40, 22] {
        let mut v = View::new(SessionId(0));
        let rows = titles(&screen(&mut v, &log, w, 30));
        assert!(rows.iter().all(|r| text::width(r) <= Geo::flush(w, 35).cw as usize), "{rows:?}");
        assert!(rows[0].ends_with(if w == 22 { "/第…" } else { "… · 图片 1920×1080" }) && rows[1].ends_with("… · 图片 64×32"), "宽 {w} {rows:?}");
        assert!(!rows[2..].iter().any(|r| r.contains("图片")), "宽 {w} {rows:?}");
        let ((), reads) = tally(|| {
            screen(&mut v, &log, w, 30);
        });
        assert_eq!(bytes_of(&reads), 0, "不变的一帧读了日志 {reads:?}");
    }
    // 很长的一段里只有画出来的几张去读：数行数、滚过去的都不读。
    let mut lines: Vec<String> = vec![USER.into()];
    let long = "字".repeat(3000);
    lines.extend((0..200).flat_map(|k| [ask(k), done(k, true, &format!(r#","长":"{long}"{ours}"#))]));
    lines.extend([ANSWER.into(), END.into()]);
    let log = Log(lines, false, 0);
    let mut v = View::new(SessionId(0));
    let rows = screen(&mut v, &log, 60, 30);
    let y = rows.iter().position(|r| r.contains("Used 200 tools")).unwrap();
    let ((), reads) = tally(|| {
        log.with(|s| v.click_src(s, y as u16, 0));
        screen(&mut v, &log, 60, 30);
    });
    let of: Vec<_> = reads.iter().filter(|r| r.0 % 2 == 0 && r.0 < 400).collect();
    assert!((10..=20).contains(&of.len()) && of.iter().all(|r| (r.1, r.2) == (1, TAIL_READ)), "{of:?}");
}

/// 点开以后底下多出来的还没看过：「跳转到底部」和来了新的回答一样亮着，跟着最新的时候点开、往上翻过以后点开都是。合上的不让它亮，点开以后
/// 一屏仍然放得下的也不亮，回到底部以后不再亮。
#[test]
fn what_an_opened_step_pushes_down_lights_the_jump_hint() {
    let mut lines = long_turn(12);
    lines.extend([ANSWER.into(), END.into()]);
    let log = Log(lines, false, 0);
    for w in [60, 22] {
        let mut v = View::new(SessionId(0));
        let click = |v: &mut View, y: u16| {
            log.with(|s| v.click_src(s, y, 2));
            screen(v, &log, w, 30);
        };
        let scroll = |v: &mut View, by: isize| {
            log.with(|s| v.scroll_src(s, by));
            screen(v, &log, w, 30);
        };
        screen(&mut v, &log, w, 30);
        assert!(v.following() && !v.fresh);
        let sum = y_of(&v, 1).unwrap();
        click(&mut v, sum);
        assert_eq!((v.following(), v.fresh), (false, true), "{w} 展开概要");
        for _ in 0..3 {
            scroll(&mut v, 100_000);
            assert_eq!((v.following(), v.fresh), (true, false), "{w} 回到底部");
            scroll(&mut v, -12);
            assert_eq!((v.following(), v.fresh), (false, false), "{w} 往上翻");
            // 露着标题的最后一步：点开，亮；回到底部再翻上来，合上，不亮。
            let hit = (2..=UNK).rev().find(|&hit| y_of(&v, hit).is_some_and(|y| y >= 2)).unwrap();
            let y = y_of(&v, hit).unwrap();
            click(&mut v, y);
            assert_eq!((v.items[1].open, v.following(), v.fresh), (hit - 1, false, true), "{w} 点开第 {} 步", hit - 1);
            scroll(&mut v, 100_000);
            scroll(&mut v, -12);
            let y = v.drawn.iter().position(|d| d.0 == 1 && d.2 == hit).unwrap() as u16;
            click(&mut v, y);
            assert_eq!((v.items[1].open, v.fresh), (0, false), "{w} 合上第 {} 步", hit - 1);
        }
        // 一屏放得下的。
        let log = whole();
        let mut v = View::new(SessionId(0));
        for hit in [1, 2, 3] {
            screen(&mut v, &log, w, 60);
            let y = y_of(&v, hit).unwrap();
            log.with(|s| v.click_src(s, y, 2));
            assert_eq!((v.following(), v.fresh), (true, false), "{w} {hit}");
        }
    }
}

/// 出错的一步点开以后，命令和输出也是出错的颜色，和标题一样；没有出错的、思考、后台命令的回报不是。
#[test]
fn an_opened_step_that_failed_stays_red() {
    let mut lines = long_turn(6);
    lines.extend([ANSWER.into(), END.into()]);
    let log = Log(lines, false, 0);
    for w in [60, 22] {
        let (mut bad, mut steps) = (0, 0);
        for step in 1.. {
            let mut v = View::new(SessionId(0));
            log.with(|s| v.sync(s));
            v.items[1].flags |= EXPANDED;
            v.items[1].open = step;
            screen(&mut v, &log, w, 2000);
            let l = steps_laid(&v);
            let block: Vec<&Line> = (0..l.rows.len()).filter(|&k| l.meta[k].hit == step + 1).map(|k| &l.rows[k]).collect();
            let Some((title, rest)) = block.split_first() else { break };
            assert!(rest.len() >= 3, "{w} {step}");
            let role = match title.text.chars().next().unwrap() {
                '✗' => Role::Error,
                '✳' => Role::Thought,
                _ => Role::Text,
            };
            assert!(rest.iter().flat_map(|r| &r.spans).all(|s| s.1.role == role), "{w} {step} {}", title.text);
            (bad, steps) = (bad + (role == Role::Error) as u32, steps + 1);
        }
        // 每一次请求想一段、跑一条命令，第 1、5 次多看一张图：两张都没看成，第 4 条命令也没成。
        assert_eq!((bad, steps), (3, 14), "{w}");
    }
}

/// 点开的一步往下露不全的，往上推到整块露出来；比一屏还长的推到标题在固定的那句话下面（第三行）为止。露得全的、合上的、展开概要的，
/// 标题和概要都留在原处。每一种高度、每一步、标题在屏上的每一处都试，画出来的就是整篇里该露的那一截。
#[test]
fn an_opened_block_is_moved_up_until_all_of_it_shows() {
    let mut lines = long_turn(6);
    lines.extend([ANSWER.into(), END.into()]);
    lines.extend([USER.replace("你好", "再问一句😀"), asst(&"一段回答，结尾是中文😀\n\n".repeat(30)), END.into()]);
    let log = Log(lines, false, 0);
    // 推了多少次：推到整块露出来的、推到顶的、没有推的。
    let mut seen = [0; 3];
    for (w, h) in [(60u16, 30u16), (60, 9), (22, 24), (22, 3)] {
        let shut = spread(&log, w, 0);
        for step in 1..=14u16 {
            let mut big = View::new(SessionId(0));
            log.with(|s| big.sync(s));
            (big.items[1].flags, big.items[1].open) = (big.items[1].flags | EXPANDED, step);
            let doc = {
                let mut rows = screen(&mut big, &log, w, 2000);
                rows.truncate(rows.iter().rposition(|r| !r.is_empty()).unwrap() + 1);
                rows
            };
            let (title, end) = (y_of(&big, step + 1).unwrap() as usize, big.drawn.iter().rposition(|d| (d.0, d.2) == (1, step + 1)).unwrap() + 1);
            assert!(end - title >= 4 && shut[title] == doc[title], "宽 {w}，第 {step} 步");
            for y in [2, 3, h / 2, h - 2, h - 1] {
                let lead = if h < PIN_MIN { 0 } else { PIN_ROWS as usize };
                let (y, h) = (y as usize, h as usize);
                if y < lead || y >= h || y > title {
                    continue;
                }
                let mut v = View::new(SessionId(0));
                log.with(|s| v.sync(s));
                v.items[1].flags |= EXPANDED;
                screen(&mut v, &log, w, h as u16);
                log.with(|s| {
                    v.top = Some((0, 0));
                    v.scroll_src(s, title as isize - y as isize);
                });
                assert_eq!(screen(&mut v, &log, w, h as u16)[y], shut[title], "宽 {w} 高 {h}，第 {step} 步在第 {y} 行");
                log.with(|s| v.click_src(s, y as u16, 2));
                let rows = screen(&mut v, &log, w, h as u16);
                let at = y.min(h.saturating_sub(end - title)).max(lead);
                assert_eq!(rows[lead..], doc[title - at + lead..title - at + h], "宽 {w} 高 {h}，第 {step} 步在第 {y} 行");
                seen[if at == y { 2 } else if at == lead { 1 } else { 0 }] += 1;
                // 合上：标题就在现在的地方。
                log.with(|s| v.click_src(s, at as u16, 2));
                let rows = screen(&mut v, &log, w, h as u16);
                assert_eq!(rows[lead..], shut[title - at + lead..title - at + h], "合上：宽 {w} 高 {h}，第 {step} 步在第 {at} 行");
            }
        }
    }
    assert!(seen.iter().all(|&n| n >= 10), "{seen:?}");
    // 靠近底部的概要行：展开以后留在原处，露不全也不推。
    let log = Log(log.0[..log.0.len() - 3].to_vec(), false, 0);
    let mut v = View::new(SessionId(0));
    screen(&mut v, &log, 60, 8);
    let y = y_of(&v, 1).unwrap();
    log.with(|s| v.click_src(s, y, 0));
    let rows = screen(&mut v, &log, 60, 8);
    assert!(y_of(&v, 1) == Some(y) && rows[y as usize].contains("Ran 6 commands"), "{rows:?}");
}

/// 点的那一步在上一帧以后没有了（请求断了，没收全的调用扔掉）：不出错，画面和从头排的一样。
#[test]
fn a_click_on_a_step_that_is_gone_by_then_does_no_harm() {
    let _shown = opt::previews();
    let mut log = Log(vec![USER.to_string()], true, 0);
    let mut v = View::new(SessionId(0));
    screen(&mut v, &log, 60, 20);
    think(&mut v, "想到一半😀");
    call(&mut v, "1/c1", "shell", "{\"command\":\"echo 一😀\\necho 二\\necho 三");
    let rows = screen(&mut v, &log, 60, 20);
    let y = v.drawn.iter().rposition(|d| d.2 == 3).unwrap();
    assert!(rows[y].contains("echo 三"), "{rows:?}");
    v.update(&Update::TurnMeta { model: "m", ms: 2, usage: spent(1, 1, 0), first_ms: 1 });
    log.0.push(r#"{"k":"assistant","reasoning":"想到一半😀","usage":{"input":1,"output":1,"cache_read":0,"cache_write":0},"model":"m","first":1,"ms":2,"at":6400}"#.into());
    v.update(&Update::Retry { attempt: 1, limit: 8, wait_ms: 1000, message: "断了" });
    PENDING.with_borrow_mut(|p| p.clear());
    log.with(|s| {
        v.sync(s);
        v.click_src(s, y as u16, 2);
    });
    let rows = screen(&mut v, &log, 60, 20);
    assert!(rows.iter().any(|r| r.contains("已思考")) && !rows.iter().any(|r| r.contains("echo")), "{rows:?}");
}

/// 你打断的一步不算出错：标题、图标、后面那根竖线都是平常的颜色，概要里不数它；真的出错的照旧。
#[test]
fn a_step_you_interrupted_is_not_an_error() {
    let tool = |line: &str, more: &str| line.replace(r#""ok":true"#, r#""ok":false"#).replacen(r#","at":"#, &format!(r#"{more},"at":"#), 1);
    for (first, second, errs) in [("", "", 2), (r#","cancelled":true"#, r#","cancelled":true"#, 0), ("", r#","cancelled":true"#, 1), (r#","cancelled":true"#, r#","cancelled":false"#, 1)] {
        let log = Log(vec![USER.into(), ASK.into(), tool(TOOL1, first), tool(TOOL2, second), r#"{"k":"end","reason":"interrupted","at":6000}"#.into()], false, 0);
        for w in [100, 60, 30] {
            let rows = spread(&log, w, 0);
            let sum = rows.iter().find(|r| r.contains("1 command") || r.contains("列目录")).unwrap();
            assert!(w < 60 || sum.contains(&format!(" {errs} err")) == (errs > 0) && sum.contains(" err") == (errs > 0), "{w} {sum}");
            let mut v = View::new(SessionId(0));
            log.with(|s| v.sync(s));
            v.items[1].flags |= EXPANDED;
            screen(&mut v, &log, w, 60);
            let l = steps_laid(&v);
            for (hit, more, icon) in [(3, first, '$'), (4, second, '⚙')] {
                let k = l.meta.iter().position(|m| m.hit == hit).unwrap();
                let bad = !more.contains("true");
                assert_eq!(l.rows[k].text.chars().next().unwrap(), if bad { '✗' } else { icon }, "{w} {errs}");
                assert_eq!(l.rows[k].spans.iter().any(|s| s.1.role == Role::Error), bad, "{w} {errs}");
                // 后面那根竖线（最后一步没有）。
                let after = (k..l.rows.len()).find(|&j| l.rows[j].lead == DECOR && l.meta[j].hit == 0);
                assert!(after.is_none_or(|j| (l.rows[j].spans[0].1.role == Role::Error) == bad), "{w} {errs}");
            }
        }
    }
}

/// 模型先发了调用才开口：那一步挪到回答后面去了，它原来那一段的编号成了回答的，下一帧还没画。屏上还画着它，点了不认，照旧跟着最新的。
#[test]
fn a_click_on_a_step_that_moved_behind_the_answer_is_not_taken() {
    let log = Log(vec![USER.into()], true, 0);
    let mut v = View::new(SessionId(0));
    screen(&mut v, &log, 60, 20);
    call(&mut v, "1/c1", "shell", r#"{"description":"先跑😀","command":"echo 一"#);
    screen(&mut v, &log, 60, 20);
    let y = y_of(&v, 2).unwrap();
    say(&mut v, "一句回答，结尾是表情😀");
    assert!(v.items[1].kind == Kind::Reply);
    log.with(|s| v.click_src(s, y, 2));
    assert!(v.following() && v.items.iter().all(|it| it.open == 0));
    let text = screen(&mut v, &log, 60, 20).join("\n");
    assert!(text.contains("一句回答，结尾是表情😀") && text.contains("先跑😀"), "{text}");
}

/// 鼠标停在 `over` 那一块上（见 [`View::over`]），屏上每一行画出来的字，和它是哪一种颜色。
fn coloured(v: &mut View, log: &Log, w: u16, over: Option<(u32, u16)>) -> Vec<Vec<(char, Role)>> {
    (v.hand, v.over) = (true, over);
    screen(v, log, w, 60);
    let (g, mut line) = (Geo::flush(w, 65), Line::new());
    let of = |y| {
        let (item, k, _) = v.at(y)?;
        v.compose(&g, v.row_at(v.cache.iter().position(|l| l.item == item)?, k as usize), 0, &mut line);
        v.tint(&g, y, &mut line);
        let mut from = 0;
        let mut row = Vec::new();
        for &(end, sty) in &line.spans {
            row.extend(line.text[from..end as usize].chars().map(|c| (c, sty.role)));
            from = end as usize;
        }
        Some(row)
    };
    (0..60).map(of).map(Option::unwrap_or_default).collect()
}

/// 这种颜色的字，一行一行的。
fn said(rows: &[Vec<(char, Role)>], role: Role) -> String {
    let rows = rows.iter().map(|r| r.iter().filter(|c| c.1 == role).map(|c| c.0).collect::<String>());
    rows.map(|r| r.trim().to_string()).filter(|r| !r.is_empty()).collect::<Vec<_>>().join("\n")
}

/// 鼠标停在一步、一段上：暗的字亮一档，思考的预览亮成它自己的那一档，都不变成普通文字的颜色；左边的竖线、省略号、步骤之间的连接线不亮，
/// 出错的一步、点开的全文照旧。别的行一个字都不变。
#[test]
fn what_the_mouse_is_on_lifts_one_notch_and_the_rail_stays_dim() {
    let _shown = opt::previews();
    let _back = opt::Back;
    let cmd: Vec<String> = (1..=12).map(|i| format!("echo 第{i}行😀")).collect();
    let log = Log(vec![USER.into(), ASK.replace(r"ls -la\\necho 完", &cmd.join(r"\\n")), TOOL1.into(), TOOL2.into(), ANSWER.into(), END.into()], false, 0);
    let shell = format!("$ 列目录\n{}", cmd[..10].join("\n"));
    for (w, open, bar) in [(60, 0, false), (22, 0, false), (60, 0, true), (60, 1, false), (22, 1, false), (60, 2, false)] {
        assert_eq!(previewed(if bar { &[("icon.step_line", "Q"), ("icon.omitted", "é")] } else { &[] }), []);
        let mut v = View::new(SessionId(0));
        log.with(|s| v.sync(s));
        v.items[1].flags |= EXPANDED;
        v.items[1].open = open;
        let was = coloured(&mut v, &log, w, None);
        assert!(!was.iter().flatten().any(|c| matches!(c.1, Role::Hover | Role::ThoughtHover)));
        // 概要行、标题里暗的那些字，窄的窗口里截短了。
        let head = |hit| said(&was[y_of(&v, hit).unwrap() as usize..][..1], Role::Dim);
        let [sum, think, run] = [1, 2, 3].map(head);
        assert!(!sum.is_empty() && think.starts_with("✳ 已思考 · ") && run == "$ 列目录" && head(4).is_empty(), "{sum} {think} {run}");
        for (hit, text, thought) in [
            (1, &*sum, ""),
            (2, &think, if open == 1 { "" } else { "先想\n再想" }),
            (3, &*if open == 2 { run } else { format!("{shell}\n已省略 2 行") }, ""),
            (4, "", ""),
        ] {
            let now = coloured(&mut v, &log, w, Some((1, hit)));
            assert_eq!((&*said(&now, Role::Hover), &*said(&now, Role::ThoughtHover)), (text, thought), "宽 {w}，点开 {open}，停在 {hit}");
            for (y, (was, now)) in was.iter().zip(&now).enumerate() {
                let mine = v.at(y as u16).is_some_and(|d| (d.0, d.2) == (1, hit));
                assert_eq!(was.len(), now.len());
                assert!(was.iter().zip(now).all(|(a, b)| a == b || mine && a.0 == b.0 && matches!((a.1, b.1), (Role::Dim, Role::Hover) | (Role::Thought, Role::ThoughtHover))), "宽 {w}，停在 {hit}，第 {y} 行");
            }
            // 真的画出来的就是这两种颜色。
            let mut scr = Screen::default();
            scr.reset(w, 60);
            log.with(|s| v.draw_src(s, &mut scr, &Geo::flush(w, 65), (0, 60), 0, &mut Line::new()));
            let bytes = String::from_utf8(scr.pending().to_vec()).unwrap();
            assert_eq!([";169;177;214", ";109;179;203"].map(|c| bytes.contains(c)), [!text.is_empty(), !thought.is_empty()], "宽 {w}，停在 {hit}");
        }
    }
}

/// 命令下面的输出和命令一样是暗色，鼠标停在这一步上，两段一起亮，当中那一行空着；出错的整个是红的，不亮。
#[test]
fn the_output_below_a_command_lifts_with_it() {
    let _shown = opt::previews();
    let _back = opt::Back;
    opt::OUTPUT_ROWS.set(10);
    let ask = r#"{"k":"assistant","calls":[{"id":"c1","name":"shell","args":"{\"description\":\"数一数\",\"command\":\"echo 甲\"}"}],"usage":{"input":1,"output":1},"model":"m","first":1,"ms":2,"at":4000}"#;
    let all = "数一数\necho 甲\n甲一\n乙，结尾是表情😀";
    // 正在跑的、跑完了的、出错的。
    for (ok, dim, lit) in [(None, format!("$ {all}"), Role::Hover), (Some(true), format!("$ {all}"), Role::Hover), (Some(false), String::new(), Role::Error)] {
        let done = ok.map(|ok| format!(r#"{{"k":"tool","id":"c1","name":"shell","ok":{ok},"output":"甲一\n乙，结尾是表情😀","at":5000}}"#));
        let log = Log([USER.into(), ask.into()].into_iter().chain(done).collect(), true, 0);
        let mut v = View::new(SessionId(0));
        RUN.set(String::new());
        if ok.is_none() {
            screen(&mut v, &log, 60, 60);
            tool_up(&mut v, "1/c1", ToolStatus::InProgress, Some("数一数"), None, None);
            tool_up(&mut v, "1/c1", ToolStatus::InProgress, None, None, Some("甲一\n乙，结尾是表情😀\n"));
        }
        let was = coloured(&mut v, &log, 60, None);
        let top = y_of(&v, 2).unwrap() as usize;
        let step = |rows: &[Vec<(char, Role)>], role| said(&rows[top..top + 5], role).replace("│ ", "").replace("│\n", "");
        assert_eq!(step(&was, Role::Dim).trim_start_matches("⠋ "), dim, "{ok:?}");
        let now = coloured(&mut v, &log, 60, Some((1, 2)));
        assert!(step(&now, lit).ends_with(all), "{ok:?} {now:?}");
        assert!(now[top + 2].iter().all(|c| " │".contains(c.0)), "{:?}", now[top + 2]);
    }
}

/// 选中的字反色、能打开的路径加下划线，只加样子，不换颜色。
#[test]
fn picked_and_underlined_words_keep_their_colour() {
    let mut l = row(&[("暗的😀", theme::DIM), ("想的", Sty::of(Role::Thought))]);
    let n = l.text.len();
    l.over(3, n, REVERSE | UNDER, 0);
    let more = |role| Sty::of(role).with(REVERSE | UNDER);
    assert_eq!(l.spans, [(3, theme::DIM), (10, more(Role::Dim)), (n as u32, more(Role::Thought))]);
}

/// 自成一条的后台回报：字亮一档，记号还是它的结果的颜色；点开的全文照旧。
#[test]
fn a_report_under_the_mouse_keeps_the_colour_of_its_mark() {
    let told = r#"{"k":"user","text":"<command-ended job=\"j1\">\n一行，结尾是表情😀\n</command-ended>\n","job":"j1","title":"编译，结尾是中文","reason":"exited","exit":0,"ms":81234,"at":7500}"#;
    let log = Log(vec![USER.into(), ANSWER.into(), END.into(), told.into(), ANSWER.into(), END.into()], false, 0);
    for (w, open, title) in [(60, 0, "后台命令完成 · 编译，结尾是中文 · 1m 21s"), (60, 1, "后台命令完成 · 编译，结尾是中文 · 1m 21s"), (22, 0, "后台命令完成 · …")] {
        let mut v = View::new(SessionId(0));
        log.with(|s| v.sync(s));
        let i = v.items.iter().position(|it| it.line == 3).unwrap();
        v.items[i].open = open;
        let was = coloured(&mut v, &log, w, None);
        let now = coloured(&mut v, &log, w, Some((i as u32, 2)));
        assert_eq!([Role::Hover, Role::Good].map(|r| said(&now, r)), [title, "●"], "宽 {w}");
        assert!(said(&now, Role::Text) == said(&was, Role::Text) && said(&now, Role::Text).contains("一行，结尾是表情😀") == (open > 0), "宽 {w}");
    }
}
