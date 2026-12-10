//! 按键的转义序列在 `ESC` 后面断开、分两次到（KS-1，2026-12-07 帮手一百四十六；慢的 ssh、忙的机器上真终端也这样）：开着 kitty
//! 键盘协议时裸的 `ESC` 只会是序列的头，等下文，`Ctrl+Enter` 照样是 `Ctrl+Enter`；没开协议、真按一下 `Esc`（后面什么都没有）
//! 照常是 `Esc`，只多等一小会儿（`term/source.rs` 的 `ESC_WAIT`）。

use std::time::{Duration, Instant};

use lm2_testkit::{Piece, Reply};

use crate::cli::serve;
use crate::replies::says;
use crate::support::{Options, Session, served};

/// 问颜色、问键盘协议都答，键盘协议答认得。
fn kitty() -> Options {
    Options {
        answer: Some(("c0/ca/f5", "1a/1b/26")),
        keyboard: Some(true),
        ..Options::default()
    }
}

#[test]
fn ctrl_enter_cut_after_its_escape_is_still_ctrl_enter() {
    let gaps = [1u64, 5, 20, 100];
    let server = served(
        gaps.iter()
            .map(|gap| says(&[&format!("收到隔 {gap} 毫秒的那一句 ✅")]))
            .collect(),
    );
    let session = Session::start_with(&server.base_url, &[], &kitty());
    session.wait_for("❯", "输入框");
    session.wait_for_raw(b"\x1b[>1u", "认得的终端打开键盘协议");
    for (k, gap) in gaps.iter().enumerate() {
        let said = format!("隔 {gap} 毫秒拆开的 Ctrl+Enter，中文结尾🙂");
        session.type_text(&said);
        session.wait_for(&said, "打的字上了屏");
        // 拆开写：`ESC` 先到，隔一会儿到后一半（这一停是要测的情形本身，不是等效果）。
        session.press(b"\x1b");
        std::thread::sleep(Duration::from_millis(*gap));
        session.press(b"[13;5u");
        session.wait_done(
            &format!("收到隔 {gap} 毫秒的那一句 ✅"),
            "照 Ctrl+Enter 发出去、答完",
        );
        assert!(
            server
                .received()
                .iter()
                .any(|body| String::from_utf8_lossy(body).contains(&said)),
            "第 {k} 句发出去了"
        );
        assert!(
            !session.screen().contains("[13;5u"),
            "后一半没有当字打进输入框：\n{}",
            session.screen()
        );
    }
}

#[test]
fn a_real_escape_without_the_protocol_is_still_escape_soon() {
    // 没开键盘协议（终端不答）：真按一下 `Esc` 是裸的 `\x1b`、后面什么都没有。在回答时按第一下，提示「再按一次」。
    // 只回头一段字，停 20 秒：这一轮一直在跑。
    let body = says(&["写到一半"]);
    let first = body.split_inclusive("\n\n").next().unwrap_or_default();
    let server = serve(vec![Reply::stream(vec![
        Piece::Bytes(first.as_bytes().to_vec()),
        Piece::Wait(Duration::from_secs(20)),
    ])]);
    let session = Session::start(&server.base_url, &[]);
    session.wait_for("❯", "输入框");
    session.type_text("说一句，表情结尾🐢");
    session.press_enter();
    session.wait_for("写到一半", "这一轮在跑");
    let from = Instant::now();
    session.press(b"\x1b");
    session.wait_for("再按一次 Esc 中断", "第一下只提示");
    let took = from.elapsed();
    eprintln!("按 Esc 到提示：{took:?}");
    assert!(
        took < Duration::from_millis(500),
        "裸的 Esc 只多等 30 毫秒上下：{took:?}"
    );
}
