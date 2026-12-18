//! 时刻和本机时区（替旧程序里的 `jiff` 和旧内核的 `lm_kernel::kernel::time::Timestamp`）：只有界面
//! 用到的几样，方法名照 `jiff`，搬来的代码不用改写法。公历换算、读 TZif 在 `lm2_core::clock`。
//!
//! - [`Timestamp`]：离 1970-01-01 UTC 的毫秒（旧内核的 `Timestamp` 也是毫秒，`from_unix_millis`、`unix_millis` 照它）。
//! - [`TimeZone`]：UTC，或者本机的 TZif 规则（读一次留着，`crate::zone`）。
//! - [`Zoned`]：一个时刻在一个时区里：日子（[`Date`]）、照 `strftime` 写（只认界面用的 `%Y %m %d %H %M %S`）。

use std::fmt;
use std::ops::{Add, Sub};
use std::str::FromStr;
use std::sync::Arc;
use std::time::Duration;

use lm2_core::clock;

/// 一个时刻：离 1970-01-01 UTC 的毫秒。
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Timestamp(i64);

/// 时刻超出范围（同 jiff 的报错，只说一句）。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct OutOfRange;

impl fmt::Display for OutOfRange {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("timestamp out of range")
    }
}

impl std::error::Error for OutOfRange {}

/// jiff 认的范围：公元前 9999 年到公元 9999 年（毫秒）。
const LIMIT_MS: i64 = 253_402_207_200_000;

impl Timestamp {
    /// 最早的（jiff 的 `Timestamp::MIN`）。
    pub const MIN: Timestamp = Timestamp(-377_705_116_800_000);

    /// 现在。
    pub fn now() -> Timestamp {
        Timestamp(clock::now_ms())
    }

    /// 照毫秒（jiff）。
    ///
    /// # Errors
    ///
    /// 超出 jiff 认的范围。
    pub fn from_millisecond(ms: i64) -> Result<Timestamp, OutOfRange> {
        if (Self::MIN.0..=LIMIT_MS).contains(&ms) {
            Ok(Timestamp(ms))
        } else {
            Err(OutOfRange)
        }
    }

    /// 照秒（jiff）。
    ///
    /// # Errors
    ///
    /// 超出范围。
    pub fn from_second(secs: i64) -> Result<Timestamp, OutOfRange> {
        secs.checked_mul(1000)
            .ok_or(OutOfRange)
            .and_then(Self::from_millisecond)
    }

    /// 照毫秒（旧内核的写法）；超出范围的是 `None`。
    pub fn from_unix_millis(ms: i64) -> Option<Timestamp> {
        Self::from_millisecond(ms).ok()
    }

    /// 毫秒（旧内核的写法）。
    pub fn unix_millis(self) -> i64 {
        self.0
    }

    /// 毫秒（jiff 的写法）。
    pub fn as_millisecond(self) -> i64 {
        self.0
    }

    /// 在时区 `tz` 里的样子。
    pub fn to_zoned(self, tz: TimeZone) -> Zoned {
        let offset = tz.offset(self.0.div_euclid(1000));
        Zoned { at: self, offset }
    }

    /// `self` 比 `earlier` 晚多久（早的是负的）。
    pub fn duration_since(self, earlier: Timestamp) -> SignedDuration {
        SignedDuration(self.0.saturating_sub(earlier.0))
    }
}

impl FromStr for Timestamp {
    type Err = OutOfRange;

    /// 只认 RFC 3339 的 UTC 写法：`2026-11-12T08:00:00Z`、`2026-11-12T08:00:00.123Z`（测试、事件里的写法）。
    fn from_str(text: &str) -> Result<Timestamp, OutOfRange> {
        let text = text.strip_suffix('Z').ok_or(OutOfRange)?;
        let (date, time) = text.split_once('T').ok_or(OutOfRange)?;
        let mut d = date.splitn(3, '-').map(number);
        let (Some(Some(y)), Some(Some(m)), Some(Some(day))) = (d.next(), d.next(), d.next()) else {
            return Err(OutOfRange);
        };
        let (hms, frac) = time.split_once('.').unwrap_or((time, ""));
        let mut t = hms.splitn(3, ':').map(number);
        let (Some(Some(h)), Some(Some(min)), Some(Some(s))) = (t.next(), t.next(), t.next()) else {
            return Err(OutOfRange);
        };
        // 秒的小数照前三位算毫秒，不够三位的后面补零。只认数字（2026-11-28 帮手八十八：原来补零以后按字节切前三个，小数里有
        // 多字节字就切在字的中间 panic）。
        if !frac.bytes().all(|b| b.is_ascii_digit()) {
            return Err(OutOfRange);
        }
        let ms = frac
            .bytes()
            .chain(*b"00")
            .take(3)
            .fold(0, |n, b| n * 10 + i64::from(b - b'0'));
        let (Ok(m), Ok(day)) = (u32::try_from(m), u32::try_from(day)) else {
            return Err(OutOfRange);
        };
        if !(1..=12).contains(&m) || !(1..=31).contains(&day) || h > 23 || min > 59 || s > 60 {
            return Err(OutOfRange);
        }
        let days = clock::days(y, m, day);
        Timestamp::from_millisecond(((days * 86400 + h * 3600 + min * 60 + s) * 1000) + ms)
    }
}

