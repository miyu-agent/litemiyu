//! 屏幕：每行只留上一帧输出内容的哈希，新一帧逐行生成后比哈希，变了才写终端。
//! 一帧的输出攒进一块有上限的字节缓冲，到了上限就写出去：整屏重画的一帧有几十 kB，分几次写，都在同步输出的
//! 括号里，终端照样一次显示整帧。接在 shell 的提示符下面画的（[`Screen::below`]）走同一条路，只有光标怎么挪不一样。属于 head 层。

use super::style::Line;
use super::{text, theme};
use crate::base::split::boot;

/// 输出缓冲最大这么大。它照用到的长（一步 `OUT_STEP`）、不放掉：每帧只改几行的会话里它一直只有几 kB。
const OUT: usize = 8192;
const OUT_STEP: usize = 512;
/// 一次光标定位最多这么多字节。
const GOTO: usize = 16;

#[derive(Default)]
pub struct Screen {
    /// 主列宽（没有侧边栏的就是窗口宽）：比它宽的行写出去以前截掉。
    w: u16,
    /// 右边的侧边栏连竖线占几列，没有的是 0。换了以后要 [`Screen::reset`]。
    pub side: u16,
    /// 侧边栏照什么画的（算成一个数，见 `App::draw_frame`）；0 是要重画。
    pub told: u64,
    /// 有侧边栏的，后一半是侧边栏各行的，见 [`Screen::beside`]；`drawn` 同它。
    rows: Vec<u64>,
    /// 这一帧已经画过的行：浮层先画，后来画正文的不许再盖它。
    drawn: Vec<bool>,
    out: Vec<u8>,
    /// 这一帧开了头（同步输出的记号写过了）。
    open: bool,
    /// 这一帧里已经写出去的（测试里不写终端，攒在这里看）。
    #[cfg(test)]
    sent: Vec<u8>,
    /// 上一帧写出去的。
    #[cfg(test)]
    pub last: Vec<u8>,
    enc: Vec<u8>,
    /// 上一帧的光标，见 [`Screen::flush`]。
    cursor: Option<(u16, u16, bool)>,
    /// 终端上的光标现在显示着没有；不知道的是 `None`。
    lit: Option<bool>,
    /// 接在提示符下面画的：不知道自己在窗口的哪里，行号从还会变的头一行数起，光标现在在第几行；整屏的是 `None`。
    at: Option<i32>,
    /// 那时各行有多宽：窗口窄了，终端会把宽的折成几行。
    wide: Vec<u16>,
    /// 真的往终端写了几帧（量重画次数用）。
    pub frames: u64,
}

pub use crate::base::fmt::fnv;

/// 一行的第 `from` 到 `end` 个字节连同样式编成终端的字节。
fn encode(line: &Line, mut from: usize, end: usize, enc: &mut Vec<u8>) {
    enc.clear();
    for &(to, sty) in &line.spans {
        let to = (to as usize).min(end);
        if to > from {
            theme::sgr(sty, enc);
            enc.extend_from_slice(&line.text.as_bytes()[from..to]);
            from = to;
        }
    }
}

/// `s` 至多占几列：单字节、双字节的字至多一列，三四个字节的至多两列（宽字都在 U+1100 以后），只看每个字的头一个字节。
fn most(s: &str) -> usize {
    s.bytes().map(|b| (b & 0xc0 != 0x80) as usize + (b >= 0xe0) as usize).sum()
}

/// 一行里平均每一列至多写几个字节，再多的不写：不占列的组合字符可以接几万个，屏幕上看不出来，终端却每一帧都要收一遍。
/// 正常的字离得很远：一家四口的表情是两列 25 个字节。
const CELL: usize = 64;

fn goto(x: u16, y: u16, out: &mut Vec<u8>) {
    out.extend_from_slice(b"\x1b[");
    crate::base::fmt::u64(y as u64 + 1, out);
    out.push(b';');
    crate::base::fmt::u64(x as u64 + 1, out);
    out.push(b'H');
}

