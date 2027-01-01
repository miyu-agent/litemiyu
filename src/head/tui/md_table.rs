//! Markdown 表格的画法：列宽照内容，放不下时一格一格收最宽的列，收到保底宽还放不下就改成逐行的「表头：值」。
//! 属于 head 层，由 md.rs 调用。列宽要看完整张表才定：先把整张表看一遍（只记各列的宽，不留内容），
//! 然后正文行来一行画一行。

use crate::base::split::lean;
use super::geo::rep;
use super::md::{DIM, Md, SAME, TEXT, copy};
use super::style::{BOLD, Line, Role, Sty};
use super::text;

/// 一张表格画的时候要的东西。画完留着：从这张表的中间接着排时不用再看一遍。还有排好的各行里（不只是表格的）链接的地址。
#[derive(Default)]
pub struct Table {
    /// 表头那一行在源里的偏移（凭它认是哪张表）；`None` 是没有留着的表，或者这张表不知道在哪。
    pub(super) at: Option<u32>,
    /// 各列 0 左、1 中、2 右。
    aligns: Vec<u8>,
    /// 各列的宽：看的时候是自然宽（这一列各格里最宽的一行，至少 1），看完收到放得下。
    widths: Vec<usize>,
    /// 表头各格排好的字（都在一行缓冲里）和每一格到哪为止。
    head: Line,
    ends: Vec<usize>,
    /// 收到保底宽还放不下：逐行写。
    stacked: bool,
    /// 列宽已经定了：表格看过了 [`LOOK`] 字节，后面的行照这个宽折，不再改它。
    pub(super) settled: bool,
    /// [`Sty::link`] 说的地址；空的是空位。
    pub(super) links: Vec<Box<str>>,
}

impl Table {
    /// 记下 `addr`，交回它是第几个；0 是没有写地址，或者 255 个都用上了：点不开。
    #[cold]
    #[inline(never)]
    pub(super) fn link(&mut self, addr: &str) -> u8 {
        let at = self.links.iter().position(|l| l.is_empty()).unwrap_or(self.links.len());
        if at == u8::MAX as usize || addr.is_empty() {
            return 0;
        }
        if at == self.links.len() {
            self.links.push(Box::default());
        }
        self.links[at] = addr.into();
        at as u8 + 1
    }

    /// 攒到 `least` 个了，就把留着的行 `rows`、正在排的 `now` 都没有用到的地址放掉，别的不挪位置。
    #[cold]
    #[inline(never)]
    pub(super) fn sweep(&mut self, rows: &[Line], now: &Line, least: usize) {
        if self.links.len() < least {
            return;
        }
        for k in (0..self.links.len()).rev() {
            if rows.iter().chain([now, &self.head]).any(|l| l.spans.iter().any(|s| s.1.link as usize == k + 1)) {
                continue;
            }
            if k + 1 == self.links.len() {
                self.links.pop();
            } else {
                self.links[k] = Box::default();
            }
        }
    }
}

/// 列宽至多照表格的头这么多字节定（几百行；平常的表格整张都在里面）：正在流的长表格不用整张留在手里、每一帧整张重看。
pub(super) const LOOK: usize = 64 << 10;

/// 一行里用 `|` 隔开的格子（去掉两头的空白和竖线；`\|` 不算分隔）。
pub(super) struct Cells<'a>(Option<&'a str>);

pub(super) fn cells(line: &str) -> Cells<'_> {
    let t = line.trim();
    let t = t.strip_prefix('|').unwrap_or(t);
    let t = t.strip_suffix('|').filter(|x| !x.ends_with('\\')).unwrap_or(t);
    Cells((!t.is_empty()).then_some(t))
}

impl<'a> Iterator for Cells<'a> {
    type Item = &'a str;
    fn next(&mut self) -> Option<&'a str> {
        let t = self.0?;
        let b = t.as_bytes();
        let bar = (0..b.len()).find(|&i| b[i] == b'|' && (i == 0 || b[i - 1] != b'\\'));
        self.0 = bar.map(|i| &t[i + 1..]);
        Some(t[..bar.unwrap_or(t.len())].trim())
    }
}

/// 是不是有 `n` 个格子的分隔行（`---`、`:--`、`--:`、`:-:`）。
pub(super) fn is_delim(line: &str, n: usize) -> bool {
    let mut k = 0;
    for c in cells(line) {
        let d = c.strip_prefix(':').unwrap_or(c);
        let d = d.strip_suffix(':').unwrap_or(d);
        if d.is_empty() || !d.bytes().all(|b| b == b'-') {
            return false;
        }
        k += 1;
    }
    n > 0 && k == n
}

