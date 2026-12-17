//! 会话这时用的模型（阶段 2 块四：换模型、换思考强度时会话线程改它），和交给界面的那几条（限额、用的模型、钉着的预设）。

use super::{Deliver, Push, Update, push};
use crate::core::Limits;

/// 会话这时用的模型（换模型时会话线程改它，阶段 2 块四）。
#[derive(Clone, Debug, Default)]
pub(super) struct Now {
    pub provider: String,
    pub model: String,
    /// `供应商/模型`。
    pub reference: String,
    pub limits: Limits,
    /// 会话自己定的思考强度：`None` 跟着配置。
    pub effort: Option<String>,
    /// 这一次请求用的思考强度（`Conn::effort`：会话定的、这个模型有的那一档，不然照配置）：回合开始带的模型那一行照它写。
    pub held: Option<String>,
    /// 回合开始带的模型那一行写的供应商：配置里写的显示名，没写的是编号（`Model::provider_shown`）。
    pub shown: String,
    /// 这个模型看得了图（附了图的照它提示）。
    pub sees: bool,
}

/// 刚开的会话钉着的预设（侧边栏、`/status` 写它，阶段 3 P7）：刚照配置定下的，和配置里的一样。
pub(super) fn pinned_now(deliver: &Deliver, chosen: &lm2_core::presets::Chosen) {
    // 应急模式不说钉着哪个预设（同旧程序 `tell_preset`）：侧边栏不写那一行。
    if lm2_core::rescue::on() {
        return;
    }
    let _ = deliver(Update::Preset(crate::core::Pinned {
        name: chosen.name().to_owned(),
        state: crate::core::PinState::Same,
    }));
}

/// 经 `deliver` 交限额、用的模型、思考强度。
pub(super) fn tell_model(deliver: &Deliver, now: &Now) {
    for one in model_pushes(now) {
        push(deliver, one);
    }
}

/// 限额、用的模型、思考强度那两条（[`tell_model`]；切进子会话时另交给看着它的那一份，`viewing.rs`）。
pub(super) fn model_pushes(now: &Now) -> [Push; 2] {
    [
        Push::Limits(now.limits),
        Push::ModelChanged {
            endpoint: Some(now.provider.clone()),
            model: Some(now.model.clone()),
            limits: Some(now.limits),
            reference: Some(now.reference.clone()),
            effort: now.held.clone(),
        },
    ]
}
