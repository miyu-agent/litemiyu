//! `tool agent --help` 的 `--model` 照这时的配置现场写（CT-5d，项目主人 12-14）：只列填了模型的几档，每档后面写它的模型；一档
//! 都没填的不出现这个参数。点名一档没填的，报错里列出能用的几档（一档都没有的说不写 `model`）。

use crate::cli::{Home, Input, config, serve, stream};
use crate::replies::{calls, says};

const SCRIPT: &str = concat!(
    "\"$LITEMIYU_BIN\" tool agent --help; ",
    "\"$LITEMIYU_BIN\" tool agent --model flagship 看看 2>&1; echo \"exit=$?\"; ",
    "\"$LITEMIYU_BIN\" tool agent --json-args '{\"prompt\":\"看看\",\"description\":\"看\",\"model\":\"flagship\"}' 2>&1; echo \"json=$?\""
);

/// 跑一句，交回模型拿到的那一条命令的结果（第二次请求里最后一条工具结果）。
fn run(tiers: &str) -> String {
    let server = serve(vec![
        stream(calls(
            "shell",
            &serde_json::json!({"command": SCRIPT, "description": "Help"}).to_string(),
        )),
        stream(says(&["看完了"])),
        stream(says(&["题"])),
    ]);
    let home = Home::new(Some(&server.base_url));
    home.write_config(&format!("{}{tiers}", config(&server.base_url)));
    let out = home.run(&["ask", "看看说明"], Input::Null);
    assert_eq!(out.code, Some(0), "{out:?}");
    let talks = server.talks();
    let body: serde_json::Value = serde_json::from_str(&talks[1]).expect("JSON");
    let messages = body["messages"].as_array().cloned().unwrap_or_default();
    messages
        .iter()
        .rev()
        .find(|m| m["role"] == "tool")
        .and_then(|m| m["content"].as_str().map(str::to_owned))
        .unwrap_or_default()
}

#[test]
fn the_model_option_lists_only_filled_tiers_with_their_models() {
    let got = run("normal = \"fake/m1\"\nlite = \"fake/小模型😀\"\n");
    assert!(
        got.contains("--model <string>, one of: normal, lite\n")
            && got.contains(
                "Model for the subagent: normal (m1), lite (小模型😀, fastest, cheapest). Default: your model (m1)."
            ),
        "{got}"
    );
    assert!(!got.contains("flagship (most capable)"), "{got}");
    assert!(
        got.contains(
            "No model is set for the flagship tier. Tiers with a model set: normal, lite."
        ) && got.contains("exit=1")
            && got.contains("json=1"),
        "{got}"
    );
}

#[test]
fn without_any_tier_there_is_no_model_option() {
    let got = run("");
    assert!(got.contains("Usage: "), "{got}");
    // 用法行、参数表里都没有。
    assert!(
        !got.contains("[--model") && !got.contains("  --model <"),
        "{got}"
    );
    assert!(
        got.contains("unknown parameter --model for agent."),
        "{got}"
    );
    // 没有这个参数：命令那一头当用错报（退出 2）；照 JSON 整份交的，会话报没填、说不写 `model`。
    assert!(got.contains("exit=2"), "{got}");
    assert!(
        got.contains("No model is set for the flagship tier. No tier has a model set.")
            && got.contains("json=1"),
        "{got}"
    );
}
