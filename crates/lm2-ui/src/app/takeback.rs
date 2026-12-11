//! Ctrl+C 打断时退回排着的话（照 miyu-tui `app/takeback.rs`；蓝图 `tui.md`「按键」`Ctrl+C`，2026-09-30 项目主人定只退回
//! 排着的）：还排着的会话照常退回，推 `message.withdrawn`；这一轮是排着的话开的、她还没开口的，那几句已经发给模型、会话
//! 不退，打断以后等这一轮结束接着撤掉它（内核的 `Revert`，改过的文件不改回），照排着时的样子放回输入框。

use super::{App, paste};
use crate::core::{Command, Push, Update};
use crate::input::Draft;
use crate::transcript::{Returned, Starting};

/// 退回的那几句：话和它的粘贴块，`!` 打头的是话还是命令。
type Back = Vec<Returned>;

/// 退回走到哪一步。都记着是哪个会话打断的：正在看的换了（`/new`、切走了），那一轮的结束不会再从这里来，这件事作废，
/// 不拿别的回合当它（Miyu review A2，2026-10-11：原来留着，下一轮正常结束就被撤掉）。
#[derive(Debug, PartialEq)]
pub enum Takeback {
    /// 打断发出去了，等这一轮结束：哪个会话、那几句。
    Interrupting(Option<String>, Back),
    /// 撤销发出去了，等撤销成了：哪个会话、那几句。
    Reverting(Option<String>, Back),
}

impl Takeback {
    /// 哪个会话打断的。
    fn session(&self) -> Option<&str> {
        match self {
            Takeback::Interrupting(session, _) | Takeback::Reverting(session, _) => {
                session.as_deref()
            }
        }
    }
}

/// 收到一条消息以后做什么。
#[derive(Debug, PartialEq)]
enum Step {
    /// 接着等。
    Wait(Takeback),
    /// 这一轮结束了：发撤销，等它成。
    Revert(Takeback),
    /// 撤销成了：放回输入框。
    Return(Back),
    /// 作废。
    Drop,
}

/// 照消息定下一步；`viewing` 是正在看的会话。
fn step(taken: Takeback, update: &Update, viewing: Option<&str>) -> Step {
    if taken.session() != viewing {
        return Step::Drop;
    }
    match (taken, update) {
        (Takeback::Interrupting(session, back), Update::Push(Push::TurnEnded(_))) => {
            Step::Revert(Takeback::Reverting(session, back))
        }
        (Takeback::Reverting(_, back), Update::Undone { restore: false, .. }) => Step::Return(back),
        (Takeback::Reverting(..), Update::Refused { .. }) => Step::Drop,
        (kept, _) => Step::Wait(kept),
    }
}

/// 收这一条以前记着「开轮就打断」、这一条是开轮：要打断（「按键」`Esc`，2026-10-14 项目主人定）。
pub(super) fn stops_on_start(starting: Starting, update: &Update) -> bool {
    starting == Starting::Stop && matches!(update, Update::Push(Push::TurnStarted(..)))
}

impl App {
    /// Ctrl+C 打断（排着的退回）：这一轮是排着的话开的、她还没开口的，记下那几句，等结束了撤掉这一轮。
    pub(super) fn interrupt(&mut self) {
        let session = self.talk.transcript.session.clone();
        self.talk.takeback = self
            .talk
            .transcript
            .takeback()
            .map(|back| Takeback::Interrupting(session, back));
        self.link.core.send(Command::Interrupt {
            send: false,
            carried: false,
        });
    }

    /// 刚发出去一句：没在回答的，记下在等开轮（「按键」`Esc`，2026-10-14 项目主人定）；在回答的这一句是排着的，不算。
    pub(super) fn awaiting_turn(&mut self) {
        let transcript = &mut self.talk.transcript;
        if transcript.running.is_none() {
            transcript.starting = Starting::Waiting;
        }
    }

    /// 开轮以前按过两下 `Esc` 的，这一轮一开就打断：她还没开始做事，照「还没开口就打断」撤掉这一轮、那一句放回输入框
    /// （同 `keys.rs` 的 `esc`）。正文收了 `turn.started` 以后、[`stops_on_start`] 说要打断时调。
    pub(super) fn stop_started_turn(&mut self) {
        if let Some(back) = self.talk.transcript.untouched() {
            let session = self.talk.transcript.session.clone();
            self.talk.takeback = Some(Takeback::Interrupting(session, back));
        }
        self.link.core.send(Command::Interrupt {
            send: true,
            carried: false,
        });
    }

