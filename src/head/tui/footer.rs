//! 输入框下面的一行：左边模型名和供应商，正中有几条后台命令，右边上下文占用和累计用量；还有输入框上面靠右的那一格，挂着的
//! 定时几点到。属于 head 层。

use crate::base::split::lean;
use super::super::cost::Spent;
use super::geo::{self, Geo, Rect};
use super::style::{BOLD, Bg, Line, Role, Sty};
use super::{menu, meter, opt, text, theme, tx, words};
use crate::base::fmt;

const GAP: usize = 2;

/// 这个会话的用量（界面从更新里记下的）。
#[derive(Clone, Copy, Default)]
pub struct Usage {
    /// 上一次请求占了多少上下文。
    pub used: u64,
    /// 累计的输入、输出、缓存命中。
    pub input: u64,
    pub output: u64,
    pub cache: u64,
    /// 缓存断过几次。
    pub breaks: u32,
}

/// 右边的两格：`5.1k/1M(0.5%)` 和 `Σ29.7k(C80%) · $0.42`，没有的是空串；第二格里花费从第几个字节起。`window` 是 0 的不知道窗口多大。
#[inline(always)]
pub(super) fn cells(u: &Usage, window: u64, cost: &Spent) -> (String, String, usize) {
    let (mut ctx, mut total) = (String::new(), String::new());
    if u.used > 0 {
        meter::short(u.used, &mut ctx);
        if window > 0 {
            ctx.push('/');
            meter::short(window, &mut ctx);
            ctx.push('(');
            meter::percent(u.used, window, &mut ctx);
            ctx.push_str("%)");
        }
    }
    if u.input + u.output > 0 {
        words::put(opt::ICON_SUM.char(), "", &mut total);
        meter::short(u.input + u.output, &mut total);
        meter::cached(u.cache, u.input, &mut total);
    }
    let at = total.len();
    cost.put(words::sep(), &mut total);
    (ctx, total, at)
}

/// 这一行怎么写：(模型名, 供应商, 思考强度, 上下文格, 累计格)。宽度不够时先把模型名收成最后一段，再丢花费（累计格从 `at` 起的），
/// 再丢累计，再丢供应商，再丢上下文，再丢思考强度，最后截模型名。正中的后台命令不丢，`width` 是给它留出地方以后的宽。
fn choose<'a>([model, host, effort]: [&'a str; 3], ctx: &'a str, total: &'a str, at: usize, width: usize) -> [&'a str; 5] {
    let last = model.rsplit('/').next().unwrap_or(model);
    let tries = [[model, host, effort, ctx, total], [last, host, effort, ctx, total], [last, host, effort, ctx, &total[..at]], [last, host, effort, ctx, ""], [last, "", effort, ctx, ""], [last, "", effort, "", ""], [last, "", "", "", ""]];
    let fits = |&[m, h, e, c, t]: &[&str; 5]| {
        let after = |s: &str, lead: usize| if s.is_empty() { 0 } else { lead + text::width(s) };
        let left = text::width(m) + after(h, 1) + after(e, text::width(words::sep()));
        let right = text::width(c) + after(t, if c.is_empty() { 0 } else { text::width(words::sep()) });
        left + if right > 0 { GAP + right } else { 0 } <= width
    };
    tries.into_iter().find(fits).unwrap_or(tries[6])
}

/// 能点的一处：鼠标停在上面的加粗、垫一层底色。
fn near(lit: bool, role: Role) -> Sty {
    let sty = Sty::of(role);
    if lit { Sty { bg: Bg::Shade, ..sty.with(BOLD) } } else { sty }
}

