//! `session_usage` 报金额（SU-1）：配置里给模型写了价格，回答报了用量，模型调 `session_usage` 交回去的结果里紧跟在缓存命中那一句
//! 后面有 `Cost so far: …`，数和底栏同一个写法；没有价格的（本机的服务算 0）不写这一行。

use crate::cli::{Home, Input, serve, stream};
use crate::replies::{runs, says};

/// 调 `session_usage` 的那一次回答报了用量：输入 1000、输出 100。
fn runs_with_usage() -> String {
    let body = runs("session_usage", "{}");
    let end = r#""finish_reason":"tool_calls"}]}"#;
    assert!(body.contains(end), "{body}");
    body.replacen(
        end,
        r#""finish_reason":"tool_calls"}],"usage":{"prompt_tokens":1000,"completion_tokens":100,"total_tokens":1100}}"#,
        1,
    )
}

/// 最后一次请求里 `session_usage` 的结果。
fn reported(home: &Home, server: &crate::cli::Served) -> String {
    let out = home.run(&["ask", "--yes", "花了多少钱？🙂"], Input::Null);
    assert_eq!(out.code, Some(0), "{out:?}");
    let last: serde_json::Value =
        serde_json::from_str(server.talks().last().expect("有请求")).expect("是 JSON");
    last["messages"]
        .as_array()
        .expect("有消息")
        .iter()
        .filter(|m| m["role"] == "tool")
        .filter_map(|m| m["content"].as_str())
        .find(|c| c.contains("Usage so far"))
        .expect("有 session_usage 的结果")
        .to_owned()
}

#[test]
fn session_usage_reports_the_cost_when_the_model_has_a_price() {
    let server = serve(vec![stream(runs_with_usage()), stream(says(&["好"]))]);
    let home = Home::new(None);
    home.write_config(&format!(
        "[providers.fake]\ndriver = \"openai-chat\"\nbase_url = \"{}\"\nkey = {{ env = \"LITEMIYU_TEST_KEY\" }}\n\n\
         [providers.fake.models.\"m1\"]\nprice = {{ input = 2.0, output = 8.0 }}\n\n[models]\nchat = \"fake/m1\"\n",
        server.base_url
    ));
    let content = reported(&home, &server);
    let lines: Vec<&str> = content.lines().collect();
    // 1000 × 2 ÷ 100 万 + 100 × 8 ÷ 100 万 = 0.0028 美元。
    assert_eq!(
        lines[..3],
        [
            "Usage so far: 1 requests, 1000 input tokens (0 from cache), 100 output tokens.",
            "Cache hit rate: 0%.",
            "Cost so far: $0.0028.",
        ],
        "{content}"
    );
}

#[test]
fn session_usage_writes_no_cost_without_a_price() {
    let server = serve(vec![stream(runs_with_usage()), stream(says(&["好"]))]);
    let home = Home::new(Some(&server.base_url));
    let content = reported(&home, &server);
    assert!(!content.contains("Cost"), "{content}");
    assert!(
        content.starts_with(
            "Usage so far: 1 requests, 1000 input tokens (0 from cache), 100 output tokens.\nCache hit rate: 0%.\nContext: "
        ),
        "{content}"
    );
}
