//! 测试里照事件的 JSON 造 [`super::event`] 的几样（旧内核这些类型派生了 `Deserialize`，界面的测试照事件的写法造它们）。只在
//! 测试里编：程序里这些是缝下面那一侧造好交来的，不读 JSON。规矩同 serde 的派生：缺了的 `Option` 当 `None`，带
//! `#[serde(default)]` 的当默认，不认得的格不管。

use super::event::{
    ApprovalDecided, ApprovalRequested, Choice, Decision, Question, QuestionAnswered,
    QuestionAsked, Response,
};
use crate::json::{Error, Fields, FromJson, Value, variant};
use crate::time::Timestamp;

impl FromJson for QuestionAsked {
    #[optimize(size)]
    fn from_json(value: Value) -> Result<Self, Error> {
        let mut f = Fields::of(value, "struct QuestionAsked")?;
        Ok(Self {
            call_id: f.take("call_id")?,
            questions: f.take("questions")?,
        })
    }
}

impl FromJson for Question {
    #[optimize(size)]
    fn from_json(value: Value) -> Result<Self, Error> {
        let mut f = Fields::of(value, "struct Question")?;
        Ok(Self {
            header: f.take("header")?,
            question: f.take("question")?,
            options: f.or_default("options")?,
            multiple: f.or_default("multiple")?,
        })
    }
}

impl FromJson for Choice {
    #[optimize(size)]
    fn from_json(value: Value) -> Result<Self, Error> {
        let mut f = Fields::of(value, "struct Choice")?;
        Ok(Self {
            label: f.take("label")?,
            description: f.take("description")?,
            preview: f.take("preview")?,
        })
    }
}

impl FromJson for QuestionAnswered {
    #[optimize(size)]
    fn from_json(value: Value) -> Result<Self, Error> {
        let mut f = Fields::of(value, "struct QuestionAnswered")?;
        Ok(Self {
            call_id: f.take("call_id")?,
            answers: f.take("answers")?,
        })
    }
}

impl FromJson for Response {
    #[optimize(size)]
    fn from_json(value: Value) -> Result<Self, Error> {
        let mut f = Fields::of(value, "struct Response")?;
        Ok(Self {
            picked: f.or_default("picked")?,
            text: f.take("text")?,
            notes: f.take("notes")?,
        })
    }
}

impl FromJson for ApprovalRequested {
    #[optimize(size)]
    fn from_json(value: Value) -> Result<Self, Error> {
        let mut f = Fields::of(value, "struct ApprovalRequested")?;
        let expires: Option<Value> = f.take("expires_at")?;
        Ok(Self {
            call_id: f.take("call_id")?,
            access: f.take("access")?,
            rule: f.take("rule")?,
            detail: f.take("detail")?,
            expires_at: match expires {
                None => None,
                Some(Value::String(text)) => Some(
                    text.parse::<Timestamp>()
                        .map_err(|e| Error::new(format!("expires_at: {e}")))?,
                ),
                Some(other) => Some(
                    other
                        .as_i64()
                        .and_then(Timestamp::from_unix_millis)
                        .ok_or_else(|| crate::json::wrong("a timestamp", &other))?,
                ),
            },
        })
    }
}

impl FromJson for ApprovalDecided {
    #[optimize(size)]
    fn from_json(value: Value) -> Result<Self, Error> {
        let mut f = Fields::of(value, "struct ApprovalDecided")?;
        Ok(Self {
            call_id: f.take("call_id")?,
            decision: f.take("decision")?,
            reason: f.take("reason")?,
        })
    }
}

impl FromJson for Decision {
    #[optimize(size)]
    fn from_json(value: Value) -> Result<Self, Error> {
        variant(
            value,
            &[
                ("once", Decision::Once),
                ("session", Decision::Session),
                ("workspace", Decision::Workspace),
                ("deny", Decision::Deny),
            ],
        )
    }
}
