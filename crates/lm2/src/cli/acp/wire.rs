//! 回合交出的事换成 `session/update`（照 litemiyu `cli/acp/session.rs` 的 `Wire`），和问人的那一头（[`Asker`]，回合的
//! [`turn::Gate`]：模型问人的题转成 `elicitation/create` 的表单）。以前对方 agent 要的确认转成 `session/request_permission`，
//! 随「把别的 agent 当模型」2026-12-05 去掉了（RM-1）。
//!
//! 工具调用一报出来状态就是 `in_progress`，做完是 `completed`，出错、被拒、打断都是 `failed`（规范里只有这四种）。同一个编号只报一次
//! `tool_call`（2026-11-30 帮手九十四）。种类只分 `read`、`edit`、`execute`、`other`。读、写、改文件的报文件的
//! 绝对路径（`locations`），改动照对比报（`content` 里 `type: diff` 的项）。

use lm2_core::mpsc;
use std::cell::Cell;
use std::path::Path;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use lm2_core::tools::ask_user::Question;
use lm2_core::turn::{self, Cancel, Replied};
use lm2_ui::json::Value;

use super::compaction::Compactions;
use super::forms;
use super::rpc::{Rpc, obj, put};
use crate::cli::ask::steps::{Human, Step};
use crate::cli::words::Words;

/// 等编辑器回答时隔多久看一眼取消了没有、到点了没有。
const POLL: Duration = Duration::from_millis(100);

/// 报给编辑器的调用编号：日志里第几行的回答（从 0 数）加模型起的编号。模型起的编号只在一次回答里不重（有的模型每次都从
/// `call_1` 数），规范要它在会话里不重；旧程序也是改写过的（`call_8_1` 这样）。
pub fn call_id(line: usize, id: &str) -> String {
    format!("{line}/{id}")
}

/// 流式的一段字。
pub fn chunk(kind: &str, text: &str) -> Value {
    obj([
        ("sessionUpdate", kind.into()),
        (
            "content",
            obj([("type", "text".into()), ("text", text.into())]),
        ),
    ])
}

/// 工具归到规范的哪一类（编辑器照它挑图标）：认不得的是 `other`。
fn kind(tool: &str) -> &'static str {
    match tool {
        "read" => "read",
        "write" | "edit" => "edit",
        "shell" => "execute",
        _ => "other",
    }
}

/// 一步开始了：`tool_call`，带标题、原样的参数，读写改文件的带文件和对比。
pub fn tool_call(human: &Human, cwd: &Path, (id, name, args): (&str, &str, &str)) -> Value {
    let step = Step::new(human, id, name, args);
    let mut update = obj([
        ("sessionUpdate", "tool_call".into()),
        ("toolCallId", id.into()),
        ("title", step.title.as_str().into()),
        ("name", name.into()),
        ("kind", kind(name).into()),
        ("status", "in_progress".into()),
    ]);
    let input: Value = lm2_ui::json::from_str(args).unwrap_or_default();
    if !input.is_null() {
        put(&mut update, "rawInput", input.clone());
    }
    // 文件、改动照规整成标准写法的参数取（`lm2_core::tools::canonical`）；`rawInput` 照模型写的原样。
    let input = match lm2_core::tools::canonical(name, args) {
        Some(shaped) => lm2_ui::json::from_str(&shaped).unwrap_or_default(),
        None => input,
    };
    if let Some(path) = file(cwd, name, &input) {
        put(
            &mut update,
            "locations",
            vec![obj([("path", path.as_str().into())])].into(),
        );
        let diffs = diffs(name, &step, &input, &path);
        if !diffs.is_empty() {
            put(&mut update, "content", diffs.into());
        }
    }
    update
}

/// 一步做完了：`tool_call_update`。改文件做成了的不带内容（这一条里写内容会把开头报的对比整个换掉），别的带结果的字。
pub fn tool_done(cwd: &Path, (id, name, args): (&str, &str, &str), ok: bool, text: &str) -> Value {
    let mut update = obj([
        ("sessionUpdate", "tool_call_update".into()),
        ("toolCallId", id.into()),
        ("status", if ok { "completed" } else { "failed" }.into()),
    ]);
    let keep = ok && matches!(name, "edit" | "write") && {
        let shaped = lm2_core::tools::canonical(name, args);
        let input: Value =
            lm2_ui::json::from_str(shaped.as_deref().unwrap_or(args)).unwrap_or_default();
        file(cwd, name, &input).is_some()
    };
    if !keep && !text.is_empty() {
        let content = obj([("type", "text".into()), ("text", text.into())]);
        put(
            &mut update,
            "content",
            vec![obj([("type", "content".into()), ("content", content)])].into(),
        );
    }
    update
}

