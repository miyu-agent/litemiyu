//! 工具那一步的输出不整份留在界面里（帮手三十四，2026-11-26）：收着的那一步放掉了输出，点开时照调用编号从会话日志读回来。
//! 端到端看画出来的和原来一样：一个很长的输出，收着、点开、关掉窗口用 `-c` 重开以后再点开，看到的字一样；读的文件在一个
//! 带项目说明的子目录里时，模型看的那一份后面不接项目说明（2026-11-28 去掉了这个功能），点开看到的也没有它。

use crate::replies::{calls, says};
use crate::support::{DONE, Session, served};

/// 文件有几行。
const LINES: usize = 1200;

/// 正文里输出的那几行（「第 N 行」打头的），照屏幕上的先后。
fn shown_lines(screen: &str) -> Vec<String> {
    screen
        .lines()
        .map(str::trim)
        .filter(|l| l.contains("第") && l.contains("行：读进来的内容"))
        .map(str::to_string)
        .collect()
}

/// 点开收起来的那一段（只有一步：读文件），等输出画出来，交回那几行。
fn open_read(session: &Session) -> Vec<String> {
    let row = session
        .row_of(0, "Used 1 tool")
        .expect("收起来的那一行在屏幕上");
    session.click(10, row);
    session.wait_until("点开以后输出画出来", |s| {
        !shown_lines(&s.screen()).is_empty()
    });
    shown_lines(&session.screen())
}

fn file() -> String {
    (1..=LINES)
        .map(|n| format!("第 {n} 行：读进来的内容\n"))
        .collect()
}

#[test]
fn a_long_tool_output_opens_the_same_live_and_after_reopening() {
    let server = served(vec![
        calls("read", r#"{"file_path":"big.txt"}"#),
        says(&["读完了。"]),
    ]);
    let text = file();
    let session = Session::start(&server.base_url, &[("big.txt", text.as_str())]);
    session.wait_for("❯", "输入框");
    session.type_text("读一下");
    session.press_enter();
    session.wait_for("读完了。", "回答");
    session.wait_for(DONE, "这一轮结束");
    session.wait_for("Used 1 tool", "那一步收起来了");
    let live = open_read(&session);
    // 收起来再点开：放掉了又读回来，一样。点开的那一块（铺了底色）点哪里都收起整段。
    let first = live.first().expect("有一行").clone();
    let row = session.row_of(0, &first).expect("点开的输出在屏幕上");
    session.click(10, row);
    session.wait_until("收起来了", |s| shown_lines(&s.screen()).is_empty());
    assert_eq!(open_read(&session), live, "收起来再点开，一样");
    session.type_text("/exit");
    session.press_enter();
    assert!(session.wait_exit(), "退出码 0");
    let again = session.another(&["-c"]);
    again.wait_for("读完了。", "重开以后补发了上一回的");
    again.wait_for("Used 1 tool", "那一步照旧收着");
    assert_eq!(open_read(&again), live, "重开以后点开，一样");
}

#[test]
fn a_read_below_project_notes_gives_the_model_no_notes_and_opens_as_read() {
    let server = served(vec![
        calls("read", r#"{"file_path":"sub/big.txt"}"#),
        says(&["读完了。"]),
    ]);
    let text = file();
    let session = Session::start(&server.base_url, &[]);
    let sub = session.work().join("sub");
    std::fs::create_dir_all(&sub).expect("建得了子目录");
    std::fs::write(sub.join("big.txt"), &text).expect("写得进");
    std::fs::write(sub.join("AGENTS.md"), "子目录的项目说明 NOTE-BELOW\n").expect("写得进");
    session.wait_for("❯", "输入框");
    session.type_text("读一下");
    session.press_enter();
    session.wait_for("读完了。", "回答");
    session.wait_for(DONE, "这一轮结束");
    let received = server.received();
    let second = String::from_utf8_lossy(received.last().expect("有请求"));
    // 2026-11-28 起不再自动带项目说明：模型看的那一份结果后面也不接子目录的（以前的会话日志里接着的那一截，界面照旧只画人看的
    // 那一份，`transcript/output.rs`，单元测试管）。
    assert!(
        !second.contains("NOTE-BELOW"),
        "模型看的那一份结果后面不接子目录的项目说明"
    );
    session.wait_for("Used 1 tool", "那一步收起来了");
    let lines = open_read(&session);
    // 点开的那一段照点的那一刻的位置往下铺（同当场点开：`body_view.rs` 的 `anchor`），看得到头几行。
    assert!(
        lines.first().is_some_and(|l| l.contains("第 1 行")),
        "点开以后照点的位置往下铺，头一行在屏幕上：{lines:?}"
    );
    assert!(
        !session.screen().contains("NOTE-BELOW"),
        "点开看到的是人看的那一份，没有项目说明：\n{}",
        session.screen()
    );
}
