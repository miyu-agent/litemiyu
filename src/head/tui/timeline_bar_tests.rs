//! 右边的滚动条：滑块画在哪、多长，拖到哪里是第几行；没有排过的条目不让它跳。
use super::super::super::term::CELL;
use super::*;

/// 很多轮，长短不一。
fn long(n: usize) -> Log {
    let mut lines = Vec::new();
    for k in 0..n {
        lines.push(USER.replace("你好", &format!("第{k}句")));
        if k % 3 == 1 {
            lines.extend(long_turn(k % 5).drain(1..));
        }
        lines.extend([asst(&format!("第{k}轮的一段回答，结尾是中文😀\n\n").repeat(1 + k * 7 % 23)), END.into()]);
    }
    Log(lines, false, 0)
}

/// 停在滚动条上，画一帧，交回右边那一列的字，照行。没有一格带底色、反过来画：终端的背景半透明时，那样的底会露出来。
fn column(v: &mut View, log: &Log, w: u16, h: u16) -> Vec<char> {
    v.bar.get_or_insert_default();
    log.with(|s| {
        let mut scr = Screen::default();
        scr.reset(w, h);
        v.sync(s);
        v.draw_src(s, &mut scr, &Geo::flush(w, h + 5), (0, h), 0, &mut Line::new());
        let mut line = Line::new();
        (0..h)
            .map(|y| {
                line.push("字", theme::TEXT);
                v.dress(s, &Geo::flush(w, h + 5), y, &mut line);
                assert!(line.text == "字" || text::width(&line.text) == w as usize, "第 {y} 行：{:?}", line.text);
                let last = line.spans.last().unwrap().1;
                let c = line.text.chars().last().unwrap();
                assert!(last.bg == Bg::None && last.attr & REVERSE == 0, "第 {y} 行 {c}");
                geo::clear(&mut line);
                c
            })
            .collect()
    })
}

/// 滑块从第几份起、到第几份为止，从画出来的字认（八分之一格一份）：下端只有三种字，认得出的是从几份到几份。
fn thumb(col: &[char]) -> (usize, std::ops::RangeInclusive<usize>) {
    let first = col.iter().position(|&c| c != '│').unwrap();
    let last = col.iter().rposition(|&c| c != '│').unwrap();
    assert!(col[first + 1..last.max(first + 1)].iter().all(|&c| c == '█'), "当中不是满的：{col:?}");
    let start = (first + 1) * 8 - (col[first] as usize - 0x2580);
    let end = match col[last] {
        '▔' => 1..=2,
        '▀' => 3..=5,
        _ if last == first => 8..=8,
        '█' => 6..=8,
        c => panic!("下端是 {c}：{col:?}"),
    };
    (start, last * 8 + end.start()..=last * 8 + end.end())
}

/// 都排过了：滑块在哪、多长照旧版的算法（`scrollbar.rs`）。
#[test]
fn the_thumb_says_how_much_is_shown_and_where() {
    let (log, h) = (long(12), 20u16);
    let all = whole_doc(&log, &|_| {}).len();
    let mut v = View::new(SessionId(0));
    screen(&mut v, &log, 60, h);
    log.with(|s| {
        for _ in 0..all {
            v.scroll_src(s, -1);
        }
    });
    let len = (h as f64 * h as f64 / all as f64).max(1.0);
    for at in (0..all - h as usize).step_by(7).chain([all - h as usize]) {
        let col = column(&mut v, &log, 60, h);
        let got = thumb(&col);
        let want = at as f64 / (all - h as usize) as f64 * (h as f64 - len);
        let end = (want + len) * 8.0;
        let near = *got.1.start() as f64 - 1.6 < end && end < *got.1.end() as f64 + 1.6;
        assert!((got.0 as f64 / 8.0 - want).abs() < 0.2 && near, "第 {at} 行：{got:?}，应该是 {want}、{len}：{col:?}");
        log.with(|s| v.scroll_src(s, 7.min((all - h as usize - at).max(1)) as isize));
    }
    assert!(v.following());
    // 都放得下的没有。
    let log = whole();
    let mut v = View::new(SessionId(0));
    assert!(column(&mut v, &log, 60, 30).iter().all(|&c| c == '字' || c == ' '));
    assert!(!v.tall());
}

