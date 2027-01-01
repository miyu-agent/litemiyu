//! 自动展开思考（`tui.timeline_expand_thought`）：每一段都铺开全文，和点开了它是同一个样子；人收起了的一直收着；走完照样收成概要。
use super::stay::step;
use super::*;

/// 打开（1）、关掉（0）。拿着它，同 [`opt::Back`]。
fn expand(on: u32) -> opt::Back {
    opt::EXPAND.set(on);
    opt::Back
}

/// 重新读了配置。
fn reload(v: &mut View, log: &Log, on: u32) {
    opt::EXPAND.set(on);
    log.with(|s| v.relay(s));
}

/// 想了这些、跑了一条命令的一步。
fn asked(k: usize, thought: &str) -> [String; 2] {
    let [ask, done] = step(k);
    [ask.replace(&format!("想法{k}\\n再想想😀"), &esc(thought)), done]
}

/// 只看字，用时、字数不算。
fn plain(rows: &[String]) -> Vec<String> {
    rows.iter().map(|r| if r.contains("思考") { r.chars().filter(|c| !c.is_ascii_digit() && !"ms.hk".contains(*c)).collect() } else { r.clone() }).collect()
}

fn click(v: &mut View, log: &Log, h: u16, what: &str) {
    let y = screen(v, log, 60, h).iter().position(|r| r.contains(what)).unwrap_or_else(|| panic!("屏上没有 {what}")) as u16;
    log.with(|s| v.click_src(s, y, 4));
}

fn has(rows: &[String], what: &str) -> bool {
    rows.iter().any(|r| r.contains(what))
}

/// 思考的几行，头一行、末一行认得出，中间比预览多。
fn long(k: usize, n: usize) -> String {
    (0..n).map(|i| format!("第{k}段第{i}行，结尾是中文😀\n")).collect::<String>() + &format!("第{k}段末尾，😀中文")
}

fn running(steps: &[[String; 2]]) -> Log {
    Log([USER.to_string()].into_iter().chain(steps.iter().flatten().cloned()).collect(), true, 0)
}

/// 每一段都铺着全文，和人点开了那一步画的一字不差；关着的时候没有这回事。
#[test]
fn every_thought_is_laid_out_as_if_it_had_been_opened() {
    let _back = expand(0);
    let log = running(&[asked(1, &long(1, 30)), asked(2, "短的，结尾是表情😀"), asked(3, &long(3, 14))]);
    let block = |rows: Vec<String>, k: usize| {
        let at: Vec<usize> = rows.iter().enumerate().filter(|(_, r)| r.contains("已思考")).map(|(y, _)| y).collect();
        let end = at[k] + rows[at[k]..].iter().position(|r| r.contains("$ 命令")).unwrap();
        rows[at[k]..end].to_vec()
    };
    let opened: Vec<_> = [1, 3, 5].iter().enumerate().map(|(k, &open)| {
        let mut v = View::new(SessionId(0));
        log.with(|s| v.sync(s));
        v.items[1].open = open;
        block(screen(&mut v, &log, 60, 90), k)
    }).collect();
    let mut v = View::new(SessionId(0));
    let shut = screen(&mut v, &log, 60, 90);
    assert!(has(&shut, "│ 第1段末尾") && !has(&shut, "第1段第0行") && v.shut.capacity() == 0);
    reload(&mut v, &log, 1);
    let rows = screen(&mut v, &log, 60, 90);
    for (k, want) in opened.into_iter().enumerate() {
        assert_eq!(block(rows.clone(), k), want, "第 {k} 段");
    }
    // 关掉，又和原来一样。
    reload(&mut v, &log, 0);
    assert_eq!(screen(&mut v, &log, 60, 90), shut);
}

