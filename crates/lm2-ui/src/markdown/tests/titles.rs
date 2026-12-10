//! MD-1（2026-12-03 项目主人定）：全屏界面里用链接语法写的链接只画标题，不画 ` <地址>`，点击、悬停照旧认得出它落在哪几列；
//! 模型当正文写出来的地址（裸地址、`<地址>`、独占一行的「标题 (地址)」）一个字都不变。画地址的那一种（shell 集成）见 `links.rs`。

use ratatui::style::Modifier;
use unicode_width::UnicodeWidthStr;

use super::{Kit, MdLine, inline, render};
use crate::config::Config;
use crate::theme;

/// 照 `addresses` 排（假的是全屏界面）。
fn draw_as(text: &str, width: u16, addresses: bool) -> Vec<MdLine> {
    let config = Config::builtin().unwrap();
    let kit = Kit {
        languages: config.languages(),
        scripts: config.scripts(),
        labels: &config.text().markdown,
        tab: config.layout.tab,
        addresses,
    };
    render(text, width, &kit, &[])
}

/// 全屏界面的排法。
fn full(text: &str, width: u16) -> Vec<MdLine> {
    draw_as(text, width, false)
}

/// 每行：引子加内容。
fn shown(lines: &[MdLine]) -> Vec<String> {
    lines
        .iter()
        .map(|l| {
            let lead: String = l.lead.iter().map(|s| s.content.as_ref()).collect();
            format!("{lead}{}", inline::plain(&l.folded))
        })
        .collect()
}

fn cols(n: usize) -> u16 {
    u16::try_from(n).expect("列数")
}

#[test]
fn a_titled_link_shows_only_its_title_where_it_sits() {
    let drawn = full("见 [Miyu 仓库😀](https://example.com)。", 60);
    assert_eq!(inline::plain(&drawn[0].folded), "见 Miyu 仓库😀。");
    // 「见 」占 3 列，标题 4 + 1 + 4 + 2 = 11 列；句号不算。
    assert_eq!(
        drawn[0].folded.links,
        vec![(3, 14, "https://example.com".to_string())]
    );
    // 组合字符打头的标题：按显示宽度算列。
    let drawn = full("[e\u{301}文](https://a.example/x)后面", 60);
    assert_eq!(inline::plain(&drawn[0].folded), "e\u{301}文后面");
    assert_eq!(
        drawn[0].folded.links,
        vec![(0, 3, "https://a.example/x".to_string())]
    );
    // 行内的 HTML 链接一个样。
    assert_eq!(
        shown(&full("<a href=\"https://x.dev\">文档😀</a>", 80)),
        ["文档😀"]
    );
}

#[test]
fn titles_in_headings_lists_quotes_and_tables_drop_the_address_too() {
    let text = "# 标题里 [甲😀](https://a.example/h)\n\n- 列表里 [乙](https://a.example/l)\n\n\
                > 引用里 [丙](https://a.example/q)\n\n| 名称 | 链接 |\n|---|---|\n| 丁 | [文档😀](https://a.example/t) |";
    let drawn = full(text, 60);
    let lines = shown(&drawn);
    assert!(lines.iter().all(|l| !l.contains("https")), "{lines:#?}");
    let mut found = Vec::new();
    for line in &drawn {
        let plain = inline::plain(&line.folded);
        for (from, to, url) in &line.folded.links {
            found.push((url.clone(), crate::body_view::slice(&plain, *from, *to)));
        }
    }
    let want: Vec<(String, String)> = [("h", "甲😀"), ("l", "乙"), ("q", "丙"), ("t", "文档😀")]
        .iter()
        .map(|(k, t)| (format!("https://a.example/{k}"), (*t).to_string()))
        .collect();
    assert_eq!(found, want, "每个链接认的列正好是它的标题");
}

#[test]
fn a_title_folded_over_lines_is_one_link_on_each_line() {
    let title = "很长的中文标题一二三四五六七八九十结尾😀";
    let drawn = full(&format!("[{title}](https://a.example/fold)"), 10);
    assert!(drawn.len() > 1, "折了行：{:#?}", shown(&drawn));
    let mut total = 0;
    for line in &drawn {
        let plain = inline::plain(&line.folded);
        assert_eq!(
            line.folded.links,
            vec![(0, cols(plain.width()), "https://a.example/fold".to_string())],
            "{plain}"
        );
        total += plain.width();
    }
    assert_eq!(total, title.width(), "标题折开以后一列不多一列不少");
}