/// `effort` 是思考强度的名字；不发强度时是空的、不写。三个名字都是配置里来的，先洗过再量。`jobs` 是有几条后台命令在跑，没有的不写；
/// 它是一个按钮，`aimed` 是选中着，交回它在屏幕上的哪里，和用量从第几列起。`used` 见 [`cells`]。`lit` 是鼠标停在它上面、停在用量上面。
pub fn draw(g: &Geo, [model, host, effort]: [&str; 3], (jobs, aimed): (usize, bool), used: (&Usage, u64, &Spent), lit: [bool; 2], line: &mut Line) -> (Rect, u16) {
    let mut buf = [String::new(), String::new(), String::new()];
    let [b0, b1, b2] = &mut buf;
    let (model, host, effort) = (text::one_line(model, b0), text::one_line(host, b1), text::one_line(effort, b2));
    let (ctx, total, at) = cells(used.0, used.1, used.2);
    let width = g.text_w as usize;
    let mut mid = String::new();
    if jobs > 0 {
        tx::JOBS.num(jobs as u64, &mut mid);
    }
    let mut mid_w = text::width(&mid);
    // 二十来列的窗口、留白改得很大的窄窗口里，写了它就一个字的模型名都放不下：不写。
    if GAP + mid_w >= width {
        mid_w = 0;
    }
    let room = width - if mid_w > 0 { GAP + mid_w } else { 0 };
    let [m, h, e, c, t] = choose([model, host, effort], &ctx, &total, at, room);
    geo::clear(line);
    geo::pad(line, g.text_x as usize, theme::TEXT);
    let left = line.text.len();
    line.cut(m, room, Sty::of(Role::Model).with(BOLD));
    if !h.is_empty() {
        line.push(" ", theme::TEXT);
        line.push(h, theme::DIM);
    }
    if !e.is_empty() {
        line.push(words::sep(), theme::DIM);
        line.push(e, Sty::of(Role::Accent));
    }
    let (mut used, mut spot) = (text::width(&line.text[left..]), Rect::default());
    let right = text::width(c) + text::width(t) + if c.is_empty() || t.is_empty() { 0 } else { text::width(words::sep()) };
    if mid_w > 0 {
        // 写在整行的正中，左右两段的数变了它也不动；碰到了才让开。
        let most = width - mid_w - right - if right > 0 { GAP } else { 0 };
        let at = ((width - mid_w) / 2).min(most).max(used + GAP);
        geo::pad(line, at - used, theme::TEXT);
        line.push(&mid, menu::tint(aimed, near(lit[0], Role::Accent)));
        used = at + mid_w;
        spot = Rect { x: g.text_x + at as u16, y: g.h - 1, w: mid_w as u16, h: 1 };
    }
    geo::pad(line, width.saturating_sub(used + right), theme::TEXT);
    let sty = near(lit[1], Role::Dim);
    line.push(c, sty);
    if !c.is_empty() && !t.is_empty() {
        line.push(words::sep(), sty);
    }
    line.push(t, sty);
    (spot, g.text_x + (width - right) as u16)
}

