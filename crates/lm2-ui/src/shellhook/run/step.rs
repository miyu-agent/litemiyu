//! 办一件、跟到了结（旧程序 `cli/shellhook/inline.rs` 的 `Run` 的前一半）：开会话、说那一句（印回报的不说）、斜杠命令在 shell
//! 里另外办的几条、跟到了结、留着的时候等下一个前台。

use lm2_core::mpsc::{self, RecvTimeoutError};
use std::io::{self, Write};
use std::path::Path;
use std::time::Instant;

use super::super::Texts;
use super::super::paint;
use super::super::wire::ToFront;
use super::{Ask, BARRIER, BARRIER_LOOK, CLOSING, DRAWER_SETTLE, Run, SHELL_CHECK, sized};
use crate::app::inline::{Shown, Slash};
use crate::core::Command;

impl Run {
    /// 有计划地停下会话：日志落好盘、放锁，后台命令整组停掉。
    ///
    /// 被要求结束的（`SIGTERM`、终端关了的 `SIGHUP`）照收尾的总期限（`term/signals.rs`，1 秒），先上膛：再来一个直接退。
    #[optimize(size)]
    pub(super) fn close(&mut self) {
        let budget = match (self.quit, &self.signals) {
            (true, Some(signals)) => {
                signals.arm();
                crate::term::signals::quit_by()
            }
            _ => CLOSING,
        };
        let until = Instant::now() + budget;
        stall_for_tests(until);
        self.app.finish_writes(until);
        self.app.link.core.finish(until);
    }

    /// 了结了、要收尾了：请前台先把终端改回原样（说「办完了」，`front.rs` 的 `wait` 收到就还原），退出码等收完尾再交
    /// （[`Run::dismiss`]）。收尾的这几秒里 `Ctrl+C` 照常是信号（`run.rs` 的 `signals`），敲的字照常回显、留给 shell。
    #[optimize(size)]
    pub(super) fn let_go(&mut self, ask: &mut Ask) {
        drop(io::stdout().flush());
        drop(ToFront::Done.write(&mut ask.control));
    }

    /// 让前台走：说办完了、交退出码。写不进的（它已经不在了）没处可报。
    #[optimize(size)]
    pub(super) fn dismiss(&mut self, ask: &mut Ask, code: u8) {
        drop(io::stdout().flush());
        drop(ToFront::Done.write(&mut ask.control));
        drop(ToFront::Exit(code).write(&mut ask.control));
    }

    /// 留着：没有前台接着。引擎的消息照常办（后台任务的回报、循环到点开的一轮都在这时候来），等同一个终端的下一个
    /// 前台；交回它。没有要等的了、shell 不在了、引擎不在了，交回 `None`（该停下会话退出了）。
    ///
    /// 给了 `notify` 的（脚本接 `SIGUSR1`）：这期间正文里有了没印过的（后台任务结束的那一行、被叫醒开的一轮）、开了抽屉，
    /// 就放上那个标记、给 shell 发一次信号，等它跑 `shellhook report` 来接；没印过的还在的时候不退出。没给的发不了信号，
    /// 没印过的只能等下一句话来的时候一起印，没有要等的了照旧退出。
    ///
    /// 发信号以前核对那个进程号上的程序还接着它（`listens.rs`，2026-11-28 F4）：人 `exec` 换成了没装钩子的程序（`exec bash
    /// --norc`、`exec ssh`），它收到 `SIGUSR1` 会被结束。不接了的以后照没给 `notify` 办。
    #[optimize(size)]
    pub(super) fn detached(
        &mut self,
        shell: Option<i32>,
        mut notify: Option<&Path>,
    ) -> Option<Box<Ask>> {
        let shell = shell.and_then(rustix::process::Pid::from_raw);
        let identity = shell.map(crate::shellhook::listens::Identity::of);
        let mut notified = false;
        loop {
            let unseen = notify.is_some()
                && (self.app.last_entry_inline() > self.shown.unwrap_or(0)
                    || self.app.asking_inline());
            if let (true, false, Some(mark), Some(shell), Some(identity)) =
                (unseen, notified, notify, shell, identity.as_ref())
            {
                // 脚本留的记号（`ps` 问不出来时看它）在「有要印的」那个标记旁边：`<终端的记号>.listens`。
                let marker = mark.with_extension("listens");
                if !crate::shellhook::listens::still(shell, identity, Some(&marker)) {
                    notify = None;
                    continue;
                }
                notified = true;
                // 先放标记再发信号：脚本收到信号先看标记在不在。
                if lm2_core::private::write(mark, b"").is_ok() {
                    let _sent = rustix::process::kill_process(shell, rustix::process::Signal::USR1);
                }
            }
            if self.quit {
                return None;
            }
            if let Some(next) = self.next.take() {
                return Some(next);
            }
            // 没有要等的、也没有一轮在跑、没有等着印的：过一道栅栏还是这样，就不留了。
            if !unseen && !self.app.lingering_inline() && self.app.settled_inline(true) {
                let quiet =
                    self.barrier() && !self.app.lingering_inline() && self.app.settled_inline(true);
                match self.next.take() {
                    Some(next) => return Some(next),
                    None if quiet => return None,
                    None => {}
                }
            }
            match self.rx.recv_timeout(SHELL_CHECK) {
                Ok(message) => self.take(message),
                Err(RecvTimeoutError::Timeout) => {}
                Err(RecvTimeoutError::Disconnected) => return None,
            }
            self.app.tick();
            // shell 退出了（终端关了）：不留了。没有这个进程（`ESRCH`）才算不在。
            if shell.is_some_and(|shell| {
                rustix::process::test_kill_process(shell) == Err(rustix::io::Errno::SRCH)
            }) {
                return None;
            }
        }
    }

