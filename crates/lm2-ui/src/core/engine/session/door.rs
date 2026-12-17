//! 会话的通道（CT-1，`lm2_core::door`）：开门、闲着时办经通道排着的调用、人用 `!` 打的命令跑着时当场办。

use std::path::Path;
use std::sync::{Arc, PoisonError};

use lm2_core::bang;
use lm2_core::turn::{Cancel, inner};

use super::Owner;
use crate::core::engine::live::Job;
use crate::core::engine::looping::Slot;
use crate::core::engine::relay::inner_event;

/// 人用 `!` 打的命令里经通道来的调用：结果那几条和调用编号，等那一块落盘以后再写（[`inner::flush`]）。
pub(super) type Held = Vec<(Vec<u8>, String)>;

impl Owner {
    /// 开这个会话的通道：命令交进来一问时经 `wake` 叫醒会话线程。`wake` 是引擎线程收尾时清掉的那一格，门拿着它不拖住会话线程
    /// 收尾。
    pub(super) fn open_door(&mut self, wake: &Slot) {
        let wake = Arc::clone(wake);
        self.session.open_door(Arc::new(move || {
            let tx = wake.lock().unwrap_or_else(PoisonError::into_inner);
            if let Some(tx) = tx.as_ref() {
                let _ = tx.send(Job::Wake);
            }
        }));
    }

    /// 闲着时办掉经通道排着的调用（后台命令里发起的）。外层没有可打断的；命令那一头被杀时内层跟着停下。
    pub(super) fn serve_door(&mut self) {
        if self.session.door().is_some() {
            let cwd = self.ctx.cwd();
            let deliver = &self.ctx.deliver;
            inner::serve(
                &mut self.session,
                &self.conn,
                &cwd,
                &|| false,
                &mut |event| {
                    if let Some(push) = inner_event(&event, None, false) {
                        super::push(deliver, push);
                    }
                },
            );
        }
    }

    /// 跑人用 `!` 打的命令（[`bang::run`]，跑着时最近的输出照第 `seq` 句交给界面）：命令拿得到通道，跑着时经通道来的调用当场办，结果记在交回的 [`Held`] 里。
    pub(super) fn run_bang(
        &mut self,
        command: &str,
        (cwd, seq): (&Path, u64),
        cancel: &Cancel,
    ) -> (bang::Ran, Held) {
        let live = super::ops::shell_live(&self.ctx.deliver, seq);
        let vars = self.session.door().map(|d| d.vars("")).unwrap_or_default();
        let mut held = Held::new();
        let deliver = self.ctx.deliver.clone();
        let stop = || cancel.is_cancelled();
        let ran = {
            let lent = std::cell::RefCell::new((&mut self.session, &mut held));
            let conn = &self.conn;
            let serve = || {
                let mut lent = lent.borrow_mut();
                let (s, held) = &mut *lent;
                // 命令里办的挂到这一条命令下面（CT-1d）。
                let deliver = &deliver;
                let on = &mut |event: lm2_core::turn::Event<'_>| {
                    if let Some(push) = inner_event(&event, Some(seq), stop()) {
                        super::push(deliver, push);
                    }
                };
                inner::serve_held(s, (conn, cwd), &stop, on, held)
            };
            let inner = lm2_core::tools::Inner {
                vars: &vars,
                serve: Some(&serve),
            };
            bang::run(command, cwd, &stop, &live, inner)
        };
        (ran, held)
    }
}
