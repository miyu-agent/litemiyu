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
        (frame.stale_upto, frame.drop_thinking) = self.replay;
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

impl Body<'_> {
    /// 先数长度（[`lm2_net::Body::len`]）。看不了图的模型：替它看过的图照转述写、转述时发现 blob 不在了的照那一句写（`sight.rs`、
    /// `drivers/media.rs` 的 `omitted`），长度照同一份数。记下这时「不在了的 blob」变过几次（`drivers/gone.rs`）。
    pub(super) fn measured(&mut self) -> io::Result<u64> {
        let (described, missing) = (self.conn.described(), self.conn.missing());
        let len = crate::drivers::media::with_described(described, missing, || self.counted());
        self.gone_at = Some(crate::drivers::gone::generation(&self.conn.blobs));
        len
    }

    /// 写出去（[`lm2_net::Body::write_to`]）。数过长度以后有 blob 不在了、又存进来了（别的会话发现的、重新附的）：图和那一句
    /// 说明长短不一样，照「blob 取不出来」报，`turn/request.rs` 重数再发一次（[`Body::recount`]）。
    pub(super) fn sent(&mut self, out: &mut dyn Write) -> io::Result<()> {
        let now = crate::drivers::gone::generation(&self.conn.blobs);
        if self.gone_at.is_some_and(|at| at != now) {
            let lost = crate::drivers::media::Unreadable(String::new());
            return Err(io::Error::other(lost));
        }
        let (described, missing) = (self.conn.described(), self.conn.missing());
        crate::drivers::media::with_described(described, missing, || self.written(out))
    }

    /// 编码时才发现要用的 blob 没有了（FL-7，`turn/request.rs`：OpenAI Chat 照记着的长度先报，记长度时图还在）：长度缓存整份
    /// 作废，照同一份重编；重数时这张图换成文件已经不在的那一句（`drivers/media.rs` 的 `gone`）。不回传思考的照旧不回传。
    pub(in crate::turn) fn recount(self) -> Self {
        *self.conn.lens.borrow_mut() = Default::default();
        let mut again = Body::new(self.conn, self.session, self.seen);
        again.replay.1 = self.replay.1;
        again
    }

    /// 一个思考块都不回传（CT-7a1）：签名对不上被拒以后再发的那一次。
    pub(in crate::turn) fn drop_thinking(&mut self) {
        self.replay.1 = true;
    }

    /// 这一次请求的系统提示和工具的指纹（CT-7a1，[`crate::drivers::anthropic::fingerprint`]），记进回答：只有 Anthropic 的
    /// 平常请求有。
    pub(in crate::turn) fn bound(&self) -> Option<String> {
        (self.conn.driver == crate::drivers::Driver::Anthropic && self.isolated.is_none())
            .then(|| crate::drivers::anthropic::fingerprint(&self.conn.frame(&self.ends)))
    }
}

impl Body<'_> {
    /// 第 `line` 行开回合时补的那几块（[`crate::prompt::opened_record`]），写成 JSON 字符串的原文；读不了的是空的。
    pub(super) fn opened(&self, line: usize) -> Vec<u8> {
        super::literal(
            &super::read(self.session, line)
                .map(|r| r.context)
                .unwrap_or_default(),
        )
    }

    /// 一行一条的那一块（回答、工具结果、补的结果）读进 `buf`：补的那一条当场写（[`super::plan::missing_line`]）。
    pub(super) fn load_part(&mut self, part: Part) -> io::Result<()> {
        match part {
            Part::Missing(k) => {
                self.loaded = None;
                self.buf = super::plan::missing_line(self.conn, k);
                Ok(())
            }
            Part::Model(i) => self.load(i),
            _ => Ok(()),
        }
    }

    /// 补的那一条结果（OpenAI Chat）编出来多长，连前面的逗号（同长度缓存里的）：不在长度缓存里，当场数。
    pub(super) fn missing_len(&mut self, k: usize) -> io::Result<u64> {
        let mut c = super::Counter(1);
        let line = super::plan::missing_line(self.conn, k);
        crate::record::openai_chat(&line, &self.conn.media(true), &mut c)?;
        Ok(c.0)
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
                Part::Model(_) | Part::Missing(_) => {
                    self.load_part(part)?;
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
