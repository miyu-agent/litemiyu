//! 输入历史、`/jump` 的列表框：几条的下面（窗口宽的在右边）写着选中那一条的全文，再隔一条横线是搜索那一行。排法照旧版的
//! `ui/history/`。别的列表要用，在 [`super::menu::Kind::peeks`] 里写上，交来的几格照 [`item`] 写。属于 head 层。

use crate::base::split::lean;
use std::sync::Arc;

use super::geo::{self, Geo};
use super::menu::{self, Menu, tint};
use super::style::{BOLD, Bg, Line, Role, Sty, UNDER};
use super::{opt, text, theme, tx, words};
use crate::base::disk::Out;
use crate::base::fmt;
use crate::base::opt::nth;

/// 预览放右边：窗口至少多少列、框里放字的地方至少多少列；列表占百分之几、至少几列。
const SIDE_FROM: u16 = 100;
const SIDE_ROOM: u16 = 60;
const SHARE: u16 = 50;
const SHARE_MIN: u16 = 28;
/// `tui.history_rows` 是 0 时，列几条照窗口的高，不出这两个数。
const ROWS_MIN: u16 = 8;
const ROWS_MAX: u16 = 20;
/// 地方不够的时候，预览先缩，列表至少留几条。
const KEEP: u16 = 3;

/// 每一条只列、只搜前这么多字节：预览里露得出来的都搜得到，很长的一条也不拖慢搜索。
pub const HEAD: usize = 1 << 10;
/// 夹在一块（贴的长的字、图片）的两头，列表里照它上底色。洗过的字里没有它。
pub const CHIP: char = '\u{1}';

/// 框里从上往下：几条，预览几行字，搜索那一行和它上面的横线。
#[derive(Clone, Copy, Default, PartialEq)]
#[cfg_attr(test, derive(Debug))]
pub struct Shape {
    pub rows: u16,
    /// 预览几行；0 是没有。
    pub tall: u16,
    /// 预览在右边的，中间那条竖线在框里第几列；0 是在下面，外面套一个小框。
    pub side: u16,
    pub find: bool,
}

impl Shape {
    /// 一共 `total` 条，输入框上面剩下 `room` 行。照全部的条数算，不照搜到的：筛少了框不缩。
    #[lean]
    pub fn of(g: &Geo, total: usize, room: u16) -> Shape {
        let wide = g.text_w + 2;
        let side = if g.w >= SIDE_FROM && wide >= SIDE_ROOM { (wide * SHARE / 100).max(SHARE_MIN) } else { 0 };
        let tall = opt::HISTORY_PREVIEW.get() as u16;
        // 上下边框、横线、搜索那一行，在下面的预览和它的小框。
        let fixed = if side > 0 { 4 } else { tall + 6 };
        let want = match opt::HISTORY_ROWS.get() as u16 {
            0 => (g.h / 2).saturating_sub(fixed).clamp(ROWS_MIN, ROWS_MAX),
            n => n,
        };
        let (rows, max) = (want.min(total.clamp(1, want as usize) as u16), room.saturating_sub(2));
        let Some(space) = max.checked_sub(2).filter(|s| *s > 0) else { return Shape { rows: rows.min(max), ..Shape::default() } };
        let low = space.saturating_sub(rows.min(KEEP)).min(tall + 2);
        let (rows, tall) = match () {
            _ if side > 0 => (rows.min(space), rows.min(space)),
            _ if low >= 3 => (rows.min(space - low), low - 2),
            _ => (rows.min(space), 0),
        };
        Shape { rows, tall, side, find: true }
    }

    /// 连上下边框一共几行。
    pub fn height(self) -> u16 {
        2 + self.rows + if self.side == 0 && self.tall > 0 { self.tall + 2 } else { 0 } + if self.find { 2 } else { 0 }
    }

    /// 预览一行写几列。
    fn cols(self, g: &Geo) -> u16 {
        (g.text_w + 2).saturating_sub(self.side + if self.side > 0 { 2 } else { 4 }).max(1)
    }
}

/// 列表开着的时候才有的东西。
#[derive(Default)]
pub struct Peek {
    pub shape: Shape,
    /// 一共几条，搜掉的也算。
    pub total: usize,
    /// 全文不在内存里的，到这个文件里读。
    pub from: Option<Arc<Out>>,
    /// 手里的预览是哪一条的（在 [`Menu`] 的 `all` 里从哪起）、照几列几行排的。
    pub at: (u32, u16, u16),
    /// 排好的几行，每行后面一个换行；后面还有几行没有排进来。
    text: String,
    more: usize,
}

