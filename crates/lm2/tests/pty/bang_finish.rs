//! 人用 `!` 跑的命令跑完和被打断（U-5，2026-12-07）：
//!
//! - 跑完的那一段洗过再画（颜色转义去掉、回车覆盖的只留最后一段，同跑着时的预览），交给模型的原文一个字节不动。
//! - 进程起来了就算这一轮做了事：两下 `Esc`（照真终端开着 kitty 键盘协议时发的 `CSI 27 u`）打断以后照「已中断」留下这一块，
//!   没有输出的写「没有输出」，不撤回、命令不放回输入框；模型下一次请求看得到 `<user-shell reason="interrupted">`。

use crate::replies::says;
use crate::support::{Session, served};

/// 真终端开着 kitty 键盘协议时按 `Esc` 发的字节（2026-12-07 在 alacritty 里用 strace 录到的）。
const KITTY_ESC: &[u8] = b"\x1b[27u";

/// 输入框里打 `!` 和命令、回车。
fn run(session: &Session, command: &str) {
    session.wait_for("❯", "输入框");
    session.type_text("!");
    session.wait_for("输入要运行的命令", "跑命令的模式");
    session.type_text(command);
    session.press_enter();
}

/// 收到的第一个对话请求（列模型的 GET 不算）。
fn first_post(server: &crate::support::Served) -> Vec<u8> {
    server
        .requests()
        .into_iter()
        .find(|r| r.method == "POST")
        .expect("发了对话请求")
        .body
}

/// 请求体里给模型的那几段字（JSON 解开以后的原文），拼在一起。
fn said_to_model(body: &[u8]) -> String {
    let value: serde_json::Value = serde_json::from_slice(body).expect("请求体是 JSON");
    let mut out = String::new();
    for message in value["messages"].as_array().into_iter().flatten() {
        match &message["content"] {
            serde_json::Value::String(text) => out.push_str(text),
            serde_json::Value::Array(parts) => {
                for part in parts {
                    out.push_str(part["text"].as_str().unwrap_or_default());
                }
            }
            _ => {}
        }
        out.push('\n');
    }
    out
}

#[test]
fn the_finished_output_is_cleaned_on_screen_and_sent_as_it_was() {
    let server = served(vec![says(&["看到了。"])]);
    let session = Session::start(&server.base_url, &[]);
    run(
        &session,
        "printf '\\033[31m%s\\033[0m\\n' 红色的字; printf '进度%s\\r进度%s\\n' 11 22",
    );
    let screen = session.wait_for("看到了。", "跑完了、模型看了结果");
    let red = screen
        .lines()
        .find(|l| l.contains("红色的字") && !l.contains("printf"))
        .expect("输出里那一行");
    assert!(
        !red.contains("[31m") && !red.contains("[0m"),
        "颜色转义去掉：{red}"
    );
    assert!(screen.contains("进度22"), "{screen}");
    assert!(
        !screen.contains("进度11"),
        "回车覆盖的只留最后一段：\n{screen}"
    );
    let said = said_to_model(&first_post(&server));
    assert!(
        said.contains("<user-shell reason=\"exited\">")
            && said.contains("\u{1b}[31m红色的字\u{1b}[0m\n进度11\r进度22\n"),
        "交给模型的是原文（转义、回车都在）：{said:?}"
    );
}

#[test]
fn a_started_bang_stopped_by_two_kitty_escs_stays_in_the_timeline() {
    let server = served(vec![says(&["知道了。"])]);
    let session = Session::start(&server.base_url, &[]);
    run(
        &session,
        "i=0; until [ -e go ] || [ $i -ge 600 ]; do sleep 0.1; i=$((i+1)); done",
    );
    session.wait_for("运行中", "跑起来了");
    std::thread::sleep(std::time::Duration::from_millis(300));
    session.press(KITTY_ESC);
    session.wait_for("再按一次 Esc", "第一下只提示");
    session.press(KITTY_ESC);
    let screen = session.wait_for("已中断", "第二下中断了命令");
    assert!(screen.contains("没有输出"), "没有输出的写明：\n{screen}");
    assert!(!screen.contains("已撤回"), "进程起来了不撤回：\n{screen}");
    assert!(screen.contains("! i=0"), "那一块留在时间线上：\n{screen}");
    session.type_text("接着说");
    session.press_enter();
    session.wait_for("知道了。", "下一句照常发");
    let said = said_to_model(&first_post(&server));
    assert!(
        said.contains("<user-shell reason=\"interrupted\">"),
        "模型看得到被打断的这一次：{said:?}"
    );
    // 命令没放回输入框：接着打的字单独发出去，没有接在命令后面变成一条命令。
    assert!(
        said.contains("接着说") && !said.contains("done接着说"),
        "命令不放回输入框：{said:?}"
    );
}
