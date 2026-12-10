//! `sessions.rs` 的几个零件函数，原样从那里挪出来：那一份 545 行，超过门禁的 500 行。

use crate::replies::says;
use crate::support::{Session, served};

/// `root` 下面名字里带 `word` 的（一层层找）。
pub fn walkdir_names(root: &std::path::Path, word: &str) -> Vec<std::path::PathBuf> {
    let mut found = Vec::new();
    let mut dirs = vec![root.to_path_buf()];
    while let Some(dir) = dirs.pop() {
        for entry in std::fs::read_dir(&dir).into_iter().flatten().flatten() {
            let path = entry.path();
            if entry.file_name().to_string_lossy().contains(word) {
                found.push(path.clone());
            }
            if path.is_dir() && !path.is_symlink() {
                dirs.push(path);
            }
        }
    }
    found
}

/// 导出的 Markdown 除去第一行标题的那一截：你说的、回答（一步一行 `- `、最后的话）。标题行另查。
pub fn exported_body(text: &str) -> &str {
    let (head, body) = text.split_once("\n\n").expect("标题下面空一行");
    assert!(
        head.starts_with("# ") && head.len() > 2,
        "第一行是标题：{text}"
    );
    body
}

/// 开 `n` 个会话（Miyu `tests/sessions.rs` 的 `sessions`）：第 i 个说「第 i 号的话」、答「第 i 号的回答。」，最后停在第 n 个。
/// 终端 100 列。假服务器要一直在（放下它这个窗口就连不上了），一起交回。
pub fn sessions(n: usize) -> (crate::support::Served, Session) {
    let answers: Vec<String> = (1..=n)
        .map(|i| says(&[&format!("第 {i} 号的回答。")]))
        .collect();
    let server = served(answers);
    // 100 列：没有侧边栏，屏幕上一行只有正文、框（量列表框的上边框要整行）。
    let options = crate::support::Options {
        cols: Some(100),
        ..crate::support::Options::default()
    };
    let session = Session::start_with(&server.base_url, &[], &options);
    session.wait_for("❯", "输入框");
    for i in 1..=n {
        if i > 1 {
            session.type_text("/new");
            session.press_enter();
            let last = format!("第 {} 号的回答。", i - 1);
            session.wait_until("开了新会话", |s| !s.screen().contains(&last));
        }
        session.type_text(&format!("第 {i} 号的话"));
        session.press_enter();
        // 等到这一轮收了尾（回答后面有收尾行）：回答画出来以后到一轮结束还有一小段，这一段里删当前会话、换预设照发行版
        // 先说「回答进行中」、不办（2026-11-27 帮手四十六：忙的机器上 `deleting_the_current_session…` 这样红过）。
        session.wait_done(&format!("第 {i} 号的回答。"), "她回了、这一轮收了尾");
    }
    (server, session)
}

/// 列表里的几行（带短编号的）。
pub fn rows(session: &Session) -> Vec<String> {
    session
        .screen()
        .lines()
        .filter(|l| l.contains(" #"))
        .map(str::to_string)
        .collect()
}

/// 等列表正好 `count` 行。
pub fn wait_rows(session: &Session, count: usize) {
    session.wait_until(&format!("列表 {count} 行"), |s| rows(s).len() == count);
}

/// 写着 `text` 的通知框左边框的颜色：从字往左找到的第一个不空的格（Miyu `notice_border`）。
pub fn notice_border(session: &Session, text: &str) -> vt100::Color {
    let screen = session.screen();
    let row = screen
        .lines()
        .position(|l| l.contains(text))
        .expect("有这条通知");
    let row = u16::try_from(row).expect("屏幕不到六万行");
    let first = text.chars().next().map(String::from).unwrap_or_default();
    let col = (0..200u16)
        .find(|&c| session.cell(row, c).is_some_and(|(s, _)| s == first))
        .expect("找到字");
    let border = (0..col)
        .rev()
        .find(|&c| {
            session
                .cell(row, c)
                .is_some_and(|(s, _)| !s.trim().is_empty())
        })
        .expect("左边有框");
    session.fg(row, border).expect("在屏幕里")
}
