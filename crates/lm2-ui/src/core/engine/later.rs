//! 块五的命令和阶段 3 的：还没有接上新主干，照 1a 的桩回「还没有接上（阶段 2）」，界面照常
//! 能用别的。哪一块接上哪几样，就从这里挪进 `engine.rs` 自己办（块二接上了列会话、打开、读回、列你说的话、删会话、起标题；块三
//! 接上了撤回、恢复、重做、清空、压缩、重起标题、导出、文件修改那一页；块四接上了 `/model`、`/effort`、换模型、记成默认）。

use crate::core::{Command, Update};

/// 一条还没接上的命令怎么回：要回话的照「还没有接上」回，别的不回。引擎线程自己办的几样（说话、`!`、打断、全停、退回、撤掉
/// 一轮、栅栏、开新会话）到不了这里，照桩原来的回法留着。
pub(super) fn answer(command: Command, not_yet: &str) -> Option<Update> {
    let refused = || Update::Refused {
        reason: None,
        message: not_yet.to_string(),
    };
    let unsent = || Update::Unsent {
        reason: None,
        message: not_yet.to_string(),
    };
    match command {
        Command::Send { .. } | Command::Shell { .. } | Command::Redo { .. } => Some(unsent()),
        Command::Barrier(done) => {
            // 等的那一头不在了也无妨。
            let _ = done.send(());
            None
        }
        Command::Sessions => Some(Update::Sessions {
            listed: Err(not_yet.to_string()),
            parked: Vec::new(),
        }),
        Command::Open { .. } => Some(Update::OpenFailed {
            taken: false,
            unavailable: false,
            message: not_yet.to_string(),
        }),
        Command::ReadBack {
            session,
            piece,
            count,
            ..
        } => Some(Update::ReadBack {
            session,
            piece,
            count,
            pushes: Err(not_yet.to_string()),
        }),
        Command::ToolOutput {
            session,
            piece,
            call,
            nth,
            ..
        } => Some(Update::ToolOutput {
            session,
            piece,
            call,
            nth,
            text: Err(not_yet.to_string()),
        }),
        Command::Spoken { session, .. } => Some(Update::Spoken {
            session,
            said: Err(not_yet.to_string()),
        }),
        Command::Changes { session, path, .. } => Some(Update::Changes {
            session,
            path,
            found: Err(not_yet.to_string()),
        }),
        Command::Export(..) => Some(Update::Exported(Err(not_yet.to_string()))),
        Command::Delete(_) => Some(Update::Deleted(Err(not_yet.to_string()))),
        Command::Compact(_)
        | Command::Clear
        | Command::Revert
        | Command::Unrevert
        | Command::Title(_)


        | Command::Withdraw(_) => Some(refused()),
        Command::Begin
        | Command::Stop
        | Command::Interrupt { .. }
        | Command::New { .. }
        // 块四的几样 `engine.rs` 自己办，到不了这里。
        | Command::Choices
        | Command::Efforts(_)
        | Command::Effort(_)
        | Command::Configure(_)
        | Command::ChatDefault(_)
        | Command::EffortDefault { .. }
        | Command::ReloadLists
        | Command::Reconfigure
        | Command::Unattended
        | Command::Answer { .. }
        // 阶段 3 P2 的两样 `engine.rs` 自己办，到不了这里。
        | Command::JobOutput(_)
        | Command::StopJob(_)
        | Command::View(_)
        // 阶段 3 P6 的 `engine.rs` 自己办。
        | Command::Loop(_)
        // 阶段 3 P7 的三样，连同会话当中换预设（2026-11-30）。
        | Command::Presets
        | Command::PresetDefault(_)
        | Command::PresetDelete(_)
        | Command::PresetSwitch { .. }
        | Command::Workspace => None,
    }
}