/// 刚打开、上面的都没有排过：一份一份往上拖，画面只往上走，拖到顶是头一行；再往下拖回来，到底就跟着最新的。滑块一直在手底下。
#[test]
fn dragging_over_what_was_never_laid_out_only_moves_one_way() {
    let (log, h) = (long(60), 20u16);
    let track = h as i32 * CELL;
    for from in [0, h as i32 / 2] {
        let mut v = View::new(SessionId(0));
        column(&mut v, &log, 60, h);
        // 按在滑块上不动，按在别处的跳过去。
        let bottom = track - CELL / 2 - from * CELL;
        log.with(|s| v.grab_src(s, bottom));
        assert!(v.held());
        assert_eq!(v.top.is_none(), from == 0);
        let mut was = v.top.unwrap_or((u32::MAX, 0));
        for y in (-300..bottom).rev().step_by(37) {
            log.with(|s| v.slide_src(s, y));
            screen(&mut v, &log, 60, h);
            let now = v.top.unwrap_or((u32::MAX, 0));
            assert!(now <= was, "往上拖到 {y}，从 {was:?} 到了 {now:?}");
            was = now;
        }
        assert_eq!(was, (0, 0));
        for y in (-300..track + 300).step_by(41) {
            log.with(|s| v.slide_src(s, y));
            let col = column(&mut v, &log, 60, h);
            let now = v.top.unwrap_or((u32::MAX, 0));
            assert!(now >= was, "往下拖到 {y}，从 {was:?} 到了 {now:?}");
            was = now;
            let (start, end) = thumb(&col);
            let hand = (y.clamp(0, track - 1) as usize) * 8 / CELL as usize;
            assert!(y < CELL || y > track - CELL || (start.saturating_sub(1)..=*end.end()).contains(&hand), "手在 {hand}，滑块在 {start} 到 {end:?} 份");
        }
        assert!(v.following() && v.held());
    }
}

/// 松开以后滑块留在原处，再按住它、接着拖也不跳：排出来的真行数和按下时估的不一样，照新的重算才会跳。正文滚了、来了新内容，照现在的重算。
#[test]
fn letting_go_leaves_the_thumb_where_it_is() {
    let (h, mut moved) = (20u16, 0);
    for (n, to) in [(60, 200), (60, 900), (25, 500), (40, 1200)] {
        let mut log = long(n);
        let free = |v: &mut View| v.bar = v.bar.take().map(|b| b.free());
        let mut v = View::new(SessionId(0));
        column(&mut v, &log, 60, h);
        log.with(|s| v.grab_src(s, h as i32 * CELL - CELL / 2));
        for y in (to..h as i32 * CELL).rev().step_by(60) {
            log.with(|s| v.slide_src(s, y));
            screen(&mut v, &log, 60, h);
        }
        let (held, top) = (column(&mut v, &log, 60, h), v.top);
        free(&mut v);
        assert!(!v.held());
        // 照现在的内容算的：和手底下的不是一个地方，不然这里什么都没有试到。
        let fresh = |v: &mut View, log: &Log| {
            let was = v.bar.take();
            let col = column(v, log, 60, h);
            v.bar = was;
            col
        };
        moved += (fresh(&mut v, &log) != held) as u32;
        for _ in 0..3 {
            assert_eq!(column(&mut v, &log, 60, h), held);
            // 又在这一列上动了一下。
            free(&mut v);
        }
        // 按在看得见的滑块上，什么都不动；松开还是那样。
        let (start, end) = thumb(&held);
        let mid = (start + end.start()) as i32 / 2 * CELL / 8;
        log.with(|s| v.grab_src(s, mid));
        assert!(v.held() && v.top == top);
        assert_eq!(column(&mut v, &log, 60, h), held);
        free(&mut v);
        assert_eq!(column(&mut v, &log, 60, h), held);
        // 滚一格、来了一轮新的，照现在的画。
        let kept = v.bar.take().unwrap();
        for new in [false, true] {
            v.bar = Some(kept.clone());
            if new {
                log.0.extend(long(3).0);
            } else {
                log.with(|s| v.scroll_src(s, -3));
            }
            let col = column(&mut v, &log, 60, h);
            assert_eq!(col, fresh(&mut v, &log), "{new}");
        }
    }
    assert!(moved >= 2, "{moved}");
}