/// 会话卡住了（见 `Core::clogged`）：[`draw`] 刚画好的这一行重排一遍，照旧版上下文那一格换成红的，用量后面写上为什么，和一个能点的「压缩」。
/// 放不下的先后也照它：模型名收成最后一段，再丢花费、累计、供应商，然后才不写这几个字；上下文也没有写的，这一行不动。`names` 同 [`draw`] 的，
/// `spot`、`from` 是它交回的那两样，跟着换；`cost` 同 [`cells`] 的，`lit` 是鼠标停在用量、按钮上面。交回按钮从第几列起，没有写的是这一行的右边。
#[lean]
pub fn stuck(g: &Geo, names: [&str; 3], cost: &Spent, failed: bool, lit: [bool; 2], spot: &mut Rect, from: &mut u16, line: &mut Line) -> u16 {
    let (sep, end) = (words::sep(), (g.text_x + g.text_w) as usize);
    // 从第 `x` 列起的那一段：它的头一个字节，和它是第几段。
    let find = |x: u16| {
        let b = text::fit(&line.text, x as usize).0;
        (b, line.spans.iter().position(|s| s.0 as usize > b))
    };
    let (b, Some(_)) = find(*from) else { return end as u16 };
    // 知道窗口多大才卡得住：上下文那一格总是到括号为止。
    let c = b + line.text[b..].find(')').map_or(0, |n| n + 1);
    let (sums, mid) = (&line.text[c..], find(spot.x));
    let (red, press, mut paid, mut why, mut buf) = (near(lit[0], Role::Error), tx::COMPACT_NOW.get(), String::new(), String::new(), [const { String::new() }; 3]);
    cost.put(sep, &mut paid);
    fmt::put(&mut why, &[sep, (if failed { tx::COMPACT_FAILED } else { tx::CONTEXT_OVER }).get(), " "]);
    let [b0, b1, b2] = &mut buf;
    let [model, host, effort] = [text::one_line(names[0], b0), text::one_line(names[1], b1), text::one_line(names[2], b2)];
    for n in 0..6 {
        let (mut new, mut right) = (Line::new(), Line::new());
        geo::pad(&mut new, g.text_x as usize, theme::TEXT);
        new.push(model.rsplit('/').next().filter(|_| n > 0).unwrap_or(model), Sty::of(Role::Model).with(BOLD));
        for (lead, sty, s) in [(" ", theme::DIM, if n < 4 { host } else { "" }), (sep, Sty::of(Role::Accent), effort)] {
            if !s.is_empty() {
                new.push(lead, theme::DIM);
                new.push(s, sty);
            }
        }
        right.push(&line.text[b..c], red);
        right.push(if n > 2 { "" } else { sums.strip_suffix(&paid[..]).filter(|_| n > 1).unwrap_or(sums) }, near(lit[0], Role::Dim));
        if n < 5 {
            right.push(&why, red);
            right.push(press, near(lit[1], Role::Error).with(BOLD));
        }
        let (mut used, tail, jobs) = (text::width(&new.text), text::width(&right.text), spot.w as usize);
        if used + if jobs > 0 { GAP + jobs } else { 0 } + GAP + tail > end {
            continue;
        }
        if let (true, (b, Some(i))) = (jobs > 0, mid) {
            // 后台命令几个字还在整行的正中，碰到了才让开。
            let at = (g.text_x as usize + (g.text_w as usize - jobs) / 2).min(end - tail - GAP - jobs).max(used + GAP);
            geo::pad(&mut new, at - used, theme::TEXT);
            new.push(&line.text[b..line.spans[i].0 as usize], line.spans[i].1);
            (spot.x, used) = (at as u16, at + jobs);
        }
        geo::pad(&mut new, end - tail - used, theme::TEXT);
        let len = new.text.len() as u32;
        new.text.push_str(&right.text);
        new.spans.extend(right.spans.iter().map(|s| (len + s.0, s.1)));
        (*from, *line) = ((end - tail) as u16, new);
        return (end - if n < 5 { text::width(press) } else { 0 }) as u16;
    }
    end as u16
}

/// 鼠标底下的链接要去哪里，写满一行（没有的照原来的）：主机名前面的 `用户名@` 写成 `…@`（`https://bank.com@evil.com` 去的是后面那个），放不下的截
/// 后面。主机名自己就放不下的留它的末尾：是谁的看末尾，前面的 `bank.com.` 谁都能写。
#[cold]
#[inline(never)]
pub fn address(g: &Geo, to: &str, line: &mut Line) {
    if to.is_empty() {
        return;
    }
    let host = fmt::find(to.as_bytes(), b"://").map_or(to.len(), |i| i + 3);
    let (mut from, mut end) = (host, to.len());
    for (i, b) in to.bytes().enumerate().skip(host) {
        match b {
            b'/' | b'\\' | b'?' | b'#' => {
                end = i;
                break;
            }
            b'@' => from = i,
            _ => {}
        }
    }
    // 一个字占的列不比字节多。两个 `…` 各占一列：前面的是省掉的主机名，后面的是放不下的路径，不能盖掉主机名的最后一个字。
    from = from.max(end.saturating_sub((g.text_w as usize).saturating_sub(host + 2)));
    while !to.is_char_boundary(from) {
        from += 1;
    }
    geo::clear(line);
    geo::pad(line, g.text_x as usize, theme::TEXT);
    let at = line.text.len();
    for part in [&to[..host], if from > host { "…" } else { "" }, &to[from..]] {
        line.text.push_str(part);
    }
    text::cut(&mut line.text, at, g.text_w as usize);
    line.paint(theme::DIM);
}

