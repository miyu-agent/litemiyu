//! 供应商另配的请求头（施工 PH-1、PH-3，同 Miyu `route_request_headers`、`route_written_headers`）：配置里手写的
//! `providers.<编号>.headers`，`{model}`、`{context_window}`、`{max_output}` 照这一次请求填，`{secret:…}`、`{env:…}` 照 key 的取法
//! 取；有一格这一次没有值的那一条不发；没用到新占位的头一个字节不变。用 `ask`，供应商的地址指着本机的假服务器，看它收到的头。

use crate::cli::{Home, Input};
use crate::replies::says;
use crate::support::served;

/// 一家供应商 `provider`：`headers` 是那一行列表里的几条，`model` 是模型那一张表里写的几行。
fn config(base_url: &str, provider: &str, headers: &str, model: &str) -> String {
    format!(
        "[providers.{provider}]\ndriver = \"openai-chat\"\nbase_url = \"{base_url}\"\nkey = {{ env = \"LITEMIYU_TEST_KEY\" }}\n\
         headers = [{headers}]\n\n[providers.{provider}.models.\"m1\"]\n{model}\n\n[models]\nchat = \"{provider}/m1\"\n"
    )
}

/// 发一句（另加环境变量 `env`），照常说完。
fn ask(home: &Home, env: &[(&str, &str)]) {
    let mut command = home.command(&["ask", "第一句"]);
    for (k, v) in env {
        command.env(k, v);
    }
    let out = crate::cli::run(&mut command, Input::Null);
    assert_eq!(out.code, Some(0), "{out:?}");
}

