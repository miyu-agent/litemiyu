//! 敲门敲不响（RD-1，2026-12-08）：主线程叫读按键的线程停下（`/config` 让出终端给设置页的子进程、`Ctrl+G` 让给编辑器）要往门里写
//! 一个字把它从 `poll` 上叫醒；写不进的（内存很紧时 `ENOBUFS`、`ENOMEM`）原来照样没有期限地等它回话，对话就一直停住、按键没反应。
//! 测试的口子 `LITEMIYU_TEST_KNOCK_LOST` 把敲门的那一头换成写不进的（`lm2-ui/src/reader.rs`），每一条自己带等的期限
//! （`wait_for`），停住的是红、不挂死。

use crate::replies::says;
use crate::settings_child::children;
use crate::support::{Options, Session, served};

fn options(env: Vec<(&'static str, &'static str)>) -> Options {
    Options {
        more_env: vec![("LITEMIYU_TEST_KNOCK_LOST".into(), "1".into())],
        env,
        ..Options::default()
    }
}

#[test]
fn config_opens_in_process_when_the_knock_is_lost_and_keys_still_work() {
    let server = served(vec![says(&["回来了"])]);
    let session = Session::start_with(&server.base_url, &[], &options(Vec::new()));
    session.wait_for("❯", "输入框");
    session.type_text("/config");
    session.press_enter();
    session.wait_for("Enter 进入", "设置页照样开了（在对话进程里）");
    assert!(
        children(&session).is_empty(),
        "没起子进程：读按键的线程叫不停时不让出终端"
    );
    session.press(b"\x1b");
    session.wait_until("回到对话", |s| {
        let screen = s.screen();
        screen.contains("❯") && !screen.contains("Enter 进入")
    });
    session.type_text("还能说话");
    session.press_enter();
    session.wait_for("回来了", "按键有反应、这一句发出去了");
}

#[test]
fn ctrl_g_does_not_hang_when_the_knock_is_lost_and_keys_still_work() {
    let server = served(Vec::new());
    let session = Session::start_with(
        &server.base_url,
        &[],
        &options(vec![("VISUAL", "printf 'written in the editor' >")]),
    );
    session.wait_for("❯", "输入框");
    session.type_text("draft");
    session.wait_for("❯ draft", "打的字");
    session.press(b"\x07");
    // 编辑器没开（照「编辑器起不来」办），草稿留着；对话不停住，接着打的字照常进框。
    session.type_text("!");
    session.wait_for("❯ draft!", "按键有反应");
}

/// RD-2：会话停下时（这里是 `/delete` 删掉开着的会话）要敲自己的门铃叫醒等收件目录的线程（`lm2-core/src/peers/listen.rs`），
/// 原来敲不响也没有期限地等它退，引擎一直停住：删不完、下一句发不出去。
#[test]
fn deleting_the_open_session_does_not_hang_when_its_doorbell_cannot_ring() {
    let server = served(vec![says(&["要删的回答"]), says(&["删完以后的回答"])]);
    let session = Session::start_with(&server.base_url, &[], &options(Vec::new()));
    session.wait_for("❯", "输入框");
    session.type_text("说一句再删");
    session.press_enter();
    session.wait_done("要删的回答", "答完");
    session.type_text("/delete");
    session.press_enter();
    session.wait_for("已删除「", "删了");
    session.type_text("删完再说一句");
    session.press_enter();
    session.wait_for("删完以后的回答", "引擎没停住，下一句发出去了");
}
