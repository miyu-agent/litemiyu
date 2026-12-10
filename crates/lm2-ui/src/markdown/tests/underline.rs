//! UL-1（2026-12-04 项目主人定）：回答里点了会打开的链接平时就带下划线：链接语法、`<a href>`、独占一行的「标题 (地址)」里的
//! 标题，裸地址，shell 里标题后面 ` <地址>` 里的地址；空格、尖括号不带。本机路径照第 10a 条样子不变（悬停才加下划线）。

use ratatui::style::Modifier;

use super::{Kit, MdLine, render};
use crate::config::Config;

fn draw(text: &str, addresses: bool) -> Vec<MdLine> {
    let config = Config::builtin().unwrap();
    let kit = Kit {
        languages: config.languages(),
        scripts: config.scripts(),
        labels: &config.text().markdown,
        tab: config.layout.tab,
        addresses,
    };
    render(text, 60, &kit, &[])
}

/// 写着 `text` 的那几个片段带不带下划线。
fn underlined(lines: &[MdLine], text: &str) -> Vec<bool> {
    lines
        .iter()
        .flat_map(|l| l.folded.spans.iter())
        .filter(|s| s.content.contains(text))
        .map(|s| s.style.add_modifier.contains(Modifier::UNDERLINED))
        .collect()
}

#[test]
fn everything_that_opens_when_clicked_is_underlined() {
    let text = "见[文档😀](https://example.com/d)、<a href=\"https://example.com/h\">网页</a>，\
                裸地址 https://example.com/b 结尾是中文😀\n\n中文社区 (https://example.com/c)";
    for addresses in [false, true] {
        let drawn = draw(text, addresses);
        for part in ["文档😀", "网页", "https://example.com/b", "中文社区"] {
            let got = underlined(&drawn, part);
            assert!(
                !got.is_empty() && got.iter().all(|u| *u),
                "{part}（{addresses}）：{drawn:?}"
            );
        }
        assert_eq!(underlined(&drawn, "见"), [false], "不是链接的字不带");
    }
    // shell 里标题后面接的 ` <地址>`：地址带，空格和尖括号不带。
    let shell = draw(text, true);
    assert!(
        underlined(&shell, "https://example.com/d")
            .iter()
            .all(|u| *u)
    );
    assert!(underlined(&shell, " <").iter().all(|u| !*u), "{shell:?}");
    assert!(underlined(&shell, ">").iter().all(|u| !*u), "{shell:?}");
}

#[test]
fn a_code_styled_or_folded_title_keeps_its_underline_on_every_line() {
    let long = "很长很长很长很长很长很长很长很长很长很长很长很长很长很长的标题😀";
    let drawn = draw(
        &format!("[`code`](https://example.com/c) 和 [{long}](https://example.com/l)"),
        false,
    );
    assert!(underlined(&drawn, "code").iter().all(|u| *u), "{drawn:?}");
    assert!(drawn.len() >= 2, "标题折成了几行：{drawn:?}");
    let folded = underlined(&drawn, "很长");
    assert!(folded.len() >= 2 && folded.iter().all(|u| *u), "{drawn:?}");
}