#[test]
fn written_headers_carry_the_model_window_max_output_and_references() {
    let server = served(vec![says(&["一"])]);
    let home = Home::new(None);
    home.write_config(&config(
        &server.base_url,
        "relay",
        "\"X-Model: {model}\", \"X-Window: {context_window}\", \"X-Out: max={max_output}\", \
         \"X-Token: Bearer {secret:relay}\", \"X-Trace: {env:LM2_TEST_TRACE}\", \"X-Plain: 甲 b\"",
        "window = 64000\nmax_output = 4096",
    ));
    std::fs::write(
        home.data.join("config").join("secrets.toml"),
        "relay = \"tok-1\"\n",
    )
    .expect("写得进");
    ask(&home, &[("LM2_TEST_TRACE", "t-9")]);
    let sent = server.requests();
    let posted: Vec<_> = sent.iter().filter(|r| r.method == "POST").collect();
    assert_eq!(posted.len(), 1, "{sent:?}");
    let one = posted[0];
    assert_eq!(one.header("x-model"), Some("m1"));
    assert_eq!(one.header("x-window"), Some("64000"));
    assert_eq!(
        one.header("x-out"),
        Some("max=4096"),
        "OpenAI Chat 的请求里不写输出上限：照模型资料"
    );
    assert_eq!(one.header("x-token"), Some("Bearer tok-1"));
    assert_eq!(one.header("x-trace"), Some("t-9"));
    assert_eq!(one.header("x-plain"), Some("甲 b"));
    assert_eq!(one.header("authorization"), Some("Bearer sk-test"));
    let body = String::from_utf8_lossy(&one.body);
    assert!(body.contains(r#""model":"m1""#), "{body}");
}

/// 窗口、最大输出这一次不知道（配置没写、目录里没有这个模型）：用到它们的那一条整条不发，别的照发。
#[test]
fn a_header_without_a_value_is_not_sent() {
    let server = served(vec![says(&["一"])]);
    let home = Home::new(None);
    home.write_config(&config(
        &server.base_url,
        "relay",
        "\"X-Model: {model}\", \"X-Window: {context_window}\", \"X-Both: {model}/{max_output}\", \"X-Plain: 1\"",
        "",
    ));
    ask(&home, &[]);
    let sent = server.requests();
    let one = sent.iter().find(|r| r.method == "POST").expect("发了");
    assert_eq!(one.header("x-model"), Some("m1"));
    assert_eq!(one.header("x-window"), None);
    assert_eq!(one.header("x-both"), None);
    assert_eq!(one.header("x-plain"), Some("1"));
}

/// 档案里有会话头的一家（opencode-go）：手写的同名的盖过档案的；没用到新占位的档案的头一个字节不变；不许写的头、认不出的占位
/// 写了的整个不收，照常发（档案的头照旧）。
#[test]
fn written_headers_replace_the_profiles_and_a_wrong_list_is_ignored() {
    let server = served(vec![says(&["一"]), says(&["二"]), says(&["三"])]);
    let plain = Home::new(None);
    plain.write_config(&config(&server.base_url, "opencode-go", "", ""));
    ask(&plain, &[]);
    let mine = Home::new(None);
    mine.write_config(&config(
        &server.base_url,
        "opencode-go",
        "\"User-Agent: relay/{model}\"",
        "",
    ));
    ask(&mine, &[]);
    let wrong = Home::new(None);
    wrong.write_config(&config(
        &server.base_url,
        "opencode-go",
        "\"User-Agent: relay\", \"Host: evil\"",
        "",
    ));
    ask(&wrong, &[]);
    let sent: Vec<_> = server
        .requests()
        .into_iter()
        .filter(|r| r.method == "POST")
        .collect();
    assert_eq!(sent.len(), 3);
    let session = |i: usize| sent[i].header("x-opencode-session").map(str::len);
    assert_eq!(session(0), Some(4 + 26), "档案的会话头照发");
    assert_eq!(session(1), Some(4 + 26));
    assert_eq!(
        sent[0].header("user-agent"),
        Some(concat!("litemiyu/", env!("CARGO_PKG_VERSION")))
    );
    assert_eq!(sent[1].header("user-agent"), Some("relay/m1"));
    assert_eq!(
        sent[2].header("user-agent"),
        Some(concat!("litemiyu/", env!("CARGO_PKG_VERSION"))),
        "写错了的整个不收"
    );
    assert_eq!(session(2), Some(4 + 26));
    let names = |i: usize| -> Vec<String> {
        sent[i]
            .headers
            .iter()
            .map(|(k, _)| k.to_ascii_lowercase())
            .collect()
    };
    assert_eq!(names(0), names(2), "写错了的那一份和没写的发出去的头一样");
}

/// 列模型（全屏里开 `/model` 时在后台拉）：手写的头里没用到 `{model}` 这几格的照带（`{session_digest}` 照试连接的种子），用到的
/// 不带；档案的头列模型照旧不带。
#[test]
fn the_model_listing_carries_written_headers_without_request_fields() {
    let server =
        crate::support::served_listing(r#"{"data":[{"id":"m1"},{"id":"only-listed"}]}"#, vec![]);
    let config = config(
        &server.base_url,
        "opencode-go",
        "\"X-Relay: r_{session_digest}\", \"X-Model: {model}\", \"X-Out: {max_output}\"",
        "",
    ) + "\n[tui]\nkeys = \"arrows\"\n";
    let session = crate::support::Session::launch(Some(&config), &[], &[]);
    session.wait_for("❯", "输入框");
    session.type_text("/model");
    session.press_enter();
    session.wait_until("列到的模型出现在框里", |s| {
        s.screen().contains("only-listed")
    });
    let listed: Vec<_> = server
        .requests()
        .into_iter()
        .filter(|r| r.method == "GET" && r.path.ends_with("/models"))
        .collect();
    assert_eq!(listed.len(), 1);
    let one = &listed[0];
    assert_eq!(one.header("x-relay"), Some("r_4892557fffff3dae4165d21094"));
    assert_eq!(one.header("x-model"), None);
    assert_eq!(one.header("x-out"), None);
    assert_eq!(one.header("x-opencode-session"), None, "档案的头列模型不带");
}
