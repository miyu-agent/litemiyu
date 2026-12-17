//! 侧边栏「文件修改」（Miyu 终端 `ui/sidebar/files.rs`，蓝图 `tui.md`「文件修改」第 1 条；2026-11-20 项目主人）：这个会话改过
//! 的文件，一个一行（文件名、暗色的目录，后面暗色 `+3 -1`；删掉了的照时间线写「已删除 · -3」，CT-9c），先改的在前，最多列 `sidebar_files` 个，多的写「还有 N 个」；没改过
//! 文件的不出这一段。点一行开「文件修改」那一页、选上这个文件（`app/files_page.rs`）。
//!
//! 数照正文记的小账（`transcript/changed.rs`），不照常驻的步骤现数：正文只留几屏，放掉的段里的改动照样列着。

use ratatui::layout::Rect;
use ratatui::text::{Line, Span};
use unicode_width::UnicodeWidthStr;

use super::parts::Side;
use super::stack::Part;
use crate::theme;
use crate::transcript::Changed;

/// `files`：改过的文件，一个一行；点一行开那一页。
#[derive(Default)]
pub struct Files {
    /// 标题下面列了几个文件（不算「还有 N 个」那一行）。
    listed: usize,
    /// 标题下面一共几行（连「还有 N 个」那一行）。
    rows: usize,
}

impl Part<Side<'_, '_>> for Files {
    fn lay(&mut self, side: &Side, width: u16) -> Vec<Line<'static>> {
        let seen = side.seen;
        let count = seen.config.layout.sidebar_files;
        (self.listed, self.rows) = (0, 0);
        if count == 0 {
            return Vec::new();
        }
        let files = seen.talk.transcript.changed();
        if files.is_empty() {
            return Vec::new();
        }
        let words = &seen.config.text().files;
        let mut lines = vec![Line::styled(words.title.clone(), theme::side_title())];
        let deleted = &seen.config.text().patch_deleted;
        lines.extend(
            files
                .iter()
                .take(count)
                .map(|file| row(file, width, deleted)),
        );
        self.listed = files.len().min(count);
        if files.len() > count {
            let more = words
                .more
                .replace("{n}", &(files.len() - count).to_string());
            lines.push(Line::styled(format!("  {more}"), theme::dim()));
        }
        self.rows = lines.len() - 1;
        lines
    }

    fn placed(&mut self, area: Rect, (first, shown): (usize, usize), side: &mut Side) {
        // 标题那一行（第 0 行）不算，同跳转消息；「还有 N 个」那一行点了开那一页、选上第一个没列出来的。
        let start = first.max(1);
        let rows = (first + shown).saturating_sub(start).min(self.rows);
        side.screen.areas.files = Rect {
            y: area.y + u16::try_from(start - first).unwrap_or(0),
            height: u16::try_from(rows).unwrap_or(0),
            ..area
        };
        side.screen.files = (start - 1..start - 1 + rows).collect();
    }
}

/// 加减的行数：`+a -r`；删掉了的照时间线（CT-9a）只写 `-r`，删以前在同一个会话里加过行的照写 `+a -r`。
fn numbers(file: &Changed) -> String {
    match file.added {
        0 if file.deleted => format!("-{}", file.removed),
        _ => format!("+{} -{}", file.added, file.removed),
    }
}

/// 文件名后面那一段：`+a -r`；删掉了的照时间线写「已删除 · -r」（CT-9c，`deleted` 是「已删除」那几个字）。
pub fn counts(file: &Changed, deleted: &str) -> String {
    match file.deleted {
        true => format!("{deleted}{}{}", crate::sheet::sep(), numbers(file)),
        false => numbers(file),
    }
}

/// 删掉了的文件那一行，「已删除 · 」占了地方以后文件名至少还要留几列（短的名字照它自己的宽度）；留不下的只写 `-r`。
const NAME_MIN: usize = 8;

