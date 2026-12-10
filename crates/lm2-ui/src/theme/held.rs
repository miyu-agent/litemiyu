//! 测试里定住一条线程看到的代数（FL-1）。代数（[`super::generation`]）是整个测试程序共用的，并行跑的别的测试会让它加一
//! （`local` 和 `markdown/paths.rs` 演挂死的盘的三条测试，开问以后约 3 秒结果晚到）；数「沿用了、没有重排」的测试碰上了，
//! 缓存的键对不上，就整段重排，偶尔红。这种测试开头定住代数；测换色、晚到的结果让行重排的测试不定住。

use std::cell::Cell;

thread_local! {
    /// 这条线程定住的代数；没有定住的是 `None`。
    static HELD: Cell<Option<u64>> = const { Cell::new(None) };
}

/// 这条线程定住的代数。
pub(super) fn current() -> Option<u64> {
    HELD.with(Cell::get)
}

/// 这条线程看到的代数定在现在的值，交回的守卫放掉时恢复。
#[must_use = "守卫放掉时代数就不定住了"]
pub fn hold_generation() -> HeldGeneration {
    let now = super::generation();
    HeldGeneration(HELD.with(|held| held.replace(Some(now))))
}

/// [`hold_generation`] 交回的守卫：放掉时恢复这条线程原来定住的（没有定住的恢复成不定住）。
pub struct HeldGeneration(Option<u64>);

impl Drop for HeldGeneration {
    fn drop(&mut self) {
        HELD.with(|held| held.set(self.0));
    }
}
