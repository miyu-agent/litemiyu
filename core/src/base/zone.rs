//! macOS、Android 上照时区文件算本地时间。macOS 的 `localtime_r` 头一次用就多占约 200 kB，也不再还（写了 `TZ` 的一样；系统没有 `tzalloc`、
//! `localtime_rz`）；Android 的文件在哪、C 库多占多少，见 `zone/pack.rs`。
//! 认的是 RFC 9636：64 位的那一段，接着的时刻照末尾那一行 POSIX 写法的规则算。写了 `TZ` 的（Android 上写的是地方的名字时不算），
//! 和这里认不出来的（文件没有、写坏了、带闰秒的、只有 32 位的），还是由 C 库算。
//!
//! Linux 上照旧由 C 库算，这里只在它头一次读以前看一遍文件写没写坏（[`sound`]）：musl 不核对，照写坏的读会崩。测试在 Linux 上也编，拿系统的全部
//! 时区文件和 C 库逐个对。
#![cfg_attr(not(any(target_os = "macos", target_os = "android")), allow(dead_code))]

use std::sync::Mutex;
#[cfg(not(target_os = "android"))]
use std::{fs::{File, Metadata}, io::Read, os::unix::fs::MetadataExt};

use super::fmt::civil;
#[cfg(target_os = "linux")]
use super::fsx;
use super::split::boot;
#[cfg(target_os = "android")]
use super::{split::lean, sys};

#[cfg(any(test, target_os = "android"))]
mod pack;

/// 最大的不到 4 kB；比这个大的不是时区文件。
const MOST: u64 = 64 << 10;

/// 一个地方的时间。
pub struct Zone {
    /// 64 位的那一段：照原样留着，用到时再读。
    raw: Vec<u8>,
    /// 切换几次、有几种时间。
    times: usize,
    kinds: usize,
    /// 最后一次切换以后照它。
    tail: Option<Tail>,
}

/// 末尾那一行：平常的时间，和夏令时（早几秒、从什么时候起、到什么时候止）。都是比 UTC 早几秒。
struct Tail {
    std: i64,
    dst: Option<(i64, When, When)>,
}

/// 一年里的哪一天，和那天的零点以后多少秒（可以是负的，可以超过一天）。
struct When(Day, i64);

enum Day {
    /// 第几天，从 1 数，不数 2 月 29 日。
    Plain(i64),
    /// 第几天，从 0 数，数 2 月 29 日。
    Counted(i64),
    /// 几月的第几个星期几，5 是最后一个。
    Week(i64, i64, i64),
}

const HEAD: usize = 44;

/// 文件里有两段，写法一样，头一段的时刻是 32 位的。每段开头写着有几样东西。
struct Head {
    times: usize,
    kinds: usize,
    chars: usize,
    marks: usize,
}

impl Head {
    #[cfg_attr(target_os = "android", lean)]
    fn read(raw: &[u8]) -> Option<Head> {
        if !raw.starts_with(b"TZif") || !matches!(raw.get(4)?, b'2'..=b'9') {
            return None;
        }
        let n = |k: usize| {
            let at = 20 + 4 * k;
            Some(u32::from_be_bytes(raw.get(at..at + 4)?.try_into().ok()?) as usize).filter(|&n| n <= raw.len())
        };
        // 写着闰秒的：C 库算出来的和平常的差几十秒，归它。
        if n(2)? != 0 {
            return None;
        }
        Some(Head { times: n(3)?, kinds: n(4)?, chars: n(5)?, marks: n(0)? + n(1)? })
    }

    /// 一个时刻 `wide` 个字节时，这一段一共多长。
    fn len(&self, wide: usize) -> usize {
        HEAD + self.times * (wide + 1) + self.kinds * 6 + self.chars + self.marks
    }
}

