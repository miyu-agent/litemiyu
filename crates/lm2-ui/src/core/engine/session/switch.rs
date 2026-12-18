//! 换模型、换思考强度（`/model`、`/effort`，阶段 2 块四 T16；旧程序内核的 `Configure`、`SetEffort`）：在会话线程上办，排在
//! 在跑的那一轮后面，下一轮起用新的。日志记一条标记（`model`、`effort`，重开会话照最后一条还原），换模型另改 `meta.json`；换了
//! 模型就换一个新的 `Conn`（编码器记着的每一条多长跟着作废重算）。

use lm2_core::presets::Chosen;
use lm2_core::record;
use lm2_core::setup::Model;
use lm2_core::turn::{Conn, compact};

use super::super::live::{Now, tell_model};
use super::super::{Push, Update, push};
use super::Owner;
use crate::core::{Limits, Switch};

impl Owner {
    /// 换成 `model`：备不好连它要的（地址不对、证书库读不了）的照原因拒，会话照旧。
    pub(super) fn configure(&mut self, model: Model) {
        self.configure_from(model, None);
    }

    /// 同 [`Owner::configure`]；`replaced` 是退回默认以前用的那一个（配置里没了，C-103：界面写一行为什么）。
    fn configure_from(&mut self, model: Model, replaced: Option<String>) {
        if self.adopt(&model) {
            let reference = model.reference();
            // 记不下的：这一次运行里照样换了，重开会话照 `meta.json`（也记不下的照原来的）。
            let _ = self.session.append(&record::model(&reference));
            self.session.meta.model.clone_from(&reference);
            self.dirty = true;
            self.settle();
            push(
                &self.ctx.deliver,
                Push::ModelSet {
                    reference,
                    replaced,
                },
            );
            self.model = Some(model);
            self.stamp = catalog_stamp(self.ctx.paths());
        }
    }

    /// 一轮开始：缓存里的模型目录和备 `conn` 时不一样了（后台取到了）的，照新目录重备一个，窗口、价格跟着换。配置界面存过的照
    /// 新配置重新解析（[`Owner::reconfigure`]）。
    pub(super) fn refresh_catalog(&mut self) {
        if self.ctx.config_changed() {
            return self.reconfigure();
        }
        let stamp = catalog_stamp(self.ctx.paths());
        if stamp == self.stamp {
            return;
        }
        self.stamp = stamp;
        if let Some(model) = self.model.clone() {
            self.adopt(&model);
        }
    }

    /// 配置界面存过了（`Job::Reconfigure`）：这个会话还没照新的那一份解析过的，现在解析（之后说的话前面带的几块照新的写）。
    pub(super) fn reconfigured(&mut self) {
        if self.ctx.config_changed() {
            self.reconfigure();
        }
    }

    /// 配置界面存过以后的头一轮（同旧程序回合开始照这一轮的配置解析）：在用的模型照新配置重新拼好换上（地址、key、模型的参数、
    /// 默认的思考强度跟着换；预设、提示词、技能照开会话时定下的）。配置里没有这一家了的退回 `[models] chat`、记一条换模型；那也
    /// 没有的照「没有可用的模型」结束这一轮。
    fn reconfigure(&mut self) {
        let held = self.ctx.now().held;
        let paths = self.ctx.paths().clone();
        let current = self.model.as_ref().map(Model::reference);
        let kept = current
            .as_deref()
            .and_then(|r| lm2_core::setup::model(&paths, Some(r)).ok());
        if let Some(model) = kept {
            if self.adopt(&model) {
                self.model = Some(model);
            }
        } else if let Ok(model) = lm2_core::setup::model(&paths, None) {
            self.configure_from(model, current);
        } else if let Some(model) = self.model.clone() {
            let unusable = Model {
                unusable: Some(lm2_core::setup::usable::NOT_CONFIGURED.to_owned()),
                ..model
            };
            self.adopt(&unusable);
        }
        self.stamp = catalog_stamp(&paths);
        // 照配置用的那一档变了（改了模型默认的思考强度）：底栏照这一次用的写（同发行版）。
        let now = self.ctx.now();
        if now.held != held {
            tell_model(&self.ctx.deliver, &now);
        }
    }

