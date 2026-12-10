//! 对话里的设置页在一个短命的子进程里跑（CF-1，`crates/lm2-ui/src/embed.rs`）：开了有一个 `litemiyu config` 的子进程、关了它就没了；
//! 开着时一轮照常出完、模型的提问关上以后照常弹出来；换成了认不出交接的别的程序时对话照常用（起不来的退回在对话进程里开，
//! `settings_fallback.rs`）；带中文和表情的名字来回交接不走样。

use std::path::PathBuf;
use std::time::Duration;

use lm2_testkit::{Piece, Reply};

use crate::replies::{calls, says};
use crate::support::{Options, Session, served, served_replies};

const ESC: &[u8] = b"\x1b";

/// 开 `/config`，等到主菜单。
pub fn open(session: &Session) {
    session.type_text("/config");
    session.press_enter();
    session.wait_for("Enter 进入", "设置页的主菜单");
}

/// 主菜单按 `Esc`，等回到对话。
pub fn close(session: &Session) {
    session.press(ESC);
    session.wait_until("回到对话", |s| {
        let screen = s.screen();
        screen.contains("❯") && !screen.contains("Enter 进入")
    });
}

/// 程序起的设置页子进程（命令行末尾是 `config` 的子孙）。
pub fn children(session: &Session) -> Vec<(u32, String)> {
    let pid = session.pid().expect("有进程号");
    crate::support::process::descendants(pid)
        .into_iter()
        .filter(|(_, line)| line.ends_with(" config"))
        .collect()
}

/// 测试目录里写一个可执行的小脚本，交回路径。
pub fn script(name: &str, text: &str) -> PathBuf {
    use std::os::unix::fs::PermissionsExt;
    let path = PathBuf::from(env!("CARGO_TARGET_TMPDIR"))
        .join(format!("settings-child-{}-{name}", std::process::id()));
    std::fs::write(&path, text).expect("写得进");
    std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755)).expect("改得了权限");
    path
}

#[test]
fn the_settings_run_in_a_child_that_is_gone_after_closing() {
    let server = served(vec![says(&["你好"])]);
    let session = Session::start(&server.base_url, &[]);
    session.wait_for("❯", "输入框");
    assert!(children(&session).is_empty(), "开以前没有子进程");
    open(&session);
    assert_eq!(children(&session).len(), 1, "开着时有一个设置页的子进程");
    close(&session);
    session.wait_until("子进程退出了", |s| children(s).is_empty());
    session.type_text("在吗");
    session.press_enter();
    session.wait_for("你好", "关上以后照常说话");
}

#[test]
fn a_reply_keeps_streaming_while_the_settings_are_open() {
    let mut pieces = Vec::new();
    for i in 0..300 {
        let event = format!(
            "data: {{\"choices\":[{{\"index\":0,\"delta\":{{\"content\":\"段{i}。\"}},\"finish_reason\":null}}]}}\n\n"
        );
        pieces.push(Piece::Bytes(event.into_bytes()));
        pieces.push(Piece::Wait(Duration::from_millis(10)));
    }
    pieces.push(Piece::Bytes(
        b"data: {\"choices\":[{\"index\":0,\"delta\":{},\"finish_reason\":\"stop\"}]}\n\ndata: [DONE]\n\n".to_vec(),
    ));
    let server = served_replies(vec![Reply::stream(pieces)]);
    let session = Session::start(&server.base_url, &[]);
    session.wait_for("❯", "输入框");
    session.type_text("流一段");
    session.press_enter();
    session.wait_for("段1。", "开始出字");
    open(&session);
    std::thread::sleep(Duration::from_millis(1500));
    assert!(
        !session.screen().contains("段299。"),
        "开着时对话不画：\n{}",
        session.screen()
    );
    close(&session);
    session.wait_for("段299。", "关上以后这一轮出完、画出来");
    let screen = session.screen();
    assert!(screen.contains("段298。"), "没有丢段：\n{screen}");
}

