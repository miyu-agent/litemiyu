//! 水平方向的版面：输入框、正文、footer 各从哪一列起、多宽（宽版和紧凑版两种留白）。属于 head 层。

use super::opt;
use super::style::{Line, Sty};
use crate::base::split::boot;

/// 比这窄或者比这矮就不画界面，只在正中写一句「窗口太小」（照旧版配置界面的做法）。宽 20 起输入框占满整行；
/// 高 10 是 AI 工作、又有话在等时固定的那几行（顶上的空行、空行、流光行、两行待送、空行、三行的输入框、状态行）都有地方。
pub const MIN_W: u16 = 20;
pub const MIN_H: u16 = 10;
/// 留白写得再大，字也至少有这么多列。
const MIN_TEXT: u16 = 8;

#[derive(Clone, Copy, Default, PartialEq, Eq)]
pub struct Geo {
    pub w: u16,
    pub h: u16,
    /// 是首页的那一份，见 [`Geo::home`]。
    pub home: bool,
    /// 输入框（连边框）的左边和宽；正文区同它。
    pub box_x: u16,
    pub box_w: u16,
    pub pad_r: u16,
    /// 框里的字。状态行、流光行、排队的话也从这一列起，右边也对齐。
    pub text_x: u16,
    pub text_w: u16,
    /// 正文每行：`box_x` 起缩进 `indent`，接 2 格槽，再接 `cw` 列内容。
    pub indent: u16,
    pub cw: u16,
}

/// 屏幕上能点的一块。一帧画完记下来，点在哪都照它认。
#[derive(Clone, Copy, Default)]
pub struct Rect {
    pub x: u16,
    pub y: u16,
    pub w: u16,
    pub h: u16,
}

impl Rect {
    pub fn has(&self, x: u16, y: u16) -> bool {
        x >= self.x && x - self.x < self.w && y >= self.y && y - self.y < self.h
    }
}

impl Geo {
    pub fn of(w: u16, h: u16) -> Geo {
        Geo::within(w, h, u16::MAX)
    }

    /// 还没说过话的时候：输入框窄一些，留白照旧。
    pub fn home(w: u16, h: u16) -> Geo {
        Geo { home: true, ..Geo::within(w, h, opt::HOME_WIDTH.get() as u16) }
    }

    /// 输入框不比 `most` 宽。
    #[boot]
    #[inline(never)]
    fn within(w: u16, h: u16, most: u16) -> Geo {
        let num = |o: opt::Opt| o.get() as u16;
        let compact = w < num(opt::COMPACT_BELOW);
        let (side, pad_l, pad_r, percent) = if compact {
            (opt::COMPACT_SIDE_GAP, opt::COMPACT_PAD_LEFT, opt::COMPACT_PAD_RIGHT, 100)
        } else {
            (opt::SIDE_GAP, opt::PAD_LEFT, opt::PAD_RIGHT, opt::WIDTH_PERCENT.get())
        };
        // 乘的时候是 u32：七百多列的窗口乘 90 会超出 u16。
        let mut box_w = ((w as u32 * percent / 100) as u16).min(w.saturating_sub(2 * num(side)));
        if box_w < num(opt::NARROW_BELOW) {
            box_w = w;
        }
        // 窗口窄、留白大的时候：框至少和最窄的窗口一样宽，字至少有 [`MIN_TEXT`] 列，留白让出来。
        box_w = box_w.min(most).max(MIN_W).min(w);
        let spare = box_w.saturating_sub(2 + MIN_TEXT);
        let pad_l = num(pad_l).min(spare.max(2));
        let pad_r = num(pad_r).min(spare.saturating_sub(pad_l));
        let box_x = (w - box_w) / 2;
        let text_w = box_w.saturating_sub(2 + pad_l + pad_r).max(1);
        let text_x = box_x + 1 + pad_l;
        // 正文的右边和框里的字对齐。紧凑版里左边也是，宽版的左边可以改。
        let right = pad_l + text_w;
        let indent = if compact { pad_l - 1 } else { num(opt::BODY_INDENT).min(right.saturating_sub(1 + MIN_TEXT)) };
        Geo { w, h, home: false, box_x, box_w, pad_r, text_x, text_w, indent, cw: right.saturating_sub(indent + 1).max(1) }
    }

