//! BG-1：留在后台跑着的会话正在流式输出时切回去，后台命令那一步的时间线状态行不钉在正文最底下，
//! 流到一半的正文也不丢、不错位。

use std::io::{Read, Write};
use std::net::TcpListener;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use crate::replies::says_then_calls;
use crate::support::{Options, Session};

fn read_http_request(stream: &mut std::net::TcpStream) -> String {
    let mut buf = Vec::new();
    let mut tmp = [0u8; 4096];
    let header_end = loop {
        let n = stream.read(&mut tmp).unwrap_or(0);
        if n == 0 {
            return String::from_utf8_lossy(&buf).into_owned();
        }
        buf.extend_from_slice(&tmp[..n]);
        if let Some(pos) = buf.windows(4).position(|w| w == b"\r\n\r\n") {
            break pos + 4;
        }
    };
    let head = String::from_utf8_lossy(&buf[..header_end]);
    let cl: usize = head
        .lines()
        .find_map(|l| {
            let (k, v) = l.split_once(':')?;
            k.eq_ignore_ascii_case("content-length")
                .then(|| v.trim().parse().ok())
                .flatten()
        })
        .unwrap_or(0);
    while buf.len() < header_end + cl {
        let n = stream.read(&mut tmp).unwrap_or(0);
        if n == 0 {
            break;
        }
        buf.extend_from_slice(&tmp[..n]);
    }
    String::from_utf8_lossy(&buf[header_end..]).into_owned()
}

fn send_sse_head(stream: &mut std::net::TcpStream) {
    let _ = stream.write_all(
        b"HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nConnection: close\r\n\r\n",
    );
    let _ = stream.flush();
}

fn send_chunk(stream: &mut std::net::TcpStream, text: &str) {
    let ev = serde_json::json!({
        "choices": [{ "index": 0, "delta": { "content": text }, "finish_reason": null }]
    });
    let _ = stream.write_all(format!("data: {ev}\n\n").as_bytes());
    let _ = stream.flush();
}

fn send_stop(stream: &mut std::net::TcpStream) {
    let _ = stream.write_all(
        b"data: {\"choices\":[{\"index\":0,\"delta\":{},\"finish_reason\":\"stop\"}],\"usage\":{\"prompt_tokens\":120,\"completion_tokens\":20,\"total_tokens\":140}}\n\ndata: [DONE]\n\n",
    );
    let _ = stream.flush();
}

/// BG-1 主场景：先说一句再调后台 `shell`（`run_in_background: true`），第二次请求流到一半时人切走又切回，
/// 之后流完。后台命令那一步必须留在正文上面（不钉在最底下），第二次请求的前后两截都在它下面。
#[test]
fn switching_back_mid_stream_after_bg_shell_keeps_step_above_reply() {
    let listener = TcpListener::bind("127.0.0.1:0").expect("绑得上");
    let port = listener.local_addr().expect("有端口").port();
    let base_url = format!("http://127.0.0.1:{port}/v1");

    let bg_started = Arc::new(AtomicBool::new(false));
    let stream_started = Arc::new(AtomicBool::new(false));
    let release_second = Arc::new(AtomicBool::new(false));

    let bg_s = Arc::clone(&bg_started);
    let st_s = Arc::clone(&stream_started);
    let rel = Arc::clone(&release_second);

    std::thread::spawn(move || {
        for stream in listener.incoming().flatten() {
            let mut s = stream;
            let bg_s = Arc::clone(&bg_s);
            let st_s = Arc::clone(&st_s);
            let rel = Arc::clone(&rel);
            std::thread::spawn(move || {
                let body = read_http_request(&mut s);
                send_sse_head(&mut s);
                let has_tool_res =
                    body.contains("\"role\":\"tool\"") || body.contains("\"role\": \"tool\"");
                if body.contains("BG_SWITCH_TEST") && !has_tool_res {
                    // 第一次请求：先说一句，再调后台命令
                    let sse = says_then_calls(
                        "先起后台命令。",
                        "shell",
                        r#"{"command":"sleep 30","description":"后台睡眠标记","run_in_background":true}"#,
                    );
                    let _ = s.write_all(sse.as_bytes());
                    let _ = s.flush();
                    bg_s.store(true, Ordering::SeqCst);
                } else if body.contains("BG_SWITCH_TEST") {
                    // 第二次请求（工具结果回来后）：先流前半截，等测试切回后再流后半截
                    send_chunk(&mut s, "第二段前半截。");
                    st_s.store(true, Ordering::SeqCst);
                    while !rel.load(Ordering::SeqCst) {
                        std::thread::sleep(Duration::from_millis(20));
                    }
                    send_chunk(&mut s, "第二段收尾完成。");
                    send_stop(&mut s);
                } else {
                    send_chunk(&mut s, "别的会话答复。");
                    send_stop(&mut s);
                }
            });
        }
    });

    let options = Options {
        cols: Some(100),
        rows: Some(30),
        ..Options::default()
    };
    let session = Session::start_with(&base_url, &[], &options);
    session.wait_for("❯", "输入框");
    session.type_text("BG_SWITCH_TEST");
    session.press_enter();

    // 等第一次请求发完（后台命令起起来），立刻切到 /new 让原会话留在后台跑第二次请求
    while !bg_started.load(Ordering::SeqCst) {
        std::thread::sleep(Duration::from_millis(20));
    }
    session.type_text("/new");
    session.press_enter();
    session.wait_until("切到新会话", |s| !s.body().contains("先起后台命令。"));

    // 等原会话在后台开始流第二次请求的前半截
    while !stream_started.load(Ordering::SeqCst) {
        std::thread::sleep(Duration::from_millis(20));
    }
    std::thread::sleep(Duration::from_millis(150));

    // 从 /sessions 切回原会话（第一条就是它）
    session.type_text("/sessions");
    session.press_enter();
    session.wait_for("BG_SWITCH_TEST", "会话列表里见到原会话");
    session.press_enter();
    session.wait_for("先起后台命令。", "切回原会话");

    // 放行第二次请求的后半截，等流完
    release_second.store(true, Ordering::SeqCst);
    session.wait_for("第二段收尾完成。", "第二次请求后半截出现");

    let body = session.body();
    assert!(
        body.contains("第二段前半截。"),
        "切回前流出的前半截不能丢，屏幕：\n{body}"
    );
    let pos_first = body.find("先起后台命令。").expect("有第一段");
    let pos_second = body.find("第二段前半截。").expect("有第二段前半截");
    let pos_end = body.find("第二段收尾完成。").expect("有第二段收尾");
    assert!(
        pos_first < pos_second && pos_second < pos_end,
        "第二段必须排在第一段后面，屏幕：\n{body}"
    );
    // 后台命令那一步（含「后台睡眠标记」或「1 background」/「后台」）不能钉在第二段收尾后面
    if let Some(pos_step) = body.find("后台睡眠标记") {
        assert!(
            pos_step < pos_second,
            "后台命令那一步不能钉在第二段正文底下（pos_step={pos_step}, pos_second={pos_second}），屏幕：\n{body}"
        );
    }
}
