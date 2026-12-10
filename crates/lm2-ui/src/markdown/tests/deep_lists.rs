//! 一行里套很深的列表（`- - - … x`，审计 L-5，2026-12-04）：CommonMark 里每个 `- ` 开一层。过了 [`NESTING`] 层的记号原来
//! 每个排成一行、每行带满 [`NESTING`] 层的引子，20 kB 的回答峰值 42 MB、200 kB 到 395 MB。现在过了上限、还没有字的一项不另起
//! 一行，记号接着写在同一行，行数随内容的宽度走。

use super::super::NESTING;
use super::{depth, draw};

/// 每行的内容（不带引子）。
fn content(text: &str, width: u16) -> Vec<String> {
    draw(text, width)
        .iter()
        .map(|l| super::super::inline::plain(&l.folded))
        .collect()
}

#[test]
fn a_deep_list_written_on_one_line_takes_few_lines() {
    let n = 10_000;
    let text = format!("开头\n\n{}最深处😀", "- ".repeat(n));
    let drawn = draw(&text, 160);
    // 160 列里套满 64 层（每层 2 列）后还剩 32 列：n - 64 个记号各 2 列，约 n / 16 行。原来是 n 行左右。
    assert!(
        drawn.len() <= n / 8,
        "{n} 个 `- ` 排出了 {} 行",
        drawn.len()
    );
    let leads: usize = drawn.iter().map(depth).sum();
    assert!(
        leads <= NESTING * n / 8,
        "引子一共 {leads} 段（原来约 {} 段）",
        NESTING * n
    );
    // 字一个不少：过了上限的记号照字写着，最里面的字和表情照样在。
    let all: String = content(&text, 160).concat();
    let marks = all.chars().filter(|c| !c.is_whitespace()).count();
    assert_eq!(
        marks,
        (n - NESTING) + "开头".chars().count() + "最深处😀".chars().count(),
        "过了上限的记号、开头和最里面的字都在"
    );
    assert!(all.ends_with("最深处😀"), "最里面的字在最后");
}

#[test]
fn a_deep_list_written_one_level_a_line_keeps_one_item_a_line() {
    // 每层一行写的深列表：过了上限的每一项照旧各占一行（记号写在字前面），同原来。
    let levels = NESTING + 6;
    let text = (0..levels)
        .map(|i| format!("{}- 第 {i} 层🙂", "  ".repeat(i)))
        .collect::<Vec<_>>()
        .join("\n");
    let lines = content(&text, 200);
    for i in 0..levels {
        let want = format!("第 {i} 层🙂");
        let found = lines.iter().filter(|l| l.contains(&want)).count();
        assert_eq!(found, 1, "第 {i} 层自己一行：{lines:?}");
        let shared = lines
            .iter()
            .any(|l| l.contains(&want) && l.matches("层🙂").count() > 1);
        assert!(!shared, "第 {i} 层没和别的层挤在一行：{lines:?}");
    }
}