    /// 退回第 `row` 条排着队的话：她这一轮照跑，会话推 `message.withdrawn`，字照退回的那一套放回输入框（`put_returned`）。还没落盘、没有序号的不管（2026-10-22 项目主人：「不如直接点击那条消息撤回」）。
    pub(super) fn withdraw(&mut self, row: usize) {
        // 循环、定时触发交进来的（同叫醒她的回报，WD-1）、别的会话发来的（WD-2）退不回：点了不办。
        let entry = self
            .talk
            .transcript
            .queued()
            .nth(row)
            .filter(|e| e.withdrawable());
        if let Some(seq) = entry.and_then(|e| e.seq) {
            self.link.core.send(Command::Withdraw(Some(seq)));
        }
    }

    /// 正在看的会话推来的：这一轮结束了发撤销；撤销成了把那几句放回输入框；撤销被拒了、看的换了、断开了就算了。
    pub(super) fn takeback_on(&mut self, update: &Update) {
        let Some(taken) = self.talk.takeback.take() else {
            return;
        };
        match step(taken, update, self.talk.transcript.session.as_deref()) {
            Step::Wait(kept) => self.talk.takeback = Some(kept),
            Step::Revert(next) => {
                self.link.core.send(Command::Revert);
                self.talk.takeback = Some(next);
            }
            Step::Return(back) => self.put_returned(back),
            Step::Drop => {}
        }
    }

    /// 退回的话连同粘贴块放回输入框，一条之间空一行，接在已有的字前面（`tui.md`「输入框」第 8、11 条）。输入历史里
    /// 找得到的照发出去时的样子。
    pub(super) fn put_returned(&mut self, returned: Back) {
        let Some(words) = returned.first().map(|r| r.words) else {
            return;
        };
        let mut draft = Draft::default();
        for Returned { text, chips, .. } in returned {
            let sent = self.typing.input.sent_by_text(&text);
            let back = sent.unwrap_or_else(|| Draft::from_pasted(&text, &paste::pasted(chips)));
            draft.append(back, "\n\n");
        }
        if !self.typing.input.editor.is_empty() {
            draft.append(
                self.typing.input.as_typed(&self.typing.input.draft()),
                "\n\n",
            );
        }
        // 框里原来的字已经照记进输入历史的样子（跑命令的前面加 `!`）接在后面了：先回到平常，下面照头一句重新认（原来框里在跑命令
        // 的模式时一直留着，退回来的话再回车也照命令跑）。
        self.typing.input.leave_shell();
        self.typing.input.editor.set_draft(draft);
        // 退回来的是跑命令的（`!` 打头）：回到跑命令的模式（「人自己跑命令 `!`」第 2 条）。`!` 打头的话（粘进来照话发的，
        // [`Returned::words`]）照话放，同输入历史（2026-11-30 帮手九十七）。
        if !words {
            self.typing.input.absorb_bang();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{Step, Takeback, step, stops_on_start};
    use crate::core::{EndReason, Push, Update};
    use crate::transcript::{Returned, Starting};

    #[test]
    fn two_escapes_before_the_turn_starts_stop_it_when_it_starts() {
        // 2026-10-14 项目主人定：开轮以前按过两下 `Esc` 的，开轮那一条一到就打断；只是在等开轮的、别的推送都不打断。
        let started = Update::Push(Push::TurnStarted(3, None));
        assert!(stops_on_start(Starting::Stop, &started));
        assert!(!stops_on_start(Starting::Waiting, &started), "没按两下");
        assert!(!stops_on_start(Starting::No, &started));
        assert!(
            !stops_on_start(Starting::Stop, &Update::Push(Push::CommandRan)),
            "不是开轮"
        );
    }

    fn waiting(session: &str) -> Takeback {
        Takeback::Interrupting(
            Some(session.into()),
            vec![Returned {
                text: "排着的那句".into(),
                chips: Vec::new(),
                words: false,
            }],
        )
    }

    fn ended() -> Update {
        Update::Push(Push::TurnEnded(EndReason::Interrupted))
    }

    #[test]
    fn only_the_interrupted_session_ending_its_turn_is_reverted() {
        // review A2（2026-10-11）：打断以后马上 /new、切走，那一轮的结束推到了停放的会话；正在看的这一个下一轮结束时
        // 不能当成它撤掉。
        assert!(matches!(
            step(waiting("a"), &ended(), Some("a")),
            Step::Revert(_)
        ));
        assert_eq!(
            step(waiting("a"), &ended(), Some("b")),
            Step::Drop,
            "看的换了"
        );
        assert_eq!(
            step(waiting("a"), &ended(), None),
            Step::Drop,
            "/new 以后还没开会话"
        );
    }
}

#[cfg(test)]
#[path = "takeback_tests.rs"]
mod returned_tests;

#[cfg(test)]
#[path = "carried_tests.rs"]
mod carried_tests;
