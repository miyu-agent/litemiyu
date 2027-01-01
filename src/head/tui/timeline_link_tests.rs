//! 链接：正文里看得见的每一个，点下去的地址都是它自己的；手里只留着的行用到的地址。
use super::pick::marked;
use super::*;

/// 动过鼠标的。
fn hand() -> View {
    View { hand: true, ..View::new(SessionId(0)) }
}

/// 屏上的每一个链接：第几行、从第几列起、字、`View::link` 说的地址。一行里一格一格地问，挨着的同一个地址算一个。
fn on_screen(v: &View, w: u16, h: u16) -> Vec<(u16, u16, String, String)> {
    let mut out: Vec<(u16, u16, String, String)> = Vec::new();
    for y in 0..h {
        let Some((i, k, _)) = v.at(y).filter(|d| d.1 != UNK) else {
            assert!((0..w).all(|x| v.link(y, x).is_empty()));
            continue;
        };
        let text = v.cache.iter().position(|l| l.item == i).and_then(|at| v.row_at(at, k as usize)).map_or("", |r| &r.0.text);
        let mut was = None;
        for x in 0..w {
            let to = Some(v.link(y, x)).filter(|to| !to.is_empty());
            // 宽字占两格：后一格和前一格是同一个字。
            let at = text::fit(text, x as usize).0;
            let half = text::width(&text[..at]) < x as usize && at < text.len();
            if let Some(to) = to.filter(|_| !half) {
                let ch = &text[at..at + text::cluster(&text[at..]).0];
                match out.last_mut().filter(|_| was == Some(to)) {
                    Some(l) => l.2.push_str(ch),
                    None => out.push((y, x, ch.into(), to.into())),
                }
            } else if half {
                assert_eq!(to, was, "宽字的两格不一样");
            }
            was = to;
        }
    }
    out
}

/// 一条有 1,000 个链接的回答，从头滚到尾、再滚回来，每一屏上的链接都点得开，地址是自己的；手里留着的地址不比屏上的多多少。
#[test]
fn a_thousand_links_each_go_to_their_own_address() {
    let text: String = (0..1000).map(|n| format!("第 {n} 段，看[第{n}个😀](https://example.com/{n}) 和 https://b.example/{n}，结尾是中文。\n\n")).collect();
    let log = Log(vec![USER.into(), asst(&text), END.into()], false, 0);
    let mut v = hand();
    let mut seen = std::collections::HashSet::new();
    let mut check = |v: &mut View, w| {
        screen(v, &log, w, 30);
        let on = on_screen(v, w, 30);
        assert!(on.len() > 3, "{on:?}");
        for (y, _, text, to) in on {
            let n = to.rsplit('/').next().unwrap();
            // 折成两行的一行只有一截。
            let whole = [format!("第{n}个😀"), format!("https://b.example/{n}")];
            assert!(whole.iter().any(|t| t.contains(&text)), "第 {y} 行：{text} 去的是 {to}");
            seen.insert(to);
        }
        let (l, links) = v.cache.iter().find_map(|l| (!l.tab.links.is_empty()).then_some((l, &l.tab.links))).unwrap();
        let held = links.iter().filter(|a| !a.is_empty()).count();
        assert!(held <= 2 * l.rows.len() && links.capacity() <= 256, "{} 行留着 {held} 个地址", l.rows.len());
    };
    for w in [100, 24] {
        check(&mut v, w);
        for by in [-7, -23, 11, 29] {
            loop {
                let was = v.top;
                log.with(|s| v.scroll_src(s, by));
                check(&mut v, w);
                if v.top == was || v.following() {
                    break;
                }
            }
        }
    }
    assert_eq!(seen.len(), 2000);
}

/// 没有动过鼠标的一个地址都不记。头一次动的时候就点得开，屏上哪一行是什么没有变：停在底下、停在中间、还在写、表格里的都一样。
#[test]
fn no_address_is_kept_until_the_mouse_moves() {
    let text: String = (0..90).map(|n| format!("第 {n} 段，看[第{n}个😀](https://example.com/{n})。\n\n| 甲 | 乙 |\n|---|---|\n| {n} | https://b.example/{n} |\n\n")).collect();
    for (on, up) in [(false, 0), (false, 40), (false, 9999), (true, 0), (true, 40)] {
        let log = Log(if on { vec![USER.into()] } else { vec![USER.into(), asst(&text), END.into()] }, on, 0);
        let (mut v, mut h) = (View::new(SessionId(0)), hand());
        for v in [&mut v, &mut h] {
            screen(v, &log, 60, 20);
            if on {
                say(v, &text);
                screen(v, &log, 60, 20);
            }
            log.with(|s| v.scroll_src(s, -up));
        }
        let was = screen(&mut v, &log, 60, 20);
        assert_eq!(was, screen(&mut h, &log, 60, 20));
        assert!(v.cache.iter().all(|l| l.tab.links.capacity() == 0) && on_screen(&v, 60, 20).is_empty(), "{on} {up}");
        let drawn = v.drawn.clone();
        log.with(|s| v.aim_src(s, &Geo::flush(60, 24)));
        assert_eq!(v.drawn, drawn);
        assert!(on_screen(&v, 60, 20).len() > 3 && on_screen(&v, 60, 20) == on_screen(&h, 60, 20), "{on} {up}: {:?}", on_screen(&v, 60, 20));
        assert_eq!(was, screen(&mut v, &log, 60, 20));
    }
}