/// 收起其中一段：只有它收着，别的不动，标题留在原来那一行；后面又来了新的、写完了、收成概要再点开，它都还收着。再点它又铺开，关掉配置也留着。
#[test]
fn a_thought_that_was_shut_stays_shut_and_the_others_do_not() {
    let _back = expand(1);
    let mut log = running(&[asked(1, &long(1, 12)), asked(2, &long(2, 12))]);
    let mut v = View::new(SessionId(0));
    let rows = screen(&mut v, &log, 60, 60);
    let y = rows.iter().position(|r| r.contains("已思考")).unwrap();
    assert!(has(&rows, "第1段第0行") && has(&rows, "第2段第0行"), "{rows:#?}");
    // 点全文里的一行也收得起来。
    click(&mut v, &log, 60, "第1段第0行");
    let look = |v: &mut View, log: &Log, name: &str| {
        let rows = screen(v, log, 60, 90);
        let at = |what: &str| rows.iter().position(|r| r.contains(what));
        assert!(at("  第1段第0行").is_none() && at("│ 第1段末尾，😀中文").is_some() && at("  第2段第0行").is_some(), "{name}\n{rows:#?}");
        assert_eq!(v.items[1].open, 0, "{name}");
        rows
    };
    assert!(look(&mut v, &log, "刚收起")[y].contains("已思考"));
    log.0.extend(asked(3, &long(3, 12)));
    v.update(&Update::ToolCallUpdate { id: "", status: ToolStatus::Completed, title: None, raw_input: None, delta: None, text: None });
    assert!(has(&look(&mut v, &log, "又来了一段"), "  第3段第0行"));
    log.0.extend([ANSWER.to_string(), END.to_string()]);
    log.1 = false;
    v.update(&Update::TurnEnd { stop: StopReason::EndTurn, error: None });
    v.bottom();
    // 自动展开的不算人点开的：照样收成一行。
    let rows = screen(&mut v, &log, 60, 60);
    assert!(has(&rows, "3 thoughts") && !has(&rows, "已思考") && !has(&rows, "第2段"), "{rows:#?}");
    click(&mut v, &log, 60, "3 thoughts");
    look(&mut v, &log, "点开概要");
    // 关掉：都收着。再打开：收起过的那一段还收着。
    reload(&mut v, &log, 0);
    let rows = screen(&mut v, &log, 60, 90);
    assert!(!has(&rows, "段第0行"), "{rows:#?}");
    reload(&mut v, &log, 1);
    look(&mut v, &log, "关了又开");
    // 再点一下铺开；这是人点开的，关掉以后只有它留着。
    click(&mut v, &log, 90, "│ 第1段末尾");
    assert!(v.shut.is_empty() && has(&screen(&mut v, &log, 60, 90), "  第1段第0行"));
    reload(&mut v, &log, 0);
    let rows = screen(&mut v, &log, 60, 90);
    assert!(has(&rows, "  第1段第0行") && !has(&rows, "第2段第0行"), "{rows:#?}");
    // 关着的时候收起它，再打开，也算人收起的？没有设自动展开时收起，只是收起：打开以后照新的设置铺开。
    click(&mut v, &log, 90, "  第1段第0行");
    reload(&mut v, &log, 1);
    assert!(has(&screen(&mut v, &log, 60, 90), "  第1段第0行"));
}

/// 连着点同一段、挨着的两段、一段思考和一条命令：每一下都和从头排的一样，被点的标题不动。
#[test]
fn clicking_again_and_again_draws_what_laying_out_from_scratch_draws() {
    let _back = expand(1);
    let log = running(&(1..6).map(|k| asked(k, &long(k, k * 5))).collect::<Vec<_>>());
    let mut v = View::new(SessionId(0));
    screen(&mut v, &log, 60, 40);
    log.with(|s| v.scroll_src(s, -30));
    let mut seed = 7usize;
    for n in 0..200 {
        seed = seed.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
        let was = screen(&mut v, &log, 60, 40);
        let at: Vec<usize> = (4..36).filter(|&y| was[y].contains("已思考") || was[y].contains("$ 命令")).collect();
        let Some(&y) = at.get((seed >> 33) % at.len().max(1)) else {
            log.with(|s| v.scroll_src(s, if n % 2 == 0 { -9 } else { 9 }));
            continue;
        };
        let shut = v.shut.len();
        log.with(|s| v.click_src(s, y as u16, 4));
        let now = screen(&mut v, &log, 60, 40);
        // 收起来的不动；铺开的一屏放不下，往上挪到全露出来。
        assert!(v.shut.len() <= shut || v.following() || now[y] == was[y], "第 {n} 下\n{was:#?}\n{now:#?}");
        (v.cache, v.near) = (Vec::new(), Vec::new());
        v.items.iter_mut().for_each(|it| it.h = UNK);
        assert_eq!(screen(&mut v, &log, 60, 40), now, "第 {n} 下");
        // 至多记着这几段，一段只记一次。
        assert!(v.shut.len() <= 5);
    }
}

