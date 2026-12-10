//! 打断不排在引擎线程的慢活后面（2026-11-28 审计清单甲 2）：引擎线程正卡在一件慢活上（测试的口子
//! `LITEMIYU_TEST_ENGINE_SLOW_MS`：导出以前先等 8 秒，演导出大会话、列上万个会话这一类），这时在回答的那一轮按两下 `Esc`，
//! 几百毫秒里就停下（「已中断」）。原来打断排在那件慢活后面，要等满 8 秒。

use std::time::{Duration, Instant};

use lm2_testkit::{Piece, Reply};

use crate::cli::serve;
use crate::support::{Options, Session};

/// 说了一半停住的一份回答：这一轮一直在跑。
fn half_said() -> Reply {
    let chunk =
        r#"data: {"choices":[{"index":0,"delta":{"content":"写到一半 🐢"},"finish_reason":null}]}"#;
    Reply::stream(vec![
        Piece::Bytes(format!("{chunk}\n\n").into_bytes()),
        Piece::Stall,
    ])
}

#[test]
fn esc_stops_the_turn_while_the_engine_thread_is_busy_with_a_slow_job() {
    let server = serve(vec![half_said()]);
    let options = Options {
        env: vec![("LITEMIYU_TEST_ENGINE_SLOW_MS", "8000")],
        ..Options::default()
    };
    let session = Session::start_with(&server.base_url, &[], &options);
    session.wait_for("❯", "输入框");
    session.type_text("问一句：慢活后面 🐢");
    session.press_enter();
    session.wait_for("写到一半", "这一轮在跑");
    // 导出：引擎线程在这件上等 8 秒。
    session.type_text("/export");
    session.press_enter();
    std::thread::sleep(Duration::from_millis(300));
    session.press(b"\x1b");
    session.wait_for("再按一次 Esc 中断", "第一下只提示");
    session.press(b"\x1b");
    let from = Instant::now();
    session.wait_for("已中断", "两下 Esc 打断了这一轮");
    let took = from.elapsed();
    assert!(
        took < Duration::from_secs(2),
        "打断以后 {took:?} 才停下（引擎线程那件慢活要 8 秒）"
    );
}
