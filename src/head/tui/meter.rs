//! 数字的写法：token 数的缩写、用时、百分比、上下文的那一根条。属于 head 层。

use super::opt;
use super::style::{Line, Role, Sty};
use crate::base::split::lean;
use crate::base::fmt::{self, half_even};

/// 十分之几写成 `12.3`，整数不带 `.0`。
fn tenths(t: u64, out: &mut String) {
    fmt::num(t / 10, out);
    if t % 10 != 0 {
        out.push('.');
        fmt::num(t % 10, out);
    }
}

/// token 数的缩写：`950`、`12.3k`、`1.4M`、`1B`（一位小数、半数取偶）。
pub fn short(n: u64, out: &mut String) {
    if n < 1000 {
        return fmt::num(n, out);
    }
    let mut unit = 1000;
    for mark in ["k", "M", "B"] {
        let t = half_even(n * 10, unit);
        if t < 10_000 || mark == "B" {
            tenths(t, out);
            return out.push_str(mark);
        }
        unit *= 1000;
    }
}

/// 人写的 token 数：`200000`、`200k`、`1.5m`，不分大小写。看不懂的、大得装不下的是 `None`。
#[lean]
pub fn parse(s: &str) -> Option<u64> {
    let (digits, unit) = match s.as_bytes().last()? {
        b'k' | b'K' => (&s[..s.len() - 1], 1000),
        b'm' | b'M' => (&s[..s.len() - 1], 1_000_000),
        _ => (s, 1),
    };
    let (whole, part) = digits.split_once('.').unwrap_or((digits, "0"));
    let all = |s: &str| !s.is_empty() && s.len() <= 12 && s.bytes().all(|b| b.is_ascii_digit());
    if !all(whole) || !all(part) || unit == 1 && digits.len() > whole.len() {
        return None;
    }
    let tens = 10u64.pow(part.len() as u32);
    Some(fmt::parse_u64(whole)? * unit + fmt::parse_u64(part)? * unit / tens)
}

/// 时长：`12s`、`1m 05s`、`1h 02m 05s`。
pub fn clock(secs: u64, out: &mut String) {
    if secs >= 3600 {
        fmt::num(secs / 3600, out);
        out.push_str("h ");
        fmt::two(secs / 60 % 60, out);
        out.push_str("m ");
        fmt::two(secs % 60, out);
    } else if secs >= 60 {
        fmt::num(secs / 60, out);
        out.push_str("m ");
        fmt::two(secs % 60, out);
    } else {
        fmt::num(secs, out);
    }
    out.push('s');
}

/// 一段用时：不到一分钟写一位小数 `16.9s`，再长写 `1m 05s`。
pub fn elapsed(ms: u64, out: &mut String) {
    let t = half_even(ms, 100);
    if t >= 600 {
        return clock(t / 10, out);
    }
    fmt::num(t / 10, out);
    out.push('.');
    fmt::num(t % 10, out);
    out.push('s');
}

/// 四舍五入到整秒、至少 1。
pub fn whole_secs(ms: u64) -> u64 {
    ((ms + 500) / 1000).max(1)
}

/// `part / all` 的百分比，一位小数、整数不带 `.0`（上下文占用）。
#[inline(always)] // 少用的 `/status` 也用它，不写的话平常走的代码里另留一份
pub fn percent(part: u64, all: u64, out: &mut String) {
    tenths(half_even(part * 1000, all.max(1)), out);
}

/// `(C68%)`：缓存命中 ÷ 输入；不到 99 取整（正好一半进位），再高写一位小数。输入是 0 时什么都不写。
pub fn cached(cache: u64, input: u64, out: &mut String) {
    if input == 0 {
        return;
    }
    out.push_str("(C");
    if cache * 100 < input * 99 {
        fmt::num((cache * 200 + input) / (input * 2), out);
    } else {
        percent(cache, input, out);
    }
    out.push_str("%)");
}

/// 上下文的那一根条画成了什么样：一共几格，占了几格，自动压缩的线落在第几格（没有这条线的是一共几格）。上色只看它，不认画的是哪两个字：人能改，
/// 也可能改成一样的。
pub type Cells = [u8; 3];