impl Zone {
    /// 读一份时区文件；认不出来的是 `None`。
    #[cfg_attr(target_os = "android", lean)]
    pub fn read(mut raw: Vec<u8>) -> Option<Zone> {
        let old = Head::read(&raw)?.len(4);
        if old > raw.len() {
            return None;
        }
        raw.drain(..old);
        let h = Head::read(&raw)?;
        let (line, end) = raw.split_at_checked(h.len(8)).and_then(|(_, rest)| rest.strip_prefix(b"\n")?.split(|&b| b == b'\n').next().map(|l| (l, h.len(8) + 1 + l.len())))?;
        // 收尾的换行要在，不在的是没有写完。
        if raw.get(end) != Some(&b'\n') || h.kinds == 0 {
            return None;
        }
        let tail = if line.is_empty() { None } else { Some(Tail::read(line)?) };
        let z = Zone { raw, times: h.times, kinds: h.kinds, tail };
        let sound = (1..z.times).all(|i| z.time(i - 1) < z.time(i)) && (0..z.times).all(|i| z.kind(i) < z.kinds) && (0..z.kinds).all(|k| z.early(k).abs() < 26 * 3600);
        sound.then_some(z)
    }

    /// 第 `i` 次切换在什么时候。
    fn time(&self, i: usize) -> i64 {
        let at = HEAD + i * 8;
        i64::from_be_bytes(core::array::from_fn(|k| self.raw[at + k]))
    }

    /// 第 `i` 次切换以后是哪一种时间。
    fn kind(&self, i: usize) -> usize {
        self.raw[HEAD + self.times * 8 + i] as usize
    }

    /// 第 `k` 种时间比 UTC 早几秒。
    fn early(&self, k: usize) -> i64 {
        let at = HEAD + self.times * 9 + k * 6;
        i32::from_be_bytes(core::array::from_fn(|k| self.raw[at + k])) as i64
    }

    /// `t` 的时候，本地时间比 UTC 早几秒。
    #[cfg_attr(target_os = "android", lean)]
    pub fn offset(&self, t: i64) -> i64 {
        let (mut from, mut to) = (0, self.times);
        while from < to {
            let mid = (from + to) / 2;
            if self.time(mid) <= t { from = mid + 1 } else { to = mid }
        }
        match &self.tail {
            Some(tail) if from == self.times => tail.offset(t),
            _ => self.early(if from == 0 { 0 } else { self.kind(from - 1) }),
        }
    }
}

/// 一行里还没有读的。
struct Line<'a>(&'a [u8]);

impl Line<'_> {
    fn next_is(&mut self, b: u8) -> bool {
        let yes = self.0.first() == Some(&b);
        self.0 = &self.0[yes as usize..];
        yes
    }

    /// 时区的名字：只跳过去。
    #[boot("turn")]
    fn name(&mut self) -> Option<()> {
        let quoted = self.next_is(b'<');
        let n = self.0.iter().position(|&b| if quoted { b == b'>' } else { !b.is_ascii_alphabetic() }).unwrap_or(self.0.len());
        self.0 = &self.0[n..];
        (n >= 3 && (!quoted || self.next_is(b'>'))).then_some(())
    }

    /// 至多三位的数。
    #[boot("turn")]
    fn num(&mut self, most: i64) -> Option<i64> {
        let n = self.0.iter().take(4).take_while(|b| b.is_ascii_digit()).count();
        let got = self.0[..n].iter().fold(0, |all, &b| all * 10 + (b - b'0') as i64);
        self.0 = &self.0[n..];
        ((1..4).contains(&n) && got <= most).then_some(got)
    }

    /// `[+-]时[:分[:秒]]`，一共多少秒。
    #[boot("turn")]
    fn clock(&mut self) -> Option<i64> {
        let less = self.next_is(b'-');
        if !less {
            self.next_is(b'+');
        }
        let mut all = self.num(167)? * 3600;
        for unit in [60, 1] {
            if !self.next_is(b':') {
                break;
            }
            all += self.num(59)? * unit;
        }
        Some(if less { -all } else { all })
    }

    /// `,哪一天[/几点]`，没有写几点的是两点。
    #[boot("turn")]
    fn when(&mut self) -> Option<When> {
        if !self.next_is(b',') {
            return None;
        }
        let day = if self.next_is(b'J') {
            Day::Plain(self.num(365).filter(|&n| n > 0)?)
        } else if self.next_is(b'M') {
            let mut part = |most, last| self.num(most).filter(|&n| last || n > 0 && self.next_is(b'.'));
            Day::Week(part(12, false)?, part(5, false)?, part(6, true)?)
        } else {
            Day::Counted(self.num(365)?)
        };
        Some(When(day, if self.next_is(b'/') { self.clock()? } else { 7200 }))
    }
}

