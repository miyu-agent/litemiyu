//! 桌面的程序不认设置扩展方法（`_litemiyu/…`，约定「LiteMiyu 的 ACP 扩展方法：设置」第 1 版）：它们只在 Android 的程序里编
//! （2026-12-03 帮手十一）。握手里不声明，调了回「没有这个方法」。
//!
//! 原来这里和 `ext_add.rs`、`ext_net.rs`、`ext_settings.rs` 是那组方法的 24 条端到端测试（帮手五）：规则、参数、回答的形状、
//! 错误码挪进了 `lm2-ui` 的 `src/remote/tests/`（本机的单元测试，同名、同断言），经标准输入输出的那一层由手机应用那边换核心时
//! 在模拟器里的走查守着。

use serde_json::json;

use super::Editor;
use crate::cli::Home;

#[test]
fn the_desktop_program_neither_declares_nor_answers_the_settings_extension() {
    let home = Home::new(None);
    let mut editor = Editor::start(&home);
    let id = editor.request("initialize", json!({"protocolVersion": 1}));
    let hello = editor.answer(id);
    let capabilities = &hello["result"]["agentCapabilities"];
    assert_eq!(capabilities["loadSession"], true, "握手成了：{hello}");
    assert_eq!(
        capabilities["_meta"],
        json!({"litemiyu": {"picture": {"maxBytes": 5_242_880, "maxSide": 2000}, "history": 1}}),
        "只有主线的附图上限（PX-1）、分段重放（PG-1），不声明设置扩展、用量明细（`_meta.litemiyu.usage`，2026-12-03 帮手十九）：{hello}"
    );
    for method in [
        "_litemiyu/providers/list",
        "_litemiyu/settings/list",
        "_litemiyu/prompt/get",
        "_litemiyu/providers/catalog",
        // 预设、MCP 的几个也只在 Android 上（帮手一百一十四；2026-12-07 帮手一百二十收回）。
        "_litemiyu/presets/list",
        "_litemiyu/session/preset",
        "_litemiyu/mcp/list",
        "_litemiyu/mcp/set",
    ] {
        let id = editor.request(method, json!({}));
        let answer = editor.answer(id);
        assert_eq!(answer["error"]["code"], -32601, "{method}：{answer}");
    }
    editor.close();
}
