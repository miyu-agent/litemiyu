//! 会话的账（底栏、侧边栏、`/status` 的累计、花费，`Update::Meter`；旧程序 `lm-engine` 的 `Handle::meter` 和 `Tally`）：会话
//! 线程每次请求说完加一笔，打开旧会话时照补发读到的回答一笔笔加（阶段 2 块二：侧边栏拖选那几条要侧边栏写到花费）。只记几个数，
//! 不留每一笔。金额照这个模型的价格（配置里写了的照配置，没写的照模型目录）算，照价格的币种记、乘上配置里的倍率（2026-11-28
//! 帮手九十二，M-12：原来一律记成美元、不乘倍率），没有价格的记几次算不出。

use std::collections::BTreeMap;

use lm2_core::record::Usage;
use lm2_core::setup::Price;

use crate::compat::event::Usage as Spent;
use crate::compat::session::Meter;

/// 一个会话的账。
#[derive(Clone, Debug, Default)]
pub(crate) struct Tally {
    price: Option<Price>,
    window: Option<u64>,
    /// 会话累计用了多少。
    total: Spent,
    /// 最近一次请求的输入加输出（这时上下文里装了多少）。
    context: u64,
    /// 花了多少：币种到金额；一笔都算不出的是空的。
    amounts: BTreeMap<String, f64>,
    /// 报了用量、算不出金额的几次。
    unpriced: u64,
    /// 主请求（不算压缩的摘要请求）一共的输入加输出：子代理状态行的 token 数照它（SA-1a）。
    tokens: u64,
}

impl Tally {
    /// 一份空账：照 `price` 算金额，窗口 `window`。
    pub fn new(price: Option<Price>, window: Option<u64>) -> Tally {
        Tally {
            price,
            window,
            ..Tally::default()
        }
    }

    /// 换了模型（阶段 2 块四）：以后的请求照新的价格算，窗口换成新的；已经记下的不变。
    pub fn reprice(&mut self, price: Option<Price>, window: Option<u64>) {
        self.price = price;
        self.window = window;
    }

    /// 同价格、同窗口的一份空账。
    pub fn emptied(&self) -> Tally {
        Tally::new(self.price.clone(), self.window)
    }

    /// 加一次请求的用量（没报用量的是全 0，不算）。
    pub fn add(&mut self, u: &Usage) {
        if *u == Usage::default() {
            return;
        }
        let spent = Spent {
            uncached: u.input.saturating_sub(u.cache_read + u.cache_write),
            cache_read: u.cache_read,
            cache_write: u.cache_write,
            output: u.output,
            reasoning: None,
        };
        self.total = self.total.plus(&spent);
        self.context = u.input + u.output;
        self.tokens = self.tokens.saturating_add(u.input + u.output);
        self.priced(u);
    }

    /// 加一次辅助请求（压缩的摘要请求）的用量：算进累计和花费，不算这时上下文里装了多少。
    pub fn add_aside(&mut self, u: &Usage) {
        if *u == Usage::default() {
            return;
        }
        let spent = Spent {
            uncached: u.input.saturating_sub(u.cache_read + u.cache_write),
            cache_read: u.cache_read,
            cache_write: u.cache_write,
            output: u.output,
            reasoning: None,
        };
        self.total = self.total.plus(&spent);
        self.priced(u);
    }

    /// 一次请求花了多少、什么币种（子代理的会话一笔笔交，阶段 3 P1）：没有价格的是 `None`。
    pub fn cost_of(&self, u: &Usage) -> Option<(String, f64)> {
        let price = self.price.as_ref()?;
        Some((price.currency.clone(), price.charge(u)?))
    }

    fn priced(&mut self, u: &Usage) {
        match self.cost_of(u) {
            Some((currency, cost)) => *self.amounts.entry(currency).or_default() += cost,
            None => self.unpriced += 1,
        }
    }

    /// 主请求一共用了多少 token（输入加输出，同子代理状态行的数法）：切回来照它接着数（SA-1a）。
    pub fn tokens(&self) -> u64 {
        self.tokens
    }

    /// 交给界面的样子。
    pub fn meter(&self) -> Meter {
        let amounts = self.amounts.clone();
        Meter {
            context: self.context,
            window: self.window,
            total: self.total,
            main: self.total,
            amounts,
            unpriced: self.unpriced,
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
        let mut tally = Tally::new(Some(price), Some(128_000));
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
        let mut free = Tally::new(None, None);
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
        let mut tally = Tally::new(Some(price), None);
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
