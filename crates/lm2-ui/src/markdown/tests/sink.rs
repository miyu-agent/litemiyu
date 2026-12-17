//! 收尾时排出来一行交一行（LR-1）：[`Stream::finish`] 交给 [`Sink`] 的行，和 [`Stream::next`] 排同一段字交回的 `head`、
//! `tail` 接起来一字不差；不带前一截的 [`render_rest`] 和 [`render`] 一字不差。样本照 `tests/split.rs` 的那一批，另加几样
//! 专门挑的：很长的连续列表、收着的 `<details>` 里有很多行（收尾时截掉）、套着的 `<details>`、回车换行、BOM、结尾是表情。

use super::super::Sink;
use super::tests::{chunked, kit, same, samples};
use super::{Stream, render_rest};
use crate::config::Config;
use crate::markdown::sink::HOLD;
use crate::markdown::{MdLine, render};

/// 收下交来的每一行；从头再收时清掉。
#[derive(Default)]
struct Collect {
    lines: Vec<MdLine>,
    restarts: usize,
}

impl Sink for Collect {
    fn line(&mut self, line: MdLine) {
        self.lines.push(line);
    }

    fn restart(&mut self) {
        self.lines.clear();
        self.restarts += 1;
    }
}

/// 专门挑的几样：行数都过了 [`HOLD`] 的几倍，交出去的时机落在各种地方。
fn tricky() -> Vec<String> {
    let list: String = (0..HOLD * 5)
        .map(|k| format!("- **第 {k} 行**: `abc` 值😀\n- B: {k}\n\n"))
        .collect();
    let lines: String = (0..HOLD * 3)
        .map(|k| format!("藏着的第 {k} 段\n\n"))
        .collect();
    let code: String = (0..HOLD * 3)
        .map(|k| format!("let n{k} = a + b; // 好\n"))
        .collect();
    vec![
        format!("{list}结尾是表情😀"),
        format!(
            "开头\n\n<details>\n<summary>收着的</summary>\n\n{lines}</details>\n\n后面一段\n\n<details open>\n<summary>展开的</summary>\n\n{lines}</details>\n\n末尾😀"
        ),
        format!(
            "<details>\n<summary>外层</summary>\n\n{lines}<details>\n<summary>里层</summary>\n\n{lines}</details>\n\n{lines}</details>\n\n<details>\n<summary>没收尾的</summary>\n\n{lines}"
        ),
        format!("\u{feff}第一行\r\n\r\n```rust\r\n{code}```\r\n\r\n{list}\r\n收尾😀"),
        format!("```\n{code}"),
        format!("{list}\n\n看 [a]。\n\n[a]: http://x.example\n\n{lines}[^n]\n\n[^n]: 注😀"),
        format!("> 引用\n>\n{}\n\n完🙂", lines.replace("\n\n", "\n>\n> ")),
    ]
}

/// 照 `ends` 一帧帧流到 `cut` 为止（两份一样的 [`Stream`] 各走一遍），再排整段：一份照 `next`、一份照 `finish`，比两份行。
fn finish_matches_next(sample: &str, ends: &[usize], width: u16, flipped: &[usize]) {
    let config = Config::builtin().expect("出厂的配置");
    let kit = kit(&config);
    let text = sample.trim_matches('\n');
    let (mut a, mut b) = (Stream::default(), Stream::default());
    let mut kept: Vec<MdLine> = Vec::new();
    for &end in ends {
        let part = sample[..end].trim_matches('\n');
        let step = a.next(part, 0, width, &kit, flipped);
        b.next(part, 0, width, &kit, flipped);
        if step.reset {
            kept.clear();
        }
        kept.extend(step.head);
    }
    let step = a.next(text, 0, width, &kit, flipped);
    let mut want = if step.reset { Vec::new() } else { kept.clone() };
    want.extend(step.head);
    want.extend(step.tail);
    let mut sink = Collect::default();
    let reset = b.finish(text, 0, width, &kit, flipped, &mut sink);
    let mut got = if reset { Vec::new() } else { kept };
    got.extend(sink.lines);
    assert!(
        same(&got, &want),
        "收尾交的行和照帧排的不一样（宽 {width}，流到 {:?}）：\n{got:?}\n照帧排：\n{want:?}",
        ends.last()
    );
    assert!(same(&want, &render(text, width, &kit, flipped)));
}

#[test]
fn finishing_hands_over_the_lines_streaming_would_lay() {
    let mut all: Vec<String> = samples().into_iter().map(String::from).collect();
    all.extend(tricky());
    for (k, sample) in all.iter().enumerate() {
        let ends = chunked(sample, 97 + k as u64, 400);
        for stop in [0, ends.len() / 3, ends.len() * 2 / 3, ends.len()] {
            finish_matches_next(sample, &ends[..stop], 60, &[]);
        }
        finish_matches_next(sample, &ends[..ends.len() / 2], 14, &[]);
        finish_matches_next(sample, &ends[..ends.len() / 2], 60, &[0, 1]);
    }
}

/// 不带前一截的 `render_rest` 就是整段排；交出去的行不攒着，`Renderer` 里最多留 [`HOLD`] 行上下（收着的 `<details>` 的内容
/// 要等收尾，另算）。
#[test]
fn rendering_the_rest_from_the_start_is_rendering_the_whole_text() {
    let config = Config::builtin().expect("出厂的配置");
    let kit = kit(&config);
    let mut all: Vec<String> = samples().into_iter().map(String::from).collect();
    all.extend(tricky());
    for sample in &all {
        for (width, flipped) in [(60, &[][..]), (14, &[][..]), (60, &[0, 2][..])] {
            let text = sample.trim_matches('\n');
            let mut sink = Collect::default();
            render_rest(text, width, &kit, flipped, None, &mut sink);
            assert_eq!(sink.restarts, 0);
            assert!(same(&sink.lines, &render(text, width, &kit, flipped)));
        }
    }
}
