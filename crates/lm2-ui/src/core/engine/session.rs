//! 会话线程（一个会话一条线程）：拥有会话（日志、`meta.json`、锁），照先后办引擎线程交来的事
//! （[`Job`]），跑回合、跑 `!` 命令；撤回、恢复、重做（`undo.rs`），清空、压缩、改名（`ops.rs`，阶段 2 块三）。回合交出的事经
//! [`Relay`] 当场变成推送交给界面。
//!
//! 记着的只有每一轮从日志的哪一行到哪一行（撤掉一轮用，T13）和还能恢复的那几次撤回，不另存对话：要的字都在日志里。

#[cfg(test)]
mod barrier_tests;
mod door;
mod ops;
mod point;
mod rest;
#[cfg(test)]
mod saved_tests;
mod switch;
mod undo;
#[cfg(any(target_os = "android", test))]
pub(crate) use undo::{earlier_in, trailing};

use lm2_core::mpsc;
use lm2_core::store::Session;
use lm2_core::turn::{self, Cancel, Conn, Limits};
use lm2_core::{bang, record, store};
use std::sync::Arc;

use super::live::{Ctx, Job};
use super::relay::Relay;
use super::{Push, Update, push};
use crate::core::ShellRan;

/// 这个窗口里跑过的一轮：编号（开它的那句话的序号）、从日志的哪一行到哪一行（半开），中间不归它的几行（这一轮最后一次请求以后
/// 才到、留给下一轮的话）、这几行记全了没有（重开以后从日志里认的没记全，`undo.rs` 的 `earlier`），整轮撤掉了没有。
struct Ran {
    id: u64,
    from: usize,
    to: usize,
    holes: Vec<usize>,
    known: bool,
    reverted: bool,
}

/// 会话线程拿着的。
pub(super) struct Owner {
    session: Session,
    conn: Conn,
    ctx: Arc<Ctx>,
    turns: Vec<Ran>,
    /// 还能恢复的几次撤回，照先后：撤的那一轮、跳过的几段（`/restore` 一次一次地从最近的恢复）。开了新的一轮、压缩、清空以后
    /// 恢复不了，清掉。打开旧会话时照日志末尾的几条撤回认（`undo.rs`）。
    undone: Vec<(u64, Vec<(usize, usize)>)>,
    /// `meta.json` 有要写的（跑过一轮、起了标题）：没有的退出时不写（不然切过去再切走，它就挪到「最近会话」最上面）。
    dirty: bool,
    /// 这时用的模型（配置里的那几样，阶段 2 块四）和备 `conn` 时缓存里模型目录是哪一代：一轮开始时目录换了
    /// （第一句话以后在后台取到了）照新目录重备一个（`switch.rs`）。测试里造的没有。
    model: Option<lm2_core::setup::Model>,
    stamp: Option<u64>,
    /// 叫醒自己的通道（循环补交时换上定时器用，阶段 3 P6）：测试里造的没有。
    wake: Option<super::looping::Slot>,
    /// 测试里演写 `meta.json` 慢：给了的，写以前先等它来一声（`session/saved_tests.rs`）。
    #[cfg(test)]
    hold: Option<lm2_core::mpsc::Receiver<()>>,
}

impl Owner {
    pub fn new(session: Session, conn: Conn, ctx: Arc<Ctx>) -> Owner {
        let undone = undo::trailing(&session);
        Owner {
            session,
            conn,
            ctx,
            turns: Vec::new(),
            undone,
            dirty: false,
            model: None,
            stamp: None,
            wake: None,
            #[cfg(test)]
            hold: None,
        }
    }

    /// 叫醒自己的通道（阶段 3 P6，`looping.rs`）。
    pub fn with_wake(mut self, wake: super::looping::Slot) -> Owner {
        self.open_door(&wake);
        self.wake = Some(wake);
        self
    }

    /// 记下这时用的模型（照它在目录换了时重备 `conn`）。
    pub fn with_model(mut self, model: lm2_core::setup::Model) -> Owner {
        self.stamp = switch::catalog_stamp(self.ctx.paths());
        self.model = Some(model);
        self
    }

    fn report(&self, update: Update) {
        if !(self.ctx.deliver)(update) {}
    }

