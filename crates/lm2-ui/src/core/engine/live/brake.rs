//! 打断、全停（`Esc`、`Ctrl+C`、`/stop`）：不排在引擎线程的队里（2026-11-28 帮手七十五，审计清单甲 2）。
//!
//! 引擎线程只有一条，导出、读回、列会话、重认模型目录、等别的窗口放手、等会话线程收尾都在它上面一件件办；打断原来也排在
//! 它们后面，人按了 `Esc`，要等前面那件办完回合才停。现在引擎线程每办完一件就把这时打断该落到哪个会话上记在 [`Brake`] 里
//! （正在说话的，切进子会话时是那个子会话），界面线程发打断、全停时当场照它办：放下这一轮的取消记号（会话线程
//! 本来就在看它）、退回或清掉排着的话、叫醒在等人答的那一步，全停另交会话线程一件「收了尾交用了一条命令」。这几步原来就是
//! 在引擎线程上拿会话的那把锁办的，换到界面线程上办，先后不变。
//!
//! 还要经队列办的：`Ctrl+C`（排着的话退回来）照样再交一次给引擎线程，排在它前面、当时还没落盘的话落了盘以后也退回来；没处落
//! 的（还没开会话、看着的子会话停了、只读打开的）照旧交给引擎线程，由它照原来的样子回。

use super::{Ctx, Job, Live};
use crate::core::Command;
use lm2_core::mpsc;
use std::sync::{Arc, Mutex, Weak};

fn locked<T>(m: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    m.lock().unwrap_or_else(std::sync::PoisonError::into_inner)
}

impl Ctx {
    /// 全停（`/stop`）：排着的话留着不发（在日志里，下一轮跟着带上），这一轮打断；`wake` 是交给会话线程的那一头，收了尾交
    /// 「用了一条命令」。
    fn stop_now(&self, wake: &Mutex<Option<mpsc::Sender<Job>>>) {
        let mut shared = self.shared();
        shared.unheard.clear();
        shared.wakers.clear();
        shared.halt(false);
        super::super::asking::wake(&mut shared, false);
        drop(shared);
        // 会话关了的没处交。
        if let Some(jobs) = locked(wake).as_ref()
            && jobs.send(Job::Stop).is_err()
        {}
    }

    /// 打断这一轮。`send` 为真时排着的话接着发（这一轮收了尾，会话线程照它们开下一轮）；为假时（Ctrl+C）退回来。`carried`
    /// （只有 `Ctrl+Enter`）：被打断的那一次请求已经带上、还没回字的也算排着的；两下 `Esc` 不算，它们留在被打断的这一轮里
    /// （`docs/zh/guide/interface.md`「排着的话」）。
    fn interrupt_now(&self, send: bool, carried: bool) {
        let mut shared = self.shared();
        if !send {
            // 别的会话发来的不退回（不是你打的，WD-2）：留着，这一轮停下以后照常由它开下一轮。
            let (back, kept): (Vec<u64>, Vec<u64>) = std::mem::take(&mut shared.unheard)
                .into_iter()
                .partition(|&s| self.typed(s));
            shared.unheard = kept;
            // 一轮中途带上了、在路上的请求还一个字没回的一起退回（WD-1）；回了字的照旧不退。
            let sent: Vec<u64> = std::mem::take(&mut shared.sent)
                .into_iter()
                .filter(|&s| self.typed(s))
                .collect();
            let both: Vec<u64> = sent.iter().chain(&back).copied().collect();
            let supersede = shared.supersede.clone();
            if sent.is_empty() || !supersede.withdraw(|| self.withdraw(both)) {
                self.withdraw(back);
            }
        } else if carried {
            // `Ctrl+Enter`：已经被在路上的请求带上、这一次还一个字没回的话（`sent`）放回排着的（AF-4，2026-12-07 帮手一百四十六）。
            // 交这一句、发打断的两步之间，引擎可能已经把这一句落了盘、撤掉重发、带上了它（忙的机器上碰得到；打断在带上以前到的
            // 那一种见 `relay.rs` 的 `Event::Request`）：不放回的话这一轮收尾时 `sent` 清掉，不再开下一轮，这一句没人回应。
            let mut waiting = std::mem::take(&mut shared.sent);
            waiting.append(&mut shared.unheard);
            waiting.sort_unstable();
            waiting.dedup();
            shared.unheard = waiting;
        }
        shared.halt(false);
        super::super::asking::wake(&mut shared, false);
    }
}

impl Live {
    /// 全停（`/stop`，[`Ctx::stop_now`]）。
    pub fn stop(&self) {
        self.ctx.stop_now(&self.wake);
    }

    /// 打断这一轮（[`Ctx::interrupt_now`]）。
    pub fn interrupt(&self, send: bool, carried: bool) {
        self.ctx.interrupt_now(send, carried);
    }

    /// 打断该落到它身上时界面线程要的（[`Brake::aim`]）：不拿着它（会话关了就落空）。
    pub fn aim(&self) -> Aim {
        Aim {
            ctx: Arc::downgrade(&self.ctx),
            wake: Arc::downgrade(&self.wake),
        }
    }
}