/// 接在输入框上面那一行的右端：挂着的定时几点到，不是今天的带上日期。右边和下面的用量对齐；这一行前面写了别的，和它至少空一列，
/// 放不下的只写图标，图标也放不下就不写。`at` 是 0 的，循环的下一次还没有定，也只写图标。
#[lean]
pub fn wake(g: &Geo, at: u64, now: u64, line: &mut Line) {
    let (mut then, mut today) = (String::new(), String::new());
    fmt::local_minute(at, &mut then);
    fmt::local_minute(now, &mut today);
    // `2026-12-23 08:07`：最后 5 个字节是时刻，前面空一格是日期。
    let day = then.len() - 6;
    let (icon, mut tag) = (opt::ICON_WAKEUP.char(), String::new());
    words::put(icon, " ", &mut tag);
    tag.push_str(&then[if then.get(..day) == today.get(..day) { day + 1 } else { day - 5 }..]);
    let room = ((g.text_x + g.text_w) as usize).saturating_sub(text::width(&line.text));
    let gap = !line.text.is_empty() && !line.text.ends_with(' ');
    if let Some(tag) = [&tag[..], &tag[..icon.len_utf8()]].into_iter().skip((at == 0) as usize).find(|t| text::width(t) + gap as usize <= room) {
        geo::pad(line, room - text::width(tag), theme::TEXT);
        line.push(tag, theme::DIM);
    }
}

#[cfg(test)]
mod tests {
    use super::super::keys;
    use super::*;
    use crate::core::log::Cost;

    /// 地址里主机名前面的一段换成 `…`，后面的照写；放不下截后面，主机名总看得到。
    #[test]
    fn an_address_shows_the_host_it_really_goes_to() {
        let g = Geo::of(60, 20);
        let said = |to: &str| {
            let mut line = Line::new();
            address(&g, to, &mut line);
            assert!(text::width(&line.text) <= (g.text_x + g.text_w) as usize);
            line.text[g.text_x as usize..].to_string()
        };
        for (to, want) in [
            ("https://a.example/甲@乙?x=1#😀", "https://a.example/甲@乙?x=1#😀"),
            ("https://bank.example@evil.example/a", "https://…@evil.example/a"),
            ("https://bank.example/@evil.example", "https://bank.example/@evil.example"),
            ("https://bank.example:80@x@evil.example", "https://…@evil.example"),
            ("https://evil.example\\@bank.example/", "https://evil.example\\@bank.example/"),
            ("https://evil.example?@bank.example", "https://evil.example?@bank.example"),
            ("mailto:me@a.example", "mailto:me@a.example"),
            ("docs/说明@2.md", "docs/说明@2.md"),
        ] {
            assert_eq!(said(to), want);
        }
        for (path, name) in ["", "/", "/a😀", "?长"].into_iter().flat_map(|p| [(p, "字😀evil.example"), (p, "evil.example")]) {
            let far = said(&format!("https://{}{name}{path}", "www.bank.example.".repeat(9)));
            assert!(far.starts_with("https://…") && far.contains(name), "{far}");
        }
        let long = said(&format!("https://{}@evil.example/{}", "bank.example.".repeat(9), "长".repeat(60)));
        assert!(long.starts_with("https://…@evil.example/长") && long.ends_with('…'), "{long}");
    }

    /// 鼠标停在按钮、用量上：那一处加粗、垫底色，字和别处都不变；按钮选中着的照旧反色。
    #[test]
    fn what_the_mouse_is_on_stands_out() {
        let g = Geo::of(85, 10);
        let u = Usage { used: 5100, input: 27_100, output: 2600, cache: 21_680, breaks: 0 };
        let row = |aimed, lit| {
            let mut line = Line::new();
            draw(&g, ["供应/m", "relays", "medium"], (2, aimed), (&u, 1_000_000, &Spent::default()), lit, &mut line);
            let mut from = 0;
            let at = |to: u32| line.text[core::mem::replace(&mut from, to as usize)..to as usize].to_owned();
            let parts: Vec<_> = line.spans.iter().map(|s| s.0).map(at).zip(line.spans.iter().map(|s| s.1)).collect();
            (line.text, parts)
        };
        let (text, plain) = row(false, [false; 2]);
        for (aimed, lit, said) in [(false, [true, false], "2 个后台命令"), (false, [false, true], "5.1k/1M(0.5%) · Σ29.7k(C80%)"), (true, [true, false], "2 个后台命令")] {
            let (now, parts) = row(aimed, lit);
            assert_eq!(now, text);
            let on: Vec<_> = parts.iter().filter(|p| !plain.contains(p)).collect();
            assert_eq!(on.iter().map(|p| &*p.0).collect::<String>(), said);
            let bg = if aimed { Bg::Picked } else { Bg::Shade };
            assert!(on.iter().all(|p| p.1.bg == bg && p.1.attr == BOLD), "{on:?}");
        }
    }

