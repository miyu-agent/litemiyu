//! 握手（`initialize`：记下编辑器声明的能力、回答），和编辑器交来的会话编号像不像编号（从 `mod.rs` 挪出来）。

use std::sync::atomic::{AtomicBool, Ordering};

use lm2_ui::json::Value;

use super::rpc::obj;
use super::session::Ctx;

/// 这一版照的规范版本。编辑器报得更高的也回它（握手的规矩：不支持对方的版本就回自己支持的最高版本）。
const VERSION: u64 = 1;

/// 握手：记下编辑器声明了的通知、压缩（从 `mod.rs` 挪过来，2026-12-03 帮手五给设置扩展腾行数），交回回答。
pub fn shake(ctx: &Ctx, params: &Value) -> Value {
    let client = &params["clientCapabilities"];
    let has = |flag: &AtomicBool, value: &Value| {
        flag.store(!value.is_null(), Ordering::SeqCst);
    };
    has(&ctx.notices, &client["session"]["notices"]);
    has(&ctx.compaction, &client["session"]["compaction"]);
    hello()
}

/// 握手的回答：照的版本、有的能力（没写的一律是没有）、自己的名字。MCP 服务接标准输入输出的（规范里必须支持）、HTTP 的，
/// 不接 SSE 的（同旧程序）。能力里另带 `_meta.litemiyu.picture`：附图的大小（字节）、最长边（像素）上限；`history`：分段重放的
/// 约定的版本（`pages.rs`）。Android 的程序另在 `_meta.litemiyu` 里声明设置扩展（[`settings_declared`]）。
pub fn hello() -> Value {
    let sessions = obj([
        ("list", obj([])),
        ("resume", obj([])),
        ("close", obj([])),
        ("delete", obj([])),
    ]);
    let prompts = obj([
        ("image", true.into()),
        ("audio", false.into()),
        ("embeddedContext", true.into()),
    ]);
    let mcp = obj([("http", true.into()), ("sse", false.into())]);
    // 人附的图的两个上限（PX-1，2026-12-08）：编辑器、手机应用照它先把图裁好、压好，超了的核心整句不发（`attachment_too_big`）。
    // 数和核心拦图用的是同一处（`lm2_core::picture`）。
    let picture = obj([
        ("maxBytes", lm2_core::picture::MAX_BYTES.into()),
        ("maxSide", u64::from(lm2_core::picture::MAX_SIDE).into()),
    ]);
    // 分段重放（PG-1，2026-12-09）：`session/load` 认 `_meta.litemiyu.replay`，另有 `_litemiyu/session/history`、
    // `_litemiyu/session/spoken`（`pages.rs`）。数是约定的版本。
    let meta = obj([(
        "litemiyu",
        obj([("picture", picture), ("history", 1u64.into())]),
    )]);
    let capabilities = obj([
        ("loadSession", true.into()),
        ("sessionCapabilities", sessions),
        ("promptCapabilities", prompts),
        ("mcpCapabilities", mcp),
        ("_meta", meta),
    ]);
    #[cfg(target_os = "android")]
    let mut capabilities = settings_declared(capabilities);
    #[cfg(target_os = "android")]
    super::usage::declared(&mut capabilities);
    #[cfg(target_os = "android")]
    super::undo::declared(&mut capabilities);
    #[cfg(target_os = "android")]
    super::rename::declared(&mut capabilities);
    #[cfg(target_os = "android")]
    super::live::declared(&mut capabilities);
    #[cfg(target_os = "android")]
    super::session::woken::declared(&mut capabilities);
    #[cfg(target_os = "android")]
    super::session::jobs::declared(&mut capabilities);
    #[cfg(target_os = "android")]
    super::session::looping::declared(&mut capabilities);
    #[cfg(target_os = "android")]
    super::session::peers::declared(&mut capabilities);
    #[cfg(target_os = "android")]
    super::children::agents::declared(&mut capabilities);
    // 预设、MCP（`general.rs`，2026-12-07 帮手一百一十四；帮手一百二十收回只给 Android）。
    #[cfg(target_os = "android")]
    let capabilities = lm2_ui::acp_ext::declared(capabilities);
    obj([
        ("protocolVersion", VERSION.into()),
        ("agentCapabilities", capabilities),
        (
            "agentInfo",
            obj([
                ("name", "litemiyu".into()),
                ("title", "LiteMiyu".into()),
                ("version", lm2_core::prompt::VERSION.into()),
            ]),
        ),
        ("authMethods", Value::Array(Vec::new())),
    ])
}

