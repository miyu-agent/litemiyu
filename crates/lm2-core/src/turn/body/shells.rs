//! 这一次请求里人这一边出现过的开标签（认模型编的下一轮用，`turn/forged.rs`，2026-11-28 帮手九十一，功能核对 D-6）：照排好的先后
//! （[`super::Planner`]）把人这一边的每一块（你说的话连同它前面的环境说明、开回合补的那几块、回合没走完的那一句、摘要、压完补的
//! 那几行）的字扫一遍；回答、工具结果不算（同旧程序只扫 user 消息里的文本块）。
//!
//! 同旧程序的 `Facing`：日志只追加，接着上一次请求的只扫新的几行；换了会话、压缩换掉了前面的、撤销跳过的几段变了、日志变短了的
//! 整份重扫。摘要那一块、压完补的那几行每次都扫（只有一两块）。出来的和整份扫的一样。

use std::collections::BTreeSet;

use super::plan::Part;
use super::{Body, read};
use crate::turn::forged::Shells;

/// 接着算外壳用的（[`crate::turn::Conn`] 的 `facing`）：哪个会话、从第几行编起、跳过的几段、扫到了第几行，那些行里的开标签。
#[derive(Default)]
pub(in crate::turn) struct Facing {
    id: String,
    from: usize,
    skips: Vec<(usize, usize)>,
    upto: usize,
    names: BTreeSet<String>,
}

/// 一段 JSON 字符串的原文（带引号）解出来的字；解不开的是空的。
fn decoded(literal: &[u8]) -> String {
    let mut src = literal;
    lm2_json::Reader::new(&mut src).string().unwrap_or_default()
}

impl Body<'_> {
    /// 这一次请求里人这一边的外壳（[`Shells`]）。读不了日志的当没有（不截）。
    pub(in crate::turn) fn shells(&mut self) -> Shells {
        let Ok(plan) = self.planner() else {
            return Shells::default();
        };
        let mut facing = self.conn.facing.borrow_mut();
        let id = &self.session.meta.id;
        if facing.id != *id
            || facing.from != self.from
            || facing.skips != self.skips
            || self.seen < facing.upto
        {
            *facing = Facing {
                id: id.clone(),
                from: self.from,
                skips: self.skips.clone(),
                upto: self.from,
                names: BTreeSet::new(),
            };
        }
        let mut lines = Shells(std::mem::take(&mut facing.names));
        let mut extra = Shells::default();
        let upto = facing.upto;
        let mut buf = Vec::new();
        for part in plan {
            match part {
                Part::User(i) if i >= upto => {
                    if self.session.read(i, &mut buf).is_err() {
                        continue;
                    }
                    let _ = lm2_json::raw::fields(&buf, &mut |k, v| {
                        if matches!(k, "context" | "text") {
                            lines.scan(&decoded(v));
                        }
                        Ok(())
                    });
                }
                Part::Ended(i) if i >= upto => {
                    lines.scan(&decoded(&super::plan::ended_text(self.conn, i)));
                }
                Part::Opened(i, _) if i >= upto => {
                    if let Some(rec) = read(self.session, i) {
                        lines.scan(&rec.context);
                    }
                }
                Part::Lead => extra.scan(&decoded(self.lead.as_deref().unwrap_or(b"\"\""))),
                Part::Last => extra.scan(&decoded(self.last.as_deref().unwrap_or(b"\"\""))),
                Part::Facts(_) => {
                    if let Some(f) = &self.facts {
                        extra.scan(&decoded(&f.2));
                    }
                }
                _ => {}
            }
        }
        facing.upto = self.seen;
        facing.names = lines.0;
        let mut all = Shells(facing.names.clone());
        all.0.append(&mut extra.0);
        all
    }
}