impl Screen {
    /// 窗口大小变了，或者终端被别人用过：下一帧全部重画。`w` 是主列宽。起来、改窗口大小、拿回终端的时候才走到，叫它的都记着走完放掉。
    #[boot]
    #[inline(never)]
    pub fn reset(&mut self, w: u16, h: u16) {
        self.w = w;
        let n = (h as usize) << (self.side > 0) as u32;
        self.rows.clear();
        self.rows.resize(n, 0);
        self.drawn.clear();
        self.drawn.resize(n, false);
        self.room(4 + theme::LAY + 4);
        self.out.extend_from_slice(b"\x1b[0m");
        theme::lay(&mut self.out);
        self.out.extend_from_slice(b"\x1b[2J");
        (self.cursor, self.lit, self.told) = (None, None, 0);
    }

    /// 整个重来以后，第 `y` 行还没有画过。
    pub fn fresh(&self, y: u16) -> bool {
        self.rows.get(y as usize) == Some(&0)
    }

    /// 第 `y` 行这一帧的内容：已经带转义序列的字节。和上一帧一样就什么都不做。
    pub fn raw(&mut self, y: u16, bytes: &[u8]) {
        if self.changed(y as usize, bytes) {
            self.write(y, bytes, None);
        }
    }

    /// 第 `y` 行这一帧还没画过、和上一帧不一样：记下它的哈希，交回真。
    fn changed(&mut self, y: usize, bytes: &[u8]) -> bool {
        match self.drawn.get_mut(y) {
            Some(d) if !*d => *d = true,
            _ => return false,
        }
        let h = fnv(bytes);
        match self.rows.get_mut(y) {
            Some(old) if *old != h => *old = h,
            _ => return false,
        }
        true
    }

    fn write(&mut self, y: u16, bytes: &[u8], only: Option<u16>) {
        self.room(GOTO + theme::LAY);
        self.go(only.unwrap_or(0), y);
        // 先清掉旧的再写：写满一整行以后再清行尾，neovim 里的终端、关掉自动换行的 tmux 会带掉最后一格。清出来的是那时的底色。
        if only.is_none() {
            theme::lay(&mut self.out);
            if self.side > 0 { self.wipe() } else { self.put(b"\x1b[K") }
        }
        self.put(bytes);
        self.put(b"\x1b[0m");
    }

    /// 主列的一行清掉，右边的侧边栏留着。有侧边栏时每一帧都走到，所以不标少用。
    #[inline(never)]
    fn wipe(&mut self) {
        self.room(GOTO);
        self.out.extend_from_slice(b"\x1b[");
        crate::base::fmt::u64(self.w as u64, &mut self.out);
        self.out.push(b'X');
    }

    /// 侧边栏的第 `y` 行，从竖线那一列写到窗口的右边；比它宽的由画的人截。
    #[cold]
    #[inline(never)]
    pub fn beside(&mut self, y: u16, line: &Line) {
        let mut enc = core::mem::take(&mut self.enc);
        encode(line, 0, line.text.len(), &mut enc);
        if self.changed(self.rows.len() / 2 + y as usize, &enc) {
            self.room(GOTO + theme::LAY);
            self.go(self.w, y);
            theme::lay(&mut self.out);
            self.put(b"\x1b[K");
            self.put(&enc);
            self.put(b"\x1b[0m");
        }
        self.enc = enc;
    }

    /// 光标挪到第 `y` 行第 `x` 列（缓冲里已经有地方）。
    fn go(&mut self, x: u16, y: u16) {
        match self.at {
            None => goto(x, y, &mut self.out),
            Some(at) => self.step(at, x, y),
        }
    }

