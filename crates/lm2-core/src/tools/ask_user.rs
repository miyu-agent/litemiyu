//! `ask_user`（阶段 3，照 litemiyu `lm-engine/src/basesystem/ask_user.rs` 和内核的 `kernel/event/question.rs`）：模型干活中途问人
//! 一组题、等回答，回答成了这次调用的结果。参数照 Claude Code 的 AskUserQuestion，题数、选项数都不设上限。
//!
//! 谁来问人由回合的 [`crate::turn::Gate`] 定（ACP 转成编辑器里的表单）；没有人能答的，结果是「这里没有人可以回答」。
//!
//! 结果一道一行：`"<问的话>" = <回答>`，选了的照标题、逗号隔开，自己写的接在后面，备注写在括号里，没答的写没答；最后一行
//! 说照这些回答接着做。回答附了图的（全屏界面的抽屉里贴的，2026-11-28）照旧内核的施工 Q-A：那一道的回答后面接「附在下面几张」
//! （`attached.txt`），图照题目的先后跟在这条结果后面（[`Done::with_images`]，同 `read` 读到的图）。没附图的一个字节都不变。

use lm2_json::{Reader, Token};

use super::{Done, Picture, bad_args, failed, fill, ok, said};

/// 工具名。
pub const NAME: &str = "ask_user";

/// 一道题。人总能自己写，不用列成选项。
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
    /// 一行标题。同一道题里不重复，回答里写的就是它。
    pub label: String,
    /// 一行说明；可以不写。
    pub description: Option<String>,
    /// 一段文字画（代码片段、界面草图），抽屉里照等宽字画在选项旁边，原样交给界面、不解读；可以不写（旧内核的
    /// `Choice::preview`，施工 D-2）。
    pub preview: Option<String>,
}

/// 一道题的回答。`picked`、`text` 都没有，就是这道没答。
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Response {
    /// 选了哪几项，写选项的标题。
    pub picked: Vec<String>,
    /// 人自己写的。
    pub text: Option<String>,
    /// 备注。
    pub notes: Option<String>,
    /// 附的图（写的字、备注里贴的，照先后）：跟着结果交给模型，日志里记在那条工具结果上（`tool` 的 `images`），不记进 `answer`。
    pub images: Vec<Picture>,
}

/// 这一组回答对不对得上这组题（同旧内核的 `fits`）：一道一条，选的都是那道题的选项、不重复，单选的最多选一项。
pub fn fits(questions: &[Question], answers: &[Response]) -> bool {
    questions.len() == answers.len()
        && questions.iter().zip(answers).all(|(question, answer)| {
            let known = answer
                .picked
                .iter()
                .all(|label| question.options.iter().any(|choice| &choice.label == label));
            let distinct = answer
                .picked
                .iter()
                .enumerate()
                .all(|(k, label)| !answer.picked[..k].contains(label));
            known && distinct && (question.multiple || answer.picked.len() <= 1)
        })
}

