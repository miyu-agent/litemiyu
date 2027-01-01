//! 价格：一个模型每一百万 token 多少钱，一次请求用掉的值多少。属于 core 层。
//!
//! 全用整数：价格的单位是每一百万 token 百万分之一元，乘上 token 数正好是万亿分之一元，没有除法，也不用取整。一次请求收完时算一次
//! （[`charge`]），记进日志；别处只把记下的数加起来，所以一路加的和重开以后读到的一样，价格以后变了也不改以前的数。
//!
//! 价格从模型资料的一格里来（[`write`] 写、[`read`] 读）：一档一档用 `;` 隔开，每一档是 `从多少起 时段 输入 输出 读缓存 写缓存`，没有的一项空着，
//! 用输入够得着、时候也对的最后一档。配置里写了价格的，整份照配置。

use crate::base::split::lean;
use super::log::{Cost, Usage};
use super::route::{SAY_RATE, SAY_TIMES, SAY_UNIT};
use crate::base::fmt;
use crate::base::json::Raw;
use crate::base::opt::{Why, nth, split};
use crate::base::split::boot;

/// 没有这一项的价。
const NONE: u64 = u64::MAX;
/// 倍率的 1。
const ONE: u64 = 1_000_000;

/// 价格的一档。
#[derive(Clone)]
#[cfg_attr(any(test, feature = "testing"), derive(Debug, PartialEq))]
pub struct Tier {
    /// 输入、输出、读缓存、写缓存；没有的是 [`NONE`]。
    rates: [u64; 4],
    /// 输入从多少 token 起用这一档。
    from: u32,
    /// 只在哪些时候用，照世界时：低 24 位是哪几个小时，再高 7 位是星期几（从星期一数起）；一直用的是 0。
    when: u32,
    /// 见 [`Cost::unit`]。
    unit: [u8; 3],
}

impl Tier {
    const EMPTY: Tier = Tier { rates: [NONE; 4], from: 0, when: 0, unit: [0; 3] };
}

/// 照 `tiers`，`u` 在 `now`（毫秒）花掉多少。用到的哪一项没有价，就不知道花了多少。
pub fn charge(tiers: &[Tier], u: &Usage, now: u64) -> Cost {
    // 1970 年 1 月 1 日是星期四。
    let hour = (now / 3_600_000) as u32;
    let on = 1 << (hour % 24) | 1 << (24 + (hour / 24 + 3) % 7);
    let Some(t) = tiers.iter().rfind(|t| u.input >= t.from as u64 && (t.when == 0 || t.when & on == on)) else { return Cost::default() };
    let mut cost = Cost { n: 0, unit: t.unit };
    let fresh = u.input.saturating_sub(u.cache_read + u.cache_write);
    for (n, &rate) in [fresh, u.output, u.cache_read, u.cache_write].into_iter().zip(&t.rates) {
        if n > 0 && rate == NONE {
            return Cost::default();
        }
        cost.n += n * rate;
    }
    cost
}