/// 设置扩展（`ext.rs`，约定第 1 版，只在 Android 上编）：`agentCapabilities._meta.litemiyu.settings = 1`，应用看到它才用
/// `_litemiyu/…` 那几个方法。本机的单元测试也编（守着主线的 `picture` 不被盖掉）。
#[cfg(any(target_os = "android", test))]
fn settings_declared(mut capabilities: Value) -> Value {
    // `models`：模型这一层（`_litemiyu/models/add`、`update`、`remove`，列表里模型的那五项；2026-12-04 帮手四十二）。第 2 版：
    // 报得出列表的那一家也列手动加的（帮手四十四，约定第六节；2026-12-05 起照主线 MM-1：标了 `added = true` 的）。`replayTimes`：重放的步骤带时刻（第七节）。
    // `notices`：`/compact`、`/clear` 的结果和压缩的进度带标记（第八节）。`replayMarks`：重放时回报照现场叫醒的那一行、压缩和
    // 清空照现场的那几条（帮手五十四，第十二、十三节）。`preset`：开会话、载入会话的回答带用的
    // 是哪个预设（第十四节）。
    let settings = obj([(
        "litemiyu",
        obj([
            ("settings", 1u64.into()),
            ("models", 2u64.into()),
            ("replayTimes", 1u64.into()),
            ("notices", 1u64.into()),
            // `linux`：命令进 Linux 环境里跑（帮手六十五，第十六节）。
            ("linux", 1u64.into()),
            ("replayMarks", 1u64.into()),
            ("preset", 1u64.into()),
            // `skills`：技能的列表和开关（`_litemiyu/skills/list`、`set`，帮手七十二，第二十一节）。
            ("skills", 1u64.into()),
            // `ignored`：`settings/list` 带被忽略的配置项（帮手一百一十四）。
            ("ignored", 1u64.into()),
            // `cleared`：删一家供应商、一个模型时指着它的默认模型、模型分级一并清掉，回答带 `cleared`（DP-1，帮手一百七十五）。
            ("cleared", 1u64.into()),
            // `tools`：随程序装的工具的列表和开关（`_litemiyu/tools/list`、`set`，AD-107），那一级是应用经
            // `LITEMIYU_BUNDLED_TOOLS` 指的目录。
            ("tools", 1u64.into()),
        ]),
    )]);
    joined(&mut capabilities, settings);
    capabilities
}

/// 像不像会话编号（UUID 的写法：8-4-4-4-12 个十六进制字）。
pub fn looks_like_id(id: &str) -> bool {
    let parts: Vec<&str> = id.split('-').collect();
    parts.iter().map(|p| p.len()).eq([8, 4, 4, 4, 12])
        && parts
            .iter()
            .all(|p| p.bytes().all(|b| b.is_ascii_hexdigit()))
}

/// 把 `settings` 里 `litemiyu` 下的各项接进能力里已有的 `_meta.litemiyu`（主线握手里的 `picture` 照留，2026-12-08 帮手一百三十二）；
/// 没有的照这里新起一个。
#[cfg(any(target_os = "android", test))]
fn joined(capabilities: &mut Value, settings: Value) {
    if capabilities["_meta"]["litemiyu"].is_null() {
        super::rpc::put(capabilities, "_meta", obj([("litemiyu", obj([]))]));
    }
    let Value::Object(mut settings) = settings else {
        return;
    };
    let Some(Value::Object(added)) = settings.remove("litemiyu") else {
        return;
    };
    if let Some(mine) = capabilities["_meta"]["litemiyu"].as_object_mut() {
        mine.extend(added);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 主线握手里的附图上限（PX-1）。
    fn picture() -> Value {
        obj([
            ("maxBytes", 5_242_880u64.into()),
            ("maxSide", 2000u64.into()),
        ])
    }

    #[test]
    fn the_settings_extension_joins_the_picture_limits_instead_of_replacing_them() {
        let hello = hello();
        let desktop = &hello["agentCapabilities"];
        assert_eq!(
            desktop["_meta"],
            obj([(
                "litemiyu",
                obj([("picture", picture()), ("history", 1u64.into())])
            )]),
            "电脑上只有主线的 picture、history"
        );
        let android = settings_declared(desktop.clone());
        let mine = &android["_meta"]["litemiyu"];
        assert_eq!(mine["picture"], picture(), "picture 照留：{android:?}");
        assert_eq!(
            mine["history"].as_u64(),
            Some(1),
            "history 照留：{android:?}"
        );
        let ids = [
            ("settings", 1u64),
            ("models", 2),
            ("replayTimes", 1),
            ("notices", 1),
            ("linux", 1),
            ("replayMarks", 1),
            ("preset", 1),
            ("skills", 1),
            ("ignored", 1),
            ("cleared", 1),
            ("tools", 1),
        ];
        for (id, version) in ids {
            assert_eq!(mine[id].as_u64(), Some(version), "{id}：{android:?}");
        }
        assert_eq!(
            mine.as_object().map(|m| m.len()),
            Some(ids.len() + 2),
            "没有多出别的：{android:?}"
        );
        for key in [
            "loadSession",
            "sessionCapabilities",
            "promptCapabilities",
            "mcpCapabilities",
        ] {
            assert_eq!(android[key], desktop[key], "{key} 不动");
        }
    }

    #[test]
    fn joining_into_capabilities_without_meta_starts_one() {
        let bare = obj([("loadSession", true.into())]);
        let android = settings_declared(bare);
        assert_eq!(android["_meta"]["litemiyu"]["settings"].as_u64(), Some(1));
        assert!(android["_meta"]["litemiyu"]["picture"].is_null());
        assert_eq!(android["loadSession"], Value::Bool(true));
    }
}
