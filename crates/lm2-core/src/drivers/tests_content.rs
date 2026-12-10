//! 一次回答攒下的内容（正文、思考、工具调用的参数）到 8 MiB 就停这一轮（CAP-1）：三种接口都照这一道，差一个字节不停；停下时
//! 已经收到的那一截照常交回，字不在中间切坏。

use super::{CONTENT_LIMIT, over, too_big};
use crate::openai::{Piece, Reply};

type Got = Result<Reply, Box<(Reply, String)>>;

const MIB: usize = 1024 * 1024;

/// 一截 `n` 字节的字：中文开头、表情结尾（`😀` 四个字节，`中` 三个字节）。
fn chunk(n: usize) -> String {
    let s = format!("中{}😀", "a".repeat(n - 7));
    assert_eq!(s.len(), n);
    s
}

/// 三种接口的解码器。
type Decoder = fn(&mut dyn std::io::BufRead, &mut dyn FnMut(Piece<'_>)) -> Got;

fn run(stream: Decoder, sse: &str) -> Got {
    let mut src = sse.as_bytes();
    stream(&mut src, &mut |_| {})
}

/// OpenAI Chat 的一段：`delta` 是写好的 JSON（[`chunk`] 的字不用转义）。
fn chat(delta: &str) -> String {
    format!("data: {{\"choices\":[{{\"index\":0,\"delta\":{delta},\"finish_reason\":null}}]}}\n\n")
}

/// 正文、思考、参数各占一份，加起来 `total` 字节。
fn chat_stream(total: usize) -> String {
    let third = total / 3;
    let mut sse = chat(&format!("{{\"reasoning_content\":\"{}\"}}", chunk(third)));
    sse += &chat(&format!(
        "{{\"tool_calls\":[{{\"index\":0,\"id\":\"c1\",\"type\":\"function\",\"function\":{{\"name\":\"shell\",\"arguments\":\"{}\"}}}}]}}",
        chunk(third)
    ));
    // 正文分两段到。
    let rest = total - 2 * third;
    sse += &chat(&format!("{{\"content\":\"{}\"}}", chunk(rest / 2)));
    sse += &chat(&format!("{{\"content\":\"{}\"}}", chunk(rest - rest / 2)));
    sse += "data: {\"choices\":[{\"index\":0,\"delta\":{},\"finish_reason\":\"stop\"}]}\n\ndata: [DONE]\n\n";
    sse
}

#[test]
fn the_limit_is_eight_mib_reached_at_exactly_the_limit() {
    let limit = CONTENT_LIMIT;
    assert_eq!(limit, 8 * MIB as u64);
    assert_eq!(over(limit - 1, limit), None, "差一个字节不停");
    let said = over(limit, limit).expect("到了就停");
    assert_eq!(said, "一次回答的内容超过 8 MiB，不再往下读");
    assert!(too_big(&said), "同「一次回答超过」那一路收，不重试");
}

#[test]
fn text_thinking_and_arguments_count_together_in_chat() {
    let limit = CONTENT_LIMIT as usize;
    let ok = run(crate::openai::stream, &chat_stream(limit - 1));
    let reply = ok.unwrap_or_else(|e| panic!("差一个字节该读完：{}", e.1));
    assert_eq!(
        reply.text.len() + reply.reasoning.len() + reply.calls[0].arguments.len(),
        limit - 1
    );
    let Err(stopped) = run(crate::openai::stream, &chat_stream(limit)) else {
        panic!("到了上限该停");
    };
    let (reply, why) = *stopped;
    assert_eq!(why, "一次回答的内容超过 8 MiB，不再往下读");
    assert!(reply.text.ends_with('😀'), "收到的那一截字是整的");
}

#[test]
fn anthropic_stops_at_the_limit_too() {
    let piece = |text: &str| {
        format!(
            "event: content_block_delta\ndata: {{\"type\":\"content_block_delta\",\"index\":0,\"delta\":{{\"type\":\"text_delta\",\"text\":\"{text}\"}}}}\n\n"
        )
    };
    let mut sse = String::from(
        "event: message_start\ndata: {\"type\":\"message_start\",\"message\":{\"id\":\"m\",\"content\":[],\"usage\":{\"input_tokens\":1,\"output_tokens\":1}}}\n\n\
         event: content_block_start\ndata: {\"type\":\"content_block_start\",\"index\":0,\"content_block\":{\"type\":\"text\",\"text\":\"\"}}\n\n",
    );
    for _ in 0..8 {
        sse += &piece(&chunk(MIB));
    }
    sse += "event: message_stop\ndata: {\"type\":\"message_stop\"}\n\n";
    let Err(stopped) = run(crate::drivers::anthropic::stream, &sse) else {
        panic!("到了上限该停");
    };
    let (reply, why) = *stopped;
    assert!(why.starts_with("一次回答的内容超过"), "{why}");
    assert!(reply.text.ends_with('😀'));
}

#[test]
fn responses_stops_at_the_limit_too() {
    let piece = |n: usize, text: &str| {
        format!(
            "event: response.output_text.delta\ndata: {{\"type\":\"response.output_text.delta\",\"sequence_number\":{n},\"item_id\":\"m\",\"output_index\":0,\"content_index\":0,\"delta\":\"{text}\"}}\n\n"
        )
    };
    let mut sse = String::from(
        "event: response.output_item.added\ndata: {\"type\":\"response.output_item.added\",\"output_index\":0,\"item\":{\"id\":\"m\",\"type\":\"message\",\"role\":\"assistant\",\"content\":[]}}\n\n\
         event: response.content_part.added\ndata: {\"type\":\"response.content_part.added\",\"item_id\":\"m\",\"output_index\":0,\"content_index\":0,\"part\":{\"type\":\"output_text\",\"text\":\"\"}}\n\n",
    );
    for n in 0..8 {
        sse += &piece(n, &chunk(MIB));
    }
    let Err(stopped) = run(crate::drivers::responses::stream, &sse) else {
        panic!("到了上限该停");
    };
    let (_, why) = *stopped;
    assert!(why.starts_with("一次回答的内容超过"), "{why}");
}
