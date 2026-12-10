//! POSIX 的时区写法（`TZ=CST-8`、`TZ=EST5EDT,M3.2.0,M11.1.0`，RFC 8536 第 3.3 节的扩展也认：时刻可以带正负号、最多
//! 167 小时）。2026-11-27 帮手三十九加的，两处用：
//!
//! - `TZ` 写的不是 zoneinfo 里的名字、是这种规则的（OpenWrt 这类没有 zoneinfo 的系统就这么写）：旧程序经 jiff 认得，原来这里
//!   当 UTC；
//! - TZif 文件第二版以后末尾那一行规则：时刻过了表里最后一次换算以后照它算（瘦的 zoneinfo 只列到规则固定下来为止，旧程序经
//!   jiff 照它算，原来这里一直照最后一次换算的那一档）。
//!
//! 写的偏移是「比 UTC 晚多少」（`CST-8` 是东八区），交回的是比 UTC 早多少秒。

/// 规则里的一个日子：`Jn`（1～365，不算 2 月 29 日）、`n`（0～365，算）、`Mm.w.d`（m 月第 w 个星期 d，w 是 5 的是最后一个）。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Day {
    Julian(u32),
    Zero(u32),
    Month(u32, u32, u32),
}

/// 换的那一刻：哪天、那天的第几秒（当地时刻）。
type When = (Day, i64);

/// 读好的规则：标准时比 UTC 早多少秒；有夏令时的，夏令时早多少、哪天几时起、哪天几时止。
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct Rule {
    std: i64,
    dst: Option<(i64, When, When)>,
}

/// 读一条规则；不合写法的是 `None`。
pub(super) fn parse(text: &str) -> Option<Rule> {
    let mut s = text.as_bytes();
    name(&mut s)?;
    let std = -offset(&mut s)?;
    if s.is_empty() {
        return Some(Rule { std, dst: None });
    }
    name(&mut s)?;
    let dst = match s.first() {
        Some(b',') | None => std + 3600,
        _ => -offset(&mut s)?,
    };
    // 有夏令时、没写哪天换的：照美国的规矩（glibc、jiff 都这样）。
    let (start, end) = if s.is_empty() {
        ((Day::Month(3, 2, 0), 7200), (Day::Month(11, 1, 0), 7200))
    } else {
        eat(&mut s, b',')?;
        let start = when(&mut s)?;
        eat(&mut s, b',')?;
        let end = when(&mut s)?;
        (start, end)
    };
    s.is_empty().then_some(Rule {
        std,
        dst: Some((dst, start, end)),
    })
}

impl Rule {
    /// UTC 时刻 `now` 比 UTC 早多少秒。
    pub(super) fn offset(&self, now: i64) -> i64 {
        let Some((dst, start, end)) = self.dst else {
            return self.std;
        };
        let year = super::date((now + self.std).div_euclid(86400)).0;
        // 起的时刻照标准时写，止的时刻照夏令时写。
        let on = at(year, start) - self.std;
        let off = at(year, end) - dst;
        let summer = if on < off {
            now >= on && now < off
        } else {
            !(now >= off && now < on)
        };
        if summer { dst } else { self.std }
    }
}

/// 那一年 `day` 那天的 0 点（当地时刻的秒）加上 `time`。
fn at(year: i64, (day, time): (Day, i64)) -> i64 {
    let leap = (year % 4 == 0 && year % 100 != 0) || year % 400 == 0;
    let jan1 = super::days(year, 1, 1);
    let days = match day {
        Day::Julian(n) => jan1 + i64::from(n) - 1 + i64::from(leap && n >= 60),
        Day::Zero(n) => jan1 + i64::from(n),
        Day::Month(m, w, d) => {
            let first = super::days(year, m, 1);
            // 1970-01-01 是星期四（4）。
            let weekday = (first + 4).rem_euclid(7);
            let mut day = first + (i64::from(d) - weekday).rem_euclid(7) + (i64::from(w) - 1) * 7;
            let next = if m == 12 {
                super::days(year + 1, 1, 1)
            } else {
                super::days(year, m + 1, 1)
            };
            while day >= next {
                day -= 7;
            }
            day
        }
    };
    days * 86400 + time
}

fn eat(s: &mut &[u8], c: u8) -> Option<()> {
    let rest = s.strip_prefix(&[c])?;
    *s = rest;
    Some(())
}

