//! 链接：标题后面写地址、知道自己在哪几列，裸的地址、「标题 (地址)」一行也是链接（从 `markdown/tests.rs` 分出来，行数门禁）。
//! 这里排的是画地址的那一种（`Kit::addresses` 是真的，shell 集成）；全屏界面只画标题，见 `titles.rs`（MD-1）。

use super::{draw, lines};
use crate::theme;

#[test]
fn links_show_their_address_and_know_where_they_are() {
    let drawn = draw("见 [Miyu 仓库](https://example.com)。", 60);
    assert_eq!(
        super::inline::plain(&drawn[0].folded),
        "见 Miyu 仓库 <https://example.com>。"
    );
    let urls: Vec<&str> = drawn[0]
        .folded
        .links
        .iter()
        .map(|(_, _, u)| u.as_str())
        .collect();
    assert!(urls.iter().all(|u| *u == "https://example.com") && !urls.is_empty());
    // 标题、` <`、地址、`>` 整个是一个链接，悬停时下划线不断（「见 」占 3 列，句号不算）。
    assert_eq!(
        drawn[0].folded.links,
        vec![(3, 34, "https://example.com".to_string())]
    );
    // 标题和地址一样的只写一次，用地址色、不加粗，和 `<地址>` 里那一截一个样。
    assert_eq!(lines("<https://a.com>", 60), vec!["https://a.com"]);
    assert_eq!(
        draw("<https://a.com>", 60)[0].folded.spans[0].style,
        theme::md_url()
    );
}

#[test]
fn bare_urls_and_title_url_lines_are_links() {
    let drawn = draw("官网 https://a.com。", 60);
    assert_eq!(drawn[0].folded.links[0].2, "https://a.com");
    let whole = draw("Miyu 仓库 (https://example.com)", 60);
    let (from, _, url) = &whole[0].folded.links[0];
    assert_eq!(
        (*from, url.as_str()),
        (0, "https://example.com"),
        "整行从头就是链接"
    );
    assert_eq!(
        super::inline::plain(&whole[0].folded),
        "Miyu 仓库 (https://example.com)",
        "字原样，括号不换"
    );
}

#[test]
fn title_url_items_in_a_list_are_links_too() {
    let text = "- Rust 官网 （ https://www.rust-lang.org/ ）\n- 裸的 https://a.com";
    assert_eq!(
        lines(text, 60),
        vec![
            "▪ Rust 官网 （ https://www.rust-lang.org/ ）",
            "▪ 裸的 https://a.com"
        ]
    );
    let item = &draw(text, 60)[0].folded;
    // 整行一个链接：标题链接色，括号暗，地址地址色。
    assert_eq!(
        item.links,
        vec![(0, 42, "https://www.rust-lang.org/".to_string())]
    );
    let style_of = |text: &str| {
        item.spans
            .iter()
            .find(|s| s.content.contains(text))
            .map(|s| s.style)
    };
    assert_eq!(style_of("Rust"), Some(theme::md_link()));
    assert_eq!(style_of("（"), Some(theme::dim()));
    assert_eq!(style_of("https"), Some(theme::md_url()));
}
