//! 正文项的 `phase`（施工 PH-1，照 Miyu ME-2）。

use super::{Kind, State};
use crate::drivers::anthropic::common::{self, Kept};

/// 正文项带的 `phase`（施工 PH-1）：照收到的原样记进这一项的 `kept`，不只认 `commentary`；开项时、项完了时哪里给的都收，一项
/// 只记头一回给的。不是字符串的、空的不记。
pub(super) fn phased(st: &mut State, i: usize, phase: &[u8]) {
    let Kind::Message(e) = st.open[i].kind else {
        return;
    };
    let phase = common::string(phase);
    if phase.is_empty() {
        return;
    }
    if let Some(slot) = st.kept.get_mut(e)
        && let Kept::Text(len) = *slot
    {
        *slot = Kept::Phased(len, phase);
    }
}
