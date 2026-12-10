//! 会话记着的模型没了（2026-11-28 帮手九十二，C-103；照旧程序 `session/route/turn.rs`、内核 `configure.rs` 的 `replaced`）：重开时
//! 照记着的那一个取不到（配置里删了那一家）的退回 `[models] chat`，日志里记一条换模型（以后照它，不再先试原来的那一家），补发完
//! 推一次带原来那一个的换模型，界面写一行暗色的「↻ 原模型不可用，已切换为默认：原来的 → 现在的」。

use lm2_core::record;
use lm2_core::setup::{self, Model, Paths};
use lm2_core::store;

use super::super::{Deliver, Push, push};
use super::{Live, Unopened, unready};

/// 照记着的 `reference` 取模型：取不到的退回默认、记一条换模型，交回原来的那一个。默认也没有的（没写，删一家供应商时连带清掉了；
/// DP-1b）照样打开、读得到历史，用的是用不上的那一个（`usable::unset_model`），不记换模型，补发完说一行原模型不可用、没有默认；
/// 发话时照「没有可用的模型」结束这一轮，`/model` 换一个照常说。
pub(super) fn kept_or_default(
    paths: &Paths,
    session: &store::Session,
    reference: &str,
) -> Result<(Model, Option<String>), Unopened> {
    if let Ok(kept) = setup::model(paths, Some(reference)) {
        return Ok((kept, None));
    }
    let model = setup::usable::default_or_unset(paths).map_err(|u| Unopened::Other(unready(u)))?;
    if setup::usable::is_unset(&model) {
        return Ok((model, Some(reference.to_owned())));
    }
    let label = model.reference();
    // 记不下的：这一次照样退回了，下次重开再说一次。
    let _ = session.append(&record::model(&label));
    Ok((model, (label != reference).then(|| reference.to_owned())))
}

impl Live {
    /// 补发完以后：重开时退回了默认的，推一次带原来那一个的换模型（只交一次）。
    pub fn tell_replaced(&self, deliver: &Deliver) {
        let Some(replaced) = self.ctx.shared().replaced.take() else {
            return;
        };
        let reference = self.ctx.now().reference;
        push(
            deliver,
            Push::ModelSet {
                reference,
                replaced: Some(replaced),
            },
        );
    }
}