/// 读参数里的几道题：读不懂的、一道都没有的交回该给模型的那一句。
///
/// # Errors
///
/// 参数不对（同其他工具的 `bad-args`）。
pub fn questions(arguments: &str) -> Result<Vec<Question>, Done> {
    // 先照旧程序的 serde 读一遍（C-8：选项缺 `label`、`header` 写成数这类，下面这一套读得过、旧程序报参数不对的）。
    if let Some(why) = super::common::serde_nested(arguments) {
        return Err(bad_args(&why));
    }
    let mut out = Vec::new();
    let mut src = arguments.as_bytes();
    let mut r = Reader::new(&mut src);
    let mut seen = false;
    let read = r
        .object(&mut |k, r| {
            if k != "questions" {
                return r.skip();
            }
            seen = true;
            r.array(&mut |r| {
                let mut q = Question::default();
                let mut asked = false;
                r.object(&mut |k, r| match k {
                    "question" => {
                        asked = true;
                        r.string_into(&mut q.question)
                    }
                    "header" if r.peek()? == Some(Token::Str) => {
                        r.string().map(|h| q.header = Some(h))
                    }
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
        .and_then(|()| r.finish());
    // 读不过的那一句照旧程序 serde 的说法、带位置（2026-11-28 帮手四十九，`common::Typed`）；serde 那一套读得过的照原来的说。
    let serde = || super::common::serde_nested(arguments);
    match read {
        Err(e) => Err(bad_args(&serde().unwrap_or_else(|| e.to_string()))),
        Ok(()) if !seen => Err(bad_args(
            &serde().unwrap_or_else(|| "missing field `questions`".to_owned()),
        )),
        Ok(()) if out.is_empty() => Err(bad_args("`questions` is empty")),
        Ok(()) => Ok(out),
    }
}

/// 没有人能答（没有问人的那一头）。
pub fn unattended() -> Done {
    failed(
        text!("ask_user/unattended.txt").to_owned(),
        said("ask_user/unattended", &[]),
    )
}

/// 答了：一道一行，最后一行说照这些回答接着做。回答比题少的（不该有，问人的那一头查过对得上）当没答。
pub fn answered(questions: &[Question], answers: &[Response]) -> Done {
    let no_answer = text!("ask_user/no-answer.txt");
    let mut out = String::new();
    for (k, question) in questions.iter().enumerate() {
        let answer = answers
            .get(k)
            .map_or_else(|| no_answer.to_owned(), response);
        out.push_str(&fill(
            text!("ask_user/answer.txt"),
            &[("question", &question.question), ("answer", &answer)],
        ));
        out.push('\n');
    }
    out.push_str(text!("ask_user/end.txt"));
    out.push('\n');
    let images = answers
        .iter()
        .flat_map(|a| a.images.iter().cloned())
        .collect();
    ok(out, said("ask_user/answered", &[])).with_images(images)
}

/// 一道的回答：选了的照标题、自己写的，逗号隔开；都没有的是没答；附了图的说几张；有备注的接在后面。
fn response(response: &Response) -> String {
    let mut parts: Vec<&str> = response.picked.iter().map(String::as_str).collect();
    if let Some(text) = response.text.as_deref() {
        parts.push(text);
    }
    let mut answer = match (parts.is_empty(), response.images.is_empty()) {
        (true, true) => text!("ask_user/no-answer.txt").to_owned(),
        _ => parts.join(", "),
    };
    // 附了图的接「附在下面几张」；只附了图、没写字的去掉打头的空格（同旧内核）。
    if !response.images.is_empty() {
        let count = response.images.len().to_string();
        let attached = fill(text!("ask_user/attached.txt"), &[("count", &count)]);
        answer.push_str(match answer.is_empty() {
            true => attached.trim_start(),
            false => &attached,
        });
    }
    if let Some(notes) = response.notes.as_deref() {
        answer.push_str(&fill(text!("ask_user/note.txt"), &[("notes", notes)]));
    }
    answer
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn questions_are_read_and_answers_written_one_per_line() {
        let asked = questions(
            r#"{"questions":[{"question":"用哪种颜色？","header":"颜色","options":[{"label":"紫色"},{"label":"绿色","description":"浅"}]},{"question":"叫什么？","multiSelect":false}]}"#,
        )
        .unwrap_or_else(|_| panic!("读得懂"));
        assert_eq!(asked.len(), 2);
        assert_eq!(asked[0].header.as_deref(), Some("颜色"));
        assert_eq!(asked[0].options[1].description.as_deref(), Some("浅"));
        assert!(asked[1].options.is_empty() && !asked[1].multiple);
        let answers = [
            Response {
                picked: vec!["紫色".into()],
                ..Response::default()
            },
            Response::default(),
        ];
        assert!(fits(&asked, &answers));
        let done = answered(&asked, &answers);
        assert!(done.ok);
        assert_eq!(
            done.output,
            "\"用哪种颜色？\" = 紫色\n\"叫什么？\" = (no answer)\nGo on with these answers in mind.\n"
        );
        // 单选的选了两项、选了不是选项的：对不上。
        let two = Response {
            picked: vec!["紫色".into(), "绿色".into()],
            ..Response::default()
        };
        assert!(!fits(&asked, &[two, Response::default()]));
        assert!(questions(r#"{"questions":[]}"#).is_err());
        assert!(questions("{}").is_err());
        assert!(!unattended().ok);
    }

    /// 回答附了图（2026-11-28，照旧内核施工 Q-A 的写法）：那一道接「附在下面几张」，图照题的先后跟在结果后面；只附了图、没写字的
    /// 去掉打头的空格；没附图的和原来一样。
    #[test]
    fn attached_images_are_counted_in_the_answer_and_follow_the_result() {
        let asked = questions(r#"{"questions":[{"question":"哪里坏了？"},{"question":"还有吗？"},{"question":"颜色？"}]}"#)
            .unwrap_or_else(|_| panic!("读得懂"));
        let picture = |w| Picture {
            bytes: vec![1, 2, 3],
            media_type: "image/png".into(),
            width: w,
            height: 1,
        };
        let answers = [
            Response {
                text: Some("看 [图片 1]".into()),
                notes: Some("还有 [图片 2]".into()),
                images: vec![picture(1), picture(2)],
                ..Response::default()
            },
            Response {
                images: vec![picture(3)],
                ..Response::default()
            },
            Response {
                picked: vec!["紫色".into()],
                ..Response::default()
            },
        ];
        let done = answered(&asked, &answers);
        assert_eq!(
            done.output,
            "\"哪里坏了？\" = 看 [图片 1] (attached below: 2) (note: 还有 [图片 2])\n\"还有吗？\" = (attached below: 1)\n\"颜色？\" = 紫色\nGo on with these answers in mind.\n"
        );
        let widths: Vec<u32> = done.images().iter().map(|p| p.width).collect();
        assert_eq!(widths, [1, 2, 3], "照题的先后");
    }

    /// 选项的 `preview` 读得进、原样交给界面，没写的是没有（照旧内核 `question/tests.rs` 的
    /// `previews_and_notes_round_trip_and_old_lines_still_read` 前两条断言）。
    #[test]
    fn previews_are_read_as_written() {
        let parsed = questions(
            r#"{"questions":[{"question":"用哪个？","options":[{"label":"甲","preview":"fn a() {}\n"},{"label":"乙"}]}]}"#,
        )
        .unwrap_or_else(|_| panic!("读得懂"));
        assert_eq!(parsed[0].options[0].preview.as_deref(), Some("fn a() {}\n"));
        assert_eq!(parsed[0].options[1].preview, None);
    }
}
