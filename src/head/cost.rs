//! 花费：这个会话一共花了多少，几种币各记各的，和金额的写法。属于 head 层。
//!
//! 每一笔都是核心算好的整数（见 `core::log::Cost`），这里只加起来，画的时候才写成字。

use crate::base::split::lean;
use crate::base::fmt;
use crate::core::log::Cost;

/// 一种币一共花了多少。头一个是美元，别的币种照代码的字母接在后面，用到了才有。
#[derive(Default)]
pub struct Spent {
    n: u64,
    /// 这个回合开始时的（回合照日志重建时退回到这里再数）。
    was: u64,
    unit: [u8; 3],
    next: Option<Box<Spent>>,
}

impl Spent {
    pub fn add(&mut self, c: &Cost) {
        if c.unit == self.unit {
            self.n = self.n.saturating_add(c.n);
        } else {
            self.other(c);
        }
    }

    #[lean]
    fn other(&mut self, c: &Cost) {
        if self.next.as_ref().is_none_or(|s| s.unit > c.unit) {
            let next = self.next.take();
            self.next = Some(Box::new(Spent { unit: c.unit, next, ..Spent::default() }));
        }
        self.next.iter_mut().for_each(|s| s.add(c));
    }

    /// 一个回合开始了，记下现在的；`back` 是退回到记下的。
    pub fn mark(&mut self, back: bool) {
        if back {
            self.n = self.was;
        } else {
            self.was = self.n;
        }
        self.next.iter_mut().for_each(|s| s.mark(back));
    }

    /// `$0.42 + ¥1.30`，前面接着 `lead`；没有花费的什么都不写。
    pub fn put(&self, mut lead: &str, out: &mut String) {
        if self.n > 0 {
            fmt::put(out, &[lead, "$"]);
            amount(self.n, out);
            lead = " + ";
        }
        if let Some(s) = &self.next {
            s.more(lead, out);
        }
    }

