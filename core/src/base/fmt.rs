//! 数字、时间、base64 的小函数（不用 `format!`）。

use crate::base::split::lean;
use core::sync::atomic::{AtomicU8, Ordering::Relaxed};

use super::opt::split;
use super::split::boot;
#[cfg(target_os = "macos")]
use super::mac as libc;

fn digits(mut n: u64, buf: &mut [u8; 20]) -> &str {
    let mut i = buf.len();
    loop {
        i -= 1;
        buf[i] = b'0' + (n % 10) as u8;
        n /= 10;
        if n == 0 {
            break;
        }
    }
    // SAFETY: 写进去的都是 ASCII 数字。
    unsafe { core::str::from_utf8_unchecked(&buf[i..]) }
}

/// 十进制写进 `out`。
pub fn u64(n: u64, out: &mut Vec<u8>) {
    out.extend_from_slice(digits(n, &mut [0; 20]).as_bytes());
}

/// 环境变量的值；没有设的、不是 UTF-8 的是空的。
#[boot]
#[inline(never)]
pub fn utf8(value: Option<std::ffi::OsString>) -> String {
    value.and_then(|v| v.into_string().ok()).unwrap_or_default()
}

/// `s` 的头 `n` 个字。
#[boot]
#[inline(never)]
pub fn first(s: &str, n: usize) -> &str {
    let mut end = 0;
    s.chars().take(n).for_each(|c| end += c.len_utf8());
    &s[..end]
}

/// 几段字接到 `out` 后面。`String::extend` 每一种段数各抄一份，这里只有一份。
#[inline(never)]
pub fn put(out: &mut String, parts: &[&str]) {
    parts.iter().for_each(|p| out.push_str(p));
}

/// 不往终端写的字：控制字符（C0、DEL、C1），和改字的先后、本身看不见的双向控制字符：有的终端照它们把后面的字反着排。
/// 界面画正文、输出时照的也是它。
pub fn barred(c: char) -> bool {
    c.is_control() || matches!(c, '\u{61c}' | '\u{200e}' | '\u{200f}' | '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}')
}

/// 十进制接到字符串后面。
pub fn num(n: u64, out: &mut String) {
    out.push_str(digits(n, &mut [0; 20]));
}

/// [`fill`] 换进去的一段：字，或者一个数。
#[derive(Clone, Copy)]
pub enum Arg<'a> {
    S(&'a str),
    N(u64),
}

/// 照 `form` 拼一段字：里面的 `%` 依次换成 `args` 里的一项；换进 JSON 字符串里的写 `@`，会转义。
pub fn fill(form: &str, args: &[Arg]) -> String {
    let (mut out, mut args) = (Vec::new(), args.iter());
    for &b in form.as_bytes() {
        if b != b'%' && b != b'@' {
            out.push(b);
            continue;
        }
        match args.next() {
            Some(Arg::S(s)) if b == b'@' => super::json::esc_inner(s, &mut out),
            Some(Arg::S(s)) => out.extend_from_slice(s.as_bytes()),
            Some(&Arg::N(n)) => u64(n, &mut out),
            None => {}
        }
    }
    String::from_utf8(out).unwrap_or_default()
}

/// `45s`、`30m`、`2h` 是多少秒，只写数的也是秒；不是这样写的是 `None`。
#[cfg_attr(target_os = "android", lean)] // 平常走不到，那里平常的一段快满了
pub fn secs(s: &str) -> Option<u64> {
    let (n, unit) = match s.as_bytes() {
        [n @ .., b's'] => (n, 1),
        [n @ .., b'm'] => (n, 60),
        [n @ .., b'h'] => (n, 3600),
        n => (n, 1),
    };
    parse_u64(&s[..n.len()]).map(|n| n.saturating_mul(unit))
}

