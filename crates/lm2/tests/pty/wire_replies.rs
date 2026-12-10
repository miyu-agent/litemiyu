//! Anthropic、Responses 两种接口的回答（SSE 的原文）：先想一段（带签名、加密的内容），再说一段，可以再调一次工具（2026-11-28
//! 帮手六十四，估用量、开轮时补的那几块照这两种接口和旧版对的测试用）。OpenAI Chat 的在 `replies.rs`。

/// 一次调用：编号、名字、参数（JSON 的原文）。
pub type Call<'a> = (&'a str, &'a str, &'a str);

fn j(value: &serde_json::Value) -> String {
    value.to_string()
}

fn event(name: &str, data: &serde_json::Value) -> String {
    format!("event: {name}\ndata: {}\n\n", j(data))
}

/// Anthropic：一块思考（`thinking` 的字，签名分开到），一块正文，给了 `call` 的再一块 `tool_use`。`thinking` 是空的不写思考那一块。
pub fn anthropic(thinking: &str, signature: &str, text: &str, call: Option<Call<'_>>) -> String {
    use serde_json::json;
    let mut out = event(
        "message_start",
        &json!({"type": "message_start", "message": {"id": "msg_1", "type": "message", "role": "assistant",
            "model": "m1", "content": [], "usage": {"input_tokens": 50, "output_tokens": 1}}}),
    );
    let mut index = 0;
    let mut block = |out: &mut String, start: serde_json::Value, deltas: Vec<serde_json::Value>| {
        out.push_str(&event(
            "content_block_start",
            &json!({"type": "content_block_start", "index": index, "content_block": start}),
        ));
        for delta in deltas {
            out.push_str(&event(
                "content_block_delta",
                &json!({"type": "content_block_delta", "index": index, "delta": delta}),
            ));
        }
        out.push_str(&event(
            "content_block_stop",
            &json!({"type": "content_block_stop", "index": index}),
        ));
        index += 1;
    };
    if !thinking.is_empty() {
        block(
            &mut out,
            json!({"type": "thinking", "thinking": "", "signature": ""}),
            vec![
                json!({"type": "thinking_delta", "thinking": thinking}),
                json!({"type": "signature_delta", "signature": signature}),
            ],
        );
    }
    block(
        &mut out,
        json!({"type": "text", "text": ""}),
        vec![json!({"type": "text_delta", "text": text})],
    );
    let stop = match call {
        Some((id, name, args)) => {
            block(
                &mut out,
                json!({"type": "tool_use", "id": id, "name": name, "input": {}}),
                vec![json!({"type": "input_json_delta", "partial_json": args})],
            );
            "tool_use"
        }
        None => "end_turn",
    };
    out.push_str(&event(
        "message_delta",
        &json!({"type": "message_delta", "delta": {"stop_reason": stop, "stop_sequence": null},
            "usage": {"output_tokens": 20}}),
    ));
    out.push_str(&event("message_stop", &json!({"type": "message_stop"})));
    out
}

/// Responses：一项思考（摘要的字，带 `id` 和加密的内容），一项正文，给了 `call` 的再一项 `function_call`。`thinking` 是空的不写
/// 思考那一项。
pub fn responses(thinking: &str, encrypted: &str, text: &str, call: Option<Call<'_>>) -> String {
    use serde_json::json;
    let mut out = event(
        "response.created",
        &json!({"type": "response.created", "response": {"id": "resp_1", "status": "in_progress", "output": []}}),
    );
    let mut items = Vec::new();
    let mut add = |out: &mut String,
                   item: serde_json::Value,
                   added: serde_json::Value,
                   deltas: Vec<(&str, serde_json::Value)>| {
        let at = items.len();
        out.push_str(&event(
            "response.output_item.added",
            &json!({"type": "response.output_item.added", "output_index": at, "item": added}),
        ));
        for (name, mut delta) in deltas {
            delta["type"] = json!(name);
            delta["output_index"] = json!(at);
            delta["item_id"] = item["id"].clone();
            out.push_str(&event(name, &delta));
        }
        out.push_str(&event(
            "response.output_item.done",
            &json!({"type": "response.output_item.done", "output_index": at, "item": item}),
        ));
        items.push(item);
    };
    if !thinking.is_empty() {
        add(
            &mut out,
            json!({"type": "reasoning", "id": "rs_1", "summary": [{"type": "summary_text", "text": thinking}],
                "encrypted_content": encrypted}),
            json!({"type": "reasoning", "id": "rs_1", "summary": []}),
            vec![(
                "response.reasoning_summary_text.delta",
                json!({"summary_index": 0, "delta": thinking}),
            )],
        );
    }
    add(
        &mut out,
        json!({"type": "message", "id": "msg_1", "role": "assistant", "status": "completed",
            "content": [{"type": "output_text", "text": text, "annotations": []}]}),
        json!({"type": "message", "id": "msg_1", "role": "assistant", "status": "in_progress", "content": []}),
        vec![(
            "response.output_text.delta",
            json!({"content_index": 0, "delta": text}),
        )],
    );
    if let Some((id, name, args)) = call {
        add(
            &mut out,
            json!({"type": "function_call", "id": "fc_1", "call_id": id, "name": name, "arguments": args,
                "status": "completed"}),
            json!({"type": "function_call", "id": "fc_1", "call_id": id, "name": name, "arguments": "",
                "status": "in_progress"}),
            vec![(
                "response.function_call_arguments.delta",
                json!({"delta": args}),
            )],
        );
    }
    out.push_str(&event(
        "response.completed",
        &json!({"type": "response.completed", "response": {"id": "resp_1", "status": "completed", "output": items,
            "usage": {"input_tokens": 50, "input_tokens_details": {"cached_tokens": 0}, "output_tokens": 20,
                "total_tokens": 70}}}),
    ));
    out
}