    /// 办一件：开会话（头一回）、说那一句（印回报的不说）、跟到了结、印完，交回退出码。
    #[optimize(size)]
    pub(super) fn go(&mut self, ask: &Ask, session: Option<String>, texts: &Texts<'_>) -> u8 {
        let (text, redo) = (ask.text.as_str(), ask.redo);
        self.size = sized(crate::term::terminal::size().ok(), self.size);
        (self.interrupted, self.failed, self.gone, self.unopened) = (false, false, false, false);
        (self.restored, self.asked) = (false, None);
        (self.fresh, self.withdrawing, self.withdrawn) = (false, None, false);
        self.results.clear();
        if ask.report {
            // 印回报：上一次印到的地方以后的都没印过。
            self.mark = (self.shown.unwrap_or(0), None);
            self.printed = 0;
            return self.follow(false, texts);
        }

        // 在 shell 里要另外办的几条斜杠命令。进全屏的那几条、`/loop` 还没有做，先照实说。
        let slash = self.app.slash_inline(text);
        let name = text.split_whitespace().next().unwrap_or_default();
        let told = match slash {
            Some(Slash::FullscreenOnly) => Some("shellhook.slash.fullscreen_only"),
            // `/config`、`/tui` 在开这一份状态以前就交给前台去起全屏界面了（[`fullscreen`]），到这里的是 `/files`、`/jump`。
            Some(Slash::Fullscreen) => Some("shellhook.slash.fullscreen"),
            // `/loop` 要这个进程留得下来才到得了点。
            Some(Slash::Loop) if self.wait_jobs => Some("shellhook.slash.loop"),
            Some(Slash::Loop | Slash::New) | None => None,
        };
        if let Some(key) = told {
            self.unopened = true;
            return self.told(&texts.say(key, &[("name", name)]));
        }
        if let Some(id) = session {
            self.app.open_session(id.clone());
            while self.app.opening_inline() && !self.stopping() {
                self.wait(None);
            }
            if self.app.talk.transcript.session.as_deref() != Some(id.as_str()) {
                // 开不了（开在别的窗口里、读不了）：原因在提示里。
                self.failed = true;
                self.unopened = true;
                return self.end();
            }
            // 人在两句话之间可能 `cd` 过：这一句在 shell 现在的目录里办。
            self.app.link.core.send(Command::Workspace);
        }
        let before = self.app.last_entry_inline();
        // 这一句要新开会话（AI 还没开始做事就被打断的，连会话一起删掉，`frame.rs` 的 `interrupt`）。
        self.fresh = self.app.talk.transcript.session.is_none();
        // `Ctrl+V` 贴进命令行的块：换回原文、带上附件（SP-1）。
        let draft = match &self.pasted {
            Some(store) => super::super::paste::take(store, text),
            None => crate::input::Draft::plain(text),
        };
        match redo {
            true => self.app.redo_inline(draft),
            false => self.app.say_inline(draft),
        }
        if slash == Some(Slash::New) {
            return self.told(&texts.get("shellhook.slash.new"));
        }
        let said = Some(self.app.last_entry_inline()).filter(|id| *id > before);
        // 留着的时候来的（后台任务结束的那一行、被叫醒开的一轮）还没印过：连同这一句的一起印。
        self.mark = (self.shown.take().unwrap_or(before).min(before), said);
        self.printed = 0;
        self.follow(said.is_none(), texts)
    }