    /// 比窗口宽的行在字的边界截掉（宽字不切半）。只有变了的行才看，而且先用一个不用数的上限（[`most`]）筛：
    /// 排版的时候本来就照宽度折过，正常的行在这里不用再一个字一个字地数。
    /// 哈希照没截的算：截成什么样只看它和窗口宽，宽一变整屏重画。
    pub fn line(&mut self, y: u16, line: &Line) {
        self.upto(y, line, None);
    }

    /// 同上。`only` 是和上一帧比只换了第几列的那个字（它前面都是空格）：只写它。
    pub fn upto(&mut self, y: u16, line: &Line, only: Option<u16>) {
        let mut enc = core::mem::take(&mut self.enc);
        encode(line, 0, line.text.len(), &mut enc);
        if self.at.is_some() {
            self.grow(y, line);
        }
        if self.changed(y as usize, &enc) {
            let w = self.w as usize;
            let end = if line.text.len() > w && most(&line.text) > w { text::fit(&line.text, w).0 } else { line.text.len() };
            let end = only.map_or(end.min(line.text.floor_char_boundary(w * CELL)), |x| line.text.ceil_char_boundary(x as usize + 1));
            if end < line.text.len() {
                encode(line, only.unwrap_or(0) as usize, end, &mut enc);
            }
            self.write(y, &enc, only);
        }
        self.enc = enc;
    }

    /// 侧边栏第 `y` 行缩进里的记号换成 `line` 这一个字，别的不动。
    #[cold]
    #[inline(never)]
    pub fn speck(&mut self, y: u16, line: &Line) {
        let mut enc = core::mem::take(&mut self.enc);
        encode(line, 0, line.text.len(), &mut enc);
        self.room(GOTO);
        self.go(self.w + 2, y);
        self.put(&enc);
        self.put(b"\x1b[0m");
        self.enc = enc;
        self.forget((self.rows.len() / 2) as u16 + y);
    }

    /// 第 `y` 行屏上的样子和记着的不是一回事：下一次画它的时候重写。
    pub fn forget(&mut self, y: u16) {
        if let Some(h) = self.rows.get_mut(y as usize) {
            *h = 0;
        }
    }

    /// 把这一帧攒下的写出去，光标停在 `cursor`：哪一列、哪一行、显不显示；`None` 是藏在上一帧的地方。什么都没变就不写。
    ///
    /// 藏着的也挪回去：不挪就停在这一帧最后写字的地方，每一帧都不一样，开了 `cursor_trail` 的 kitty 在刚藏起来的那半秒里照样画它的
    /// 拖影。藏、显只在变了的那一帧写。
    pub fn flush(&mut self, cursor: Option<(u16, u16, bool)>) {
        // 接在提示符下面的几行会往上走，上一帧的地方不作数。
        let cursor = cursor.or(self.cursor.filter(|_| self.at.is_none()).map(|c| (c.0, c.1, false)));
        self.drawn.fill(false);
        if !self.open && cursor == self.cursor {
            return;
        }
        self.cursor = cursor;
        self.room(GOTO);
        if let Some((x, y, _)) = cursor {
            self.go(x, y);
        }
        let shown = cursor.is_some_and(|c| c.2);
        if self.lit.replace(shown) != Some(shown) {
            self.put(if shown { b"\x1b[?25h" } else { b"\x1b[?25l" });
        }
        self.put(b"\x1b[?2026l");
        self.spill();
        self.open = false;
        self.frames += 1;
        #[cfg(test)]
        {
            self.last = core::mem::take(&mut self.sent);
        }
    }

    /// 换成接在提示符下面画，窗口宽 `w`；从光标现在的那一行画起。
    #[cold]
    pub fn below(&mut self, w: u16) {
        (self.w, self.at) = (w, Some(0));
    }

    /// 光标从第 `at` 行挪到第 `y` 行。往下的用换行：到了窗口的底部，终端自己把上面的推进历史。
    #[cold]
    fn step(&mut self, at: i32, x: u16, y: u16) {
        self.at = Some(y as i32);
        let up = at - y as i32;
        self.csi(up, b'A');
        for _ in up..0 {
            self.put(b"\n");
        }
        self.put(b"\r");
        self.csi(x as i32, b'C');
    }

