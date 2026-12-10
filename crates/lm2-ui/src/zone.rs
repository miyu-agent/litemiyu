//! 本机时区（正文的钟、循环的时刻、会话列表的分段）：照 `TZ` 或 `/etc/localtime` 的 TZif 文件读一次留着（旧程序在
//! `lm_engine::zone`，读法在 `lm2_core::clock::zone_data`）。读不了的当 UTC，不报错、不崩。

use std::sync::OnceLock;

use crate::time::{TimeZone, Timestamp, Zoned};

/// 本机时区：第一次用时读，之后一直用这一份。
pub fn local() -> &'static TimeZone {
    static ZONE: OnceLock<TimeZone> = OnceLock::new();
    ZONE.get_or_init(|| lm2_core::clock::zone_data().map_or(TimeZone::UTC, TimeZone::tzif))
}

/// 现在，在本机时区里。
pub fn now() -> Zoned {
    Timestamp::now().to_zoned(local().clone())
}
