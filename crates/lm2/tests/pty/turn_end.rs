//! 回答说完（流里来了 `[DONE]`）这一轮就收尾，不等对方关连接（2026-11-27 帮手四十六）。
//!
//! 原来读到 `[DONE]` 以后还把正文剩下的读干净，好让连接还回去复用（`turn/request.rs`）；对方关了连接才算正文完的回应（没有
//! `Content-Length`、不分块，假模型服务器和一些代理就是这样）复用不了，读它就是一直等到对方关：回答画完了，界面还一直
//! 「回答进行中」，`/edit`、换预设、删当前会话都被拒。机器忙的时候假服务器写完到关连接之间也会被拖住，端到端整套跑时
//! 好几条在这一段里红过。发行版 2026.11.2 读到 `[DONE]` 当场收尾。

use lm2_testkit::{Piece, Reply};

use crate::replies::says;
use crate::support::{Session, served_replies};

#[test]
fn a_turn_ends_at_done_while_the_server_keeps_the_connection_open() {
    // 头一个回答说完以后服务器不关连接，一直等到这一头关（`Stall`）：改之前要等读超时（300 秒）这一轮才收尾。
    let server = served_replies(vec![
        Reply::stream(vec![
            Piece::Bytes(says(&["说完了。"]).into_bytes()),
            Piece::Stall,
        ]),
        Reply::stream(vec![Piece::Bytes(says(&["第二句的回答。"]).into_bytes())]),
    ]);
    let session = Session::start(&server.base_url, &[]);
    session.wait_for("❯", "输入框");
    session.type_text("头一句");
    session.press_enter();
    session.wait_done("说完了。", "说完就收尾");
    // 收了尾就能接着说：下一句是新的一轮，不是插进上一轮的话。
    session.type_text("第二句");
    session.press_enter();
    session.wait_for("第二句的回答。", "第二轮的回答");
    let talks = server
        .received()
        .into_iter()
        .filter(|body| String::from_utf8_lossy(body).contains("\"tools\""))
        .count();
    assert_eq!(talks, 2, "两轮各一次请求");
}
