//! 屏幕上什么都不会变的消息（帮手三十四，2026-11-26）：主循环收到它们照常办，但不为它们画一帧（`run.rs`）。
//!
//! 只认一段段的字（`Push::Delta`）里画不出来的几种；别的消息一律当会变：
//! - 子代理推来的（[`Update::Child`]）：子代理状态行只照工具调用的参数写它在调什么，参数的字记着、收齐了才写（`jobs/activity.rs`），
//!   每一段都不会让哪一行变；想的、说的字引擎那一头已经不交了（`core/engine/children.rs`）。用量、做完、报错、要人确认是别的推送，
//!   照常画。人切进去看着的那一个另交 [`Update::ViewPush`]，照常画。
//! - 主会话推来的、人正切进子会话看着（主会话那一份正文停放着、不画；子代理状态行里主会话那一行只写名字）。
//! - 配置界面开着（整屏归它，对话不画，`ui/mod.rs` 的 `draw`）时主会话、看着的子会话推来的字。
//!
//! - 重列出来的会话（[`Update::Sessions`]）和手上那一份只差上次有动静的时刻、轮数（2026-11-28 帮手六十三）：这两格只有会话列表的框
//!   （`/sessions`）里写、用，侧边栏「最近会话」、正文里留言的标题都不看它们；框开着的、手上那一份已经旧了（等着画的那一帧再要）
//!   的照常画。拟真剧本 80 轮里一共 651 帧，有 92 帧是这种，一行都没变。
//!
//! 按固定节拍画的（转圈、用时跳秒、子代理状态行一秒一次）照 [`App::deadline`] 到点就画，不靠这些消息叫醒。

use super::App;
use crate::compat::session::Listed;
use crate::core::{Push, Update};
use crate::incoming::Incoming;

impl App {
    /// 这一条办完以后屏幕上什么都不会变：不用为它画一帧。
    pub fn quiet(&self, message: &Incoming) -> bool {
        let update = match message {
            Incoming::Core(update) => update,
            // 终端回的颜色：换了的当场画（`colors.rs` 置 `draw_now`），答的一样的不画；焦点来去本身不改屏幕（`recolor.rs`）。
            Incoming::Color(..)
            | Incoming::Terminal(Ok(
                crate::term::event::Event::FocusGained | crate::term::event::Event::FocusLost,
            )) => return true,
            _ => return false,
        };
        match update {
            Update::Child {
                push: Push::Delta { .. },
                ..
            } => true,
            Update::Push(Push::Delta { .. })
            | Update::PushOf {
                push: Push::Delta { .. },
                ..
            } => self.talk.child.is_some() || self.settings.is_some(),
            Update::ViewPush {
                push: Push::Delta { .. },
                ..
            } => self.settings.is_some(),
            Update::Sessions {
                listed: Ok(listed),
                parked,
            } => self.same_sessions_shown(listed, parked),
            _ => false,
        }
    }

    /// 重列出来的会话办完以后，除了会话列表的框，哪里都不会变（见模块的说明）。
    fn same_sessions_shown(&self, listed: &[Listed], parked: &[String]) -> bool {
        let recent = &self.talk.recent;
        let Some(held) = recent.listed.as_deref() else {
            return false;
        };
        let shown = |a: &Listed, b: &Listed| {
            a.id == b.id
                && a.title == b.title
                && a.cwd == b.cwd
                && a.preview == b.preview
                && a.open == b.open
                && a.busy == b.busy
        };
        self.boxes.sessions.is_none()
            && !recent.stale
            && recent.parked == parked
            && held.len() == listed.len()
            && held.iter().zip(listed).all(|(a, b)| shown(a, b))
    }
}