/// 照哪一种币算，见 [`Cost::unit`]；没有价格的当作美元。
#[cold]
pub fn unit(tiers: &[Tier]) -> [u8; 3] {
    tiers.first().map_or([0; 3], #[cold] |t| t.unit)
}

/// 收下配置里的第 `i` 项：四种价、币种、倍率，先后照 `route::OF_MODEL`。读完以前攒在一档里，倍率放在它的 `from`，见 [`settle`]。
#[boot]
pub fn take(own: &mut Box<[Tier]>, i: usize, v: &str) -> Result<(), Why> {
    if own.is_empty() {
        *own = Box::new([Tier { from: ONE as u32, ..Tier::EMPTY }]);
    }
    let (t, n) = (&mut own[0], fmt::micro(v));
    match i {
        0..4 => t.rates[i] = n.ok_or(Why::Say(SAY_RATE))?,
        4 => t.unit = v.as_bytes().try_into().ok().filter(|u: &[u8; 3]| u.iter().all(u8::is_ascii_uppercase)).ok_or(Why::Say(SAY_UNIT))?,
        _ => t.from = n.filter(|&n| n <= 1000 * ONE).ok_or(Why::Say(SAY_TIMES))? as u32,
    }
    if &t.unit == b"USD" {
        t.unit = [0; 3];
    }
    Ok(())
}

/// 配置读完了：里面写了价格的整份照它，没有写的照资料里的 `cell`，都乘上倍率。
#[boot]
pub fn settle(own: &mut Box<[Tier]>, cell: &str) {
    let (mut all, mut times) = (Vec::new(), ONE);
    if let Some(t) = own.first() {
        times = t.from as u64;
        if t.rates != Tier::EMPTY.rates || t.unit != Tier::EMPTY.unit {
            all.push(Tier { from: 0, ..t.clone() });
        }
    }
    if all.is_empty() {
        read(cell, &mut all);
    }
    all.iter_mut().flat_map(|t| &mut t.rates).filter(|n| **n != NONE).for_each(|n| *n = by(*n, times));
    *own = all.into();
}

/// 价格 `n` 乘上倍率。
#[boot]
fn by(n: u64, times: u64) -> u64 {
    (n * times + ONE / 2) / ONE
}

/// 资料里的一格。
#[boot]
fn read(mut cell: &str, all: &mut Vec<Tier>) {
    while !cell.is_empty() {
        let (one, rest) = split(cell, ';').unwrap_or((cell, ""));
        let n = |i| fmt::parse_u64(nth(one, ' ', i)).unwrap_or(NONE);
        all.push(Tier { from: n(0) as u32, when: n(1) as u32, rates: [2, 3, 4, 5].map(n), ..Tier::EMPTY });
        cell = rest;
    }
}

/// 目录里的价格怎么写，一行一种，几格用 `|` 隔开：几种价在哪里面、各叫什么（输入、输出、读缓存、写缓存、思考）、按上下文多长另外算价的几档在
/// 哪里面、超过多少才算。头两行是一家一份的，末一行是整份的。整份的里面还有一格 `context_over_200k`，是照最低的一档抄的，不读。
const WAYS: &str = "text.input|price - cache.read cache.write -|overrides|when.context.gt
text.output|- price - - reasoning|overrides|when.context.gt
|input output cache_read cache_write reasoning|tiers|tier.size
";

/// `v` 里面照 `path`（用 `.` 隔开）找。
#[cold]
pub fn find<'a>(mut v: Raw<'a>, mut path: &str) -> Option<Raw<'a>> {
    while !path.is_empty() {
        let (key, rest) = split(path, '.').unwrap_or((path, ""));
        (v, path) = (v.child(key)?, rest);
    }
    Some(v)
}

/// 目录里的一档，见 [`write`]。
type Row = (u64, [Option<u64>; 5]);

/// `v` 里的几种价（各叫什么见 [`WAYS`]）记进从 `from` 起的那一档；几档照门槛从低到高。
#[lean]
fn row(v: Raw, names: &str, from: u64, all: &mut Vec<Row>) {
    let at = all.iter().position(|t| t.0 >= from).unwrap_or(all.len());
    if all.get(at).is_none_or(|t| t.0 > from) {
        all.insert(at, (from, [None; 5]));
    }
    for (i, slot) in all[at].1.iter_mut().enumerate() {
        let mut n = find(v, nth(names, ' ', i));
        // 写缓存照留多久分几种价的，用头一种：请求里不写留多久，就是最短的那一种。
        if let Some(kinds) = n.filter(|n| n.0.starts_with('{')) {
            n = None;
            kinds.fields(&mut #[cold] |_, v| n = n.or(Some(v)));
        }
        *slot = slot.or(n.and_then(|n| fmt::micro(n.0)));
    }
}

/// `v` 里面只有 `key` 这一格的，是那一格。
#[cold]
fn only<'a>(v: Raw<'a>, key: &str) -> Option<Raw<'a>> {
    let (mut n, mut found) = (0, None);
    v.fields(&mut #[cold] |k, v| (n, found) = (n + 1, Some(v).filter(|_| k == key)));
    found.filter(|_| n == 1)
}

/// 目录里的一个倍率只在一天的哪几个小时、星期几算，写成 [`Tier::when`]。认不全的是 0，不算这个倍率：还看别的（地区、批量）的，换了写法的，
/// 不是整点起落的。所以每一层都只许有认识的那一格（[`only`]）。
#[lean]
fn hours(when: Raw) -> u32 {
    let (mut days, mut hours, mut bad) = (0, 0, false);
    when.fields(&mut #[cold] |k, v| match k {
        "utc_days" => {
            only(v, "in").iter().for_each(|v| {
                v.each(&mut #[cold] |d| match (0..7).find(|&i| d.as_str_raw() == Some(nth(DAYS, ' ', i))) {
                    Some(i) => days |= 1 << i,
                    None => bad = true,
                })
            });
            // 写了，却一天都没有认出来的，不能当成没有写。下面的时段也是。
            bad |= days == 0;
        }
        "any" => {
            v.each(&mut #[cold] |span| {
                let mut ends = [None; 2];
                only(span, "all").iter().for_each(|all| {
                    all.each(&mut #[cold] |v| {
                        let was = ends;
                        for (end, key) in ends.iter_mut().zip(["gte", "lt"]) {
                            let v = only(v, "utc_hours").and_then(|v| only(v, key));
                            *end = end.or(v.and_then(|v| fmt::parse_u64(v.as_str_raw()?.strip_suffix(":00")?)));
                        }
                        bad |= was == ends;
                    })
                });
                match ends {
                    // 头不在尾前面的（跨过半夜的）照字面一刻都不算，当成写坏的。
                    [Some(from), Some(to)] if from < to && to <= 24 => (from..to).for_each(|h| hours |= 1 << h),
                    _ => bad = true,
                }
            });
            bad |= hours == 0;
        }
        // 节假日不算的：这里不知道哪天放假，照算。
        "not" if only(v, "holiday").is_some() => {}
        _ => bad = true,
    });
    match (days, hours) {
        _ if bad => 0,
        (0, 0) => 0,
        (0, _) => 0x7F00_0000 | hours,
        (_, 0) => days << 24 | 0xFF_FFFF,
        _ => days << 24 | hours,
    }
}

