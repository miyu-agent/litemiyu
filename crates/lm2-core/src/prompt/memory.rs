//! 文件记忆的目录那一块（阶段 3 的 P13；照 litemiyu `02f0b081` 的 `lm-engine/src/session/memory.rs` 搬）：数据目录的 `memory/`
//! 文件夹，一条记忆一个小文件，加一份目录 `MEMORY.md`。目录在这一段上下文里还没交过的那一轮交给她（[`super::facts`]：会话的
//! 头一轮；压缩、撤销拿走了的下一轮再交），不进系统提示；会话中途她改了目录不重交。她用现成的 `read`、`write`、`edit` 读写。
//!
//! 目录封顶：读的时候一行超过 [`LINE_CHARS`] 个字符的截掉后面，只给前 [`MOST_LINES`] 行；目录里外壳的结束标签写成 `<`。
//!
//! 两处（PM-1，2026-12-17）：全局的 `<数据目录>/memory/`（每个项目的会话里都给），接着是这个会话的项目的
//! `<数据目录>/projects/<键>/memory/`（[`crate::project`]，只在这个项目的会话里给；还没有条目、文件夹还没建的也给，写明路径和
//! 范围）。两处的目录各自封顶。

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
const PROJECT: &str = include_str!(concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/../../resources/core/memory/project.txt"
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

/// 数据目录 `data` 下的全局记忆和工作目录 `cwd` 的项目记忆，两块接在一起，以换行结尾。
#[optimize(size)]
pub(super) fn blocks(data: &Path, cwd: &Path) -> String {
    let (root, project) = crate::project::memory_folder(data, cwd);
    let root = root.to_string_lossy();
    let mut out = block(TEMPLATE, &data.join("memory"), &[]);
    out.push_str(&block(PROJECT, &project, &[("root", &root)]));
    out
}

/// 模板 `template`、文件夹 `folder` 的目录那一块，以换行结尾：读不了的（不在、不是 UTF-8）照还没有一行。目录原样接在中间，不经模板
/// 换（模板换进去的字段一律照 JSON 写成一行）：外壳照 `{index}` 切成前后两段，路径和 `more` 照模板换进前一段。
#[optimize(size)]
fn block(template: &str, folder: &Path, more: &[(&str, &str)]) -> String {
    let index = std::fs::read_to_string(folder.join(INDEX)).unwrap_or_default();
    let index = match capped(&index) {
        shown if shown.trim().is_empty() => EMPTY.trim_end().to_string(),
        shown => shown,
    };
    let (head, tail) = template.split_once(INDEX_FIELD).unwrap_or((template, ""));
    let folder = folder.to_string_lossy();
    let mut fields = vec![("folder", &*folder)];
    fields.extend_from_slice(more);
    format!(
        "{}{}{}",
        crate::jobs::render::fill(head, &fields),
        guarded(&index),
        tail
    )
}

/// 目录的原文 `text` 照封顶截：每行最多 [`LINE_CHARS`] 个字符，最多 [`MOST_LINES`] 行；末尾的空行不算。
#[optimize(size)]
fn capped(text: &str) -> String {
    text.trim_end()
        .lines()
        .take(MOST_LINES)
        .map(|line| line.chars().take(LINE_CHARS).collect::<String>())
        .collect::<Vec<_>>()
        .join("\n")
}

/// 目录里外壳的结束标签（大小写都算）：那一处的 `<` 写成 `<`，伪造不出标签外的字。
#[optimize(size)]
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
        let text = block(TEMPLATE, Path::new("/nonexistent/litemiyu/memory"), &[]);
        assert!(text.starts_with(
            "<memory folder=\"/nonexistent/litemiyu/memory\" scope=\"all projects\">\n"
        ));
        assert!(text.ends_with("MEMORY.md:\n(empty)\n</memory>\n"), "{text}");
    }
}