impl Tail {
    /// POSIX 的 `TZ` 那种写法，例如 `CET-1CEST,M3.5.0,M10.5.0/3`；写的是比 UTC 晚多少，所以都反过来。
    #[boot("turn")]
    fn read(line: &[u8]) -> Option<Tail> {
        let mut l = Line(line);
        l.name()?;
        let std = -l.clock()?;
        if l.0.is_empty() {
            return Some(Tail { std, dst: None });
        }
        l.name()?;
        let dst = if matches!(l.0.first(), None | Some(b',')) { std + 3600 } else { -l.clock()? };
        let all = Tail { std, dst: Some((dst, l.when()?, l.when()?)) };
        l.0.is_empty().then_some(all)
    }

    #[cfg_attr(target_os = "android", lean)]
    fn offset(&self, t: i64) -> i64 {
        let Some((dst, from, to)) = &self.dst else { return self.std };
        let year = civil(t + self.std).0;
        // 三年里最近的一次切换；一整年都是夏令时的，写成止的那一刻正好又起，后起的算。
        let mut last = (i64::MIN, self.std);
        for y in year - 1..=year + 1 {
            for (at, early) in [(to.at(y) - dst, self.std), (from.at(y) - self.std, *dst)] {
                if at <= t && at >= last.0 {
                    last = (at, early);
                }
            }
        }
        last.1
    }
}

impl When {
    /// 在 `y` 年是哪一刻，照当地的钟。
    #[cfg_attr(target_os = "android", lean)]
    fn at(&self, y: i64) -> i64 {
        let day = match self.0 {
            Day::Plain(n) => days(y, 1, 1) + n - 1 + (n > 59 && days(y, 3, 1) - days(y, 2, 1) == 29) as i64,
            Day::Counted(n) => days(y, 1, 1) + n,
            Day::Week(m, w, d) => {
                let one = days(y, m, 1);
                let next = if m == 12 { days(y + 1, 1, 1) } else { days(y, m + 1, 1) };
                // 1970-01-01 是星期四。
                let day = one + (d - 4 - one).rem_euclid(7) + (w - 1) * 7;
                if day < next { day } else { day - 7 }
            }
        };
        day * 86400 + self.1
    }
}

/// 从 1970-01-01 起第几天：[`civil`] 反过来。
#[cfg_attr(target_os = "android", lean)]
fn days(y: i64, m: i64, d: i64) -> i64 {
    let y = y - (m < 3) as i64;
    let yoe = y.rem_euclid(400);
    y.div_euclid(400) * 146_097 + yoe * 365 + yoe / 4 - yoe / 100 + (153 * ((m + 9) % 12) + 2) / 5 + d - 719_469
}

/// 时区文件 `path` 让 musl 去读会不会崩：几样东西都在文件里面，写着的第几种、名字从哪起都有，末尾那一行是规则。不是时区文件的、没有的它自己当成
/// UTC。带闰秒的、只有 32 位的它也认得，所以不照 [`Zone::read`]。坏了的硬盘、断电以后的文件系统上会有这样的文件，那时更要起得来。
#[cfg(target_os = "linux")]
#[boot("turn")]
#[inline(never)]
pub fn sound(path: &str) -> bool {
    let size = fsx::stat(path.as_ref()).map_or(0, |s| s.size);
    // 空的不用看，C 库映射不了。管道也是 0：打开它会一直等着有人来写，C 库打开时不等。
    if size == 0 {
        return true;
    }
    let mut raw = vec![0; size.min(MOST) as usize];
    let read = File::open(path).and_then(|f| fsx::read_at(&f, &mut raw, 0));
    if read.is_err() || raw.len() < HEAD || !raw.starts_with(b"TZif") {
        return true;
    }
    fits(&raw).is_some()
}