    /// 一件件办，引擎线程放下发的一头（`/new`、退出）就收尾退出。
    pub fn run(mut self, inbox: &mpsc::Receiver<Job>) {
        // 还没回的栅栏：下面接着开的几轮都跑完才回（`Job::Barrier` 的说明），排着的一轮要等换模型办完才开的留到那时。
        let mut barriers = Vec::new();
        let mut next = None;
        while let Some(job) = next.take().or_else(|| inbox.recv().ok()) {
            match job {
                Job::Wake => {}
                Job::Say(text, images, pasted) => {
                    if let Err(message) = self.ctx.say_pasted(&text, &images, &pasted) {
                        self.report(Update::Unsent {
                            reason: None,
                            message,
                        });
                    }
                }
                Job::Shell(command) => self.turn(Some(&command)),
                Job::Stop => {
                    // 后台命令、子代理一并停掉（用户文档 `/stop` 一节，ST-1）。
                    self.ctx.stop_jobs();
                    push(&self.ctx.deliver, Push::CommandRan);
                }
                Job::Revert => self.revert(),
                Job::Title(title) => self.title(title),
                Job::Unrevert => self.unrevert(),
                Job::Redo(text) => self.after_held(|o| o.redo(text)),
                Job::Clear => self.after_held(Owner::clear),
                Job::Compact(asked) => self.after_held(|o| {
                    o.compact(asked.as_deref());
                }),
                Job::Configure(model) => self.switched(|o| o.configure(*model)),
                Job::Effort(level) => self.switched(|o| o.set_effort(level)),
                Job::Preset(to, default, how) => {
                    self.switched(|o| o.switch_preset(*to, default, how))
                }
                Job::Reconfigure => self.switched(Owner::reconfigured),
                // 栅栏等下面接着开的几轮都跑完才回（`Job::Barrier` 的说明）。
                Job::Barrier(done) => barriers.push(done),
                Job::Resume => {
                    let next = self.session.len() as u64 + 1;
                    self.turn_from(None, Some(next));
                }
                Job::Workspace(cwd) => {
                    let cwd = cwd.display().to_string();
                    if self.session.meta.cwd != cwd {
                        self.session.meta.cwd = cwd;
                        self.dirty = true;
                    }
                }
            }
            // 经通道排着的调用（CT-1）：闲着时办掉（后台命令里发起的）。
            self.serve_door();
            // 排着、还没被听到的话、会叫醒她的回报：一轮接一轮开，直到都被听到了。在停下的不开。还有交过来、没办完的换模型、换
            // 思考程度的先去办（收件箱里排在后面）：回答进行中换了模型、这一轮说完了才听到的插话，交给换过的模型、前面带模型那一行
            // （同发行版：换了的到回合开始的挂接点才交上，2026-11-28 帮手四十九）。
            let waiting = loop {
                let shared = self.ctx.shared();
                let due =
                    (!shared.unheard.is_empty() || !shared.wakers.is_empty()) && !shared.closing;
                if !due || shared.switching > 0 {
                    break due;
                }
                drop(shared);
                self.turn(None);
            };
            // 原来办到栅栏当场回，再开排着的一轮：叫醒她的回报落了盘、「看一眼」还在路上时过栅栏的一头看着什么都没有，shell
            // 集成就停下会话退出了，那一轮不开（2026-11-27 帮手四十六）。等的一头不等了的没处可回。
            if !waiting {
                for done in barriers.drain(..) {
                    let _ = done.send(());
                }
            }
            // 子代理压着的那一份（CT-21 甲法）：在跑的都没了、也没有叫醒它的，补交。
            if !waiting && let Some(role) = &self.ctx.role {
                role.flush(self.waiting());
            }
            // 闲下来了（阶段 3 P6）：撤回还能不能恢复记给到点的循环看；她自己定节奏的没定下一次的结束，欠着的补交。
            self.ctx.shared().undoable = !self.undone.is_empty();
            if let Some(wake) = &self.wake {
                super::looping::settled(&self.ctx, wake);
            }
            // 交给别的窗口了（阶段 3 P5）、报完了的子代理歇下了（`rest.rs`）：收尾退出，放开锁。
            let released = self.ctx.shared().released;
            if released || self.rest(inbox, &mut next) {
                break;
            }
        }
        // 有计划地停下：还在跑的后台命令各记一条 `restarted`，整组杀掉（阶段 3 P2，同旧程序）。
        if let Some(jobs) = self.session.jobs() {
            jobs.close();
        }
        // 订着等这个会话的各回一封「关了」（阶段 3 P3）。
        if let Some(desk) = self.session.desk() {
            desk.closed();
        }
        self.settle();
    }

