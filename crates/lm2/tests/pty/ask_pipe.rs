//! `litemiyu ask` 的标准输出那头提前关了（`litemiyu ask … | head -1`，2026-11-28 帮手八十二，清单乙 4）：取消这一轮，后面的工具
//! 不跑，以 141 退出（同被 `SIGPIPE` 结束的程序）。旧版（2026.11.3）和底 `1c4d7d0` 照样跑完这一轮、照样跑工具、以 0 退出。
//! 三种输出都管：`text` 写回答时管道断了、`json` 一个字都还没写（等着的线程看到那头关了）、`jsonl` 边跑边写。

use std::io::{BufRead, BufReader};
use std::process::Stdio;
use std::time::Duration;

use lm2_testkit::{Piece, Reply};

use crate::cli::{Home, serve};
use crate::replies::calls;

/// 跑了会建出来的文件（名字里有中文、表情）。
const MADE: &str = "建出来了-🙂.txt";

/// 先说一行「第一行」，停一会儿，再调 `shell` 建 [`MADE`]。
fn line_then_tool() -> Reply {
    let first = r#"data: {"choices":[{"index":0,"delta":{"role":"assistant","content":"第一行 🙂\n"},"finish_reason":null}]}"#;
    let tool = calls(
        "shell",
        &serde_json::json!({ "command": format!("touch '{MADE}'"), "description": "建文件" })
            .to_string(),
    );
    Reply::stream(vec![
        Piece::Bytes(format!("{first}\n\n").into_bytes()),
        Piece::Wait(Duration::from_millis(1500)),
        Piece::Bytes(tool.into_bytes()),
    ])
}

/// 照 `format` 跑 `ask`，标准输出接管道：`text` 读到第一行就关（`head -1`），别的起来就关；交回退出码。
fn closed_early(home: &Home, format: &str) -> Option<i32> {
    let mut command = home.command(&["ask", "--format", format, "建一个文件"]);
    command
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    let mut child = command.spawn().expect("起得来");
    let stdout = child.stdout.take().expect("有标准输出");
    if format == "json" {
        drop(stdout);
    } else {
        let mut first = String::new();
        BufReader::new(stdout)
            .read_line(&mut first)
            .expect("读得了");
        assert!(!first.is_empty(), "{format}：读到了第一行");
    }
    crate::cli::wait(child).code
}

#[test]
fn a_reader_that_goes_away_cancels_the_turn_and_its_tools() {
    for format in ["text", "json", "jsonl"] {
        let server = serve(vec![line_then_tool(), line_then_tool()]);
        let home = Home::new(Some(&server.base_url));
        let code = closed_early(&home, format);
        assert_eq!(code, Some(141), "{format}：同被 SIGPIPE 结束的程序");
        assert!(
            !home.work.join(MADE).exists(),
            "{format}：那头关了以后的工具没跑"
        );
        assert!(server.talks().len() <= 1, "{format}：没有再请求下一次");
    }
}

/// `shellhook status`、`doctor` 接到提前关掉的管道上（`… | head -c 1`）不崩（审计 LM-19、第二批 F9：原来 `println!` 遇到管道断了
/// panic，发行版以 134 中止）。
#[test]
fn shellhook_status_and_doctor_do_not_abort_on_a_closed_pipe() {
    let home = Home::new(None);
    let cases: [(&[&str], &[i32]); 2] = [
        (&["status"], &[0]),
        (&["doctor", "--shell", "bash"], &[0, 1]),
    ];
    for (args, codes) in cases {
        let sub = args[0];
        let mut command = home.command(&[&["shellhook"][..], args].concat());
        command
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        let mut child = command.spawn().expect("起得来");
        drop(child.stdout.take());
        let out = crate::cli::wait(child);
        assert!(
            out.code.is_some_and(|code| codes.contains(&code)),
            "{sub}：照常的退出码，不是崩了：{out:?}"
        );
        assert!(!out.stderr.contains("panicked"), "{sub}：{out:?}");
    }
}
