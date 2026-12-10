//! MV-2（2026-12-08 项目主人定去掉「从 Miyu 导入」）：LiteMiyu 一家供应商都没配、电脑上有 Miyu 的配置时，`litemiyu acp` 也照
//! 没配供应商办：`session/new` 回「没有可用的模型」，不读 Miyu 的文件、不写 LiteMiyu 的配置和密钥、不发请求。

use serde_json::json;

use super::Editor;
use crate::cli::{Home, miyu_in, serve};

#[test]
fn with_nothing_configured_miyus_providers_are_not_imported() {
    let server = serve(vec![]);
    let home = Home::new(None);
    miyu_in(&home, &server.base_url);
    let mut editor = Editor::start(&home);
    let id = editor.request("initialize", json!({"protocolVersion": 1}));
    editor.answer(id);
    let id = editor.request(
        "session/new",
        json!({"cwd": home.work.display().to_string(), "mcpServers": []}),
    );
    let bad = editor.answer(id);
    let message = bad["error"]["message"].as_str().unwrap_or_default();
    assert!(message.contains("没有可用的模型"), "{bad}");
    assert!(home.sessions().is_empty(), "没有开出会话");
    assert!(server.requests().is_empty(), "没有发请求");
    assert!(!home.data.join("config/config.toml").exists(), "没写配置");
    assert!(!home.data.join("config/secrets.toml").exists(), "没写密钥");
    assert_eq!(editor.close(), Some(0));
}
