//! 行首的引子、内容还剩几列、块与块之间的空行（蓝图 `tui.md`「她的回答：Markdown」第 2、5、6、15 条）。

use ratatui::text::Span;
use unicode_width::UnicodeWidthStr;

use super::inline::{Folded, Piece};
use super::{Container, MdLine, Renderer};
use crate::theme;

impl MdLine {
    /// 空行：块与块之间的那种（`<details>` 里的空行带着竖线，也算）。图的那一行、`<details>` 的标题那一行不算。
    pub(super) fn is_blank(&self) -> bool {
        let quote = crate::sheet::mark(|m| &m.quote);
        self.folded.spans.is_empty()
            && self.details.is_none()
            && self
                .lead
                .iter()
                .all(|s| s.content.trim().is_empty() || s.content == quote)
    }
}

/// 引子画到内容只剩这么几列为止（窗口窄于它的两倍时照一半；2026-11-30 帮手一百零五，已知没修的第四条：引用套 64 层排在 40 列
/// 里，每一行只剩竖线，字挤在窗口外面）。
const TEXT_ROOM: usize = 10;

impl Renderer<'_> {
    /// 一层引子多宽。
    fn lead_width(container: &Container) -> usize {
        match container {
            Container::Quote | Container::Details => 2,
            Container::Item { marker, .. } => marker.width(),
        }
    }

    /// 画得出来的那几层（编号），照 Miyu 终端的 `shown` 的样子：只画外面的几层和最里面那一层，中间的不再往里缩。Miyu 照层数
    /// 截（16 层）；LiteMiyu 照宽度截（层数另由 [`super::NESTING`] 限）：画了会让内容不到 [`TEXT_ROOM`] 列的，外面的少画几层（嵌套到
    /// 放不下时不再加竖线），最里面那一层一直画。放得下的同原来。
    fn shown(&self) -> impl Iterator<Item = usize> + use<> {
        let len = self.containers.len();
        let width = usize::from(self.width);
        let budget = width.saturating_sub(TEXT_ROOM.min(width / 2));
        let inner = self.containers.last().map_or(0, Self::lead_width);
        let mut cut = len.saturating_sub(1);
        while cut > 0
            && self.containers[..cut]
                .iter()
                .map(Self::lead_width)
                .sum::<usize>()
                + inner
                > budget
        {
            cut -= 1;
        }
        (0..cut).chain((len > cut).then(|| len - 1))
    }

    /// 行首的引子：引用、展开着的 `<details>` 一层一个 `│ `；列表这一项的第一行写记号，别的行写一样宽的空白。只画
    /// [`Self::shown`] 那几层。
    pub(super) fn lead(&mut self, first: bool) -> Vec<Span<'static>> {
        let mut spans = Vec::new();
        for at in self.shown() {
            let container = &mut self.containers[at];
            match container {
                Container::Quote | Container::Details => {
                    spans.push(Span::styled(crate::sheet::mark(|m| &m.quote), theme::dim()));
                }
                Container::Item { marker, used } => {
                    let text = if first && !*used {
                        marker.clone()
                    } else {
                        " ".repeat(marker.width())
                    };
                    spans.push(Span::styled(text, theme::md_list()));
                    if first {
                        *used = true;
                    }
                }
            }
        }
        spans
    }

    /// 内容还剩几列：减去引子（[`Self::shown`] 那几层）。
    pub(super) fn room(&self) -> u16 {
        let lead: usize = self
            .shown()
            .map(|at| Self::lead_width(&self.containers[at]))
            .sum();
        self.width
            .saturating_sub(u16::try_from(lead).unwrap_or(0))
            .max(1)
    }

    /// 分隔线：暗色的 `─`（主题的 `marks.rule`），内容宽度的三分之一，最短 16、最长 40（第 11 条）。
    pub(super) fn rule(&mut self) {
        self.gap();
        let w = usize::from(self.width / 3).clamp(16, 40);
        let rule = crate::sheet::mark(|m| &m.rule).repeat(w);
        self.emit(vec![Piece::new(rule, theme::dim())], true);
    }

    /// 块与块之间空一行；开头不空，已经空着的不再空，`<details>` 的标题紧接着里面的内容。
    /// 在 `<details>` 里的空行带着竖线，竖线不断。
    pub(super) fn gap(&mut self) {
        let skip = self
            .out
            .last()
            .is_none_or(|last| last.is_blank() || (self.just_titled && last.details.is_some()));
        if skip {
            return;
        }
        let inside = self
            .containers
            .iter()
            .any(|c| matches!(c, Container::Details));
        let lead = if inside { self.lead(false) } else { Vec::new() };
        self.out.push(MdLine {
            lead,
            folded: Folded::default(),
            copy: true,
            details: None,
        });
    }
}
