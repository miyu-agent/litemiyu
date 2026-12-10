//! 配置界面存了以后，开着的会话下一句照新配置（帮手四十五，2026-11-27）。同旧程序：存下时引擎换上新的一份配置
//! （`setup::Ready::reconfigure`），每个回合开始照它解析在用的模型（地址、key、模型的参数）；别的进程改了配置文件不算（旧程序不看
//! 文件）。期望照发行版 2026.11.2 的请求写（帮手四十五的对照脚本 `h45_scenes.py` 的 `r_*`）。

use crate::replies::says;
use crate::support::{Session, served};

const DOWN: &[u8] = b"\x1b[B";
const ESC: &[u8] = b"\x1b";

/// 配置文件里的 `old` 换成 `new`。
fn edit(session: &Session, old: &str, new: &str) {
    let path = crate::support::paths::Paths::under(session.data()).config_file();
    let text = std::fs::read_to_string(&path).expect("读得出");
    assert!(text.contains(old), "{text}");
    std::fs::write(&path, text.replace(old, new)).expect("写得进");
}

/// 开 `/config`，在通用页切一下「自动折叠时间线」，退回对话：存了一次。
fn save_something(session: &Session) {
    session.type_text("/config");
    session.press_enter();
    session.wait_for("Enter 进入", "主菜单");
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
        std::thread::sleep(std::time::Duration::from_millis(100));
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
}

#[test]
fn a_new_address_saved_in_the_settings_is_used_by_the_next_sentence() {
    let first = served(vec![says(&["from A"]), says(&["from A again"])]);
    let second = served(vec![says(&["from B"])]);
    let session = Session::start(&first.base_url, &[]);
    session.wait_for("❯", "输入框");
    session.type_text("hello");
    session.press_enter();
    session.wait_for("from A", "头一句发到原来的地址");
    edit(&session, &first.base_url, &second.base_url);
    save_something(&session);
    session.type_text("again");
    session.press_enter();
    session.wait_for("from B", "存了以后下一句发到新地址");
    assert_eq!(first.received().len(), 1, "原来的地址只收到头一句");
}

#[test]
fn a_config_file_changed_elsewhere_is_not_picked_up_without_saving_here() {
    // 同旧程序：别的窗口、别的程序改了配置文件，这个窗口里开着的会话照旧（不定时去看文件）。
    let first = served(vec![says(&["from A"]), says(&["from A again"])]);
    let second = served(vec![says(&["from B"])]);
    let session = Session::start(&first.base_url, &[]);
    session.wait_for("❯", "输入框");
    session.type_text("hello");
    session.press_enter();
    session.wait_for("from A", "头一句");
    edit(&session, &first.base_url, &second.base_url);
    session.type_text("again");
    session.press_enter();
    session.wait_for("from A again", "还是原来的地址");
    assert!(second.received().is_empty());
}

#[test]
fn a_key_that_can_no_longer_be_read_after_saving_ends_the_next_turn() {
    let first = served(vec![says(&["from A"]), says(&["不该到这里"])]);
    let session = Session::start(&first.base_url, &[]);
    session.wait_for("❯", "输入框");
    session.type_text("hello");
    session.press_enter();
    session.wait_for("from A", "头一句");
    edit(&session, "LITEMIYU_TEST_KEY", "LM2_UNSET_KEY");
    save_something(&session);
    session.type_text("again");
    session.press_enter();
    session.wait_for("出错：没有可用的模型", "存了以后 key 取不到，这一轮不发");
    assert_eq!(first.received().len(), 1, "第二句没有发出去");
}
