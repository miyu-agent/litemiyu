//! 订一个开着的会话「空了告诉我」的成功路径（CT-9d 补测）：一个窗口里她经命令 `send_message --notify_when_idle` 订另一个窗口
//! 开着、闲着的会话，订的时候不回；那边再说一轮、空下来以后，这一边收到通知（带着那边最后说的那一句），被叫醒回一句。

use std::path::Path;
use std::sync::OnceLock;
use std::time::{Duration, Instant};

use crate::replies::{runs, says};
use crate::support::{Session, served_by};

/// 另一个窗口的会话编号。
static OTHER: OnceLock<String> = OnceLock::new();

/// 等一样东西最多多久（同 `support.rs`）。
const WAIT: Duration = Duration::from_secs(30);

/// 照请求现回。空了的通知（`<session-idle … reason="idle">`）带着那边最后说的那一句的，回「那边空了，收到😀」；先认它，因为
/// 被叫醒的那一次请求里也有前面订的那一句。
fn answer(body: &str) -> String {
    let tool = body.contains(r#""role":"tool""#);
    if body.contains("session-idle") {
        return match body.contains(r#"reason=\"idle\""#) && body.contains("那边说完了，结尾😀")
        {
            true => says(&["那边空了，收到😀"]),
            false => says(&["通知里没有那边的话。"]),
        };
    }
    if body.contains("那个窗口空了告诉我") {
        return if tool {
            says(&["订好了。"])
        } else {
            let to = OTHER.get().expect("先记下另一个窗口的会话");
            runs(
                "send_message",
                &format!(r#"{{"to":"{to}","notify_when_idle":true}}"#),
            )
        };
    }
    if body.contains("再说一句") {
        return says(&["那边说完了，结尾😀"]);
    }
    says(&["在。"])
}

/// 数据目录里唯一的那个会话的编号。
fn only_session(session: &Session) -> String {
    let dir = crate::support::paths::Paths::under(session.data()).sessions();
    let mut names: Vec<String> = std::fs::read_dir(dir)
        .expect("会话目录在")
        .map(|entry| {
            entry
                .expect("读得了")
                .file_name()
                .to_string_lossy()
                .into_owned()
        })
        .collect();
    assert_eq!(names.len(), 1, "只有一个会话：{names:?}");
    names.remove(0)
}

/// 会话 `session` 的收件目录里还有没读的信（`.json`）：有收件目录、里面一封都没有了的是送到了、读完了（同 `peers.rs`）。
fn inbox_read(data: &Path, session: &str) -> bool {
    let inbox = crate::support::paths::Paths::under(data)
        .sessions()
        .join(session)
        .join("inbox");
    std::fs::read_dir(inbox).is_ok_and(|entries| {
        !entries
            .flatten()
            .any(|entry| entry.file_name().to_string_lossy().ends_with(".json"))
    })
}

#[test]
fn waiting_on_an_open_session_wakes_her_when_it_goes_idle() {
    let base_url = served_by(answer);
    let other = Session::start(&base_url, &[]);
    other.wait_for("❯", "输入框");
    other.type_text("你好");
    other.press_enter();
    other.wait_for("在。", "另一个窗口的会话开好了");
    let to = OTHER.get_or_init(|| only_session(&other)).clone();
    let me = other.another(&[]);
    me.wait_for("❯", "输入框");
    me.type_text("那个窗口空了告诉我");
    me.press_enter();
    me.wait_for("订好了。", "这一轮答完");
    // 那边读完了登记的那封信（名单上有了这一边）才开下一轮：不然那一轮空下来的时候名单还是空的。
    let deadline = Instant::now() + WAIT;
    while !inbox_read(other.data(), &to) {
        assert!(Instant::now() < deadline, "{WAIT:?} 内对方没读完登记的信");
        std::thread::sleep(Duration::from_millis(20));
    }
    let screen = me.screen();
    assert!(
        !screen.contains("那边空了，收到😀") && !screen.contains("未打开，已停止等待"),
        "订的时候它闲着，不当场回：\n{screen}"
    );
    other.type_text("再说一句");
    other.press_enter();
    other.wait_for("那边说完了，结尾😀", "那边说完一轮");
    let screen = me.wait_for("那边空了，收到😀", "这一边收到通知、被叫醒回了一句");
    me.shot("peer-idle");
    assert!(
        screen.contains("会话 ") && screen.contains("回复"),
        "通知那一行写是哪个会话：\n{screen}"
    );
    assert!(!screen.contains("已停止等待"), "{screen}");
}