/// 放不下时把最宽的几列一起压到同样宽（除不尽的多一格，给靠左的），收到保底宽为止。保底宽只看列数。
fn bounded(widths: &mut [usize], room: usize) {
    let floor = match widths.len() {
        1 => 16,
        2 => 14,
        3 | 4 => 10,
        _ => 8,
    };
    let used = |top: usize| widths.iter().map(|&w| w.min(top)).sum::<usize>() + widths.len() * 3 + 1;
    let top = (floor..room).rev().find(|&t| used(t) <= room).unwrap_or(floor);
    let mut left = room.saturating_sub(used(top));
    for w in widths.iter_mut().filter(|w| **w > top) {
        *w = top + (left > 0) as usize;
        left = left.saturating_sub(1);
    }
}

/// 把一行的头 `n` 格排进 `md.il`，每一格到哪为止记进 `md.ends`。缺的格子是空的，多的丢掉。
fn lay(md: &mut Md, line: &str, n: usize) {
    md.il.text.clear();
    md.il.spans.clear();
    md.ends.clear();
    let plain = md.plain();
    let mut it = cells(line);
    for _ in 0..n {
        if let Some(c) = it.next() {
            md.inline(c, plain, true);
        }
        md.ends.push(md.il.text.len());
    }
}

/// `md.il` 里的一行各格把列宽撑到够。
fn stretch(md: &mut Md) {
    let mut from = 0;
    for (w, &end) in md.tab.widths.iter_mut().zip(&md.ends) {
        for l in md.il.text[from..end].split('\n') {
            *w = (*w).max(text::width(l));
        }
        from = end;
    }
}

/// 一张新的表：`head` 是表头那一行。列数照表头。
pub(super) fn begin(md: &mut Md, head: &str, at: Option<u32>) {
    let n = cells(head).count();
    lay(md, head, n);
    for s in &mut md.il.spans {
        s.1 = Sty { role: Role::TableHead, ..s.1.with(BOLD) };
    }
    let t = &mut *md.tab;
    (t.at, t.settled) = (at, false);
    t.aligns.clear();
    t.widths.clear();
    t.widths.resize(n, 1);
    stretch(md);
    // 表头拷进表里（十几个字节）：表画完还留着，草稿的缓冲不能跟着它留下。
    let t = &mut *md.tab;
    t.head.clone_from(&md.il);
    t.ends.clone_from(&md.ends);
}

/// 分隔行定各列往哪边靠。
pub(super) fn aligns(md: &mut Md, delim: &str) {
    md.tab.aligns.extend(cells(delim).map(|c| {
        if !c.ends_with(':') {
            0
        } else if c.starts_with(':') {
            1
        } else {
            2
        }
    }));
}

/// 看一个正文行：只量它把列宽撑到多少。
pub(super) fn widen(md: &mut Md, line: &str) {
    lay(md, line, md.tab.widths.len());
    stretch(md);
}

/// 整张表看完了：列宽收到放得下，还放不下就逐行写。
pub(super) fn fit(md: &mut Md) {
    let room = md.lead().1;
    let t = &mut *md.tab;
    bounded(&mut t.widths, room);
    t.stacked = t.widths.iter().sum::<usize>() + t.widths.len() * 3 + 1 > room;
}

/// 表格的开头：上框线和表头（逐行写的没有）。
pub(super) fn open(md: &mut Md) {
    if md.tab.widths.is_empty() {
        return;
    }
    md.gap();
    if !md.tab.stacked {
        rule(md, ["┌", "┬", "┐"]);
        let (head, ends) = (std::mem::replace(&mut md.tab.head, Line::new()), std::mem::take(&mut md.tab.ends));
        grid(md, &head, &ends);
        (md.tab.head, md.tab.ends) = (head, ends);
    }
}

/// 一个正文行。
pub(super) fn row(md: &mut Md, line: &str) {
    let n = md.tab.widths.len();
    if n == 0 {
        return;
    }
    let first = std::mem::replace(&mut md.first_row, false);
    lay(md, line, n);
    let (il, ends) = (std::mem::replace(&mut md.il, Line::new()), std::mem::take(&mut md.ends));
    if md.tab.stacked {
        // 逐行模式：每个正文行一段，一格一行「表头：值」，段间一条短横线。
        if !first {
            let room = md.lead().1;
            if let Some(mut l) = md.open() {
                rep(&mut l, "─", room.min(16), DIM);
                md.put(l);
            }
        }
        let mut from = 0;
        for c in 0..n {
            let mut t = std::mem::replace(&mut md.tmp, Line::new());
            t.text.clear();
            t.spans.clear();
            title(md.tab, c, &mut t);
            copy(&il, from, ends[c], 0, SAME, &mut t);
            from = ends[c];
            md.flow(&t);
            md.tmp = t;
        }
    } else {
        rule(md, ["├", "┼", "┤"]);
        grid(md, &il, &ends);
    }
    (md.il, md.ends) = (il, ends);
}