impl Peek {
    /// `all` 是列表的几条。
    #[lean]
    pub fn over(all: &str) -> Box<Peek> {
        Box::new(Peek { total: all.lines().count(), at: (u32::MAX, 0, 0), ..Peek::default() })
    }

    /// 照窗口排好，`row` 是选中的那一条；预览要重新写的交回 `true`，这时手里的是空的。
    #[lean]
    pub fn lay(&mut self, g: &Geo, room: u16, row: u32) -> bool {
        self.shape = Shape::of(g, self.total, room);
        let at = (row, self.shape.cols(g), self.shape.tall);
        let new = core::mem::replace(&mut self.at, at) != at;
        if new {
            (self.text, self.more) = (String::new(), 0);
        }
        new && at.2 > 0
    }

    /// 选中的那一条还不在内存里，要再读一次。
    pub fn cold(&self) -> bool {
        self.at.0 == u32::MAX
    }

    /// 选中的那一条的全文。只留露得出的几行。
    #[lean]
    pub fn show(&mut self, all: &str) {
        let (_, cols, tall) = self.at;
        let (mut n, mut last, mut rows) = (0, 0, Vec::new());
        self.text.clear();
        for l in all.trim_end().split('\n') {
            text::wrap(l, cols as usize, &mut rows);
            for &(a, b) in &rows {
                n += 1;
                if n <= tall as usize {
                    last = self.text.len();
                    fmt::put(&mut self.text, &[l[a as usize..b as usize].trim_end_matches(' '), "\n"]);
                }
            }
        }
        // 放不下的，最后一行让给「还有几行」。
        self.more = 0;
        if n > tall as usize {
            self.text.truncate(last);
            self.more = n - (tall as usize - 1);
        }
    }

    /// 预览的第 `k` 行。
    #[lean]
    fn piece(&self, k: u16, line: &mut Line) {
        if self.more > 0 && k + 1 == self.at.2 {
            let mut said = String::new();
            tx::MORE_BELOW.num(self.more as u64, &mut said);
            line.cut(&said, self.at.1 as usize, Sty::of(Role::Dim));
        } else {
            line.push(nth(&self.text, '\n', k as usize), theme::TEXT);
        }
    }

    /// 上边框、横线上接着竖线的那一格换成 `mark`；标题写到了那里的不换。
    #[lean]
    pub fn joint(&self, g: &Geo, mark: &str, line: &mut Line) {
        if self.shape.side > 0 {
            let at = text::fit(&line.text, (g.text_x - 2 + self.shape.side) as usize).0;
            if line.text[at..].starts_with('─') {
                line.text.replace_range(at..at + mark.len(), mark);
            }
        }
    }
}

/// 列表的一条：`key` 是键，`place` 是全文在文件的哪里（一段原文，谁写的谁认），`ago` 是多久以前，`all` 是洗过的全文，或者它开头至少 [`HEAD`]
/// 个字节，`more` 是全文里有几个换行。
#[lean]
pub fn item(key: &str, place: &str, ago: &str, (all, more): (&str, usize), out: &mut String) {
    let all = &all[..all.floor_char_boundary(HEAD)];
    let (head, rest) = all.split_once('\n').unwrap_or((all, ""));
    // 后面几行不列，只搜：换成空格，还是一行一条。
    fmt::put(out, &[key, "\t", head, "\t", place, "\t", ago, "\t"]);
    if more > 0 {
        out.push_str(words::sep());
        tx::MORE_LINES.num(more as u64, out);
    }
    out.push('\t');
    out.extend(rest.chars().map(|c| if c == '\n' { ' ' } else { c }));
    out.push('\n');
}

/// 框里一行的开头：到放字的地方左边两格为止。
#[lean]
fn start(g: &Geo, line: &mut Line) {
    geo::clear(line);
    geo::pad(line, g.box_x as usize, theme::TEXT);
    line.push("│", Sty::of(Role::Border));
    geo::pad(line, (g.text_x - g.box_x - 3) as usize, theme::TEXT);
}

/// 列表和搜索那一行之间的横线，两头接着框的边。
#[lean]
fn rule(g: &Geo, line: &mut Line) {
    let border = Sty::of(Role::Border);
    geo::clear(line);
    geo::pad(line, g.box_x as usize, theme::TEXT);
    line.push("├", border);
    geo::rep(line, "─", g.box_w as usize - 2, border);
    line.push("┤", border);
}