    /// 卡住了的：上下文那一格和原因是红的，末尾是按钮；窄了先丢花费、累计，再丢供应商，然后才丢它们，上下文留着（先后照旧版）。
    #[test]
    fn a_stuck_session_says_why_and_ends_with_the_button() {
        let u = Usage { used: 1_200_000, input: 27_100, output: 2600, cache: 21_680, breaks: 0 };
        let mut spent = Spent::default();
        spent.add(&Cost { n: 420_000_000_000, unit: [0; 3] });
        let look = |w, jobs, failed, lit: [bool; 2]| {
            let g = Geo::of(w, 10);
            let mut line = Line::new();
            let names = ["供应/deepseek-v4.1-flash", "relays", "medium"];
            let (mut spot, mut from) = draw(&g, names, (jobs, false), (&u, 1_000_000, &spent), [false, lit[0]], &mut line);
            let press = stuck(&g, names, &spent, failed, lit, &mut spot, &mut from, &mut line);
            let end = g.text_x + g.text_w;
            assert_eq!(text::width(&line.text), end as usize, "{w} 列：{:?}", line.text);
            // 按钮正好盖着那两个字，后台命令的那一格也在它自己的字上。
            assert_eq!(end - press, if line.text.ends_with(" 压缩") { 4 } else { 0 }, "{w} 列：{:?}", line.text);
            assert!(from <= press && spot.x + spot.w <= from, "{w} 列：{:?}", line.text);
            let mut mid = String::new();
            if jobs > 0 {
                tx::JOBS.num(jobs as u64, &mut mid);
            }
            assert!(line.text[text::fit(&line.text, spot.x as usize).0..].starts_with(&mid) && spot.w as usize == text::width(&mid), "{w} 列：{:?}", line.text);
            assert_eq!(line.spans.last().unwrap().0 as usize, line.text.len());
            line
        };
        let line = look(130, 0, false, [false; 2]);
        assert!(line.text.ends_with("  1.2M/1M(120%) · Σ29.7k(C80%) · $0.42 · 上下文超出窗口 压缩"), "{:?}", line.text);
        let red = Sty::of(Role::Error);
        let last = |line: &Line| line.spans[line.spans.len() - 4..].iter().map(|s| s.1).collect::<Vec<_>>();
        assert_eq!(last(&line), [red, theme::DIM, red, red.with(BOLD)]);
        assert_eq!(last(&look(130, 0, false, [false, true])), [red, theme::DIM, red, near(true, Role::Error)]);
        let on = near(true, Role::Error);
        assert_eq!(last(&look(130, 0, false, [true, false])), [on, near(true, Role::Dim), on, red.with(BOLD)]);
        assert!(look(130, 2, true, [false; 2]).text.ends_with("  1.2M/1M(120%) · Σ29.7k(C80%) · $0.42 · 上下文压缩失败 压缩"));
        for (w, want) in [
            (94, "    deepseek-v4.1-flash relays · medium  1.2M/1M(120%) · Σ29.7k(C80%) · 上下文超出窗口 压缩"),
            (85, "    deepseek-v4.1-flash relays · medium        1.2M/1M(120%) · 上下文超出窗口 压缩"),
            (72, "    deepseek-v4.1-flash · medium  1.2M/1M(120%) · 上下文超出窗口 压缩"),
            (71, "    deepseek-v4.1-flash · medium                       1.2M/1M(120%)"),
            (50, "    deepseek-v4.1-flash · medium  1.2M/1M(120%)"),
            (49, "    deepseek-v4.1-flash · medium"),
        ] {
            assert_eq!(look(w, 0, false, [false; 2]).text.trim_end(), want, "{w} 列");
        }
        // 再窄就放不下“12 个后台命令”了。
        for w in 23..=200 {
            for jobs in [0, 1, 12] {
                look(w, jobs, w % 2 == 0, [false; 2]);
            }
        }
        // 放不下原因的，上下文那一格还是红的。
        let line = look(71, 0, false, [false; 2]);
        let (at, whole) = (line.text.find("1.2M").unwrap() as u32, line.text.len() as u32);
        assert!(line.spans.iter().any(|s| s.0 == whole && s.1 == red) && line.spans.iter().all(|s| s.0 <= at || s.0 == whole), "{:?}", line.text);
    }