/// 正在想的铺着全文往下走：已经画出来的行一个字不挪、不变，人往上翻了就停住。写进日志的那一帧也不跳。
#[test]
fn a_thought_being_written_grows_downward_without_moving_what_is_there() {
    let _back = expand(1);
    let mut log = running(&[]);
    let mut v = View::new(SessionId(0));
    screen(&mut v, &log, 60, 50);
    let (mut sent, mut before) = (String::new(), Vec::<String>::new());
    for i in 0..30 {
        for piece in [format!("第{i}行"), "，结尾是".into(), "中文😀\n".into()] {
            sent += &piece;
            think_held(&mut v, &piece);
            let rows = screen(&mut v, &log, 60, 50);
            let end = before.iter().rposition(|r| !r.is_empty()).unwrap_or(0);
            // 正在写的那一行只会变长；它上面的一行不变。
            for (y, was) in before.iter().enumerate().take(end.saturating_sub(1)).filter(|(_, r)| !r.contains("思考中")) {
                assert_eq!(&rows[y], was, "第 {i} 行 {piece}\n{rows:#?}");
            }
            before = rows;
        }
    }
    assert!(has(&before, "  第0行，结尾是中文😀") && has(&before, "  第29行") && !has(&before, "│ 第"), "{before:#?}");
    // 一屏放不下，往上翻了：又想了很多也停着。
    screen(&mut v, &log, 60, 20);
    log.with(|s| v.scroll_src(s, -8));
    let was = plain(&screen(&mut v, &log, 60, 20));
    for i in 30..90 {
        let piece = format!("第{i}行，还在想😀\n");
        sent += &piece;
        think_held(&mut v, &piece);
        assert_eq!(plain(&screen(&mut v, &log, 60, 20)), was, "第 {i} 行");
    }
    call(&mut v, "c1", "shell", "");
    log.0.push(asked(1, &sent)[0].clone());
    tool_up(&mut v, "c1", ToolStatus::InProgress, Some("命令"), None, None);
    assert_eq!(plain(&screen(&mut v, &log, 60, 20)), was, "写进日志");
}

