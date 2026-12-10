//! 旧引擎交给界面的会话的几样（`lm-engine/src/session/`）：列出来的会话、会话的账、循环这一刻的样子、要附的图片。只留界面读的
//! 字段；旧的会话编号是带校验的新类型（`SessionId`），这里是字。

// 造这些、读这些的是缝下面的那一侧：1b 接上了说话、跑命令、打断、撤掉一轮，别的（会话列表、账、循环、确认……）等块二到块五、
// 阶段 3，现在有的没人用。
#![allow(dead_code)]

use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::Arc;

use super::event::Usage;
use crate::time::Timestamp;

/// 列出来的一个会话（旧 `session/window/list.rs` 的 `Listed`）。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Listed {
    /// 会话编号。
    pub id: String,
    /// 标题；没起的是空的。
    pub title: String,
    /// 工作目录。
    pub cwd: String,
    /// 上次有动静的时刻。
    pub last_active: Timestamp,
    /// 几轮。
    pub turns: u64,
    /// 第一句话的开头（没标题时列表照它写）。
    pub preview: String,
    /// 别的窗口开着它。
    pub open: bool,
    /// 别的窗口里它在忙。
    pub busy: bool,
}

/// 会话的账（旧 `session/handle/meter.rs` 的 `Meter`）：底栏、侧边栏、`/status` 照它写。
#[derive(Debug, Clone, PartialEq)]
pub struct Meter {
    /// 这时装了多少 token。
    pub context: u64,
    /// 窗口；不知道的是 `None`。
    pub window: Option<u64>,
    /// 累计（连辅助请求）。
    pub total: Usage,
    /// 对话的请求累计（缓存命中率照它算）。
    pub main: Usage,
    /// 花了多少：币种到金额。
    pub amounts: BTreeMap<String, f64>,
    /// 报了用量、模型没价格的请求有几次。
    pub unpriced: u64,
}

/// 金额的币种里排第一的（旧 `models/catalog.rs` 的 `USD`）。
const USD: &str = "USD";

impl Meter {
    /// 加上子会话的那一份（思考的 token 不加，同旧的）。
    #[optimize(size)]
    pub fn merge(&mut self, child: &Meter) {
        self.total = Usage {
            reasoning: self.total.reasoning,
            ..self.total.plus(&child.total)
        };
        self.main = Usage {
            reasoning: self.main.reasoning,
            ..self.main.plus(&child.main)
        };
        for (currency, amount) in &child.amounts {
            *self.amounts.entry(currency.clone()).or_default() += amount;
        }
        self.unpriced += child.unpriced;
    }

    /// 花了多少，美元在前，别的照币种排（旧 `models/price.rs` 的 `ordered`）。
    #[optimize(size)]
    pub fn spent(&self) -> Vec<(String, f64)> {
        let mut amounts: Vec<(String, f64)> = self
            .amounts
            .iter()
            .map(|(currency, amount)| (currency.clone(), *amount))
            .collect();
        amounts.sort_by(|(a, _), (b, _)| (a != USD, a).cmp(&(b != USD, b)));
        amounts
    }
}

/// 循环的节奏（旧 `session/looping.rs` 的 `Pace`）。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Pace {
    /// 固定间隔，秒。
    Fixed {
        /// 每隔几秒。
        every: u64,
    },
    /// AI 自己定。
    Dynamic,
}

/// 循环这一刻的样子（旧 `session/looping.rs` 的 `Looping`）。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Looping {
    /// 编号。
    pub id: String,
    /// 节奏。
    pub pace: Pace,
    /// 每次交的话。
    pub prompt: String,
    /// 下一次的时刻。
    pub next: Option<Timestamp>,
    /// 搁着（有一次撤回还能恢复）。
    pub held: bool,
}

/// 一句话附的一张图（旧 `session/handle/attach.rs` 的 `Attach`）。
#[derive(Debug, Clone)]
pub struct Attach {
    /// 块上写的名字。
    pub name: String,
    /// 在哪。
    pub source: AttachSource,
    /// 剪贴板贴的：没有长久的本机路径，会话要另拷一份。
    pub keep: bool,
}

/// 图在哪（旧的 `Source`）。
#[derive(Debug, Clone)]
pub enum AttachSource {
    /// 本机的文件。
    File(PathBuf),
    /// 拿在手里的字节。
    Held(Arc<[u8]>),
}

/// 测试里造会话编号的写法（旧内核 `kernel/id.rs` 的 `SessionId::parse`）：会话编号在界面里就是字，这里只核对写法。
#[cfg(test)]
pub struct SessionId;

#[cfg(test)]
impl SessionId {
    /// 像一个会话编号（十六进制和 `-`，至少 8 个字）的交回原样。
    #[optimize(size)]
    pub fn parse(id: &str) -> Result<String, String> {
        match crate::session_id::looks_like_session(id) {
            true => Ok(id.to_string()),
            false => Err(format!("not a session id: {id}")),
        }
    }
}
