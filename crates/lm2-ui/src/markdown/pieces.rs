//! 收着的行内片段（蓝图 `tui.md`「她的回答：Markdown」）：链接收尾时把收了的字标成链接，整个拿走片段时把没收完的链接
//! 一起挪好起点（review A1）。从 `mod.rs` 挪出来（2026-10-11：到了 500 行）。

use ratatui::style::Style;
use unicode_width::UnicodeWidthStr;

use super::Renderer;
use super::inline::Piece;
use super::links;
use crate::theme;

impl Renderer<'_> {
    /// 链接收完：标题成链；标题和地址不一样的，后面跟 ` <地址>`。图片写成 `[图片: 说明] <地址>`。
    ///
    /// 不画地址的（[`super::Kit::addresses`] 是假的，全屏界面，MD-1）：链接只画标题；标题看不见的（空的、只有空白、
    /// 零宽的字）画地址（地址色，同 `<地址>`），不然这个链接在屏幕上找不到。图片照旧带地址。
    pub(super) fn end_link(&mut self, image: bool) {
        let Some((url, start)) = self.link_starts.pop() else {
            return;
        };
        let start = start.min(self.pieces.len());
        let label: String = self.pieces[start..]
            .iter()
            .map(|p| p.text.as_str())
            .collect();
        for piece in &mut self.pieces[start..] {
            piece.link = Some(url.clone());
        }
        if image {
            // 没写说明的写文件名（2026-09-30 项目主人：原来方括号里空着）。
            if label.trim_end() == self.labels.image.trim_end() {
                let name = links::file_name(&url);
                self.pieces
                    .push(Piece::linked(name, theme::md_image(), &url));
            }
            self.pieces
                .push(Piece::linked("]", theme::md_image(), &url));
        }
        let shown = label.trim();
        if image || (self.addresses && shown != url) {
            self.pieces.extend(links::address(&url));
        } else if shown == url {
            // 只有地址的（`<地址>`）用地址色，和 `<地址>` 里那一截一个样（蓝图第 9 条）。
            let style = self.style().patch(theme::md_url());
            for piece in &mut self.pieces[start..] {
                piece.style = style;
            }
        } else if shown.width() == 0 {
            // 标题看不见：画地址，地址色。
            let style = self.style().patch(theme::md_url());
            self.pieces.push(Piece::linked(url.as_str(), style, &url));
        }
        // 别的（全屏界面里看得见的标题）只画标题（MD-1）：地址在悬停时写在底栏。
    }

    /// 一段话里换行。
    pub(super) fn line_break(&mut self) {
        self.push("\n", Style::new());
    }

    /// 把收着的片段整个拿走（换行时先排、段落收尾、表格的格子）：没收完的链接，已经收了的那一截先标上地址，起点挪到
    /// 新的开头，链接收尾时不再指着拿走以前的位置（review A1，2026-10-11：原来越界崩溃）。
    pub(super) fn take_pieces(&mut self) -> Vec<Piece> {
        let len = self.pieces.len();
        for (url, start) in &mut self.link_starts {
            for piece in &mut self.pieces[(*start).min(len)..] {
                piece.link = Some(url.clone());
            }
            *start = 0;
        }
        self.bare = None;
        std::mem::take(&mut self.pieces)
    }
}
