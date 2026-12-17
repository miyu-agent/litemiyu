//! 假服务器照 OpenAI Chat 的流式写法回的几种：调一件工具、说一句话。

/// 一次调 `name`，参数是 `arguments`（JSON 的原文）。
pub fn calls(name: &str, arguments: &str) -> String {
    let delta = serde_json::json!({
        "role": "assistant",
        "tool_calls": [{
            "index": 0,
            "id": "call_1",
            "type": "function",
            "function": { "name": name, "arguments": arguments }
        }]
    });
    let first = serde_json::json!({
        "choices": [{ "index": 0, "delta": delta, "finish_reason": null }]
    })
    .to_string();
    sse(&[
        &first,
        r#"{"choices":[{"index":0,"delta":{},"finish_reason":"tool_calls"}]}"#,
    ])
}

/// 先说一句 `text`，再调 `name`（参数是 JSON 的原文）。
pub fn says_then_calls(text: &str, name: &str, arguments: &str) -> String {
    let said = serde_json::json!({
        "choices": [{ "index": 0, "delta": { "role": "assistant", "content": text }, "finish_reason": null }]
    })
    .to_string();
    let call = calls(name, arguments);
    format!("data: {said}\n\n{call}")
}

/// 说一句话，分几段到。
pub fn says(pieces: &[&str]) -> String {
    let mut events: Vec<String> = pieces
        .iter()
        .map(|piece| {
            format!(
                r#"{{"choices":[{{"index":0,"delta":{{"content":{}}},"finish_reason":null}}]}}"#,
                serde_json::json!(piece)
            )
        })
        .collect();
    events.push(r#"{"choices":[{"index":0,"delta":{},"finish_reason":"stop"}],"usage":{"prompt_tokens":120,"completion_tokens":12,"total_tokens":132}}"#.into());
    let refs: Vec<&str> = events.iter().map(String::as_str).collect();
    sse(&refs)
}

/// 一串 SSE 事件，末尾 `[DONE]`。
fn sse(events: &[&str]) -> String {
    let mut text: String = events
        .iter()
        .map(|event| format!("data: {event}\n\n"))
        .collect();
    text.push_str("data: [DONE]\n\n");
    text
}

/// 原生 `subagent` 的参数（JSON 的原文）换成在 `shell` 里派子代理的参数（CT-3：子代理只经命令 `litemiyu tool agent` 派）：放在
/// 后台跑（`run_in_background`），同原生派的一样不等它做完，报告作为后台命令的输出叫醒会话。后台命令的说明用子代理的短标题。
pub fn agent_shell(arguments: &str) -> String {
    let v: serde_json::Value = serde_json::from_str(arguments).expect("参数是 JSON");
    let text = |key: &str| v[key].as_str().unwrap_or_default().to_owned();
    let mut command = format!(
        "\"$LITEMIYU_BIN\" tool agent --description {}",
        quoted(&text("description"))
    );
    if v["fork"].as_bool() == Some(true) {
        command.push_str(" --fork");
    }
    if let Some(model) = v["model"].as_str() {
        command.push_str(&format!(" --model {}", quoted(model)));
    }
    command.push_str(&format!(" {}", quoted(&text("prompt"))));
    serde_json::json!({
        "command": command,
        "description": text("description"),
        "run_in_background": true
    })
    .to_string()
}

/// 同 [`agent_shell`]，放在前台跑（CT-9f2 起派出去就返回，结果是派出去的那一句）。那一步的说明写 `description`：正文里那一步的标题
/// 照它写，照子代理的名字认子代理状态行的测试不让它和状态行撞上。
pub fn agent_front(arguments: &str, description: &str) -> String {
    let mut v: serde_json::Value = serde_json::from_str(&agent_shell(arguments)).expect("是 JSON");
    let fields = v.as_object_mut().expect("是对象");
    fields.remove("run_in_background");
    fields.insert("description".into(), description.into());
    v.to_string()
}

/// 派一个子代理：同 `calls("subagent", arguments)`，换成在 `shell` 里派（[`agent_shell`]）。
pub fn spawns(arguments: &str) -> String {
    calls("shell", &agent_shell(arguments))
}

/// 照 sh 的单引号写法括起来。
pub fn quoted(text: &str) -> String {
    format!("'{}'", text.replace('\'', r"'\''"))
}

/// 同 [`agent_shell`]，参数是读好的 JSON。
pub fn agent_json(arguments: &serde_json::Value) -> serde_json::Value {
    serde_json::from_str(&agent_shell(&arguments.to_string())).expect("是 JSON")
}

/// 原生工具 `name` 的参数（JSON 的原文）换成在 `shell` 里经命令调它的参数（CT-3：原生的只剩 `shell`、`view`、`schedule_wakeup`，
/// 别的只经 `litemiyu tool <名> --json-args …`）。
pub fn tool_shell(name: &str, arguments: &str) -> String {
    serde_json::json!({
        "command": format!("\"$LITEMIYU_BIN\" tool {name} --json-args {}", quoted(arguments)),
        "description": name,
    })
    .to_string()
}

/// 经命令调工具 `name`：同原生的 `calls(name, arguments)`，换成在 `shell` 里调（[`tool_shell`]）。
pub fn runs(name: &str, arguments: &str) -> String {
    calls("shell", &tool_shell(name, arguments))
}

/// 同 [`tool_shell`]，参数是读好的 JSON。
pub fn tool_json(name: &str, arguments: &serde_json::Value) -> serde_json::Value {
    serde_json::from_str(&tool_shell(name, &arguments.to_string())).expect("是 JSON")
}

/// 在 `shell` 里用 `litemiyu tool apply_patch` 打一个 Codex 格式的补丁（CT-3：改文件不再有原生的 `edit`、`write`）的参数：
/// 补丁 `patch` 经 here-doc 从标准输入交给命令。
pub fn patch_shell(patch: &str, description: &str) -> String {
    serde_json::json!({
        "command": format!("\"$LITEMIYU_BIN\" tool apply_patch <<'PATCH'\n{patch}PATCH"),
        "description": description,
    })
    .to_string()
}
