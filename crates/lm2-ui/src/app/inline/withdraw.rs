//! shell 集成里 `Ctrl+C` 打断一轮时，AI 还没开始做事（正文一个字没出、一个工具没调，只在等模型、只在想也算）的：撤掉这一轮，
//! 这一句新开的会话连会话一起删掉（2026-12-02 帮手一百三十三，项目主人：「运行错命令，被发给了 shellhook 集成，然后我立马就
//! 中断了……会话列表就会出现那个消息新建的会话」）。
//!
//! 和全屏界面两下 `Esc` 的那条规矩（`app/keys.rs` 的 `esc`，2026-10-07 项目主人定）是同一条，走同一条路：「还没开始做事」照
//! `Transcript::untouched`（它里面是 `started_work`）认；发出去了、核心还没开轮的记成「开轮就打断」（`Starting::Stop`），轮一开
//! 由 `takeback.rs` 的 `stop_started_turn` 打断；打断以后等这一轮结束发撤销（日志里记 `revert`，`takeback.rs` 的 `takeback_on`）。
//! 和全屏不一样的只有一处：撤掉的那一句不放回输入框（shell 里输入框的字答完会写回命令行，人打错的命令就又回到了命令行上）。
//! 有排着的话、这一轮是排着的话开的，照原来的 `Ctrl+C` 办（排着的退回），同两下 `Esc` 只在没有排着的话时撤。
//!
//! 删会话走会话列表里删正在用的那个会话的那一条路（`sessions.rs` 的 `delete_current`）：先回到新会话（`Command::New`，引擎停下
//! 这个会话、放开锁），再交引擎删它的目录（`Command::Delete`，`engine/listing.rs` 的 `delete`，门铃一起收掉）。不弹「已删除」：
//! 人没有要删会话，只是打断了。

use ratatui::text::Line;

use super::super::App;
use super::super::takeback::Takeback;
use crate::core::Command;
use crate::transcript::{Entry, Kind, Starting};
use crate::ui::rows::{Ctx, entry_rows};

impl App {
    /// `Ctrl+C` 打断在回答的一轮，AI 还没开始做事：照两下 `Esc` 的那条规矩打断、等这一轮结束撤掉它（撤掉的那一句不放回输入框）。
    /// 交回是不是这种情形；不是的什么都不做，调的一方照原来的 `Ctrl+C` 办（[`App::interrupt_inline`]）。
    ///
    /// 判断就在这一刻做，照界面这时记下的正文：这时还没收到正文的字、工具的调用的，之后才到的也一起撤掉（不画出来，
    /// `shellhook/run/frame.rs`）。
    pub fn withdraw_untouched_inline(&mut self) -> bool {
        if self.switching() {
            return false;
        }
        let transcript = &mut self.talk.transcript;
        // 随请求发出、模型还没回字的也算排着的（QV-1：进了正文，`Ctrl+C` 照旧退回它）。
        let queued = transcript.holding();
        if queued || transcript.takeback().is_some() {
            return false;
        }
        if transcript.running.is_none() {
            // 发出去了、核心还没开轮：记下，轮一开就打断、撤掉（同两下 `Esc`）。
            if transcript.starting == Starting::No {
                return false;
            }
            transcript.starting = Starting::Stop;
            return true;
        }
        if transcript.untouched().is_none() {
            return false;
        }
        let session = transcript.session.clone();
        self.talk.takeback = Some(Takeback::Interrupting(session, Vec::new()));
        self.link.core.send(Command::Interrupt {
            send: true,
            carried: false,
        });
        true
    }

    /// 还在撤 [`App::withdraw_untouched_inline`] 定下的那一轮：在等开轮、等这一轮结束、等撤销成了。
    pub fn taking_back_inline(&self) -> bool {
        self.talk.takeback.is_some() || self.talk.transcript.starting == Starting::Stop
    }

    /// 撤销已经发出去了、在等它成。
    pub fn reverting_inline(&self) -> bool {
        matches!(self.talk.takeback, Some(Takeback::Reverting(..)))
    }

    /// 撤掉的那一句不放回输入框：开轮时（`stop_started_turn`）记下的那几句清掉。
    pub fn quiet_takeback_inline(&mut self) {
        if let Some(Takeback::Interrupting(_, back) | Takeback::Reverting(_, back)) =
            &mut self.talk.takeback
        {
            back.clear();
        }
    }

    /// 撤销成了（[`crate::core::Update::Undone`]，撤的是 [`App::withdraw_untouched_inline`] 定下的那一轮；调的一方在 `App::core`
    /// 办完它以后调）：撤销成了的回应照 `/undo` 把那一句放回了输入框（`app/undo.rs` 的 `undone`，框里空着才放），收回去，用
    /// `/restore` 收回的那一套（`input/recall.rs` 的 `take_back`，放回以后动过的不收）。`fresh` 是这一句新开了会话：删掉它。
    pub fn withdrawn_inline(&mut self, fresh: bool) {
        self.typing.input.take_back();
        if fresh {
            self.forget_session_inline();
        }
    }

    /// 删掉正在说话的会话（这一句新开的、撤掉了它唯一的一轮）：照 `/delete` 先回到新会话，再交引擎删它的目录，不弹提示。删不掉的
    /// （别的窗口这时开着它）照删会话的那一条路弹一句为什么。
    fn forget_session_inline(&mut self) {
        let Some(session) = self.talk.main_session() else {
            return;
        };
        self.new_session(None);
        self.link.core.send(Command::Delete(session));
    }

    /// 被打断的那一轮的收尾行（「已中断」）排成的行，内容宽 `width`：撤掉的那一轮藏起来了，它的收尾行跟着藏了，shell 里照现在
    /// 被打断时的样子另印这一行。
    pub fn interrupted_inline(&self, width: u16) -> Vec<Line<'static>> {
        let ctx = Ctx {
            config: &self.config,
            human: &self.link.human,
            indent: String::new(),
            width,
            hover: None,
            md: &self.media.md_cache,
            sessions: self.talk.recent.listed.as_deref().unwrap_or_default(),
            jobs: Some(&self.talk.jobs),
            addresses: true,
        };
        let done = Entry::new(u64::MAX, Kind::Done, self.config.text().interrupted.clone());
        entry_rows(0, &done, &ctx)
            .into_iter()
            .map(|row| row.line)
            .collect()
    }
}

#[cfg(test)]
#[path = "withdraw_tests.rs"]
mod tests;
