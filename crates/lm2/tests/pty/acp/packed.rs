//! ZT-1：ACP 握手、新建会话、说一句（带一次工具调用）一次都不解构建时压起来的文字（`tests/pty/packed.rs` 开头）。

use std::io::{BufRead, BufReader};
use std::process::Stdio;

use super::{Editor, prompt};
use crate::cli::{Home, serve, stream};
use crate::packed::{HOOK, record, unpacked};
use crate::replies::{calls, says};
use lm2_core::mpsc;

#[test]
fn an_acp_prompt_with_a_tool_call_unpacks_nothing() {
    let server = serve(vec![
        stream(calls("read", r#"{"file_path":"notes.txt"}"#)),
        stream(says(&["笔记里写着 hello。"])),
        stream(says(&["标题"])),
    ]);
    let home = Home::new(Some(&server.base_url));
    std::fs::write(home.work.join("notes.txt"), "hello\n").expect("写得进");
    let file = record("acp");
    let mut child = home
        .command(&["acp"])
        .env(HOOK, &file)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("起得来");
    let stdout = child.stdout.take().expect("有标准输出");
    let (tx, lines) = mpsc::channel();
    std::thread::spawn(move || {
        for line in BufReader::new(stdout).lines().map_while(Result::ok) {
            if tx.send(line).is_err() {
                return;
            }
        }
    });
    let mut editor = Editor {
        stdin: child.stdin.take(),
        child,
        lines,
        next: 0,
        seen: Vec::new(),
    };
    let session = editor.session(&home);
    let id = editor.request("session/prompt", prompt(&session, "看看 notes.txt"));
    let done = editor.answer(id);
    assert_eq!(done["result"]["stopReason"], "end_turn", "{done}");
    assert_eq!(editor.close(), Some(0));
    assert_eq!(unpacked(&file), 0, "ACP 说话、调工具一次都不解");
}