/// 一行：缩进两格、文件名（正文色），后面暗色的目录（家目录写 `~`，放不下先截目录），再靠右暗色 `+a -r`（删掉了的写
/// 「已删除 · -r」，窄得文件名留不下 [`NAME_MIN`] 列的只写 `-r`，[`counts`]）。
pub fn row(file: &Changed, width: u16, deleted: &str) -> Line<'static> {
    let (dir, name) = split(&crate::local::home_short(file.path));
    let room_for = |counts: &str| usize::from(width).saturating_sub(2 + 1 + counts.width());
    let mut counts = counts(file, deleted);
    if file.deleted && room_for(&counts) < name.width().min(NAME_MIN) {
        counts = numbers(file);
    }
    let room = room_for(&counts);
    let name = super::super::rows::clip(&name, u16::try_from(room).unwrap_or(u16::MAX));
    let left = room.saturating_sub(name.width() + 1);
    let mut spans = vec![Span::raw("  "), Span::raw(name)];
    if left > 1 && !dir.is_empty() {
        let dir = super::super::rows::clip(&dir, u16::try_from(left).unwrap_or(u16::MAX));
        spans.push(Span::styled(format!(" {dir}"), theme::faint()));
    }
    let used: usize = spans.iter().map(Span::width).sum();
    let pad = usize::from(width)
        .saturating_sub(used + counts.width())
        .max(1);
    spans.push(Span::raw(" ".repeat(pad)));
    spans.push(Span::styled(counts, theme::dim()));
    Line::from(spans)
}

/// 路径拆成目录（带结尾的 `/`，没有的是空的）和文件名。
fn split(path: &str) -> (String, String) {
    match path.rfind('/') {
        Some(at) if at + 1 < path.len() => (path[..=at].to_string(), path[at + 1..].to_string()),
        _ => (String::new(), path.to_string()),
    }
}

#[cfg(test)]
mod tests {
    use super::{row, split};
    use crate::transcript::Changed;

    #[test]
    fn a_row_is_the_name_the_dim_directory_and_the_counts_at_the_right() {
        let file = Changed {
            path: "/w/src/ui/sidebar.rs",
            added: 12,
            removed: 3,
            deleted: false,
        };
        let line = row(&file, 36, "已删除");
        let text = line.to_string();
        assert_eq!(unicode_width::UnicodeWidthStr::width(text.as_str()), 36);
        assert!(text.starts_with("  sidebar.rs /w/src/ui/"), "{text:?}");
        assert!(text.ends_with(" +12 -3"), "{text:?}");
        // 放不下：先截目录，文件名留着。
        let narrow = row(&file, 24, "已删除").to_string();
        assert!(narrow.starts_with("  sidebar.rs "), "{narrow:?}");
        assert!(narrow.ends_with("+12 -3"), "{narrow:?}");
        assert!(unicode_width::UnicodeWidthStr::width(narrow.as_str()) <= 24);
    }

    /// CT-9c：删掉了的文件照时间线写「已删除 · -3」（原来 `+0 -3`）；删以前加过行的两个数都写；窄得文件名留不下 8 列的只写
    /// `-3`，文件名照旧留着（中文、表情结尾的名字）。
    #[test]
    fn a_deleted_file_says_so_like_the_timeline() {
        let gone = Changed {
            path: "/w/文档/走了😀",
            added: 0,
            removed: 3,
            deleted: true,
        };
        let width = |text: &str| unicode_width::UnicodeWidthStr::width(text);
        let text = row(&gone, 38, "已删除").to_string();
        assert_eq!(width(&text), 38, "{text:?}");
        assert!(text.starts_with("  走了😀 /w/文档/"), "{text:?}");
        assert!(text.ends_with(" 已删除 · -3"), "{text:?}");
        assert!(!text.contains("+0"), "{text:?}");
        let english = row(&gone, 38, "deleted").to_string();
        assert!(english.ends_with(" deleted · -3"), "{english:?}");
        // 删以前在这个会话里加过行：两个数都写。
        let edited = Changed {
            added: 2,
            ..gone.clone()
        };
        let text = row(&edited, 38, "已删除").to_string();
        assert!(text.ends_with(" 已删除 · +2 -3"), "{text:?}");
        // 窄：文件名留不下 8 列，只写删了几行。
        let long = Changed {
            path: "/w/很长很长的名字.txt",
            ..gone.clone()
        };
        let narrow = row(&long, 20, "已删除").to_string();
        assert!(narrow.ends_with(" -3"), "{narrow:?}");
        assert!(!narrow.contains("已删除"), "{narrow:?}");
        assert!(narrow.starts_with("  很长"), "{narrow:?}");
        assert!(width(&narrow) <= 20, "{narrow:?}");
        // 名字短的，放得下自己就写全。
        let short = row(&gone, 20, "已删除").to_string();
        assert!(short.ends_with(" 已删除 · -3"), "{short:?}");
        assert!(short.starts_with("  走了😀"), "{short:?}");
    }

    #[test]
    fn a_path_splits_into_its_directory_and_name() {
        assert_eq!(split("a/b/c.rs"), ("a/b/".into(), "c.rs".into()));
        assert_eq!(split("c.rs"), (String::new(), "c.rs".into()));
        assert_eq!(split("a/b/"), (String::new(), "a/b/".into()));
    }
}
