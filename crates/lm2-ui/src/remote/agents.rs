//! 子代理在做什么（2026-12-04 帮手六十，手机应用的约定「核心经 ACP 补的几样（五续）」第十五节）：终端的子代理状态行照子会话推来的
//! 事记（`jobs/activity.rs` 的 [`Activity`]，`ui/agents.rs` 的 `doing`、`ended` 写字）；ACP 的子代理跑在 `lm2_core::agents::runner`
//! 上，交来的是回合的 [`Event`]。这里照终端 `core/engine/relay.rs` 给块编号的规矩把它们变成同样的推送，喂同一个 [`Activity`]，字照
//! 同一份写，终端和手机说的一样。
//!
//! 另记着这一次请求到这一刻流出来的思考、回答的字（应用这时切进去看，先补上这一段：它们还没写进日志）。

use std::collections::BTreeMap;

use lm2_core::turn::Event;

use super::usage::Words;
use super::wire::obj;
use crate::core::{Block, EndReason, Push, usage_of};
use crate::human::Human;
use crate::jobs::{Activity, Doing};
use crate::json::Value;

/// 工具的样子、显示名照哪种语言（终端界面的那一份，`Human`）：一个进程读一次。
pub struct Looks {
    human: Human,
    language: String,
}

impl Looks {
    /// 照语言代码 `language`（`zh`、`en`）。
    #[must_use]
    pub fn load(language: &str) -> Looks {
        Looks {
            human: Human::load(language),
            language: language.to_owned(),
        }
    }
}

/// 这一次请求里开着的一块是什么（同 `relay.rs` 的 `Kind`）。
#[derive(Clone, Copy, PartialEq, Eq)]
enum Kind {
    Reasoning,
    Text,
    Call(usize),
}

/// 一个子代理在做什么、这一次请求流出来的字。
#[derive(Default)]
pub struct Track {
    activity: Activity,
    blocks: Vec<Kind>,
    /// 这一次请求到这一刻流出来的思考、回答的字（说完了、重试、下一次请求清掉）。
    thought: String,
    text: String,
    /// 这一次请求带上了日志的前几行（这一次的回答会写在第几行）。
    seen: u64,
}

impl Track {
    /// 一轮开始了。交回状态行要不要变。
    pub fn began(&mut self, looks: &Looks) -> bool {
        self.feed(&Push::TurnStarted(0, None), looks)
    }

    /// 一轮结束了。
    pub fn ended(&mut self, looks: &Looks) -> bool {
        self.blocks.clear();
        self.thought.clear();
        self.text.clear();
        self.feed(&Push::TurnEnded(EndReason::Completed), looks)
    }

    /// 回合交来的一件事。交回状态行要不要变（一段段的字、用量不变）。
    pub fn event(&mut self, e: &Event<'_>, looks: &Looks) -> bool {
        match e {
            Event::Request { seen, .. } => {
                self.seen = *seen;
                self.blocks.clear();
                self.thought.clear();
                self.text.clear();
                false
            }
            Event::Retry { .. } => {
                self.blocks.clear();
                self.thought.clear();
                self.text.clear();
                false
            }
            Event::Reasoning(t) => {
                self.thought.push_str(t);
                self.words(Kind::Reasoning, t, looks)
            }
            Event::Text(t) => {
                self.text.push_str(t);
                self.words(Kind::Text, t, looks)
            }
            Event::Call { index, name } => {
                let at = self.blocks.len() as u64;
                self.blocks.push(Kind::Call(*index));
                let block = Block::ToolCall((*name).to_owned());
                self.feed(&Push::BlockStart { index: at, block }, looks)
            }
            Event::CallArgs { index, text } => {
                if let Some(at) = self.blocks.iter().position(|&k| k == Kind::Call(*index)) {
                    let delta = Push::Delta {
                        index: at as u64,
                        text: (*text).to_owned(),
                    };
                    self.feed(&delta, looks);
                }
                false
            }
            Event::Replied { reply, .. } => {
                let mut changed = false;
                for at in 0..self.blocks.len() as u64 {
                    changed |= self.feed(&Push::BlockEnd(at), looks);
                }
                self.feed(&Push::Usage(usage_of(&reply.usage)), looks);
                self.thought.clear();
                self.text.clear();
                changed
            }
            _ => false,
        }
    }