    /// 挪 `n` 格；不是正数的不写。
    #[cold]
    fn csi(&mut self, n: i32, to: u8) {
        if n > 0 {
            self.room(GOTO);
            self.out.extend_from_slice(b"\x1b[");
            crate::base::fmt::u64(n as u64, &mut self.out);
            self.out.push(to);
        }
    }

    /// 第 `y` 行头一次画的，多一行。
    #[cold]
    #[inline(never)]
    fn grow(&mut self, y: u16, line: &Line) {
        let y = y as usize;
        if y == self.rows.len() {
            self.rows.push(0);
            self.drawn.push(false);
            self.wide.push(0);
        }
        self.wide[y] = text::width(&line.text).min(self.w as usize) as u16;
    }

    /// 头一行定下来了，不再算在里面：以后的行号从它下面的一行数起。
    #[cold]
    pub fn settle(&mut self) {
        self.rows.remove(0);
        self.drawn.remove(0);
        self.wide.remove(0);
        self.at = self.at.map(|at| at - 1);
    }

    /// 这一帧只有 `n` 行：上一帧多出来的擦掉。
    #[cold]
    pub fn end(&mut self, n: u16) {
        if self.rows.len() > n as usize {
            self.room(GOTO);
            self.go(0, n);
            self.put(b"\x1b[J");
            self.rows.truncate(n as usize);
            self.drawn.truncate(n as usize);
            self.wide.truncate(n as usize);
        }
    }

    /// 都画完了，一共 `n` 行，不再改：光标停在它们下面空一行以后的行首。
    #[cold]
    pub fn leave(&mut self, n: u16) {
        self.end(n);
        self.room(GOTO);
        self.go(0, n);
        self.put(b"\n");
    }

    /// 窗口宽变成了 `w`：还会变的几行从头再画。原来的行比它宽的，终端已经折成几行，光标上面有几行照折过的数。
    #[cold]
    #[inline(never)]
    pub fn resized(&mut self, w: u16) {
        let folds = |n: u16| (n.max(1).div_ceil(w)) as i32;
        let at = self.at.unwrap_or_default();
        let up: i32 = self.wide.iter().take(at.max(0) as usize).map(|&n| folds(n)).sum();
        self.csi(up + self.cursor.map_or(0, |c| (c.0 / w) as i32), b'A');
        self.put(b"\r\x1b[J");
        self.rows.clear();
        self.drawn.clear();
        self.wide.clear();
        (self.w, self.at, self.cursor) = (w, Some(0), None);
    }

    /// 这一帧到现在为止的输出，写出去了的和还攒着的（测试里拿来还原屏幕文字）。
    #[cfg(test)]
    pub fn pending(&self) -> Vec<u8> {
        [&self.sent[..], &self.out[..]].concat()
    }

    /// 侧边栏各行的哈希（测试里拿来看它是不是现在的样子）。
    #[cfg(test)]
    pub fn aside(&self) -> Vec<u64> {
        self.rows[self.rows.len() / 2..].to_vec()
    }

    /// 攒着的写到终端。
    fn spill(&mut self) {
        #[cfg(test)]
        self.sent.extend_from_slice(&self.out);
        #[cfg(not(test))]
        super::term::write_all(&self.out);
        self.out.clear();
    }

    /// 接下来要往缓冲里接 `n` 个字节：放不下就先把攒着的写出去。这一帧还没开头的先开头：同步输出的记号
    /// （终端一次显示整帧）。
    fn room(&mut self, n: usize) {
        if !self.open {
            self.open = true;
            let open = b"\x1b[?2026h";
            self.fit(open.len());
            self.out.extend_from_slice(open);
        }
        if self.out.len() + n > OUT {
            self.spill();
        }
        self.fit(n);
    }

