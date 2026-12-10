//! 有没有能用的模型（旧程序 `cli/ask/mod.rs` 的 `model_ready`、`model_for_shell` 和它们底下的 `checked`）：`shellhook doctor`
//! 只看，`shellhook worker` 说话以前看。

use lm2_core::setup::{self, Paths, Unready};

use super::why;
use crate::cli::words::Words;

/// 没有能用的模型时缺的是什么。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Lacking {
    /// 一家供应商都没有。
    Providers,
    /// 有供应商，没有选主对话的模型。
    Chat,
}

/// 没有模型的退出码（同 `ask`）。
pub const NO_MODEL: u8 = 5;

/// 读配置看有没有能用的主对话的模型：有的 `Ok`；缺的交回缺什么（还没说）；别的（数据目录找不到、配置读不了）说过了，交回
/// 退出码。
fn checked(words: &Words) -> Result<(), Result<Lacking, u8>> {
    let paths = Paths::from_env().map_err(|error| {
        words.error(&why(words, &error), None);
        Err(1)
    })?;
    let unreadable = |reason: &str| {
        let reason = why(words, reason);
        words.error(
            &words.say("config_unreadable", &[("reason", &reason)]),
            None,
        );
        Err(1)
    };
    match setup::model(&paths, None) {
        Ok(_) => Ok(()),
        Err(Unready::NoModel) => {
            let none = match setup::config(&paths) {
                Ok(Some(doc)) => lm2_core::models::providers(&doc).is_empty(),
                Ok(None) => true,
                Err(reason) => return Err(unreadable(&reason)),
            };
            Err(Ok(match none {
                true => Lacking::Providers,
                false => Lacking::Chat,
            }))
        }
        Err(Unready::Config(reason) | Unready::Unknown(reason)) => Err(unreadable(&reason)),
    }
}

/// 说一句「没有可用的模型」，交回退出码 5。`hint` 是另写的建议（没有的照 `litemiyu config`）。
fn no_model(words: &Words, hint: Option<&str>) -> u8 {
    let hint = hint.unwrap_or_else(|| words.get("no_model.hint"));
    words.error(words.get("no_model"), Some(hint));
    NO_MODEL
}

/// 有没有能用的模型（只看：`shellhook doctor` 用）：没有的话已经说过了，交回退出码。
pub fn model_ready(words: &Words) -> Result<(), u8> {
    match checked(words) {
        Ok(()) => Ok(()),
        Err(Ok(_)) => Err(no_model(words, None)),
        Err(Err(code)) => Err(code),
    }
}

/// shell 集成说话以前看的：一家供应商都没有的不在这里说（交回 [`Lacking::Providers`]，`shellhook worker` 另有问法）；有供应商、
/// 没选模型的说了，建议写 `hint`；别的也说过了。交回的另一样是退出码。
pub fn model_for_shell(words: &Words, hint: &str) -> Result<(), (u8, Option<Lacking>)> {
    match checked(words) {
        Ok(()) => Ok(()),
        Err(Ok(Lacking::Providers)) => Err((NO_MODEL, Some(Lacking::Providers))),
        Err(Ok(Lacking::Chat)) => Err((no_model(words, Some(hint)), Some(Lacking::Chat))),
        Err(Err(code)) => Err((code, None)),
    }
}