#[cfg(target_os = "linux")]
#[boot("turn")]
#[inline(never)]
fn fits(raw: &[u8]) -> Option<()> {
    // 一段里的几样各有多少（写的先后：两种标记、闰秒、切换、几种时间、名字），一共多长。
    let part = |at: usize, wide: usize| {
        let n: [usize; 6] = core::array::from_fn(|k| raw.get(at + 20 + 4 * k..).and_then(|b| b.first_chunk()).map_or(usize::MAX, |b| u32::from_be_bytes(*b) as usize));
        let all = n[0].max(n[1]).max(n[2]).max(n[3]).max(n[4]).max(n[5]) <= raw.len();
        all.then(|| (n, HEAD + n[3] * (wide + 1) + n[4] * 6 + n[5] + n[2] * (wide + 4) + n[0] + n[1]))
    };
    let (_, old) = part(0, 4)?;
    // musl 只认 `1` 是 32 位的；老的文件写的是 0，它也当成后面还有 64 位的一段。
    let (at, wide) = if raw[4] != b'1' { (old, 8) } else { (0, 4) };
    let (n, len) = part(at, wide)?;
    let rest = raw.get(at + len..)?;
    let kinds = &raw[at + HEAD + n[3] * wide..];
    let (which, kinds) = kinds.split_at(n[3]);
    let good = n[4] > 0 && which.iter().all(|&k| (k as usize) < n[4]) && kinds.chunks(6).take(n[4]).all(|k| (k[5] as usize) < n[5]);
    // 32 位的后面没有那一行；末尾是换行的，C 库还是当成有，往前找它的开头，会找到文件外面去。
    let line = if wide == 8 { rest.strip_prefix(b"\n")?.strip_suffix(b"\n")? } else { rest };
    (good && if wide == 8 { line.is_empty() || Tail::read(line).is_some() } else { line.is_empty() && !raw.ends_with(b"\n") }).then_some(())
}

/// 看过的那份文件是哪一份（在哪个盘、第几号、什么时候改的），和它写的。
#[cfg(not(target_os = "android"))]
type Held = Option<((u64, u64, i64, i64), Option<Zone>)>;
#[cfg(target_os = "android")]
use pack::Held;
static HERE: Mutex<Held> = Mutex::new(None);

/// 看一眼 `path` 换了没有，换了的重读；`other` 是写了 `TZ` 的，全由 C 库算。交回知不知道时区。
#[cfg(not(target_os = "android"))]
pub fn look(path: &str, other: bool) -> bool {
    let md = std::fs::metadata(path);
    let known = other || md.is_ok();
    let mut here = HERE.lock().unwrap_or_else(|e| e.into_inner());
    let of = |md: Metadata| (md.is_file() && md.len() <= MOST).then(|| (md.dev(), md.ino(), md.mtime(), md.mtime_nsec()));
    match md.ok().filter(|_| !other).and_then(of) {
        None => *here = None,
        Some(id) if here.as_ref().is_some_and(|had| had.0 == id) => {}
        Some(id) => {
            let mut raw = Vec::with_capacity(4096);
            let read = File::open(path).and_then(|f| f.take(MOST).read_to_end(&mut raw));
            *here = Some((id, read.ok().and_then(|_| Zone::read(raw))));
        }
    }
    known
}

/// 这台机器在 `t` 的时候，本地时间比 UTC 早几秒；要由 C 库算的是 `None`。不看盘。
#[cfg(not(target_os = "android"))]
pub fn offset(t: i64) -> Option<i64> {
    Some(HERE.lock().unwrap_or_else(|e| e.into_inner()).as_ref()?.1.as_ref()?.offset(t))
}

/// 同上。是哪个地方每次都问，和 C 库一样：写了 `TZ` 的照它，不然照系统设的；用着的时候改了系统的时区，下一次就照新的。换了的才看盘。
#[cfg(target_os = "android")]
#[lean]
pub fn offset(t: i64) -> Option<i64> {
    use std::os::unix::ffi::OsStringExt;
    let name = std::env::var_os("TZ").map_or_else(|| sys::property(c"persist.sys.timezone").into_bytes(), OsStringExt::into_vec);
    pack::offset(&mut HERE.lock().unwrap_or_else(|e| e.into_inner()), name, pack::FILES, t)
}

#[cfg(test)]
#[path = "zone_tests.rs"]
mod tests;