    /// 跟到了结、印完，交回退出码。`command` 是这一件是斜杠命令（没有说出去的话）。
    #[optimize(size)]
    pub(super) fn follow(&mut self, command: bool, texts: &Texts<'_>) -> u8 {
        let mut current = self.app.talk.transcript.session.clone();
        let mut opened = false;
        // 斜杠命令换了模型、换了思考程度、换了会话的，收工时各留一行结果（坑 C3；思考程度的是 SH-6 补的，原来换了什么都不说）。
        let model = self.app.model_inline();
        let effort = command.then(|| self.app.effort_inline());
        let preset = command.then(|| self.app.preset_inline());
        loop {
            // 换了会话（`/sessions` 里选的另一个、`/new`）：补发来的旧正文不印，从这以后的才印。新开的会话刚拿到编号
            // （原来没有、也没有在开旧会话）不算换：它的正文就是这一句的回答。
            opened |= self.app.opening_inline();
            if !self.app.opening_inline() && self.app.talk.transcript.session != current {
                let fresh = current.is_none() && !opened;
                current = self.app.talk.transcript.session.clone();
                opened = false;
                if !fresh {
                    self.mark = (self.app.last_entry_inline(), None);
                    self.printed = 0;
                    if let Some(id) = &current {
                        let title = self.app.title_inline().unwrap_or_else(|| id.clone());
                        self.results
                            .push(texts.say("shellhook.slash.session", &[("title", &title)]));
                    }
                }
            }
            // 开着的旧会话还在收补发：不画（同全屏）。在撤 AI 还没开始做事就被打断的那一轮：也不画，打断以后才到的字、调用
            // 会跟着撤掉，印进滚动历史就收不回来了（`frame.rs` 的 `interrupt`）；撤成了的等收尾一起印（「已中断」在撤销说明前面）。
            if !self.app.opening_inline() && self.withdrawing.is_none() && !self.withdrawn {
                self.paint(false);
            }
            if self.stopping() {
                return self.end();
            }
            match self.app.panel_inline() {
                // 没有要选的：等引擎把这个面板要的交齐，整个印出来就完。
                Some(Shown::Printed) => {
                    self.barrier();
                    self.print_panel();
                    self.app.close_panel_inline();
                    continue;
                }
                Some(Shown::Picked) => {}
                None if !self.app.opening_inline()
                    && !self.app.picking_inline()
                    && self.settled() =>
                {
                    if let Some(now) = self
                        .app
                        .model_inline()
                        .filter(|now| command && current.is_some() && model.as_ref() != Some(now))
                    {
                        // 模型分级的一档照界面语言写（`@旗舰`，MP-1）。
                        let panel = &self.app.config.text().model_panel;
                        let name = crate::ui::model_list::tier_name(&now, panel).unwrap_or(now);
                        self.results
                            .push(texts.say("shellhook.slash.model", &[("name", &name)]));
                    }
                    if let Some(before) = &effort
                        && current.is_some()
                    {
                        let now = self.app.effort_inline();
                        if now != *before {
                            self.results
                                .push(texts.say("shellhook.slash.effort", &[("level", &now)]));
                        }
                    }
                    // 换了预设：留「已切换预设：名字」一句，正文那一行旁白、`s` 弹的提示都不另印（SH-6b）。
                    if let Some(before) = &preset
                        && let Some(now) = self.app.preset_inline()
                        && before.as_deref() != Some(now.as_str())
                    {
                        let key = match self.app.drop_preset_notice_inline(&now) {
                            true => "shellhook.slash.preset_default",
                            false => "shellhook.slash.preset",
                        };
                        self.results.push(texts.say(key, &[("name", &now)]));
                    }
                    return self.end();
                }
                None => {}
            }
            // 最晚到界面自己要醒的时刻（转圈、用时跳秒），和刚开的抽屉该画出来的时刻。
            let drawer = self
                .asked
                .map(|since| since + DRAWER_SETTLE)
                .filter(|due| *due > Instant::now());
            let until = [self.app.deadline(), drawer].into_iter().flatten().min();
            self.wait(until);
            self.app.tick();
            self.asked = match (self.app.asking_inline(), self.asked) {
                (true, since) => since.or(Some(Instant::now())),
                (false, _) => None,
            };
        }
    }

