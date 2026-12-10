//! 出厂档案里会改变请求的几样、出错和重试（2026-11-27 帮手四十三，期望照发行版 2026.11.2 同一个场景发出去的请求写；对照脚本在
//! 帮手的目录里，`bench/profiles.py` 是留在仓库里的那一份）：`User-Agent`、opencode 的会话头、思考照来路写回、DeepSeek 接着写、
//! `Retry-After`、从报错里学窗口。都用 `ask`，供应商的地址指着本机的假服务器。

use std::time::{Duration, Instant};

use lm2_testkit::{Piece, Reply};

use crate::cli::{Home, Input};
use crate::replies::says;
use crate::support::served;

fn config(base_url: &str, provider: &str) -> String {
    format!(
        "[providers.{provider}]\ndriver = \"openai-chat\"\nbase_url = \"{base_url}\"\nkey = {{ env = \"LITEMIYU_TEST_KEY\" }}\n\n\
         [providers.{provider}.models.\"m1\"]\n\n[models]\nchat = \"{provider}/m1\"\n"
    )
}

fn home(base_url: &str, provider: &str) -> Home {
    let home = Home::new(None);
    home.write_config(&config(base_url, provider));
    home
}

/// opencode 的会话编号的前 12 位（同旧程序 `models/headers.rs` 的 `time_part`）：UUIDv7 的毫秒数乘 4096 按位取反、留低 48 位。
fn time_part(session: &str) -> String {
    let hex: String = session.chars().filter(|c| *c != '-').collect();
    let ms = u64::from_str_radix(&hex[..12], 16).expect("UUIDv7");
    format!("{:012x}", !ms.wrapping_mul(0x1000) & 0xFFFF_FFFF_FFFF)
}

#[test]
fn requests_carry_the_user_agent_and_opencode_gets_its_session_headers() {
    let server = served(vec![says(&["一"])]);
    let plain = home(&server.base_url, "fake");
    assert_eq!(plain.run(&["ask", "第一句"], Input::Null).code, Some(0));
    let sent = &server.requests()[0];
    assert_eq!(
        sent.header("user-agent"),
        Some(concat!("litemiyu/", env!("CARGO_PKG_VERSION")))
    );
    assert_eq!(sent.header("x-opencode-session"), None);

    let server = served(vec![says(&["一"]), says(&["二"])]);
    let zen = home(&server.base_url, "opencode");
    assert_eq!(zen.run(&["ask", "第一句"], Input::Null).code, Some(0));
    assert_eq!(zen.run(&["ask", "-c", "第二句"], Input::Null).code, Some(0));
    let session = zen.sessions().pop().expect("有一个会话");
    let sent = server.requests();
    for one in &sent {
        assert_eq!(one.header("user-agent"), Some("opencode/2.0.21"));
        assert_eq!(one.header("x-opencode-client"), Some("cli"));
        assert_eq!(one.header("x-opencode-project"), Some("global"));
        let id = one.header("x-opencode-session").expect("有会话头");
        assert!(
            id.starts_with(&format!("ses_{}", time_part(&session))),
            "{id}"
        );
        assert_eq!(id.len(), 4 + 26);
    }
    assert_eq!(
        sent[0].header("x-opencode-session"),
        sent[1].header("x-opencode-session"),
        "同一个会话重开以后还是同一个头"
    );
}

#[test]
fn thinking_from_the_reasoning_field_is_sent_back_in_that_field() {
    let think = "data: {\"choices\":[{\"index\":0,\"delta\":{\"reasoning\":\"想一想\"},\"finish_reason\":null}]}\n\n";
    let server = served(vec![format!("{think}{}", says(&["答"])), says(&["二"])]);
    let home = home(&server.base_url, "fake");
    assert_eq!(home.run(&["ask", "第一句"], Input::Null).code, Some(0));
    assert_eq!(
        home.run(&["ask", "-c", "第二句"], Input::Null).code,
        Some(0)
    );
    let body = String::from_utf8_lossy(&server.requests()[1].body).into_owned();
    assert!(
        body.contains(r#"{"role":"assistant","content":"答","reasoning":"想一想"}"#),
        "{body}"
    );
}

#[test]
fn deepseek_continues_a_cut_reply_with_prefix_on_its_beta_path() {
    let whole = says(&["写到一半", "没写完"]);
    let cut = whole[..whole.find("没写完").expect("有") - 40].to_owned();
    let server = served(vec![cut, says(&["接着写完"])]);
    let home = home(&server.base_url, "deepseek");
    assert_eq!(home.run(&["ask", "写长的"], Input::Null).code, Some(0));
    let sent = server.requests();
    assert_eq!(sent[0].path, "/v1/chat/completions");
    assert_eq!(sent[1].path, "/v1/beta/chat/completions");
    let body = String::from_utf8_lossy(&sent[1].body).into_owned();
    assert!(
        body.contains(
            r#"{"role":"assistant","content":"写到一半","reasoning_content":"","prefix":true}]"#
        ),
        "半截那一条是最后一条、带着 prefix：{body}"
    );
    assert!(!body.contains("reply-cut"), "不带「回复被截断」那一句");
}

#[test]
fn a_rate_limit_waits_as_long_as_the_provider_says_and_not_beyond_two_minutes() {
    let limited = |after: &str| {
        Reply::error(
            429,
            &[("Content-Type", "application/json"), ("Retry-After", after)],
            r#"{"error":{"message":"Rate limit reached"}}"#,
        )
    };
    let server = crate::support::served_replies(vec![
        limited("2"),
        Reply::stream(vec![Piece::Bytes(says(&["好"]).into_bytes())]),
    ]);
    let home = home(&server.base_url, "fake");
    let started = Instant::now();
    assert_eq!(home.run(&["ask", "说一句"], Input::Null).code, Some(0));
    assert!(
        started.elapsed() >= Duration::from_millis(1900),
        "照 Retry-After 等了 2 秒"
    );

    let server = crate::support::served_replies(vec![
        limited("300"),
        Reply::stream(vec![Piece::Bytes(says(&["好"]).into_bytes())]),
    ]);
    let home = self::home(&server.base_url, "fake");
    let out = home.run(&["ask", "说一句"], Input::Null);
    assert_eq!(server.requests().len(), 1, "要等 5 分钟的不等");
    assert!(
        out.stderr.contains("HTTP 429: Rate limit reached"),
        "{}",
        out.stderr
    );
}

/// 报的上限原来是 1000：比系统提示加工具说明还小，照学到的窗口的下限（清单乙 8，2026-11-28 帮手八十一）不该记，改成 100000。
#[test]
fn a_stated_context_limit_is_learned_and_kept_in_the_state_folder() {
    let too_long = Reply::error(
        400,
        &[("Content-Type", "application/json")],
        r#"{"error":{"message":"This model's maximum context length is 100000 tokens. However, your messages resulted in 150000 tokens.","code":"context_length_exceeded"}}"#,
    );
    let server = crate::support::served_replies(vec![too_long]);
    let home = home(&server.base_url, "fake");
    let _ = home.run(&["ask", "说一句"], Input::Null);
    let learned = std::fs::read_to_string(home.data.join("state/models/learned.json"))
        .expect("记下了 learned.json");
    assert!(
        learned.starts_with(r#"{"fake/m1":{"window":{"value":100000,"at":""#),
        "{learned}"
    );
}