/// 逐行模式里一格前面的表头，写成「名字：」。连样式一起拷，里面的链接照样点得开。
#[lean]
fn title(tab: &Table, c: usize, out: &mut Line) {
    let (a, z) = (if c == 0 { 0 } else { tab.ends[c - 1] }, tab.ends[c]);
    let name = &tab.head.text[a..z];
    copy(&tab.head, z - name.trim_start().len(), a + name.trim_end().len(), 0, SAME, out);
    if let Some(last) = out.text.chars().next_back() {
        out.push(if text::char_width(last) > 1 { "：" } else { ": " }, Sty::of(Role::TableHead).with(BOLD));
    }
}

/// 表格收尾：下框线。
pub(super) fn close(md: &mut Md) {
    if !md.tab.widths.is_empty() && !md.tab.stacked {
        rule(md, ["└", "┴", "┘"]);
    }
}

/// 画框里的一行：`il` 里是各格的字，`ends` 是每格到哪为止。各格按列宽折行，这一行有最高的那一格那么高。
fn grid(md: &mut Md, il: &Line, ends: &[usize]) {
    // 各格折好的行（`parts`）和每格的第一行在 `parts` 里的下标（`first`）。
    let (mut parts, mut first, mut ranges) = (std::mem::take(&mut md.parts), std::mem::take(&mut md.first), std::mem::take(&mut md.ranges));
    parts.clear();
    first.clear();
    let mut from = 0;
    for (&w, &b) in md.tab.widths.iter().zip(ends) {
        first.push(parts.len());
        for seg in il.text[from..b].split('\n') {
            text::wrap(seg, w, &mut ranges);
            for &(x, y) in &ranges {
                let (x, mut y) = (from + x as usize, from + y as usize);
                // 折在空白上的行，行末的空白会超出列宽把竖线顶歪：超出的空白去掉。
                while text::width(&il.text[x..y]) > w
                    && let Some(ch) = il.text[x..y].chars().next_back().filter(|ch| ch.is_whitespace())
                {
                    y -= ch.len_utf8();
                }
                parts.push((x, y));
            }
            from += seg.len() + 1;
        }
        from = b;
    }
    first.push(parts.len());
    let height = first.windows(2).map(|p| p[1] - p[0]).max().unwrap_or(0);
    for k in 0..height {
        let Some(mut l) = md.open() else { continue };
        for (c, &w) in md.tab.widths.iter().enumerate() {
            l.push(if c == 0 { "│ " } else { " │ " }, DIM);
            let (x, y) = if first[c] + k < first[c + 1] { parts[first[c] + k] } else { (0, 0) };
            let gap = w.saturating_sub(text::width(&il.text[x..y]));
            let before = match md.tab.aligns.get(c) {
                Some(2) => gap,
                Some(1) => gap / 2,
                _ => 0,
            };
            rep(&mut l, " ", before, TEXT);
            copy(il, x, y, 0, SAME, &mut l);
            rep(&mut l, " ", gap - before, TEXT);
        }
        l.push(" │", DIM);
        md.put(l);
    }
    (md.parts, md.first, md.ranges) = (parts, first, ranges);
}

/// 一条横框线：左端、列与列之间、右端各用哪个字。
fn rule(md: &mut Md, ends: [&str; 3]) {
    let Some(mut l) = md.open() else { return };
    for (c, w) in md.tab.widths.iter().enumerate() {
        l.push(ends[(c > 0) as usize], DIM);
        rep(&mut l, "─", w + 2, DIM);
    }
    l.push(ends[2], DIM);
    md.put(l);
}

#[cfg(test)]
mod tests {
    use super::*;

