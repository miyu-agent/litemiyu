//! 没人看着的子代理出字时界面不白画（帮手三十四，2026-11-26）：子代理一段段推来的想的、说的字，屏幕上哪一处都不会变（子代理
//! 状态行只写它在想、在说、在调什么，和它的用时、用量），界面不为每一段画一帧；状态行照一秒一次的节拍、照它换了做什么照常画。
//!
//! 数帧：程序一帧套着同步输出的首尾写一次（`src/screen.rs`），屏幕上没变也写首尾，所以数收尾的那一截就是画了几帧
//! （`support/frames.rs`）。子会话一段段地慢慢说 [`PIECES`] 段（假服务器每段之间停一小会儿），这期间画的帧数不随段数涨。

use std::io::{Read, Write};
use std::time::Duration;

use crate::replies::{calls, says};
use crate::support::Session;

/// 子会话的 system 末尾接的那一段（`resources/core/jobs/subagent-venue.txt`）的开头。
const CHILD: &str = "You are a subagent, started by another session";
/// 子会话慢慢说几段。
const PIECES: usize = 80;
/// 每段之间停多久：比界面一帧的节拍（`layout.json` 的 `frame_ms`，33 毫秒）短一点，原来几乎每段都单独画一帧。
const GAP: Duration = Duration::from_millis(25);

/// 照请求回：子会话先等 `go` 文件，等到了慢慢说一大段；主会话派它、派出去说一句、看到回报说一句。交回一段段的 SSE 和每段
/// 之后停多久。
fn answer(body: &str) -> Vec<(String, Duration)> {
    let tool = body.contains(r#""role":"tool""#);
    let at_once = |sse: String| vec![(sse, Duration::ZERO)];
    if body.contains(CHILD) {
        if !tool {
            return at_once(calls(
                "shell",
                r#"{"command":"sh -c 'i=0; until [ -e go ] || [ $i -ge 600 ]; do sleep 0.05; i=$((i+1)); done'","description":"Wait for go"}"#,
            ));
        }
        let pieces: Vec<String> = (0..PIECES).map(|n| format!("第{n}段。")).collect();
        let refs: Vec<&str> = pieces.iter().map(String::as_str).collect();
        return says(&refs)
            .split_inclusive("\n\n")
            .map(|event| (event.to_string(), GAP))
            .collect();
    }
    if body.contains("<subagent-report") {
        at_once(says(&["看到回报了。"]))
    } else if tool {
        at_once(says(&["派出去了。"]))
    } else {
        at_once(calls(
            "subagent",
            r#"{"description":"Slow it","prompt":"Wait for the go file, then talk."}"#,
        ))
    }
}

/// 照请求现回的假服务器：一个连接一个线程，一段段写、每段之后停一会儿。
fn served() -> String {
    let listener = std::net::TcpListener::bind("127.0.0.1:0").expect("绑得上本机回环");
    let port = listener.local_addr().expect("有地址").port();
    std::thread::spawn(move || {
        for socket in listener.incoming() {
            let Ok(socket) = socket else {
                return;
            };
            std::thread::spawn(move || reply_to(socket));
        }
    });
    format!("http://127.0.0.1:{port}/v1")
}

/// 读一个请求（头里的 `Content-Length` 那么长的体），一段段回，关连接。
fn reply_to(mut socket: std::net::TcpStream) {
    let mut got = Vec::new();
    let mut chunk = [0u8; 8192];
    let (head_end, length) = loop {
        let Ok(n) = socket.read(&mut chunk) else {
            return;
        };
        if n == 0 {
            return;
        }
        got.extend_from_slice(&chunk[..n]);
        if let Some(at) = got.windows(4).position(|w| w == b"\r\n\r\n") {
            let head = String::from_utf8_lossy(&got[..at]).to_ascii_lowercase();
            let length = head
                .lines()
                .find_map(|line| line.strip_prefix("content-length:"))
                .and_then(|v| v.trim().parse::<usize>().ok())
                .unwrap_or(0);
            break (at + 4, length);
        }
    };
    while got.len() < head_end + length {
        match socket.read(&mut chunk) {
            Ok(0) | Err(_) => return,
            Ok(n) => got.extend_from_slice(&chunk[..n]),
        }
    }
    let body = String::from_utf8_lossy(&got[head_end..]).into_owned();
    let _ = socket.set_nodelay(true);
    let head = "HTTP/1.1 200 X\r\nContent-Type: text/event-stream\r\nConnection: close\r\n\r\n";
    if socket.write_all(head.as_bytes()).is_err() {
        return;
    }
    for (piece, gap) in answer(&body) {
        if socket
            .write_all(piece.as_bytes())
            .and_then(|()| socket.flush())
            .is_err()
        {
            return;
        }
        std::thread::sleep(gap);
    }
}

#[test]
fn an_unwatched_subagent_talking_piece_by_piece_does_not_draw_a_frame_per_piece() {
    let session = Session::start(&served(), &[]);
    session.wait_for("❯", "输入框");
    session.type_text("派个子代理慢慢说");
    session.press_enter();
    session.wait_for("派出去了。", "主会话派出去以后说的");
    session.wait_until("子代理在等 go 文件，主会话闲着", |s| {
        let screen = s.screen();
        screen.contains("until [ -e go ]") && screen.contains(crate::support::DONE)
    });
    let mark = session.mark();
    std::fs::write(session.work().join("go"), "").expect("写得进");
    session.wait_for("后台任务完成 · Slow it", "子代理说完、报回来了");
    let frames = session.frames_since(mark);
    let upto = frames
        .iter()
        .position(|f| f.contains("后台任务完成 · Slow it"))
        .expect("有一帧画了回报");
    // 子代理说的那一阵（约两秒）：状态行一秒一次、它换了做什么（在说）、用量、报完各画一帧，加上主会话被叫醒前后的几帧。
    // 原来每段字都画一帧（这一阵画了五六十帧）。
    assert!(
        upto < PIECES / 4,
        "子代理说 {PIECES} 段、没人看着：画了 {upto} 帧"
    );
}