/// 时刻里的一个数：一到四位数字（年份最多四位，范围以外的算不认得，也免得往下算日子时溢出）；别的写法（正负号、空的、
/// 多字节字）是 `None`。
fn number(text: &str) -> Option<i64> {
    (!text.is_empty() && text.len() <= 4 && text.bytes().all(|b| b.is_ascii_digit()))
        .then(|| text.parse().ok())
        .flatten()
}

impl From<Timestamp> for std::time::SystemTime {
    fn from(at: Timestamp) -> Self {
        let span = Duration::from_millis(at.0.unsigned_abs());
        match at.0 >= 0 {
            true => std::time::UNIX_EPOCH + span,
            false => std::time::UNIX_EPOCH - span,
        }
    }
}

/// 带正负的一段时间（jiff 的 `SignedDuration`），毫秒。
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub struct SignedDuration(i64);

impl SignedDuration {
    /// 几秒。
    pub fn from_secs(secs: i64) -> SignedDuration {
        SignedDuration(secs.saturating_mul(1000))
    }

    /// 是负的。
    pub fn is_negative(self) -> bool {
        self.0 < 0
    }

    /// 不管正负有多长。
    pub fn unsigned_abs(self) -> Duration {
        Duration::from_millis(self.0.unsigned_abs())
    }
}

impl Add<SignedDuration> for Timestamp {
    type Output = Timestamp;
    fn add(self, d: SignedDuration) -> Timestamp {
        Timestamp(self.0.saturating_add(d.0))
    }
}

impl Sub<SignedDuration> for Timestamp {
    type Output = Timestamp;
    fn sub(self, d: SignedDuration) -> Timestamp {
        Timestamp(self.0.saturating_sub(d.0))
    }
}

/// 一个时区：UTC，或者照一份 TZif 规则（本机的）。
#[derive(Clone, Default)]
pub struct TimeZone(Option<Arc<Vec<u8>>>);

impl fmt::Debug for TimeZone {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match &self.0 {
            None => f.write_str("TimeZone(UTC)"),
            Some(_) => f.write_str("TimeZone(local)"),
        }
    }
}

impl TimeZone {
    /// UTC。
    pub const UTC: TimeZone = TimeZone(None);

    /// 照一份 TZif 文件的内容。
    pub fn tzif(data: Vec<u8>) -> TimeZone {
        TimeZone(Some(Arc::new(data)))
    }

    /// 时刻 `secs`（离 1970 年的秒）在这里比 UTC 早多少秒。读不懂规则的当 0。
    fn offset(&self, secs: i64) -> i64 {
        self.0
            .as_ref()
            .and_then(|data| clock::tzif_offset(data, secs))
            .unwrap_or(0)
    }
}

/// 一个时刻在一个时区里。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Zoned {
    at: Timestamp,
    /// 比 UTC 早多少秒。
    offset: i64,
}

impl Zoned {
    /// 这一刻（jiff 的 `Zoned::timestamp`）。
    pub fn timestamp(&self) -> Timestamp {
        self.at
    }

    /// 本地的秒（离 1970-01-01 00:00 本地）。
    fn local(&self) -> i64 {
        self.at.0.div_euclid(1000) + self.offset
    }

    /// 比 UTC 早多少秒（Android 上 ACP 报一轮开始的时刻写 RFC 3339 用，`remote/usage.rs`）。
    #[cfg(any(target_os = "android", test))]
    pub fn offset_seconds(&self) -> i64 {
        self.offset
    }

    /// 那一天。
    pub fn date(&self) -> Date {
        let (y, m, d) = clock::date(self.local().div_euclid(86400));
        Date { y, m, d }
    }

    /// 照 `strftime` 的写法写：认 `%Y`、`%m`、`%d`、`%H`、`%M`、`%S`、`%%`，别的原样。
    pub fn strftime(&self, format: &str) -> String {
        let date = self.date();
        let secs = self.local().rem_euclid(86400);
        let mut out = String::new();
        let mut chars = format.chars();
        while let Some(c) = chars.next() {
            if c != '%' {
                out.push(c);
                continue;
            }
            match chars.next() {
                Some('Y') => out.push_str(&format!("{:04}", date.y)),
                Some('m') => out.push_str(&format!("{:02}", date.m)),
                Some('d') => out.push_str(&format!("{:02}", date.d)),
                Some('H') => out.push_str(&format!("{:02}", secs / 3600)),
                Some('M') => out.push_str(&format!("{:02}", secs % 3600 / 60)),
                Some('S') => out.push_str(&format!("{:02}", secs % 60)),
                Some('%') => out.push('%'),
                Some(other) => {
                    out.push('%');
                    out.push(other);
                }
                None => out.push('%'),
            }
        }
        out
    }
}

