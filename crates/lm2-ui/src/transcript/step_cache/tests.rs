//! 一步里记下来的几样（`step_cache.rs`）：记下的和现算的一样。

use crate::json::json;
use crate::meter::{Running, estimate_tokens};
use crate::transcript::{Step, StepKind, ToolState};

/// 一段随机的字：英文字母、数字、标点、中文、各种空白（含 `str::trim` 认、ASCII 不认的全角空格、不换行空格）。
fn sample(seed: u64, len: usize) -> String {
    const PICK: &[char] = &[
        'a', 'b', 'Z', 'q', '1', '9', '.', '-', '中', '文', '😀', ' ', '\n', '\t', '\u{3000}',
        '\u{a0}', '\u{85}',
    ];
    let mut x = seed;
    (0..len)
        .map(|_| {
            x = x
                .wrapping_mul(6364136223846793005)
                .wrapping_add(1442695040888963407);
            PICK[usize::try_from(x >> 33).unwrap_or(0) % PICK.len()]
        })
        .collect()
}

/// 一段段接着数（每段长短随机），每接一段都和整段去掉首尾空白以后现数的一样。
#[test]
fn counting_on_from_where_it_stopped_matches_counting_the_whole_text() {
    for seed in 0..200u64 {
        let text = sample(seed, 1 + usize::try_from(seed % 97).unwrap_or(0));
        let mut running = Running::default();
        let mut at = 0;
        let mut x = seed;
        while at < text.len() {
            x = x.wrapping_mul(6364136223846793005).wrapping_add(1);
            let mut end = (at + 1 + usize::try_from((x >> 40) % 7).unwrap_or(0)).min(text.len());
            while !text.is_char_boundary(end) {
                end += 1;
            }
            running.feed(&text[at..end]);
            at = end;
            assert_eq!(
                running.total(),
                estimate_tokens(text[..at].trim()),
                "{:?}",
                &text[..at]
            );
        }
    }
}

/// 思考那一步：流着时每帧问一次，字接着长，答的和现数的一样。
#[test]
fn a_streaming_thought_counts_the_same_as_counting_it_afresh() {
    let mut step = Step::new(StepKind::Thought {
        text: String::new(),
    });
    let text = sample(7, 400);
    for (i, c) in text.char_indices() {
        if let StepKind::Thought { text: t } = &mut step.kind {
            t.push(c);
        }
        let end = i + c.len_utf8();
        assert_eq!(step.thought_tokens(), estimate_tokens(text[..end].trim()));
    }
}

/// 参数读成了值以后原文不留着，长度照旧（行缓存的指纹照它）；加减行数和现比的一样。
#[test]
fn read_arguments_drop_their_text_but_keep_its_length_and_counts() {
    let args = json!({"file_path": "a.txt", "content": "一\n二\n三\n".repeat(5000)}).to_string();
    let mut step = Step::new(StepKind::Tool {
        name: "write".into(),
        args: args.clone(),
        parsed: crate::json::Value::Null,
        state: ToolState::Preparing,
        output: String::new(),
        said: None,
    });
    if let StepKind::Tool { parsed, state, .. } = &mut step.kind {
        *parsed = crate::json::from_str(&args).expect("读得懂");
        *state = ToolState::Running;
    }
    step.leave_args();
    let StepKind::Tool {
        args: kept, parsed, ..
    } = &step.kind
    else {
        unreachable!();
    };
    assert!(kept.is_empty(), "原文放掉了");
    assert_eq!(step.args_len(), args.len());
    assert_eq!(step.diff_counts(), crate::diff::tally(parsed));
    assert_eq!(step.diff_counts(), Some((15000, 0)));
}
