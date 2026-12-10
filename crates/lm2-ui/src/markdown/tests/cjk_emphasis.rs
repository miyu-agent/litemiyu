//! MD-2（2026-12-03 项目主人报）：中文里紧挨着标点的加粗、斜体、删除线照样画出来（`cjk.rs`，照 CommonMark CJK-friendly
//! 修订提案）；别的写法和改前一样。

use ratatui::style::Modifier;
use ratatui::text::Span;

use super::{draw, lines};
use crate::markdown::cjk;

/// 第一行里写着 `text` 的那一段（找不到的报）。
fn span(text: &str, of: &str) -> Span<'static> {
    let drawn = draw(text, 120);
    drawn
        .iter()
        .flat_map(|l| l.folded.spans.iter())
        .find(|s| s.content.contains(of))
        .cloned()
        .unwrap_or_else(|| panic!("{text:?} 里没有 {of:?}：{:?}", lines(text, 120)))
}

fn has(text: &str, of: &str, modifier: Modifier) -> bool {
    span(text, of).style.add_modifier.contains(modifier)
}

#[test]
fn the_owners_case_is_bold() {
    let text = "**遥测（telemetry）**是指软件在后台自动收集😀";
    assert_eq!(
        lines(text, 120),
        ["遥测（telemetry）是指软件在后台自动收集😀"]
    );
    assert!(has(text, "遥测（telemetry）", Modifier::BOLD));
    assert!(!has(text, "是指", Modifier::BOLD));
}

#[test]
fn punctuation_next_to_chinese_japanese_and_korean() {
    for (text, plain, bold) in [
        ("**标题：**内容😀", "标题：内容😀", "标题："),
        ("**「引号」**后面", "「引号」后面", "「引号」"),
        ("这是**重点。**后面", "这是重点。后面", "重点。"),
        ("前面**（全角）**后", "前面（全角）后", "（全角）"),
        ("前面**(半角)**后", "前面(半角)后", "(半角)"),
        (
            "これは**「重要」**です。",
            "これは「重要」です。",
            "「重要」",
        ),
        ("**注意。**次に、かなを", "注意。次に、かなを", "注意。"),
        ("**중요(x)**입니다", "중요(x)입니다", "중요(x)"),
    ] {
        assert_eq!(lines(text, 120), [plain], "{text}");
        assert!(has(text, bold, Modifier::BOLD), "{text}");
    }
}

#[test]
fn nested_mixed_several_and_across_lines() {
    let text = "**粗体里有*斜体（x）*字**";
    assert_eq!(lines(text, 120), ["粗体里有斜体（x）字"]);
    assert!(has(text, "斜体（x）", Modifier::BOLD | Modifier::ITALIC));
    let text = "***又粗又斜（x）***字";
    assert_eq!(lines(text, 120), ["又粗又斜（x）字"]);
    assert!(has(
        text,
        "又粗又斜（x）",
        Modifier::BOLD | Modifier::ITALIC
    ));
    let text = "**甲（a）**和**乙（b）**都对😀";
    assert_eq!(lines(text, 120), ["甲（a）和乙（b）都对😀"]);
    assert!(has(text, "乙（b）", Modifier::BOLD));
    assert!(!has(text, "和", Modifier::BOLD));
    let text = "**第一行\n第二行（x）**是";
    assert_eq!(lines(text, 120), ["第一行", "第二行（x）是"]);
    assert!(has(text, "第二行（x）", Modifier::BOLD));
    // GFM 的删除线收尾有同样的毛病（pulldown-cmark 收尾的规则和 `*` 一样），一起放宽。
    let text = "~~（删掉）~~字";
    assert_eq!(lines(text, 120), ["（删掉）字"]);
    assert!(has(text, "（删掉）", Modifier::CROSSED_OUT));
}

#[test]
fn everything_else_stays_as_commonmark_has_it() {
    for (text, want) in [
        // 纯英文照 CommonMark：收尾的 `**` 前面是标点、后面是字母，不加粗。
        ("**foo.**bar", "**foo.**bar"),
        // 下划线不放宽。
        ("__（x）__是", "__（x）__是"),
        ("_（x）_是", "_（x）_是"),
        // 算式、行内代码、公式里的星号。
        ("2 * 3 * 4 是", "2 * 3 * 4 是"),
        ("看 `**（x）**是` 这里", "看 **（x）**是 这里"),
        ("公式 $a**（b）**c$ 完", "公式 $a**（b）**c$ 完"),
        // 列表开头的 `* `。
        ("* 项（x）**是", "▪ 项（x）**是"),
        // 地址里的。
        (
            "<https://a.example/x**（y）**是>",
            "https://a.example/x**（y）**是",
        ),
    ] {
        assert_eq!(lines(text, 120), [want], "{text}");
    }
    let code = lines("```\n**（x）**是\n```", 40);
    assert!(code.iter().any(|l| l.contains("**（x）**是")), "{code:?}");
    // 表格：分隔照旧，格子里的照样加粗。
    let table = "| 甲 | 乙 |\n|---|---|\n| **（x）**是 | 2 |";
    let got = lines(table, 60);
    assert_eq!(got.len(), 5, "{got:?}");
    assert!(got[3].contains("│ （x）是 │ 2  │"), "{got:?}");
    assert!(has(table, "（x）", Modifier::BOLD));
}

#[test]
fn nothing_to_relax_costs_no_shadow() {
    for text in [
        "平常的中文回答，没有星号。",
        "**粗体**紧挨着中文也照常。",
        "English **bold** text.",
        "2 * 3 * 4",
        "",
    ] {
        assert!(cjk::shadow(text).is_none(), "{text}");
    }
    let made = cjk::shadow("**遥测（telemetry）**是").expect("要放宽");
    assert_eq!(made.text.len(), "**遥测（telemetry）**是".len(), "一样长");
}

#[test]
fn the_character_classes_follow_the_proposal() {
    for c in ['是', '（', '。', '「', 'か', '가', '，', '\u{3000}'] {
        assert!(cjk::cjk(c), "{c:?}");
    }
    for c in ['a', '(', '😀', '—', 'é'] {
        assert!(!cjk::cjk(c), "{c:?}");
    }
}

/// 自己的标点表和 pulldown-cmark 的一个样：每个区间的两头和两头外面那一个，拿 `a*<字>b*` 问 pulldown-cmark（前一个星号前面是字母，
/// 后面那个字是标点就不能开头，不成斜体）。
#[test]
fn the_punctuation_table_matches_pulldown_cmark() {
    use pulldown_cmark::{Event, Parser, Tag};
    let mut checked = 0;
    for &(from, to) in super::super::cjk::tests_punct_ranges() {
        for cp in [from.saturating_sub(1), from, to, to + 1] {
            let Some(c) = char::from_u32(cp) else {
                continue;
            };
            if c.is_ascii() || c.is_whitespace() || c.is_control() {
                continue;
            }
            let text = format!("a*{c}b*");
            let emphasis = Parser::new(&text).any(|e| matches!(e, Event::Start(Tag::Emphasis)));
            assert_eq!(emphasis, !cjk::punct(c), "U+{cp:04X}");
            checked += 1;
        }
    }
    assert!(checked > 1000, "{checked}");
}
