//! 载入旧会话时把它的日志从头报给编辑器：一行一行地读，读完就放。属于 head 层。

use std::path::Path;

use super::pages::said;
use super::{Server, text, wire};
use super::phone;
use crate::base::fmt::{self, Arg::{N, S}};
use crate::base::json::{self, Raw};
use crate::base::split::lean;
use crate::core::acp::{ToolStatus, Update};
use crate::core::log::{self, Log};

/// 攒到这么多就写出去：长会话有几十兆字节。
pub const ENOUGH: usize = 64 << 10;

impl Server {
    /// 第 `k` 个会话重放一遍。比平常多报人说过的话：平常那一句是编辑器自己发来的。交回的同 [`Server::latest`]。
    #[lean]
    pub fn replay(&mut self, k: usize) -> String {
        let sid = self.desk.chats[k].sid;
        // 结果还没有见到的几次调用：报给编辑器的编号，模型起的。
        let mut calls = Vec::new();
        let mut past = phone::past::Past::new(self.core.log(sid), self.desk.folds);
        for i in self.core.log(sid).top()..self.core.log(sid).len() {
            if phone::on() {
                past.row(&self.core, &self.desk.chats[k], i, &mut self.desk.out, &mut self.desk.count);
                if self.desk.out.len() > ENOUGH {
                    self.flush();
                }
                continue;
            }
            let c = &self.desk.chats[k];
            row(self.core.log(sid), i, (&c.id, &c.cwd), &mut calls, &mut self.desk.out);
            if self.desk.out.len() > ENOUGH {
                self.flush();
            }
            if self.dead {
                break;
            }
        }
        String::new()
    }
}

/// 日志第 `i` 行 `key` 那一格的原文；没有的是空的。
#[lean]
pub fn cell(log: &Log, i: usize, key: &str) -> Vec<u8> {
    let (mut io, mut raw) = ([0; 4096], Vec::new());
    log.value(i, key, &mut io, &mut raw);
    raw
}

/// 同上，解掉转义。
#[cold]
pub fn words(log: &Log, i: usize, key: &str) -> String {
    json::into_string(cell(log, i, key)).unwrap_or_default()
}

/// 报日志的第 `i` 行。撤掉的、压缩和换模型的标记、告诉模型接着说的那一句都不报。不是人说的（后台回报、到了点的、别的会话发来的）也不报，当场就没有报过：
/// 协议里只有「你说的话」这一种，报了就像是人说的。
#[lean]
pub fn row(log: &Log, i: usize, (id, cwd): (&str, &Path), calls: &mut Vec<(String, String)>, out: &mut Vec<u8>) {
    let e = &log.entries()[i];
    match e.kind {
        _ if said(e.kind, e.flags) => {
            let text = &*words(log, i, log::said_in(e.flags));
            if !text.is_empty() {
                wire::write_json(id, &Update::UserMessageChunk { text }, out);
            }
        }
        log::ASSISTANT => {
            for (key, thinks) in [("reasoning", true), ("text", false)] {
                let text = &*words(log, i, key);
                if !text.is_empty() {
                    wire::write_json(id, &if thinks { Update::AgentThoughtChunk { text } } else { Update::AgentMessageChunk { text } }, out);
                }
            }
            Raw(core::str::from_utf8(&cell(log, i, "calls")).unwrap_or_default()).each(&mut #[cold] |c| {
                let own = text(c, "id");
                let full = fmt::fill("%/%", &[N(i as u64), S(&own)]);
                wire::started(id, cwd, (&full, &text(c, "name"), &text(c, "args")), out);
                calls.push((full, own));
            });
        }
        log::TOOL => {
            let own = words(log, i, "id");
            let full = calls.iter().position(#[cold] |c| c.1 == own).map(#[cold] |k| calls.swap_remove(k).0).unwrap_or(own);
            let status = if e.flags & log::FAILED == 0 { ToolStatus::Completed } else { ToolStatus::Failed };
            wire::finished(id, &full, status, &words(log, i, "output"), out);
        }
        _ => {}
    }
}
