//! 连不上时重试得久一点（2026-11-28 帮手六十九，草稿）：连不上的几类照 1、2、4、8、16、30、30、30 秒等（约 2 分钟），从头一次出错
//! 起有总的上限；全屏界面里等的时候两下 Esc 当场打断。`ask` 的两条用测试的口子 `LITEMIYU_TEST_RETRY_MS` 把表里的一秒缩成几毫秒。

use std::time::{Duration, Instant};

use lm2_testkit::Reply;

use crate::cli::{Home, Input, serve, stream};
use crate::replies::says;
use crate::support::Session;

fn down() -> Reply {
    Reply::error(
        503,
        &[("Content-Type", "application/json")],
        r#"{"error":{"message":"upstream down"}}"#,
    )
}

#[test]
fn ask_waits_through_a_few_refusals_and_then_answers() {
    let server = serve(vec![down(), down(), down(), stream(says(&["好"]))]);
    let home = Home::new(Some(&server.base_url));
    let mut command = home.command(&["ask", "说一句"]);
    command.env("LITEMIYU_TEST_RETRY_MS", "20");
    let started = Instant::now();
    let out = crate::cli::run(&mut command, Input::Null);
    assert_eq!(out.code, Some(0), "{out:?}");
    assert_eq!(out.stdout, "好\n");
    assert_eq!(server.talks().len(), 4, "拒了三次，第四次通了");
    assert!(
        started.elapsed() >= Duration::from_millis((1 + 2 + 4) * 20),
        "照表等了 1、2、4 格"
    );
}

#[test]
fn ask_gives_up_on_a_dead_address_after_the_whole_table() {
    // 绑一个口子再放掉：连上去是「拒绝连接」。
    let port = std::net::TcpListener::bind("127.0.0.1:0")
        .expect("绑得上本机回环")
        .local_addr()
        .expect("有地址")
        .port();
    let home = Home::new(Some(&format!("http://127.0.0.1:{port}/v1")));
    let mut command = home.command(&["ask", "说一句"]);
    command.env("LITEMIYU_TEST_RETRY_MS", "10");
    let started = Instant::now();
    let out = crate::cli::run(&mut command, Input::Null);
    let took = started.elapsed();
    assert_eq!(out.code, Some(1), "{out:?}");
    assert!(
        out.stderr.contains("临时错误：连接被拒绝"),
        "{}",
        out.stderr
    );
    // 1+2+4+8+16+30+30+30 = 121 格，一格 10 毫秒。
    assert!(
        took >= Duration::from_millis(1210) && took < Duration::from_secs(30),
        "{took:?}"
    );
}

#[test]
fn two_escapes_stop_a_retry_wait_at_once() {
    // 一直 503：第三次失败以后要等 4 秒（表里的一秒是真的一秒）。等着的时候两下 Esc，这一轮当场停，不等满 4 秒、不再发。
    let server = serve((0..10).map(|_| down()).collect());
    let session = Session::start(&server.base_url, &[]);
    session.wait_for("❯", "输入框");
    session.type_text("说一句");
    session.press_enter();
    session.wait_for("重试 3/8", "第三次失败，在等 4 秒");
    let sent = server.talks().len();
    let pressed = Instant::now();
    session.press(b"\x1b");
    session.wait_for("再按一次 Esc", "第一下只提示");
    session.press(b"\x1b");
    session.wait_until("这一轮停了", |s| !s.screen().contains("重试 3/8"));
    let took = pressed.elapsed();
    assert!(
        took < Duration::from_secs(3),
        "打断当场停，不等满 4 秒：{took:?}"
    );
    assert_eq!(server.talks().len(), sent, "停了以后不再发");
}