/// 这一步动的文件（参数 `file_path`）的绝对路径：相对的照工作目录补全。不是读、写、改文件的没有。
fn file(cwd: &Path, name: &str, input: &Value) -> Option<String> {
    if !matches!(name, "read" | "write" | "edit") {
        return None;
    }
    let written = input["file_path"].as_str().filter(|p| !p.is_empty())?;
    let path = Path::new(written);
    let whole = match path.is_absolute() {
        true => path.to_path_buf(),
        false => cwd.join(path),
    };
    Some(whole.to_string_lossy().into_owned())
}

/// 这一步的改动：`edit` 的每一处是「改掉的 → 改成的」；`write` 是整份新内容（原来的不知道，写 `null`）。
fn diffs(name: &str, step: &Step, input: &Value, path: &str) -> Vec<Value> {
    let diff = |old: Value, new: &str| {
        obj([
            ("type", "diff".into()),
            ("path", path.into()),
            ("oldText", old),
            ("newText", new.into()),
        ])
    };
    match name {
        "edit" => step
            .edits
            .iter()
            .map(|(old, new)| diff(old.as_str().into(), new))
            .collect(),
        "write" => input["content"]
            .as_str()
            .map(|new| diff(Value::Null, new))
            .into_iter()
            .collect(),
        _ => Vec::new(),
    }
}

/// 跟着一个回合报给编辑器。
pub struct Wire<'a> {
    pub rpc: &'a Rpc,
    pub session: &'a str,
    pub cwd: &'a Path,
    pub human: &'a Human,
    /// 开了、还没做完的步：编号、工具名、参数原文。
    pub steps: Vec<(String, String, String)>,
    /// 回合交来的每次回答的用量（会话的账照它加）。
    pub replies: Vec<lm2_core::record::Usage>,
    /// 这一次请求的回答会记在日志的第几行（[`call_id`]）：问人的那一头也照它。
    pub line: &'a Cell<usize>,
    /// 压缩（编辑器声明了的才报）。
    pub compactions: Compactions<'a>,
    /// 这一轮报过 `tool_call` 的步：报过的交 `Step` 时照 `tool_call_update` 报，不再报一次 `tool_call`。
    pub told: &'a std::cell::RefCell<Vec<String>>,
}

impl Wire<'_> {
    pub fn event(&mut self, e: turn::Event<'_>) {
        self.compactions.event(&e);
        match e {
            turn::Event::Reasoning(t) => self
                .rpc
                .update(self.session, chunk("agent_thought_chunk", t)),
            turn::Event::Text(t) => self
                .rpc
                .update(self.session, chunk("agent_message_chunk", t)),
            turn::Event::Request { seen, .. } => self.line.set(seen as usize),
            turn::Event::Step { id, name, args } => {
                let id = call_id(self.line.get(), id);
                let mut update = tool_call(self.human, self.cwd, (&id, name, args));
                let mut told = self.told.borrow_mut();
                match told.contains(&id) {
                    true => put(&mut update, "sessionUpdate", "tool_call_update".into()),
                    false => told.push(id.clone()),
                }
                drop(told);
                self.rpc.update(self.session, update);
                self.steps.push((id, name.to_owned(), args.to_owned()));
            }
            turn::Event::StepDone {
                id,
                ok,
                output,
                said,
            } => {
                let id = call_id(self.line.get(), id);
                let Some(at) = self.steps.iter().position(|s| s.0 == id) else {
                    return;
                };
                let (id, name, args) = self.steps.remove(at);
                let summary = said.and_then(|s| self.human.summary(s)).unwrap_or_default();
                let text = if output.is_empty() { &summary } else { &output };
                let done = tool_done(self.cwd, (&id, &name, &args), ok, text);
                self.rpc.update(self.session, done);
            }
            turn::Event::Replied { reply, .. } => self.replies.push(reply.usage),
            // 一段段到的参数、重试：不报（同旧程序）；压缩的照上面（`compaction.rs`）。
            _ => {}
        }
    }
}

/// 问人的那一头：转给编辑器，在会话的线程上等它回。
pub struct Asker<'a> {
    pub rpc: &'a Rpc,
    pub session: &'a str,
    pub words: &'a Words,
    /// 编辑器握手时说它能弹表单。
    pub forms: bool,
    pub cancel: &'a Cancel,
    /// 同 [`Wire::line`]。
    pub line: &'a Cell<usize>,
}

/// 等编辑器回答等到了什么。
enum Waited {
    Got(Value),
    /// 取消了、这一问不要了（会话关了、程序在退出）。
    Gone,
    /// 到点了（等的时候给了期限的）。
    Expired,
}

impl Asker<'_> {
    /// 等编辑器回答，到 `expires`（Unix 毫秒）为止；没有的一直等。
    fn wait(&self, answer: &mpsc::Receiver<Value>, expires: Option<u64>) -> Waited {
        loop {
            if expires.is_some_and(|at| now_ms() >= at) {
                return Waited::Expired;
            }
            match answer.recv_timeout(POLL) {
                Ok(v) => return Waited::Got(v),
                Err(mpsc::RecvTimeoutError::Timeout) if !self.cancel.is_cancelled() => {}
                Err(_) => return Waited::Gone,
            }
        }
    }
}