/// 拖着的时候内容变了（又来了一轮、照日志重建）、窗口变了，不出错；窗口只有几行高也一样。
#[test]
fn what_changes_under_a_held_bar_is_harmless() {
    let mut seed = 9u32;
    let mut rnd = |n: usize| {
        seed = seed.wrapping_mul(1103515245).wrapping_add(12345);
        (seed >> 16) as usize % n
    };
    for _ in 0..60 {
        let mut log = long(3 + rnd(20));
        let mut v = View::new(SessionId(0));
        let (mut w, mut h) = (20 + rnd(80) as u16, 1 + rnd(30) as u16);
        column(&mut v, &log, w, h);
        log.with(|s| v.grab_src(s, rnd(h as usize * CELL as usize) as i32));
        for _ in 0..30 {
            match rnd(9) {
                0 => (w, h) = (20 + rnd(80) as u16, 1 + rnd(30) as u16),
                1 => {
                    log.0.truncate(log.0.len() - rnd(log.0.len()));
                    log.2 += 1;
                }
                2 => log.0.extend(long(1).0),
                3 => v.bar = v.bar.take().map(|b| b.free()),
                4 => log.with(|s| v.grab_src(s, rnd(h as usize * CELL as usize) as i32)),
                _ => log.with(|s| v.slide_src(s, rnd(40 * CELL as usize) as i32 - 5 * CELL)),
            }
            column(&mut v, &log, w, h);
        }
        v.bar = None;
        let rows = screen(&mut v, &log, w, h);
        let mut new = View::new(SessionId(0));
        screen(&mut new, &log, w, h);
        (new.top, new.floor) = (v.top, v.floor);
        assert_eq!(rows, screen(&mut new, &log, w, h));
    }
}

/// 按着的时候滚过、来了新内容、正文区变了高的，松开以后照现在的画，不用按下时的那一份。
#[test]
fn what_changed_while_it_was_held_is_drawn_anew() {
    let mut off = Vec::new();
    for (n, to) in [(60, 200), (60, 900), (25, 500), (40, 1200), (40, 20 * CELL)] {
        for what in ["滚", "新内容", "变矮", "变高", "没变"] {
            let (mut log, mut h) = (long(n), 20u16);
            let mut v = View::new(SessionId(0));
            column(&mut v, &log, 60, h);
            log.with(|s| v.grab_src(s, h as i32 * CELL - CELL / 2));
            for y in [900, to] {
                log.with(|s| v.slide_src(s, y));
                screen(&mut v, &log, 60, h);
            }
            let held = column(&mut v, &log, 60, h);
            match what {
                "滚" => log.with(|s| v.scroll_src(s, -40)),
                "新内容" => log.0.extend(long(20).0),
                "变矮" => h = 17,
                "变高" => h = 23,
                _ => {}
            }
            screen(&mut v, &log, 60, h);
            v.bar = v.bar.take().map(|b| b.free());
            let got = column(&mut v, &log, 60, h);
            if what == "没变" {
                assert_eq!(got, held);
                continue;
            }
            v.bar = None;
            let want = column(&mut v, &log, 60, h);
            if got != want {
                off.push(format!("{n} {to} {what}：画成 {}，应该是 {}", String::from_iter(&got), String::from_iter(&want)));
            }
        }
    }
    assert!(off.is_empty(), "{}", off.join("\n"));
}
