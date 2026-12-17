//! 问人的两种记录（阶段 3）：拼请求时不读（不是消息），重开会话时界面照它们画（旧程序是内核的
//! `tool.approval_requested`、`tool.approval_decided`、`question.asked`、`question.answered` 四种事件）。2026-12-14 起模型不再
//! 问人（CT-3b 删了 `ask_user`），程序不再写这两种记录，只有旧日志里有、搬旧数据（`lm2-migrate`）时照旧程序的事件写：读回时照原样
//! 显示，不能再答。
//!
//! - `ask`：问了。`id` 是调用编号；要人确认的另记种类 `hazard`（旧日志里才有：对方 agent 要的确认写 `agent`，2026-11-28 以前的
//!   日志里还有问过人的高危命令的种类，比如 `git_force_push`；2026-12-05 起不再问人确认，RM-1）、到点替人拒的时刻 `expires`（Unix 毫秒，一直等的不写），模型问人的两样都没有。
//! - `answer`：答了。确认的 `decision` 是 `once`（允许这一次）、`deny`（不允许，写了理由的另记 `reason`）、`expired`（到点
//!   替人拒）；提问的 `decision` 是 `answered`，`answers` 一道一项（`picked`、`text`、`notes`，没有的不写）。等的时候人又说了
//!   一句、打断了的不记 `answer`（结果那一条说了）。
//!
//! 模型问的几道题记在那一次 `ask_user` 调用的参数里（[`questions`] 照它读，界面照它写「你回答了 N 个问题」）。

use lm2_json::{Reader, Token};

use super::write::{at, record};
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

/// 旧日志里模型调过的问人工具的名字（CT-3b 删了这件工具）。
pub const ASK_USER: &str = "ask_user";

/// 旧日志里的一道题。
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Question {
    /// 顶上那一排标签里的短名字；可以不写。
    pub header: Option<String>,
    /// 问的话。
    pub question: String,
    /// 几个选项；也可以一个都没有。
    pub options: Vec<Choice>,
    /// 能不能多选。
    pub multiple: bool,
}

/// 一个选项。
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Choice {
    /// 一行标题。
    pub label: String,
    /// 一行说明；可以不写。
    pub description: Option<String>,
    /// 一段文字画；可以不写（旧内核的 `Choice::preview`）。
    pub preview: Option<String>,
}

/// 一道题的回答（`answer` 记录里的一项）。`picked`、`text` 都没有，就是这道没答。
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Response {
    /// 选了哪几项，写选项的标题。
    pub picked: Vec<String>,
    /// 人自己写的。
    pub text: Option<String>,
    /// 备注。
    pub notes: Option<String>,
}

/// 读旧日志里一次 `ask_user` 调用参数里的几道题（显示用）：读不懂的、一道都没有的是 `None`。当年参数不对的那一次没问人、没记
/// `ask`，读回时不会照它读，所以这里不再照旧程序的 serde 另查一遍。
pub fn questions(arguments: &str) -> Option<Vec<Question>> {
    let mut out = Vec::new();
    let mut src = arguments.as_bytes();
    let mut r = Reader::new(&mut src);
    r.object(&mut |k, r| {
        if k != "questions" {
            return r.skip();
        }
        r.array(&mut |r| {
            let mut q = Question::default();
            let mut asked = false;
            r.object(&mut |k, r| match k {
                "question" => {
                    asked = true;
                    r.string_into(&mut q.question)
                }
                "header" if r.peek()? == Some(Token::Str) => r.string().map(|h| q.header = Some(h)),
                "multiSelect" if matches!(r.peek()?, Some(Token::True | Token::False)) => {
                    r.bool().map(|b| q.multiple = b)
                }
                "options" if r.peek()? == Some(Token::BeginArray) => r.array(&mut |r| {
                    let mut choice = Choice::default();
                    r.object(&mut |k, r| match k {
                        "label" => r.string_into(&mut choice.label),
                        "description" if r.peek()? == Some(Token::Str) => {
                            r.string().map(|d| choice.description = Some(d))
                        }
                        "preview" if r.peek()? == Some(Token::Str) => {
                            r.string().map(|p| choice.preview = Some(p))
                        }
                        _ => r.skip(),
                    })?;
                    q.options.push(choice);
                    Ok(())
                }),
                _ => r.skip(),
            })?;
            if !asked {
                return Err(lm2_json::Error::Type {
                    at: r.offset(),
                    wanted: "a question",
                });
            }
            out.push(q);
            Ok(())
        })
    })
    .and_then(|()| r.finish())
    .ok()?;
    (!out.is_empty()).then_some(out)
}

#[cfg(test)]
mod tests {
    use super::super::read::{Kind, Record};
    use super::super::{is_message, mark_of};
    use super::{Response, answer, ask, questions};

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

    /// 旧日志里的题照调用参数读（原 `tools/ask_user.rs` 的 `questions_are_read_and_answers_written_one_per_line`、
    /// `previews_are_read_as_written` 里读题的几条断言，CT-3b 挪过来）。
    #[test]
    fn old_questions_are_read_from_the_call_arguments() {
        let asked = questions(
            r#"{"questions":[{"question":"用哪种颜色？","header":"颜色","options":[{"label":"紫色"},{"label":"绿色","description":"浅"}]},{"question":"叫什么？","multiSelect":false}]}"#,
        )
        .expect("读得懂");
        assert_eq!(asked.len(), 2);
        assert_eq!(asked[0].header.as_deref(), Some("颜色"));
        assert_eq!(asked[0].options[1].description.as_deref(), Some("浅"));
        assert!(asked[1].options.is_empty() && !asked[1].multiple);
        assert!(questions(r#"{"questions":[]}"#).is_none());
        assert!(questions("{}").is_none());
        let parsed = questions(
            r#"{"questions":[{"question":"用哪个？","options":[{"label":"甲","preview":"fn a() {}\n"},{"label":"乙"}]}]}"#,
        )
        .expect("读得懂");
        assert_eq!(parsed[0].options[0].preview.as_deref(), Some("fn a() {}\n"));
        assert_eq!(parsed[0].options[1].preview, None);
    }
}