/// 断线重试：没有写进日志的那一次收起过，它的行号给了下一次，下一次照样铺开；写进去了的收起的还收着。
#[test]
fn a_retried_request_does_not_inherit_what_was_shut() {
    let _back = expand(1);
    let sent = long(7, 20);
    for wrote in [false, true] {
        let mut log = running(&[asked(1, "头一段😀")]);
        let mut v = View::new(SessionId(0));
        screen(&mut v, &log, 60, 60);
        // 没有写进去的那一次还一个字都没有。
        think(&mut v, if wrote { &sent } else { "" });
        click(&mut v, &log, 60, if wrote { "  第7段第0行" } else { "思考中" });
        assert!(v.shut.len() == 1 && !has(&screen(&mut v, &log, 60, 60), "第7段第0行"));
        if wrote {
            log.0.push(r#"{"k":"assistant","reasoning":"话","usage":{"input":1,"output":1,"cache_read":0,"cache_write":0},"model":"m","first":1,"ms":2,"at":6400}"#.replace("话", &esc(&sent)));
        }
        v.update(&Update::Retry { attempt: 1, limit: 3, wait_ms: 1, message: "断了" });
        screen(&mut v, &log, 60, 60);
        PENDING.set(String::new());
        think(&mut v, &long(8, 20));
        let rows = screen(&mut v, &log, 60, 70);
        assert!(has(&rows, "  第8段第0行，结尾是中文😀") && !has(&rows, "第7段第0行") && has(&rows, "│ 第7段末尾") == wrote, "写进去了 {wrote}\n{rows:#?}");
    }
}

/// 前面的几段铺开着，人点开了正在写的调用，模型才开始想（先调用、后思考的）：点开着的换成了这段还没有字的思考。以后来的字从头一行起都画得出来。
#[test]
fn a_thought_that_is_open_before_its_first_word_shows_every_line_of_it() {
    let _back = expand(1);
    for first in ["\n", "", " \n\n"] {
        // 短的：错拿它的行数当成开头几行不变的话，正好落在手里那几行的中间。
        let log = running(&[asked(1, &long(1, 1))]);
        let mut v = View::new(SessionId(0));
        log.with(|s| v.sync(s));
        call(&mut v, "c", "view", r#"{"path":"/w/图"#);
        click(&mut v, &log, 60, "准备");
        assert_eq!(v.items[1].open, 3);
        think(&mut v, first);
        assert!(has(&screen(&mut v, &log, 60, 60), "思考"));
        for (k, more) in ["头一行，中文😀\n", "第二行\n", "第三行，结尾是表情😀"].iter().enumerate() {
            think(&mut v, more);
            let rows = plain(&screen(&mut v, &log, 60, 60));
            assert!(has(&rows, "    头一行，中文😀"), "{first:?} {k}\n{rows:#?}");
            (v.cache, v.near) = (Vec::new(), Vec::new());
            v.items.iter_mut().for_each(|it| it.h = UNK);
            assert_eq!(rows, plain(&screen(&mut v, &log, 60, 60)), "{first:?} {k}");
        }
        PENDING.set(String::new());
        CALLS.set(Vec::new());
    }
}

/// 撤回了、日志在外面被截短：后面的行号重新用，收起过的不留到别的一段上。
#[test]
fn what_was_shut_goes_away_with_the_lines_it_was_on() {
    let _back = expand(1);
    let mut log = running(&[asked(1, &long(1, 12)), asked(2, &long(2, 12))]);
    let mut v = View::new(SessionId(0));
    click(&mut v, &log, 60, "  第2段第0行");
    log.0.truncate(3);
    log.2 += 1;
    KEPT.set(3);
    log.0.extend(asked(3, &long(3, 12)));
    let rows = screen(&mut v, &log, 60, 60);
    KEPT.set(0);
    assert!(has(&rows, "  第1段第0行") && has(&rows, "  第3段第0行"), "{rows:#?}");
}

/// 空的、只有空白的、一行很长没有换行的、全是控制字符的、制表符很多的、中文表情断在边上的：都和点开了的一样，也和从头排的一样。
#[test]
fn odd_thoughts_look_like_opened_ones() {
    let _back = expand(0);
    for text in [&"没有换行，😀".repeat(3000), "\u{1b}[31m红\u{1b}[0m\r回车\u{7}\u{202e}反😀", &"\t".repeat(5000), &"\t缩进\t中文😀\n".repeat(900), &"👨‍👩‍👧é中".repeat(700), "\n\n\n末尾有空行😀\n\n\n"] {
        let log = running(&[asked(1, text)]);
        let draw = |on: u32, open: u16, w: u16| {
            opt::EXPAND.set(on);
            let mut v = View::new(SessionId(0));
            log.with(|s| v.sync(s));
            v.items[1].open = open;
            let far = screen(&mut v, &log, w, 30);
            let mut all = vec![far];
            for by in [-20, -500, 7, 400, 100_000] {
                log.with(|s| v.scroll_src(s, by));
                all.push(screen(&mut v, &log, w, 30));
            }
            (all, v.items[1].h)
        };
        for w in [60, 17, 200] {
            assert_eq!(draw(1, 0, w), draw(0, 1, w), "宽 {w} {:?}", text.chars().take(9).collect::<String>());
        }
    }
}

/// 一个字都没有的、只有空白的（刚开始想，或者对方不给看）：只有标题，不画空的一块；来了字才铺开。写进日志以后一样。
#[test]
fn a_thought_without_a_word_is_only_its_title() {
    let _back = expand(1);
    let log = running(&[]);
    let mut v = View::new(SessionId(0));
    screen(&mut v, &log, 60, 20);
    let body = |rows: Vec<String>| rows[5..].iter().map(|r| r.trim_end().to_string()).filter(|r| !r.is_empty()).collect::<Vec<_>>();
    for piece in ["", " \n", "\n\t "] {
        think(&mut v, piece);
        let rows = body(screen(&mut v, &log, 60, 20));
        reload(&mut v, &log, 0);
        let off = body(screen(&mut v, &log, 60, 20));
        reload(&mut v, &log, 1);
        assert!(rows[0].contains("思考中") && plain(&rows) == plain(&off), "{rows:#?}\n{off:#?}");
    }
    think(&mut v, "想😀");
    assert_eq!(body(screen(&mut v, &log, 60, 20))[1..], ["    想😀"]);
    PENDING.set(String::new());
    for text in [" \n\n ", "\n", "\t\r\n"] {
        let log = running(&[asked(1, text)]);
        let on = screen(&mut View::new(SessionId(0)), &log, 60, 20);
        opt::EXPAND.set(0);
        let off = screen(&mut View::new(SessionId(0)), &log, 60, 20);
        opt::EXPAND.set(1);
        assert_eq!(on[5..], off[5..], "{text:?}");
    }
    for text in ["n", "\\n😀", "一"] {
        assert!(has(&screen(&mut View::new(SessionId(0)), &running(&[asked(1, text)]), 60, 20), &format!("    {text}")), "{text:?}");
    }
}

/// 几万字的几段都铺着：随便滚到哪都是整篇里连着的一截，滚一下读的不随它们多长涨；手里不留全文。
#[test]
fn very_long_thoughts_scroll_and_keep_no_copy() {
    let _back = expand(1);
    let mut log = running(&(1..5).map(|k| asked(k, &long(k, 900))).collect::<Vec<_>>());
    log.0[0] = USER.into();
    let doc = whole_doc(&log, &|_| {});
    assert!(doc.len() > 3600);
    let mut v = View::new(SessionId(0));
    screen(&mut v, &log, 60, 30);
    let bottom = doc.len() - 30;
    let (mut at, mut most) = (bottom, 0);
    for by in [-3isize, -29, -200, -900, -31, 5, -700, 1000, -2000, 64, -1, -40, 3000, -10_000, 1500, 100_000] {
        log.with(|s| v.scroll_src(s, by));
        at = (at as isize + by).clamp(0, bottom as isize) as usize;
        let (rows, t) = tally(|| screen(&mut v, &log, 60, 30));
        assert_eq!(rows[4..], doc[at + 4..at + 30], "第 {at} 行");
        most = most.max(bytes_of(&t));
    }
    let l = steps_laid(&v);
    let near: usize = v.near.iter().map(Step::weight).sum();
    println!("滚一下至多读 {most} 字节，记号 {} 个，留着 {} 行，近处的几步 {near} 字节", l.subs.len(), l.rows.len());
    assert!(most <= 64 << 10 && l.subs.len() <= 80 && l.rows.len() <= 30 + TAIL_SLACK && near < 4096);
}

/// 压缩过的会话重新打开、子代理的会话：都是同一条路，思考照样铺开；加密的思考（一个字都没有）不多出东西。
#[test]
fn a_session_opened_again_shows_its_thoughts_in_full() {
    let _back = expand(1);
    let mut log = whole();
    log.0.push(r#"{"k":"compact","upto":5,"list":1,"summary":"摘要😀","usage":{"input":1,"output":1,"cache_read":0},"before":900,"after":90,"at":6600}"#.into());
    log.0.push(r#"{"k":"user","text":"第二句😀","at":7000}"#.into());
    log.0.extend(asked(2, &long(2, 20)));
    log.0.extend([ANSWER.to_string(), END.to_string()]);
    let mut v = View::new(SessionId(0));
    let rows = screen(&mut v, &log, 60, 60);
    assert!(has(&rows, "上下文已压缩") && !has(&rows, "第2段"), "{rows:#?}");
    let at = rows.iter().rposition(|r| r.contains("1 thought")).unwrap();
    log.with(|s| v.click_src(s, at as u16, 4));
    let rows = screen(&mut v, &log, 60, 60);
    assert!(has(&rows, "  第2段第0行，结尾是中文😀") && has(&rows, "  第2段末尾，😀中文") && rows[at].contains("1 thought"), "{rows:#?}");
}

/// 关着的时候：一次都不多读，不多留。
#[test]
fn nothing_is_read_or_kept_for_it_while_it_is_off() {
    let _back = expand(0);
    let log = running(&(1..9).map(|k| asked(k, &long(k, 300))).collect::<Vec<_>>());
    let mut v = View::new(SessionId(0));
    screen(&mut v, &log, 60, 30);
    log.with(|s| v.scroll_src(s, -20));
    screen(&mut v, &log, 60, 30);
    assert!(v.shut.capacity() == 0 && steps_laid(&v).subs.capacity() == 0);
}

/// 铺着的长思考下面有后台命令在写：每来一截输出只重画那一条命令，思考不从头再读；收起、铺开别的一段也是。
#[test]
fn output_below_a_long_thought_does_not_read_it_again() {
    let _back = expand(1);
    let log = running(&[asked(1, &long(1, 40)), asked(2, &long(2, 1300)), [
        r#"{"k":"assistant","calls":[{"id":"b1","name":"shell","args":"{\"description\":\"编译，中文\",\"command\":\"make\",\"run_in_background\":true}"}],"usage":{"input":10,"output":2,"cache_read":0,"cache_write":0},"model":"供应/模型","first":10,"ms":100,"at":2000}"#.into(),
        r#"{"k":"tool","id":"b1","name":"shell","ok":true,"output":"Started j1 in the background.\n","job":"j1","title":"编译，中文","at":2100}"#.into(),
    ]]);
    JOBS.set(vec![(6, File { out: String::new(), runs: true, here: true })]);
    let mut v = View::new(SessionId(0));
    screen(&mut v, &log, 60, 30);
    for i in 0..5 {
        JOBS.with_borrow_mut(|j| j[0].1.out.push_str(&format!("输出{i}😀\n")));
        v.update(&Update::JobUpdate { job: 1, over: false });
        let (rows, t) = tally(|| screen(&mut v, &log, 60, 30));
        let read = bytes_of(&t);
        assert!(has(&rows, "  第2段末尾") && read <= 12 << 10, "读了 {read} 字节\n{rows:#?}");
        let mut new = View::new(SessionId(0));
        assert_eq!(rows, screen(&mut new, &log, 60, 30));
    }
    JOBS.set(Vec::new());
}

/// 正在写的那一段铺着，标题前面照样转着圈。
#[test]
fn the_title_of_a_thought_being_written_spins() {
    let first = |on| {
        let _back = expand(on);
        let log = running(&[]);
        let mut v = View::new(SessionId(0));
        screen(&mut v, &log, 60, 50);
        think_held(&mut v, &long(1, 3));
        let row = screen(&mut v, &log, 60, 50).into_iter().find(|r| r.contains("思考中")).unwrap();
        row.trim_start().chars().next()
    };
    assert_eq!(first(1), first(0));
}

/// 设了不收概要的，打断以后整段照日志重建：收起过的还收着；重读以后收起的都忘了，所以看着它离开的，回来停在它的开头。
#[test]
fn what_was_shut_survives_an_interruption_and_does_not_move_the_place() {
    let _back = expand(1);
    (opt::FOLD.set(0), opt::THOUGHT_ROWS.set(3));
    let mut log = running(&[asked(1, &long(1, 30)), asked(2, &long(2, 30))]);
    let mut v = View::new(SessionId(0));
    click(&mut v, &log, 90, "  第1段第9行");
    screen(&mut v, &log, 60, 20);
    log.with(|s| v.scroll_src(s, -9));
    screen(&mut v, &log, 60, 20);
    assert!(v.top.is_some_and(|t| t.1 > 1) && v.place().unwrap().2 <= 1, "{:?} {:?}", v.top, v.place());
    v.bottom();
    log.0.push(r#"{"k":"end","reason":"cancelled","at":6500}"#.into());
    log.1 = false;
    v.update(&Update::TurnEnd { stop: StopReason::Cancelled, error: None });
    let rows = screen(&mut v, &log, 60, 90);
    assert!(!has(&rows, "  第1段第9行") && has(&rows, "│ 第1段末尾") && has(&rows, "  第2段第9行"), "{rows:#?}");
    // 收起的一段照 `tui.timeline_thought_rows` 预览。
    assert_eq!(rows.iter().filter(|r| r.contains("│ 第1段")).count(), 3, "{rows:#?}");
}