    /// 紧凑版里正文不缩进、占满框的：正文的测试写死了每行的字，不跟着留白变。
    #[cfg(test)]
    pub fn flush(w: u16, h: u16) -> Geo {
        let g = Geo::of(w, h);
        if w < opt::COMPACT_BELOW.get() as u16 { Geo { indent: 0, cw: g.box_w.saturating_sub(2).max(1), ..g } } else { g }
    }

    /// 窗口太小，不画界面。
    pub fn small(&self) -> bool {
        self.w < MIN_W || self.h < MIN_H
    }
}

/// 接 `n` 个空格。
pub fn pad(line: &mut Line, n: usize, sty: Sty) {
    const BLANK: &str = "                                                                ";
    let mut left = n;
    while left > 0 {
        let k = left.min(BLANK.len());
        line.push(&BLANK[..k], sty);
        left -= k;
    }
}

/// 把 `s` 接 `n` 遍（边框的横线）。
pub fn rep(line: &mut Line, s: &str, n: usize, sty: Sty) {
    for _ in 0..n {
        line.push(s, sty);
    }
}

/// 清空一行接着用（留着它的缓冲）。叫它的地方多，不内联。
#[inline(never)]
pub fn clear(line: &mut Line) {
    line.text.clear();
    line.spans.clear();
    (line.joined, line.lead) = (false, 0);
}

#[cfg(test)]
mod tests {
    use super::super::footer::{self, Usage};
    use super::super::input::Input;
    use super::super::menu::Menu;
    use super::super::screen::Screen;
    use super::super::status::Pulse;
    use super::super::term::Key;
    use super::super::text;
    use super::super::toast::Toast;
    use super::*;

    /// 一帧写出去的字还原成每一行的字（只认光标定位和样式）。
    fn rows(scr: &Screen, h: u16) -> Vec<String> {
        let mut rows = vec![String::new(); h as usize];
        let bytes = String::from_utf8(scr.pending()).unwrap();
        let (mut y, mut it) = (0, bytes.chars());
        while let Some(c) = it.next() {
            if c != '\x1b' {
                rows[y].push(c);
                continue;
            }
            it.next();
            let mut params = String::new();
            let last = loop {
                let c = it.next().unwrap();
                if ('\x40'..='\x7e').contains(&c) {
                    break c;
                }
                params.push(c);
            };
            if last == 'H' {
                y = params.split(';').next().unwrap().parse::<usize>().unwrap() - 1;
            }
        }
        rows
    }

    /// 一行放不下的提示折行，先在「·」那里断开，一个字都不少；高度不够的截在最后一行；一行字的地方都没有就不画。
    #[test]
    fn a_long_hint_takes_as_many_rows_as_it_needs() {
        let g = Geo::of(40, 30);
        let text = "Enter send · Shift+Enter new line · 结尾是很长的一段中文和表情😀😀 ".repeat(3) + "末尾";
        let toast = Toast { text: text.clone(), good: false };
        let draw = |bottom: u16| {
            let (mut scr, mut line) = (Screen::default(), Line::new());
            scr.reset(40, 30);
            let top = toast.draw(&mut scr, &g, bottom, &mut line);
            let shown = rows(&scr, 30)[top as usize..=bottom as usize].iter().map(|l| l.trim().to_owned()).collect::<Vec<_>>();
            (top, shown)
        };
        let bare = |s: &str| s.replace(['│', ' ', '·'], "");
        let (top, all) = draw(20);
        assert_eq!(bare(&all[1..all.len() - 1].concat()), bare(&text));
        assert!(all.iter().all(|l| text::width(l) == text::width(&all[0]) && text::width(l) <= g.text_w as usize), "{all:?}");
        assert!(all[0].starts_with('╭') && all[all.len() - 1].ends_with('╯') && bare(&all[1]) == "Entersend" && bare(&all[2]) == "Shift+Enternewline", "{all:?}");
        // 正好放得下的那一格、少一格。
        let need = 20 - top;
        assert_eq!((draw(need).0, draw(need).1), (0, all));
        let (top, less) = draw(need - 1);
        assert!(top == 0 && bare(&less[less.len() - 2]).ends_with('…') && less.len() == need as usize, "{less:?}");
        assert_eq!(draw(2).1.len(), 3);
        for bottom in [0, 1] {
            assert_eq!(draw(bottom).0, bottom + 1);
        }
    }