    #[test]
    fn cells_are_dropped_in_order_as_the_row_narrows() {
        let u = Usage { used: 5100, input: 27_100, output: 2600, cache: 21_680, breaks: 0 };
        let (free, mut paid) = (Spent::default(), Spent::default());
        paid.add(&Cost { n: 420_000_000_000, unit: [0; 3] });
        let (ctx, total, at) = cells(&u, 1_000_000, &paid);
        assert_eq!((ctx.as_str(), total.as_str(), &total[..at]), ("5.1k/1M(0.5%)", "Σ29.7k(C80%) · $0.42", "Σ29.7k(C80%)"));
        let long = ["供应/deepseek-v4.1-flash", "relays", "medium"];
        let pick = |w| choose(long, &ctx, &total, at, w);
        // 24+1+6+3+6 + 2 + 13+3+12+3+5 = 78；每一种写法放得下的最窄的宽，和再窄一列换成的那一种。
        let tries = [
            (78, [long[0], "relays", "medium", "5.1k/1M(0.5%)", "Σ29.7k(C80%) · $0.42"]),
            (73, ["deepseek-v4.1-flash", "relays", "medium", "5.1k/1M(0.5%)", "Σ29.7k(C80%) · $0.42"]),
            (65, ["deepseek-v4.1-flash", "relays", "medium", "5.1k/1M(0.5%)", "Σ29.7k(C80%)"]),
            (50, ["deepseek-v4.1-flash", "relays", "medium", "5.1k/1M(0.5%)", ""]),
            (43, ["deepseek-v4.1-flash", "", "medium", "5.1k/1M(0.5%)", ""]),
            (28, ["deepseek-v4.1-flash", "", "medium", "", ""]),
            (5, ["deepseek-v4.1-flash", "", "", "", ""]),
        ];
        for (i, &(w, want)) in tries.iter().enumerate() {
            assert_eq!(pick(w), want, "{w}");
            assert!(i == 0 || pick(tries[i - 1].0 - 1) == want, "{w}");
        }
        // 不发强度时那一格不写；没有花费的和以前一样
        let (ctx, total, at) = cells(&u, 1_000_000, &free);
        assert_eq!(choose([long[0], "relays", ""], &ctx, &total, at, 61), [long[0], "relays", "", "5.1k/1M(0.5%)", "Σ29.7k(C80%)"]);
        // 窗口不知道时只写用了多少；一个 token 都没用过的什么都不写
        assert_eq!(cells(&Usage { used: 950, ..Usage::default() }, 0, &free).0, "950");
        assert_eq!(cells(&Usage::default(), 1_000_000, &free), (String::new(), String::new(), 0));
        let mut line = Line::new();
        draw(&Geo::of(55, 10), [long[0], "relays", ""], (0, false), (&u, 1_000_000, &paid), [false; 2], &mut line);
        assert_eq!(line.text, "    deepseek-v4.1-flash relays         5.1k/1M(0.5%)");
        draw(&Geo::of(85, 10), long, (0, false), (&u, 1_000_000, &paid), [false; 2], &mut line);
        assert_eq!(line.text, "    供应/deepseek-v4.1-flash relays · medium  5.1k/1M(0.5%) · Σ29.7k(C80%) · $0.42");
        draw(&Geo::of(55, 10), long, (0, false), (&u, 1_000_000, &paid), [false; 2], &mut line);
        assert_eq!(line.text, "    deepseek-v4.1-flash · medium       5.1k/1M(0.5%)");
        assert_eq!(line.spans[line.spans.len() - 3].1, Sty::of(Role::Accent));
        // 配置里来的名字带着转义序列、控制字符：洗掉以后再量宽、再画
        draw(&Geo::of(55, 10), ["供应/\x1b[31mdeepseek\u{9b}2J", "rel\x1b]0;t\x07ays", "med\x07i\tum"], (0, false), (&Usage::default(), 0, &free), [false; 2], &mut line);
        assert_eq!(line.text.trim_end(), "    供应/deepseek relays · medi um");
    }

