//! 第一屏用不到、头一次用到才读的一份资源（[`Soon`]，2026-11-27 帮手五十一）：斜杠命令（`commands.json`，按回车、开命令列表时
//! 才用）、运行状态行的词（`pulse.json`，跑起来才用）。起来时不读它们、不造它们（红线 1）；取的地方照旧写
//! `config.commands.read(…)`，[`Soon`] 照 [`Deref`] 交出里面那一份。

use std::ops::Deref;
use std::sync::OnceLock;

use crate::language::Language;

/// 照界面语言头一次用到才读的一份。
pub struct Soon<T> {
    /// 读好的。
    cell: OnceLock<T>,
    /// 照哪种语言读。
    language: Language,
    /// 怎么读。
    make: fn(&Language) -> Result<T, String>,
}

impl<T> Soon<T> {
    /// 照 `language` 用 `make` 读的一份，用到时才读。
    pub fn new(language: &Language, make: fn(&Language) -> Result<T, String>) -> Self {
        Self {
            cell: OnceLock::new(),
            language: language.clone(),
            make,
        }
    }
}

impl<T> Deref for Soon<T> {
    type Target = T;

    /// # Panics
    ///
    /// 编进程序的那一份读不懂（安装坏了才会有，测试守着：`config/tests.rs`）。
    fn deref(&self) -> &T {
        self.cell
            .get_or_init(|| (self.make)(&self.language).expect("编进程序的界面资源读得懂"))
    }
}

impl<T: Clone> Clone for Soon<T> {
    fn clone(&self) -> Self {
        Self {
            cell: self.cell.clone(),
            language: self.language.clone(),
            make: self.make,
        }
    }
}

/// 照里面那一份写（还没读的先读）。
impl<T: std::fmt::Debug> std::fmt::Debug for Soon<T> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        (**self).fmt(f)
    }
}
