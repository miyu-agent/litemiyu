//! 时间换算（不用 jiff，自己换算）：公历的年月日、星期、本机时区比 UTC 早多少秒（读 TZif 文件，
//! 和 POSIX 的规则：`clock/posix.rs`）。
//! 给模型看的环境说明（`prompt.rs`）和全屏界面（`lm2-ui` 的 `time.rs`）共用。

/// 公历的日期（`2026-11-24`）和时分（`22:20`）。
pub fn civil(t: i64) -> (String, String) {
    let secs = t.rem_euclid(86400);
    let (y, m, d) = date(t.div_euclid(86400));
    (
        format!("{y:04}-{m:02}-{d:02}"),
        format!("{:02}:{:02}", secs / 3600, secs % 3600 / 60),
    )
}

/// 从 1970-01-01 起第几天是哪年哪月哪日（Howard Hinnant 的 civil_from_days）。
pub fn date(days: i64) -> (i64, u32, u32) {
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let y = yoe + era * 400 + i64::from(m <= 2);
    (y, m as u32, d as u32)
}

/// 哪年哪月哪日是从 1970-01-01 起第几天（Howard Hinnant 的 days_from_civil，[`date`] 反过来）。
pub fn days(y: i64, m: u32, d: u32) -> i64 {
    let y = if m <= 2 { y - 1 } else { y };
    let era = y.div_euclid(400);
    let yoe = y - era * 400;
    let m = i64::from(m);
    let doy = (153 * (if m > 2 { m - 3 } else { m + 9 }) + 2) / 5 + i64::from(d) - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146_097 + doe - 719_468
}

/// 现在离 1970-01-01 UTC 多少毫秒。
pub fn now_ms() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_millis() as i64)
}

pub fn weekday(t: i64) -> &'static str {
    ["Thu", "Fri", "Sat", "Sun", "Mon", "Tue", "Wed"][t.div_euclid(86400).rem_euclid(7) as usize]
}

/// 本地时间比 UTC 早多少秒：照 `TZ`（`:` 开头的文件名、时区名，或者 POSIX 的规则 `CST-8`）或者 `/etc/localtime` 的 TZif 文件。
/// 读不出系统的时区的是 `None`（TZ-2、TZ-3：环境那一行这时不写时间和时区；界面、日志、工具里的时刻照 UTC 算，调的地方写 `unwrap_or(0)`）。
/// `TZ` 设了却是空的，是明说要 UTC（同旧程序、POSIX），算读得出：`Some(0)`。
pub fn utc_offset(now: i64) -> Option<i64> {
    if std::env::var_os("TZ").is_some_and(|tz| tz.is_empty()) {
        return Some(0);
    }
    zone_data()
        .and_then(|data| tzif_offset(&data, now))
        .or_else(|| {
            // 没有时区文件的精简系统（容器里常见）上 `TZ=UTC` 读不到 `/usr/share/zoneinfo/UTC`，也不是带偏移的 POSIX 规则；
            // 这几个名字本身就说的是 UTC，算读得出。
            let tz = std::env::var("TZ").ok()?;
            names_utc(tz.trim_start_matches(':')).then_some(0)
        })
}

/// 本身就是 UTC 的时区名（tzdata 里链到 `Etc/UTC` 的那几个）。
fn names_utc(name: &str) -> bool {
    let name = name.strip_prefix("Etc/").unwrap_or(name);
    matches!(
        name,
        "UTC" | "UCT" | "GMT" | "GMT0" | "GMT+0" | "GMT-0" | "Universal" | "Zulu" | "Greenwich"
    )
}

/// 本机时区的数据（[`utc_offset`] 读的那一份）：设了 `TZ` 的照它（`:` 开头的文件名或者时区名；zoneinfo 里没有这个名字、又不是
/// 文件名的，交回 `TZ` 原样的字，由 [`tzif_offset`] 照 POSIX 的规则认，同旧程序经 jiff 的认法），没设的读 `/etc/localtime`。
/// Android 上时区名到系统打包的 `tzdata` 里找；那里没有 `/etc/localtime`，`TZ` 由起核心的应用照系统的时区设，没设的（在
/// Termux 里自己运行）照系统属性 `persist.sys.timezone`（`clock/android.rs` 的 `system_zone`）。
/// `TZ` 设了却是空的当 UTC（同旧程序）。读不了的是 `None`（当 UTC）。全屏界面读一次留着（几 kB），每算一个时刻不再读盘。
pub fn zone_data() -> Option<Vec<u8>> {
    match std::env::var("TZ") {
        Ok(tz) if tz.is_empty() => None,
        Ok(tz) => {
            let name = tz.trim_start_matches(':');
            if name.starts_with('/') {
                std::fs::read(name).ok()
            } else {
                let found = std::fs::read(format!("/usr/share/zoneinfo/{name}")).ok();
                // Android 没有 zoneinfo 目录，各个时区打包在系统的 `tzdata` 里（`clock/android.rs`）。
                #[cfg(target_os = "android")]
                let found = found.or_else(|| android::named(name));
                found.or_else(|| (!tz.starts_with(':')).then(|| tz.clone().into_bytes()))
            }
        }
        Err(_) => {
            #[cfg(target_os = "android")]
            if let Some(found) = android::system_zone().and_then(|name| android::named(&name)) {
                return Some(found);
            }
            std::fs::read("/etc/localtime").ok()
        }
    }
}