    /// 有几条后台命令在跑：写在整行的正中，左右两段的数变了也不动，碰到了让开，两边至少空两列。窄了先丢别的，最后截模型名。
    #[test]
    fn the_running_commands_stay_in_the_middle_and_go_last() {
        let named = |w, names: [&str; 3], jobs, used| {
            let u = Usage { used, input: 27_100, output: 2600, cache: 21_680, breaks: 0 };
            let mut line = Line::new();
            draw(&Geo::of(w, 10), names, (jobs, false), (&u, 1_000_000, &Spent::default()), [false; 2], &mut line);
            line
        };
        let row = |w, jobs, used| named(w, ["供应/deepseek-v4.1-flash", "relays", "medium"], jobs, used);
        let col = |line: &Line| text::width(line.text.split_once("1 个后台命令").unwrap().0);
        for (w, used) in [(99, 950), (99, 5100), (130, 5100), (130, 123_456)] {
            let (g, line) = (Geo::of(w, 10), named(w, ["deepseek-v4.1-flash", "relays", "medium"], 1, used));
            assert_eq!(col(&line), (g.text_x + (g.text_w - 12) / 2) as usize, "{}", line.text);
            let at = line.spans.iter().position(|s| line.text[..s.0 as usize].ends_with("后台命令")).unwrap();
            assert_eq!(line.spans[at].1, Sty::of(Role::Accent));
        }
        // 右边那一段过了正中：往左让；左边那一段过了：往右让。都放不下的时候先把模型名收短，再丢累计。
        assert_eq!(named(67, ["m", "h", ""], 1, 5100).text, "    m h               1 个后台命令  5.1k/1M(0.5%) · Σ29.7k(C80%)");
        assert_eq!(row(95, 1, 5100).text, "    供应/deepseek-v4.1-flash relays · medium  1 个后台命令      5.1k/1M(0.5%) · Σ29.7k(C80%)");
        assert_eq!(row(91, 1, 5100).text, "    供应/deepseek-v4.1-flash relays · medium  1 个后台命令  5.1k/1M(0.5%) · Σ29.7k(C80%)");
        assert_eq!(row(90, 1, 5100).text, "    deepseek-v4.1-flash relays · medium  1 个后台命令      5.1k/1M(0.5%) · Σ29.7k(C80%)");
        assert_eq!(row(85, 1, 5100).text, "    deepseek-v4.1-flash relays · medium  1 个后台命令                5.1k/1M(0.5%)");
        assert_eq!(row(55, 1, 5100).text.trim_end(), "    deepseek-v4.1-flash · medium  1 个后台命令");
        assert_eq!(row(35, 1, 5100).text.trim_end(), "    deepseek-v4.1…  1 个后台命令");
        // 再窄就放不下“12345 个后台命令”了。
        for w in 26..=200 {
            let g = Geo::of(w, 10);
            for jobs in [0, 1, 12, 12_345] {
                let line = row(w, jobs, 5100);
                assert_eq!(text::width(&line.text), (g.text_x + g.text_w) as usize, "{w} 列 {jobs} 条：{:?}", line.text);
                let said = format!("{jobs} 个后台命令");
                match line.text.split_once(&said) {
                    None => assert_eq!(jobs, 0, "{w} 列：{:?}", line.text),
                    Some((l, r)) => assert!(l.ends_with("  ") && (r.trim().is_empty() || r.starts_with("  ")), "{w} 列：{:?}", line.text),
                }
            }
        }
    }