    /// 留一行结果就收工（斜杠命令办完了、办不了的说明）：前面空一行，和提示符那一行隔开。
    #[optimize(size)]
    pub(super) fn told(&mut self, line: &str) -> u8 {
        drop(
            self.painter
                .frame(&[String::new(), format!("  {line}")], &[], None),
        );
        self.end()
    }

    /// 不等了：前台不在了，或者按了第二下 `Ctrl+C`（坑 P15）。
    #[optimize(size)]
    pub(super) fn stopping(&self) -> bool {
        self.gone
    }

    /// 了结了没有：界面那一份状态说了结了，再过一道栅栏（引擎把交给它的都办完了，接着开的一轮不会还在路上）还是这样。
    #[optimize(size)]
    pub(super) fn settled(&mut self) -> bool {
        if !self.app.settled_inline(self.wait_jobs) {
            return false;
        }
        if !self.barrier() {
            return true;
        }
        self.app.settled_inline(self.wait_jobs)
            && self.app.panel_inline().is_none()
            && !self.app.opening_inline()
    }

    /// 过一道栅栏：等引擎把交给它的都办完，它这期间交来的都办掉。交回等到了没有（引擎不在了、太久的、等的时候前台不在了、
    /// 按了 `Ctrl+C` 不等了的是假）。
    ///
    /// 平常栅栏当场就回；引擎忙着（盘卡住）回得慢的，每 [`BARRIER_LOOK`] 把到了的按键、信号办掉一次：等的这几秒里 `Ctrl+C` 照常
    /// 有反应（2026-11-28 帮手八十二，原来最多 30 秒不理按键）。办的次序和栅栏回来以后再办一样，都是照到的先后。
    #[optimize(size)]
    pub(super) fn barrier(&mut self) -> bool {
        let (done, back) = mpsc::channel();
        self.app.link.core.send(Command::Barrier(done));
        let until = Instant::now() + BARRIER;
        loop {
            let left = until.saturating_duration_since(Instant::now());
            match back.recv_timeout(left.min(BARRIER_LOOK)) {
                Ok(()) => break,
                Err(RecvTimeoutError::Disconnected) => return false,
                Err(RecvTimeoutError::Timeout) => {
                    while let Ok(message) = self.rx.try_recv() {
                        self.take(message);
                    }
                    if left.is_zero() || self.stopping() {
                        return false;
                    }
                }
            }
        }
        while let Ok(message) = self.rx.try_recv() {
            self.take(message);
        }
        true
    }

    /// 没有要选的面板（`/help`、`/status`）：整个印进滚动历史，前面空一行。
    #[optimize(size)]
    pub(super) fn print_panel(&mut self) {
        let (width, _) = self.size;
        let Some(mut drawn) = self.app.panel_block_inline(width, u16::MAX) else {
            return;
        };
        let mut lines = vec![String::new()];
        lines.extend(paint::rendered(&mut drawn));
        drop(self.painter.frame(&lines, &[], None));
    }
}

/// 测试的口子（`crates/lm2/tests/pty/shellhook/closing.rs`）：设了 `LITEMIYU_TEST_CLOSE_STALL_MS` 的，收尾一开始先卡住这么久（最多
/// 到期限 `until`），演盘卡住时会话停不下来；测的是这几秒里 `Ctrl+C` 有反应、到点照退。没设的什么都不做。
#[optimize(size)]
fn stall_for_tests(until: Instant) {
    let Some(ms) = std::env::var("LITEMIYU_TEST_CLOSE_STALL_MS")
        .ok()
        .and_then(|ms| ms.trim().parse::<u64>().ok())
    else {
        return;
    };
    let stall = Instant::now() + std::time::Duration::from_millis(ms);
    std::thread::sleep(stall.min(until).saturating_duration_since(Instant::now()));
}