/// 正在写的回答：一个字一个字地来，每一帧重排末尾，屏上的链接总去自己那里；写了一半的地址去的就是写出来的那一半，写完了没有留下来。
#[test]
fn links_in_an_answer_still_arriving_stay_right_on_every_frame() {
    let text: String = (0..60).map(|n| format!("- 看[第{n}个](https://example.com/{n})，还有 https://b.example/{n}/长 完\n")).collect();
    let log = Log(vec![USER.to_string()], true, 0);
    let mut v = hand();
    screen(&mut v, &log, 60, 12);
    let mut most = 0;
    for c in text.chars() {
        say(&mut v, &c.to_string());
        screen(&mut v, &log, 60, 12);
        for (y, _, text, to) in on_screen(&v, 60, 12) {
            assert!(if let Some(n) = text.strip_prefix('第') { to == format!("https://example.com/{}", n.trim_end_matches('个')) } else { to == text }, "第 {y} 行：{text} 去的是 {to}");
        }
        most = most.max(v.cache.iter().map(|l| l.tab.links.iter().filter(|a| !a.is_empty()).count()).max().unwrap());
    }
    assert!(most <= 2 * (12 + TAIL_SLACK), "留着 {most} 个地址");
}

/// 折成几行的路径接起来认，碰到哪一格都是整个；标出来的正好是它。本来就是两行的不接。引用、列表的记号不算在里面。
#[test]
fn a_path_folded_over_lines_is_one_word() {
    let long = "/home/某人/很长很长的文件夹😀/src/head/tui/timeline_link_tests.rs";
    let text = format!("改了 {long}:12，\n\n> - 见 {long}.\n\n```\ncat {long} | wc\nls docs/甲\n乙.md\n```\n\n结尾是中文");
    let log = Log(vec![USER.into(), asst(&text), END.into()], false, 0);
    for w in [20, 24, 33, 60, 100] {
        let mut v = hand();
        screen(&mut v, &log, w, 60);
        let (mut spots, mut others) = (Vec::new(), std::collections::BTreeSet::new());
        for y in 0..60 {
            for x in 0..w {
                let Some((word, a, b)) = v.word(y, x, &|_, _, _| None) else { continue };
                if word != long {
                    others.insert(word);
                    continue;
                }
                let at = v.pos(y, x).unwrap();
                assert!(a <= at && at <= b + 1, "宽 {w}：({x}, {y})");
                spots.extend(Some((a, b)).filter(|s| spots.last() != Some(s)));
            }
        }
        // 结束行里的模型名字带 `/`，用时带 `.`。
        assert_eq!((spots.len(), others), (3, ["5.5s", "docs/甲", "乙.md"].map(String::from).into()), "宽 {w}");
        for s in spots {
            v.mark = Some(s);
            let lit: String = marked(&v, &Geo::flush(w, 65), UNDER).chars().filter(|c| !c.is_whitespace()).collect();
            assert_eq!(lit, long, "宽 {w}");
        }
    }
}

/// 窄得逐行写的表格：每一行前面重复的表头，里面的链接也点得开，和画着框的一样。
#[test]
fn links_in_the_header_of_a_table_written_row_by_row_can_be_opened() {
    let text = "| [名字😀](https://h.example/a) | 看 https://h.example/b |\n|---|---|\n| 甲，长一些的一格 | [乙](https://c.example/) |\n| 丙，长一些的一格 | 丁，结尾是中文 |";
    let log = Log(vec![USER.into(), asst(text), END.into()], false, 0);
    for (w, times) in [(24, 2), (100, 1)] {
        let mut v = hand();
        let rows = screen(&mut v, &log, w, 40);
        assert_eq!(rows.iter().any(|r| r.contains('┌')), times == 1, "{rows:?}");
        let on = on_screen(&v, w, 40);
        let of = |to: &str| on.iter().filter(|l| l.3 == to).map(|l| &l.2[..]).collect::<String>();
        assert_eq!((of("https://h.example/a"), of("https://h.example/b"), of("https://c.example/")), ("名字😀".repeat(times), "https://h.example/b".repeat(times), "乙".into()), "宽 {w}：{on:?}");
        assert!(on.iter().all(|l| v.maybe(l.0, l.1)));
    }
}