    /// 不管多宽，正文、输入的字、状态行都从同一列起，右边也对齐；宽版的正文可以另外缩进，这里照出厂的。
    #[test]
    fn everything_starts_in_the_column_of_the_typed_text() {
        for g in (MIN_W..400).flat_map(|w| [Geo::of(w, 30), Geo::home(w, 30)]) {
            let body = g.box_x + g.indent + 2;
            assert_eq!((body, body + g.cw), (g.text_x, g.text_x + g.text_w), "{} 列", g.w);
        }
    }

    /// 版面的每一项改了都看得见。
    #[test]
    fn every_setting_of_the_layout_takes_effect() {
        let _back = opt::Back;
        let base = Geo { w: 200, h: 40, home: false, box_x: 10, box_w: 180, pad_r: 2, text_x: 14, text_w: 173, indent: 2, cw: 173 };
        assert!(Geo::of(200, 40) == base);
        let small = Geo { w: 60, h: 40, home: false, box_x: 1, box_w: 58, pad_r: 1, text_x: 4, text_w: 53, indent: 1, cw: 53 };
        assert!(Geo::of(60, 40) == small);
        // 首页的窄一些，窄窗口里和平常的一样；左右居中。
        assert!(Geo::home(200, 40) == Geo { home: true, box_x: 60, box_w: 80, text_x: 64, text_w: 73, cw: 73, ..base });
        assert!(Geo::home(60, 40) == Geo { home: true, ..small });
        opt::HOME_WIDTH.set(50);
        assert!((Geo::home(200, 40).box_x, Geo::home(200, 40).box_w, Geo::home(60, 40).box_w) == (75, 50, 50) && Geo::of(200, 40) == base);
        opt::PAD_LEFT.set(5);
        opt::PAD_RIGHT.set(4);
        opt::BODY_INDENT.set(6);
        assert!(Geo::of(200, 40) == Geo { pad_r: 4, text_x: 16, text_w: 169, indent: 6, cw: 167, ..base });
        opt::WIDTH_PERCENT.set(100);
        opt::SIDE_GAP.set(7);
        assert_eq!((Geo::of(200, 40).box_x, Geo::of(200, 40).box_w), (7, 186));
        opt::COMPACT_PAD_LEFT.set(4);
        opt::COMPACT_PAD_RIGHT.set(3);
        assert!(Geo::of(60, 40) == Geo { pad_r: 3, text_x: 6, text_w: 49, indent: 3, cw: 49, ..small });
        opt::COMPACT_SIDE_GAP.set(5);
        assert_eq!((Geo::of(60, 40).box_x, Geo::of(60, 40).box_w), (5, 50));
        opt::NARROW_BELOW.set(51);
        assert_eq!((Geo::of(60, 40).box_x, Geo::of(60, 40).box_w), (0, 60));
        opt::COMPACT_BELOW.set(60);
        assert_eq!((Geo::of(59, 40).indent, Geo::of(60, 40).indent), (3, 6));
        opt::MENU_ROWS.set(2);
        assert_eq!(Menu::commands("", false).height(30), 4);
    }

    /// 输入框、命令列表、提示、状态行、流光行在任何大小的窗口里都不崩（调试版的减法下溢会崩）；
    /// 够大的窗口里每一行都不超出窗口的宽。
    #[test]
    fn every_part_draws_in_any_window_and_fits_one_that_is_big_enough() {
        draws_everywhere(&[1, 2, 3, 4, 5, 9, 10, 11, 40]);
    }

