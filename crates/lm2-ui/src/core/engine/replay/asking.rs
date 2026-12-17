//! 日志里问人的两种记录（`ask`、`answer`，阶段 3）读回成推送：答了的在答的那一条推「问了」（钟拨回问的时刻）和「定了」「答了」，
//! 界面照它写「不允许」那一行（旧日志里问过人的确认，2026-12-05 起不再问人确认，RM-1）、「你回答了 N 个问题」，等的那一段不算进
//! 用时；那一步有了结果还没答的（人又说了一句、打断了）、到最后还没答的什么都不推。2026-12-14 起模型不再问人（CT-3b 删了
//! `ask_user`），这两种记录只有旧日志里有：照原样显示，不开抽屉、不能再答。

use lm2_core::record::read::Record;
use lm2_core::record::{ASK_USER, Question, Response};

use crate::compat::event::{self as ev, Decision};
use crate::core::{Asking, Push};

/// 读到哪了。
#[derive(Default)]
pub(super) struct Asks {
    /// 回答里调 `ask_user` 的那几次：调用编号、参数（读到「问了」时照它读题）。
    calls: Vec<(String, String)>,
    /// 问了、还没答的：调用编号、问的时刻、「问了」那一条。
    open: Vec<(String, Option<u64>, Push)>,
}

impl Asks {
    /// 一次回答：记下调 `ask_user` 的几次。
    pub fn calls(&mut self, rec: &Record) {
        let asking = rec.calls.iter().filter(|c| c.name == ASK_USER);
        self.calls
            .extend(asking.map(|c| (c.id.clone(), c.args.clone())));
    }

    /// 问了：要人确认的（旧日志里才有）照记下的时刻写；模型问人的照那一次调用的参数读题（读不到的不推）。
    pub fn ask(&mut self, rec: &Record) {
        let asking = if rec.hazard.is_empty() {
            let Some(at) = self.calls.iter().position(|(id, _)| *id == rec.id) else {
                return;
            };
            let (_, args) = self.calls.swap_remove(at);
            let Some(questions) = lm2_core::record::questions(&args) else {
                return;
            };
            asked_questions(&rec.id, &questions)
        } else {
            // 旧日志里问过人的确认：2026-11-28 以前问过人的高危命令、以前对方 agent 要的确认（`hazard` 是 `agent`，RM-1 去掉了
            // 这个功能）一样读回：问了、定了照旧推，界面不开抽屉，不允许的照旧写那一行。
            asked(&rec.id, rec.expires)
        };
        self.open
            .push((rec.id.clone(), rec.at, Push::Asking(asking)));
    }

    /// 答了：交回问的时刻、「问了」那一条、「定了」「答了」那一条；没问过的（读回从半道读起）没有。
    pub fn answer(&mut self, rec: &Record) -> Option<(Option<u64>, Push, Push)> {
        let at = self.open.iter().position(|(id, ..)| *id == rec.id)?;
        let (id, when, asked) = self.open.remove(at);
        let reason = Some(rec.reason.clone()).filter(|r| !r.trim().is_empty());
        let reply = match rec.decision.as_str() {
            "answered" => answered(&id, &rec.answers),
            "once" => decided_push(&id, Decision::Once, None),
            _ => decided_push(&id, Decision::Deny, reason),
        };
        Some((when, asked, Push::Asking(reply)))
    }

    /// 那一步有了结果：还没答的不再等。
    pub fn settle(&mut self, id: &str) {
        self.open.retain(|(open, ..)| open != id);
        self.calls.retain(|(call, _)| call != id);
    }
}

/// 要人确认的那一条（`tool.approval_requested`）：只在读旧日志时推（要人确认的那一套 2026-12-05 去掉了，RM-1）。
fn asked(id: &str, expires: Option<u64>) -> Asking {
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
fn decided_push(id: &str, decision: Decision, reason: Option<String>) -> Asking {
    Asking::Decided(ev::ApprovalDecided {
        call_id: id.to_owned(),
        decision,
        reason,
    })
}

/// 问的几道题（`question.asked`）。
fn asked_questions(id: &str, questions: &[Question]) -> Asking {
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
fn answered(id: &str, answers: &[Response]) -> Asking {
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
