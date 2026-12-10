//! Responses 接口把模型说过的过渡语带着 `phase` 回传（施工 PH-1，照 Miyu ME-2）：`muse-ember-1.1-free` 经 opencode go 的多步
//! 工具任务，原来第二次请求里过渡语写成不带 `phase` 的短的那种，模型把它当成最终答复、说一句就停。端到端核：`ask` 收到带
//! `phase:"commentary"` 的过渡语和三次调用，下一次请求里那一句写成完整的 `message` 项、三个结果照调用的先后；配置写了思考档位的
//! 模型没定强度也要加密的思考（`include`）。

use crate::cli::{Home, Input, serve, stream};

fn data(value: &serde_json::Value) -> String {
    format!("data: {value}\n\n")
}

/// 先想一下（加密的思考）、说一句带 `phase:"commentary"` 的过渡语，再并排读三个文件。
fn three_reads() -> String {
    let mut out = String::new();
    out.push_str(&data(&serde_json::json!({"type":"response.output_item.added","output_index":0,"item":{"id":"rs_1","type":"reasoning","summary":[]}})));
    out.push_str(&data(&serde_json::json!({"type":"response.output_item.done","output_index":0,"item":{"id":"rs_1","type":"reasoning","encrypted_content":"gAAA-fake","summary":[]}})));
    out.push_str(&data(&serde_json::json!({"type":"response.output_item.added","output_index":1,"item":{"id":"msg_1","type":"message","role":"assistant","phase":"commentary","content":[]}})));
    out.push_str(&data(&serde_json::json!({"type":"response.output_text.delta","output_index":1,"delta":"我先读这三个文件 😀。"})));
    out.push_str(&data(&serde_json::json!({"type":"response.output_item.done","output_index":1,"item":{"id":"msg_1","type":"message","role":"assistant","phase":"commentary","content":[{"type":"output_text","text":"我先读这三个文件 😀。"}]}})));
    for (i, name) in ["a.txt", "b.txt", "c.txt"].iter().enumerate() {
        let args = serde_json::json!({ "file_path": name }).to_string();
        let item = serde_json::json!({"id":format!("fc_{i}"),"type":"function_call","call_id":format!("call_{i}"),"name":"read","arguments":args});
        out.push_str(&data(
            &serde_json::json!({"type":"response.output_item.added","output_index":2 + i,"item":item}),
        ));
        out.push_str(&data(
            &serde_json::json!({"type":"response.output_item.done","output_index":2 + i,"item":item}),
        ));
    }
    out.push_str(&data(&serde_json::json!({"type":"response.completed","response":{"usage":{"input_tokens":100,"output_tokens":20}}})));
    out
}

fn answer(text: &str) -> String {
    let mut out = data(
        &serde_json::json!({"type":"response.output_item.added","output_index":0,"item":{"id":"msg_9","type":"message","role":"assistant","content":[]}}),
    );
    out.push_str(&data(
        &serde_json::json!({"type":"response.output_text.delta","output_index":0,"delta":text}),
    ));
    out.push_str(&data(&serde_json::json!({"type":"response.completed","response":{"usage":{"input_tokens":100,"output_tokens":5}}})));
    out
}

#[test]
fn a_commentary_goes_back_with_its_phase_and_the_results_in_call_order() {
    let server = serve(vec![stream(three_reads()), stream(answer("读完了。"))]);
    let home = Home::new(None);
    home.write_config(
        &crate::cli::config(&server.base_url)
            .replace("driver = \"openai-chat\"", "driver = \"openai-responses\"")
            .replace(
                "[providers.fake.models.\"m1\"]\n",
                "[providers.fake.models.\"m1\"]\nreasoning = [\"low\", \"high\"]\n",
            ),
    );
    for (name, text) in [("a.txt", "甲"), ("b.txt", "乙"), ("c.txt", "丙")] {
        std::fs::write(home.work.join(name), text).expect("写得进");
    }
    let out = home.run(&["ask", "读三个文件"], Input::Null);
    assert_eq!(out.code, Some(0), "{out:?}");
    assert!(out.stdout.contains("读完了。"), "{out:?}");
    let talks = server.talks();
    assert_eq!(talks.len(), 2, "{talks:?}");
    // 没定思考强度：两次都只要加密的思考。
    for talk in &talks {
        assert!(
            talk.ends_with(
                r#""store":false,"stream":true,"include":["reasoning.encrypted_content"]}"#
            ),
            "{talk}"
        );
    }
    let second: serde_json::Value = serde_json::from_str(&talks[1]).expect("是 JSON");
    let input = second["input"].as_array().expect("有 input");
    let kinds: Vec<String> = input
        .iter()
        .map(|item| {
            let kind = item["type"].as_str().unwrap_or("role");
            match kind {
                "function_call" | "function_call_output" => {
                    format!("{kind} {}", item["call_id"].as_str().unwrap_or_default())
                }
                _ => kind.to_owned(),
            }
        })
        .collect();
    assert_eq!(
        kinds,
        [
            "role",
            "reasoning",
            "message",
            "function_call call_0",
            "function_call call_1",
            "function_call call_2",
            "function_call_output call_0",
            "function_call_output call_1",
            "function_call_output call_2",
        ],
        "{}",
        talks[1]
    );
    assert_eq!(
        input[2],
        serde_json::json!({"type":"message","role":"assistant","phase":"commentary","content":[{"type":"output_text","text":"我先读这三个文件 😀。"}]})
    );
}
