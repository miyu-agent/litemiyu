//! 一轮做完折起来的那一行跟着界面语言（CT-9g）：配置里手动选了哪种语言就照哪种写（蓝图「时间线」第 17 条）；跟系统的照
//! 语言表定的那一种（英文）。
//!
//! 原来起来时读字一律当成「跟系统」：手动选了中文，折起来的那一行也写英文（「写 SVG · 1 thought · 1s」）。

use crate::support::{Options, Session, Stream, served_by_streams};

fn event(delta: serde_json::Value, finish: Option<&str>) -> Stream {
    let one =
        serde_json::json!({"choices": [{"index": 0, "delta": delta, "finish_reason": finish}]});
    Stream::Send(format!("data: {one}\n\n"))
}

/// 第一次请求想一句、跑一条命令，第二次请求说一句。
fn answer(body: &str) -> Vec<Stream> {
    let done = Stream::Send("data: [DONE]\n\n".into());
    if body.contains(r#""role":"tool""#) {
        return vec![
            event(serde_json::json!({"content": "画好了😀"}), None),
            event(serde_json::json!({}), Some("stop")),
            done,
        ];
    }
    let call = serde_json::json!({"role": "assistant", "tool_calls": [{"index": 0, "id": "call_f1", "type": "function",
        "function": {"name": "shell", "arguments": r#"{"command":"echo 写好了","description":"写 SVG"}"#}}]});
    vec![
        event(
            serde_json::json!({"reasoning_content": "先想一下🎉\r\n"}),
            None,
        ),
        event(call, None),
        event(serde_json::json!({}), Some("tool_calls")),
        done,
    ]
}

/// 系统语言 `lang`、配置里的界面语言 `chosen`（`None` 是没写，跟系统）：做完一轮，交回折起来的那一行。
fn folded(lang: &'static str, chosen: Option<&str>, shot: &str) -> String {
    let ui = chosen.map_or_else(String::new, |code| {
        format!("\n[ui]\nlanguage = \"{code}\"\n")
    });
    let config = format!(
        "[providers.fake]\ndriver = \"openai-chat\"\nbase_url = \"{}\"\nkey = {{ env = \"LITEMIYU_TEST_KEY\" }}\n\n\
         [providers.fake.models.\"m1\"]\n\n[models]\nchat = \"fake/m1\"\n{ui}",
        served_by_streams(answer)
    );
    let options = Options {
        env: vec![("LANG", lang)],
        ..Options::default()
    };
    let session = Session::launch_with(Some(&config), &[], &[], &options);
    session.wait_for("❯", "输入框");
    session.type_text("画一只鹈鹕");
    session.press_enter();
    session.wait_done("画好了😀", "这一轮做完");
    session.wait_until("折起来的那一行", |s| {
        let body = s.body();
        body.lines().any(|l| l.contains("写 SVG ·")) && !body.contains("先想一下🎉")
    });
    session.shot(shot);
    let screen = session.body();
    screen
        .lines()
        .find(|l| l.contains("写 SVG ·"))
        .map(str::trim)
        .unwrap_or_default()
        .to_owned()
}

#[test]
fn a_chosen_chinese_folds_in_chinese() {
    let line = folded("zh_CN.UTF-8", Some("zh"), "fold-zh-chosen");
    assert!(
        line.starts_with("写 SVG · 1 次思考 · "),
        "手动选了中文，折起来的那一行写中文：{line}"
    );
    // 系统是英文、配置里选了中文：一样。
    let line = folded("en_US.UTF-8", Some("zh"), "fold-zh-chosen-en-system");
    assert!(
        line.starts_with("写 SVG · 1 次思考 · "),
        "系统是英文、手动选了中文，折起来的那一行写中文：{line}"
    );
}

#[test]
fn a_chosen_english_and_auto_fold_in_english() {
    // 系统是中文、配置里选了英文：英文（改前也是这样，守着不变）。
    let line = folded("zh_CN.UTF-8", Some("en"), "fold-en-chosen");
    assert!(
        line.starts_with("写 SVG · 1 thought · "),
        "手动选了英文，折起来的那一行写英文：{line}"
    );
    // 跟系统（中文）：照语言表定的那一种（英文），蓝图「时间线」第 17 条。
    let line = folded("zh_CN.UTF-8", None, "fold-auto-zh-system");
    assert!(
        line.starts_with("写 SVG · 1 thought · "),
        "跟系统的照语言表定的那一种：{line}"
    );
}