    /// 一种币的数和代码，只写得下一种的地方（ACP 的 `usage_update`）用：先找 `mine`，没有花过它的写头一种，美元在前。一笔都没有的是 `None`。
    #[lean]
    pub fn one(&self, mine: [u8; 3]) -> Option<(String, String)> {
        let (mut at, mut first) = (Some(self), None);
        while let Some(s) = at {
            if s.n > 0 {
                first = first.or(at);
                if s.unit == mine {
                    first = at;
                    break;
                }
            }
            at = s.next.as_deref();
        }
        let s = first?;
        const ONE: u64 = 1_000_000_000_000;
        let n = fmt::fill("%%", &[fmt::Arg::N(s.n / ONE), fmt::Arg::S(&fmt::part(s.n % ONE, ONE))]);
        Some((n, core::str::from_utf8(&s.unit).ok().filter(#[cold] |u| u.as_bytes()[0] > 0).unwrap_or("USD").into()))
    }

    /// 美元以外的几种。
    #[lean]
    fn more(&self, mut lead: &str, out: &mut String) {
        if self.n > 0 {
            let unit = core::str::from_utf8(&self.unit).unwrap_or("");
            let sign = match unit {
                "CNY" => "¥",
                "EUR" => "€",
                "GBP" => "£",
                _ => "",
            };
            fmt::put(out, &[lead, sign]);
            amount(self.n, out);
            if sign.is_empty() {
                fmt::put(out, &[" ", unit]);
            }
            lead = " + ";
        }
        self.next.iter().for_each(#[cold] |s| s.more(lead, out));
    }
}

/// 万亿分之 `n` 元：三位有效数字、至少两位小数，正好一半取偶，两位以后末尾的 0 去掉（`0.42`、`1.30`、`0.00405`、`1234.50`）。
fn amount(n: u64, out: &mut String) {
    // 写出来的最后一位是多少，一元里有多少个它。
    let (mut step, mut one) = (10_000_000_000, 100);
    while n < step * 100 && step > 1 {
        (step, one) = (step / 10, one * 10);
    }
    let mut n = fmt::half_even(n, step);
    while one > 100 && n % 10 == 0 {
        (n, one) = (n / 10, one / 10);
    }
    fmt::num(n / one, out);
    n %= one;
    // 小数点，和小数开头的几个 0。
    let mut lead = ".";
    loop {
        fmt::put(out, &[lead]);
        one /= 10;
        if one == 1 || n >= one {
            break;
        }
        lead = "0";
    }
    fmt::num(n, out);
}

#[cfg(test)]
mod tests {
    use super::*;

    fn said(s: &Spent) -> String {
        let mut out = String::new();
        s.put(" · ", &mut out);
        out
    }

    /// 核心记的一笔：万亿分之 `n`，美元的 `unit` 是空的。
    fn cost(n: u64, unit: &str) -> Cost {
        let mut c = Cost { n, ..Cost::default() };
        c.unit[..unit.len()].copy_from_slice(unit.as_bytes());
        c
    }

    #[test]
    fn an_amount_has_three_digits_and_at_least_two_decimals() {
        const P: u64 = 1_000_000_000_000;
        for (n, want) in [
            (P * 42 / 100, "0.42"),
            (P * 13 / 10, "1.30"),
            (P, "1.00"),
            (P * 1234 + P / 2, "1234.50"),
            (P / 1_000_000 * 292, "0.000292"),
            (P / 100_000 * 405, "0.00405"),
            (P / 1000 * 5, "0.005"),
            // 正好一半取偶，三位以内的、两位小数的都是。
            (P / 1000 * 12_345, "12.34"),
            (P / 1000 * 12_355, "12.36"),
            (P / 1000 * 12_345 + 1, "12.35"),
            (P / 10_000 * 4205, "0.42"),
            (P / 10_000 * 4215, "0.422"),
            (P / 1000 * 1125, "1.12"),
            // 进位以后多出一位。
            (P / 1000 * 9999, "10.00"),
            (P / 10_000 * 9999, "1.00"),
            (P / 10_000_000 * 9999, "0.001"),
            (P - 1, "1.00"),
            (1, "0.000000000001"),
            (105, "0.000000000105"),
            (u64::MAX, "18446744.07"),
        ] {
            let mut out = String::new();
            amount(n, &mut out);
            assert_eq!(out, want, "{n}");
        }
    }

    /// 几种币各加各的，美元在前，别的照代码的字母，和先后来的无关；没有花过的一种不写。
    #[test]
    fn each_currency_is_added_on_its_own() {
        const CENT: u64 = 10_000_000_000;
        let mut s = Spent::default();
        assert_eq!(said(&s), "");
        let all = [(130, "CNY"), (200, "HKD"), (0, "AUD"), (30, ""), (5, "GBP"), (7, "EUR"), (12, ""), (1, "CNY")];
        all.iter().for_each(|&(n, unit)| s.add(&cost(n * CENT, unit)));
        assert_eq!(said(&s), " · $0.42 + ¥1.31 + €0.07 + £0.05 + 2.00 HKD");
        let mut t = Spent::default();
        all.iter().rev().for_each(|&(n, unit)| t.add(&cost(n * CENT, unit)));
        assert_eq!(said(&t), said(&s));
        // 退回到记下的时候：那以后才用到的一种又没有了。
        s.mark(false);
        s.add(&cost(CENT, ""));
        s.add(&cost(CENT, "JPY"));
        assert_eq!(said(&s), " · $0.43 + ¥1.31 + €0.07 + £0.05 + 2.00 HKD + 0.01 JPY");
        s.mark(true);
        assert_eq!(said(&s), said(&t));
        // 没有美元的，前面接的字照样写在头一种的前面；加到头不绕回去。
        let mut s = Spent::default();
        s.add(&cost(u64::MAX, "CNY"));
        s.add(&cost(5, "CNY"));
        assert_eq!(said(&s), " · ¥18446744.07");
        assert_eq!(size_of::<Spent>(), 32);
    }

    /// 只写得下一种币的：现在的模型用的那一种，没有花过它的美元在前；一位都不差。
    #[test]
    fn one_currency_is_picked_and_written_in_full() {
        const P: u64 = 1_000_000_000_000;
        let mut s = Spent::default();
        let one = |s: &Spent, mine: &str| s.one(cost(0, mine).unit).map(|(n, unit)| [n, unit].join(" ")).unwrap_or_default();
        assert_eq!(one(&s, ""), "");
        s.add(&cost(P / 100 * 130, "CNY"));
        assert_eq!([one(&s, ""), one(&s, "CNY"), one(&s, "EUR")], ["1.3 CNY"; 3]);
        s.add(&cost(P / 1_000_000 * 292, ""));
        s.add(&cost(5 * P, "AUD"));
        assert_eq!([one(&s, ""), one(&s, "CNY"), one(&s, "EUR"), one(&s, "AUD")], ["0.000292 USD", "1.3 CNY", "0.000292 USD", "5 AUD"]);
        let mut s = Spent::default();
        s.add(&cost(1, "CNY"));
        assert_eq!(one(&s, "CNY"), "0.000000000001 CNY");
        s.add(&cost(u64::MAX, ""));
        assert_eq!(one(&s, ""), "18446744.073709551615 USD");
    }
}
