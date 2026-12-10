//! 首次引导里的状态行（2026-11-30 协调人用排过函数的程序走了一遍以后报的三处）：
//!
//! - 接模型那一步配好一家、选好模型以后，写完配置在后台又拉一遍模型列表；结果到的时候人已经在下一步了。拉列表这一类的话
//!   （在拉、拉到了、没拉成）只在接模型那一步说：AI 提示词那一屏到完成那一屏，每一帧都没有「模型列表」「连接成功」「已获取」。
//!   没拉成（假服务器列模型回 501）、晚到的拉成了（第一次列模型回 500，后来回列表）两种都造。
//! - 「AI 提示词」那一步写好以后只说「提示词已保存」，不说「新会话开始使用」（引导里还没有会话）。
//! - 进接模型那一步时程序自己在后台取模型目录：取到了不说「已获取模型目录」，取不到的照旧在这一步说。
//!
//! 假服务器全在本机回环，key 是假的。

use std::io::{Read, Write};
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};

use crate::support::{Options, Session};

const DOWN: &[u8] = b"\x1b[B";
const ESC: &[u8] = b"\x1b";

/// 接模型那一步以后（AI 提示词那一屏起）不该出现的字。
const LIST_WORDS: [&str; 3] = ["模型列表", "连接成功", "已获取"];

/// 假的供应商：列模型（`GET`）照 `listed_after` 回（前 `listed_after` 次回 500，以后回列表；`usize::MAX` 是一直回 501），说话
/// （`POST`）回一句「在」。交回地址和列模型来了几次。
fn provider(listed_after: usize) -> (String, Arc<AtomicUsize>) {
    let listener = std::net::TcpListener::bind("127.0.0.1:0").expect("绑得上本机回环");
    let base = format!("http://{}/v1", listener.local_addr().expect("有地址"));
    let gets = Arc::new(AtomicUsize::new(0));
    let counted = Arc::clone(&gets);
    std::thread::spawn(move || {
        for socket in listener.incoming() {
            let Ok(mut socket) = socket else {
                return;
            };
            let mut got = Vec::new();
            let mut chunk = [0u8; 8192];
            let (head_end, length) = loop {
                let Ok(n) = socket.read(&mut chunk) else {
                    break (0, 0);
                };
                if n == 0 {
                    break (0, 0);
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
                    Ok(0) | Err(_) => break,
                    Ok(n) => got.extend_from_slice(&chunk[..n]),
                }
            }
            let reply = if got.starts_with(b"GET") {
                let n = counted.fetch_add(1, Ordering::SeqCst) + 1;
                match (listed_after, n > listed_after) {
                    (usize::MAX, _) => {
                        "HTTP/1.1 501 X\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"
                            .to_string()
                    }
                    (_, true) => {
                        let body = r#"{"data":[{"id":"m-late"},{"id":"m-named"}]}"#;
                        format!(
                            "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                            body.len()
                        )
                    }
                    (_, false) => {
                        "HTTP/1.1 500 X\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"
                            .to_string()
                    }
                }
            } else {
                format!(
                    "HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nConnection: close\r\n\r\n{}",
                    crate::replies::says(&["在"])
                )
            };
            if socket.write_all(reply.as_bytes()).is_err() {}
        }
    });
    (base, gets)
}

/// 第一次运行：操作方式、图标两步回车，接模型那一步选「自定义…」填 `base`，列不出模型，填模型名试通，回车存。交回存
/// 以前那一刻的字节数（[`Session::frames_since`] 从这里数）。
fn saved_a_custom_provider(session: &Session, base: &str) -> usize {
    for wait in ["你喜欢的操作方式", "你看到的是图标"] {
        session.wait_for(wait, "操作方式、图标两步回车过去");
        session.press_enter();
    }
    session.wait_for("选择模型供应商", "接模型那一步");
    for _ in 0..40 {
        session.press(DOWN);
    }
    session.press_enter();
    session.wait_for("支持兼容接口", "自定义的表单");
    session.type_text("jj");
    session.press_enter();
    session.paste(base);
    session.press_enter();
    session.type_text("jjj");
    session.press_enter();
    session.wait_for(
        "未获取到模型列表，请填写模型名后重试",
        "列不出模型：要模型名",
    );
    session.press_enter();
    session.type_text("m-named");
    session.press_enter();
    session.type_text("j");
    session.press_enter();
    session.wait_for("连接成功：m-named 可以用", "点名的模型真发了一句");
    let mark = session.mark();
    session.press_enter();
    session.wait_for("提示词是每次对话开头交给 AI", "存完到 AI 提示词那一步");
    mark
}

/// AI 提示词、用户身份、选择预设一路走到完成那一屏。
fn through_to_done(session: &Session) {
    session.press(DOWN);
    session.press_enter();
    session.wait_for("跳过 →", "用户身份那一步");
    for _ in 0..3 {
        session.press(DOWN);
    }
    session.press_enter();
    session.wait_for("预设决定 AI 可以使用的功能", "选择预设那一步");
    session.press_enter();
    session.wait_for("按 Enter 开始对话", "完成那一屏");
}