/// 从时区的数据里找 `now` 那一刻的偏移：TZif（RFC 8536；有第二版的读第二版，64 位的时刻），过了表里最后一次换算的照文件末尾的
/// 规则算（[`posix`]）；不是 TZif 的照 POSIX 的规则认（`TZ=CST-8`）。
pub fn tzif_offset(data: &[u8], now: i64) -> Option<i64> {
    if data.get(..4)? != b"TZif" {
        return posix::parse(std::str::from_utf8(data).ok()?).map(|rule| rule.offset(now));
    }
    fn be32(d: &[u8], at: usize) -> Option<i64> {
        Some(i64::from(i32::from_be_bytes(
            d.get(at..at + 4)?.try_into().ok()?,
        )))
    }
    fn count(d: &[u8], at: usize) -> Option<usize> {
        Some(u32::from_be_bytes(d.get(at..at + 4)?.try_into().ok()?) as usize)
    }
    let header = |d: &[u8]| -> Option<[usize; 6]> {
        Some([
            count(d, 20)?,
            count(d, 24)?,
            count(d, 28)?,
            count(d, 32)?,
            count(d, 36)?,
            count(d, 40)?,
        ])
    };
    // 各段的长度照头里的计数乘出来：计数来自文件，坏了的文件可以写到 2³² − 1，32 位的 `usize` 上直接乘会回绕、落到错的位置
    // （2026-11-28 帮手七十一），所以一律带检查地乘加，乘不下的当成读不懂。
    fn span(parts: &[(usize, usize)]) -> Option<usize> {
        parts.iter().try_fold(0usize, |sum, &(n, width)| {
            sum.checked_add(n.checked_mul(width)?)
        })
    }
    let [isut, isstd, leap, time, typ, chars] = header(data)?;
    let v1_len = span(&[
        (1, 44),
        (time, 5),
        (typ, 6),
        (chars, 1),
        (leap, 8),
        (isstd, 1),
        (isut, 1),
    ])?;
    let (d, wide) =
        if data.get(4).copied().unwrap_or(0) >= b'2' && data.len() > v1_len.checked_add(44)? {
            (&data[v1_len..], true)
        } else {
            (data, false)
        };
    let [isut, isstd, leap, time, typ, chars] = header(d)?;
    let size = if wide { 8 } else { 4 };
    let times = 44;
    let idx = span(&[(times, 1), (time, size)])?;
    let types = idx.checked_add(time)?;
    let mut pick = 0usize;
    let mut last = None;
    for i in 0..time {
        let at = times + i * size;
        let t = if wide {
            i64::from_be_bytes(d.get(at..at + 8)?.try_into().ok()?)
        } else {
            be32(d, at)?
        };
        if t > now {
            break;
        }
        pick = usize::from(*d.get(idx + i)?);
        last = Some(i);
    }
    if time == 0 && typ == 0 {
        return None;
    }
    // 过了最后一次换算（或者表是空的），第二版的文件末尾有规则的照规则算。
    if wide && (time == 0 || last == Some(time - 1)) {
        let end = span(&[
            (types, 1),
            (typ, 6),
            (chars, 1),
            (leap, size + 4),
            (isstd, 1),
            (isut, 1),
        ])?;
        if let Some(rule) = footer(d.get(end..)?) {
            return Some(rule.offset(now));
        }
    }
    be32(d, types + pick * 6)
}

/// TZif 末尾 `\n规则\n` 那一行；没有、读不懂的是 `None`（照表里的算）。
fn footer(tail: &[u8]) -> Option<posix::Rule> {
    let body = tail.strip_prefix(b"\n")?;
    let line = &body[..body.iter().position(|&c| c == b'\n')?];
    posix::parse(std::str::from_utf8(line).ok()?)
}

#[cfg(any(test, target_os = "android"))]
mod android;
mod posix;

#[cfg(target_os = "android")]
pub(crate) use android::system_property;

#[cfg(test)]
mod tests {
    use super::*;