    /// 办一件写日志的事（重做、清空、压缩）：引擎线程交它时记了一条还没落盘的（这时说的话交给会话线程照先后落），办完放下。
    fn after_held(&mut self, job: impl FnOnce(&mut Owner)) {
        job(self);
        let mut shared = self.ctx.shared();
        shared.deferred = shared.deferred.saturating_sub(1);
    }

    /// 办一件换模型、换思考程度的事（引擎线程交它时记了一件，`Live::hand_switch`）：办完放下，接着落等它的话。
    fn switched(&mut self, job: impl FnOnce(&mut Owner)) {
        job(self);
        let mut shared = self.ctx.shared();
        shared.switching = shared.switching.saturating_sub(1);
    }

    /// 跑一轮：`command` 给了的是人用 `!` 打的命令，先跑它、落盘，再交给模型；没给的照最早那句还没被听到的话开。
    fn turn(&mut self, command: Option<&str>) {
        self.turn_from(command, None);
    }

    /// 同 [`Owner::turn`]；给了 `resume` 的是接着做有计划地停下的那一轮（阶段 3 P5）：不照排着的话开，从日志的这一行起算这一轮。
    fn turn_from(&mut self, command: Option<&str>, resume: Option<u64>) {
        let cancel = Cancel::new();
        let trigger = {
            let mut shared = self.ctx.shared();
            if shared.closing {
                // 在停下的不跑：`!` 命令照「没跑」算（字已经在界面上，`/new`、退出以后不再看它）。
                if command.is_some() {
                    shared.deferred = shared.deferred.saturating_sub(1);
                }
                return;
            }
            shared.cancel = Some(cancel.clone());
            shared.model.clone_from(&self.model);
            match command {
                // 跑完才落盘：照现在日志的长度定它的序号（`!` 命令没落盘时，说的话都排在会话线程里，没有别人写日志）。
                Some(_) => self.session.len() as u64 + 1,
                None => match resume.or_else(|| super::live::first_due(&shared)) {
                    Some(seq) => seq,
                    None => {
                        shared.cancel = None;
                        return;
                    }
                },
            }
        };
        self.session.mark_busy(true);
        self.refresh_catalog();
        // 开了新的一轮：以前的撤回恢复不了了。
        self.undone.clear();
        self.ctx.shared().undoable = false;
        // 第一句话的开头当场记进 `meta.json`：这一轮还在跑就换走的会话，列表里也认得出它（T5）。
        if self.session.meta.preview.is_empty() {
            let _ = self.save();
        }
        let mut relay = Relay::new(Arc::clone(&self.ctx), cancel.clone()).opened_by(trigger);
        // 子代理的会话（阶段 3 P1）：一轮最多请求几次、这一轮最后说的话（向上回报照它）。
        let role = self.ctx.role.clone();
        if let Some(role) = &role {
            role.duty().started();
            // 报完了的又开了一轮（人切进去说话、它派的报回来叫醒了它，SA-1a）：父会话的任务表照在跑算、告诉界面。
            role.upstream
                .iter()
                .for_each(|u| u.jobs.agent_resumed(&u.job));
        }
        let limits = Limits {
            max_steps: role.as_ref().and_then(|r| r.steps),
            timeout: None,
        };
        if command.is_some() {
            push(&self.ctx.deliver, Push::UserMessage(trigger));
            push(&self.ctx.deliver, Push::ShellAsked(trigger));
        }
        push(&self.ctx.deliver, Push::TurnStarted(trigger, Some(trigger)));
        if command.is_none() && resume.is_none() {
            self.opening(trigger);
        }
        let shell = match command {
            Some(command) => self.bang(command, trigger, &cancel),
            None => Ok(()),
        };
        // 跑到回合那一步的，回合自己记收尾那一条（`turn::run`）。
        let mut ended = false;
        let outcome = match shell {
            Ok(()) if cancel.is_cancelled() => None,
            Ok(()) => Some({
                ended = true;
                // 一轮在跑时你又说了一句：在路上的请求还一个字没回的撤掉重发（`live/said.rs` 叫它）。
                self.conn.set_supersede(self.ctx.shared().supersede.clone());
                turn::run(
                    &mut self.session,
                    &self.conn,
                    &self.ctx.cwd(),
                    None,
                    &limits,
                    &cancel,
                    &mut |e| {
                        if let Some(role) = &role {
                            role.heard(&e);
                        }
                        relay.event_in(e, &self.conn);
                    },
                )
            }),
            Err(message) => Some(turn::Outcome {
                end: turn::End::Failed,
                failure: Some(turn::Failure {
                    class: "other",
                    detail: message,
                    wait_ms: None,
                }),
                text: String::new(),
                usage: record::Usage::default(),
                requests: 0,
                paused: false,
            }),
        };
        if !ended {
            // 没跑到回合（`!` 命令被打断、写不进去）：回合那一头没记收尾，这里记（重开时照它分开一轮轮）。
            let end = outcome.as_ref().map_or_else(
                || record::end("interrupted", None),
                lm2_core::turn::end_record,
            );
            if self.session.append(&end).is_err() {}
        }
        self.session.mark_busy(false);
        self.session.meta.turns += 1;
        self.dirty = true;
        let from = trigger as usize - 1;
        let to = self.session.len();
        let holes = {
            let mut shared = self.ctx.shared();
            shared.cancel = None;
            shared.sent.clear();
            // 开这一轮的那句一定算办过了（请求一次都没发出去的也是），不然一直开下去。
            shared.unheard.retain(|&s| s > trigger);
            shared.wakers.retain(|&s| s > trigger);
            shared
                .unheard
                .iter()
                .chain(shared.wakers.iter())
                .map(|&s| s as usize - 1)
                .filter(|&i| (from..to).contains(&i))
                .collect()
        };
        relay.end(outcome.as_ref());
        if let Some(role) = &role {
            let end = outcome.as_ref().map_or(turn::End::Interrupted, |o| o.end);
            // 排着的经通道来的调用先办掉（CT-3）：后台跑的 `tool agent` 这时才派得出去，才算在跑的子代理。
            self.serve_door();
            let scheduled = self.ctx.shared().looping.active();
            role.report_up(end, self.waiting(), scheduled);
        }
        // 闲下来了（阶段 3 P3）：订着等这个会话的各回一封「空了」，带最近那一轮最后一条有字的回答。
        let idle = {
            let shared = self.ctx.shared();
            shared.unheard.is_empty() && shared.wakers.is_empty()
        };
        if idle && let Some(desk) = self.session.desk() {
            desk.idle_with(|| lm2_core::jobs::peek(self.session.log()).reply);
        }
        self.turns.push(Ran {
            id: trigger,
            from,
            to,
            holes,
            known: true,
            reverted: false,
        });
        self.settle();
    }

