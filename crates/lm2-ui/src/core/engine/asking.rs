//! 提问接到全屏界面（阶段 3，清单 P8、P9）：会话线程跑一步以前，模型问人的题要人答（`lm2_core::turn::Gate`），这里推给界面开
//! 抽屉（[`Asking`]），会话线程停下等；人在抽屉里答的经引擎线程交过来（[`super::Engine::answer`]）。行为照旧程序的内核
//! （`kernel/session/question.rs`）：
//!
//! - 提问不限时；打断、全停、关掉会话的当场不等了（照「打断了」算）；等的时候人又说了一句：提问作废。
//! - 回答不在等的照 `not_asking` 拒（界面重新打开抽屉、弹一句）。
//!
//! 要人确认的一半（以前交给对方 agent 的回合里对方要的确认，到点替人拒）2026-12-05 随「把别的 agent 当模型」一起去掉了
//! （RM-1）。重开会话时照日志里的 `ask`、`answer` 推同样的几条（[`asked_questions`]、[`answered`]；旧日志里问过人的确认照
//! [`asked`]、[`decided_push`] 推，界面照旧写「不允许」那一行，`replay.rs`）。

use lm2_core::mpsc;
use std::sync::Arc;

use lm2_core::attach::{self, Source};
use lm2_core::tools::ask_user;
use lm2_core::turn::{Gate, Replied};

use super::live::{Ctx, Shared};
use super::{Engine, Push, Update, push};
use crate::compat::event as ev;
use crate::compat::event::{Answer, Decision};
use crate::compat::session::{Attach, AttachSource};
use crate::core::Asking;

/// 会话线程在等人答的那一次调用（放在 [`Shared`] 里）：引擎线程照它把回答交过去。
pub(super) struct Waiting {
    call: String,
    tx: mpsc::Sender<Reply>,
}

/// 抽屉里的回答贴的图（2026-11-28）：提问的一道一组（照题的先后）。读好、核对过了。
pub(crate) type Pictures = Vec<Vec<lm2_core::tools::Picture>>;

/// 交给等着的会话线程的。
enum Reply {
    Answer(Answer, Pictures),
    /// 人又说了一句。
    Voided,
    /// 打断、全停、关掉。
    Cancelled,
}

/// 不等了：`voided` 的是人又说了一句，不是的是打断、全停、关掉。没在等的不办。
pub(super) fn wake(shared: &mut Shared, voided: bool) {
    if let Some(waiting) = shared.waiting.take() {
        let reply = if voided {
            Reply::Voided
        } else {
            Reply::Cancelled
        };
        // 等的一头已经不等了（到点了）也无妨。
        if waiting.tx.send(reply).is_err() {}
    }
}

/// 人答了第 `call` 次调用（附的图 `images`）：对得上的交给等着的会话线程；对不上的交回原因码。
pub(super) fn hand(
    shared: &mut Shared,
    call: &str,
    (answer, images): (Answer, Pictures),
) -> Result<(), &'static str> {
    if !shared.waiting.as_ref().is_some_and(|w| w.call == call) {
        return Err("not_asking");
    }
    if let Some(waiting) = shared.waiting.take()
        && waiting.tx.send(Reply::Answer(answer, images)).is_err()
    {}
    Ok(())
}

impl Engine {
    /// 抽屉里答的（[`crate::core::Command::Answer`]）：贴的图先读好（有一张读不成的整份不交，照原因码报，界面重新打开抽屉），
    /// 交给问的那个会话（正在说话的、留在后台的）；对不上的照原因码报。这时的模型看不了图的照交，告诉人一声（同说一句话）。
    pub(super) fn answer(
        &self,
        session: &str,
        call: String,
        answer: Answer,
        images: Vec<Vec<Attach>>,
    ) {
        let images = match pictures(&images) {
            Ok(images) => images,
            Err(code) => {
                return self.report(Update::AnswerRefused {
                    call,
                    reason: Some(code.to_owned()),
                    message: code.to_owned(),
                });
            }
        };
        let sees = self.live.as_ref().is_none_or(|live| live.sees());
        if !sees && images.iter().any(|one| !one.is_empty()) {
            self.report(Update::ImagesUnseen);
        }
        let answer = (answer, images);
        let live = self
            .live
            .iter()
            .chain(&self.parked)
            .find(|l| l.id() == session);
        let handed = match live {
            Some(live) => live.answer(&call, answer),
            // 子代理问的（阶段 3 P1）。
            None => super::children::locked(&self.kids)
                .iter()
                .find(|k| k.id == session)
                .and_then(|k| k.live.as_ref())
                .map_or(Err("not_asking"), |live| live.answer(&call, answer)),
        };
        if let Err(reason) = handed {
            self.report(Update::AnswerRefused {
                call,
                reason: Some(reason.to_owned()),
                message: reason.to_owned(),
            });
        }
    }
}

/// 会话线程问人的那一头：一轮一个。
pub(super) struct UiGate {
    ctx: Arc<Ctx>,
}

impl UiGate {
    pub fn new(ctx: Arc<Ctx>) -> UiGate {
        UiGate { ctx }
    }

    /// 记下在等第 `call` 次调用：打断了、在停下的交回 `None`（不问）。和打断在同一把锁下看，打断不会漏掉它。
    fn wait_for(&self, call: &str) -> Option<mpsc::Receiver<Reply>> {
        let (tx, rx) = mpsc::channel();
        let mut shared = self.ctx.shared();
        let cancelled = shared.cancel.as_ref().is_none_or(|c| c.is_cancelled());
        if shared.closing || cancelled {
            return None;
        }
        shared.waiting = Some(Waiting {
            call: call.to_owned(),
            tx,
        });
        Some(rx)
    }

