//! 另两种接口（Anthropic、OpenAI Responses，阶段 2 块四）的请求正文：照 [`Body::encode`] 的先后（[`super::plan`]）一条条交给
//! [`crate::drivers::write`] 写（先报长度时写进计数器）。你说的话一行一条（相邻的由接口并成一条）；摘要那一块并在头一句前面、
//! 指令并在最后一句后面，前后不是你说的话的自己成一条；回合没走完的那一句自己成一条。

use std::io::{self, Write};

use super::Body;
use super::plan::Part;
use crate::turn::compact::texts;

impl Body<'_> {
    /// 另两种接口：照 [`crate::drivers::write`] 写一整份（`counting` 的写进计数器）。
    pub(super) fn generic(&mut self, counting: bool, out: &mut dyn Write) -> io::Result<()> {
        let conn = self.conn;
        let ends = std::sync::Arc::clone(&self.ends);
        let mut frame = conn.frame(&ends);
        if self.isolated.is_some() {
            frame.system = Some(texts::SYSTEM);
            frame.tools = None;
        }
        let media = conn.media(counting);
        let result = crate::drivers::write(conn.driver, &frame, &media, self, out);
        if self.buf.capacity() > 1 << 20 {
            self.buf = Vec::new();
            self.loaded = None;
        }
        result
    }
}

impl crate::drivers::Items for Body<'_> {
    fn each(
        &mut self,
        each: &mut dyn FnMut(crate::drivers::Item<'_>) -> io::Result<()>,
    ) -> io::Result<()> {
        use crate::drivers::Item;
        let plan: Vec<Part> = self.planner()?.collect();
        let (lead, last) = (self.lead.clone(), self.last.clone());
        let mut n = 0;
        while n < plan.len() {
            let part = plan[n];
            n += 1;
            match part {
                Part::Lead | Part::Last => {
                    // 并不进你说的话的：自己成一条。
                    let text = if part == Part::Lead { &lead } else { &last };
                    let joined = part == Part::Lead && matches!(plan.get(n), Some(Part::User(_)));
                    if !joined {
                        each(Item {
                            line: None,
                            before: Some(text.as_deref().unwrap_or(br#""""#)),
                            after: None,
                        })?;
                    }
                }
                // Responses 的开轮时补的那几块并进紧跟着的那一句（同旧版：一条 `user`、一个字符串）；Anthropic 的照旧另成一块文字，
                // 由接口并进同一条消息（旧版也是两块）。2026-11-28 帮手六十四。
                Part::Opened(i, _)
                    if self.conn.driver == crate::drivers::Driver::Responses
                        && matches!(plan.get(n), Some(Part::User(_))) =>
                {
                    let Some(Part::User(u)) = plan.get(n).copied() else {
                        continue;
                    };
                    n += 1;
                    let opened = self.opened(i);
                    let after = last.as_deref().filter(|_| plan.get(n) == Some(&Part::Last));
                    if after.is_some() {
                        n += 1;
                    }
                    self.load(u)?;
                    each(Item {
                        line: Some(&self.buf),
                        before: Some(&opened),
                        after,
                    })?;
                }
                Part::Facts(_) | Part::Opened(..) => {
                    let text = match part {
                        Part::Opened(i, _) => self.opened(i),
                        _ => self.facts.as_ref().map_or_else(Vec::new, |f| f.2.clone()),
                    };
                    each(Item {
                        line: None,
                        before: Some(&text),
                        after: None,
                    })?;
                }
                Part::Ended(i) => {
                    let text = super::plan::ended_text(self.conn, i);
                    each(Item {
                        line: None,
                        before: Some(&text),
                        after: None,
                    })?;
                }
                Part::User(i) => {
                    let before = lead
                        .as_deref()
                        .filter(|_| n >= 2 && plan[n - 2] == Part::Lead);
                    let after = last.as_deref().filter(|_| plan.get(n) == Some(&Part::Last));
                    if after.is_some() {
                        n += 1;
                    }
                    self.load(i)?;
                    each(Item {
                        line: Some(&self.buf),
                        before,
                        after,
                    })?;
                }
                Part::Model(i) => {
                    self.load(i)?;
                    each(Item {
                        line: Some(&self.buf),
                        before: None,
                        after: None,
                    })?;
                }
            }
        }
        Ok(())
    }
}
