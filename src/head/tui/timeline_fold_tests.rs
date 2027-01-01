//! 人说的话里的块：贴的长的字收成一行，点一下展开、再点收起；复制的是原文；日志里的位置不对也不出错。
use super::pick::{copied, pick_items};
use super::*;

/// 贴的一段：213 行，跨过好几块读，结尾是表情。
fn long() -> String {
    (0..212).map(|n| format!("第{n}行：let 值 = \"{n}\"; // 注释，结尾是中文\n")).collect::<String>() + "最后一行😀"
}

/// 一行人说的话：`parts` 里单数的是贴的。`more` 是另外几格。
fn said(parts: &[&str], more: &str) -> (String, String) {
    let (mut text, mut cuts) = (String::new(), Vec::new());
    for (i, p) in parts.iter().enumerate() {
        if i % 2 == 1 {
            cuts.push(format!(r#"{{"from":{},"to":{},"label":"[已粘贴 % 行]"}}"#, text.len(), text.len() + p.len()));
        }
        text.push_str(p);
    }
    (format!(r#"{{"k":"user","text":"{}"{more},"pasted":[{}],"at":1000}}"#, esc(&text), cuts.join(",")), text)
}

fn click(v: &mut View, log: &Log, rows: &[String], what: &str) {
    let y = rows.iter().position(|r| r.contains(what)).unwrap_or_else(|| panic!("没有 {what}：{rows:?}")) as u16;
    assert!(v.maybe(y, 3) && v.target(y, 3).is_some(), "{what}");
    log.with(|s| v.click_src(s, y, 3));
}

/// 头一条里画成块的字，不算空格。
fn chips(v: &View) -> String {
    let item = v.cache.iter().find(|l| l.item == 0).unwrap();
    item.rows.iter().flat_map(|l| { let mut from = 0; l.spans.iter().map(move |&(end, sty)| (&l.text[core::mem::replace(&mut from, end as usize)..end as usize], sty)) }).filter(|s| s.1.bg == Bg::Chip).map(|s| s.0.replace(' ', "")).collect()
}

/// 一句话里两张图可以叫一样的名字（一张是在别的会话里贴的），也可以一张挨着一张：各是一块，话里别的字不是。
#[test]
fn pictures_of_the_same_name_are_blocks_too() {
    for (text, names, want) in [
        ("比较[图片 1]和[图片 1]，还有[图片 2]😀\\n[图片 1]", &[1, 2, 1, 1][..], "[图片1][图片1][图片2][图片1]"),
        ("[图片 1][图片 2]😀\\n手打的[图片 2]", &[1, 2][..], "[图片1][图片2]"),
        ("[图片 1][图片 1]😀手打的[图片 1]", &[1, 1][..], "[图片1][图片1]"),
        ("[图片 1][图片 2][图片 3]", &[1, 3, 2][..], "[图片1][图片2][图片3]"),
    ] {
        let images: Vec<String> = names.iter().map(|n| format!(r#"{{"name":"图片 {n}"}}"#)).collect();
        let log = Log(vec![format!(r#"{{"k":"user","text":"{text}","images":[{}],"at":1000}}"#, images.join(",")), END.into()], false, 0);
        for w in [120u16, 20] {
            let mut v = View::new(SessionId(0));
            screen(&mut v, &log, w, 40);
            assert_eq!(chips(&v), want, "{text} 宽 {w}");
        }
    }
}

#[test]
fn a_long_paste_is_one_block_until_it_is_clicked() {
    let (paste, code) = (long(), "一\n".repeat(11));
    let (line, text) = said(&["看这一段：", &paste, "，还有\n", &code, " 后面的😀 [图片 2]是图"], r#","images":[{"name":"图片 2","path":"/w/a.png"}]"#);
    let after = [r#"{"k":"assistant","text":"看到了。😀"}"#, END];
    let log = Log([&*line].into_iter().chain(after).map(String::from).collect(), false, 0);
    // 没有记着哪几段是贴的，整段铺开。
    let plain = Log([&*format!(r#"{{"k":"user","context":"The local machine runs 甲\nYou run in 乙","text":"{}","at":1000}}"#, esc(&text))].into_iter().chain(after).map(String::from).collect(), false, 0);
    for w in [120u16, 47, 14] {
        let mut v = View::new(SessionId(0));
        let folded = screen(&mut v, &log, w, 40);
        let flat: String = folded.iter().map(|r| r.trim_matches([' ', '┃']).to_string()).collect::<Vec<_>>().join("").replace(' ', "");
        assert!(flat.contains("看这一段：[已粘贴213行]，还有[已粘贴11行]后面的😀[图片2]是图") && !flat.contains("let"), "{folded:?}");
        // 三块照输入框里的样子画，别的不是。
        assert_eq!(chips(&v), "[已粘贴213行][已粘贴11行][图片2]", "宽 {w}");
        // 点哪一行都是展开；展开的和整段铺开的一样，滚到哪都是。再点收起，回到原来的样子。
        click(&mut v, &log, &folded, "看这一段");
        let mut p = View::new(SessionId(0));
        let rows = screen(&mut p, &plain, w, 40);
        assert!((0..rows.len() as u16).all(|y| p.target(y, 3).is_none()), "没有块的点不动");
        for by in [-100_000isize, 0, 35, 170, 100_000] {
            log.with(|s| v.scroll_src(s, by));
            plain.with(|s| p.scroll_src(s, by));
            assert_eq!(screen(&mut v, &log, w, 40), screen(&mut p, &plain, w, 40), "宽 {w}，滚 {by}");
        }
        log.with(|s| v.scroll_src(s, -100_000));
        let rows = screen(&mut v, &log, w, 40);
        click(&mut v, &log, &rows, "let");
        log.with(|s| v.scroll_src(s, 100_000));
        assert_eq!(screen(&mut v, &log, w, 40), folded, "宽 {w}");
        // 改了宽度还是收着的；展开着改宽度也还是展开的。
        let narrow = screen(&mut v, &log, w - 3, 40);
        assert!(!narrow.iter().any(|r| r.contains("let")), "{narrow:?}");
        click(&mut v, &log, &narrow, "看这");
        log.with(|s| v.scroll_src(s, -100_000));
        screen(&mut v, &log, w, 40);
        assert!(screen(&mut v, &log, w, 40).iter().any(|r| r.contains("let")));
    }
}

/// 正文里写的行数和输入框里的一样：末尾的换行不算多出一行，中间的空行照算；长得跨过好几块读的也是。
#[test]
fn a_folded_paste_says_as_many_lines_as_the_box_did() {
    for (paste, want) in [("行\n".repeat(200), 200), ("行\n".repeat(11) + "\n\n\n", 11), ("\n\n行😀\n\n".repeat(5) + "\n\n", 19), (long() + "\n\n", 213), ("\n".repeat(20), 1), ("很长的一行😀".repeat(3000), 1)] {
        let log = Log(vec![said(&["看：", &paste, "后面还有\n", &paste, ""], "").0, END.into()], false, 0);
        let mut v = View::new(SessionId(0));
        screen(&mut v, &log, 80, 40);
        assert_eq!(chips(&v), format!("[已粘贴{want}行]").repeat(2));
    }
}

/// 开循环的那一句照人敲的画，循环是第几号都一样：没有块，点不动（编号和「贴了什么」记在索引的同一格里）。
#[test]
fn a_loop_line_is_drawn_as_it_was_typed() {
    for n in 1..=4 {
        let line = format!(r#"{{"k":"user","text":"<loop>交给模型的</loop>","typed":"/loop 看看[图片 1]😀","woke":"t{n}","pace":"auto","at":1000}}"#);
        let log = Log(vec![line, END.into()], false, 0);
        let mut v = View::new(SessionId(0));
        let rows = screen(&mut v, &log, 80, 40);
        assert!(rows.iter().any(|r| r.contains("/loop 看看[图片 1]")), "{n}：{rows:?}");
        assert_eq!(chips(&v), "", "{n}");
        assert!((0..rows.len() as u16).all(|y| v.target(y, 3).is_none()), "{n}");
    }
}

/// 贴的文件写成它的块，名字太长的截掉中间；抄到的、展开了的是整条路径。
#[test]
fn a_pasted_file_is_a_block_with_its_name() {
    let long = "/甲/很长很长很长的名字-2026-12-29-最后一稿😀.rs";
    let text = format!("看/甲/a b.md和{long}");
    let (a, b) = ("看".len(), "看/甲/a b.md和".len());
    let line = format!(r#"{{"k":"user","text":"{text}","pasted":[{{"from":{a},"to":{},"label":"[a b.md]"}},{{"from":{b},"to":{},"label":"[很长很长很长的名字-2026-12-29-最后一稿😀.rs]"}}],"at":1000}}"#, a + "/甲/a b.md".len(), text.len());
    let log = Log(vec![line, END.into()], false, 0);
    let mut v = View::new(SessionId(0));
    let rows = screen(&mut v, &log, 80, 20);
    assert!(rows.iter().any(|r| r.contains("看[a b.md]和[很长很长很长…后一稿😀.rs]")), "{rows:?}");
    pick_items(&mut v, 0, 0);
    assert_eq!(copied(&mut v, &log), text);
}

/// 收着的时候选中它，抄的是原文；名字折成两行的只抄一次。展开着的一样。
#[test]
fn copying_a_folded_paste_gives_what_was_pasted() {
    let paste = long();
    let (line, text) = said(&["看这一段很长的话：", &paste, " 后面\n\n第三段", "短的\n也算😀", ""], "");
    let log = Log(vec![line, r#"{"k":"assistant","text":"好😀"}"#.into(), END.into()], false, 0);
    for w in [120u16, 47, 20, 12] {
        let mut v = View::new(SessionId(0));
        for open in [false, true] {
            screen(&mut v, &log, w, 40);
            pick_items(&mut v, 0, 1);
            assert_eq!(copied(&mut v, &log), format!("{text}\n\n好😀"), "宽 {w} 展开 {open}");
            v.sel = None;
            v.items[0].flags |= EXPANDED;
            v.touch(0, 2);
        }
    }
}

/// 日志被外面改过：位置越界、颠倒、落在一个字中间、不是数，照样画得出来、点得了、抄得了，字一个不少。
#[test]
fn positions_that_do_not_fit_break_nothing() {
    let text = "一二三😀四五六\n第二行，结尾是中文".repeat(300);
    let mut seed = 11u64;
    let mut rnd = move |n: usize| {
        seed = seed.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
        (seed >> 33) as usize % n
    };
    for round in 0..200 {
        let cuts: Vec<String> = (0..rnd(5)).map(|_| match rnd(6) {
            0 => r#"{"to":3}"#.into(),
            1 => r#"{"from":"字","to":null}"#.into(),
            2 => "7".into(),
            _ => format!(r#"{{"from":{},"to":{}}}"#, rnd(text.len() + 50), rnd(text.len() + 50)),
        }).collect();
        let pasted = if rnd(9) == 0 { "\"字\"".to_string() } else { format!("[{}]", cuts.join(",")) };
        let log = Log(vec![format!(r#"{{"k":"user","text":"{}","images":[{{"name":"没有的"}},7],"pasted":{pasted}}}"#, esc(&text)), END.into()], false, 0);
        let mut v = View::new(SessionId(0));
        let rows = screen(&mut v, &log, 47, 30);
        assert!(rows.iter().any(|r| r.len() > 4), "{round}：{pasted}");
        pick_items(&mut v, 0, 0);
        let bare = |s: &str| s.chars().filter(|c| !c.is_whitespace()).collect::<String>();
        assert_eq!(bare(&copied(&mut v, &log)), bare(&text), "{round}：{pasted}");
        v.sel = None;
        for _ in 0..2 {
            screen(&mut v, &log, 47, 30);
            log.with(|s| v.click_src(s, 2, 3));
        }
        log.with(|s| v.scroll_src(s, 100_000));
        assert_eq!(screen(&mut v, &log, 47, 30), rows, "{round}：{pasted}");
    }
}
