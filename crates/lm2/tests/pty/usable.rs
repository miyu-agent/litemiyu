//! 模型用不上的时候（帮手四十五，2026-11-27）：配置里没有这一家、推不出地址、key 写了引用却取不到，旧程序照开会话，发请求
//! 以前照「没有可用的模型」（分类 `no_model`）结束这一轮，请求一次都不发；`ask` 以 5 退出。期望的字照发行版 2026.11.2 的
//! 输出写（帮手四十五的对照脚本 `probe_chat_forms.py`、`probe_acp_nomodel.py`、`probe_shell_nomodel.py`）。

use crate::cli::{Home, Input, json, serve, stream};
use crate::replies::says;
use crate::support::Session;

/// 一家假供应商 `fake`：`provider` 是它那一段（`driver` 后面的几行），`chat` 是 `[models] chat`。
fn config(provider: &str, chat: &str) -> String {
    format!(
        "[providers.fake]\ndriver = \"openai-chat\"\n{provider}\n[providers.fake.models.\"m1\"]\n\n[models]\nchat = \"{chat}\"\n"
    )
}

/// `ask --format json hi`：交回退出码、标准输出那一行、标准错误；`server` 一次请求都没收到。
fn ask_json(text: &str, env: &[(&str, &str)]) -> (Option<i32>, serde_json::Value, String) {
    let server = serve(vec![stream(says(&["不该到这里"]))]);
    let home = Home::new(None);
    home.write_config(&text.replace("{url}", &server.base_url));
    let mut command = home.command(&["ask", "--format", "json", "hi"]);
    for (k, v) in env {
        command.env(k, v);
    }
    let out = crate::cli::run(&mut command, Input::Null);
    assert!(server.requests().is_empty(), "一次请求都不发：{out:?}");
    (out.code, json(out.stdout.trim()), out.stderr)
}

/// 照旧程序：会话照开（输出里有编号），这一轮以 `no_model` 结束，原话是 `message`；标准错误只说「没有可用的模型」。
fn check_no_model(text: &str, env: &[(&str, &str)], message: &str) {
    let (code, out, err) = ask_json(text, env);
    assert_eq!(code, Some(5), "{out} {err}");
    assert_eq!(out["reason"], "no_model", "{out}");
    assert_eq!(out["error"]["class"], "no_model", "{out}");
    assert_eq!(out["error"]["message"], message, "{out}");
    assert!(out["session"].is_string(), "会话照开：{out}");
    assert_eq!(out["turns"][0]["reason"], "error", "{out}");
    assert_eq!(err, "litemiyu: 没有可用的模型：尚未配置模型\n");
}

