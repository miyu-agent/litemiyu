//! 这一份请求的形状（[`super::Body::shape`]，从 `body.rs` 挪出来：那一份到了 500 行）。

use std::io;

use super::Body;
use super::plan::Part;

impl Body<'_> {
    /// 这一份请求的形状（[`Conn::changed`] 照它认缓存断了没有，2026-11-27 帮手四十三）：每条消息一个数，照它由日志的哪几行、
    /// 哪几块拼成算（日志只追加，同一行编出来的字不变）。
    pub(in crate::turn) fn shape(&mut self) -> io::Result<Vec<u64>> {
        use std::hash::{Hash, Hasher};
        let (lead, last) = (self.lead.clone(), self.last.clone());
        let facts = self.facts.as_ref().map(|f| f.2.clone());
        let mut out = Vec::new();
        let mut plan = self.planner()?.peekable();
        let one = |part: &Part, h: &mut std::hash::DefaultHasher| match *part {
            Part::Lead => (0u8, &lead).hash(h),
            Part::Last => (1u8, &last).hash(h),
            Part::User(i) => (2u8, i).hash(h),
            Part::Ended(i) => (3u8, i).hash(h),
            Part::Model(i) => (4u8, i).hash(h),
            Part::Facts(i) => (5u8, i, &facts).hash(h),
            Part::Opened(i, _) => (6u8, i).hash(h),
            // 第几个调用：日志只追加，同一个调用补的那一条不变。
            Part::Missing(k) => (7u8, k).hash(h),
        };
        while let Some(part) = plan.next() {
            let mut h = std::hash::DefaultHasher::new();
            one(&part, &mut h);
            if !part.is_line() {
                while let Some(next) = plan.next_if(|p| !p.is_line()) {
                    one(&next, &mut h);
                }
            }
            out.push(h.finish());
        }
        Ok(out)
    }
}
