//! 会话的账（底栏、侧边栏、`/status` 的累计、花费，`Update::Meter`；旧程序 `lm-engine` 的 `Handle::meter` 和 `Tally`）：会话
//! 线程每次请求说完加一笔，打开旧会话时照补发读到的回答一笔笔加（阶段 2 块二：侧边栏拖选那几条要侧边栏写到花费）。只记几个数，
//! 不留每一笔。金额照这个模型的价格（配置里写了的照配置，没写的照模型目录）算，照价格的币种记、乘上配置里的倍率（2026-11-28
//! 帮手九十二，M-12：原来一律记成美元、不乘倍率），没有价格的记几次算不出。
//!
//! SU-1：金额照核心的 [`Bill`] 记（`session_usage` 照同一份算，同一个数）。读日志重算的（重开会话、以前派的子代理）每一条照它记的
//! `model` 当时的价（[`Tally::add_record`]，同跑着的时候每次请求照那时的价）；日志里的 `spent`（压缩的摘要请求、扔掉的提前压缩、
//! 断了重来的那一次）照辅助请求算。原来重开的一律照现在的模型的价，旁路请求重开以后不算。

use lm2_core::price::bill::{self, Bill, Prices};
use lm2_core::record::Usage;
use lm2_core::record::read::{Kind, Record};
use lm2_core::setup::Price;

use crate::compat::event::Usage as Spent;
use crate::compat::session::Meter;

/// 一个会话的账。
#[derive(Clone, Debug, Default)]
pub(crate) struct Tally {
    /// 在用的模型（`供应商/模型`）和它的价格。
    label: String,
    price: Option<Price>,
    window: Option<u64>,
    /// 会话累计用了多少。
    total: Spent,
    /// 最近一次请求的输入加输出（这时上下文里装了多少）。
    context: u64,
    /// 花了多少（币种到金额、算不出的几次）。
    bill: Bill,
    /// 主请求（不算压缩的摘要请求）一共的输入加输出：子代理状态行的 token 数照它（SA-1a）。
    tokens: u64,
}

impl Tally {
    /// 一份空账：在用的模型 `label`，照 `price` 算金额，窗口 `window`。
    pub fn new(label: &str, price: Option<Price>, window: Option<u64>) -> Tally {
        Tally {
            label: label.to_owned(),
            price,
            window,
            ..Tally::default()
        }
    }

    /// 换了模型（阶段 2 块四）：以后的请求照新的价格算，窗口换成新的；已经记下的不变。
    pub fn reprice(&mut self, label: &str, price: Option<Price>, window: Option<u64>) {
        label.clone_into(&mut self.label);
        self.price = price;
        self.window = window;
    }

    /// 同模型、同窗口的一份空账。
    pub fn emptied(&self) -> Tally {
        Tally::new(&self.label, self.price.clone(), self.window)
    }

    /// 读日志重算时照每一条的模型取价（在用的那个照它的价，别的照配置在 `paths` 下、模型目录取）。
    pub fn prices(&self, paths: lm2_core::setup::Paths) -> Prices {
        Prices::new(paths).known(&self.label, self.price.clone())
    }

    /// 加一次请求的用量（没报用量的是全 0，不算）。
    pub fn add(&mut self, u: &Usage) {
        if self.count(u, true) {
            self.bill.add(self.price.as_ref(), u);
        }
    }

    /// 加一次辅助请求（压缩的摘要请求）的用量：算进累计和花费，不算这时上下文里装了多少。
    pub fn add_aside(&mut self, u: &Usage) {
        if self.count(u, false) {
            self.bill.add(self.price.as_ref(), u);
        }
    }

    /// 加日志里的一条（`assistant` 照回答、`spent` 照辅助请求）：照 `prices` 取它记的模型的价，没给的照在用的价。
    pub fn add_record(&mut self, rec: &Record, prices: Option<&mut Prices>) {
        if !self.count(&rec.usage, rec.kind == Kind::Assistant) {
            return;
        }
        match prices {
            Some(prices) => self.bill.add(prices.of(&rec.model), &rec.usage),
            None => self.bill.add(self.price.as_ref(), &rec.usage),
        }
    }

    /// 用量算进累计（`main` 的另算这时上下文里装了多少、主请求的 token 数）；没报用量的交回假。
    fn count(&mut self, u: &Usage, main: bool) -> bool {
        if *u == Usage::default() {
            return false;
        }
        let spent = Spent {
            uncached: u.input.saturating_sub(u.cache_read + u.cache_write),
            cache_read: u.cache_read,
            cache_write: u.cache_write,
            output: u.output,
            reasoning: None,
        };
        self.total = self.total.plus(&spent);
        if main {
            self.context = u.input + u.output;
            self.tokens = self.tokens.saturating_add(u.input + u.output);
        }
        true
    }

    /// 一次请求花了多少、什么币种（子代理的会话一笔笔交，阶段 3 P1）：没有价格的是 `None`。
    pub fn cost_of(&self, u: &Usage) -> Option<(String, f64)> {
        bill::charge(self.price.as_ref(), u)
    }

    /// 主请求一共用了多少 token（输入加输出，同子代理状态行的数法）：切回来照它接着数（SA-1a）。
    pub fn tokens(&self) -> u64 {
        self.tokens
    }

    /// 交给界面的样子。
    pub fn meter(&self) -> Meter {
        Meter {
            context: self.context,
            window: self.window,
            total: self.total,
            main: self.total,
            amounts: self.bill.amounts.clone(),
            unpriced: self.bill.unpriced,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn requests_add_up_and_a_priced_model_spends_dollars() {
        let price = Price::of(
            lm2_core::price::Rates {
                input: Some(2000.0),
                output: Some(10000.0),
                ..lm2_core::price::Rates::default()
            },
            lm2_core::price::USD,
        );
        let mut tally = Tally::new("p/m", Some(price), Some(128_000));
        tally.add(&Usage {
            input: 120,
            output: 12,
            ..Usage::default()
        });
        tally.add(&Usage::default());
        let meter = tally.meter();
        assert_eq!(
            (meter.context, meter.total.input(), meter.total.output),
            (132, 120, 12)
        );
        assert!((meter.amounts["USD"] - 0.36).abs() < 1e-9);
        let mut free = Tally::new("p/m", None, None);
        free.add(&Usage {
            input: 5,
            ..Usage::default()
        });
        assert!(free.meter().amounts.is_empty() && free.meter().unpriced == 1);
    }

    #[test]
    fn the_price_s_currency_and_multiplier_count() {
        // 同 h72 的 `m_price_local_false_multiplier`：每百万 1000、2000 元，倍率 0.5，用量 120/12，旧程序记 ¥0.072。
        let mut price = Price::of(
            lm2_core::price::Rates {
                input: Some(1000.0),
                output: Some(2000.0),
                ..lm2_core::price::Rates::default()
            },
            "CNY",
        );
        price.multiplier = 0.5;
        let mut tally = Tally::new("p/m", Some(price), None);
        tally.add(&Usage {
            input: 120,
            output: 12,
            ..Usage::default()
        });
        let meter = tally.meter();
        assert_eq!(meter.amounts.keys().collect::<Vec<_>>(), ["CNY"]);
        assert!((meter.amounts["CNY"] - 0.072).abs() < 1e-9, "{meter:?}");
        assert_eq!(
            tally.cost_of(&Usage {
                input: 1_000_000,
                ..Usage::default()
            }),
            Some(("CNY".to_owned(), 500.0))
        );
    }
}