    /// 挂着的定时：今天的只写时刻，别的日子带上日期（一年后的同一天也算别的日子）；右端和状态行的右端对齐；放不下只写图标，
    /// 再放不下不写。
    #[test]
    fn a_pending_wakeup_ends_where_the_row_below_ends() {
        let day = 86_400_000;
        // 本机时区 2026-12-22 的零点。
        let zero = (1_797_897_600 - fmt::utc_offset(1_797_897_600).unwrap_or(0)) as u64 * 1000;
        let g = Geo::of(120, 30);
        let end = (g.text_x + g.text_w) as usize;
        let row = |at, now, before: usize| {
            let mut line = Line::new();
            geo::pad(&mut line, before, theme::TEXT);
            wake(&g, at, now, &mut line);
            line
        };
        for (at, now, want) in [
            (zero + 51_720_000, zero, "◷ 14:22"),
            (zero + day - 1, zero, "◷ 23:59"),
            (zero + day, zero + day - 1, "◷ 12-23 00:00"),
            (zero, zero + day, "◷ 12-22 00:00"),
            (zero + 365 * day, zero, "◷ 12-22 00:00"),
            (u64::MAX, zero, "◷ "),
            (0, zero, "◷"),
        ] {
            let line = row(at, now, 0);
            assert!(line.text.trim_start().starts_with(want) && text::width(&line.text) == end, "{want}：{:?}", line.text);
            assert_eq!(line.spans[line.spans.len() - 1].1, theme::DIM);
        }
        assert!(row(0, zero, 0).text.ends_with(" ◷"), "只有图标的也靠到最右");
        for (left, want) in [(7, "◷ 14:22"), (6, "     ◷"), (1, "◷"), (0, "")] {
            assert_eq!(row(zero + 51_720_000, zero, end - left).text[end - left..], *want, "剩 {left} 列");
        }
        // 图标照配置换，只写图标的时候也是它。
        let _back = opt::Back;
        assert_eq!(opt::config(&[("icon.wakeup", "é")]), []);
        for (left, want) in [(7, "é 14:22"), (6, "     é"), (0, "")] {
            assert_eq!(row(zero + 51_720_000, zero, end - left).text[end - left..], *want, "剩 {left} 列");
        }
        assert_eq!(opt::config(&[]), []);
        // 前面是截短了的提示（末尾没有空格）：不贴在一起，也不写出这一行。
        for w in 20..=130 {
            let g = Geo::of(w, 30);
            let mut line = Line::new();
            geo::pad(&mut line, g.box_x as usize, theme::TEXT);
            let mut hint = String::new();
            keys::told(tx::TO_BOTTOM.get(), g.box_w as usize, &mut hint);
            line.push(&hint, theme::DIM);
            wake(&g, zero + 51_720_000, zero, &mut line);
            assert!(text::width(&line.text) <= w as usize, "{w} 列：{:?}", line.text);
            assert!(line.text.split_once('◷').is_none_or(|(before, _)| before.ends_with(' ')), "{w} 列：{:?}", line.text);
        }
    }

    /// 分隔符和累计用量的符号照配置换；分隔符宽了，放不放得下跟着重新算。
    #[test]
    fn the_separator_and_the_sum_sign_follow_the_config() {
        let _back = opt::Back;
        let u = Usage { used: 5100, input: 27_100, output: 2600, cache: 21_680, breaks: 0 };
        let look = |w| {
            let mut line = Line::new();
            draw(&Geo::of(w, 10), ["供应/m", "relays", "medium"], (0, false), (&u, 1_000_000, &Spent::default()), [false; 2], &mut line);
            line.text
        };
        assert_eq!(look(59), "    供应/m relays · medium  5.1k/1M(0.5%) · Σ29.7k(C80%)");
        assert_eq!(opt::config(&[("icon.separator", "｜"), ("icon.sum", "∑")]), []);
        assert_eq!(look(59), "    供应/m relays｜medium    5.1k/1M(0.5%)｜∑29.7k(C80%)");
        assert_eq!(opt::config(&[("icon.separator", " => ")]), []);
        assert_eq!(look(61), "    供应/m relays => medium  5.1k/1M(0.5%) => Σ29.7k(C80%)");
        assert_eq!(look(56), "    m relays => medium  5.1k/1M(0.5%) => Σ29.7k(C80%)");
        assert_eq!(look(55), "    m relays => medium                 5.1k/1M(0.5%)");
    }
}
