//! 提示：浮在输入框上方的圆角小框，停一会儿自己消失。属于 head 层。

use super::geo::{self, Geo};
use super::screen::Screen;
use super::style::{Line, Role, Sty};
use super::{text, theme, tx};
use crate::base::fmt;

#[derive(Default)]
pub struct Toast {
    pub text: String,
    /// 好消息（边框绿色）。
    pub good: bool,
}

/// 框里一行放得下几列字。
pub fn room(g: &Geo) -> usize {
    (g.text_w as usize).saturating_sub(4)
}

impl Toast {
    /// 每一行从哪一截起、有多长，至多 `most` 行；再宽也不超过 `inner` 列。最后一行写到末尾，放不下的画的时候截。
    #[inline(never)]
    fn rows(&self, inner: usize, most: usize) -> Vec<(&str, usize)> {
        let (mut at, mut rows, mut rest) = (Vec::new(), Vec::new(), &*self.text);
        while !rest.is_empty() && at.len() < most {
            let (mut n, mut next) = (0, 0);
            while let Some(more) = rest.get(next..) {
                let end = next + fmt::find(more.as_bytes(), tx::SEP.as_bytes()).unwrap_or(more.len());
                if text::width(rest.get(..end).unwrap_or_default()) > inner {
                    break;
                }
                (n, next) = (end, end + tx::SEP.len());
            }
            if n == 0 {
                text::wrap(rest, inner, &mut rows);
                n = rows[0].1 as usize;
                next = n;
            }
            at.push((rest, n));
            rest = rest.get(next..).unwrap_or_default();
        }
        if let Some(last) = at.last_mut() {
            last.1 = last.0.len();
        }
        at
    }

    /// 连边框占几行。
    #[cold]
    pub fn height(&self, g: &Geo) -> u16 {
        self.rows(room(g), 99).len() as u16 + 2
    }

    /// 画在第 `bottom` 行以上，交回框是从哪一行起的。一行放不下的折行，先在「·」那里断开，断处不写它；高度不够的截在最后一行；
    /// 一行字的地方都没有就不画。框里的字和输入框里的字左对齐。
    pub fn draw(&self, scr: &mut Screen, g: &Geo, bottom: u16, line: &mut Line) -> u16 {
        let border = Sty::of(if self.good { Role::Good } else { Role::Dim });
        let inner = text::width(&self.text).min(room(g));
        let at = self.rows(inner, (bottom as usize).saturating_sub(1));
        if at.is_empty() {
            return bottom + 1;
        }
        let top = bottom - 1 - at.len() as u16;
        for y in top..=bottom {
            geo::clear(line);
            geo::pad(line, (g.text_x as usize).saturating_sub(2), theme::TEXT);
            if let Some(&(said, n)) = at.get(((y - top) as usize).wrapping_sub(1)) {
                line.push("│ ", border);
                let used = line.cut(said[..n].trim_end_matches(' '), inner, theme::TEXT);
                geo::pad(line, inner - used, theme::TEXT);
                line.push(" │", border);
            } else {
                line.push(if y == top { "╭" } else { "╰" }, border);
                geo::rep(line, "─", inner + 2, border);
                line.push(if y == top { "╮" } else { "╯" }, border);
            }
            scr.line(y, line);
        }
        top
    }
}
