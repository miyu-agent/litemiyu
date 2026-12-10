//! 读回答时不照安静了多久判错（U-3，2026-12-06 项目主人：「当AI要编辑一个很长的文件，准备时间很长，会出现“模型过长时间没有
//! 相应”之类的报错，然后重新请求？这个设计去掉」）：对方不出字、只发保活注释、只发空的增量，都一直等，不报错、不重发；对方真的
//! 断了照旧报、照旧重试；`finish_reason` 到了、只差 `[DONE]` 的只再等一小截就当说完了。原来照 `LITEMIYU_TEST_IDLE_MS`
//! 把 180 秒换成 1 秒测「卡住」，U-3 去掉了这个时限，也去掉了这个口子。
//!
//! 十分钟以上的等待没有在这里真等：读回答的这一头已经没有任何照时间判错的地方（`lm2-core` 的 `turn/quiet.rs`，连模型的客户端
//! 两次读之间不设时限，`setup/tls.rs`），等二十秒和等十分钟走的是同一条路；TCP 保活的设置另有 `lm2-net` 的单元测试。半开的
//! 连接（对方机器没了、没发 FIN/RST）这里造不出来，没有测。

use std::time::{Duration, Instant};

use lm2_testkit::{Piece, Reply};

use crate::cli::{Home, Input, Out, serve};

/// 先说一段「前半」，再每 0.1 秒发 `filler`（不带内容）、发 `secs` 秒，最后说「后半」、说完。
fn filling(filler: &str, secs: u64) -> Reply {
    let mut pieces = vec![Piece::Bytes(
        b"data: {\"choices\":[{\"index\":0,\"delta\":{\"content\":\"\xe5\x89\x8d\xe5\x8d\x8a\"},\"finish_reason\":null}]}\n\n"
            .to_vec(),
    )];
    for _ in 0..secs * 10 {
        pieces.push(Piece::Wait(Duration::from_millis(100)));
        pieces.push(Piece::Bytes(filler.as_bytes().to_vec()));
    }
    pieces.push(Piece::Bytes(
        "data: {\"choices\":[{\"index\":0,\"delta\":{\"content\":\"后半😀\"},\"finish_reason\":\"stop\"}]}\n\ndata: [DONE]\n\n"
            .as_bytes()
            .to_vec(),
    ));
    Reply::stream(pieces)
}

/// `ask` 说一句；`more` 是多写进模型那一节的配置。交回输出和对方收到了几次请求。
fn ask(replies: Vec<Reply>, more: &str) -> (Out, usize) {
    let server = serve(replies);
    let home = Home::new(None);
    home.write_config(&format!(
        "[providers.fake]\ndriver = \"openai-chat\"\nbase_url = \"{}\"\nkey = {{ env = \"LITEMIYU_TEST_KEY\" }}\n\n\
         [providers.fake.models.\"m1\"]\n{more}\n\n[models]\nchat = \"fake/m1\"\n",
        server.base_url
    ));
    let mut command = home.command(&["ask", "说一段"]);
    command.env("LITEMIYU_TEST_RETRY_MS", "10");
    // 原来的口子设着也不起作用（U-3 去掉了）：改以前照它 1 秒判卡住、3 秒判总超时，这几条在改以前是红的。
    command.env("LITEMIYU_TEST_IDLE_MS", "1000");
    command.env("LITEMIYU_TEST_TOTAL_MS", "3000");
    let out = crate::cli::run(&mut command, Input::Null);
    (out, server.talks().len())
}

/// 只发保活注释（原来 180 秒以后判卡住、重发），这里发 5 秒：一直等，说完了，请求只有一次。
#[test]
fn keepalive_comments_are_waited_out() {
    let (out, talks) = ask(vec![filling(": ping\n\n", 5)], "");
    assert_eq!(out.code, Some(0), "{out:?}");
    assert_eq!(out.stdout, "前半后半😀\n");
    assert_eq!(talks, 1, "不重发");
}

/// 只发空的增量：同上。思考强度是 `high` 的也一样（原来时限照它放大两倍）。
#[test]
fn empty_deltas_are_waited_out() {
    let empty = "data: {\"choices\":[{\"index\":0,\"delta\":{\"content\":\"\"},\"finish_reason\":null}]}\n\n";
    let (out, talks) = ask(
        vec![filling(empty, 3)],
        "reasoning = [\"low\", \"medium\", \"high\"]\neffort = \"high\"",
    );
    assert_eq!(out.code, Some(0), "{out:?}");
    assert_eq!(talks, 1);
}

/// 中转站把整个工具调用攒齐了才发、这期间一个字节都不发（`limits-audit.md` 第 2 条实测的情形）：二十秒不出字，照样等到，
/// 请求只有一次，没有「模型没有响应」。
#[test]
fn a_silent_reply_is_waited_for() {
    let silent = Reply::stream(vec![
        Piece::Wait(Duration::from_secs(20)),
        Piece::Bytes(
            "data: {\"choices\":[{\"index\":0,\"delta\":{\"content\":\"终于说了😀\"},\"finish_reason\":\"stop\"}]}\n\ndata: [DONE]\n\n"
                .as_bytes()
                .to_vec(),
        ),
    ]);
    let started = Instant::now();
    let (out, talks) = ask(vec![silent], "");
    assert_eq!(out.code, Some(0), "{out:?}");
    assert_eq!(out.stdout, "终于说了😀\n");
    assert_eq!(talks, 1, "不重发");
    assert!(started.elapsed() >= Duration::from_secs(20));
    assert!(!out.stderr.contains("没有响应"), "{}", out.stderr);
}