/// 从 `mark` 起、AI 提示词那一屏（进度里 `◉ AI 提示词`）起的每一帧都没有 [`LIST_WORDS`]。
fn quiet_after_the_model_step(session: &Session, mark: usize) {
    let frames = session.frames_since(mark);
    let mut checked = 0;
    for frame in frames.iter().skip_while(|f| !f.contains("◉ AI 提示词")) {
        checked += 1;
        for word in LIST_WORDS {
            assert!(
                !frame.contains(word),
                "接模型那一步以后不说「{word}」：\n{frame}"
            );
        }
    }
    assert!(checked > 0, "看到了 AI 提示词那一屏以后的帧");
}

#[test]
fn a_failed_list_after_saving_does_not_show_up_in_the_later_steps() {
    let (base, gets) = provider(usize::MAX);
    let session = Session::launch(None, &[], &[]);
    let mark = saved_a_custom_provider(&session, &base);
    // 试的那一次列过一回；存完在后台又列一回（回 501）。
    session.wait_until("存完在后台又列了一回", |_| {
        gets.load(Ordering::SeqCst) >= 2
    });
    through_to_done(&session);
    quiet_after_the_model_step(&session, mark);
}

#[test]
fn a_late_list_after_saving_does_not_show_up_in_the_later_steps() {
    // 列模型：选「自定义…」试的那一次、填了模型名再试的那一次都回 500，存完在后台的第三次才回列表。
    let (base, _gets) = provider(2);
    let session = Session::launch(None, &[], &[]);
    let mark = saved_a_custom_provider(&session, &base);
    let paths = crate::support::paths::Paths::under(session.data());
    session.wait_until("存完在后台列到了、存下", |_| {
        std::fs::read_dir(paths.model_cache().join("providers"))
            .into_iter()
            .flatten()
            .flatten()
            .any(|entry| {
                std::fs::read_to_string(entry.path()).is_ok_and(|text| text.contains("m-late"))
            })
    });
    through_to_done(&session);
    quiet_after_the_model_step(&session, mark);
}

#[test]
fn the_prompt_step_says_only_that_the_prompt_was_saved() {
    let (base, _gets) = provider(usize::MAX);
    let session = Session::launch(None, &[], &[]);
    saved_a_custom_provider(&session, &base);
    let mark = session.mark();
    session.press_enter();
    session.wait_for("Ctrl+G 外部编辑器", "写几行字的窗");
    session.type_text("回答先给结论😀");
    session.press(ESC);
    session.wait_for("提示词已保存", "存了");
    for frame in session.frames_since(mark) {
        assert!(!frame.contains("新会话"), "引导里不说新会话：\n{frame}");
    }
}

/// 第一次运行、配置里只写了目录从哪里取（`catalog`），开头没走完；交回走到接模型那一步的那一个。
fn at_the_model_step_with_catalog(catalog: &str) -> (Session, Session) {
    let first = Session::launch(None, &[], &[]);
    first.wait_for("你喜欢的操作方式", "开头第一屏");
    let paths = crate::support::paths::Paths::under(first.data());
    std::fs::write(
        paths.config_file(),
        format!("[models.catalog]\nurl = \"{catalog}\"\n"),
    )
    .expect("写得进");
    first.press(ESC);
    assert!(first.wait_exit());
    let options = Options {
        env: vec![("LITEMIYU_CATALOG_UPDATE", "true")],
        ..Options::default()
    };
    let again = first.another_with(&[], &options);
    for wait in ["你喜欢的操作方式", "你看到的是图标"] {
        again.wait_for(wait, "操作方式、图标两步回车过去");
        again.press_enter();
    }
    again.wait_for("选择模型供应商", "接模型那一步");
    (first, again)
}

#[test]
fn a_fetched_catalog_is_not_announced_in_the_opening_but_a_failed_one_is() {
    let (url, fetched) = crate::catalog::serve_catalog(crate::catalog::CATALOG);
    let (_first, session) = at_the_model_step_with_catalog(&url);
    // 取完、收下了：「正在获取模型目录…」那一句不在了。
    session.wait_until("取了目录、收下了", |s| {
        fetched.load(Ordering::SeqCst) >= 1 && !s.screen().contains("正在获取模型目录")
    });
    for frame in session.frames_since(0) {
        assert!(!frame.contains("已获取模型目录"), "取到了不说：\n{frame}");
    }
    // 取不到（地址上没有人听）：照旧在这一步说。
    let (_first, failing) = at_the_model_step_with_catalog("http://127.0.0.1:9/api.json");
    failing.wait_for("未能获取模型目录", "取不到的照旧说");
}