/// 搜索那一行：打的字，正在打的后面有光标；没有打字的写着 `about`。
#[lean]
fn search(g: &Geo, typed: &str, typing: bool, about: &str, line: &mut Line) {
    menu::open(g, ' ', theme::TEXT, line);
    line.cut(typed, g.text_w.saturating_sub(1) as usize, theme::TEXT);
    if typing {
        words::put(opt::ICON_CARET.char(), "", &mut line.text);
        line.paint(Sty::of(Role::Accent));
    }
    if typed.is_empty() {
        line.cut(about, g.text_w.saturating_sub(1) as usize, Sty::of(Role::Dim));
    }
    menu::close(g, theme::TEXT, line);
}

impl Menu {
    /// 框里的第 `k` 行，从 0 数，上边框不算。
    #[lean]
    pub fn inner(&self, p: &Peek, g: &Geo, k: u16, line: &mut Line) {
        let (s, border) = (p.shape, Sty::of(Role::Border));
        if k < s.rows {
            self.entry(p, g, k, line);
            if s.side > 0 {
                line.push("│ ", border);
                p.piece(k, line);
            }
            return menu::close(g, theme::TEXT, line);
        }
        let k = k - s.rows;
        let low = if s.side == 0 && s.tall > 0 { s.tall + 2 } else { 0 };
        if k == low {
            rule(g, line);
            return p.joint(g, "┴", line);
        }
        if k > low {
            return search(g, &self.typed, self.typing, self.about_search().get(), line);
        }
        start(g, line);
        let (left, right) = if k == 0 { ("╭", "╮") } else { ("╰", "╯") };
        if k == 0 || k + 1 == low {
            line.push(left, border);
            geo::rep(line, "─", g.text_w as usize, border);
            line.push(right, border);
        } else {
            line.push("│ ", border);
            p.piece(k - 1, line);
            geo::pad(line, ((g.text_x + g.text_w - 1) as usize).saturating_sub(text::width(&line.text)), theme::TEXT);
            line.push("│", border);
        }
        menu::close(g, theme::TEXT, line);
    }

    /// 列表的第 `k` 行：放不满的，空的在上面。
    #[lean]
    fn entry(&self, p: &Peek, g: &Geo, k: u16, line: &mut Line) {
        let (n, shown) = (self.len(), p.shape.rows as usize);
        let from = self.top(shown);
        let at = (from + k as usize).checked_sub(shown.saturating_sub(n));
        let picked = at == Some(self.sel) && n > 0;
        let sty = |role| tint(picked, Sty::of(role));
        // 右边到哪一列为止：竖线，或者和框里的字对齐。
        let end = if p.shape.side > 0 { g.text_x - 2 + p.shape.side } else { g.text_x + g.text_w } as usize;
        start(g, line);
        line.mark(if picked { opt::ICON_PROMPT.char() } else { ' ' }, sty(Role::Text));
        if n == 0 && k + 1 == p.shape.rows {
            line.cut(self.none.get(), end - g.text_x as usize, Sty::of(Role::Dim));
        } else if let Some(at) = at {
            let room = |line: &Line| end.saturating_sub(text::width(&line.text));
            // 露着的几条的时间一样宽；一条都没有记下时间的不留这一列。
            let mut ago = 0;
            for i in from..n.min(from + shown) {
                ago = ago.max(text::width(self.time(i)));
            }
            if ago > 0 {
                let used = line.cut(self.time(at), room(line), sty(Role::Dim));
                geo::pad(line, (ago + 1 - used).min(room(line)), sty(Role::Dim));
            }
            let mut label = String::new();
            text::truncate(self.label(at), room(line), &mut label);
            let hits = self.hits(at, &label);
            // `/命令` 的名字。
            let name = if label.starts_with('/') { label.find(char::is_whitespace).unwrap_or(label.len()) } else { 0 };
            let (mut chip, mut i) = (false, 0);
            for (c, _) in text::clusters(&label) {
                let here = i..i + c.len();
                i = here.end;
                if c.starts_with(CHIP) {
                    chip = !chip;
                    continue;
                }
                let mut s = Sty { bg: if chip { Bg::Chip } else { Bg::None }, ..Sty::of(if chip { Role::Chip } else if here.start < name { Role::Accent } else { Role::Dim }) };
                if hits.iter().any(#[cold] |k| here.contains(k)) {
                    s = Sty { role: Role::Accent, ..s }.with(UNDER);
                }
                line.push(c, tint(picked, s).with(if picked { BOLD } else { 0 }));
            }
            line.cut(self.extra(at), room(line), sty(Role::Dim));
        }
        geo::pad(line, end.saturating_sub(text::width(&line.text)), sty(Role::Text));
    }
}

