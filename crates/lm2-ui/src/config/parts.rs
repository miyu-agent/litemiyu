//! 界面上的字（`text/<语言>.json`）照最外层的格分段读（2026-11-27 帮手五十一）：构建脚本记下每一格的值在原文里从哪到哪
//! （`build.rs` 的 `index`），这里照名字取那一段。第一屏的字（[`super::Front`]）、只要一两格的（收起那一行、原因的两节、
//! 应急模式、文件块）各读各的那几段，不把整份几十 kB 的原文建成一棵树再挑。
//!
//! 读出来的和照整份读一样：每格先照 JSON 读成值，再拼成一个对象照结构的样子查、造（[`super::read::Read`]），报的错同原来。

use super::read::{Fields, Kind, Read, check};
use crate::json::{Map, Value};

/// 一份界面上的字：去过空白的原文，和最外层的目录（每格三个小端的 `u32`：名字的头、值的头、值的尾，照名字排好）。
#[derive(Clone, Copy)]
pub struct Parts {
    /// 哪一份（`text/zh.json`，报错用）。
    pub name: &'static str,
    /// 原文（编进程序的那一份）。
    pub json: &'static str,
    /// 目录。
    index: &'static [u8],
}

impl Parts {
    /// 哪一份、原文和它的目录（`build.rs` 写的 `<语言>.index`）。
    pub const fn new(name: &'static str, json: &'static str, index: &'static [u8]) -> Self {
        Self { name, json, index }
    }

    /// 第 `i` 格：名字、值的原文。
    fn entry(&self, i: usize) -> (&'static str, &'static str) {
        let word = |j: usize| {
            let at = i * 12 + j * 4;
            let mut four = [0u8; 4];
            four.copy_from_slice(&self.index[at..at + 4]);
            u32::from_le_bytes(four) as usize
        };
        let (key, start, end) = (word(0), word(1), word(2));
        (&self.json[key..start - 2], &self.json[start..end])
    }

    /// 叫 `key` 的那一格的原文（一个 JSON 的值）；没有这一格的交回 `None`。
    pub fn get(&self, key: &str) -> Option<&'static str> {
        let (mut lo, mut hi) = (0, self.index.len() / 12);
        while lo < hi {
            let mid = lo + (hi - lo) / 2;
            let (name, value) = self.entry(mid);
            match name.cmp(key) {
                std::cmp::Ordering::Less => lo = mid + 1,
                std::cmp::Ordering::Greater => hi = mid,
                std::cmp::Ordering::Equal => return Some(value),
            }
        }
        None
    }

    /// 叫 `key` 的那一格读成的值（没有的是 `null`）。
    ///
    /// # Errors
    ///
    /// 那一段不是 JSON。
    pub fn value(&self, key: &str) -> Result<Value, String> {
        self.get(key).map_or(Ok(Value::Null), |json| {
            crate::json::from_str(json).map_err(|e| format!("resources/{} 读不懂：{e}", self.name))
        })
    }

    /// 照 `T` 的格（同一份分几个结构读的，`texts!` 的 `@shared`）只读这几格的那几段，拼成一个对象查过再造；报的错同
    /// [`super::read::parse`]。用到时才读的格（[`super::later::Later`]）这时只看在不在，记下从哪读。
    ///
    /// # Errors
    ///
    /// 哪一段不是 JSON、哪一格对不上：说清是哪一格。
    pub fn parse<T: Read>(&self) -> Result<T, String> {
        let said = |e: String| format!("resources/{} 读不懂：{e}", self.name);
        let Kind::Fields { names, .. } = T::KIND else {
            return Err(said(format!("{} 应该是一个对象", self.name)));
        };
        let mut map = Map::new();
        for (field, kind) in names {
            if !matches!(kind, Kind::Later { .. }) && self.get(field).is_some() {
                map.insert((*field).to_string(), self.value(field)?);
            }
        }
        // 先后同 [`check`] 查一个结构：照结构里的先后一格格查，缺了的当 `null`。
        for (field, kind) in names {
            match kind {
                Kind::Later { .. } if self.get(field).is_none() => {
                    return Err(said(format!("缺了 {field}")));
                }
                Kind::Later { .. } => {}
                _ => check(map.get(*field).unwrap_or(&Value::Null), kind, field).map_err(said)?,
            }
        }
        Ok(T::build_from(Fields::from_parts(map, *self)))
    }
}

#[cfg(test)]
mod tests {
    use super::Parts;

    /// 目录里的每一格和照整份读出来的同名那一格一样，格数也一样（重了的名字后一个算数，同整份读）。
    #[test]
    fn every_part_reads_the_same_as_the_whole() {
        for (code, parts) in super::super::localize::PARTS {
            assert_eq!(parts.name, format!("text/{code}.json"));
            let whole: crate::json::Value = crate::json::from_str(parts.json).expect("读得懂");
            let map = whole.as_object().expect("一个对象");
            assert_eq!(map.len(), parts.index.len() / 12, "{code} 的格数");
            for (key, value) in map {
                let part = parts
                    .get(key)
                    .unwrap_or_else(|| panic!("{code} 的 {key} 在目录里"));
                assert_eq!(
                    &crate::json::from_str::<crate::json::Value>(part).unwrap(),
                    value,
                    "{code} 的 {key}"
                );
            }
            assert!(parts.get("没有这一格").is_none());
            assert!(parts.get("").is_none());
        }
    }

    /// 只读几格的结构：报的错同照整份读。
    #[test]
    fn a_shared_struct_reads_only_its_own_parts_with_the_same_errors() {
        let json = r#"{"a":"x","b":[1],"small":7,"z":{"q":1}}"#;
        // 手写这一份的目录：名字的头、值的头、值的尾。
        let mut index = Vec::new();
        for (key, start, end) in [
            (2usize, 5usize, 8usize),
            (10, 13, 16),
            (18, 25, 26),
            (28, 31, 38),
        ] {
            for n in [key, start, end] {
                index.extend_from_slice(&u32::try_from(n).unwrap().to_le_bytes());
            }
        }
        let index: &'static [u8] = Vec::leak(index);
        let parts = Parts::new("t.json", json, index);
        assert_eq!(parts.get("a"), Some(r#""x""#));
        assert_eq!(parts.get("z"), Some(r#"{"q":1}"#));
        crate::config::read::texts! {
            @shared
            /// 测试用的。
            #[derive(Debug)]
            pub struct Two {
                /// 一个数。
                pub small: u16,
                /// 一句。
                pub a: String,
            }
        }
        let two: Two = parts.parse().unwrap();
        assert_eq!((two.small, two.a.as_str()), (7, "x"));
        crate::config::read::texts! {
            @shared
            /// 测试用的：类型不对。
            #[derive(Debug)]
            #[expect(dead_code, reason = "只拿它读不成，字段不读")]
            pub struct Bad {
                /// 是一列，不是字。
                pub b: String,
            }
        }
        assert_eq!(
            parts.parse::<Bad>().unwrap_err(),
            crate::config::read::parse::<Bad>("t.json", json).unwrap_err()
        );
        crate::config::read::texts! {
            @shared
            /// 测试用的：缺了一格。
            #[derive(Debug)]
            #[expect(dead_code, reason = "只拿它读不成，字段不读")]
            pub struct Missing {
                /// 没有这一格。
                pub c: String,
            }
        }
        assert_eq!(
            parts.parse::<Missing>().unwrap_err(),
            "resources/t.json 读不懂：缺了 c"
        );
    }
}