    /// 照 `model` 备一个新的 `conn` 换上（思考强度照旧），交限额、用的模型、账。备不好的照原因拒，交回假。
    fn adopt(&mut self, model: &Model) -> bool {
        let effort = self.conn.session_effort().map(str::to_owned);
        let mut conn = match Conn::new(self.ctx.paths(), model) {
            Ok(conn) => conn,
            Err(message) => {
                self.report(Update::Refused {
                    reason: None,
                    message,
                });
                return false;
            }
        };
        // 预设、工具面、思考强度照旧；换模型不断这个会话的 MCP 服务（阶段 3）：连着的接着用，编辑器交进来的不丢。
        conn.succeed(&mut self.conn);
        self.conn = conn;
        let reference = model.reference();
        let now = Now {
            provider: model.provider.clone(),
            model: model.name.clone(),
            reference: reference.clone(),
            limits: Limits {
                window: self.conn.window,
                compaction_line: compact::line(&self.conn),
            },
            held: self.conn.effort().map(str::to_owned),
            shown: model.provider_shown().to_owned(),
            effort,
            sees: self.conn.sees,
        };
        {
            let mut shared = self.ctx.shared();
            shared.now = now.clone();
            shared
                .tally
                .reprice(&self.conn.label, self.conn.price.clone(), self.conn.window);
        }
        tell_model(&self.ctx.deliver, &now);
        self.ctx.report_meter();
        true
    }

    /// 换思考强度（`None` 回到跟着配置）。
    pub(super) fn set_effort(&mut self, level: Option<String>) {
        self.conn.set_effort(level.clone());
        let _ = self.session.append(&record::effort(level.as_deref()));
        let now = {
            let mut shared = self.ctx.shared();
            shared.now.effort.clone_from(&level);
            shared.now.held = self.conn.effort().map(str::to_owned);
            shared.now.clone()
        };
        push(&self.ctx.deliver, Push::EffortSet(level.clone()));
        if level.is_none() {
            tell_model(&self.ctx.deliver, &now);
        }
    }
}

impl Owner {
    /// 当场换预设（`/preset`，2026-11-30）：排在在跑的那一轮后面办（同换模型，回答进行中按的等这一轮结束）。`how` 是
    /// [`Switch::Ask`] 的先看有没有可压缩的内容（同 `/compact` 的 [`compact::compactable`]）：有的不换，交界面问人；
    /// [`Switch::Compact`] 的先照 `/compact` 压，没压成的不换（压缩照它自己的说法报了原因）。换：`meta.preset` 改成它、写
    /// `meta.json`（日志里另记一条，`lm2_core::store` 的 `preset.rs`；记不下的这一次运行里照样换了，同换模型），忘掉上一次照旧预设
    /// 列的技能（[`lm2_core::prompt::forget_skills`]），连供应商要的照它重备（[`Conn::switch_preset`]），回合开始带的几块、派子代理照它；
    /// 正文记一行旁白，侧边栏跟着换。
    pub(super) fn switch_preset(&mut self, to: Chosen, default: bool, how: Switch) {
        let name = to.name().to_owned();
        if how == Switch::Ask && compact::compactable(&self.session, &self.conn) {
            return self.report(Update::PresetAsk { name, default });
        }
        if how == Switch::Compact && !self.compact(None) {
            return;
        }
        self.session.meta.preset = to.clone();
        let saved = self.session.save_meta();
        lm2_core::prompt::forget_skills(self.session.log());
        if let Err(e) = saved {
            self.report(Update::Refused {
                reason: None,
                message: format!("session log not written: {e}"),
            });
        }
        self.conn.switch_preset(to.clone());
        self.ctx.set_preset(to);
        slow_switch_for_tests();
        push(&self.ctx.deliver, Push::PresetSet(name.clone()));
        self.report(Update::Preset(crate::core::Pinned {
            name: name.clone(),
            state: crate::core::PinState::Same,
        }));
        self.report(Update::PresetSwitched { name, default });
    }
}

/// 测试的口子（`LITEMIYU_TEST_PRESET_SWITCH_MS`，`crates/lm2/tests/pty/shellhook/results.rs`）：换好预设以后、交回「换成了」
/// 以前先等这么久，演慢的机器上换得慢（「换成了」在界面画完一帧以后才到）。没设的什么都不做。
fn slow_switch_for_tests() {
    if let Some(ms) = std::env::var("LITEMIYU_TEST_PRESET_SWITCH_MS")
        .ok()
        .and_then(|v| v.trim().parse().ok())
    {
        std::thread::sleep(std::time::Duration::from_millis(ms));
    }
}

/// 缓存里模型目录是哪一代（`lm2_core::catalog::generation`）：没有的是 `None`。304 不换代。
pub(super) fn catalog_stamp(paths: &lm2_core::setup::Paths) -> Option<u64> {
    lm2_core::catalog::generation(&paths.cache)
}
