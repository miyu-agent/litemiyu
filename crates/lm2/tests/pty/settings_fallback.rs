//! 起不了子进程的环境里设置页照样打得开（CF-1）：起设置页子进程这一下本身失败（这里把要起的程序指到一个没有执行权限的文件，
//! `LITEMIYU_TEST_SETTINGS_PROGRAM`）时，对话进程退回在自己里面开，同改前的同进程设置页。三个入口各一条：开得了、改一项、
//! 存得上、回来生效；退回的原因记在状态目录的 `settings-fallback.log` 里，不弹提示。

use std::path::PathBuf;
use std::time::Duration;

use crate::replies::says;
use crate::settings_child::children;
use crate::support::{Options, Session, served};

const DOWN: &[u8] = b"\x1b[B";
const ESC: &[u8] = b"\x1b";

/// 一个没有执行权限的文件：起它的那一下 `spawn` 失败（`EACCES`）。
fn unrunnable() -> PathBuf {
    use std::os::unix::fs::PermissionsExt;
    let path = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join(format!(
        "settings-fallback-{}-not-runnable",
        std::process::id()
    ));
    std::fs::write(&path, "#!/bin/sh\nexit 0\n").expect("写得进");
    std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o644)).expect("改得了权限");
    path
}

fn options() -> Options {
    Options {
        more_env: vec![(
            "LITEMIYU_TEST_SETTINGS_PROGRAM".into(),
            unrunnable().into_os_string(),
        )],
        ..Options::default()
    }
}

/// 状态目录里记了一行退回的原因，讲的是哪一页。
fn noted(session: &Session, page: &str) {
    let log = crate::support::paths::Paths::under(session.data())
        .state
        .join("settings-fallback.log");
    session.wait_until("记了退回的原因", |_| {
        std::fs::read_to_string(&log).is_ok_and(|text| text.contains(&format!("({page})")))
    });
}

#[test]
fn config_opens_in_process_when_no_child_can_start_and_a_save_applies() {
    let first = served(vec![says(&["from A"])]);
    let second = served(vec![says(&["from B"])]);
    let session = Session::start_with(&first.base_url, &[], &options());
    session.wait_for("❯", "输入框");
    // 地址在配置文件里换成另一个：存一次以后（引擎换上新配置）下一句才发到新地址（同 `reconfigure.rs`）。
    let path = crate::support::paths::Paths::under(session.data()).config_file();
    let text = std::fs::read_to_string(&path).expect("读得出");
    std::fs::write(&path, text.replace(&first.base_url, &second.base_url)).expect("写得进");
    session.type_text("/config");
    session.press_enter();
    session.wait_for("Enter 进入", "设置页照样开了");
    assert!(
        children(&session).is_empty(),
        "没有子进程：在对话进程里开的"
    );
    assert!(!session.screen().contains("无法打开配置界面"), "不弹提示");
    session.press_enter();
    session.wait_for("◉ 通用", "通用页");
    let mut found = false;
    for _ in 0..40 {
        if session
            .screen()
            .lines()
            .any(|line| line.contains("┃ 自动折叠时间线"))
        {
            found = true;
            break;
        }
        session.press(DOWN);
        std::thread::sleep(Duration::from_millis(100));
    }
    assert!(found, "光标到了「自动折叠时间线」：\n{}", session.screen());
    let before = session.screen();
    session.press_enter();
    session.wait_until("切过去了", |s| s.screen() != before);
    session.press(ESC);
    session.wait_for("Enter 进入", "回到主菜单");
    session.press(ESC);
    session.wait_until("回到对话", |s| {
        let screen = s.screen();
        screen.contains("❯") && !screen.contains("Enter 进入")
    });
    session.type_text("again");
    session.press_enter();
    session.wait_for("from B", "存了以后下一句发到新地址");
    assert!(first.received().is_empty(), "原来的地址一句都没收到");
    noted(&session, "menu");
}

#[test]
fn a_preset_is_made_in_process_when_no_child_can_start_and_the_box_comes_back() {
    let server = served(vec![says(&["在。"])]);
    let session = Session::start_with(&server.base_url, &[], &options());
    session.wait_for("❯", "输入框");
    session.type_text("/preset");
    session.press_enter();
    session.wait_for("自带 · 默认 · 当前会话", "列表到了");
    session.type_text("a");
    session.wait_for("新建预设：名称", "填名字的窗（在对话进程里开的）");
    assert!(children(&session).is_empty(), "没有子进程");
    session.type_text("回退😀");
    session.press_enter();
    session.wait_for("已新建「回退😀」", "建好了");
    let path = crate::support::paths::Paths::under(session.data()).config_file();
    session.wait_until("写进了配置", |_| {
        std::fs::read_to_string(&path).is_ok_and(|text| text.contains("回退😀"))
    });
    session.press(ESC);
    session.wait_for("❯ 回退😀", "回到 /preset 的框，停在刚建的那一个上");
    session.type_text("s");
    session.wait_for("已切换：回退😀", "切过去了，回来生效");
    noted(&session, "preset-new");
}

#[test]
fn the_first_run_works_in_process_when_no_child_can_start() {
    let session = crate::settings::first_run(&options());
    noted(&session, "opening");
}
