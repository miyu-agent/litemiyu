//! [`super::block`] 和一行一行比的写法（Codex `seek_sequence` 的第一遍：整行原样相等，从第几行起找第一处）对拍（CT-2）：随机的
//! 中文、表情、CRLF 和 LF 混着、最后一行有没有换行的文件，取文件里的几行（或者改掉一个字）当旧行。原样对得上的，两边找到同一行、
//! 每一行在原文里的一段一样；原样对不上的不比（宽松的几层另有 `patch/tests.rs` 的几条）。

use super::block;

/// 一行一行的切法：每一行的内容（不带换行）和它在原文里的一段（带换行）。CRLF 当一个换行。
fn split(text: &str) -> Vec<(&str, std::ops::Range<usize>)> {
    let mut out = Vec::new();
    let mut start = 0;
    while start < text.len() {
        let end = text[start..]
            .find('\n')
            .map_or(text.len(), |n| start + n + 1);
        let line = text[start..end].trim_end_matches('\n');
        let line = line.strip_suffix('\r').unwrap_or(line);
        out.push((line, start..end));
        start = end;
    }
    out
}

#[test]
fn whole_lines_match_like_a_line_by_line_search() {
    let mut seed: u64 = 0x2026_1214;
    let mut next = |n: usize| {
        seed ^= seed << 13;
        seed ^= seed >> 7;
        seed ^= seed << 17;
        (seed % n as u64) as usize
    };
    let words = ["a", "b", "中文", "😀", " ", "x y", "", "结尾😀"];
    let mut compared = 0;
    for _ in 0..4000 {
        let count = 1 + next(12);
        let mut text = String::new();
        for i in 0..count {
            for _ in 0..next(3) {
                text.push_str(words[next(words.len())]);
            }
            if i + 1 < count || next(2) == 0 {
                text.push_str(if next(3) == 0 { "\r\n" } else { "\n" });
            }
        }
        let lines = split(&text);
        if lines.is_empty() {
            continue;
        }
        let at = next(lines.len());
        let len = 1 + next(lines.len() - at);
        let mut wanted: Vec<String> = lines[at..at + len].iter().map(|l| l.0.to_owned()).collect();
        if next(4) == 0 {
            wanted[0].push('z');
        }
        let from_line = next(lines.len());
        let from = lines[from_line].1.start;
        let refs: Vec<&str> = wanted.iter().map(String::as_str).collect();
        let naive = (from_line..=lines.len().saturating_sub(len)).find(|&i| {
            lines[i..i + len]
                .iter()
                .map(|l| l.0)
                .eq(refs.iter().copied())
        });
        let Some(i) = naive else {
            continue;
        };
        let found = block(&text, &refs, from, false).expect("原样对得上的找得到");
        assert_eq!(found.indent, None, "{text:?} {refs:?}");
        let want: Vec<_> = lines[i..i + len].iter().map(|l| l.1.clone()).collect();
        assert_eq!(found.lines, want, "{text:?} {refs:?} from {from}");
        assert_eq!(found.line, i + 1);
        compared += 1;
    }
    assert!(compared > 1000, "比过的太少：{compared}");
}
