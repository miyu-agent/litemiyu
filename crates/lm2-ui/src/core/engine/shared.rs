//! 会话的账、一轮的用量怎么从回合的事、日志读出来：Android 上 ACP 报用量明细照同一份（`remote/usage.rs`）；撤回认轮照终端
//! `/undo` 的那一份（`remote/undo.rs`）。只在 Android 的程序（和本机的单元测试）里编。
#![cfg(any(target_os = "android", test))]

pub(crate) use super::{
    live::stop_running,
    looping::{receipt as loop_receipt, run as loop_run},
    meter::Tally,
    open::earlier,
    relay::{aux_usage, call_error, ended, human as said_of, speed_of, usage_of},
    replay::Replay,
    session::{earlier_in, trailing},
};
