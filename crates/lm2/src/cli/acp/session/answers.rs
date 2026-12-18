//! 会话回编辑器的几句话：一轮出错的 JSON-RPC 错误、压缩失败、斜杠命令没执行的原因（从 `session.rs` 挪出来，2026-12-03 帮手十九
//! 给用量明细腾行数）。

use lm2_core::turn;
use lm2_ui::json::Value;

use super::super::rpc::{self, obj};
use super::Owner;
use crate::cli::why::Why;

impl Owner {
    /// 一轮出错：JSON-RPC 的错误，带出错的分类。
    pub(super) fn failed(&self, failure: Option<&turn::Failure>) -> (i64, String, Option<Value>) {
        let words = self.words();
        let (message, data) = match failure {
            Some(f) => (said_failure(words, f.class, &f.detail), Some(f.class)),
            None => (words.get("class.other").to_owned(), None),
        };
        let data = data.map(|class| obj([("class", class.into())]));
        (rpc::INTERNAL, message, data)
    }

    /// 「压缩失败：原因」。
    pub(super) fn compact_failed(&self, detail: &str) -> String {
        let reason = crate::cli::why::remote(self.words(), detail);
        self.words().say("compact.failed", &[("reason", &reason)])
    }

    /// 「没有执行：原因」：原因照界面的拒绝提示（`resources/tui/text/<语言>.json` 的 `refusal_hints`）。
    pub(super) fn refused(&self, code: &str) -> String {
        let reason = Why::refusal(self.words().code(), code);
        self.words()
            .say("acp.slash_refused", &[("reason", &reason)])
    }
}

/// 一轮出错的原因说成一句（照核心起来时的语言）：现场 `session/prompt` 回的错误、Android 上重放出错的那一轮共用。
pub(in crate::cli::acp) fn said_failure(
    words: &crate::cli::words::Words,
    class: &str,
    detail: &str,
) -> String {
    // 会话用着的一档没填模型（MP-3）：只说换一个模型，手机上没有「模型分级」那一页。没有默认的聊天模型、会话也没换过（DP-1b）：
    // 同上，只说换一个模型。
    if lm2_core::setup::usable::is_tier_unset(detail.trim())
        || detail.trim() == lm2_core::setup::usable::NOT_CONFIGURED
    {
        return crate::cli::why::remote(words, detail);
    }
    // 写着 `driver = "acp"` 的那一家停用了的说原因（RM-2，同 `ask`、终端）；分类照旧是 `no_model`。
    if class == "no_model" {
        return crate::cli::why::no_model(words, Some(detail));
    }
    let said = crate::cli::why::remote(words, detail);
    match said.is_empty() {
        true => words.get("class.other").to_owned(),
        false => said,
    }
}

/// 重放出错的那一轮（`turn.error`，Android 上）：分类和那一句。旧日志里的「卡住」（`stalled`）这一类主线 U-3 去掉了、字也删了：
/// 照终端（`lm2-ui` 的 `transcript/failure.rs` 的 `OLD_STALLED`）写「临时错误」，分类也报 `retryable`，不接日志里记的原话（那是
/// 旧核心照当时的语言写的，英文界面也会冒出中文；2026-12-07 帮手一百一十四，应用帮手一百一十三实测）。别的照 [`said_failure`]。
#[cfg(any(target_os = "android", test))]
pub(in crate::cli::acp) fn replayed_failure<'a>(
    words: &crate::cli::words::Words,
    class: &'a str,
    detail: &str,
) -> (&'a str, String) {
    match class {
        "stalled" => ("retryable", words.get("class.retryable").to_owned()),
        _ => (class, said_failure(words, class, detail)),
    }
}

#[cfg(test)]
mod tests {
    use crate::cli::words::Words;

    /// 旧日志里的「卡住」重放成「临时错误」（照语言，不接原话）；别的分类照旧。
    #[test]
    fn an_old_stalled_turn_replays_as_a_temporary_error_in_the_language_of_the_core() {
        let old = "空闲超时：180 秒没有收到新的内容";
        let (class, said) = super::replayed_failure(&Words::load("zh"), "stalled", old);
        assert_eq!((class, said.as_str()), ("retryable", "临时错误"));
        let (class, said) = super::replayed_failure(&Words::load("en"), "stalled", old);
        assert_eq!((class, said.as_str()), ("retryable", "temporary error"));
        let words = Words::load("en");
        let (class, said) = super::replayed_failure(&words, "rate_limited", "HTTP 429: slow down");
        assert_eq!(class, "rate_limited");
        assert_eq!(
            said,
            super::said_failure(&words, "rate_limited", "HTTP 429: slow down")
        );
    }

    /// 变基到主线 6487d85 时（RM-2）：写着 `driver = "acp"` 的那一家停用了的，现场回的错误、Android 上重放出错的那一轮都是这一句
    /// （同 `ask` 的 `cli::why::no_model`，说原因）；别的 `no_model` 照旧是「尚未配置模型」。
    #[test]
    fn a_retired_provider_is_explained_and_other_no_models_are_not() {
        for code in ["zh", "en"] {
            let words = Words::load(code);
            let retired = lm2_core::setup::usable::retired("旧代理🐚");
            let said = super::said_failure(&words, "no_model", &retired);
            assert_eq!(said, crate::cli::why::no_model(&words, Some(&retired)));
            assert_ne!(said, words.get("no_model"), "{code}");
            assert!(said.contains("旧代理🐚"), "{code}: {said}");
            let keyless = "provider \"x\" has no usable key";
            assert_eq!(
                super::said_failure(&words, "no_model", keyless),
                words.get("no_model")
            );
        }
    }

    /// 变基到主线 1d58312 时（MP-3）：会话用着的一档没填模型，现场回的错误、Android 上重放出错的那一轮都只说换一个模型
    /// （同主线 `cli::why::remote`），不管分类是什么。
    #[test]
    fn an_unset_tier_only_says_to_switch_models() {
        let raw = lm2_core::setup::usable::tier_unset("flagship");
        for (code, want) in [
            ("zh", "@旗舰 未设置模型：请换一个模型"),
            (
                "en",
                "No model is set for @flagship: switch to another model",
            ),
        ] {
            let words = Words::load(code);
            for class in ["no_model", "other"] {
                assert_eq!(
                    super::said_failure(&words, class, &raw),
                    want,
                    "{code} {class}"
                );
            }
        }
    }

    /// 变基到主线 8ece51b 时（DP-1b）：没有默认的聊天模型、会话也没换过，发话时现场回的错误、Android 上重放出错的那一轮都只说
    /// 换一个模型（同主线 `cli::why::remote` 的 `unset_switch`），不说「运行 'litemiyu config'」；两种分类一样。
    #[test]
    fn no_default_model_only_says_to_switch_models() {
        let raw = lm2_core::setup::usable::NOT_CONFIGURED;
        for (code, want) in [
            ("zh", "没有可用的模型：尚未设置默认模型，请换一个模型"),
            (
                "en",
                "No usable model: no default model is set; switch to another model",
            ),
        ] {
            let words = Words::load(code);
            for class in ["no_model", "other"] {
                assert_eq!(
                    super::said_failure(&words, class, raw),
                    want,
                    "{code} {class}"
                );
            }
        }
    }
}
