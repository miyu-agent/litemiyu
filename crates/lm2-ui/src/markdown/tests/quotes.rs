//! HTML 的 `<blockquote>` 套得深（帮手七十四，2026-11-28，审计第一批第 8 条）：原来不看 [`super::super::NESTING`]，一串没收尾的
//! `<blockquote>` 把宽度挤到一列，后面每个字一行、每行带几千段引子，内存按「字数 × 标签数」涨（3000 个标签接 5000 个字约 1 GB）。
//! 改成同 Markdown 的引用、`<details>`：过了上限的照原样写标签。

use super::super::NESTING;
use super::{depth, draw, in_a_small_box};

fn plain(text: &str, width: u16) -> Vec<(usize, String)> {
    draw(text, width)
        .iter()
        .map(|l| (depth(l), super::super::inline::plain(&l.folded)))
        .collect()
}

/// 审计报告的原样：3000 个没收尾的 `<blockquote>`，后面 5000 个字，60 列宽。子进程限 1 GiB 的地址空间。
#[test]
fn unclosed_html_quotes_stop_nesting_at_the_limit() {
    in_a_small_box(
        "markdown::tests::quotes::unclosed_html_quotes_stop_nesting_at_the_limit",
        1 << 30,
        || {
            let text = "<blockquote>".repeat(3000) + "\n\n" + &"字👍🏽e\u{301}".repeat(1250) + "末尾";
            let drawn = draw(&text, 60);
            let most = drawn.iter().map(depth).max().unwrap_or(0);
            assert!(most <= NESTING, "最多套 {NESTING} 层，排出了 {most} 层");
            // 每行至多 `NESTING` 段引子：段数的总和有上限（原来 5000 行 × 3000 段，一千五百万段）。
            let leads: usize = drawn.iter().map(depth).sum();
            assert!(
                leads <= NESTING * drawn.len(),
                "引子一共 {leads} 段，{} 行",
                drawn.len()
            );
            let all: String = drawn
                .iter()
                .map(|l| super::super::inline::plain(&l.folded))
                .collect();
            assert!(all.contains("末尾"), "最里面的字照样在");
            assert!(all.contains('👍'), "表情照样在");
        },
    );
}

/// 过了上限照原样写的标签，收尾的也照原样：外面的字回到外面，不提前收掉里面真套着的那几层。
#[test]
fn quotes_beyond_the_limit_are_written_as_they_are_and_close_in_order() {
    let deep = NESTING + 6;
    let text = format!(
        "<blockquote>{}里面的字 👍🏽</blockquote>{}外面的字\n\n后面一段",
        "<blockquote>".repeat(deep - 1),
        "</blockquote>".repeat(deep - 1)
    );
    let shown = plain(&text, 400);
    let inner = shown
        .iter()
        .find(|(_, l)| l.contains("里面的字"))
        .expect("里面的字在");
    assert_eq!(inner.0, NESTING, "里面的字套满 {NESTING} 层：{inner:?}");
    assert!(
        inner.1.contains("<blockquote>"),
        "过了上限的标签照原样写：{inner:?}"
    );
    let outer = shown
        .iter()
        .find(|(_, l)| l.contains("外面的字"))
        .expect("外面的字在");
    assert_eq!(outer.0, 0, "都收尾了，外面的字不在引用里：{outer:?}");
    assert!(
        shown.iter().any(|(d, l)| *d == 0 && l.contains("后面一段")),
        "{shown:?}"
    );
}

/// 不到上限的照旧套：几层就几段引子，收尾以后回到外面（正常的回答画出来不变）。
#[test]
fn a_few_html_quotes_still_nest() {
    let shown = plain(
        "<blockquote><blockquote>两层 中文</blockquote>一层</blockquote>\n\n外面",
        40,
    );
    assert!(
        shown
            .iter()
            .any(|(d, l)| *d == 2 && l.contains("两层 中文")),
        "{shown:?}"
    );
    assert!(
        shown.iter().any(|(d, l)| *d == 1 && l.contains("一层")),
        "{shown:?}"
    );
    assert!(
        shown.iter().any(|(d, l)| *d == 0 && l == "外面"),
        "{shown:?}"
    );
}

/// 引用 `> ` 套 1、8、64 层，排在 80、40、20 列里（2026-11-30 帮手一百零五，已知没修的第四条）：每一行都放得进窗口，整句字都在；
/// 放得下的照旧几层就几段引子。原来套 64 层排在 40 列、20 列里，引子占 128 列，每一行只剩竖线，字挤在窗口外面。
#[test]
fn deep_markdown_quotes_keep_their_text_visible_in_narrow_windows() {
    let said = "引用里的一句话，结尾是表情🐚";
    for depth_wanted in [1, 8, 64] {
        let text = format!("{}{said}", "> ".repeat(depth_wanted));
        for width in [80u16, 40, 20] {
            let drawn = draw(&text, width);
            let mut words = String::new();
            for line in &drawn {
                let lead: String = line.lead.iter().map(|s| s.content.as_ref()).collect();
                let body = super::super::inline::plain(&line.folded);
                let all = format!("{lead}{body}");
                assert!(
                    unicode_width::UnicodeWidthStr::width(all.as_str()) <= usize::from(width),
                    "{depth_wanted} 层、{width} 列：这一行放不下：{all}"
                );
                words.push_str(&body);
            }
            assert_eq!(words, said, "{depth_wanted} 层、{width} 列：整句字都在");
            let most = drawn.iter().map(depth).max().unwrap_or(0);
            if depth_wanted * 2 + 10_usize.min(usize::from(width) / 2) <= usize::from(width) {
                assert_eq!(most, depth_wanted, "放得下的照旧几层就几段引子");
            } else {
                assert!(most >= 1, "最里面那一层照旧画");
            }
        }
    }
}
