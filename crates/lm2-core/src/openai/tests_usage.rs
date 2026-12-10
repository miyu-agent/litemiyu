//! OpenAI Chat 的用量照旧程序 `openai_chat/usage.rs`、`decode.rs` 读（2026-11-30 帮手一百零四，帮手八十一逐格表末尾「另外看到的」
//! 三处）：Moonshot 写在 `choices[].usage` 的照读；`cached_tokens` 和 `prompt_cache_hit_tokens` 都有的先认前者；`prompt_tokens`
//! 没写、写成 `null` 的整段不算用量。

use super::{Reply, stream};

fn read(events: &[&str]) -> Reply {
    let mut sse: String = events.iter().map(|e| format!("data: {e}\n\n")).collect();
    sse.push_str("data: [DONE]\n\n");
    stream(&mut sse.as_bytes(), &mut |_| {})
        .map_err(|e| e.1)
        .expect("读得懂")
}

const SAID: &str = r#"{"choices":[{"index":0,"delta":{"content":"好的🙂"},"finish_reason":null}]}"#;

fn usage(r: &Reply) -> (u64, u64, u64) {
    (r.usage.input, r.usage.output, r.usage.cache_read)
}

#[test]
fn moonshot_usage_inside_the_choice_is_read() {
    let r = read(&[
        SAID,
        r#"{"choices":[{"index":0,"delta":{},"finish_reason":"stop","usage":{"prompt_tokens":120,"completion_tokens":7,"cached_tokens":100}}]}"#,
    ]);
    assert_eq!(r.text, "好的🙂");
    assert_eq!(usage(&r), (120, 7, 100));
}

#[test]
fn the_choice_usage_wins_over_the_top_level_one_in_the_same_event() {
    let r = read(&[
        SAID,
        r#"{"usage":{"prompt_tokens":1,"completion_tokens":1},"choices":[{"index":0,"delta":{},"finish_reason":"stop","usage":{"prompt_tokens":50,"completion_tokens":5}}]}"#,
    ]);
    assert_eq!(usage(&r), (50, 5, 0));
}

#[test]
fn cached_tokens_in_the_details_come_before_the_deepseek_field() {
    for event in [
        r#"{"choices":[{"index":0,"delta":{},"finish_reason":"stop"}],"usage":{"prompt_tokens":90,"completion_tokens":4,"prompt_tokens_details":{"cached_tokens":60},"prompt_cache_hit_tokens":30}}"#,
        r#"{"choices":[{"index":0,"delta":{},"finish_reason":"stop"}],"usage":{"prompt_tokens":90,"completion_tokens":4,"prompt_cache_hit_tokens":30,"prompt_tokens_details":{"cached_tokens":60}}}"#,
    ] {
        assert_eq!(usage(&read(&[SAID, event])), (90, 4, 60), "{event}");
    }
}

#[test]
fn usage_without_prompt_tokens_is_not_usage() {
    let r = read(&[
        SAID,
        r#"{"choices":[{"index":0,"delta":{},"finish_reason":"stop"}],"usage":{"prompt_tokens":80,"completion_tokens":6,"prompt_cache_hit_tokens":20}}"#,
        // 网关在后面又带了一段没有 `prompt_tokens` 的：整段不算，前面那一段留着。
        r#"{"choices":[],"usage":{"prompt_tokens":null,"completion_tokens":99,"prompt_cache_hit_tokens":99}}"#,
        r#"{"choices":[],"usage":{"completion_tokens":98}}"#,
    ]);
    assert_eq!(usage(&r), (80, 6, 20));
    let none = read(&[
        SAID,
        r#"{"choices":[{"index":0,"delta":{},"finish_reason":"stop"}],"usage":{"prompt_tokens":null,"completion_tokens":6}}"#,
    ]);
    assert_eq!(usage(&none), (0, 0, 0), "整份用量当没报");
}
