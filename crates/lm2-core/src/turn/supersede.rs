//! 撤掉重发（照旧程序 `lm-kernel/src/kernel/session/supersede.rs`，施工 4-15，项目主人 2026-10-14 定；2026-11-28 帮手九十一搬回来，
//! 功能核对 D-8）：回合进行中人又说了一句，在路上的主请求一个字都还没回（连思考都没有），就撤掉这次请求，带上新的那一句重发。
//! 已经开始回字的照旧排着队，等下一次请求；摘要请求不撤。撤掉的这一次不算步数、不算重试，日志里什么都不记。
//!
//! 界面把人说的话落了盘以后叫 [`Supersede::fire`]；会话的线程在发主请求时 [`Supersede::arm`]、头一段内容到了 [`Supersede::hear`]、
//! 收完了 [`Supersede::disarm`]（`turn/request.rs`）。看「还一个字没回」和撤掉在同一把锁里：要么头一段先到（不撤），要么先撤
//! （后到的内容一段都不交）。撤的做法是断开这次请求的连接（[`lm2_net::Cancel::sever`]），回合不算被打断。

use std::sync::{Arc, Mutex, PoisonError};

use lm2_net::Cancel;

/// 一个会话的撤掉重发：界面和会话的线程各拿一份（[`Clone`] 的是同一份）。
#[derive(Clone, Default)]
pub struct Supersede(Arc<Mutex<State>>);

#[derive(Default)]
struct State {
    /// 在路上的主请求的取消（断它的连接用）；没有在路上的是 `None`。
    armed: Option<Cancel>,
    /// 这一次已经回了内容。
    heard: bool,
    /// 这一次撤掉了。
    fired: bool,
}

impl Supersede {
    fn lock(&self) -> std::sync::MutexGuard<'_, State> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// 人说的一句落了盘：在路上的主请求还一个字没回的，撤掉它。交回撤没撤。
    pub fn fire(&self) -> bool {
        let mut st = self.lock();
        let Some(cancel) = st.armed.as_ref().filter(|_| !st.heard && !st.fired) else {
            return false;
        };
        cancel.sever();
        st.fired = true;
        true
    }

    /// 退回一句已经带上了的话（WD-1，项目主人 2026-12-04 定）：这一次请求还一个字没回（连思考都没有）的，先办 `undo`（日志里记
    /// 退回、拼请求时跳过它），再撤掉在路上的这一次，照新的日志重发（同 [`Supersede::fire`]，不算次数、不留记录）；已经回了字的不办，
    /// 交回假。看「还一个字没回」、办 `undo`、撤掉在同一把锁里：头一段先到的，退回不了；退回先办的，后到的内容一段都不交。两次请求
    /// 之间（撤掉以后还没重发、出错了等着再来）没有在路上的，办了 `undo` 就是：下一次照新的日志发。
    pub fn withdraw(&self, undo: impl FnOnce()) -> bool {
        let mut st = self.lock();
        if st.heard {
            return false;
        }
        undo();
        if let Some(cancel) = st.armed.as_ref().filter(|_| !st.fired) {
            cancel.sever();
            st.fired = true;
        }
        true
    }

    /// 要发一次主请求了（`cancel` 是这一轮的取消）。
    pub(super) fn arm(&self, cancel: &Cancel) {
        *self.lock() = State {
            armed: Some(cancel.clone()),
            heard: false,
            fired: false,
        };
    }

    /// 这一次回了头一段内容：交回这一段还要不要（已经撤掉了的不要）。
    pub(super) fn hear(&self) -> bool {
        let mut st = self.lock();
        if st.fired {
            return false;
        }
        st.heard = true;
        true
    }

    /// 这一次收完了：交回是不是撤掉了的（撤掉了的，断连接留下的记号一并清掉）。
    pub(super) fn disarm(&self) -> bool {
        let mut st = self.lock();
        let fired = st.fired;
        if let Some(cancel) = st.armed.take()
            && fired
        {
            cancel.mend();
        }
        *st = State::default();
        fired
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_a_request_that_heard_nothing_is_superseded() {
        let s = Supersede::default();
        let cancel = Cancel::new();
        assert!(!s.fire(), "没有在路上的请求");
        s.arm(&cancel);
        assert!(s.hear());
        assert!(!s.fire(), "已经回了字的不撤");
        assert!(!s.disarm());
        s.arm(&cancel);
        assert!(s.fire(), "一个字没回的撤");
        assert!(!s.fire(), "撤过的不再撤");
        assert!(!s.hear(), "撤掉以后到的内容不要");
        assert!(s.disarm());
        assert!(!cancel.is_cancelled(), "回合不算被打断");
        assert!(!s.fire(), "收完了不再撤");
    }

    #[test]
    fn words_are_withdrawn_only_before_the_first_piece() {
        let s = Supersede::default();
        let cancel = Cancel::new();
        let mut undone = 0;
        s.arm(&cancel);
        assert!(s.withdraw(|| undone += 1), "一个字没回的退得回");
        assert_eq!(undone, 1);
        assert!(!s.hear(), "退回以后到的内容不要");
        assert!(s.disarm(), "照撤掉重发收");
        assert!(!cancel.is_cancelled(), "回合不算被打断");
        assert!(
            s.withdraw(|| undone += 1),
            "两次请求之间：记下就是，下一次照新的日志发"
        );
        s.arm(&cancel);
        assert!(s.hear());
        assert!(!s.withdraw(|| undone += 1), "回了字的退不回");
        assert_eq!(undone, 2, "退不回的不办");
        assert!(!s.disarm());
    }
}