    /// 本身就是 UTC 的名字（TZ-2）：没有时区文件时也算读得出；别的名字、带偏移的、中文表情的不算。
    #[test]
    fn utc_names_count_as_known() {
        for name in ["UTC", "Etc/UTC", "GMT", "Etc/GMT0", "Zulu", "Universal"] {
            assert!(names_utc(name), "{name}");
        }
        for name in [
            "Asia/Tokyo",
            "UTC+8",
            "Etc/GMT-9",
            "utc",
            "",
            "协调世界时🙂",
        ] {
            assert!(!names_utc(name), "{name}");
        }
    }

    #[test]
    fn dates() {
        assert_eq!(civil(0), ("1970-01-01".to_owned(), "00:00".to_owned()));
        assert_eq!(
            civil(1_795_901_400),
            ("2026-11-28".to_owned(), "21:30".to_owned())
        );
        assert_eq!(weekday(0), "Thu");
        assert_eq!(weekday(1_795_901_400), "Sat");
    }

    #[test]
    fn tokyo_offset() {
        let Ok(data) = std::fs::read("/usr/share/zoneinfo/Asia/Tokyo") else {
            eprintln!("没有 /usr/share/zoneinfo/Asia/Tokyo，跳过");
            return;
        };
        assert_eq!(tzif_offset(&data, 1_795_901_400), Some(9 * 3600));
    }

    /// 一份只有一种偏移、没有换算的第二版 TZif（瘦的 zoneinfo 就是表里只到规则固定下来为止），末尾带规则 `footer`。
    fn slim(footer: &str) -> Vec<u8> {
        let mut block = Vec::new();
        block.extend_from_slice(b"TZif2");
        block.extend_from_slice(&[0; 15]);
        // isut、isstd、leap、time、type、chars。
        for n in [0u32, 0, 0, 0, 1, 4] {
            block.extend_from_slice(&n.to_be_bytes());
        }
        block.extend_from_slice(&(-5 * 3600i32).to_be_bytes());
        block.extend_from_slice(&[0, 0]);
        block.extend_from_slice(b"EST\0");
        let mut data = block.clone();
        data.extend_from_slice(&block);
        data.extend_from_slice(format!("\n{footer}\n").as_bytes());
        data
    }

    /// 2026-11-27 帮手三十九：过了表里最后一次换算照文件末尾的规则算，`TZ` 写成 POSIX 规则的照规则算（旧程序经 jiff 都这样）。
    #[test]
    fn the_footer_rule_and_posix_tz_strings_count() {
        const SUMMER: i64 = 1_782_864_000;
        const WINTER: i64 = 1_768_435_200;
        let ny = slim("EST5EDT,M3.2.0,M11.1.0");
        assert_eq!(tzif_offset(&ny, SUMMER), Some(-4 * 3600));
        assert_eq!(tzif_offset(&ny, WINTER), Some(-5 * 3600));
        assert_eq!(
            tzif_offset(&slim(""), SUMMER),
            Some(-5 * 3600),
            "没有规则的照表"
        );
        assert_eq!(tzif_offset(b"CST-8", WINTER), Some(8 * 3600));
        assert_eq!(tzif_offset(b"Nowhere/Zone", WINTER), None);
    }

    /// 2026-11-28 帮手七十一：头里的计数写到最大的坏文件不崩（32 位上原来乘法回绕，测试的编法下当场报溢出；发版的编法下
    /// 悄悄落到错的位置），交回读不懂，或者第一版那一段读得通时照它交回的偏移。第一份头、第二份头的六个计数各试一遍。
    #[test]
    fn a_header_with_huge_counts_is_unreadable_not_a_panic() {
        let good = slim("EST5EDT,M3.2.0,M11.1.0");
        let second = good.windows(5).rposition(|w| w == b"TZif2").unwrap();
        for start in [0, second] {
            for at in 0..6 {
                let mut data = good.clone();
                let field = start + 20 + at * 4;
                data[field..field + 4].copy_from_slice(&u32::MAX.to_be_bytes());
                let got = tzif_offset(&data, 1_782_864_000);
                assert!(
                    matches!(got, None | Some(-18_000)),
                    "从 {start} 起第 {at} 个计数：{got:?}"
                );
            }
        }
    }

    #[test]
    fn days_and_dates_round_trip() {
        for d in [
            -800_000_i64,
            -1,
            0,
            1,
            59,
            60,
            365,
            20_000,
            20_782,
            2_932_896,
        ] {
            let (y, m, day) = date(d);
            assert_eq!(days(y, m, day), d, "{y}-{m}-{day}");
        }
        assert_eq!(days(2026, 11, 28), 1_795_901_400 / 86400);
    }
}