#[test]
fn a_key_from_an_unset_variable_is_no_usable_model_and_nothing_is_sent() {
    let text = config(
        "base_url = \"{url}\"\nkey = { env = \"LM2_UNSET_KEY\" }\n",
        "fake/m1",
    );
    check_no_model(&text, &[], r#"provider "fake" has no usable key"#);
    // 设成空的也一样。
    check_no_model(
        &text,
        &[("LM2_UNSET_KEY", "")],
        r#"provider "fake" has no usable key"#,
    );
}

#[test]
fn a_key_missing_from_the_secrets_file_is_no_usable_model() {
    let text = config(
        "base_url = \"{url}\"\nkey = { secret = \"nope\" }\n",
        "fake/m1",
    );
    check_no_model(&text, &[], r#"provider "fake" has no usable key"#);
}

/// 施工 PH-1（同 Miyu `route_written_headers`）：手写的头引用的密钥、环境变量取不到，同 key 取不到：这一轮以「没有可用的模型」结束，
/// 原话点名供应商、头和引用，不带值，请求一次都不发。
#[test]
fn a_header_secret_missing_is_no_usable_model() {
    let text = config(
        "base_url = \"{url}\"\nkey = { env = \"LITEMIYU_TEST_KEY\" }\nheaders = [\"X-Token: Bearer {secret:nope}\"]\n",
        "fake/m1",
    );
    check_no_model(
        &text,
        &[],
        r#"provider "fake" header "X-Token" has no usable {secret:nope}"#,
    );
    let text = config(
        "base_url = \"{url}\"\nkey = { env = \"LITEMIYU_TEST_KEY\" }\nheaders = [\"X-Trace: {env:LM2_UNSET_TRACE}\"]\n",
        "fake/m1",
    );
    check_no_model(
        &text,
        &[],
        r#"provider "fake" header "X-Trace" has no usable {env:LM2_UNSET_TRACE}"#,
    );
}

#[test]
fn a_chat_model_of_a_provider_not_in_the_config_is_no_usable_model() {
    // 档案里认得的编号（`deepseek`）也不照档案的地址发出去：配置里没有这一家。
    let text = config(
        "base_url = \"{url}\"\nkey = { env = \"LITEMIYU_TEST_KEY\" }\n",
        "nobody/m1",
    );
    check_no_model(&text, &[], r#"no provider "nobody""#);
    let text = config(
        "base_url = \"{url}\"\nkey = { env = \"LITEMIYU_TEST_KEY\" }\n",
        "deepseek/x",
    );
    check_no_model(&text, &[], r#"no provider "deepseek""#);
}

#[test]
fn an_address_that_is_not_a_url_or_is_missing_is_no_usable_model() {
    let needs = r#"provider "fake" needs base_url: it matches nothing in the catalog"#;
    for provider in [
        "base_url = \"not a url\"\nkey = { env = \"LITEMIYU_TEST_KEY\" }\n",
        "base_url = \"ftp://127.0.0.1/v1\"\nkey = { env = \"LITEMIYU_TEST_KEY\" }\n",
        "key = { env = \"LITEMIYU_TEST_KEY\" }\n",
    ] {
        check_no_model(&config(provider, "fake/m1"), &[], needs);
    }
}

#[test]
fn an_address_from_a_variable_is_used_and_an_unset_one_is_no_usable_model() {
    let text = config(
        "base_url = { env = \"LM2_URL\" }\nkey = { env = \"LITEMIYU_TEST_KEY\" }\n",
        "fake/m1",
    );
    check_no_model(&text, &[], r#"provider "fake" has no usable base_url"#);
    let server = serve(vec![stream(says(&["好。"]))]);
    let home = Home::new(None);
    home.write_config(&text);
    let mut command = home.command(&["ask", "hi"]);
    command.env("LM2_URL", &server.base_url);
    let out = crate::cli::run(&mut command, Input::Null);
    assert_eq!(out.code, Some(0), "{out:?}");
    assert_eq!(out.stdout, "好。\n");
}

#[test]
fn a_chat_model_written_wrong_is_no_model_before_a_session() {
    let server = serve(Vec::new());
    let home = Home::new(None);
    home.write_config(&config(
        &format!("base_url = \"{}\"\n", server.base_url),
        "nonsense",
    ));
    let out = home.run(&["ask", "--format", "json", "hi"], Input::Null);
    assert_eq!(out.code, Some(5), "{out:?}");
    assert_eq!(
        json(out.stdout.trim()),
        serde_json::json!({"exit": 5, "reason": "no_model", "turns": []})
    );
    assert_eq!(
        out.stderr,
        "litemiyu: 没有可用的模型：尚未配置模型\n提示：运行 'litemiyu config' 添加模型\n"
    );
}

#[test]
fn a_model_asked_for_by_name_must_be_written_like_one_and_its_provider_configured() {
    let server = serve(Vec::new());
    let home = Home::new(Some(&server.base_url));
    let out = home.run(&["ask", "--model", "nonsense", "hi"], Input::Null);
    assert_eq!(out.code, Some(1), "{out:?}");
    assert_eq!(
        out.stderr,
        "litemiyu: 无法使用模型 nonsense：\"nonsense\" is not a model\n"
    );
    let out = home.run(&["ask", "--model", "nobody/m1", "hi"], Input::Null);
    assert_eq!(out.code, Some(1), "{out:?}");
    assert_eq!(
        out.stderr,
        "litemiyu: 无法使用模型 nobody/m1：no provider \"nobody\"\n"
    );
    assert!(server.requests().is_empty());
}

#[test]
fn the_full_screen_says_there_is_no_usable_model_and_sends_nothing() {
    let server = serve(vec![stream(says(&["不该到这里"]))]);
    let text = config(
        &format!(
            "base_url = \"{}\"\nkey = {{ env = \"LM2_UNSET_KEY\" }}\n",
            server.base_url
        ),
        "fake/m1",
    );
    let session = Session::launch(Some(&text), &[], &[]);
    session.wait_for("❯", "输入框");
    session.type_text("hello");
    session.press_enter();
    session.wait_for("出错：没有可用的模型", "这一轮照没有可用的模型结束");
    assert!(server.requests().is_empty(), "一次请求都不发");
}

#[test]
fn a_provider_without_an_address_is_left_out_of_the_model_list() {
    let server = serve(Vec::new());
    let text = format!(
        "{}\n[providers.bad]\ndriver = \"openai-chat\"\nbase_url = \"not a url\"\n\n[providers.bad.models.\"b1\"]\nwindow = 1000\n",
        config(
            &format!(
                "base_url = \"{}\"\nkey = {{ env = \"LITEMIYU_TEST_KEY\" }}\n",
                server.base_url
            ),
            "fake/m1"
        )
    );
    let session = Session::launch(Some(&text), &[], &[]);
    session.wait_for("❯", "输入框");
    session.type_text("/model");
    session.press_enter();
    let screen = session.wait_for("模型  1 个", "只列推得出地址的那一家");
    assert!(!screen.contains("b1"), "{screen}");
}
