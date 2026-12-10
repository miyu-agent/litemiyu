//! 发给没开着的会话的话（2026-11-28 帮手九十二，M-21 / C-13）：信落在对方的收件目录里，之后 `ask -s`、`ask -c` 打开它时同旧程序
//! 先读收件目录，那一句排在人说的这一句前面进日志、进这一次请求，读完的信删掉。

use crate::cli::{Home, Input, serve, stream};
use crate::replies::{calls, says};

/// 会话 `id` 的收件目录里还剩几封没读的信（`.json`）。
pub fn letters(home: &Home, id: &str) -> usize {
    let inbox = home
        .data
        .join("data")
        .join("sessions")
        .join(id)
        .join("inbox");
    std::fs::read_dir(inbox).map_or(0, |entries| {
        entries
            .flatten()
            .filter(|e| e.file_name().to_string_lossy().ends_with(".json"))
            .count()
    })
}

/// 甲给乙的那一次调用。
pub fn letter_call(b: &str) -> String {
    calls(
        "send_message",
        &format!(r#"{{"to":"{b}","message":"从甲来的话：CI 绿了 🎉"}}"#),
    )
}

#[test]
fn ask_s_reads_the_letters_left_while_the_session_was_closed() {
    let server = serve(vec![stream(says(&["乙在"]))]);
    let home = Home::new(Some(&server.base_url));
    let out = home.run(&["ask", "我是乙"], Input::Null);
    assert_eq!(out.code, Some(0), "{out:?}");
    let b = home.sessions().pop().expect("乙开好了");
    let server2 = serve(vec![
        stream(letter_call(&b)),
        stream(says(&["发了"])),
        stream(says(&["收到甲的话了 ✅"])),
    ]);
    home.write_config(&crate::cli::config(&server2.base_url));
    let out = home.run(&["ask", "--yes", "给乙留一句"], Input::Null);
    assert_eq!(out.code, Some(0), "{out:?}");
    let a = home
        .sessions()
        .into_iter()
        .find(|s| *s != b)
        .expect("甲开好了");
    assert_eq!(letters(&home, &b), 1, "信留在乙的收件目录里");

    let out = home.run(&["ask", "-s", &b, "接着说一句"], Input::Null);
    assert_eq!(out.code, Some(0), "{out:?}");
    assert_eq!(out.stdout.trim_end(), "收到甲的话了 ✅");
    let talk = server2.talks().pop().expect("乙说了");
    let short = &a[a.len() - 8..];
    let wanted = format!(
        "<session-message from=\\\"{short}\\\">\\n从甲来的话：CI 绿了 🎉\\n</session-message>\\n接着说一句"
    );
    assert!(
        talk.contains(&wanted),
        "这一次请求里带着甲的话，排在这一句前面：{talk}"
    );
    assert_eq!(letters(&home, &b), 0, "读完的信删掉了");
    // 再接着说一句：那封信不再重复。
    let server3 = serve(vec![stream(says(&["好"]))]);
    home.write_config(&crate::cli::config(&server3.base_url));
    let out = home.run(&["ask", "-s", &b, "再说一句"], Input::Null);
    assert_eq!(out.code, Some(0), "{out:?}");
    let talk = server3.talks().pop().expect("乙说了");
    assert_eq!(talk.matches("从甲来的话").count(), 1, "{talk}");
}

/// C-202（帮手九十二，同旧程序 `bell.rs` 的 `sweep`）：被杀掉的窗口留下的门铃套接字（没人在听），下一个窗口绑门铃时顺手删掉；
/// 有人听着的、名字不像门铃的不动。
#[test]
fn a_new_window_clears_bells_left_by_killed_windows() {
    use std::os::unix::fs::{DirBuilderExt, MetadataExt};
    use std::os::unix::net::UnixDatagram;
    let server = serve(vec![stream(says(&["第一句的回答 🔔"]))]);
    let home = Home::new(Some(&server.base_url));
    assert_eq!(home.run(&["ask", "第一句"], Input::Null).code, Some(0));
    let id = home.sessions().remove(0);
    // 套接字的地址最多 103 个字节：放在系统的临时目录（同 `shellhook/stay.rs` 的 `Runtime`）。`CARGO_TARGET_TMPDIR` 不一定短：
    // 照目标编（`--target x86_64-unknown-linux-musl`）的在 `target/<目标>/tmp`，GitHub 的机器上门铃的地址到了 115 个字节，
    // 绑不上（CI-1，2026-12-10）。
    let tmp = std::env::temp_dir().join(format!("lmb-{}", std::process::id()));
    drop(std::fs::remove_dir_all(&tmp));
    let uid = std::fs::metadata(&home.home).expect("在").uid();
    let own = tmp.join(format!("litemiyu-{uid}"));
    std::fs::DirBuilder::new()
        .mode(0o700)
        .recursive(true)
        .create(&own)
        .expect("建得了");
    // 崩溃留下的：绑了以后放掉，文件留着、没人听。
    let left = own.join("0123456789abcdef.sock");
    drop(UnixDatagram::bind(&left).expect("绑得上"));
    let listening = own.join("fedcba9876543210.sock");
    let _held = UnixDatagram::bind(&listening).expect("绑得上");
    let odd = own.join("不像门铃.sock");
    drop(UnixDatagram::bind(&odd).expect("绑得上"));
    assert!(left.exists());
    let options = crate::support::Options {
        more_env: vec![("TMPDIR".to_owned(), tmp.clone().into_os_string())],
        ..crate::support::Options::default()
    };
    let screen = crate::support::Session::spawn_at(
        (home.data.clone(), home.home.clone(), home.work.clone()),
        &["-s", &id],
        &options,
    );
    screen.wait_for("第一句的回答 🔔", "旧会话在窗口里打开了");
    crate::cli::until("崩溃留下的门铃删掉了", || !left.exists());
    assert!(listening.exists(), "有人听着的不动");
    assert!(odd.exists(), "名字不像门铃的不动");
    let mine = std::fs::read_dir(&own)
        .expect("列得出")
        .flatten()
        .filter(|e| e.file_name().to_string_lossy().ends_with(".sock"))
        .count();
    assert_eq!(mine, 3, "这个窗口自己的门铃、有人听的、名字不像的");
    drop(screen);
    drop(std::fs::remove_dir_all(&tmp));
}