#[cfg(test)]
mod tests {
    use super::super::menu::Kind;
    use super::*;

    /// 照旧版 `ui/history/shape.rs` 的规矩算出来的几种窗口：窗口、一共几条、输入框上面剩几行 → 几条、预览几行、竖线在第几列、一共几行。
    #[test]
    fn the_box_is_laid_out_like_the_old_one() {
        let _back = opt::Back;
        for (w, h, total, room, want) in [
            (80, 24, 13, 17, (5, 6, 0, 17)),
            (80, 24, 13, 20, (8, 6, 0, 20)),
            (80, 50, 40, 46, (13, 6, 0, 25)),
            (80, 14, 13, 9, (5, 0, 0, 9)),
            (50, 24, 3, 20, (3, 6, 0, 15)),
            (120, 50, 40, 46, (20, 20, 51, 24)),
            (120, 50, 13, 46, (13, 13, 51, 17)),
            (100, 30, 40, 26, (11, 11, 42, 15)),
            // 预览先缩，列表留三条；预览露不出一行字的不画。
            (80, 24, 13, 12, (3, 3, 0, 12)),
            (80, 24, 13, 10, (3, 1, 0, 10)),
            // 连搜索那一行都放不下的，只有列表。
            (80, 24, 13, 4, (2, 0, 0, 4)),
        ] {
            let s = Shape::of(&Geo::of(w, h), total, room);
            assert_eq!((s.rows, s.tall, s.side, s.height()), want, "{w}×{h}，{total} 条，{room} 行");
        }
        opt::HISTORY_ROWS.set(3);
        opt::HISTORY_PREVIEW.set(2);
        assert_eq!(Shape::of(&Geo::of(80, 24), 13, 20), Shape { rows: 3, tall: 2, side: 0, find: true });
        opt::config(&[]);
        for (w, room, total) in (20..=200).flat_map(|w| (3..60).map(move |r| (w, r, w as usize * r as usize % 45))) {
            let s = Shape::of(&Geo::of(w, room + 4), total, room);
            assert!(s.rows >= 1 && s.height() <= room, "{w}，{room} 行，{total} 条：{s:?}");
        }
    }

    fn list(kind: Kind) -> Menu {
        let mut all = String::new();
        item("1", "", "刚才", ("修了 b.rs 又改 a\u{301}bc👨‍👩‍👧\n第二行 zebra\n第三行😀", 2), &mut all);
        item("2", "", "12 分钟前", ("/model 某个模型，名字很长很长很长很长很长很长很长很长很长很长很长很长很长很长，结尾是表情😀", 0), &mut all);
        item("", "9 9", "", (&["看 ", "[已粘贴 12 行]", " 修 rs 完"].join("\u{1}"), 0), &mut all);
        Menu::new(kind, all, tx::NO_MATCH)
    }

    /// 排好、写好预览，从上往下画出来的每一行。
    fn drawn(m: &mut Menu, g: &Geo, room: u16) -> Vec<Line> {
        if m.lay(g, room) {
            m.peek.as_mut().unwrap().show("头一行\n\n第三行😀");
        }
        let high = m.height(room);
        (0..high).map(|r| {
            let mut line = Line::new();
            m.draw(g, r, high, &mut line);
            line
        }).collect()
    }

    fn texts(lines: &[Line]) -> Vec<&str> {
        lines.iter().map(|l| l.text.as_str()).collect()
    }