/// 反过来：`s` 秒写成说得完整的最大的单位，交回几个、哪一种（秒、分、时）。
#[cold]
pub fn whole(s: u32) -> (u64, usize) {
    let (mut n, mut unit) = (s, 0);
    while unit < 2 && n > 0 && n % 60 == 0 {
        (n, unit) = (n / 60, unit + 1);
    }
    (n as u64, unit)
}

/// 同上，写成配置里的样子；0 就是 `0`。
#[lean]
pub fn span_text(s: u32) -> String {
    let (n, unit) = whole(s);
    fill("%%", &[Arg::N(n), Arg::S(if n == 0 { "" } else { ["s", "m", "h"][unit] })])
}

/// 至少两位（前面补零）。
pub fn two(n: u64, out: &mut String) {
    if n < 10 {
        out.push('0');
    }
    num(n, out);
}

pub fn i64(n: i64, out: &mut String) {
    if n < 0 {
        out.push('-');
    }
    num(n.unsigned_abs(), out);
}

/// 小数读成多少个百万分之一，第七位小数四舍五入；负的、别的写法是 `None`。
#[boot]
pub fn micro(s: &str) -> Option<u64> {
    let (whole, part) = split(s, '.').unwrap_or((s, "0"));
    let mut n = parse_u64(whole)?;
    if part.is_empty() || !part.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    let digit = |i| part.as_bytes().get(i).map_or(0, |b| (b - b'0') as u64);
    for i in 0..6 {
        n = n.checked_mul(10)?.checked_add(digit(i))?;
    }
    n.checked_add((digit(6) >= 5) as u64)
}

/// `num / den` 取整，正好一半时取偶。
pub fn half_even(num: u64, den: u64) -> u64 {
    let (q, r) = (num / den, num % den);
    q + (r * 2 > den || (r * 2 == den && q % 2 == 1)) as u64
}

/// 十进制读数（整段都是数字才算）。
pub fn parse_u64(s: &str) -> Option<u64> {
    if s.is_empty() {
        return None;
    }
    s.bytes().try_fold(0u64, |n, c| n.checked_mul(10)?.checked_add(c.is_ascii_digit().then(|| (c - b'0') as u64)?))
}

/// 一块字节的末尾切在一个 UTF-8 的字中间的话，这个字已经有了几个字节；没有切着的是 0。
#[cold]
pub fn torn(b: &[u8]) -> usize {
    let from = |k: &usize| b[b.len() - k];
    (1..=b.len().min(3)).find(|k| from(k) & 0xC0 != 0x80).filter(|k| from(k).leading_ones() as usize > *k).unwrap_or(0)
}

/// 切下 `s` 开头合 `f` 的那些字节。
#[lean]
fn cut<'a>(s: &mut &'a [u8], f: fn(&u8) -> bool) -> &'a [u8] {
    let (head, rest) = s.split_at(s.iter().take_while(|c| f(c)).count());
    *s = rest.trim_ascii_start();
    head
}

/// 开头写着的一段时间，换成毫秒：`20`、`1.5`、`500ms`、`7.66s`、`6m0s`、`20 seconds`；没写单位的一个算 `unit` 毫秒，小数往上取整。
/// 开头不是数的没有。
#[lean]
pub fn span(s: &[u8], unit: u64) -> Option<u64> {
    let (mut s, mut sum) = (s.trim_ascii_start(), None);
    while s.first().is_some_and(u8::is_ascii_digit) {
        // 封顶在 u32，后面乘了不溢出。
        let mut n = cut(&mut s, u8::is_ascii_digit).iter().fold(0, |n, c| (10 * n + (c - b'0') as u64).min(u32::MAX as u64));
        n += (cut(&mut s, |c| !c.is_ascii_alphabetic() && !c.is_ascii_whitespace()).len() > 1) as u64;
        n *= match cut(&mut s, u8::is_ascii_alphabetic) {
            b"ms" | [b'm', b'i', b'l', ..] => 1,
            [b's', ..] => 1000,
            [b'm', ..] => 60_000,
            [b'h', ..] => 3_600_000,
            [b'd', ..] => 86_400_000,
            _ => unit,
        };
        sum = Some(n.saturating_add(sum.unwrap_or(0)));
    }
    sum
}