    /// 一段思考、回答的字：接在最近那一块后面，不是这一种的另开一块（同 `relay.rs` 的 `words`）。
    fn words(&mut self, kind: Kind, text: &str, looks: &Looks) -> bool {
        let (index, changed) = match self.blocks.last() {
            Some(&last) if last == kind => (self.blocks.len() as u64 - 1, false),
            _ => {
                let at = self.blocks.len() as u64;
                self.blocks.push(kind);
                let block = match kind {
                    Kind::Text => Block::Text,
                    _ => Block::Reasoning,
                };
                (at, self.feed(&Push::BlockStart { index: at, block }, looks))
            }
        };
        let delta = Push::Delta {
            index,
            text: text.to_owned(),
        };
        self.feed(&delta, looks);
        changed
    }

    /// 交给终端的那一份记，交回状态行要不要变（一轮在不在跑、在做什么）。
    fn feed(&mut self, push: &Push, looks: &Looks) -> bool {
        let busy = self.activity.busy;
        let before = std::mem::discriminant(&self.activity.doing);
        let subject = match &self.activity.doing {
            Doing::Tool { subject, .. } => subject.is_some(),
            _ => false,
        };
        let name_before = tool_name(&self.activity.doing).map(str::to_owned);
        self.activity.push(push, &looks.human);
        let doing = &self.activity.doing;
        busy != self.activity.busy
            || before != std::mem::discriminant(doing)
            || name_before.as_deref() != tool_name(doing)
            || subject
                != matches!(
                    doing,
                    Doing::Tool {
                        subject: Some(_),
                        ..
                    }
                )
    }

    /// 这一轮在不在跑。
    #[must_use]
    pub fn busy(&self) -> bool {
        self.activity.busy
    }

    /// 最近一次请求带上了日志的前几行（ACP 报一步的编号照它起，`call_id`）。
    #[must_use]
    pub fn seen(&self) -> u64 {
        self.seen
    }

    /// 这一次请求到这一刻流出来的思考、回答的字。
    #[must_use]
    pub fn streaming(&self) -> (&str, &str) {
        (&self.thought, &self.text)
    }

    /// 列表里在跑的子代理 `activity` 多的几格（`doing`、`tool`、`tokens`）和状态行那一列的字（`status`）。
    #[must_use]
    pub fn shown(&self, words: &Words, looks: &Looks) -> (Value, String) {
        let a = &self.activity;
        let (doing, tool) = match (a.busy, &a.doing) {
            (true, Doing::Thinking) => ("thinking".into(), Value::Null),
            (true, Doing::Replying) => ("replying".into(), Value::Null),
            (true, Doing::Tool { name, subject }) => {
                let subject = subject.as_deref().map_or(Value::Null, Into::into);
                let tool = obj([("name", name.as_str().into()), ("subject", subject)]);
                ("tool".into(), tool)
            }
            _ => (Value::Null, Value::Null),
        };
        let extra = obj([
            ("doing", doing),
            ("tool", tool),
            ("tokens", a.tokens.into()),
        ]);
        (extra, doing_text(a, words, looks))
    }
}

fn tool_name(doing: &Doing) -> Option<&str> {
    match doing {
        Doing::Tool { name, .. } => Some(name),
        _ => None,
    }
}

/// 状态行「正在做什么」那一列（同终端 `ui/agents.rs` 的 `doing`）：一轮没在跑的空着。
fn doing_text(a: &Activity, words: &Words, looks: &Looks) -> String {
    if !a.busy {
        return String::new();
    }
    let texts = &words.texts().jobs;
    match &a.doing {
        Doing::Nothing => String::new(),
        Doing::Thinking => texts.doing_thinking.clone(),
        Doing::Replying => texts.doing_replying.clone(),
        Doing::Tool { name, subject } => {
            let mut out = looks
                .human
                .step_name(name, &BTreeMap::new(), &looks.language);
            if let Some(subject) = subject {
                out.push_str(&crate::sheet::sep());
                out.push_str(&crate::local::home_short(subject));
            }
            out
        }
    }
}

/// 结束了的子代理状态行那一列（同终端 `ui/agents.rs` 的 `ended`）：交回了报告的写「完成」，别的照后台面板那一句去掉括号。
#[must_use]
pub fn ended_text(words: &Words, done: bool, label: &str) -> String {
    if done {
        return words.texts().jobs.finished.clone();
    }
    label.trim_matches(['（', '）', '(', ')']).to_string()
}

/// 切进去看子代理时输入框右上角那一句（终端 `child_tag`，去掉两头的空格）。
#[must_use]
pub fn tag(words: &Words, title: &str) -> String {
    words
        .texts()
        .jobs
        .child_tag
        .replace("{title}", title)
        .trim()
        .to_string()
}

#[cfg(test)]
#[path = "agents/tests.rs"]
mod tests;
