//! 读旧日志时撤回跳过的行（2026-12-18）：花掉的照样记进账。撤回不退钱，同终端的底栏、侧边栏和核心的账（`price::bill`）。

use lm2_core::record::read::{Kind, Record};

use super::Book;

impl Book {
    /// 读旧日志时撤回跳过的一行：不读成推送（不算进哪一轮、不动上下文），花掉的照样记进累计和金额。撤回不退钱：终端的底栏、侧边栏
    /// 撤回以后照旧算撤掉的几轮，核心的账（`price::bill`，`usage_update` 的 `cost.amount` 照它）也不看撤回。
    pub fn skipped(&mut self, rec: &Record) {
        if !matches!(rec.kind, Kind::Assistant | Kind::Spent) {
            return;
        }
        if self.prices.is_none() {
            self.prices = self.paths.clone().map(|p| self.tally.prices(p));
        }
        self.tally.add_record(rec, self.prices.as_mut());
        // 同读成推送时：回答的用量算进累计，`spent`（辅助请求）只算金额（终端重开会话的 `Replay` 同样）。
        if rec.kind == Kind::Assistant {
            let u = crate::core::usage_of(&rec.usage);
            self.total.uncached += u.uncached;
            self.total.cache_read += u.cache_read;
            self.total.cache_write += u.cache_write;
            self.total.output += u.output;
        }
    }
}