/// `b` 接到 `to` 后面，`to` 至多留 `max` 个字节。
#[inline(never)]
pub fn keep(to: &mut Vec<u8>, b: &[u8], max: usize) {
    to.extend_from_slice(&b[..b.len().min(max.saturating_sub(to.len()))]);
}

/// `text` 里的 `\r\n` 换成 `\n`。
#[lean]
pub fn unix(text: &str) -> String {
    text.replace("\r\n", "\n")
}

/// 一段字节的指纹（FNV-1a）。记忆的文件夹照它起名：不能改。
pub fn fnv(bytes: &[u8]) -> u64 {
    bytes.iter().fold(0xcbf2_9ce4_8422_2325, |h, &b| (h ^ b as u64).wrapping_mul(0x0100_0000_01b3))
}

/// `word` 头一次出现在 `text` 的哪里，不分大小写。
pub fn find(text: &[u8], word: &[u8]) -> Option<usize> {
    (0..(text.len() + 1).saturating_sub(word.len())).find(|&i| text[i..].iter().zip(word).all(|(a, b)| a.eq_ignore_ascii_case(b)))
}

/// 编辑距离，超过 2 的不细算。
#[lean]
pub fn near(a: &str, b: &str) -> usize {
    let (a, b): (Vec<char>, Vec<char>) = (a.chars().collect(), b.chars().collect());
    if a.len().abs_diff(b.len()) > 2 {
        return 3;
    }
    let mut row: Vec<usize> = (0..=b.len()).collect();
    for i in 1..=a.len() {
        let mut prev = row[0];
        row[0] = i;
        for j in 1..=b.len() {
            let cur = row[j];
            row[j] = (prev + usize::from(a[i - 1] != b[j - 1])).min(row[j] + 1).min(row[j - 1] + 1);
            prev = cur;
        }
    }
    row[b.len()]
}

