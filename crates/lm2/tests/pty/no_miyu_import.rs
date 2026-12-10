//! MV-2（2026-12-08 项目主人定去掉「从 Miyu 导入」）：家目录里有 Miyu 的配置时，全屏界面什么都不导：第一次运行起来不写配置、
//! 不写密钥、不发请求；配置界面加一家的目录窗里没有「从 Miyu 导入…」那一行。Miyu 的数据根是造出来的（`Options::miyu`）。

use std::time::Duration;

use crate::support::{Options, Session, served};

const DOWN: &[u8] = b"\x1b[B";

/// 家目录里造一个假的 Miyu：一家 `relay` 指向 `base_url`，主对话的模型是它的 `m1`，密钥是一眼看得出是假的。
fn with_miyu(base_url: &str) -> Options {
    let config = format!(
        "[providers.relay]\nname = \"中转🐚\"\ndriver = \"openai-chat\"\nbase_url = \"{base_url}\"\nkey = {{ secret = \"relay\" }}\n\n\
         [models]\nchat = \"relay/m1\"\n"
    );
    Options {
        miyu: Some((config, "relay = \"sk-FAKE-no-import\"\n".to_string())),
        ..Options::default()
    }
}

#[test]
fn a_first_run_with_miyu_around_imports_nothing() {
    let server = served(Vec::new());
    let session = Session::launch_with(None, &[], &[], &with_miyu(&server.base_url));
    session.wait_for("○", "开头的进度那一行");
    // 以前一起来就在后台导、导完列模型；等一会儿，确认什么都没写、没发。
    std::thread::sleep(Duration::from_millis(2000));
    let paths = crate::support::paths::Paths::under(session.data());
    assert!(!paths.config_file().exists(), "没写配置");
    assert!(!paths.secrets_file().exists(), "没写密钥");
    assert!(server.requests().is_empty(), "没有列模型、没有发请求");
    for frame in session.frames_since(0) {
        assert!(!frame.contains("Miyu"), "屏幕上没有 Miyu：\n{frame}");
    }
}

#[test]
fn adding_a_provider_offers_no_import_from_miyu() {
    let server = served(Vec::new());
    let session = Session::start_with(&server.base_url, &[], &with_miyu(&server.base_url));
    session.wait_for("❯", "输入框");
    session.type_text("/config");
    session.press_enter();
    session.wait_for("Enter 进入", "主菜单");
    session.press(DOWN);
    session.press(DOWN);
    session.press_enter();
    session.wait_for("a 添加供应商", "供应商和模型");
    session.type_text("a");
    let screen = session.wait_for("自定义…", "加一家的目录窗");
    assert!(!screen.contains("Miyu"), "目录窗没有导入那一行：\n{screen}");
    for _ in 0..60 {
        session.press(DOWN);
    }
    session.press_enter();
    session.wait_for("小写字母开头，字母、数字、-、_", "最后一行是「自定义…」");
}
