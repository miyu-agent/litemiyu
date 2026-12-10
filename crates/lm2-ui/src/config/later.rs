//! 用到时才读的一格（[`Later`]，2026-11-27 帮手五十一）：界面上别的字（[`super::Texts`]）里的帮助框、抽屉、后台任务、原因这
//! 些大格，读 [`super::Texts`] 时只记下它在原文里的那一段（[`super::parts::Parts`]），头一次用到才照它读、查、造。说一句「你好」
//! 那一轮只用到收尾行、Markdown、侧边栏那几格：别的格的读法、造出来的字都不进内存（红线 2）。
//!
//! 取的地方不用改：`text().drawer.title` 照旧写，[`Later`] 照 [`Deref`] 交出里面那一份。要抄里面那一份的写
//! `SessionTexts::clone(&text().sessions)`（`text().sessions.clone()` 抄的是 [`Later`] 本身）。

use std::any::Any;
use std::marker::PhantomData;
use std::ops::Deref;
use std::sync::OnceLock;

use super::parts::Parts;
use super::read::{Fields, Kind, Read, check};
use crate::json::Value;

/// 读好的那一份，不带类型：几十种格共用一份「第一次用到时读」的代码（[`init`]），每种格只多一个造法（[`boxed`]）和取出来
/// 时核对类型的几条指令。原来每种格各带一份 `OnceLock` 的读法，加起来二十多 kB。
type Slot = Box<dyn Any + Send + Sync>;

/// 用到时才读的一格：读好了的，或者还没读的（原文的哪一份、哪一格）。
pub struct Later<T> {
    /// 还没读时从哪读：哪一份、哪一格。读好了的（不是照分段读的）没有。
    from: Option<(Parts, &'static str)>,
    /// 读好的（一个 `T`）。
    cell: OnceLock<Slot>,
    /// 里面是 `T`。
    kind: PhantomData<fn() -> T>,
}

impl<T: Send + Sync + 'static> Later<T> {
    /// 已经读好的。
    pub fn ready(value: T) -> Self {
        Self {
            from: None,
            cell: OnceLock::from(Box::new(value) as Slot),
            kind: PhantomData,
        }
    }
}

impl<T> Later<T> {
    /// 用到时才照 `parts` 的 `key` 那一格读的。
    pub const fn part(parts: Parts, key: &'static str) -> Self {
        Self::part_of(Some((parts, key)))
    }
}

impl<T: Read + Send + Sync + 'static> Deref for Later<T> {
    type Target = T;

    /// 头一次用到时照记下的那一格读。
    ///
    /// # Panics
    ///
    /// 编进程序的那一份读不懂（安装坏了才会有，测试把每一格都读一遍，`config/later.rs` 的测试）。
    fn deref(&self) -> &T {
        init(&self.cell, self.from, &T::KIND, boxed::<T>)
            .downcast_ref()
            .expect("里面是这一种")
    }
}

/// 照查过的值造一个 `T`，装成不带类型的一份。
fn boxed<T: Read + Send + Sync + 'static>(value: Value) -> Slot {
    Box::new(T::build(value))
}

/// 读好了的照旧交回；没读的照 `from` 那一格读成值、照 `kind` 查（报的错同照整份读：`resources/<哪一份> 读不懂：<哪一格>…`），
/// 再交 `build` 造。
///
/// # Panics
///
/// 编进程序的那一份读不懂。
fn init<'a>(
    cell: &'a OnceLock<Slot>,
    from: Option<(Parts, &'static str)>,
    kind: &'static Kind,
    build: fn(Value) -> Slot,
) -> &'a Slot {
    cell.get_or_init(|| {
        let (parts, key) = from.expect("没读好的都记着从哪读");
        let value = parts
            .value(key)
            .and_then(|value| {
                check(&value, kind, key)
                    .map_err(|e| format!("resources/{} 读不懂：{e}", parts.name))?;
                Ok(value)
            })
            .expect("编进程序的界面字读得懂");
        build(value)
    })
}

impl<T: Read + Send + Sync + 'static> Read for Later<T> {
    const KIND: Kind = Kind::Later { item: &T::KIND };

    fn build(value: Value) -> Self {
        // 同 [`Deref`] 那一路用一份造法（[`boxed`]），不另展开一份。
        Self {
            from: None,
            cell: OnceLock::from(boxed::<T>(value)),
            kind: PhantomData,
        }
    }

    /// 照分段读的（[`Parts::parse`]）：只记下那一格；别的照查过的值造。
    fn take(fields: &mut Fields, name: &'static str) -> Self {
        match fields.parts() {
            Some(parts) => Self::part(parts, name),
            None => Self::build(fields.value(name)),
        }
    }
}

/// 抄一份：读好了的连读好的一起抄，没读的抄从哪读。
impl<T: Read + Clone + Send + Sync + 'static> Clone for Later<T> {
    fn clone(&self) -> Self {
        match self.cell.get() {
            Some(_) => Self::ready(T::clone(self)),
            None => Self::part_of(self.from),
        }
    }
}

impl<T> Later<T> {
    /// 读过了没有（测试守着说一句那一轮不读大格）。
    #[cfg(test)]
    pub fn read_yet(&self) -> bool {
        self.cell.get().is_some()
    }

    /// 还没读的一份，从 `from` 读。
    const fn part_of(from: Option<(Parts, &'static str)>) -> Self {
        Self {
            from,
            cell: OnceLock::new(),
            kind: PhantomData,
        }
    }
}

/// 照里面那一份写（还没读的先读）。
impl<T: Read + std::fmt::Debug + Send + Sync + 'static> std::fmt::Debug for Later<T> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        (**self).fmt(f)
    }
}

#[cfg(test)]
mod tests {
    use crate::config::Config;
    use crate::language::LanguageTable;

    /// 每种语言、每一格都读得懂（原来读 [`crate::config::Texts`] 时整份一起查；现在用到时才读，这里替它先查一遍）。
    #[test]
    fn every_later_part_reads_in_every_language() {
        let table = LanguageTable::builtin().unwrap();
        for code in table.codes() {
            for auto in [true, false] {
                let config = Config::load(&table.find(code).unwrap(), auto).unwrap();
                // `Debug` 把每一格都写出来：还没读的读一遍，读不懂的当场崩。
                let all = format!("{:?}", config.text());
                assert!(all.contains("Labels"), "{code}");
            }
        }
    }

    /// 拿到别的字时大格一个都不读：用到哪一格读哪一格（红线 2：说一句那一轮只用收尾行、Markdown、侧边栏那几格）。
    #[test]
    fn taking_the_texts_reads_no_big_part_until_it_is_used() {
        let config = Config::builtin().unwrap();
        let text = config.text();
        assert!(!text.drawer.read_yet() && !text.help.read_yet() && !text.why.read_yet());
        assert!(!text.jobs.read_yet() && !text.markdown.read_yet() && !text.summary.read_yet());
        assert!(!text.done.is_empty(), "收尾行这种字照旧当场有");
        assert!(!text.markdown.image.is_empty());
        assert!(
            text.markdown.read_yet() && !text.drawer.read_yet(),
            "用哪一格读哪一格"
        );
        let copy = text.clone();
        assert!(
            copy.markdown.read_yet() && !copy.drawer.read_yet(),
            "抄的照样"
        );
        assert_eq!(copy.drawer.asking, text.drawer.asking);
    }
}