/// 公历的一天。
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub struct Date {
    y: i64,
    m: u32,
    d: u32,
}

/// 照年月日造一天（jiff 的 `civil::date`；测试用）。
#[cfg(test)]
pub fn date(y: i16, m: i8, d: i8) -> Date {
    Date {
        y: i64::from(y),
        m: u32::try_from(m).unwrap_or(1),
        d: u32::try_from(d).unwrap_or(1),
    }
}

/// 两天之间差几天（jiff 的 `Span` 界面只用 `get_days`）。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Span(i64);

impl Span {
    /// 几天。
    pub fn get_days(self) -> i64 {
        self.0
    }
}

impl Date {
    /// `self` 比 `earlier` 晚几天（jiff 的 `since`，单位是天）。
    ///
    /// # Errors
    ///
    /// 不会出错；留着 `Result` 照 jiff 的样子。
    pub fn since(self, earlier: Date) -> Result<Span, OutOfRange> {
        Ok(Span(
            clock::days(self.y, self.m, self.d) - clock::days(earlier.y, earlier.m, earlier.d),
        ))
    }
}

#[cfg(test)]
mod tests {
    use super::{TimeZone, Timestamp, date};

    #[test]
    fn rfc3339_utc_reads_and_formats_back() {
        let at: Timestamp = "2026-11-12T08:05:09Z".parse().expect("认得");
        let zoned = at.to_zoned(TimeZone::UTC);
        assert_eq!(zoned.strftime("%Y-%m-%d %H:%M:%S"), "2026-11-12 08:05:09");
        assert_eq!(zoned.date(), date(2026, 11, 12));
        let ms: Timestamp = "2026-11-12T08:05:09.25Z".parse().expect("认得");
        assert_eq!(ms.as_millisecond() - at.as_millisecond(), 250);
        assert!("2026-11-12 08:05:09".parse::<Timestamp>().is_err());
        for bad in [
            "2026-11-12T08:05:09.中Z",
            "2026-11-12T08:05:09.1😀Z",
            "2026-11-12T08:05:09.é12Z",
        ] {
            assert!(
                bad.parse::<Timestamp>().is_err(),
                "小数带多字节字的不认、不崩：{bad}"
            );
        }
        assert_eq!(
            date(2026, 10, 19)
                .since(date(2026, 9, 19))
                .map(|s| s.get_days()),
            Ok(30)
        );
    }

    /// 读坏了的时刻（缓存文件里乱掉的抓取时刻这类）照不认得交错，不 panic（2026-11-28 帮手八十八）：秒的小数里有多字节字的
    /// 原来按字节切在字的中间。
    #[test]
    fn a_garbled_time_is_refused_not_a_panic() {
        for text in [
            "2026-11-12T08:00:00.1中Z",
            "2026-11-12T08:00:00.中Z",
            "2026-11-12T08:00:00.🙂Z",
            "2026-11-12T08:00:00.12😀Z",
            "2026-11-12T08:00:00.é5Z",
            // 模糊测试找到的最小输入。
            "0-0-0T4:0:0.ééZ",
            "2026-11-12T08:00:00.ééZ",
            "2026-11-12T08:00:00.-12Z",
            "2026-11-12T08:00:00.+1Z",
            "2026-11-12T08:00:0中Z",
            "２０２６-11-12T08:00:00Z",
            "2026-11-12T-1:00:00Z",
            "9223372036854775807-11-12T08:00:00Z",
            "2026-11-12T08:00:00中文Z",
            "时刻🙂Z",
        ] {
            assert!(text.parse::<Timestamp>().is_err(), "{text}");
        }
        let at: Timestamp = "2026-11-12T08:00:00Z".parse().expect("认得");
        for (text, ms) in [
            ("2026-11-12T08:00:00.1Z", 100),
            ("2026-11-12T08:00:00.12Z", 120),
            ("2026-11-12T08:00:00.123456789Z", 123),
        ] {
            let got: Timestamp = text.parse().expect(text);
            assert_eq!(got.as_millisecond() - at.as_millisecond(), ms, "{text}");
        }
    }

    #[test]
    fn a_zone_file_shifts_the_wall_clock() {
        let Ok(data) = std::fs::read("/usr/share/zoneinfo/Asia/Tokyo") else {
            eprintln!("没有 /usr/share/zoneinfo/Asia/Tokyo，跳过");
            return;
        };
        let at: Timestamp = "2026-11-12T20:00:00Z".parse().expect("认得");
        let zoned = at.to_zoned(TimeZone::tzif(data));
        assert_eq!(zoned.strftime("%m-%d %H:%M"), "11-13 05:00");
    }
}
