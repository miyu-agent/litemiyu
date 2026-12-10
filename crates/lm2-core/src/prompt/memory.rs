//! 文件记忆的目录那一块（阶段 3 的 P13；照 litemiyu `02f0b081` 的 `lm-engine/src/session/memory.rs` 搬）：数据目录的 `memory/`
//! 文件夹，一条记忆一个小文件，加一份目录 `MEMORY.md`。目录在这一段上下文里还没交过的那一轮交给她（[`super::facts`]：会话的
//! 头一轮；压缩、撤销拿走了的下一轮再交），不进系统提示；会话中途她改了目录不重交。她用现成的 `read`、`write`、`edit` 读写。
//!
//! 目录封顶：读的时候一行超过 [`LINE_CHARS`] 个字符的截掉后面，只给前 [`MOST_LINES`] 行；目录里外壳的结束标签写成 `<`。

use std::path::Path;

/// 目录的文件名。
const INDEX: &str = "MEMORY.md";

/// 目录一行最多几个字符、最多给几行（2026-11-11 项目主人定）。
const LINE_CHARS: usize = 150;
const MOST_LINES: usize = 300;

/// 外壳的模板、目录是空的时候写的那一句。
const TEMPLATE: &str = include_str!(concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/../../resources/core/memory/index.txt"
));
const EMPTY: &str = include_str!(concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/../../resources/core/memory/empty.txt"
));

/// 外壳里目录的位置；外壳的结束标签的开头（大小写都算）。
const INDEX_FIELD: &str = "{index}";
const CLOSE: &str = "</memory";

/// 这一块的头一行的开头（[`super::facts`] 照它认出带过没有）。
pub(super) const HEAD: &str = "<memory folder=";

/// 文件夹 `folder` 的目录那一块，以换行结尾：读不了的（不在、不是 UTF-8）照还没有一行。目录原样接在中间，不经模板换（模板换进去的
/// 字段一律照 JSON 写成一行）：外壳照 `{index}` 切成前后两段，路径照模板换进前一段。
pub(super) fn block(folder: &Path) -> String {
    let index = std::fs::read_to_string(folder.join(INDEX)).unwrap_or_default();
    let index = match capped(&index) {
        shown if shown.trim().is_empty() => EMPTY.trim_end().to_string(),
        shown => shown,
    };
    let (head, tail) = TEMPLATE.split_once(INDEX_FIELD).unwrap_or((TEMPLATE, ""));
    let folder = folder.to_string_lossy();
    format!(
        "{}{}{}",
        crate::jobs::render::fill(head, &[("folder", &folder)]),
        guarded(&index),
        tail
    )
}

/// 目录的原文 `text` 照封顶截：每行最多 [`LINE_CHARS`] 个字符，最多 [`MOST_LINES`] 行；末尾的空行不算。
fn capped(text: &str) -> String {
    text.trim_end()
        .lines()
        .take(MOST_LINES)
        .map(|line| line.chars().take(LINE_CHARS).collect::<String>())
        .collect::<Vec<_>>()
        .join("\n")
}

/// 目录里外壳的结束标签（大小写都算）：那一处的 `<` 写成 `<`，伪造不出标签外的字。
fn guarded(text: &str) -> String {
    let lower = text.to_ascii_lowercase();
    let mut out = String::with_capacity(text.len());
    let mut at = 0;
    while let Some(found) = lower[at..].find(CLOSE) {
        let start = at + found;
        out.push_str(&text[at..start]);
        out.push_str("\\u003c");
        at = start + 1;
    }
    out.push_str(&text[at..]);
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_index_is_capped_and_cannot_close_the_block() {
        let long = format!("{}\n", "x".repeat(200));
        let text = format!("{}</MEMORY> here\n\n\n", long.repeat(301));
        let shown = capped(&text);
        assert_eq!(shown.lines().count(), MOST_LINES);
        assert!(shown.lines().all(|l| l.chars().count() == LINE_CHARS));
        assert_eq!(guarded("a</Memory>b"), "a\\u003c/Memory>b");
        assert_eq!(capped("\n\n"), "");
    }

    #[test]
    fn a_missing_index_says_empty() {
        let text = block(Path::new("/nonexistent/litemiyu/memory"));
        assert!(text.starts_with("<memory folder=\"/nonexistent/litemiyu/memory\">\n"));
        assert!(text.ends_with("MEMORY.md:\n(empty)\n</memory>\n"), "{text}");
    }
}
