//! 问人的两种记录（阶段 3，[`crate::turn::Gate`]）：拼请求时不读（不是消息），重开会话时界面照它们画（旧程序是内核的
//! `tool.approval_requested`、`tool.approval_decided`、`question.asked`、`question.answered` 四种事件）。
//!
//! - `ask`：问了。`id` 是调用编号；要人确认的另记种类 `hazard`（旧日志里才有：对方 agent 要的确认写 `agent`，2026-11-28 以前的
//!   日志里还有问过人的高危命令的种类，比如 `git_force_push`；2026-12-05 起不再问人确认，RM-1）、到点替人拒的时刻 `expires`（Unix 毫秒，一直等的不写），模型问人的两样都没有。
//! - `answer`：答了。确认的 `decision` 是 `once`（允许这一次）、`deny`（不允许，写了理由的另记 `reason`）、`expired`（到点
//!   替人拒）；提问的 `decision` 是 `answered`，`answers` 一道一项（`picked`、`text`、`notes`，没有的不写）。等的时候人又说了
//!   一句、打断了的不记 `answer`（结果那一条说了）。

use super::write::{at, record};
use crate::tools::ask_user::Response;

/// 问了：要人确认的带 `hazard`、`expires`（RM-1 以后程序里不再问人确认，只有测试拿它造旧日志时带）。
pub fn ask(id: &str, hazard: Option<&str>, expires: Option<u64>) -> Vec<u8> {
    record(&mut |w| {
        w.begin_object()?;
        w.key("k")?;
        w.string("ask")?;
        w.key("id")?;
        w.string(id)?;
        if let Some(hazard) = hazard {
            w.key("hazard")?;
            w.string(hazard)?;
        }
        if let Some(expires) = expires {
            w.key("expires")?;
            w.u64(expires)?;
        }
        at(w)?;
        w.end_object()
    })
}

/// 答了：`decision`、不允许时的理由；提问的回答。
pub fn answer(
    id: &str,
    decision: &str,
    reason: Option<&str>,
    answers: Option<&[Response]>,
) -> Vec<u8> {
    record(&mut |w| {
        w.begin_object()?;
        w.key("k")?;
        w.string("answer")?;
        w.key("id")?;
        w.string(id)?;
        w.key("decision")?;
        w.string(decision)?;
        if let Some(reason) = reason {
            w.key("reason")?;
            w.string(reason)?;
        }
        if let Some(answers) = answers {
            w.key("answers")?;
            w.begin_array()?;
            for a in answers {
                w.begin_object()?;
                w.key("picked")?;
                w.begin_array()?;
                for label in &a.picked {
                    w.string(label)?;
                }
                w.end_array()?;
                for (key, value) in [("text", &a.text), ("notes", &a.notes)] {
                    if let Some(value) = value {
                        w.key(key)?;
                        w.string(value)?;
                    }
                }
                w.end_object()?;
            }
            w.end_array()?;
        }
        at(w)?;
        w.end_object()
    })
}

#[cfg(test)]
mod tests {
    use super::super::read::{Kind, Record};
    use super::super::{is_message, mark_of};
    use super::{answer, ask};
    use crate::tools::ask_user::Response;

    #[test]
    fn asks_and_answers_read_back_and_are_not_messages() {
        let asked = ask("c1", Some("git_force_push"), Some(1_800_000_300_000));
        assert!(!is_message(&asked) && mark_of(&asked).is_none());
        let rec = Record::parse(&asked, false).expect("读得懂");
        assert_eq!(rec.kind, Kind::Ask);
        assert_eq!(
            (rec.id.as_str(), rec.hazard.as_str()),
            ("c1", "git_force_push")
        );
        assert_eq!(rec.expires, Some(1_800_000_300_000));
        let denied =
            Record::parse(&answer("c1", "deny", Some("先别推"), None), false).expect("读得懂");
        assert_eq!(denied.kind, Kind::Answer);
        assert_eq!(
            (denied.decision.as_str(), denied.reason.as_str()),
            ("deny", "先别推")
        );
        let answers = [
            Response {
                picked: vec!["紫色".into()],
                notes: Some("深一点".into()),
                ..Response::default()
            },
            Response::default(),
        ];
        let line = answer("c2", "answered", None, Some(&answers));
        let rec = Record::parse(&line, false).expect("读得懂");
        assert_eq!(rec.answers, answers);
        assert!(
            Record::parse(&ask("c2", None, None), false)
                .expect("读得懂")
                .hazard
                .is_empty()
        );
    }
}