impl turn::Gate for Asker<'_> {
    /// 模型问人：编辑器能弹表单的转成一张表单问它，填了交上来的（`accept`）照内容读，不填、关掉、回的是错误的每道题都照没答
    /// 交；不能弹的每道题都不答（模型拿到的是「没有回答」）。
    fn ask(&mut self, id: &str, questions: &[Question]) -> Replied {
        if !self.forms {
            return Replied::Answers(forms::unanswered(questions));
        }
        let params = obj([
            ("sessionId", self.session.into()),
            ("toolCallId", call_id(self.line.get(), id).into()),
            ("mode", "form".into()),
            ("message", forms::message(self.words, questions).into()),
            ("requestedSchema", forms::schema(self.words, questions)),
        ]);
        let answer = self.rpc.ask(self.session, "elicitation/create", params);
        // 提问不限时（同旧程序、全屏界面）。
        let Waited::Got(answer) = self.wait(&answer, None) else {
            return Replied::Unanswerable;
        };
        let result = &answer["result"];
        // 编辑器（或手机应用）停下这一轮时，会先把开着的表单回 `cancel`、再发 `session/cancel`；这一步记成什么原来看会话线程先
        // 看到主线程的取消（记「提问被打断」），还是先拿到这一个回答（记成没答、接着跑一步）。表单回 `cancel` 就是打断这一轮，
        // 这里当场取消，两种先后记的一样；回 `decline` 的只是跳过这一问，照旧当没答、接着跑（AF-5）。
        if result["action"] == "cancel" {
            self.cancel.cancel();
        }
        Replied::Answers(match result["action"].as_str() {
            Some("accept") => forms::answers(questions, &result["content"]),
            _ => forms::unanswered(questions),
        })
    }
}

fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| u64::try_from(d.as_millis()).unwrap_or(u64::MAX))
}

#[cfg(test)]
mod tests {
    use std::cell::Cell;
    use std::io::Write;
    use std::sync::{Arc, Mutex};

    use lm2_core::tools::ask_user::{Choice, Question};
    use lm2_core::turn::{Cancel, Gate, Replied};
    use lm2_ui::json::{Value, from_str};

    use super::super::rpc::{Rpc, obj};
    use super::Asker;
    use crate::cli::words::Words;

    /// 写出去的一行行（提问的请求编号从这里认）。
    struct Lines(Arc<Mutex<Vec<Value>>>);

    impl Write for Lines {
        fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
            let line = from_str(String::from_utf8_lossy(bytes).trim()).expect("一行一条 JSON");
            self.0.lock().expect("测试的锁").push(line);
            Ok(bytes.len())
        }

        fn flush(&mut self) -> std::io::Result<()> {
            Ok(())
        }
    }

    /// 问一道题，等提问发出去以后由另一条线程回 `action`；交回问的那一头交回的、这一轮取消了没有。
    fn asked(action: &str) -> (Replied, bool) {
        let lines = Arc::new(Mutex::new(Vec::new()));
        let rpc = Rpc::writing_to(Box::new(Lines(Arc::clone(&lines))));
        let (words, cancel, line) = (Words::load("zh"), Cancel::new(), Cell::new(0));
        let question = Question {
            question: "去哪儿🚌？".into(),
            header: Some("目的地".into()),
            options: vec![Choice {
                label: "车站".into(),
                ..Choice::default()
            }],
            multiple: false,
        };
        let mut asker = Asker {
            rpc: &rpc,
            session: "会话一🙂",
            words: &words,
            forms: true,
            cancel: &cancel,
            line: &line,
        };
        let replied = std::thread::scope(|s| {
            s.spawn(|| {
                let id = loop {
                    let found = (lines.lock().expect("测试的锁").iter())
                        .find(|l| l["method"] == "elicitation/create")
                        .map(|l| l["id"].clone());
                    if let Some(id) = found {
                        break id;
                    }
                    std::thread::sleep(std::time::Duration::from_millis(5));
                };
                let result = obj([("action", action.into())]);
                rpc.answered(&id, obj([("id", id.clone()), ("result", result)]));
            });
            asker.ask("c1", std::slice::from_ref(&question))
        });
        (replied, cancel.is_cancelled())
    }

    /// 回 `cancel`（应用停下这一轮时）：这一轮当场取消，`turn::gate` 照「提问被打断」记，和主线程先取消的那种先后一样；
    /// 不答（`decline`）的照旧当没答，这一轮接着跑。
    #[test]
    fn a_form_cancelled_by_the_app_stops_the_turn_whatever_comes_first() {
        let (replied, cancelled) = asked("cancel");
        assert!(matches!(replied, Replied::Answers(_)));
        assert!(cancelled, "回 cancel 的当场取消这一轮");
        let (replied, cancelled) = asked("decline");
        assert!(matches!(replied, Replied::Answers(_)));
        assert!(!cancelled, "不答的照旧接着跑");
    }
}
