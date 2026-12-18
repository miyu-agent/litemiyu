//! 旧内核的事件、回答里界面用到的几样（`lm-kernel/src/kernel/event/*.rs`、`kernel/session/*.rs`）。只留界面读的字段；旧的
//! 带 serde、带编号的新类型（`CallId`、`Seq`）的，这里一律是普通的字和数。

use std::collections::BTreeMap;

/// 给人看的一句（旧 `kernel/event/tool.rs` 的 `Said`）：资源目录里那一句的位置，和换进去的字段。界面照 `human.rs` 的表
/// 换成字。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Said {
    /// 哪一句，例如 `core/tool-results/unattended`。
    pub key: String,
    /// 换进去的字段。
    pub fields: BTreeMap<String, String>,
}

impl Said {
    /// 说 `key` 这一句，没有字段。
    #[optimize(size)]
    pub fn new(key: impl Into<String>) -> Said {
        Said {
            key: key.into(),
            fields: BTreeMap::new(),
        }
    }

    /// 再换进一个字段。
    #[must_use]
    #[optimize(size)]
    pub fn with(mut self, field: &str, value: impl Into<String>) -> Said {
        self.fields.insert(field.to_string(), value.into());
        self
    }
}

/// 一个小数（旧 `kernel/event/cost.rs` 的 `Real`）：照位比相等。界面只读它的值。
#[derive(Debug, Clone, Copy)]
pub struct Real(f64);

impl Real {
    /// 包一个小数。
    #[optimize(size)]
    pub fn new(number: f64) -> Real {
        Real(number)
    }

    /// 里面的小数。
    #[optimize(size)]
    pub fn get(self) -> f64 {
        self.0
    }
}

impl PartialEq for Real {
    #[optimize(size)]
    fn eq(&self, other: &Real) -> bool {
        self.0.to_bits() == other.0.to_bits()
    }
}

impl Eq for Real {}

/// 一次请求的用量（旧 `kernel/event/model.rs` 的 `Usage`；子代理的账照它一笔笔加，`app/meter.rs`）。
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Usage {
    /// 没命中缓存的输入。
    pub uncached: u64,
    /// 缓存读取。
    pub cache_read: u64,
    /// 缓存写入。
    pub cache_write: u64,
    /// 输出。
    pub output: u64,
    /// 其中思考用的；没报的是 `None`。
    pub reasoning: Option<u64>,
}

impl Usage {
    /// 全部输入：没命中 + 命中 + 写进缓存。
    #[optimize(size)]
    pub fn input(&self) -> u64 {
        self.uncached
            .saturating_add(self.cache_read)
            .saturating_add(self.cache_write)
    }

    /// 两份加起来。
    #[must_use]
    #[optimize(size)]
    pub fn plus(&self, more: &Usage) -> Usage {
        Usage {
            uncached: self.uncached.saturating_add(more.uncached),
            cache_read: self.cache_read.saturating_add(more.cache_read),
            cache_write: self.cache_write.saturating_add(more.cache_write),
            output: self.output.saturating_add(more.output),
            reasoning: match (self.reasoning, more.reasoning) {
                (None, None) => None,
                (a, b) => Some(a.unwrap_or(0).saturating_add(b.unwrap_or(0))),
            },
        }
    }
}

/// 撤销撤掉了什么（旧 `kernel/session/action.rs` 的 `Undid`）：几次压缩、几次清空、停了几个任务。
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash)]
pub struct Undid {
    /// 撤掉的压缩。
    pub compactions: u64,
    /// 撤掉的清空。
    pub clears: u64,
    /// 停掉的任务。
    pub jobs: u64,
}

impl Undid {
    /// 一样都没撤。
    #[optimize(size)]
    pub fn none(&self) -> bool {
        *self == Undid::default()
    }
}

/// `question.asked`（旧 `kernel/event/question.rs`）。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct QuestionAsked {
    /// 调用编号。
    pub call_id: String,
    /// 一道道题。
    pub questions: Vec<Question>,
}

/// 一道题。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Question {
    /// 短名。
    pub header: Option<String>,
    /// 问题。
    pub question: String,
    /// 选项。
    pub options: Vec<Choice>,
    /// 能不能多选。
    pub multiple: bool,
}

/// 一个选项。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Choice {
    /// 标题。
    pub label: String,
    /// 一行说明。
    pub description: Option<String>,
    /// 一段文字画。
    pub preview: Option<String>,
}

/// `question.answered`。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct QuestionAnswered {
    /// 调用编号。
    pub call_id: String,
    /// 每道题的回答。
    pub answers: Vec<Response>,
}

/// 一道题的回答（旧的另有 `attachments`：界面交的回答从来不带，读的时候也不看，不留）。
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Response {
    /// 选了的。
    pub picked: Vec<String>,
    /// 自己写的答案。
    pub text: Option<String>,
    /// 补的一句。
    pub notes: Option<String>,
}

/// `tool.approval_requested`（旧 `kernel/event/tool.rs`）。`rule`、`detail` 旧的是原样记下的一段 JSON，这里读成树。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ApprovalRequested {
    /// 调用编号。
    pub call_id: String,
    /// 要什么权限：`read`、`write`、`execute`、`network`、`outbound`。
    pub access: String,
    /// 提的放行规则。
    pub rule: Option<crate::json::Value>,
    /// 守卫写的详情。
    pub detail: Option<crate::json::Value>,
    /// 到点自动拒绝的时刻。
    pub expires_at: Option<crate::time::Timestamp>,
}

/// `tool.approval_decided`。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ApprovalDecided {
    /// 调用编号。
    pub call_id: String,
    /// 定了什么。
    pub decision: Decision,
    /// 理由。
    pub reason: Option<String>,
}

/// 确认的决定（旧 `kernel/event/tool.rs` 的 `Decision`）。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Decision {
    /// 允许这一次。
    Once,
    /// 此目录不再询问。
    #[cfg_attr(
        not(any(test, target_os = "android")),
        expect(
            dead_code,
            reason = "只有测试里读旧事件（`event_json.rs`）造它；发布前整理时定了留着；Android 的程序里用得到"
        )
    )]
    Session,
    /// 这个工作区都允许（别处才有，界面不认）。
    #[cfg_attr(
        not(any(test, target_os = "android")),
        expect(
            dead_code,
            reason = "只有测试里读旧事件（`event_json.rs`）造它；发布前整理时定了留着；Android 的程序里用得到"
        )
    )]
    Workspace,
    /// 不允许。
    Deny,
}