    /// 这一轮由一句排着的、落盘时没查开回合那几块的开（回答进行中插的、回报叫醒的）：照这时的模型查一遍，要带的记一条
    /// （[`lm2_core::prompt::opened_record`]，同发行版每个回合开始的挂接点查一遍），拼请求时排在它前面。闲着说的那一句落盘时
    /// 查过，不再查（2026-11-28 帮手四十九）。
    fn opening(&mut self, trigger: u64) {
        let context = {
            let shared = self.ctx.shared();
            if shared.faced == trigger {
                return;
            }
            self.ctx.facts(&shared.now)
        };
        // 写不进去的这一轮照旧不带（日志写不进去时别处也会报错）。
        if let Some(context) = context
            && self
                .session
                .append(&lm2_core::prompt::opened_record(&context))
                .is_err()
        {}
    }

    /// 跑人用 `!` 打的命令，跑完的样子和输出拼成一块落盘（序号是 `seq`），交「跑完了」。命令里经通道来的调用当场办，结果在那一块
    /// 落盘以后接着写（那一块的行号是跑以前定的）。
    fn bang(&mut self, command: &str, seq: u64, cancel: &Cancel) -> Result<(), String> {
        let cwd = self.ctx.cwd();
        let (ran, held) = self.run_bang(command, (&cwd, seq), cancel);
        let block = bang::block(command, &ran);
        let written = {
            let mut shared = self.ctx.shared();
            if self.ctx.fresh() {
                shared.first = Some(command.to_owned());
            }
            let context = self.ctx.facts(&shared.now);
            let line = record::shell(&block, context.as_deref(), command, &ran);
            shared.deferred = shared.deferred.saturating_sub(1);
            self.session.append(&line)
        };
        lm2_core::turn::inner::flush(&self.session, held);
        written.map_err(|e| format!("session log not written: {e}"))?;
        push(
            &self.ctx.deliver,
            Push::ShellRan(ShellRan {
                message: seq,
                exit: ran.exit.map(i64::from),
                signal: ran.signal.map(i64::from),
                duration_ms: Some(ran.ms),
                text: ran.text,
                reason: ran.reason.map(str::to_owned),
            }),
        );
        Ok(())
    }