    /// 缓冲里再放得下 `n` 个字节（调用的人保证加起来不过 `OUT`）：不够就长到够，取整到 `OUT_STEP`。
    fn fit(&mut self, n: usize) {
        let need = self.out.len() + n;
        if need > self.out.capacity() {
            self.out.reserve_exact(need.next_multiple_of(OUT_STEP).min(OUT) - self.out.len());
        }
    }

    pub fn put(&mut self, bytes: &[u8]) {
        for part in bytes.chunks(OUT) {
            self.room(part.len());
            self.out.extend_from_slice(part);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_full_screen_frame_goes_out_through_one_fixed_buffer() {
        // 270 列上下、70 行的整屏重画，每行都是宽字、几种样式：一帧有几十 kB。
        let mut scr = Screen::default();
        scr.reset(400, 70);
        let mut held = None;
        for frame in 0..3 {
            for y in 0..70u16 {
                let mut l = Line::new();
                for k in 0..25 {
                    l.push("结尾是中文", if k % 2 == 0 { theme::TEXT } else { theme::DIM });
                }
                l.push(&format!("第{frame}帧第{y}行。"), theme::ERROR);
                scr.line(y, &l);
                assert!(scr.out.capacity() <= 8192, "第 {frame} 帧第 {y} 行以后输出缓冲的容量是 {}", scr.out.capacity());
            }
            // 分几次写出去的和攒着的加起来，就是这一帧的每一行，一行不少、先后不变。
            let all = String::from_utf8(scr.pending().to_vec()).unwrap();
            let mut from = 0;
            for y in 0..70 {
                from += all[from..].find(&format!("第{frame}帧第{y}行。")).unwrap_or_else(|| panic!("第 {frame} 帧少了第 {y} 行"));
            }
            assert!(all.starts_with("\x1b[?2026h") && all.matches("\x1b[?2026h").count() == 1, "一帧只开一次同步输出");
            scr.flush(Some((3, 4, true)));
            // 帧与帧之间用的是同一块缓冲，不放掉、到了上限不再长。
            assert_eq!(*held.get_or_insert((scr.out.as_ptr(), scr.out.capacity())), (scr.out.as_ptr(), scr.out.capacity()));
            assert!(scr.pending().is_empty() && scr.frames == frame + 1);
        }
        // 没有变化的一帧什么都不写。
        scr.flush(Some((3, 4, true)));
        assert!(scr.pending().is_empty() && scr.frames == 3);
    }

    #[test]
    fn a_hidden_cursor_is_put_back_and_only_a_change_hides_or_shows_it() {
        let mut scr = Screen::default();
        scr.reset(20, 4);
        let mut n = 0;
        let mut frame = |cursor| {
            n += 1;
            let mut l = Line::new();
            l.push(&format!("第{n}帧，结尾是中文😀"), theme::TEXT);
            scr.line(n % 4, &l);
            scr.flush(cursor);
            core::str::from_utf8(&scr.last).unwrap().split_once("😀\x1b[0m").unwrap().1.to_owned()
        };
        // 头一帧写明显示；以后没有变就只挪；藏起来写一次，藏着的每一帧也挪回去；再显示写一次。
        assert_eq!(frame(Some((3, 2, true))), "\x1b[3;4H\x1b[?25h\x1b[?2026l");
        assert_eq!(frame(Some((5, 2, true))), "\x1b[3;6H\x1b[?2026l");
        assert_eq!(frame(Some((5, 2, false))), "\x1b[3;6H\x1b[?25l\x1b[?2026l");
        assert_eq!(frame(None), "\x1b[3;6H\x1b[?2026l", "没有说在哪里的，放在上一帧的地方");
        assert_eq!(frame(Some((5, 2, true))), "\x1b[3;6H\x1b[?25h\x1b[?2026l");
        // 终端被别人用过，不知道它显示着没有：再写明一次。
        scr.reset(20, 4);
        scr.flush(Some((5, 2, true)));
        assert!(scr.last.ends_with(b"\x1b[3;6H\x1b[?25h\x1b[?2026l"));
    }

    #[test]
    fn frames_that_change_a_few_rows_keep_a_small_buffer() {
        // 头一帧画 40 行短的，以后每帧只改两行：缓冲只长到最大的那一帧那么大（取整到 512），不是一上来就占满上限。
        let mut scr = Screen::default();
        scr.reset(100, 40);
        for frame in 0..50 {
            for y in 0..40u16 {
                let mut l = Line::new();
                l.push(if y < 2 && frame % 2 == 1 { "变了的一行，结尾是中文" } else { "一行，结尾是中文" }, theme::TEXT);
                scr.line(y, &l);
            }
            let sent = scr.pending().len();
            scr.flush(None);
            assert!(scr.out.capacity() >= sent.min(OUT) && scr.out.capacity() <= 2048, "第 {frame} 帧写了 {sent} 字节，缓冲 {}", scr.out.capacity());
        }
    }

    #[test]
    fn a_row_never_costs_more_than_a_few_bytes_a_column() {
        let sent = |w: u16, text: &str| {
            let mut scr = Screen::default();
            scr.reset(w, 1);
            let blank = scr.pending().len();
            let mut l = Line::new();
            l.push(text, theme::TEXT);
            scr.line(0, &l);
            String::from_utf8(scr.pending()[blank..].to_vec()).unwrap()
        };
        // 一个字后面跟着两万个组合字符，宽字、几万个零宽字也一样。
        for text in ["e".to_owned() + &"\u{301}".repeat(20_000), "好".to_owned() + &"\u{20dd}".repeat(20_000), "\u{200b}".repeat(20_000) + "结尾是中文"] {
            for w in [1, 10, 200] {
                let n = sent(w, &text).len();
                assert!(n <= w as usize * CELL + 64, "{w} 列写了 {n} 字节");
            }
        }
        // 正常的字最密的时候一个都不少：满行的一家四口、每个字带六个组合字符。
        for (one, wide) in [("👨\u{200d}👩\u{200d}👧\u{200d}👦", 2), ("e\u{301}\u{302}\u{303}\u{304}\u{305}\u{306}", 1)] {
            assert!(sent(80, &one.repeat(80 / wide)).contains(&one.repeat(80 / wide)));
        }
    }

    #[test]
    fn a_row_wider_than_the_window_is_cut_at_a_character() {
        // 交进来的一行比窗口宽：写出去的只到窗口宽为止，宽字不切半；不比窗口宽的原样写。
        for (w, text, want) in [
            (10u16, "abcdefghijkl", "abcdefghij"),
            (10, "一二三四五六", "一二三四五"),
            (9, "一二三四五六", "一二三四"),
            (5, "ab😀😀", "ab😀"),
            (6, "e\u{301}e\u{301}e\u{301}e\u{301}e\u{301}e\u{301}e\u{301}", "e\u{301}e\u{301}e\u{301}e\u{301}e\u{301}e\u{301}"),
            (8, "结尾是中文", "结尾是中"),
            (8, "末尾😀", "末尾😀"),
            (1, "汉", ""),
        ] {
            let mut scr = Screen::default();
            scr.reset(w, 2);
            let mut l = Line::new();
            let half = text.char_indices().nth(2).map_or(text.len(), |c| c.0);
            l.push(&text[..half], theme::TEXT);
            l.push(&text[half..], theme::ERROR);
            scr.line(1, &l);
            let out = String::from_utf8(scr.pending()).unwrap();
            // 先清掉旧的再写：写满一整行以后才清，有的终端会带掉最后一格。
            let body = out.split("\x1b[2;1H\x1b[K").nth(1).unwrap();
            assert!(!body.contains("\x1b[K"));
            let mut got = String::new();
            let mut esc = 0;
            body.chars().for_each(|c| super::super::text::strip(&mut esc, c, &mut got));
            assert_eq!(got, want, "宽 {w}");
        }
    }
}
