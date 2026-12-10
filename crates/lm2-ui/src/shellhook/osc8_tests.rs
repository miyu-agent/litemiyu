//! shell 里链接的标题标成可点（SH-5）：地址洗过、只收那几种协议、太长的不标；序列不占列，一行开了的一行里收尾。

use ratatui::style::{Modifier, Style};
use ratatui::text::{Line, Span};

use super::{LONGEST, lines, target};

/// 去掉 OSC 8（`ESC ] … ESC \`）和颜色序列，只看字。
fn plain(text: &str) -> String {
    let mut out = String::new();
    let mut chars = text.chars().peekable();
    while let Some(c) = chars.next() {
        if c != '\u{1b}' {
            out.push(c);
            continue;
        }
        match chars.next() {
            Some(']') => {
                while let Some(c) = chars.next() {
                    if c == '\u{1b}' {
                        chars.next();
                        break;
                    }
                }
            }
            _ => {
                for c in chars.by_ref() {
                    if c.is_ascii_alphabetic() {
                        break;
                    }
                }
            }
        }
    }
    out
}

#[test]
fn only_the_schemes_that_open_as_is_are_marked_and_addresses_are_cleaned() {
    assert_eq!(
        target("https://example.com/a?b=1").as_deref(),
        Some("https://example.com/a?b=1")
    );
    assert_eq!(target("file:///tmp/x").as_deref(), Some("file:///tmp/x"));
    assert_eq!(target("javascript:alert(1)"), None, "别的协议不标");
    assert_eq!(target("ftp://example.com/"), None);
    assert_eq!(target("./本地/文件"), None, "本机的路径不标");
    // ESC、BEL、ST（C1 的 U+009C）、换行、零宽、中文、表情都写成 `%XX`，一个都不原样进去。
    let got =
        target("https://evil.example/a\u{1b}]8;;x\u{1b}\\b\u{7}c\u{9c}d\ne\u{200b}路径😀").unwrap();
    assert!(got.bytes().all(|b| (32..=126).contains(&b)), "{got}");
    assert!(
        got.contains("%1B]8;;x%1B\\b%07c%C2%9Cd%0Ae%E2%80%8B%E8%B7%AF%E5%BE%84%F0%9F%98%80"),
        "{got}"
    );
    let long = format!("https://example.com/{}", "a".repeat(LONGEST));
    assert_eq!(target(&long), None, "太长的不标");
}

#[test]
fn a_link_is_opened_before_its_title_and_closed_on_the_same_line() {
    let title = Style::default().add_modifier(Modifier::UNDERLINED);
    let rows = vec![
        Line::from(vec![
            Span::raw("  ▪ "),
            Span::styled("官方文档😀", title),
            Span::raw(" <https://doc.example/>：说明😀"),
        ]),
        Line::from(vec![Span::raw("  "), Span::styled("折下来的标题😀", title)]),
        Line::from("  没有链接的一行，结尾是中文😀"),
    ];
    let links = vec![
        vec![(4, 14, "https://doc.example/".to_owned())],
        vec![(2, 16, "https://doc.example/".to_owned())],
        Vec::new(),
    ];
    let got = lines(60, &rows, &links);
    let without = super::super::paint::lines(60, &rows);
    for (k, (a, b)) in got.iter().zip(&without).enumerate() {
        assert_eq!(plain(a), plain(b), "第 {k} 行的字一样：{a:?}");
    }
    let open = "\u{1b}]8;;https://doc.example/\u{1b}\\";
    let close = "\u{1b}]8;;\u{1b}\\";
    assert!(
        got[0].contains(&format!("{open}官方文档😀{close}")),
        "{:?}",
        got[0]
    );
    // 折成两行的标题：第二行自己再开、自己收尾。
    assert!(
        got[1].contains(&format!("{open}折下来的标题😀{close}")),
        "{:?}",
        got[1]
    );
    assert_eq!(got[2], without[2], "没有链接的行一个字节都不变");
    for line in &got {
        assert_eq!(
            line.matches("\u{1b}]8;;h").count(),
            line.matches(close).count(),
            "{line:?}"
        );
    }
}

#[test]
fn an_address_that_cannot_be_marked_leaves_the_line_as_it_was() {
    let rows = vec![Line::from("  点这里 <javascript:alert(1)>😀")];
    let links = vec![vec![(2, 8, "javascript:alert(1)".to_owned())]];
    assert_eq!(
        lines(40, &rows, &links),
        super::super::paint::lines(40, &rows)
    );
}

/// MD-1 排的时候把 `标题 <地址>` 整段记成一个链接：标题一段、地址一段各自标，空格和尖括号不在里面；地址折成几行的，每一截
/// 各自标（SH-5b）。
#[test]
fn the_title_and_the_address_are_marked_apart_without_the_brackets() {
    let rows = vec![
        Line::from("  ▪ 官方文档😀 <https://doc.example/>：说明😀"),
        Line::from("    <https://doc.example/>：折下来的😀"),
        Line::from("  ▪ 很长的标题😀 <https://doc.example/很长的"),
        Line::from("    路径/页面>：结尾😀"),
    ];
    let url = "https://doc.example/";
    let links = vec![
        vec![(4, 37, url.to_owned())],
        vec![(4, 26, url.to_owned())],
        vec![(4, 44, url.to_owned())],
        vec![(4, 14, url.to_owned())],
    ];
    let got = lines(60, &rows, &links);
    let open = format!("\u{1b}]8;;{url}\u{1b}\\");
    let close = "\u{1b}]8;;\u{1b}\\";
    assert!(
        got[0].contains(&format!(
            "{open}官方文档😀{close} <{open}https://doc.example/{close}>"
        )),
        "{:?}",
        got[0]
    );
    assert!(
        got[1].contains(&format!("<{open}https://doc.example/{close}>")),
        "{:?}",
        got[1]
    );
    assert!(
        got[2].contains(&format!(
            "{open}很长的标题😀{close} <{open}https://doc.example/很长的{close}"
        )),
        "{:?}",
        got[2]
    );
    assert!(
        got[3].contains(&format!("{open}路径/页面{close}>")),
        "{:?}",
        got[3]
    );
    for line in &got {
        assert_eq!(
            line.matches(close).count() * 2,
            line.matches("\u{1b}]8;;").count(),
            "{line:?}"
        );
    }
}