/// 有空白的路径写进消息里加了引号，这里去掉。
#[cold]
pub fn unquoted(path: &str) -> &str {
    path.strip_prefix(['\'', '"']).map_or(path, #[cold] |s| s.get(..s.len().saturating_sub(1)).unwrap_or(s))
}

/// 这样写的一条路径收成的一块，上面写什么：`[main.rs]`，文件夹是 `[src/]`；根目录没有名字，写 `[/]`。
#[cold]
#[inline(never)]
pub fn chip(path: &str, dir: bool) -> String {
    let path = unquoted(path).trim_end_matches('/');
    ["[", &path[path.rfind('/').map_or(0, #[cold] |at| at + 1)..], if dir { "/]" } else { "]" }].concat()
}

/// base64，接到 `out` 后面（末尾不够三个字节的补 `=`）。
#[cold]
#[inline(never)]
pub fn base64(src: &[u8], out: &mut Vec<u8>) {
    const TABLE: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    for c in src.chunks(3) {
        let n = (c[0] as u32) << 16 | (*c.get(1).unwrap_or(&0) as u32) << 8 | *c.get(2).unwrap_or(&0) as u32;
        for k in 0..4 {
            out.push(if k <= c.len() { TABLE[(n >> (18 - 6 * k) & 63) as usize] } else { b'=' });
        }
    }
}

/// 小数点和后面的几位：`n` 是 `one`（10 的几次方）分之几，末尾的 0 不写，一位都没有的是空的。
#[cold]
pub fn part(n: u64, one: u64) -> String {
    // 1xxx 去掉头一位，前面的 0 就在。
    let all = fill("%", &[Arg::N(one + n)]);
    let some = all[1..].trim_end_matches('0');
    if some.is_empty() { String::new() } else { [".", some].concat() }
}

/// 解开标准的 base64；有别的字、长度不对的是 `None`。
#[cold]
#[inline(never)]
pub fn unbase64(src: &str) -> Option<Vec<u8>> {
    let ink = src.trim_end_matches('=');
    if !src.len().is_multiple_of(4) || src.len() - ink.len() > 2 {
        return None;
    }
    let (mut out, mut n, mut bits) = (Vec::with_capacity(ink.len() / 4 * 3 + 2), 0, 0);
    for b in ink.bytes() {
        let v = match b {
            b'A'..=b'Z' => b - b'A',
            b'a'..=b'z' => b - b'a' + 26,
            b'0'..=b'9' => b - b'0' + 52,
            b'+' => 62,
            b'/' => 63,
            _ => return None,
        };
        (n, bits) = (n << 6 | v as u32, bits + 6);
        if bits >= 8 {
            bits -= 8;
            out.push((n >> bits) as u8);
        }
    }
    // 剩下的几位要是 0：同一份内容只有一种写法。
    (n & ((1 << bits) - 1) == 0).then_some(out)
}

fn clock(id: libc::clockid_t) -> (i64, i64) {
    // SAFETY: ts 是合法的出参。
    let mut ts: libc::timespec = unsafe { core::mem::zeroed() };
    unsafe { libc::clock_gettime(id, &mut ts) };
    (ts.tv_sec as i64, ts.tv_nsec as i64)
}

/// Unix 毫秒。
#[inline(never)]
pub fn now_ms() -> u64 {
    let (s, ns) = clock(libc::CLOCK_REALTIME);
    (s * 1000 + ns / 1_000_000) as u64
}

/// Unix 微秒。
#[cold]
pub fn now_us() -> u64 {
    let (s, ns) = clock(libc::CLOCK_REALTIME);
    (s * 1_000_000 + ns / 1000) as u64
}

/// 单调钟的毫秒（只用来算间隔、定时器）。
pub fn mono_ms() -> u64 {
    let (s, ns) = clock(libc::CLOCK_MONOTONIC);
    (s * 1000 + ns / 1_000_000) as u64
}

/// 系统有没有时区信息：0 是要去盘上看一眼，1 是没有，2 是有。
static ZONED: AtomicU8 = AtomicU8::new(0);

/// 本地时间相对 UTC 的秒数；系统没有时区信息时是 `None`。有没有要到盘上看，每发一句话看一次就够；画一帧时用 [`local_minute`]，它不看。
pub fn utc_offset(now: i64) -> Option<i64> {
    ZONED.store(0, Relaxed);
    offset(now)
}

/// `/etc/localtime` 交给 C 库读没有事。它只在头一次读，看过没有事的不再看；写坏了的每次再看，修好了就算数。
#[cfg(not(target_os = "macos"))]
fn sound() -> bool {
    #[cfg(target_os = "linux")]
    {
        static SOUND: AtomicU8 = AtomicU8::new(0);
        if SOUND.load(Relaxed) == 0 {
            SOUND.store(super::zone::sound("/etc/localtime") as u8, Relaxed);
        }
        SOUND.load(Relaxed) != 0
    }
    #[cfg(not(target_os = "linux"))]
    true
}

#[cfg_attr(target_os = "android", lean)]
fn offset(now: i64) -> Option<i64> {
    if ZONED.load(Relaxed) == 0 {
        // Android 没有这个文件，是哪个地方问系统设的，见 `zone/pack.rs`。
        #[cfg(not(target_os = "macos"))]
        let known = cfg!(target_os = "android") || std::env::var_os("TZ").is_some() || std::fs::metadata("/etc/localtime").is_ok() && sound();
        #[cfg(target_os = "macos")]
        let known = super::zone::look("/etc/localtime", std::env::var_os("TZ").is_some());
        ZONED.store(1 + known as u8, Relaxed);
    }
    if ZONED.load(Relaxed) == 1 {
        return None;
    }
    #[cfg(any(target_os = "macos", target_os = "android"))]
    if let Some(early) = super::zone::offset(now) {
        return Some(early);
    }
    #[allow(deprecated)] // musl 的 time_t 以后改 64 位，这里跟着 libc 走。
    let t = now as libc::time_t;
    // SAFETY: 两个指针都指向合法的本地变量。
    let mut tm: libc::tm = unsafe { core::mem::zeroed() };
    if unsafe { libc::localtime_r(&t, &mut tm) }.is_null() {
        return None;
    }
    Some(tm.tm_gmtoff as i64)
}

/// 秒数拆成 (年, 月, 日, 时, 分, 星期几：0 是周日)。
pub fn civil(secs: i64) -> (i64, u64, u64, u64, u64, usize) {
    let days = secs.div_euclid(86400);
    let rem = secs.rem_euclid(86400) as u64;
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1460 + doe / 36524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = (doy - (153 * mp + 2) / 5 + 1) as u64;
    let m = (if mp < 10 { mp + 3 } else { mp - 9 }) as u64;
    let y = yoe + era * 400 + i64::from(m <= 2);
    let wd = (days.rem_euclid(7) + 4) % 7;
    (y, m, d, rem / 3600, rem % 3600 / 60, wd as usize)
}

/// 写到分钟：`2026-01-15 21:00`。
pub fn minute(secs: i64, out: &mut String) {
    let (y, m, d, h, mi, _) = civil(secs);
    i64(y, out);
    for (sep, n) in [('-', m), ('-', d), (' ', h), (':', mi)] {
        out.push(sep);
        two(n, out);
    }
}

/// 毫秒时刻照本机的时区写到分钟（不知道时区的照 UTC）。每一帧都用它，不碰盘；夏令时照那个时刻算。
pub fn local_minute(ms: u64, out: &mut String) {
    let secs = (ms / 1000).min(i64::MAX as u64) as i64;
    minute(secs.saturating_add(offset(secs).unwrap_or(0)), out);
}

/// 写给模型的本地时间和时区：(`Thu 2026-01-15 21:07`, `UTC+09:00`)。
pub fn stamp(now: i64, offset: i64, time: &mut String, zone: &mut String) {
    const WD: [&str; 7] = ["Sun", "Mon", "Tue", "Wed", "Thu", "Fri", "Sat"];
    let local = now + offset;
    time.push_str(WD[civil(local).5]);
    time.push(' ');
    minute(local, time);
    zone.push_str("UTC");
    zone.push(if offset < 0 { '-' } else { '+' });
    let a = offset.unsigned_abs();
    two(a / 3600, zone);
    zone.push(':');
    two(a % 3600 / 60, zone);
}

/// UUIDv7：48 位毫秒时间加随机数，`8-4-4-4-12`。
#[boot]
pub fn uuid_v7(out: &mut String) {
    use std::io::Read;
    let mut b = [0u8; 16];
    let ms = now_ms();
    let got = std::fs::File::open("/dev/urandom").and_then(|mut f| f.read_exact(&mut b[6..]));
    if got.is_err() {
        // 读不到随机数：拿单调钟和进程号凑，够区分同一毫秒里取的两个。
        let x = (mono_ms() << 20) ^ (std::process::id() as u64) ^ ((&b as *const _ as u64) << 7);
        b[8..].copy_from_slice(&x.to_le_bytes());
    }
    b[..6].copy_from_slice(&ms.to_be_bytes()[2..]);
    b[6] = b[6] & 0x0f | 0x70;
    b[8] = b[8] & 0x3f | 0x80;
    const H: &[u8; 16] = b"0123456789abcdef";
    for (i, x) in b.iter().enumerate() {
        if matches!(i, 4 | 6 | 8 | 10) {
            out.push('-');
        }
        out.push(H[(x >> 4) as usize] as char);
        out.push(H[(x & 15) as usize] as char);
    }
}

/// 是不是 `8-4-4-4-12` 的十六进制编号。
#[cold]
pub fn is_uuid(s: &str) -> bool {
    s.len() == 36
        && s.bytes().enumerate().all(|(i, c)| match i {
            8 | 13 | 18 | 23 => c == b'-',
            _ => c.is_ascii_hexdigit(),
        })
}

/// 编号的 16 个字节：几千个留在内存里，比写出来的 36 个字省一半多。不是编号的是 `None`。
#[lean]
pub fn pack(id: &str) -> Option<[u8; 16]> {
    let mut out = [0; 16];
    if !is_uuid(id) {
        return None;
    }
    for (i, d) in id.chars().filter_map(#[cold] |c| c.to_digit(16)).enumerate() {
        out[i / 2] = out[i / 2] << 4 | d as u8;
    }
    Some(out)
}

/// [`pack`] 的反面。
#[lean]
pub fn unpack(id: &[u8; 16]) -> String {
    let mut out = String::with_capacity(36);
    for (i, b) in id.iter().enumerate() {
        if matches!(i, 4 | 6 | 8 | 10) {
            out.push('-');
        }
        for d in [b >> 4, b & 15] {
            out.push((d + if d < 10 { b'0' } else { b'a' - 10 }) as char);
        }
    }
    out
}

/// 第 7 版编号里记着的时刻（毫秒）：头 48 位。
pub fn uuid_ms(id: &str) -> u64 {
    id.chars().filter_map(|c| c.to_digit(16)).take(12).fold(0, |n, d| n << 4 | d as u64)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn base64_goes_there_and_back() {
        for n in 0..70 {
            let src: Vec<u8> = (0..n).map(|i| (i * 37 + n) as u8).collect();
            let mut out = Vec::new();
            base64(&src, &mut out);
            assert_eq!(unbase64(core::str::from_utf8(&out).unwrap()), Some(src));
        }
        for bad in ["A", "AA", "AAA", "AAA ", "AA\nA", "A===", "====", "AAAA=", "AB==", "AAB=", "AA=A", "图片", "AA-_"] {
            assert_eq!(unbase64(bad), None, "{bad}");
        }
    }

    #[test]
    fn the_part_after_the_point_drops_its_last_zeros() {
        for (n, one, want) in [(0, 1000, ""), (120, 1000, ".12"), (7, 1000, ".007"), (999, 1000, ".999"), (1, 1_000_000_000_000, ".000000000001")] {
            assert_eq!(part(n, one), want);
        }
    }

    #[test]
    fn two_words_are_a_few_letters_apart() {
        for (a, b, n) in [("ask", "ask", 0), ("akk", "ask", 1), ("resme", "resume", 1), ("模型", "模形😀", 2), ("", "ab", 2), ("ab", "ba", 2), ("a", "abcd", 3), ("甲乙丙丁", "", 3)] {
            assert_eq!((near(a, b), near(b, a)), (n, n), "{a} {b}");
        }
    }

    #[test]
    fn a_decimal_is_read_in_millionths() {
        for (s, n) in [("0.15", 150_000), ("2", 2_000_000), ("0", 0), ("0.0000004", 0), ("0.0000005", 1), ("1.9999999", 2_000_000), ("007.50", 7_500_000)] {
            assert_eq!(micro(s), Some(n), "{s}");
        }
        for s in ["", ".", "1.", ".5", "-1", "+1", "1e3", "0.1.2", "一😀", "0.二", "99999999999999999999", "18446744073710"] {
            assert_eq!(micro(s), None, "{s}");
        }
    }

    #[test]
    fn a_character_cut_at_the_end_is_noticed() {
        for s in ["a", "é", "中", "😀"] {
            for n in 1..s.len() {
                assert_eq!(torn(&[b"\xff\xe4\xb8\xad", &s.as_bytes()[..n]].concat()), n, "{s} {n}");
                assert_eq!(torn(&s.as_bytes()[..n]), n, "{s} {n}");
            }
            assert_eq!(torn(s.as_bytes()), 0, "{s}");
        }
        // 不管后面接什么都不成字的：不等。
        for bad in [&b""[..], b"\x80", b"a\x80\x80\x80", b"\xf0\x9f\x98\x80\x80"] {
            assert_eq!(torn(bad), 0, "{bad:?}");
        }
    }

    #[test]
    fn numbers() {
        let mut v = Vec::new();
        u64(0, &mut v);
        u64(18_446_744_073_709_551_615, &mut v);
        assert_eq!(v, b"018446744073709551615");
        let mut s = String::new();
        i64(-42, &mut s);
        two(7, &mut s);
        assert_eq!(s, "-4207");
        assert_eq!(parse_u64("120000"), Some(120000));
        assert_eq!(parse_u64("12a"), None);
        assert_eq!(parse_u64(""), None);
    }

    /// 写成配置里的样子的时长，读回来还是那么多；单位是说得完整的最大的一种。
    #[test]
    fn a_length_of_time_reads_back() {
        for (n, text) in [(0, "0"), (1, "1s"), (59, "59s"), (60, "1m"), (61, "61s"), (5400, "90m"), (7200, "2h"), (86_400, "24h"), (u32::MAX, "4294967295s")] {
            assert_eq!((span_text(n).as_str(), secs(text)), (text, Some(n as u64)));
        }
    }

    #[test]
    fn the_time_for_the_model_is_written_to_the_minute() {
        // 2026-01-15 21:03:20 +09:00；头尾两秒；同一时刻在西边；跨到第二天、跨年。
        for (now, offset, want) in [
            (1_768_478_600, 9 * 3600, ["Thu 2026-01-15 21:03", "UTC+09:00"]),
            (1_768_478_639, 9 * 3600, ["Thu 2026-01-15 21:03", "UTC+09:00"]),
            (1_768_478_640, 9 * 3600, ["Thu 2026-01-15 21:04", "UTC+09:00"]),
            (1_768_478_600, -(5 * 3600 + 1800), ["Thu 2026-01-15 06:33", "UTC-05:30"]),
            (1_768_521_599, 0, ["Thu 2026-01-15 23:59", "UTC+00:00"]),
            (1_768_521_600, 0, ["Fri 2026-01-16 00:00", "UTC+00:00"]),
            (1_767_225_600, -3600, ["Wed 2025-12-31 23:00", "UTC-01:00"]),
        ] {
            let (mut t, mut z) = (String::new(), String::new());
            stamp(now, offset, &mut t, &mut z);
            assert_eq!([t, z], want);
        }
    }

    #[test]
    fn a_span_of_time_however_it_is_written() {
        for (s, ms) in [
            ("7", Some(7000)),
            (" 1.5 ", Some(2000)),
            ("0.0001", Some(1000)),
            ("0", Some(0)),
            ("7.66s", Some(8000)),
            ("7. 再来", Some(7000)),
            ("500ms", Some(500)),
            ("20 seconds, please", Some(20_000)),
            ("6m0s", Some(360_000)),
            ("1h2m3.5s.", Some(3_724_000)),
            ("5 minutes 30 seconds", Some(330_000)),
            ("99999999999999999999999", Some(4_294_967_295_000)),
            ("", None),
            ("Wed, 21 Oct 2026", None),
            (".5", None),
            ("一会儿", None),
        ] {
            assert_eq!(span(s.as_bytes(), 1000), ms, "{s}");
        }
        assert_eq!(span(b"1500", 1), Some(1500));
    }

    #[test]
    fn uuid_shape() {
        let (mut a, mut b) = (String::new(), String::new());
        uuid_v7(&mut a);
        uuid_v7(&mut b);
        assert!(is_uuid(&a) && is_uuid(&b));
        assert_ne!(a, b);
        assert_eq!(a.as_bytes()[14], b'7');
        assert!(!is_uuid("../x"));
        assert!(!is_uuid(&a[1..]));
    }
}