/// 打断落到哪个会话上：会话共用的那一份、交给会话线程的那一头，都不拿着。
#[derive(Clone)]
pub struct Aim {
    ctx: Weak<Ctx>,
    wake: Weak<Mutex<Option<mpsc::Sender<Job>>>>,
}

/// 引擎线程记、界面线程用的「打断落到哪」。
#[derive(Default)]
pub struct Brake {
    aim: Mutex<Option<Aim>>,
}

impl Brake {
    /// 引擎线程办完一件：打断这时该落到 `aim` 上（没有会话、只读打开的、看着的子会话停了的是 `None`）。
    pub fn aim(&self, aim: Option<Aim>) {
        *locked(&self.aim) = aim;
    }

    /// 界面线程上当场办打断、全停：交回真的不用再交给引擎线程。别的命令、没处落的交回假。
    pub fn apply(&self, command: &Command) -> bool {
        if !matches!(command, Command::Interrupt { .. } | Command::Stop) {
            return false;
        }
        let Some(aim) = locked(&self.aim).clone() else {
            return false;
        };
        let (Some(ctx), Some(wake)) = (aim.ctx.upgrade(), aim.wake.upgrade()) else {
            return false;
        };
        match command {
            Command::Interrupt { send, carried } => {
                ctx.interrupt_now(*send, *carried);
                // `Ctrl+C`：再交给引擎线程，它前面那几句这时还没落盘的落了盘也退回来。
                *send
            }
            _ => {
                // 先停掉循环和挂着的到点继续（阶段 3 P6，同旧程序 LM-44），再打断这一轮。
                super::super::looping::stop(&ctx);
                ctx.stop_now(&wake);
                true
            }
        }
    }
}

impl super::super::Engine {
    /// 这时打断该落到哪（引擎线程每办完一件交给 [`Brake::aim`]）：切进了子会话的是它（停了、不在这个窗口里的没有），只读打开着
    /// 会话的没有，别的是正在说话的那个。
    pub(in crate::core::engine) fn aim(&self) -> Option<Aim> {
        match &self.viewing {
            Some((id, _)) => super::super::children::locked(&self.kids)
                .iter()
                .find(|k| &k.id == id)
                .and_then(|k| k.live.as_ref())
                .map(Live::aim),
            None if self.view.is_some() => None,
            None => self.live.as_ref().map(Live::aim),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::super::Ctx;
    use std::sync::Arc;

    #[test]
    fn words_carried_by_the_interrupted_request_still_get_a_turn_带上了的话打断以后照样开下一轮() {
        // 第 1 句开的这一轮；`Ctrl+Enter` 插的「顺便说说，中文结尾🙂」是第 3 句，已经被撤掉重发的那一次请求带上、还一个字没回
        // （`sent`）；第 4 句刚落盘、还没被带上（`unheard`）。这时打断到了：两句都留给下一轮（AF-4）。
        let session = lm2_core::store::create_memory("s1", std::path::Path::new("/"), "fake/m1");
        let deliver: crate::core::Deliver = Arc::new(|_| true);
        let root = crate::settings::test_root().join("interrupt-carried");
        let ctx = Ctx::for_tests(Arc::clone(session.log()), deliver, &root);
        let cancel = lm2_core::turn::Cancel::new();
        {
            let mut shared = ctx.shared();
            shared.cancel = Some(cancel.clone());
            shared.sent = vec![3];
            shared.unheard = vec![4];
        }
        ctx.interrupt_now(true, true);
        assert!(cancel.is_cancelled(), "这一轮打断了");
        let shared = ctx.shared();
        assert_eq!(shared.unheard, [3, 4], "带上了还没回字的和排着的都等下一轮");
        assert!(shared.sent.is_empty());
    }

    #[test]
    fn esc_esc_leaves_carried_words_in_the_interrupted_turn_两下esc带上了的话留在被打断的一轮() {
        // 两下 `Esc` 的规矩（`docs/zh/guide/interface.md`「排着的话」）：排着的话已经随请求发出、模型还没有回应时，这句话
        // 留在被打断的这一轮里，AI 不回应。`sent` 不动（收尾时清掉），只有还没被带上的第 4 句等下一轮。
        let session = lm2_core::store::create_memory("s1", std::path::Path::new("/"), "fake/m1");
        let deliver: crate::core::Deliver = Arc::new(|_| true);
        let root = crate::settings::test_root().join("interrupt-esc-esc");
        let ctx = Ctx::for_tests(Arc::clone(session.log()), deliver, &root);
        let cancel = lm2_core::turn::Cancel::new();
        {
            let mut shared = ctx.shared();
            shared.cancel = Some(cancel.clone());
            shared.sent = vec![3];
            shared.unheard = vec![4];
        }
        ctx.interrupt_now(true, false);
        assert!(cancel.is_cancelled(), "这一轮打断了");
        let shared = ctx.shared();
        assert_eq!(shared.unheard, [4], "带上了的不进下一轮");
        assert_eq!(shared.sent, [3], "照旧留在被打断的这一轮，收尾时清掉");
    }
}
