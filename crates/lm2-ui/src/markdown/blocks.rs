//! 自成一块的几样：代码块（蓝图 `tui.md`「她的回答：Markdown」第 7 条），块级公式。
//!
//! Miyu 把图片、块级公式、mermaid 另排成一张图，画不成图时才照字写；LiteMiyu 界面里不画图（`docs/00-设计.md` 第五节
//! 第 12 条）：公式一律写成 Unicode，mermaid 照代码块写，图片只有 `[图片: …]` 那一行。

use ratatui::style::Style;
use ratatui::text::Span;
use unicode_width::UnicodeWidthStr;

use super::inline::{Folded, Piece};
use super::{MdLine, Renderer, code};
use crate::theme;

/// 围栏代码块收完了没有：`block` 是它在原文里的那一截，最后一个非空行是一排（至少三个）``` 或 ~~~，
/// 而且不是开头那一行。
pub(super) fn closed(block: &str) -> bool {
    let mut lines = block.trim_end().lines();
    let opened = lines.next().is_some();
    let fence =
        |t: &str| t.len() >= 3 && (t.chars().all(|c| c == '`') || t.chars().all(|c| c == '~'));
    opened && lines.last().is_some_and(|l| fence(l.trim()))
}

impl Renderer<'_> {
    /// 代码块：上下两条框线，代码按语言着色，太长的折行。
    pub(super) fn code_block(&mut self) {
        let Some((lang, body)) = self.code.take() else {
            return;
        };
        self.code_lines(&lang, &body);
    }

    /// 块级公式：不转写，照原文写，前后带上 `$$`（复制出去还是公式）；先把前面收着的字排出去，自己占一块。
    pub(super) fn display_math(&mut self, tex: &str) {
        self.flush();
        let tex = tex.trim_matches('\n');
        let text = match tex.contains('\n') {
            true => format!("$$\n{tex}\n$$"),
            false => format!("$${tex}$$"),
        };
        self.emit(vec![Piece::new(text, theme::md_math())], true);
    }

    /// 行内公式：不转写，照原文写，前后带上 `$`，公式色。
    pub(super) fn inline_math(&mut self, tex: &str) {
        self.push(&format!("${tex}$"), theme::md_math());
    }

    pub(super) fn code_lines(&mut self, lang: &str, body: &str) {
        let room = usize::from(self.room());
        // 上面那条照主题的 `frame.code`：左上角、横线（出厂 `╭─ code`）。
        let set = crate::sheet::read(|s| s.frame.code.lines());
        let (corner, line) = (set.top_left, set.horizontal);
        let label = if lang.is_empty() {
            format!("{corner}{line} code ")
        } else {
            format!("{corner}{line} code {lang} ")
        };
        let top = format!("{label}{}", line.repeat(room.saturating_sub(label.width())));
        // 列表这一项头一样就是代码块的：记号写在上面那条框线前面（2026-10-23 review：原来写在框里第一行代码前面）。
        // 回答流着时接着前一截排的（`split.rs`）：上面那条框线前一截画过了，着色接着前一截走到的地方。
        let resuming = self.resuming.take();
        if resuming.is_none() {
            self.frame(top, true);
        }
        // 一个代码块一个着色的：块注释、三引号字符串接到下一行（`tui.md`「代码着色」第 2 条）。
        let mut colors = code::Highlighter::new(self.languages.find(lang));
        if let Some(state) = resuming {
            colors.set_state(state);
        }
        self.code_ends.clear();
        let body = body.trim_end_matches('\n');
        // 接着排的那一截里一行代码都没有（前一截定下来的最后一行后面只有空行，或者紧跟着收尾的围栏）：整段排时这几行空行
        // 去掉了，这里也不画。
        if resuming.is_some() && body.is_empty() {
            self.frame(line.repeat(room), false);
            return;
        }
        for line in body.split('\n') {
            let pieces = colors.line(line);
            let pieces = if pieces.is_empty() {
                vec![Piece::new(" ", Style::new())]
            } else {
                pieces
            };
            self.emit(pieces, true);
            self.code_ends
                .push((self.out.len(), colors.state(), line.is_empty()));
        }
        self.frame(line.repeat(room), false);
    }

    fn frame(&mut self, text: String, first: bool) {
        let lead = self.lead(first);
        let folded = Folded {
            spans: vec![Span::styled(text, theme::dim())],
            links: Vec::new(),
            joined: false,
        };
        self.out.push(MdLine {
            lead,
            folded,
            copy: false,
            details: None,
        });
    }
}