    /// 一轮收了尾、退出时：第一句话的开头记进 `meta.json`（没起标题的列表里照它写），写 `meta.json`。没有要写的不写
    /// （切过去又切走的会话不挪到「最近会话」最上面）。写不进去的下次照旧的列。日志不刷盘（2026-12-01 项目主人定）。
    fn settle(&mut self) {
        if self.save().is_err() {}
    }

    /// 同 [`Owner::settle`]，交回写的错（没有要写的是写好了）：一轮开始时记第一句话的开头、起标题也走这里。
    fn save(&mut self) -> std::io::Result<()> {
        if self.session.meta.preview.is_empty()
            && let Some(first) = self.ctx.shared().first.take()
        {
            self.session.meta.preview = store::preview(&first);
            self.dirty = true;
        }
        if !std::mem::take(&mut self.dirty) {
            return Ok(());
        }
        #[cfg(test)]
        if let Some(hold) = &self.hold
            && hold.recv().is_err()
        {}
        let saved = self.session.save_meta();
        // 写好了：界面重列「最近会话」（[`Update::Saved`]）。子代理的会话不列在那里，不发。
        if saved.is_ok() && self.ctx.role.is_none() {
            self.report(Update::Saved);
        }
        saved
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use lm2_core::openai::Reply;
    use lm2_core::record;
    use lm2_core::setup::{Model, Paths};
    use lm2_core::turn::Conn;

    use super::super::live::Ctx;
    use super::Owner;

    #[test]
    fn undo_after_reopening_finds_the_last_turn_not_yet_undone_in_the_log() {
        let root = std::path::PathBuf::from(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../target/lm2-test/earlier"
        ));
        let _ = std::fs::remove_dir_all(&root);
        let paths = Paths::under(&root);
        let model = Model {
            provider: "fake".into(),
            name: "m1".into(),
            base_url: "http://127.0.0.1:9".into(),
            ..Model::default()
        };
        let conn = Conn::new(&paths, &model).expect("备得好");
        let session = lm2_core::store::create(&paths.data, "s1", &root, "fake/m1").expect("建得了");
        let said = |text| record::user(text, None);
        let reply = || record::assistant(&Reply::default(), "fake/m1");
        for line in [
            said("一"),
            reply(),
            record::end("completed", None),
            said("二"),
            reply(),
            record::end("completed", None),
            record::revert(4, &[(3, 6)]),
        ] {
            session.append(&line).expect("写得进");
        }
        let deliver: crate::core::Deliver = Arc::new(|_| true);
        let ctx = Arc::new(Ctx::for_tests(Arc::clone(session.log()), deliver, &root));
        let owner = Owner::new(session, conn, ctx);
        let ran = owner.earlier().expect("认得出第一轮");
        assert_eq!((ran.id, ran.from, ran.to), (1, 0, 3), "撤过的第二轮跳过");
        drop(owner);
        let _ = std::fs::remove_dir_all(root);
    }
}
