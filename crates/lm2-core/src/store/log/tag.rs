//! 头一行带上的那一格（2026-11-28 帮手八十四，审计清单丁 3；为什么记在头一行、不另起一行见 `store/preset.rs`）。

use std::borrow::Cow;

use super::Log;

impl Log {
    /// 自己的头一行写的时候在最后带上 `field`（`"key":值`，不带逗号）：还没写过的换掉先前交的那一格、交回 `true`；已经写过行的
    /// 什么都不做、交回 `false`。
    pub(in crate::store) fn tag_first(&self, field: Vec<u8>) -> bool {
        let mut index = self.index();
        if index.lines.len() > index.base {
            return false;
        }
        index.tag = Some(field);
        true
    }
}

/// 要写的那一行：`tag` 里还有那一格的接在 `record`（一个 JSON 对象）的最后一个 `}` 前面；用掉它（不论接没接上，只给头一行）。
pub(super) fn spliced<'a>(tag: &mut Option<Vec<u8>>, record: &'a [u8]) -> Cow<'a, [u8]> {
    let Some(field) = tag.take() else {
        return Cow::Borrowed(record);
    };
    match record.strip_suffix(b"}") {
        Some(open) if open.len() > 1 => {
            let mut out = Vec::with_capacity(record.len() + field.len() + 1);
            out.extend_from_slice(open);
            out.push(b',');
            out.extend_from_slice(&field);
            out.push(b'}');
            Cow::Owned(out)
        }
        // 空的对象、不是对象的（不会有）不带：补的时候照「不知道」算，同这一步以前的日志。
        _ => Cow::Borrowed(record),
    }
}
