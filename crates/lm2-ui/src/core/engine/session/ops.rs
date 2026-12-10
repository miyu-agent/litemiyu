//! 清空、手动压缩、改名（`/clear`、`/compact`、`/rename 名字`，阶段 2 块三 T14、T15、T23；旧程序 `kernel/session/clear.rs`、
//! `manual.rs`）。清空、手动压缩各单开一轮（没有开它的话，编号是那一条标记的序号）：日志里记一条 `compact`（清空的
//! 摘要是空的）和收尾那一条，撤回能撤掉它们（`undo.rs`）。压缩的摘要请求在这条线程上发（回合那一套，`lm2_core::turn::compact`），
//! 进度经 [`Relay`] 交给界面。

use std::sync::Arc;

use lm2_core::record;
use lm2_core::turn::{self, Cancel, compact};

use super::super::relay::{Relay, call_error};
use super::super::{Push, Update, push};
use super::{Owner, Ran};
use crate::compat::event::Said;
use crate::core::{Compaction, EndReason};

/// 人用 `!` 跑的命令（序号是 `seq` 的那一句）跑着时，最近的输出交给界面（U-2）：那一条命令下面跟着刷新。
pub(super) fn shell_live(deliver: &super::super::Deliver, seq: u64) -> impl Fn(&str) + '_ {
    move |text| {
        push(
            deliver,
            Push::ShellLive {
                message: seq,
                text: text.to_owned(),
            },
        );
    }
}

impl Owner {
    /// 开一轮清空、压缩：下一行的序号就是这一轮的编号（引擎线程交这件事时说的话改交给这条线程，没有别人写日志）。
    fn open_turn(&mut self) -> u64 {
        let seq = self.session.len() as u64 + 1;
        self.undone.clear();
        push(&self.ctx.deliver, Push::TurnStarted(seq, None));
        seq
    }

    /// 收尾：记一条 `end`，交「一轮结束了」，记下这一轮从哪一行到哪一行。
    fn close_turn(&mut self, seq: u64, reason: EndReason) {
        let word = match reason {
            EndReason::Completed => "completed",
            EndReason::Interrupted => "interrupted",
            _ => "error",
        };
        // 写不进去的：重开时这一轮照没收尾画。
        let _ = self.session.append(&record::end(word, None));
        push(&self.ctx.deliver, Push::TurnEnded(reason));
        self.turns.push(Ran {
            id: seq,
            from: seq as usize - 1,
            to: self.session.len(),
            holes: Vec::new(),
            known: false,
            reverted: false,
        });
        self.dirty = true;
        self.settle();
    }

    /// 清空上下文：本来就是空的照 `nothing_to_clear` 拒。正文还在，请求从这里起只有以后的话（和环境说明）。
    pub(super) fn clear(&mut self) {
        if compact::context_empty(&self.session) {
            return self.refused("nothing_to_clear");
        }
        let upto = self.session.len();
        let seq = self.open_turn();
        let mark = record::compact(&record::Compaction {
            upto,
            trigger: "clear".to_owned(),
            ..record::Compaction::default()
        });
        if let Err(e) = self.session.append(&mark) {
            self.report(Update::Failed(format!("session log not written: {e}")));
            return self.close_turn(seq, EndReason::Error);
        }
        push(&self.ctx.deliver, Push::Compacted { clear: true });
        self.close_turn(seq, EndReason::Completed);
    }

    /// 现在就压缩（带着人附的要求）：没有能压的照 `nothing_to_compact` 拒；压的时候能打断（Esc、`/stop`）。交回压成了没有
    /// （「压缩并切换」照它定换不换，`switch.rs`）。
    pub(super) fn compact(&mut self, asked: Option<&str>) -> bool {
        if !compact::compactable(&self.session, &self.conn) {
            self.refused("nothing_to_compact");
            return false;
        }
        let cancel = Cancel::new();
        {
            // 交过来以后会话停下了（删掉、交给别的窗口）：不再发摘要请求，关会话的一头不用等它。
            let mut shared = self.ctx.shared();
            if shared.closing {
                return false;
            }
            shared.cancel = Some(cancel.clone());
        }
        self.session.mark_busy(true);
        let seq = self.open_turn();
        let mut relay = Relay::new(Arc::clone(&self.ctx), cancel.clone());
        let done = turn::compact_now(&mut self.session, &self.conn, &cancel, asked, &mut |e| {
            relay.event(e);
        });
        let compacted = done.is_ok();
        let reason = match done {
            Ok(_) => EndReason::Completed,
            Err(_) if cancel.is_cancelled() => EndReason::Interrupted,
            Err(f) => {
                push(
                    &self.ctx.deliver,
                    Push::Compaction(Compaction::Failed(call_error(&f))),
                );
                EndReason::Completed
            }
        };
        self.ctx.shared().cancel = None;
        self.session.mark_busy(false);
        self.close_turn(seq, reason);
        self.ctx.report_meter();
        compacted
    }

    /// 改名（`/rename 名字`）：空的是去掉。写进 `meta.json`，交新标题和「改好了」；写不进去的交「更改
    /// 标题失败」接写盘的错，标题留在手上、下一次收尾时再写（不丢）。办完放下引擎线程交它时记的那一件（`Shared::titles`）：
    /// 这以前换走的会话留在后台写完（磁盘卡住时紧接着的 `/new` 不等它，2026-11-30 帮手九十四）。
    pub(super) fn title(&mut self, title: String) {
        self.session.meta.title.clone_from(&title);
        self.ctx.shared().title.clone_from(&title);
        self.dirty = true;
        let saved = self.save();
        let named = (!title.is_empty()).then(|| title.clone());
        push(&self.ctx.deliver, Push::Title { title, named: true });
        match saved {
            Ok(()) => self.report(Update::Renamed(named)),
            Err(error) => {
                self.dirty = true;
                self.report(Update::RetitleFailed {
                    said: Said {
                        key: "core/sessions/retitle-failed".to_owned(),
                        fields: std::collections::BTreeMap::new(),
                    },
                    error: error.to_string(),
                });
            }
        }
        let mut shared = self.ctx.shared();
        shared.titles = shared.titles.saturating_sub(1);
    }

    fn refused(&self, reason: &str) {
        self.report(Update::Refused {
            reason: Some(reason.to_owned()),
            message: reason.to_owned(),
        });
    }
}