#[test]
fn a_table_sizes_its_columns_by_the_titles() {
    let text = "| 名称 | 链接 |\n|---|---|\n| 甲 | [文档😀](https://a.example/a-very-long-address/for-the-table) |\n| 乙 | 短 |";
    let lines = shown(&full(text, 80));
    let widths: Vec<usize> = lines.iter().map(|l| l.width()).collect();
    assert!(
        widths.windows(2).all(|w| w[0] == w[1]),
        "每一行一样宽，表格不错位：{lines:#?}"
    );
    let with = shown(&draw_as(text, 80, true));
    assert!(
        widths[0] < with[0].width(),
        "列宽照画出来的标题算，比画地址的窄：{lines:#?}\n{with:#?}"
    );
    assert!(lines.iter().any(|l| l.contains("│ 文档😀 │")), "{lines:#?}");
}

#[test]
fn an_invisible_title_shows_the_address_instead() {
    let url = "https://a.example/e";
    for text in [
        "[](https://a.example/e)",
        "[ ](https://a.example/e)",
        "[\u{200b}](https://a.example/e)",
    ] {
        let drawn = full(text, 60);
        let plain = inline::plain(&drawn[0].folded);
        let at = plain
            .find(url)
            .unwrap_or_else(|| panic!("{text:?}：{plain:?}"));
        assert!(!plain.contains('<'), "{text:?}：{plain:?}");
        let col = cols(plain[..at].width());
        let (from, to, link) = drawn[0].folded.links.last().expect("是链接");
        assert_eq!(link, url);
        assert!(
            *from <= col && *to >= col + cols(url.len()),
            "地址那几列能点：{text:?} {:?}",
            drawn[0].folded.links
        );
    }
    let empty = full("[](https://a.example/e)", 60);
    assert_eq!(empty[0].folded.spans[0].style, theme::md_url(), "地址色");
}

#[test]
fn a_picture_as_the_title_keeps_its_own_address_and_opens_the_link() {
    // 标题是图片：图片照旧写 `[图片: 说明] <图的地址>`（图片不是链接语法），外面那个链接的地址不画；整段点了开外面的链接。
    let drawn = full(
        "[![说明](https://a.example/p.png)](https://a.example/page)",
        60,
    );
    assert_eq!(
        inline::plain(&drawn[0].folded),
        "[图片: 说明] <https://a.example/p.png>"
    );
    assert!(
        drawn[0]
            .folded
            .links
            .iter()
            .all(|(_, _, u)| u == "https://a.example/page"),
        "{:?}",
        drawn[0].folded.links
    );
    assert_eq!(
        shown(&full("![猫](https://a.com/c.png)", 60)),
        ["[图片: 猫] <https://a.com/c.png>"],
        "单独的图片照旧"
    );
}

#[test]
fn styles_inside_a_title_stay_as_they_were() {
    let text = "前 [**粗**、`码`、~~删~~😀](https://a.example/s) 后";
    let without = full(text, 80);
    let with = draw_as(text, 80, true);
    // 全屏界面的片段就是画地址的那一种去掉 ` <`、地址、`>` 三段：标题里的样子照旧叠。
    let dropped: Vec<_> = with[0]
        .folded
        .spans
        .iter()
        .filter(|s| !matches!(s.content.as_ref(), " <" | ">" | "https://a.example/s"))
        .cloned()
        .collect();
    assert_eq!(without[0].folded.spans, dropped);
    let bold = without[0]
        .folded
        .spans
        .iter()
        .find(|s| s.content == "粗")
        .expect("有粗体");
    assert_eq!(bold.style, theme::md_link().patch(theme::md_bold()));
    assert!(bold.style.add_modifier.contains(Modifier::BOLD));
}

#[test]
fn addresses_written_as_text_look_the_same_either_way() {
    for text in [
        "官网 https://a.com。",
        "<https://a.com>",
        "[https://a.com](https://a.com)",
        "Miyu 仓库 (https://example.com)",
        "- Rust 官网 （ https://www.rust-lang.org/ ）\n- 裸的 https://a.com😀",
    ] {
        let (a, b) = (full(text, 60), draw_as(text, 60, true));
        assert_eq!(shown(&a), shown(&b), "{text}");
        for (x, y) in a.iter().zip(&b) {
            assert_eq!(x.folded.spans, y.folded.spans, "{text}");
            assert_eq!(x.folded.links, y.folded.links, "{text}");
        }
    }
}
