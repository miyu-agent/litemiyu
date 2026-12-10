//! 旧日志里的时刻（旧内核 `kernel/time.rs`）：`2026-11-26T11:27:50.382Z` 这样的 UTC 写法，毫秒三位。换成 Unix 毫秒（新主干的 `at`）。

/// `YYYY-MM-DDTHH:MM:SS(.fff)?Z` 换成 Unix 毫秒；写法不对的交回 `None`。
pub fn parse_ms(text: &str) -> Option<u64> {
    let b = text.as_bytes();
    if b.len() < 20
        || b[4] != b'-'
        || b[7] != b'-'
        || b[10] != b'T'
        || b[13] != b':'
        || b[16] != b':'
    {
        return None;
    }
    let num = |from: usize, to: usize| -> Option<u64> {
        let part = text.get(from..to)?;
        part.bytes()
            .all(|c| c.is_ascii_digit())
            .then(|| part.parse().ok())?
    };
    let (year, month, day) = (num(0, 4)?, num(5, 7)?, num(8, 10)?);
    let (hour, minute, second) = (num(11, 13)?, num(14, 16)?, num(17, 19)?);
    let rest = &text[19..];
    let (frac, zone) = match rest.strip_prefix('.') {
        Some(r) => {
            let digits = r.bytes().take_while(u8::is_ascii_digit).count();
            let mut ms = 0u64;
            for (k, c) in r[..digits].bytes().take(3).enumerate() {
                ms += u64::from(c - b'0') * [100, 10, 1][k];
            }
            (ms, &r[digits..])
        }
        None => (0, rest),
    };
    if zone != "Z"
        || !(1..=12).contains(&month)
        || !(1..=31).contains(&day)
        || hour > 23
        || minute > 59
        || second > 60
    {
        return None;
    }
    let days = days_from_civil(year as i64, month as i64, day as i64);
    let secs = days * 86_400 + (hour * 3600 + minute * 60 + second) as i64;
    u64::try_from(secs).ok().map(|s| s * 1000 + frac)
}

/// 公历的年月日到 1970-01-01 的天数（Howard Hinnant 的算法）。
fn days_from_civil(y: i64, m: i64, d: i64) -> i64 {
    let y = if m <= 2 { y - 1 } else { y };
    let era = y.div_euclid(400);
    let yoe = y - era * 400;
    let mp = (m + 9) % 12;
    let doy = (153 * mp + 2) / 5 + d - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146_097 + doe - 719_468
}

#[cfg(test)]
mod tests {
    use super::parse_ms;

    #[test]
    fn utc_stamps_become_unix_milliseconds() {
        assert_eq!(
            parse_ms("2026-11-26T11:27:50.382Z"),
            Some(1_795_692_470_382)
        );
        assert_eq!(parse_ms("1970-01-01T00:00:00Z"), Some(0));
        assert_eq!(parse_ms("2000-02-29T23:59:59.999Z"), Some(951_868_799_999));
        assert_eq!(parse_ms("2026-11-26 11:27:50Z"), None);
        assert_eq!(parse_ms("2026-11-26T11:27:50.382+08:00"), None);
    }
}