    /// 版面的配置写到两头也一样，字至少还有 8 列。
    #[test]
    fn extreme_settings_of_the_layout_still_fit() {
        let _back = opt::Back;
        use super::super::opt::*;
        for (compact_below, percent, wide) in [(0, 30, true), (1000, 100, true), (0, 100, true), (1000, 30, false), (0, 30, false)] {
            COMPACT_BELOW.set(compact_below);
            WIDTH_PERCENT.set(percent);
            NARROW_BELOW.set(if wide { 0 } else { 1000 });
            for o in [SIDE_GAP, COMPACT_SIDE_GAP, PAD_LEFT, PAD_RIGHT, COMPACT_PAD_LEFT, COMPACT_PAD_RIGHT, BODY_INDENT] {
                o.set(if wide { 10 } else { 0 });
            }
            if !wide {
                PAD_LEFT.set(2);
                COMPACT_PAD_LEFT.set(2);
            }
            for o in [MAX_ROWS, MENU_ROWS] {
                o.set(if wide { 50 } else { 1 });
            }
            draws_everywhere(&[1, 10, 40]);
        }
    }

    fn draws_everywhere(heights: &[u16]) {
        let mut line = Line::new();
        let mut glow = Vec::new();
        let mut pulse = Pulse::default();
        pulse.begin(0, 0);
        for w in (1..=130).chain([728, 729, 800, 1000, u16::MAX]) {
            for &h in heights {
                let g = Geo::of(w, h);
                assert_eq!(g.small(), w < MIN_W || h < MIN_H);
                assert!(g.box_x as u32 + g.box_w as u32 <= w as u32 && g.text_w >= 1, "{w}×{h}");
                // 正文每行缩进 `indent`，接 2 格槽，再接 `cw` 列，不画出框的右边。
                assert!(g.small() || (g.text_w >= MIN_TEXT && g.cw >= MIN_TEXT && g.indent + 2 + g.cw <= g.box_w), "{w}×{h}");
                let mut scr = Screen::default();
                // 屏幕不替它们截：这里查的是每一部分自己不画出界。
                scr.reset(u16::MAX, h);
                let mut input = Input::default();
                input.key(Key::Char('/'), 0, g.text_w);
                for c in "汉字😀很长的一句话结尾是中文".chars() {
                    input.key(Key::Char(c), 0, g.text_w);
                }
                let ih = input.height(&g, h);
                let y = h.saturating_sub(1 + ih);
                input.draw(&mut scr, &g, (y, ih), &mut line, false, None);
                let menu = Menu::commands("", false);
                let mh = menu.height(y);
                for r in 0..mh {
                    menu.draw(&g, r, mh, &mut line);
                    scr.line(y - mh + r, &line);
                }
                let toast = Toast { text: "一条很长的提示，结尾是中文😀".repeat(3), good: false };
                assert_eq!(toast.draw(&mut scr, &g, 2, &mut line), 0);
                footer::draw(&g, ["供应/deepseek-v4.1-flash", "relays", "medium"], (12, false), (&Usage::default(), 0, &Default::default()), [false; 2], &mut line);
                scr.line(h - 1, &line);
                clear(&mut line);
                footer::wake(&g, 86_400_000, 0, &mut line);
                scr.line(3, &line);
                pulse.render(100_000_000, g.text_x, w.saturating_sub(g.text_x), "", &mut glow);
                if g.small() || w > 1000 {
                    continue;
                }
                let shown = rows(&scr, h);
                for (y, r) in shown.iter().enumerate() {
                    assert!(text::width(r) <= w as usize, "{w}×{h} 第 {y} 行 {} 列：{r:?}", text::width(r));
                }
                let mut glow_text = String::from_utf8(glow.clone()).unwrap();
                while let Some(a) = glow_text.find('\x1b') {
                    let b = a + glow_text[a..].find('m').unwrap();
                    glow_text.replace_range(a..=b, "");
                }
                assert!(text::width(&glow_text) <= w as usize, "{w}×{h} 流光行：{glow_text:?}");
            }
        }
    }
}