    #[test]
    fn a_narrow_window_has_the_preview_below_and_a_wide_one_beside() {
        let _back = opt::Back;
        opt::HISTORY_PREVIEW.set(3);
        let mut m = list(Kind::History);
        m.sel = 1;
        assert_eq!(texts(&drawn(&mut m, &Geo::of(50, 24), 20)), [
            " ╭─ 历史  3 条 ─────────────────────────────────╮",
            " │            看 [已粘贴 12 行] 修 rs 完        │",
            " │❯ 12 分钟前 /model 某个模型，名字很长很长很…  │",
            " │  刚才      修了 b.rs 又改 a\u{301}bc👨‍👩‍👧 · +2 行      │",
            " │╭───────────────────────────────────────────╮ │",
            " ││ 头一行                                    │ │",
            " ││                                           │ │",
            " ││ 第三行😀                                  │ │",
            " │╰───────────────────────────────────────────╯ │",
            " ├──────────────────────────────────────────────┤",
            " │  筛选历史…                                   │",
            " ╰─ / 搜索 · Enter 填入输入框 · Esc 关闭 ───────╯",
        ]);
        let mut m = list(Kind::Jump);
        let g = Geo::of(100, 30);
        let lines = drawn(&mut m, &g, 26);
        let bar = |l: &Line, c| l.text.chars().filter(|&k| k == c).count();
        assert_eq!((lines.len(), bar(&lines[0], '┬'), bar(&lines[4], '┴'), bar(&lines[4], '├')), (7, 1, 1, 1), "{:?}", texts(&lines));
        let at = |l: &Line, c| text::width(&l.text[..l.text.find(c).unwrap()]);
        assert!(at(&lines[0], '┬') == at(&lines[4], '┴') && at(&lines[0], '┬') as u16 == g.text_x - 2 + m.peek.as_ref().unwrap().shape.side);
        for (l, piece) in lines[1..4].iter().zip(["头一行", "", "第三行😀"]) {
            assert_eq!(l.text.split('│').nth(2).unwrap().trim(), piece, "{:?}", texts(&lines));
        }
        assert!(lines[5].text.contains("筛选你发过的消息…") && lines[6].text.contains("Enter 跳转"));
    }

    /// 哪种窗口、多少行、搜没搜，每一行都正好一样宽。标题写到竖线那里的，竖线不接上去。
    #[test]
    fn every_row_is_exactly_as_wide_as_the_box() {
        let _back = opt::Back;
        for kind in [Kind::History, Kind::Jump] {
            for w in 20..=200 {
                for (room, typed) in [(20, ""), (20, "修"), (9, "没有的"), (12, "rs"), (4, ""), (3, "")] {
                    let g = Geo::of(w, 24);
                    let mut m = list(kind);
                    m.about = "仅列出最近的消息".into();
                    m.typed = typed.into();
                    m.filter();
                    for l in drawn(&mut m, &g, room) {
                        assert_eq!(text::width(&l.text), (g.box_x + g.box_w) as usize, "{w}，{room} 行：{}", l.text);
                        assert_eq!(l.spans.last().map(|s| s.0 as usize), Some(l.text.len()), "{}", l.text);
                    }
                }
            }
        }
    }

    /// 颜色：时间和没选中的字是暗的，`/命令` 是强调色，块有底色，搜到的字是强调色加下划线；选中的整行一个颜色，字加粗。
    #[test]
    fn colours_follow_the_old_one() {
        let of = |l: &Line, s: &str| {
            let at = l.text.find(s).unwrap_or_else(|| panic!("{}", l.text));
            l.spans.iter().find(|p| p.0 as usize > at).unwrap().1
        };
        let on = |r| Sty::of(r);
        let bar = Sty { bg: Bg::Picked, ..on(Role::OnAccent) };
        let g = Geo::of(80, 24);
        let mut m = list(Kind::History);
        let l = drawn(&mut m, &g, 20);
        assert_eq!([of(&l[2], "12 分"), of(&l[2], "/model"), of(&l[2], "某个")], [on(Role::Dim), on(Role::Accent), on(Role::Dim)]);
        assert_eq!([of(&l[1], "看"), of(&l[1], "[已"), of(&l[1], "修 rs")], [on(Role::Dim), Sty { bg: Bg::Chip, ..on(Role::Chip) }, on(Role::Dim)]);
        assert_eq!([of(&l[3], "❯"), of(&l[3], "刚才"), of(&l[3], "修了"), of(&l[3], " · +2")], [bar, bar, bar.with(BOLD), bar]);
        assert_eq!([of(&l[5], "头一行"), of(&l[13], "筛选")], [on(Role::Text), on(Role::Dim)]);
        // 前面几行的词、后面几行里的词都搜得到，只标头一行里有的。
        m.typed = "rs 修".into();
        m.typing = true;
        m.filter();
        let l = drawn(&mut m, &g, 20);
        let hit = on(Role::Accent).with(UNDER);
        let (up, down) = (&l[2], &l[3]);
        assert_eq!([of(up, "修"), of(up, "rs"), of(up, " 完")], [hit, hit, on(Role::Dim)], "{:?}", texts(&l));
        assert_eq!([of(down, "修"), of(down, "了"), of(down, "rs")], [bar.with(BOLD | UNDER), bar.with(BOLD), bar.with(BOLD | UNDER)]);
        assert_eq!([of(&l[13], "rs 修"), of(&l[13], "▏")], [on(Role::Text), on(Role::Accent)]);
        m.typed = "zebra".into();
        m.filter();
        assert_eq!((m.len(), m.key()), (1, "1"));
    }

