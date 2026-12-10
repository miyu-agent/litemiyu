//! 流里坏样子给人看的那一类（2026-11-28 帮手四十九，同样的流拿发行版 2026.11.3 跑过，期望的字照它）：没说完连接就关了的是
//! 「临时错误：响应流中途断开」，空行结束了的一整段读不懂的是「响应流异常：响应流中有一段不是 JSON」。前一种是连不上那一类，重试 8 次
//! （2026-11-28 帮手六十九的丙：1、2、4、8、16、30、30、30 秒，测试里经 `LITEMIYU_TEST_RETRY_MS` 一秒缩成 10 毫秒）；后一种照旧重试
//! 5 次。这一步以前前一种归成「响应流异常」，接口配错了（Anthropic 收到 OpenAI Chat 的流）的归成「临时错误：响应流
//! 断在半段 JSON 上」。

use lm2_testkit::{Piece, Reply};

use crate::cli::{Home, Input, serve};

const OK: &str =
    "data: {\"choices\":[{\"index\":0,\"delta\":{\"content\":\"好\"},\"finish_reason\":null}]}\n\n";
const FIN: &str = "data: {\"choices\":[{\"index\":0,\"delta\":{},\"finish_reason\":\"stop\"}]}\n\n";

fn nine(body: &str) -> Vec<Reply> {
    (0..9)
        .map(|_| Reply::stream(vec![Piece::Bytes(body.as_bytes().to_vec())]))
        .collect()
}

fn ask(driver: &str, body: &str) -> (crate::cli::Out, usize) {
    let server = serve(nine(body));
    let home = Home::new(None);
    home.write_config(&crate::cli::config(&server.base_url).replace(
        "driver = \"openai-chat\"",
        &format!("driver = \"{driver}\""),
    ));
    let mut command = home.command(&["ask", "说一句"]);
    command.env("LITEMIYU_TEST_RETRY_MS", "10");
    let out = crate::cli::run(&mut command, Input::Null);
    (out, server.talks().len())
}

#[test]
fn a_stream_that_ends_before_finishing_is_a_passing_error() {
    let (out, talks) = ask("openai-chat", OK);
    assert_eq!(out.code, Some(1), "{out:?}");
    assert!(
        out.stderr.contains("出错：临时错误：响应流中途断开"),
        "{}",
        out.stderr
    );
    assert_eq!(talks, 9, "连不上那一类：头一次加 8 次重试");
}

#[test]
fn a_whole_event_that_is_not_json_is_an_abnormal_stream() {
    let (out, talks) = ask("anthropic", &format!("{OK}{FIN}data: [DONE]\n\n"));
    assert_eq!(out.code, Some(1), "{out:?}");
    assert!(
        out.stderr
            .contains("出错：响应流异常：响应流中有一段不是 JSON"),
        "{}",
        out.stderr
    );
    assert_eq!(talks, 6);
}

/// 流里一行超了上限（这里用测试的口子换成 4 KiB；平常是 16 MiB）：照旧程序的原话收、这一轮当场失败，不重试——同样的请求再发，
/// 对方照样回这么大的一条（2026-11-28 帮手八十一，协调人定）📏。
#[test]
fn a_line_over_the_limit_fails_at_once_without_retrying() {
    let mut body = String::from("data: {\"choices\":[{\"index\":0,\"delta\":{\"content\":\"");
    body.push_str(&"字".repeat(4000));
    let server = serve(nine(&body));
    let home = Home::new(Some(&server.base_url));
    let mut command = home.command(&["ask", "说一句"]);
    command.env("LITEMIYU_TEST_SSE_LIMIT", "4096");
    let out = crate::cli::run(&mut command, Input::Null);
    assert_eq!(out.code, Some(1), "{out:?}");
    assert!(out.stderr.contains("MiB"), "照旧程序的原话：{}", out.stderr);
    assert_eq!(server.talks().len(), 1, "只发了一次请求");
}
