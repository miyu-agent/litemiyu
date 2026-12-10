//! `litemiyu ask` 没有人的时候：模型的提问照「没人能答」跳过、写了 `--yes` 照「没答」交回；以前叫高危的命令照常交给 shell。
//!
//! 高危命令 2026-11-28 起直接拒、不问人，2026-12-07 项目主人定整个拿掉（HZ-3）：拿掉以前还拦着的五种（删根目录、删家目录、
//! 删系统目录、删 LiteMiyu 的数据、删远端的仓库）各跑一次，看它们照常交给 shell。命令一律交给排在 `PATH` 最前面的假 `rm`、
//! 假 `gh`（只记下自己被怎么调的），每一条前面先核对 shell 找到的就是假的那一个，找到的不是就什么都不跑：真的什么都删不到、
//! 碰不到远端。工作目录在 `Home` 那一套里（上面放了挡 git 往上找的 `.git` 文件）。以前专测拦截的四条（拒了、`--yes` 也拒、
//! 以前问人的现在照跑、灭顶的写了 `--yes` 也拒）跟着删了。

use std::io::Read;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};

use portable_pty::{CommandBuilder, PtySize, native_pty_system};

use crate::cli::{Home, Input, serve, stream, wait_child_in_pty};
use crate::replies::{calls, says};

/// 在 `dir` 里放假的 `rm`、`gh`、`git`：每次被调在 `log` 里记一行「名字 参数…」，别的什么都不做。
fn fakes(dir: &Path, log: &Path) {
    std::fs::create_dir_all(dir).expect("建得了目录");
    for name in ["rm", "gh", "git"] {
        let path = dir.join(name);
        let script = format!(
            "#!/bin/sh\nprintf '%s\\n' \"{name} $*\" >> '{}'\n",
            log.display()
        );
        std::fs::write(&path, script).expect("写得进");
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755)).expect("改得了");
    }
}

/// `command` 前面接上核对：shell 照 `PATH` 找到的 `name` 是 `dir` 里的假的才跑。
fn only_fake(dir: &Path, name: &str, command: &str) -> String {
    format!(
        "[ \"$(command -v {name})\" = '{}' ] && {command}",
        dir.join(name).display()
    )
}

#[test]
fn the_five_kinds_that_used_to_be_refused_now_go_to_the_shell() {
    let home = Home::new(None);
    let root: PathBuf = home.home.parent().expect("家目录有上一级").to_path_buf();
    let bin = root.join("fakebin");
    let log = root.join("calls.log");
    fakes(&bin, &log);
    let data = home.data.display().to_string();
    // 五种各一条，写法同拿掉以前拦着的（`hazard/tests.rs` 里拒的那几种），带中文和表情。
    let commands = [
        only_fake(&bin, "rm", "rm -rf /"),
        only_fake(&bin, "rm", "rm -rf ~"),
        only_fake(&bin, "rm", "rm -rf /usr"),
        only_fake(&bin, "rm", &format!("rm -rf '{data}'")),
        only_fake(&bin, "gh", "gh repo delete nobody-lm2-test/仓库😀 --yes"),
    ];
    let mut replies = Vec::new();
    for command in &commands {
        let args = serde_json::json!({"command": command, "description": "清理 😀"}).to_string();
        replies.push(stream(calls("shell", &args)));
    }
    replies.push(stream(says(&["好了"])));
    replies.push(stream(says(&["标题"])));
    let server = serve(replies);
    home.write_config(&crate::cli::config(&server.base_url));
    let mut command = home.command(&["ask", "清理"]);
    command.env("PATH", format!("{}:/usr/bin:/bin", bin.display()));
    let out = crate::cli::run(&mut command, Input::Null);
    assert_eq!(out.code, Some(0), "{out:?}");
    assert_eq!(out.stdout, "好了\n");
    let called = std::fs::read_to_string(&log).unwrap_or_default();
    let want = format!(
        "rm -rf /\nrm -rf {}\nrm -rf /usr\nrm -rf {data}\ngh repo delete nobody-lm2-test/仓库😀 --yes\n",
        home.home.display()
    );
    assert_eq!(called, want, "五条都交给了 shell，shell 调的是假的那几个");
    let talks = server.talks();
    assert!(talks.len() >= 6, "五步、说完：{}", talks.len());
    for talk in &talks[1..6] {
        assert!(!talk.contains("Not run"), "没有拒的那一句：{talk}");
    }
    assert!(home.data.exists() && home.home.exists(), "假的什么都没删");
}

/// `--yes` 留下的那一半（RM-1 去掉了放行确认的那一半）：模型的提问照「没答」交回（不写的照「没人能答」跳过，见下一条）。
#[test]
fn yes_hands_the_models_questions_back_unanswered() {
    let asked = r#"{"questions":[{"question":"叫什么名字？😀"},{"question":"几点？"}]}"#;
    let server = serve(vec![
        stream(calls("ask_user", asked)),
        stream(says(&["好。"])),
        stream(says(&["标题"])),
    ]);
    let home = Home::new(Some(&server.base_url));
    let out = home.run(&["ask", "--yes", "问我"], Input::Null);
    assert_eq!(out.code, Some(0), "{out:?}");
    assert_eq!(out.stdout, "好。\n");
    let talks = server.talks();
    assert!(
        talks[1].matches("(no answer)").count() == 2
            && talks[1].contains("Go on with these answers in mind.")
            && !talks[1].contains("No one can answer questions here."),
        "两道都照没答交回：{}",
        talks[1]
    );
}

#[test]
fn a_terminal_on_stdin_is_not_asked_either() {
    let asked = r#"{"questions":[{"question":"叫什么名字？😀"}]}"#;
    let server = serve(vec![
        stream(calls("ask_user", asked)),
        stream(says(&["好。"])),
        stream(says(&["标题"])),
    ]);
    let home = Home::new(Some(&server.base_url));
    let pty = native_pty_system()
        .openpty(PtySize {
            rows: 40,
            cols: 120,
            pixel_width: 0,
            pixel_height: 0,
        })
        .expect("开得了伪终端");
    let mut command = CommandBuilder::new(env!("CARGO_BIN_EXE_litemiyu"));
    command.args(["ask", "问我"]);
    command.env_clear();
    command.cwd(&home.work);
    for (key, value) in [
        // `SHELL`、`HOME` 钉住：不给的话 portable-pty 调 `getpwuid` 去查（见 `support.rs`）。
        ("SHELL", "/bin/sh"),
        ("PATH", "/usr/bin:/bin"),
        ("LANG", "zh_CN.UTF-8"),
        ("TERM", "xterm-256color"),
        ("LITEMIYU_TEST_KEY", "sk-test"),
    ] {
        command.env(key, value);
    }
    command.env("LITEMIYU_HOME", &home.data);
    command.env("HOME", &home.home);
    let child = pty.slave.spawn_command(command).expect("起得来");
    drop(pty.slave);
    let mut reader = pty.master.try_clone_reader().expect("读得了");
    let screen = std::thread::spawn(move || {
        let mut all = Vec::new();
        drop(reader.read_to_end(&mut all));
        String::from_utf8_lossy(&all).into_owned()
    });
    let code = wait_child_in_pty(child);
    drop(pty.master);
    let shown = screen.join().expect("读完了");
    assert_eq!(code, Some(0), "不等人答：{shown}");
    assert!(!shown.contains("\x1b[?1049h"), "没进全屏：{shown:?}");
    let talks = server.talks();
    assert!(
        talks[1].contains("No one can answer questions here."),
        "提问照没人能答跳过：{}",
        talks[1]
    );
}