    /// 鼠标停在哪一条上就选中哪一条，列表不挪；滚轮一格滚一条；右边的预览算选中的那一条，空着的几行、框的边什么都不是。动了键盘又照选中的来。
    #[test]
    fn the_mouse_picks_without_moving_the_list() {
        let _back = opt::Back;
        let mut all = String::new();
        (1..=40).for_each(|i| item(&i.to_string(), "", "", (&format!("第 {i} 条😀"), 0), &mut all));
        for (g, room) in [(Geo::of(80, 24), 20), (Geo::of(120, 40), 36)] {
            let mut m = Menu::new(Kind::History, all.clone(), tx::NO_MATCH);
            m.lay(&g, room);
            let (rows, side) = (m.peek.as_ref().unwrap().shape.rows, m.peek.as_ref().unwrap().shape.side);
            // 最下面一条是最新的。
            let row = |k: u16| (rows - k + 1).to_string();
            let x = g.text_x + 3;
            assert!(m.point(&g, (x, 1), 0, 0) && m.key() == row(1));
            assert!(m.point(&g, (x, rows), 0, 0) && m.key() == "1" && m.point(&g, (x, 3), 0, 0) && m.key() == row(3));
            assert!(drawn(&mut m, &g, room)[3].text.contains('❯'));
            // 往上滚是更早的，到头停住。
            assert!(m.point(&g, (x, 3), 0, -1) && m.key() == (rows - 1).to_string());
            assert!(m.point(&g, (x, 1), 0, -99) && m.key() == "40" && m.point(&g, (x, rows), 0, 99) && m.key() == "1");
            for k in [0, rows + 1, rows + 3, 99] {
                assert!(!m.point(&g, (x, k), 0, 0) && m.key() == "1", "{k}");
            }
            assert!(m.point(&g, (x, 2), 0, 0));
            if side > 0 {
                assert!(m.point(&g, (g.text_x + side, 5), 0, 0) && m.key() == row(2));
            }
            m.step(false);
            // 选中的又到正中。
            assert_eq!((m.key(), m.top(rows as usize)), (&*rows.to_string(), (40 - rows - rows / 2) as usize));
        }
        // 放不满的，空的在上面；一条都没有的。
        let g = Geo::of(80, 24);
        let mut m = list(Kind::Jump);
        m.lay(&g, 20);
        m.peek.as_mut().unwrap().shape.rows = 5;
        assert_eq!([1, 2, 3, 5].map(|r| (m.point(&g, (9, r), 0, 0), m.sel)), [(false, 2), (false, 2), (true, 0), (true, 2)]);
        m.typed = "没有的".into();
        m.filter();
        assert!(!m.point(&g, (9, 5), 0, 0) && m.sel == 0);
    }

    /// 全文折好，只留露得出的几行；放不下的，最后一行写还有几行；选的、窗口没有变的不用再写。
    #[test]
    fn the_preview_says_how_much_more_there_is() {
        let _back = opt::Back;
        let g = Geo::of(80, 24);
        let mut m = list(Kind::History);
        assert!(m.lay(&g, 20) && !m.lay(&g, 20));
        let mut line = Line::new();
        let mut pieces = |m: &mut Menu, all: &str| -> Vec<String> {
            let p = m.peek.as_mut().unwrap();
            p.show(all);
            (0..p.shape.tall).map(|k| {
                geo::clear(&mut line);
                p.piece(k, &mut line);
                line.text.clone()
            }).collect()
        };
        assert_eq!(pieces(&mut m, "一\n二\n三\n四\n五\n六😀\n\n"), ["一", "二", "三", "四", "五", "六😀"]);
        assert_eq!(pieces(&mut m, "一\n二\n三\n四\n五\n六\n七"), ["一", "二", "三", "四", "五", "⋮ 还有 2 行"]);
        assert_eq!(pieces(&mut m, ""), ["", "", "", "", "", ""]);
        // 一行写 71 列：35 个字。
        let long = "长".repeat(36 * 10);
        let got = pieces(&mut m, &long);
        assert_eq!((got[0].chars().count(), &*got[5]), (35, "⋮ 还有 6 行"));
        m.step(false);
        assert!(m.lay(&g, 20) && m.lay(&Geo::of(70, 24), 20));
    }
}
