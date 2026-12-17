//! 命令输出里的二进制内容（CT-17）：`ask` 里模型调 `shell` 读到 ELF 那样的字节，下一次请求里那条工具结果是前后的文字加一行
//! `[... N bytes of binary data ...]`，不再是一个个转义的控制字节。

use crate::cli::{Home, Input, serve, stream};
use crate::replies::{calls, says};

#[test]
fn binary_output_reaches_the_model_as_one_line() {
    // 200 行、每行 11 字节，有 NUL 和 0x7f。
    let command = "printf 'top\\n'; i=0; while [ $i -lt 200 ]; do printf '\\177ELF\\002\\001\\001\\000\\000\\000\\n'; i=$((i+1)); done; printf 'bottom\\n'";
    let arguments = serde_json::json!({ "command": command, "description": "Read" }).to_string();
    let server = serve(vec![
        stream(calls("shell", &arguments)),
        stream(says(&["读完了"])),
        stream(says(&["题"])),
    ]);
    let home = Home::new(Some(&server.base_url));
    let out = home.run(&["ask", "读一下"], Input::Null);
    assert_eq!(out.code, Some(0), "{out:?}");
    let talks = server.talks();
    let body: serde_json::Value = serde_json::from_str(&talks[1]).expect("请求是 JSON");
    let tool = body["messages"]
        .as_array()
        .expect("有 messages")
        .iter()
        .find(|m| m["role"] == "tool")
        .expect("有工具结果");
    let content = tool["content"].as_str().expect("结果是字");
    assert_eq!(
        content,
        "top\n[... 2200 bytes of binary data ...]\nbottom\n"
    );
    // 请求体里这条消息的字节数（改以前 200 个 NUL 转义成 `\u0000`，一条消息 5 千多字节）。
    let message = serde_json::to_string(tool).expect("写得成");
    assert!(message.len() < 200, "{} 字节：{message}", message.len());
}