#[test]
fn a_question_asked_while_the_settings_are_open_shows_after_closing() {
    let asked = r#"{"questions":[{"question":"用哪种颜色？","header":"颜色","options":[{"label":"紫色"},{"label":"绿色"}]}]}"#;
    let first = Reply::stream(vec![
        Piece::HoldHead(Duration::from_millis(1500)),
        Piece::Bytes(calls("ask_user", asked).into_bytes()),
    ]);
    let second = Reply::stream(vec![Piece::Bytes(says(&["好，用紫色。"]).into_bytes())]);
    let server = served_replies(vec![first, second]);
    let session = Session::start(&server.base_url, &[]);
    session.wait_for("❯", "输入框");
    session.type_text("挑个颜色");
    session.press_enter();
    open(&session);
    std::thread::sleep(Duration::from_millis(3000));
    assert!(
        !session.screen().contains("用哪种颜色？"),
        "设置页开着时不弹"
    );
    close(&session);
    session.wait_for("用哪种颜色？", "关上以后提问的抽屉照常出来");
    session.type_text("1");
    session.wait_for("好，用紫色。", "答了以后模型接着说");
}

#[test]
fn a_settings_program_of_another_version_is_taken_back_and_redrawn() {
    // 认不出交接的程序（别的版本）照单独运行那样自己离开备用屏、关鼠标，退出码不是约定的那几个：对话进程重进全屏、整帧重画。
    let other = script(
        "other",
        "#!/bin/sh\nprintf '\\033[?1049l\\033[?1000l别的版本的设置页\\n'\nsleep 0.3\nexit 0\n",
    );
    let server = served(vec![says(&["还在"])]);
    let options = Options {
        more_env: vec![(
            "LITEMIYU_TEST_SETTINGS_PROGRAM".into(),
            other.clone().into_os_string(),
        )],
        ..Options::default()
    };
    let session = Session::start_with(&server.base_url, &[], &options);
    session.wait_for("❯", "输入框");
    let mark = session.raw().len();
    session.type_text("/config");
    session.press_enter();
    session.wait_for("配置界面意外退出", "没照约定退出的说一句");
    let after = session.raw()[mark..].to_vec();
    let alt = crate::support::contains(&after, b"\x1b[?1049h");
    assert!(alt, "回来以后重进了备用屏");
    assert!(
        !session.screen().contains("别的版本的设置页"),
        "整帧重画盖掉了：\n{}",
        session.screen()
    );
    session.type_text("在吗");
    session.press_enter();
    session.wait_for("还在", "对话照常");
    drop(std::fs::remove_file(other));
}

#[test]
fn a_preset_with_chinese_and_emoji_comes_back_to_the_preset_box() {
    let server = served(Vec::new());
    let config = format!(
        "[providers.fake]\ndriver = \"openai-chat\"\nbase_url = \"{}\"\nkey = {{ env = \"LITEMIYU_TEST_KEY\" }}\n\n\
         [providers.fake.models.\"m1\"]\n\n[models]\nchat = \"fake/m1\"\n\n\
         [presets.\"写代码😀\"]\nunlisted = \"off\"\n\n[presets.\"写代码😀\".features]\nread = true\n",
        server.base_url
    );
    let session = Session::launch(Some(&config), &[], &[]);
    session.wait_for("❯", "输入框");
    session.type_text("/preset");
    session.press_enter();
    session.wait_for("写代码😀", "框里列着它");
    // 光标挪到它上面（自带的两个在前），按空格看详细：设置页「预设」那一页的只读窗，在子进程里。
    for _ in 0..6 {
        if session
            .screen()
            .lines()
            .any(|line| line.contains("┃") && line.contains("写代码😀"))
        {
            break;
        }
        session.press(b"\x1b[B");
        std::thread::sleep(Duration::from_millis(100));
    }
    session.type_text(" ");
    session.wait_until("开了设置页", |s| !children(s).is_empty());
    session.wait_for("写代码😀", "预设的窗里写着名字");
    session.press(ESC);
    session.wait_until("回到 /preset 的框", |s| {
        children(s).is_empty() && s.screen().contains("写代码😀")
    });
}