/// 上下文的那一根条，至多 `tui.context_bar_width` 格，窄的地方 `room` 格，接在 `out` 后面。占了的四舍五入，用过就至少一格，不然用得少时看不出
/// 有它。`window` 不能是 0，`line` 是自动压缩的线，没有的是最大的数。颜色由 [`tint`] 画。
#[cold]
#[inline(never)]
pub fn bar(used: u64, window: u64, line: u64, room: u64, out: &mut String) -> Cells {
    let room = room.min(opt::BAR_WIDTH.get() as u64);
    let full = ((used.min(window) * room * 2 + window) / (window * 2)).max((used > 0) as u64);
    (0..room).for_each(#[cold] |i| out.push(if i < full { opt::ICON_BAR_FULL } else { opt::ICON_BAR_EMPTY }.char()));
    [room, full, if line > window { room } else { (line * room / window).min(room.saturating_sub(1)) }].map(#[cold] |n| n as u8)
}

/// 把 `s` 开头的 [`bar`] 画上颜色：占了的强调色，没占的次要的字的颜色，压缩的线落在的那一格警示色，字不变。交回它有几个字节。
#[cold]
#[inline(never)]
pub fn tint(s: &str, [all, full, at]: Cells, line: &mut Line) -> usize {
    let mut n = 0;
    for (i, c) in (0..all).zip(s.chars()) {
        let end = n + c.len_utf8();
        line.push(&s[n..end], Sty::of(if i == at { Role::Warn } else if i < full { Role::Accent } else { Role::Dim }));
        n = end;
    }
    n
}

#[cfg(test)]
mod tests {
    use super::*;

    fn s(f: impl Fn(&mut String)) -> String {
        let mut out = String::new();
        f(&mut out);
        out
    }

    #[test]
    fn numbers_read_like_the_old_one() {
        let sh = |n| s(|o| short(n, o));
        assert_eq!([sh(950), sh(12_340), sh(1_350_000), sh(1_000_000_000), sh(13_000), sh(999_960)], ["950", "12.3k", "1.4M", "1B", "13k", "1M"]);
        // 半数取偶
        assert_eq!([sh(12_250), sh(12_350)], ["12.2k", "12.4k"]);
        let cl = |n| s(|o| clock(n, o));
        assert_eq!([cl(12), cl(65), cl(3725)], ["12s", "1m 05s", "1h 02m 05s"]);
        let el = |n| s(|o| elapsed(n, o));
        assert_eq!([el(16_940), el(1000), el(59_960), el(65_000), el(250)], ["16.9s", "1.0s", "1m 00s", "1m 05s", "0.2s"]);
        let ca = |c, i| s(|o| cached(c, i, o));
        assert_eq!([ca(68, 100), ca(675, 1000), ca(996, 1000), ca(100, 100), ca(1, 0)], ["(C68%)", "(C68%)", "(C99.6%)", "(C100%)", ""]);
        assert_eq!(s(|o| percent(5100, 1_000_000, o)), "0.5");
        assert_eq!([whole_secs(100), whole_secs(2500)], [1, 3]);
    }

    /// 上下文的那一根条：几格占了、哪一格是警示色，都和旧版的 `status_box::bar` 一样；颜色只换样式，不换字。
    #[test]
    fn the_context_bar_matches_the_old_one() {
        const NONE: u64 = u64::MAX;
        // 每一格：占了的 `a`，没占的 `d`，警示色的 `W`（占了）、`w`（没占）。
        let look = |used, window, line, room| {
            let mut text = String::new();
            let cells = bar(used, window, line, room, &mut text);
            assert!(text.chars().all(|c| crate::head::tui::text::width(c.encode_utf8(&mut [0; 4])) == 1));
            text.push_str("  后面的字😀");
            let mut l = Line::new();
            let n = tint(&text, cells, &mut l);
            assert_eq!((l.text.as_str(), &text[n..]), (&text[..n], "  后面的字😀"));
            let role = |i: usize| l.spans.iter().find(|s| s.0 as usize > i).unwrap().1;
            l.text
                .char_indices()
                .map(|(i, c)| match (c, role(i)) {
                    ('▰', r) if r == Sty::of(Role::Accent) => 'a',
                    ('▱', r) if r == Sty::of(Role::Dim) => 'd',
                    ('▰', r) if r == Sty::of(Role::Warn) => 'W',
                    ('▱', r) if r == Sty::of(Role::Warn) => 'w',
                    x => panic!("{x:?}"),
                })
                .collect::<String>()
        };
        for (used, window, line, room, want) in [
            (0, 100_000, 80_000, 99, "ddddddddddddddddwddd"),
            // 用过就至少一格；四舍五入。
            (1, 1_000_000, 800_000, 20, "adddddddddddddddwddd"),
            (31_300, 100_000, 80_000, 20, "aaaaaaddddddddddwddd"),
            (32_500, 100_000, 80_000, 20, "aaaaaaadddddddddwddd"),
            (50_000, 100_000, 80_000, 20, "aaaaaaaaaaddddddwddd"),
            // 刚好在线上、过了线、比窗口还多。
            (80_000, 100_000, 80_000, 20, "aaaaaaaaaaaaaaaawddd"),
            (90_000, 100_000, 80_000, 20, "aaaaaaaaaaaaaaaaWadd"),
            (250_000, 100_000, 80_000, 20, "aaaaaaaaaaaaaaaaWaaa"),
            // 没有压缩的线；线就是窗口那么大的不越过最后一格。
            (50_000, 100_000, NONE, 20, "aaaaaaaaaadddddddddd"),
            (50_000, 100_000, 100_000, 20, "aaaaaaaaaadddddddddw"),
            // 窄的。
            (31_300, 100_000, 80_000, 7, "aadddwd"),
            (0, 100_000, 80_000, 1, "w"),
            (31_300, 100_000, 80_000, 1, "W"),
            (31_300, 100_000, 80_000, 0, ""),
        ] {
            assert_eq!(look(used, window, line, room), want, "{used}/{window}，线 {line}，{room} 格");
        }
        // 照旧版的浮点写法逐个比。
        for i in 0..20_000u64 {
            let (window, room) = (i * 7919 % 300_007 + 1, i % 21);
            let (used, line) = (i * 104_729 % (window * 5 / 4 + 1), window * (i % 101) / 100);
            let line = if line == 0 { NONE } else { line };
            let full = if used == 0 { 0 } else { (((used as f64 / window as f64) * room as f64).round() as u64).max(1) }.min(room);
            let mark = (line != NONE && room > 0).then(|| (((line as f64 / window as f64) * room as f64).floor() as u64).min(room - 1));
            let mut text = String::new();
            let at = bar(used, window, line, room, &mut text)[2] as u64;
            assert_eq!((text.chars().filter(|&c| c == '▰').count() as u64, text.chars().count() as u64), (full, room), "{used}/{window}，{room} 格");
            assert!(!text.contains("▱▰") && Some(at).filter(|&a| a < room) == mark, "{line}/{window}，{room} 格：{at}，{mark:?}");
        }
        assert_eq!(tint("模型▰", [0; 3], &mut Line::new()), 0);
    }

    /// 格数、两种字都能改：上色只照画的时候记下的格数，两种字一样、一个字几个字节都不要紧；只收占一列的一个字。
    #[test]
    fn the_context_bar_is_drawn_with_what_the_config_says() {
        let _back = opt::Back;
        let look = |width: &str, full: &str, empty: &str| {
            assert_eq!(opt::config(&[("tui.context_bar_width", width), ("icon.bar_full", full), ("icon.bar_empty", empty)]), []);
            let mut text = String::new();
            let cells = bar(50, 100, 80, 99, &mut text);
            text.push_str("  ▰#后面的😀");
            let mut l = Line::new();
            let n = tint(&text, cells, &mut l);
            assert_eq!((l.text.as_str(), &text[n..]), (&text[..n], "  ▰#后面的😀"));
            let mut from = 0;
            l.spans.iter().map(|&(to, s)| format!("{}{}", match s.role { Role::Accent => 'a', Role::Dim => 'd', _ => 'w' }, &l.text[core::mem::replace(&mut from, to as usize)..to as usize])).collect::<Vec<_>>().join(" ")
        };
        assert_eq!(look("10", "#", "-"), "a##### d--- w- d-");
        assert_eq!(look("10", "█", "·"), "a█████ d··· w· d·");
        assert_eq!(look("5", "=", "="), "a=== d= w=");
        assert_eq!(look("10", "━", " "), "a━━━━━ d    w  d ");
        assert_eq!(look("1", "▰", "▱"), "w▰");
        let mut text = String::new();
        opt::config(&[("tui.context_bar_width", "200")]);
        assert_eq!((bar(199, 200, u64::MAX, 999, &mut text), text.chars().count()), ([200, 199, 200], 200));
        for bad in ["中", "##", "", "😀", "\t"] {
            assert_eq!(opt::config(&[("icon.bar_full", bad), ("icon.bar_empty", bad)]).len(), 2, "{bad:?}");
            assert_eq!([opt::ICON_BAR_FULL, opt::ICON_BAR_EMPTY].map(|o| o.char()), ['▰', '▱']);
        }
    }
}
