//! 开头里照 Miyu 引导补齐的两处（配置 七）：
//! - 「更多供应商…」是引导自己的浮窗（Miyu `oobe/model/more.rs`）：按键模式是方向键时开窗就在搜索那一格，打字直接筛，回车进那一家
//!   的表单。
//! - 表单的格子字长了折成几行（Miyu `ui/oobe/content.rs` 的 `boxed_field`）：长地址的开头和结尾都看得见。
//!
//! 数据在临时目录，供应商的地址是连不上的本机端口，没有真 key。

use crate::support::{Options, Session};

const UP: &[u8] = b"\x1b[A";
const DOWN: &[u8] = b"\x1b[B";
const ESC: &[u8] = b"\x1b";

/// 光标（`❯`）停着的那一行。
fn pointed(session: &Session) -> Option<String> {
    session
        .screen()
        .lines()
        .find(|l| l.contains('❯'))
        .map(str::to_string)
}

/// 往下挪，直到 `❯` 停在写着 `name` 的那一行：每按一下等光标那一行换了再看。
fn down_to(session: &Session, name: &str) {
    for _ in 0..40 {
        let now = pointed(session);
        if now.as_deref().is_some_and(|l| l.contains(name)) {
            return;
        }
        session.press(DOWN);
        session.wait_until("光标往下挪了一行", |s| pointed(s) != now);
    }
    panic!("挪不到 {name}：\n{}", session.screen());
}

#[test]
fn with_arrow_keys_more_providers_filters_as_you_type_and_a_long_address_wraps() {
    let options = Options {
        catalog: true,
        ..Options::default()
    };
    let session = Session::launch_with(None, &[], &[], &options);
    session.wait_for("你喜欢的操作方式", "开头第一屏：操作方式");
    // 出厂停在 Vim：往上一行是方向键。
    session.press(UP);
    session.press_enter();
    session.wait_for("你看到的是图标", "图标");
    session.press_enter();
    session.wait_for("选择模型供应商", "接模型那一步");
    down_to(&session, "更多供应商…");
    session.press_enter();
    session.wait_for("输入以搜索 · ↑↓ 选择", "方向键模式：开窗就在搜");
    session.type_text("deepseek");
    session.wait_until("打的字直接筛，光标停在 DeepSeek", |s| {
        let screen = s.screen();
        screen.contains("/ deepseek")
            && screen
                .lines()
                .any(|l| l.contains('❯') && l.contains("DeepSeek"))
    });
    session.press_enter();
    session.wait_for("测试连接 →", "进了 DeepSeek 那一家的表单");
    assert!(
        !session.screen().contains("输入以搜索 · ↑↓"),
        "浮窗关了：\n{}",
        session.screen()
    );
    // 换成自定义的，填一个长地址：写好以后开头、结尾都在屏上（折成了几行）。
    session.press(ESC);
    session.wait_for("更多供应商…", "回到选一家");
    down_to(&session, "自定义…");
    session.press_enter();
    session.wait_for("支持兼容接口", "自定义的表单");
    // ID、显示名称、地址：往下两格。
    session.press(DOWN);
    session.press(DOWN);
    session.press_enter();
    let long = format!("http://127.0.0.1:9/{}/TAIL", "segment-".repeat(12));
    session.paste(&long);
    session.press_enter();
    session.wait_until("长地址折成几行，开头结尾都看得见", |s| {
        let screen = s.screen();
        screen.contains("127.0.0.1:9/segment") && screen.contains("/TAIL")
    });
}