const DAYS: &str = "mon tue wed thu fri sat sun";

/// 目录里模型 `m` 的价格写成资料的一格，接到 `out` 后面。没有价格的、都是 0 的（按月付的套餐）、思考另外算价的（用量里分不出来）不写。
#[lean]
pub fn write(m: Raw, out: &mut String) {
    let Some(cost) = m.child("cost") else { return };
    let mut all: Vec<Row> = Vec::new();
    for way in 0..3 {
        let part = #[cold] |i| nth(nth(WAYS, '\n', way), '|', i);
        let Some(v) = find(cost, part(0)) else { continue };
        row(v, part(1), 0, &mut all);
        if let Some(tiers) = v.child(part(2)) {
            tiers.each(&mut #[cold] |t| {
                if let Some(n) = find(t, part(3)).and_then(|n| n.as_u64()) {
                    row(t, part(1), n + 1, &mut all);
                }
            });
        }
    }
    let base = all[0].1;
    // 一档里没有写的，照底价。
    all.iter_mut().for_each(|t| (0..4).for_each(|i| t.1[i] = t.1[i].or(base[i])));
    let priced = all.iter().any(|t| t.1[..4].iter().flatten().any(|&n| n > 0));
    if !priced || all.iter().any(|t| t.1[4].is_some() && t.1[4] != t.1[1]) {
        return;
    }
    // 有的时候另外算价的（DeepSeek 高峰收两倍），乘好了写在同一档平常的价后面。
    let mut times = vec![(0, ONE)];
    if let Some(all) = cost.child("multipliers") {
        all.each(&mut #[cold] |m| {
            let (when, n) = (m.child("when").map_or(0, hours), m.child("factor").and_then(|n| fmt::micro(n.0)));
            times.extend(n.filter(|_| when > 0).map(|n| (when, n)));
        });
    }
    let mut lead = '\t';
    for (from, rates) in &all {
        for &(when, times) in &times {
            out.push(core::mem::replace(&mut lead, ';'));
            fmt::num(*from, out);
            out.push(' ');
            fmt::num(when as u64, out);
            for n in &rates[..4] {
                out.push(' ');
                n.iter().for_each(|&n| fmt::num(by(n, times), out));
            }
        }
    }
}

/// 供应商自己的列表里，模型 `m` 的价格写成资料的一格，接到 `out` 后面：`pricing` 里几种价，写的是一个 token 几美元（OpenRouter 的写法）。
/// 都是 0 的写 `-`：说了不要钱，就不再照别家的算。没有写全的，还有别的算法的（`overrides` 里另外写着条件、思考另外算价）不写。
#[lean]
pub fn quote(m: Raw, out: &mut String) {
    let Some(v) = m.child("pricing") else { return };
    let rate = #[cold] |k| v.child(k).and_then(|n| million(n.as_str_raw().unwrap_or(n.0)));
    let rates = ["prompt", "completion", "input_cache_read", "input_cache_write"].map(rate);
    let think = rate("internal_reasoning").filter(|&n| n > 0);
    if rates[..2].contains(&None) || think.is_some() && think != rates[1] || find(v, "overrides.0").is_some() {
        return;
    }
    if rates.iter().flatten().all(|&n| n == 0) {
        return out.push('-');
    }
    out.push_str("0 0");
    for n in &rates {
        out.push(' ');
        n.iter().for_each(|&n| fmt::num(n, out));
    }
}

/// 一个 token 几元的价，换成一百万个 token 百万分之几元。
#[lean]
fn million(s: &str) -> Option<u64> {
    let (whole, part) = split(s, '.').unwrap_or((s, ""));
    let mut n = String::from(whole);
    (0..6).for_each(|i| n.push(part.as_bytes().get(i).map_or('0', |&b| b as char)));
    fmt::put(&mut n, &[".", part.get(6..).filter(|p| !p.is_empty()).unwrap_or("0")]);
    fmt::micro(&n)
}

#[cfg(test)]
#[path = "price_tests.rs"]
mod tests;
