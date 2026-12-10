//! 屏幕只照画完的帧更新（2026-11-27 帮手四十六）。
//!
//! 程序一帧攒成一份字节，套着同步输出（DEC 2026）的开头和结尾写出去（全屏界面的 `lm2-ui/src/screen.rs`，shell 集成的
//! `lm2-ui/src/shellhook/paint.rs`）。认它的终端收到开头以后先不画，到结尾一起画，人看不到半帧。测试用的 `vt100` 不认这对
//! 标记，来一截就画一截：机器忙的时候，读伪终端的线程正好读到一帧的前一半，测试就看到上半截是新的一帧、下半截还是上一帧
//! 的屏幕（帮手三十六记的 `files`、`settings_preview`，帮手四十三那一遍的 `tool_output`、`unread`）。
//!
//! 这里照终端的做法：收到的字节先过 [`Whole`]，一帧中间的先留着，到这一帧的结尾才一起交给屏幕。帧外面的字节（进出全屏、
//! 开关鼠标、问颜色，内联模式、`ask` 印的字，应急模式写的）照旧当场交。开头、结尾照 DEC 2026 不分层：开着时再来开头不算
//! 数，结尾一来就收。程序退出时（读到头）还留着的半帧照样交出去，不吞字。
//!
//! 只影响「屏幕」（`screen()`、`wait_for`、`row_of`、点击定位这些读的那一块）；原样字节（`raw()`、`wait_for_raw`）和逐帧看
//! （`frames_since`）不经过这里，照旧是读到多少有多少。

/// 同步输出的开头（`lm2-ui/src/screen.rs` 的 `BEGIN`）。
const BEGIN: &[u8] = b"\x1b[?2026h";
/// 同步输出的结尾（同上，`END`）。
const END: &[u8] = b"\x1b[?2026l";

/// 收着还没画完的那一帧。
#[derive(Default)]
pub struct Whole {
    /// 还不能交给屏幕的字节：一帧开了头、还没收尾的那一截，或者帧外面末尾可能是开头前几个字节的那一小截。
    held: Vec<u8>,
    /// 在一帧中间（收到了开头、还没收到结尾）。
    inside: bool,
}

impl Whole {
    /// 读到 `bytes`：交回现在可以交给屏幕的那一截（帧外面的字节、到结尾为止画完的帧），一帧中间的留着等结尾。
    pub fn pass(&mut self, bytes: &[u8]) -> Vec<u8> {
        self.held.extend_from_slice(bytes);
        let mut at = 0;
        loop {
            let rest = &self.held[at..];
            if self.inside {
                let Some(end) = find(rest, END) else { break };
                at += end + END.len();
                self.inside = false;
            } else if let Some(begin) = find(rest, BEGIN) {
                at += begin + BEGIN.len();
                self.inside = true;
            } else {
                // 末尾可能是开头的前几个字节（下一截才来全）：留着。它们是没写完的转义，交给屏幕也画不出什么。
                at = self.held.len() - partial(rest, BEGIN);
                break;
            }
        }
        // 开头交出去也无妨（vt100 不认它）：在一帧中间时 `at` 停在开头后面，帧的内容留着。
        self.held.drain(..at).collect()
    }

    /// 读到头了（程序退出、伪终端关了）：留着的全部交出去。
    pub fn rest(&mut self) -> Vec<u8> {
        self.inside = false;
        std::mem::take(&mut self.held)
    }
}

/// `hay` 里 `needle` 头一回在哪。
fn find(hay: &[u8], needle: &[u8]) -> Option<usize> {
    hay.windows(needle.len()).position(|w| w == needle)
}

/// `hay` 的末尾是 `needle` 开头的几个字节（不到整个）：最长的那一截有多长，不是的是 0。
fn partial(hay: &[u8], needle: &[u8]) -> usize {
    (1..needle.len())
        .rev()
        .find(|&n| hay.ends_with(&needle[..n]))
        .unwrap_or(0)
}

#[cfg(test)]
mod tests {
    use super::Whole;

    /// 两帧：第一帧画满三行 A，第二帧把三行都换成 B。
    fn two_frames() -> Vec<u8> {
        let mut out = b"\x1b[?1049h\x1b[2J".to_vec();
        for letter in ["A", "B"] {
            out.extend_from_slice(b"\x1b[?2026h");
            for row in 1..=3 {
                out.extend_from_slice(format!("\x1b[{row};1H{}", letter.repeat(5)).as_bytes());
            }
            out.extend_from_slice(b"\x1b[1;1H\x1b[?2026l");
        }
        out
    }

    /// 屏幕上那三行，每一行都是 A 或者都是 B（不是半帧）；交回是哪一种（还没画过的是空）。
    fn whole_frame(parser: &vt100::Parser) -> String {
        let rows: Vec<String> = parser.screen().rows(0, 5).take(3).collect();
        assert!(rows.iter().all(|r| r == &rows[0]), "读到了半帧：{rows:?}");
        rows[0].clone()
    }

    #[test]
    fn a_stream_cut_anywhere_only_ever_shows_whole_frames() {
        // 在每一个位置切成两截，再切成一个字节一个字节：每喂一截以后屏幕上都是完整的一帧（或者还没画）。
        let bytes = two_frames();
        for cut in 0..=bytes.len() {
            let mut whole = Whole::default();
            let mut parser = vt100::Parser::new(5, 10, 0);
            for piece in [&bytes[..cut], &bytes[cut..]] {
                parser.process(&whole.pass(piece));
                let shown = whole_frame(&parser);
                assert!(
                    ["", "AAAAA", "BBBBB"].contains(&shown.as_str()),
                    "{shown:?}"
                );
            }
            assert_eq!(whole_frame(&parser), "BBBBB", "切在 {cut}：最后是第二帧");
        }
        let mut whole = Whole::default();
        let mut parser = vt100::Parser::new(5, 10, 0);
        let mut seen = Vec::new();
        for byte in &bytes {
            parser.process(&whole.pass(std::slice::from_ref(byte)));
            let shown = whole_frame(&parser);
            if seen.last() != Some(&shown) {
                seen.push(shown);
            }
        }
        assert_eq!(seen, ["", "AAAAA", "BBBBB"], "一帧一帧地换");
    }

    #[test]
    fn bytes_outside_a_frame_pass_at_once_and_a_cut_frame_is_handed_over_at_the_end() {
        // 帧外的字（内联模式、`ask` 印的）当场交；末尾像开头前几个字节的那一截等下一截。
        let mut whole = Whole::default();
        assert_eq!(whole.pass(b"hello\r\n"), b"hello\r\n");
        assert_eq!(whole.pass(b"x\x1b[?20"), b"x");
        assert_eq!(whole.pass(b"25h"), b"\x1b[?2025h", "不是开头：交出去");
        // 开了头的：内容留着，读到头时一起交（程序退出了，不吞它写的字）。
        assert_eq!(whole.pass(b"\x1b[?2026hhalf"), b"\x1b[?2026h");
        assert_eq!(whole.pass(b" more"), b"");
        assert_eq!(whole.rest(), b"half more");
        // 帧外面单来一个结尾：照旧交（DEC 2026 关着时收到结尾什么都不做）。
        assert_eq!(whole.pass(b"\x1b[?2026lz"), b"\x1b[?2026lz");
        // 开着时再来开头不分层：头一个结尾就收。
        assert_eq!(
            whole.pass(b"\x1b[?2026ha\x1b[?2026hb\x1b[?2026lc"),
            b"\x1b[?2026ha\x1b[?2026hb\x1b[?2026lc"
        );
    }
}
