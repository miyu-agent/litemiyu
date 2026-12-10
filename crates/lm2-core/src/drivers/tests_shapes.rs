//! 流里坏样子归哪一类（2026-11-28 帮手四十九，照旧程序三种接口的 `decode.rs`）：空行结束了的一整段读不懂的是「流里有一段不是
//! JSON」（`bad_stream`）；流完了才冲出来、后面没有空行的那一段读不懂的是「流断在半段 JSON 上」（可以再来）；没说完连接就关了的是
//! 「流断了：没等到 …」（可以再来）。原来照「读不懂的这一段后面流就完了」认半段，一整段 `[DONE]` 这类也算成了半段；没说完的
//! 原话是另写的一句，归成了 `bad_stream`。

/// 一种接口读流的那个函数。
type Stream = fn(
    &mut dyn std::io::BufRead,
    &mut dyn FnMut(crate::openai::Piece<'_>),
) -> Result<crate::openai::Reply, Box<(crate::openai::Reply, String)>>;

fn why(stream: Stream, sse: &str) -> String {
    match stream(&mut sse.as_bytes(), &mut |_| {}) {
        Ok(r) => panic!("该出错，读完了：{}", r.finish),
        Err(e) => e.1,
    }
}

#[test]
fn a_whole_event_that_is_not_json_is_a_bad_stream_and_a_cut_one_is_half_json() {
    let chat = crate::openai::stream;
    let ok = "data: {\"choices\":[{\"index\":0,\"delta\":{\"content\":\"好\"},\"finish_reason\":null}]}\n\n";
    assert_eq!(
        why(chat, &format!("{ok}data: {{\"choices\":[{{\"index\":0\n\n")),
        "流里有一段不是 JSON：{\"choices\":[{\"index\":0"
    );
    assert_eq!(
        why(chat, &format!("{ok}data: {{\"choices\":[{{\"index\":0")),
        "流断在半段 JSON 上：{\"choices\":[{\"index\":0"
    );
    assert_eq!(
        why(chat, ok),
        "流断了：没等到 finish_reason，也没等到 [DONE]"
    );
    assert_eq!(
        why(chat, "<html><body>hi</body></html>\n"),
        "流断了：没等到 finish_reason，也没等到 [DONE]"
    );
    // Anthropic 的接口收到 OpenAI Chat 的流（接口配错了）：`[DONE]` 那一段是空行结束了的一整段。
    let finished =
        "data: {\"choices\":[{\"index\":0,\"delta\":{},\"finish_reason\":\"stop\"}]}\n\n";
    assert_eq!(
        why(
            crate::drivers::anthropic::stream,
            &format!("{ok}{finished}data: [DONE]\n\n")
        ),
        "流里有一段不是 JSON：[DONE]"
    );
    assert_eq!(
        why(crate::drivers::responses::stream, "data: [DONE]\n\n"),
        "流里有一段不是 JSON：[DONE]"
    );
}