/// 名字：三个以上的字母，或者 `<…>` 里的。
fn name(s: &mut &[u8]) -> Option<()> {
    if let Some(rest) = s.strip_prefix(b"<") {
        let close = rest.iter().position(|&c| c == b'>')?;
        (close >= 3).then_some(())?;
        *s = &rest[close + 1..];
        return Some(());
    }
    let n = s.iter().take_while(|c| c.is_ascii_alphabetic()).count();
    (n >= 3).then_some(())?;
    *s = &s[n..];
    Some(())
}

fn number(s: &mut &[u8]) -> Option<i64> {
    let n = s.iter().take_while(|c| c.is_ascii_digit()).count();
    if n == 0 {
        return None;
    }
    let value = std::str::from_utf8(&s[..n]).ok()?.parse().ok()?;
    *s = &s[n..];
    Some(value)
}

/// `[+-]时[:分[:秒]]`，交回秒。
fn offset(s: &mut &[u8]) -> Option<i64> {
    let sign = match s.first() {
        Some(b'-') => {
            *s = &s[1..];
            -1
        }
        Some(b'+') => {
            *s = &s[1..];
            1
        }
        _ => 1,
    };
    let hours = number(s)?;
    let mut secs = hours * 3600;
    for unit in [60, 1] {
        if eat(s, b':').is_none() {
            break;
        }
        secs += number(s)? * unit;
    }
    (hours <= 167).then_some(sign * secs)
}

/// 一个换的时刻：日子，`/` 后面是几时（没写的是 2 点）。
fn when(s: &mut &[u8]) -> Option<(Day, i64)> {
    let day = match s.first()? {
        b'J' => {
            *s = &s[1..];
            let n = u32::try_from(number(s)?).ok()?;
            (1..=365).contains(&n).then_some(Day::Julian(n))?
        }
        b'M' => {
            *s = &s[1..];
            let m = u32::try_from(number(s)?).ok()?;
            eat(s, b'.')?;
            let w = u32::try_from(number(s)?).ok()?;
            eat(s, b'.')?;
            let d = u32::try_from(number(s)?).ok()?;
            ((1..=12).contains(&m) && (1..=5).contains(&w) && d <= 6)
                .then_some(Day::Month(m, w, d))?
        }
        _ => {
            let n = u32::try_from(number(s)?).ok()?;
            (n <= 365).then_some(Day::Zero(n))?
        }
    };
    let time = if eat(s, b'/').is_some() {
        offset(s)?
    } else {
        7200
    };
    Some((day, time))
}

#[cfg(test)]
mod tests {
    use super::parse;

    /// 2026-07-01 00:00 UTC、2026-01-15 00:00 UTC。
    const SUMMER: i64 = 1_782_864_000;
    const WINTER: i64 = 1_768_435_200;

    #[test]
    fn fixed_offsets() {
        assert_eq!(parse("CST-8").unwrap().offset(SUMMER), 8 * 3600);
        assert_eq!(
            parse("<+0330>-3:30").unwrap().offset(WINTER),
            3 * 3600 + 1800
        );
        assert_eq!(parse("UTC0").unwrap().offset(WINTER), 0);
        assert_eq!(parse("EST+5").unwrap().offset(WINTER), -5 * 3600);
        for bad in [
            "",
            "Nowhere/Zone",
            "CS-8",
            "CST",
            "CST-8,",
            "CST-8x",
            "<+03>",
        ] {
            assert_eq!(parse(bad), None, "{bad}");
        }
    }

    #[test]
    fn summer_time_rules() {
        let ny = parse("EST5EDT,M3.2.0,M11.1.0").unwrap();
        assert_eq!(ny.offset(SUMMER), -4 * 3600);
        assert_eq!(ny.offset(WINTER), -5 * 3600);
        assert_eq!(parse("EST5EDT").unwrap(), ny, "没写哪天的照美国的规矩");
        // 2026 年 3 月 8 日 2 点（当地）起：前一秒还是冬天，那一刻起是夏天。
        let start = 1_772_953_200;
        assert_eq!(ny.offset(start - 1), -5 * 3600);
        assert_eq!(ny.offset(start), -4 * 3600);
        let berlin = parse("CET-1CEST,M3.5.0,M10.5.0/3").unwrap();
        assert_eq!(berlin.offset(SUMMER), 2 * 3600);
        assert_eq!(berlin.offset(WINTER), 3600);
        // 南半球：夏令时跨年。
        let sydney = parse("AEST-10AEDT,M10.1.0,M4.1.0/3").unwrap();
        assert_eq!(sydney.offset(SUMMER), 10 * 3600);
        assert_eq!(sydney.offset(WINTER), 11 * 3600);
        let julian = parse("XST-1XDT,J60/0,J300/0").unwrap();
        assert_eq!(julian.offset(SUMMER), 2 * 3600);
    }
}
