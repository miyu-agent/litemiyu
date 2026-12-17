//! 读回的提问（`question.asked`、`question.answered`）读成写正文要的形状（CT-3b 起只有旧日志里有）。旧日志里问过人的确认定了的
//! 那一条（`tool.approval_decided`）读成 [`Decided`]，正文照它写「不允许」那一行（要人确认的那一套 2026-12-05 去掉了，RM-1）。

use crate::compat::event::{
    ApprovalDecided, Decision as Decided_, QuestionAnswered, QuestionAsked,
};
use crate::json::{Error, Fields, FromJson, Value};

/// `question.asked` 的 `body`。
#[derive(Debug, Clone)]
pub struct Asked {
    /// 这次调用的编号：作答照它交回去。
    pub call_id: String,
    /// 一道道题。
    pub questions: Vec<Question>,
}

/// 一道题（正文里写问题的原文，原文是空的写短名）。
#[derive(Debug, Clone)]
pub struct Question {
    /// 标签上写的短名。
    pub header: Option<String>,
    /// 问题。
    pub question: String,
}

/// `question.answered` 的 `body`。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Answered {
    /// 调用编号。
    pub call_id: String,
    /// 一道一个回答，照题的先后。
    pub answers: Vec<Answer>,
}

/// 一道题的回答：选了哪几项、自己写的话。
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Answer {
    /// 选中的选项的标题。
    pub picked: Vec<String>,
    /// 自己写的话（「其他」）。
    pub text: Option<String>,
    /// 补充的话（按 `n` 写的；核心 D-2 起有）。
    pub notes: Option<String>,
}

/// `tool.approval_decided` 的 `body`（旧日志里才有）。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Decided {
    /// 调用编号。
    pub call_id: String,
    /// 怎么定的。
    pub decision: Decision,
    /// 不允许时写的理由。
    pub reason: Option<String>,
}

/// 确认的几种回答（核心 D-1；「这个工作区都允许」核心还没有）。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Decision {
    /// 允许这一次。
    Once,
    /// 此目录不再询问（协议上叫 `session`，2026-10-20 项目主人改的叫法）。
    Session,
    /// 不允许。
    Deny,
}

impl Asked {
    /// 照会话推来的读。
    pub fn of(asked: &QuestionAsked) -> Self {
        Self {
            call_id: asked.call_id.to_string(),
            questions: asked
                .questions
                .iter()
                .map(|q| Question {
                    header: q.header.clone(),
                    question: q.question.clone(),
                })
                .collect(),
        }
    }
}

impl Answered {
    /// 照会话落了盘的回答读。
    pub fn of(answered: &QuestionAnswered) -> Self {
        Self {
            call_id: answered.call_id.to_string(),
            answers: answered
                .answers
                .iter()
                .map(|r| Answer {
                    picked: r.picked.clone(),
                    text: r.text.clone(),
                    notes: r.notes.clone(),
                })
                .collect(),
        }
    }
}

impl Decided {
    /// 照会话落了盘的决定读；界面不认的那一种（别处才有的「这个工作区都允许」）是 `None`。
    pub fn of(decided: &ApprovalDecided) -> Option<Self> {
        let decision = match decided.decision {
            Decided_::Once => Decision::Once,
            Decided_::Session => Decision::Session,
            Decided_::Deny => Decision::Deny,
            _ => return None,
        };
        Some(Self {
            call_id: decided.call_id.to_string(),
            decision,
            reason: decided.reason.clone(),
        })
    }
}

// 读法：同原来 serde 派生的——带 `#[serde(default)]` 的缺了当默认，别的缺了报错，不认得的格不管。

impl FromJson for Asked {
    fn from_json(value: Value) -> Result<Self, Error> {
        let mut f = Fields::of(value, "struct Asked")?;
        Ok(Self {
            call_id: f.take("call_id")?,
            questions: f.take("questions")?,
        })
    }
}

impl FromJson for Question {
    fn from_json(value: Value) -> Result<Self, Error> {
        let mut f = Fields::of(value, "struct Question")?;
        Ok(Self {
            header: f.or_default("header")?,
            question: f.take("question")?,
        })
    }
}

impl FromJson for Answered {
    fn from_json(value: Value) -> Result<Self, Error> {
        let mut f = Fields::of(value, "struct Answered")?;
        Ok(Self {
            call_id: f.take("call_id")?,
            answers: f.take("answers")?,
        })
    }
}

impl FromJson for Answer {
    fn from_json(value: Value) -> Result<Self, Error> {
        let mut f = Fields::of(value, "struct Answer")?;
        Ok(Self {
            picked: f.or_default("picked")?,
            text: f.or_default("text")?,
            notes: f.or_default("notes")?,
        })
    }
}

impl FromJson for Decided {
    fn from_json(value: Value) -> Result<Self, Error> {
        let mut f = Fields::of(value, "struct Decided")?;
        Ok(Self {
            call_id: f.take("call_id")?,
            decision: f.take("decision")?,
            reason: f.or_default("reason")?,
        })
    }
}

/// 原来的 `rename_all = "lowercase"`。
impl FromJson for Decision {
    fn from_json(value: Value) -> Result<Self, Error> {
        crate::json::variant(
            value,
            &[
                ("once", Self::Once),
                ("session", Self::Session),
                ("deny", Self::Deny),
            ],
        )
    }
}