    // 照搬旧版 `table.rs` 的列宽例子。
    #[test]
    fn too_wide_tables_shrink_the_widest_column_down_to_the_floor() {
        let fit = |mut w: Vec<usize>, room| {
            bounded(&mut w, room);
            w
        };
        assert_eq!(fit(vec![30, 5], 30), [18, 5]);
        assert_eq!(fit(vec![30, 30], 20), [14, 14], "保底两列各 14");
        assert_eq!(fit(vec![40], 10), [16]);
        assert_eq!(fit(vec![20, 20, 20], 30), [10, 10, 10]);
        assert_eq!(fit(vec![9, 9, 9, 9, 9], 10), [8, 8, 8, 8, 8]);
        assert_eq!(fit(vec![3, 40], 30), [3, 20], "本来就窄的列不动");
        assert_eq!(fit(vec![12, 12], 31), [12, 12], "放得下的不拉伸");
        // 一格有多长都一样快：一格一格地收，这里要收一万亿次。
        assert_eq!(fit(vec![1 << 40, 5, 1 << 39], 60), [23, 5, 22]);
    }

    /// 收出来的宽和旧版的做法一样：每次把最宽的一列（并列时取最右边的）收窄一格。
    #[test]
    fn shrinking_all_at_once_gives_the_same_widths_as_one_cell_at_a_time() {
        let mut seed = 7u64;
        let mut roll = |n: u64| {
            seed = seed.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
            (seed >> 33) % n
        };
        for _ in 0..20_000 {
            let (n, wide, room) = (roll(12) + 1, roll(90) + 1, roll(130) as usize);
            let from: Vec<usize> = (0..n).map(|_| roll(wide) as usize + 1).collect();
            let (mut fast, mut slow) = (from.clone(), from.clone());
            bounded(&mut fast, room);
            let floor = [16, 14, 10, 10].get(n as usize - 1).copied().unwrap_or(8);
            while slow.iter().sum::<usize>() + slow.len() * 3 + 1 > room {
                let w = slow.iter_mut().max_by_key(|w| **w).unwrap();
                if *w <= floor {
                    break;
                }
                *w -= 1;
            }
            assert_eq!(fast, slow, "{from:?} 收到 {room}");
        }
    }

    #[test]
    fn the_table_kept_after_layout_holds_its_header_and_nothing_larger() {
        use super::super::win::{Mark, Win};
        // 表格前面有一段二十几 kB 的话：排它的时候行内格式的草稿长到了那么大。
        let para = "一段很长的话，夹着 `代码` 和**强调**，结尾是中文。".repeat(400);
        let src = format!("{para}\n\n| 名字 | 值，结尾是中文 |\n|---|--:|\n| 甲 | 1 |\n| 乙 | 2 |\n\n{para}\n\n| 第二张 | 表 |\n|---|---|\n| 丙 | 3 |");
        let (mut rows, mut meta, mut marks, mut tab) = (Vec::new(), Vec::new(), Vec::new(), Table::default());
        let mut win = Win { rows: &mut rows, meta: &mut meta, at: 0, row: 0, lo: 0, hi: usize::MAX, keep: 0 };
        let mut md = Md::new(80, &mut win, &mut marks, &mut tab, Mark::default());
        let mut off = 0;
        for l in src.split('\n') {
            md.line(l, off);
            if let Some(from) = md.wants() {
                src[from as usize..].split('\n').all(|l| md.look(l));
                md.fit();
            }
            off += l.len() as u32 + 1;
        }
        md.finish();
        assert!(rows.iter().any(|r| r.text.starts_with("│ 丙")), "{:?}", rows.last().map(|r| &r.text));
        // 留着的是最近那张表：表头十几个字节、两列。留下的缓冲和它一样大，不是排版草稿的那二十几 kB。
        assert_eq!((tab.head.text.as_str(), &tab.ends[..], &tab.widths[..]), ("第二张表", &[9, 12][..], &[6, 2][..]));
        let kept = tab.head.text.capacity() + tab.head.spans.capacity() * size_of_val(&tab.head.spans[0]) + (tab.ends.capacity() + tab.widths.capacity()) * 8 + tab.aligns.capacity();
        assert!(kept <= 256, "留着的表格占 {kept} 字节");
    }

    #[test]
    fn cells_split_on_unescaped_bars() {
        let split = |l| cells(l).collect::<Vec<_>>();
        assert_eq!(split("| a | b |"), ["a", "b"]);
        assert_eq!(split("a | b"), ["a", "b"]);
        assert_eq!(split("| a \\| b | 中文😀 |"), ["a \\| b", "中文😀"]);
        assert_eq!(split("| a | | c"), ["a", "", "c"]);
        assert_eq!(split("|"), [""; 0]);
        assert_eq!(split("| 😀"), ["😀"]);
        assert!(is_delim("|---|:-:|--:|", 3));
        assert!(is_delim("--- | ---", 2));
        assert!(!is_delim("|---|", 2));
        assert!(!is_delim("|---|:|", 2));
        assert!(!is_delim("| a | b |", 2));
    }
}
