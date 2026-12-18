//! `--preset <名字>`、`--bare`（阶段 3 P7，照 litemiyu `02f0b081` 的 `cli/args.rs` 里查预设的那一段）：全屏和 `ask` 都认。两个不能
//! 一起写，只管新会话（和 `-s`、`-c` 不能一起写）；名字照这一刻的配置查，没有的照实说、列出有哪些，退出码 2。

use std::process::ExitCode;

use super::misuse::{self, USAGE};
use super::parse::{self, Parsed};
use super::words::Words;

/// 查过的预设名：`--bare` 是 `bare`，没写的是 `None`（照默认预设）。写错了的已经说过，交回退出码。
pub fn checked(parsed: &Parsed, words: &Words, path: &str) -> Result<Option<String>, ExitCode> {
    let tell = |bad| misuse::tell(words, path, &bad);
    // 先查「只管新会话」，再查两个不能一起写（同旧程序 `cli/mod.rs` 的 `fullscreen`：`only_new` 在查预设以前；A-1，三个一起写错时
    // 报的第一句照它）。
    parse::only_new(parsed, &["preset", "bare"]).map_err(tell)?;
    parse::exclusive(parsed, &[&["bare", "preset"]]).map_err(tell)?;
    if parsed.has("bare") {
        return Ok(Some(lm2_core::presets::BARE.to_owned()));
    }
    let Some(name) = parsed.value("preset") else {
        return Ok(None);
    };
    let doc = (!parsed.has("rescue"))
        .then(|| lm2_core::setup::Paths::from_env().ok())
        .flatten()
        .and_then(|paths| lm2_core::setup::config(&paths).ok().flatten())
        .unwrap_or_default();
    // 应急模式不读配置（阶段 3 的 P14）：只认自带的两个（同旧程序）。
    if parsed.has("rescue") {
        if [lm2_core::presets::FULL, lm2_core::presets::BARE].contains(&name) {
            return Ok(Some(name.to_owned()));
        }
        let message = words.say("bad_value", &[("option", "--preset"), ("value", name)]);
        words.error(&message, Some(words.get("hint.preset_rescue")));
        return Err(ExitCode::from(USAGE));
    }
    if lm2_core::presets::choose(&doc, name).is_some() {
        return Ok(Some(name.to_owned()));
    }
    let custom = lm2_core::presets::listed(&doc).1;
    let names: Vec<&str> = [lm2_core::presets::FULL, lm2_core::presets::BARE]
        .into_iter()
        .chain(custom.iter().map(|pin| pin.name.as_str()))
        .collect();
    let message = words.say("bad_value", &[("option", "--preset"), ("value", name)]);
    let hint = words.say("possible", &[("values", &misuse::joined(words, &names))]);
    words.error(&message, Some(&hint));
    Err(ExitCode::from(USAGE))
}

/// ACP 新开的会话（`session/new`）用的预设：照配置里的默认预设（同发行版：旧程序 ACP 的新会话经引擎开，引擎照默认预设开；
/// 2026-11-26 拿发行版比出来的），不是全部功能的记进 `meta.json`（以后打开照它）。默认预设写的名字现在没有了的照全部功能。
///
/// # Errors
///
/// `meta.json` 写不进去。
pub fn pin_default(
    paths: &lm2_core::setup::Paths,
    conn: &mut lm2_core::turn::Conn,
    session: &mut lm2_core::store::Session,
) -> std::io::Result<()> {
    let doc = lm2_core::setup::config(paths)
        .ok()
        .flatten()
        .unwrap_or_default();
    let (chosen, _) = lm2_core::presets::default_of(&doc);
    if chosen == lm2_core::presets::Chosen::Full {
        return Ok(());
    }
    conn.set_preset(chosen.clone());
    session.meta.preset = chosen;
    session.save_meta()
}

/// 编辑器指定了预设的新会话（`_meta.litemiyu.preset`，只在 Android 上，2026-12-07 帮手一百一十四；同终端 `/new <名字>`）照它，
/// 不看默认预设（同 [`pin_default`] 的写法：全部功能的不写）。帮手一百二十一：电脑上不编，`session/new` 那条路同主线原文。
///
/// # Errors
///
/// `meta.json` 写不进去。
#[cfg(target_os = "android")]
pub fn pin_chosen(
    conn: &mut lm2_core::turn::Conn,
    session: &mut lm2_core::store::Session,
    chosen: lm2_core::presets::Chosen,
) -> std::io::Result<()> {
    if chosen == lm2_core::presets::Chosen::Full {
        return Ok(());
    }
    conn.set_preset(chosen.clone());
    session.meta.preset = chosen;
    session.save_meta()
}
