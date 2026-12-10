//! 窗口大小问出来是 0×0（嵌入式设备的串口控制台：没人设过窗口大小，busybox 也没有 `stty`，2026-11-26 帮手三十一在 OpenWrt 上
//! 看到全屏界面什么都画不出来）：问到 0 的那一边照环境变量 `COLUMNS`、`LINES`，没有的当 80 列、24 行。

use crate::replies::says;
use crate::support::{Options, Session, served};

/// 输入框的上边框在第几行（从 0 数），左上角（`╭`）、右上角（`╮`）各在第几列（从 0 数，照字数：边框和空格都占一列）。输入框
/// 在窗口里左右居中，两个角的列加起来是窗口的列数减一。
fn input_box(session: &Session) -> Option<(usize, usize, usize)> {
    let screen = session.screen();
    let lines: Vec<&str> = screen.lines().collect();
    let row = lines.iter().rposition(|line| line.contains('╭'))?;
    let left = lines[row].chars().position(|c| c == '╭')?;
    let right = lines[row].chars().position(|c| c == '╮')?;
    Some((row, left, right))
}

#[test]
fn a_zero_by_zero_terminal_is_drawn_at_eighty_by_twenty_four() {
    let server = served(vec![says(&["串口上的回答"])]);
    let options = Options {
        rows: Some(0),
        cols: Some(0),
        drawn: Some((24, 80)),
        ..Options::default()
    };
    let session = Session::start_with(&server.base_url, &[], &options);
    session.wait_for("❯", "照 80×24 画出了输入框");
    // 照 80 列画：输入框的两个角在第 1、78 列；首页的输入框在 24 行的当中。
    assert_eq!(
        input_box(&session),
        Some((9, 1, 78)),
        "{}",
        session.screen()
    );
    session.type_text("你好");
    session.press_enter();
    session.wait_for("串口上的回答", "说得了话");
}

#[test]
fn columns_and_lines_fill_in_a_zero_size() {
    let server = served(Vec::new());
    let options = Options {
        rows: Some(0),
        cols: Some(0),
        drawn: Some((40, 100)),
        env: vec![("COLUMNS", "100"), ("LINES", "40")],
        ..Options::default()
    };
    let session = Session::start_with(&server.base_url, &[], &options);
    session.wait_for("❯", "照 COLUMNS、LINES 画出了输入框");
    // 照 100 列、40 行画：两个角的列加起来是 99；首页的输入框在 40 行的当中（照 24 行画的在第 9 行）。
    let (row, left, right) = input_box(&session).expect("有输入框");
    assert_eq!(left + right, 99, "{}", session.screen());
    assert!(row > 12, "{row}：{}", session.screen());
}
