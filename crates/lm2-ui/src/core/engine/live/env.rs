//! 会话的工作目录和回合开始时带的几块（环境、会话编号、模型、记忆的目录，`lm2_core::prompt::facts`）：头一句带整段（同 `ask`），
//! 以后每个回合开始照有效历史查一遍，变了的才带（同发行版：旧程序内核每个回合开始查一遍）。shell 集成里人会 `cd`（阶段 3 的
//! P17）：接着说的那一句在 shell 现在的目录里办，环境那一行变了的，那一句前面带新的那一行。

use std::path::PathBuf;

use std::sync::atomic::{AtomicU64, Ordering};

use super::{Ctx, Job, Live, Now};

/// 这个进程里配置界面存过几次（`Command::Reconfigure`，同旧程序 `setup::Ready::reconfigure` 换上新的一份配置）：开着的会话回合
/// 开始时和自己记的比（[`Ctx::config_changed`]），变了的照配置重新解析在用的模型（`session/switch.rs`）。别的进程改了配置文件
/// 不算（旧程序也不看文件）：不定时去看，空闲时什么都不做。
static CONFIG: AtomicU64 = AtomicU64::new(0);

/// 配置界面存了一次：开着的会话下一轮开始时换上新的配置。
pub(in crate::core::engine) fn reconfigured() {
    CONFIG.fetch_add(1, Ordering::SeqCst);
}

/// 这时是第几份配置（开会话时记下）。
pub(in crate::core::engine) fn config_now() -> u64 {
    CONFIG.load(Ordering::SeqCst)
}

impl Ctx {
    /// 会话这时的预设（[`Ctx::preset`] 那一格）。
    pub fn preset(&self) -> lm2_core::presets::Chosen {
        self.preset
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .clone()
    }

    /// 会话当中换了预设（会话线程，`session/switch.rs`）。
    pub fn set_preset(&self, preset: lm2_core::presets::Chosen) {
        *self
            .preset
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner) = preset;
    }

    /// 开会话、上一次问以后配置界面又存过：交回真，记下这一份。
    pub fn config_changed(&self) -> bool {
        let now = config_now();
        let mut shared = self.shared();
        std::mem::replace(&mut shared.config_seen, now) != now
    }

    /// 日志里还没有一句带着环境说明的话（还是空的，或者头一轮撤掉了）：这一句是会话的头一句（`meta.json` 的标题照它写）。
    pub fn fresh(&self) -> bool {
        self.log.context_line(self.log.len()).is_none()
    }

    /// 开一个回合的那一句前面带的几块（[`lm2_core::prompt::facts`]）：照这时用的模型 `now`、会话的工作目录。都不用带的是 `None`。
    /// 这个进程里上一个回合以后换过模型、思考强度的（`/model`、`/effort`），模型那一行排在别的几块后面（同发行版：换了的到回合开始
    /// 的挂接点以后才交上）。
    pub fn facts(&self, now: &Now) -> Option<String> {
        // 还没开会话时选了思考程度（`first_effort`）：那几块照开会话时的那一档写，后面再接一行换成的这一档（同发行版）。会话线程
        // 这时可能已经换上了，照记下的写，不照 `now`。
        let first = self
            .first_effort
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .take();
        let held = match &first {
            Some((opened, _)) => opened.clone(),
            None => now.held.clone(),
        };
        let cwd = self.cwd();
        let provider = if now.shown.is_empty() {
            &now.provider
        } else {
            &now.shown
        };
        let identity = format!(
            "{provider}\0{}\0{}",
            now.model,
            held.as_deref().unwrap_or_default()
        );
        let model_after = {
            let mut turned = self
                .turned
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            let after = turned.as_ref().is_some_and(|last| *last != identity);
            *turned = Some(identity);
            after
        };
        let preset = self.preset();
        let facts = lm2_core::prompt::facts(
            &self.log,
            &lm2_core::prompt::Identity {
                cwd: &cwd,
                session: &self.id,
                provider,
                model: &now.model,
                effort: held.as_deref(),
                paths: &self.paths,
                model_after,
                preset: &preset,
                venue: self.venue.as_deref(),
                mcp: None,
            },
        );
        match (facts, first) {
            // 预设关了模型信息的不接（2026-11-28，`lm2_core::presets::Fact`）。
            (Some(mut facts), Some((_, level))) if preset.tells(lm2_core::presets::Fact::Model) => {
                facts.push_str(&lm2_core::prompt::model_fact(
                    provider,
                    &now.model,
                    Some(&level),
                ));
                facts.push('\n');
                Some(facts)
            }
            (facts, _) => facts,
        }
    }

    /// 工作目录。
    pub fn cwd(&self) -> PathBuf {
        self.cwd
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .clone()
    }

    /// 工作目录换成 `cwd`（shell 集成接着说的那一句在 shell 现在的目录里办，旧程序内核的 `SetWorkspace`）：下一轮起照它跑
    /// 命令；下一个回合开始时环境那一行照它写（[`Ctx::facts`]）。
    pub fn workspace(&self, cwd: PathBuf) {
        *self
            .cwd
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner) = cwd;
    }
}

impl Live {
    /// 工作目录换成 `cwd`（shell 集成，[`Ctx::workspace`]）；`meta.json` 记的和它不一样的跟着改（会话线程看）。
    pub fn workspace(&self, cwd: PathBuf) {
        self.ctx.workspace(cwd.clone());
        self.hand(Job::Workspace(cwd));
    }
}