/// 对方真的断了（说了一半就关了连接）：照旧报、照旧重试，重试的那一次说完了。
#[test]
fn a_dropped_connection_is_still_retried() {
    let cut = Reply::stream(vec![Piece::Bytes(
        b"data: {\"choices\":[{\"index\":0,\"delta\":{\"content\":\"\xe4\xb8\x80\"},\"finish_reason\":null}]}\n\n"
            .to_vec(),
    )]);
    let whole = Reply::stream(vec![Piece::Bytes(
        "data: {\"choices\":[{\"index\":0,\"delta\":{\"content\":\"重来以后说完了\"},\"finish_reason\":\"stop\"}]}\n\ndata: [DONE]\n\n"
            .as_bytes()
            .to_vec(),
    )]);
    let (out, talks) = ask(vec![cut, whole], "");
    assert_eq!(talks, 2, "断了重试了一次：{out:?}");
    assert!(out.stdout.contains("重来以后说完了"), "{out:?}");
}

#[test]
fn a_finished_reply_waiting_for_done_ends_after_a_short_grace() {
    let finished = Reply::stream(vec![
        Piece::Bytes(
            b"data: {\"choices\":[{\"index\":0,\"delta\":{\"content\":\"done\"},\"finish_reason\":null}]}\n\n\
data: {\"choices\":[{\"index\":0,\"delta\":{},\"finish_reason\":\"stop\"}],\"usage\":{\"prompt_tokens\":10,\"completion_tokens\":1,\"total_tokens\":11}}\n\n"
                .to_vec(),
        ),
        Piece::Stall,
    ]);
    let started = Instant::now();
    let (out, talks) = ask(vec![finished], "");
    assert_eq!(out.code, Some(0), "{out:?}");
    assert_eq!(out.stdout, "done\n");
    assert_eq!(talks, 1);
    assert!(started.elapsed() < Duration::from_secs(30), "只再等一小截");
}

/// Responses 的一段事件（`data: …` 加空行）。
fn event(json: &str) -> Piece {
    Piece::Bytes(format!("data: {json}\n\n").into_bytes())
}

/// Responses 接口里工具参数慢慢流 3 秒（清单乙 2，2026-11-28 帮手八十一：原来参数只攒着不算，过了「卡住」的时限就整次重新生成；
/// U-3 以后没有这个时限，这条照旧守着不重来）📝。
#[test]
fn responses_arguments_streaming_longer_than_the_idle_limit_are_not_a_stall() {
    let mut pieces = vec![event(
        r#"{"type":"response.output_item.added","output_index":0,"item":{"type":"function_call","id":"fc_1","call_id":"call_1","name":"read","arguments":""}}"#,
    )];
    pieces.push(event(
        r#"{"type":"response.function_call_arguments.delta","output_index":0,"delta":"{\"path\":\""}"#,
    ));
    for _ in 0..30 {
        pieces.push(Piece::Wait(Duration::from_millis(100)));
        pieces.push(event(
            r#"{"type":"response.function_call_arguments.delta","output_index":0,"delta":"长"}"#,
        ));
    }
    pieces.push(event(
        r#"{"type":"response.function_call_arguments.delta","output_index":0,"delta":".md\"}"}"#,
    ));
    pieces.push(event(
        r#"{"type":"response.output_item.done","output_index":0,"item":{"type":"function_call","id":"fc_1","call_id":"call_1","name":"read"}}"#,
    ));
    pieces.push(event(
        r#"{"type":"response.completed","response":{"usage":{"input_tokens":10,"output_tokens":5}}}"#,
    ));
    let after = Reply::stream(vec![
        event(
            r#"{"type":"response.output_item.added","output_index":0,"item":{"type":"message","id":"msg_1"}}"#,
        ),
        event(r#"{"type":"response.output_text.delta","output_index":0,"delta":"读过了✅"}"#),
        event(
            r#"{"type":"response.completed","response":{"usage":{"input_tokens":20,"output_tokens":2}}}"#,
        ),
    ]);
    let server = serve(vec![Reply::stream(pieces), after]);
    let home = Home::new(None);
    home.write_config(&format!(
        "[providers.fake]\ndriver = \"openai-responses\"\nbase_url = \"{}\"\nkey = {{ env = \"LITEMIYU_TEST_KEY\" }}\n\n\
         [providers.fake.models.\"m1\"]\n\n[models]\nchat = \"fake/m1\"\n",
        server.base_url
    ));
    let mut command = home.command(&["ask", "读一个文件"]);
    let out = crate::cli::run(&mut command, Input::Null);
    assert_eq!(out.code, Some(0), "{out:?}");
    assert!(out.stdout.contains("读过了✅"), "{out:?}");
    let talks = server.talks();
    assert_eq!(talks.len(), 2, "没有重来：第二次请求带着工具的结果");
    assert!(talks[1].contains("call_1"), "{}", talks[1]);
}