    fn push(&self, asking: Asking) {
        push(&self.ctx.deliver, Push::Asking(asking));
    }
}

impl Gate for UiGate {
    fn ask(&mut self, id: &str, questions: &[ask_user::Question]) -> Replied {
        let Some(rx) = self.wait_for(id) else {
            return Replied::Unanswerable;
        };
        self.push(asked_questions(id, questions));
        let replied = match rx.recv() {
            Ok(Reply::Answer(Answer::Questions(answers), images)) => {
                let mut images = images.into_iter();
                let answers = answers.into_iter().map(|a| from_ui(a, images.next()));
                Replied::Answers(answers.collect())
            }
            Ok(Reply::Voided) => Replied::Voided,
            _ => Replied::Unanswerable,
        };
        if let Replied::Answers(answers) = &replied {
            self.push(answered(id, answers));
        }
        replied
    }
}

/// 要人确认的那一条（`tool.approval_requested`）：只在读旧日志时推（要人确认的那一套 2026-12-05 去掉了，RM-1）。
pub(super) fn asked(id: &str, expires: Option<u64>) -> Asking {
    Asking::Approval(ev::ApprovalRequested {
        call_id: id.to_owned(),
        access: "execute".to_owned(),
        rule: None,
        detail: None,
        expires_at: expires
            .and_then(|ms| i64::try_from(ms).ok())
            .and_then(crate::time::Timestamp::from_unix_millis),
    })
}

/// 确认定了（`tool.approval_decided`）：同 [`asked`]，只在读旧日志时推。
pub(super) fn decided_push(id: &str, decision: Decision, reason: Option<String>) -> Asking {
    Asking::Decided(ev::ApprovalDecided {
        call_id: id.to_owned(),
        decision,
        reason,
    })
}

/// 问的几道题（`question.asked`）。
pub(super) fn asked_questions(id: &str, questions: &[ask_user::Question]) -> Asking {
    let questions = questions
        .iter()
        .map(|q| ev::Question {
            header: q.header.clone(),
            question: q.question.clone(),
            options: q
                .options
                .iter()
                .map(|c| ev::Choice {
                    label: c.label.clone(),
                    description: c.description.clone(),
                    preview: c.preview.clone(),
                })
                .collect(),
            multiple: q.multiple,
        })
        .collect();
    Asking::Asked(ev::QuestionAsked {
        call_id: id.to_owned(),
        questions,
    })
}

/// 答了（`question.answered`）。
pub(super) fn answered(id: &str, answers: &[ask_user::Response]) -> Asking {
    let answers = answers
        .iter()
        .map(|a| ev::Response {
            picked: a.picked.clone(),
            text: a.text.clone(),
            notes: a.notes.clone(),
        })
        .collect();
    Asking::Answered(ev::QuestionAnswered {
        call_id: id.to_owned(),
        answers,
    })
}

fn from_ui(r: ev::Response, images: Option<Vec<lm2_core::tools::Picture>>) -> ask_user::Response {
    ask_user::Response {
        picked: r.picked,
        text: r.text,
        notes: r.notes,
        images: images.unwrap_or_default(),
    }
}

/// 抽屉里贴的图读成交给工具结果的样子（[`lm2_core::attach::picture`]）：有一张不成的交回原因码（同说一句话附图的那几个）。
fn pictures(images: &[Vec<Attach>]) -> Result<Pictures, &'static str> {
    images
        .iter()
        .map(|one| {
            one.iter()
                .map(|image| {
                    let source = match &image.source {
                        AttachSource::File(path) => Source::File(path),
                        AttachSource::Held(bytes) => Source::Held(bytes),
                    };
                    attach::picture(&image.name, source).map_err(|e| e.code())
                })
                .collect()
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use lm2_core::mpsc;

    use super::super::live::Shared;
    use super::{Reply, Waiting, hand, wake};
    use crate::compat::event::Answer;

    /// 同旧内核的 `answer`：不在等的拒；对得上的交过去，交过的再答就不在等了。
    #[test]
    fn answers_are_checked_like_the_old_kernel() {
        let (tx, rx) = mpsc::channel();
        let mut shared = Shared {
            waiting: Some(Waiting {
                call: "c1".into(),
                tx,
            }),
            ..Shared::default()
        };
        let answer = || Answer::Questions(Vec::new());
        assert_eq!(
            hand(&mut shared, "c2", (answer(), Vec::new())),
            Err("not_asking")
        );
        assert!(rx.try_recv().is_err(), "拒了的不交");
        assert_eq!(hand(&mut shared, "c1", (answer(), Vec::new())), Ok(()));
        assert!(matches!(
            rx.try_recv(),
            Ok(Reply::Answer(Answer::Questions(_), _))
        ));
        assert_eq!(
            hand(&mut shared, "c1", (answer(), Vec::new())),
            Err("not_asking"),
            "交过了"
        );
        // 打断：在等的叫醒，没在等的不办。
        let (tx, rx) = mpsc::channel();
        shared.waiting = Some(Waiting {
            call: "c3".into(),
            tx,
        });
        wake(&mut shared, false);
        assert!(matches!(rx.try_recv(), Ok(Reply::Cancelled)));
        assert!(shared.waiting.is_none());
        wake(&mut shared, true);
    }
}
