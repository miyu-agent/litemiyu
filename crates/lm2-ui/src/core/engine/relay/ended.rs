//! 一轮怎么结束的（AD-24 从 `relay.rs` 挪出来的 `ended`，原样；`relay.rs` 的 `end` 和 Android 的用量明细都调它）。

use lm2_core::turn::Outcome;

use super::call_error;
use crate::core::{CallError, EndReason};

/// 一轮怎么结束的写成界面的说法（[`Relay::end`] 交的「出错了」「一轮结束了」；ACP 在 Android 上报这一轮的用量明细照同一份，
/// `remote/usage.rs`）：`outcome` 是回合怎么停的，没跑到模型那一步（`!` 命令被打断）的是 `None`。出错的连同那一次的错交回。
pub(crate) fn ended(outcome: Option<&Outcome>) -> (Option<CallError>, EndReason) {
    use lm2_core::turn::End;
    let mut failed = None;
    let reason = match outcome.map(|o| (o.end, o.failure.as_ref())) {
        Some((End::Completed, _)) => EndReason::Completed,
        // 到线自动压缩没成的（`breaker.rs`）：压缩失败那一行说过了，不另写一行出错（同旧程序：摘要请求的错不算这一轮的错）。
        Some((End::Failed, Some(f))) if f.class == lm2_core::turn::breaker::CLASS => {
            EndReason::Error
        }
        Some((End::Failed, failure)) => {
            let failure = failure.map_or_else(
                || CallError {
                    class: "other".to_owned(),
                    message: String::new(),
                    status: None,
                    retry_after_ms: None,
                },
                call_error,
            );
            failed = Some(failure);
            EndReason::Error
        }
        _ => EndReason::Interrupted,
    };
    (failed, reason)
}
