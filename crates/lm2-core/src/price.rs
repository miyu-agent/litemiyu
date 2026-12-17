//! 价格和花费（照 litemiyu `models/catalog/price.rs`、`models/price.rs` 的 `Tariff::cost`）：每一百万 token 的价，四项、币种，
//! 目录里的另带按上下文分的档（`tiers`）、超过 20 万的价（`context_over_200k`）、单写的思考价。
//!
//! - 按上下文分档：输入（没命中、命中、写进缓存三项加起来）严格大于哪一档的门槛，用门槛最高的那一档；`context_over_200k`
//!   当作门槛 200000 的一档，排在 `tiers` 后面，门槛一样的取先写的。档里没写的项用底价的。
//! - 金额 = (没命中 × 输入价 + 命中 × 读缓存价 + 写进缓存 × 写缓存价 + 输出 × 输出价) ÷ 1000000 × 倍率，照这个先后，双精度。
//! - 用量不是 0 的哪一项没有价格，算不出；单写了思考价、又和这一档的输出价不一样的，也算不出（思考算在输出里，拆不开）。
//! - 币种照那一份价格的，不换算。

use crate::record::Usage;

pub mod bill;
pub mod money;

/// 目录的 `context_over_200k` 当作这个门槛的一档。
pub const OVER_200K: u64 = 200_000;

/// 目录里的币种。
pub const USD: &str = "USD";

/// 价格按每一百万 token 写。
const PER: f64 = 1_000_000.0;

/// 四项的价：每一百万 token，没写的没有。
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct Rates {
    /// 输入（不算缓存的）。
    pub input: Option<f64>,
    pub output: Option<f64>,
    pub cache_read: Option<f64>,
    pub cache_write: Option<f64>,
}

/// 按上下文分的一档：输入超过 `size` 的照这一档的价。
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Tier {
    /// 门槛：超过多少 token。
    pub size: u64,
    pub rates: Rates,
}

/// 一个模型的价格。
#[derive(Debug, Clone, PartialEq)]
pub struct Price {
    /// 底价的四项。
    pub rates: Rates,
    /// 单写的思考价。
    pub reasoning: Option<f64>,
    /// 币种：ISO 4217 的三个大写字母。目录的是 `USD`。
    pub currency: String,
    /// 按上下文分的档，照写的先后。
    pub tiers: Vec<Tier>,
    /// 超过 20 万 token 的价。
    pub over_200k: Option<Rates>,
    /// 倍率（配置里模型的 `price_multiplier`，同旧程序 `Tariff::multiplier`；M-12）：[`Price::charge`] 照它乘。没写的是 1。
    pub multiplier: f64,
}

impl Price {
    /// 只有四项的价格。
    pub fn of(rates: Rates, currency: &str) -> Price {
        Price {
            rates,
            reasoning: None,
            currency: currency.to_owned(),
            tiers: Vec::new(),
            over_200k: None,
            multiplier: 1.0,
        }
    }

    /// 这一次的用量花了多少：照这一份的倍率（[`Price::multiplier`]）乘，币种是 [`Price::currency`]。
    pub fn charge(&self, usage: &Usage) -> Option<f64> {
        self.cost(usage, self.multiplier)
    }

    /// 本机的服务：四项都是 0。
    pub fn free() -> Price {
        let zero = Some(0.0);
        Price::of(
            Rates {
                input: zero,
                output: zero,
                cache_read: zero,
                cache_write: zero,
            },
            USD,
        )
    }

    /// 输入一共 `input` 个 token 时照哪一档：交回门槛（底价的没有）和这一档的四项（档里没写的用底价的）。
    pub fn at(&self, input: u64) -> (Option<u64>, Rates) {
        let over = self.over_200k.as_ref().map(|rates| (OVER_200K, rates));
        let tiers = self.tiers.iter().map(|tier| (tier.size, &tier.rates));
        let mut chosen: Option<(u64, &Rates)> = None;
        for (size, rates) in tiers.chain(over) {
            if input > size && chosen.is_none_or(|(highest, _)| size > highest) {
                chosen = Some((size, rates));
            }
        }
        match chosen {
            Some((size, tier)) => (Some(size), fill(&self.rates, tier)),
            None => (None, self.rates),
        }
    }

    /// 这一次的用量花了多少（币种是 [`Price::currency`]），乘上倍率 `multiplier`；算不出的没有（见模块的说明）。用量的
    /// 「没命中」是 `input - cache_read - cache_write`（同 [`crate::setup::Price::cost`]）。
    pub fn cost(&self, usage: &Usage, multiplier: f64) -> Option<f64> {
        let cached = usage.cache_read.saturating_add(usage.cache_write);
        let uncached = usage.input.saturating_sub(cached);
        let (_, rates) = self.at(uncached.saturating_add(cached));
        if self
            .reasoning
            .is_some_and(|reasoning| Some(reasoning) != rates.output)
        {
            return None;
        }
        let mut sum = 0.0;
        for (tokens, rate) in [
            (uncached, rates.input),
            (usage.cache_read, rates.cache_read),
            (usage.cache_write, rates.cache_write),
            (usage.output, rates.output),
        ] {
            if tokens > 0 {
                sum += tokens as f64 * rate?;
            }
        }
        Some(sum / PER * multiplier)
    }
}

/// 一档的价：档里写了的用档的，没写的用底价 `base` 的。
fn fill(base: &Rates, tier: &Rates) -> Rates {
    Rates {
        input: tier.input.or(base.input),
        output: tier.output.or(base.output),
        cache_read: tier.cache_read.or(base.cache_read),
        cache_write: tier.cache_write.or(base.cache_write),
    }
}

/// 从 litemiyu `models/price/tests.rs` 搬来，期望不改；旧的交回整份 `Cost`（金额、这一档的价、门槛），这里金额照
/// [`Price::cost`]、这一档照 [`Price::at`] 分开查。用量写成「没命中、命中、写缓存、输出」，换成 [`Usage`] 的总输入。
#[cfg(test)]
mod tests {
    use super::*;

    fn usage(uncached: u64, cache_read: u64, cache_write: u64, output: u64) -> Usage {
        Usage {
            input: uncached
                .saturating_add(cache_read)
                .saturating_add(cache_write),
            output,
            cache_read,
            cache_write,
        }
    }

    fn rates(
        input: Option<f64>,
        output: Option<f64>,
        read: Option<f64>,
        write: Option<f64>,
    ) -> Rates {
        Rates {
            input,
            output,
            cache_read: read,
            cache_write: write,
        }
    }

    /// 图纸「样子」里那一份：输入 0.15、输出 0.6、读缓存 0.003，美元。
    fn flash() -> Price {
        Price::of(rates(Some(0.15), Some(0.6), Some(0.003), None), "USD")
    }

    /// 这一次用的那一档：门槛、四项（旧 `Cost` 的 `above`、`price`）。
    fn tier_of(price: &Price, u: &Usage) -> (Option<u64>, Rates) {
        price.at(u.input)
    }

    #[test]
    fn the_drawing_adds_the_four_items_in_order() {
        let cost = flash().cost(&usage(1843, 0, 0, 26), 1.0).unwrap();
        assert_eq!(cost, (1843.0 * 0.15 + 26.0 * 0.6) / 1e6 * 1.0);
        assert_eq!(cost, 0.00029205);
        let mixed = flash().cost(&usage(38, 1792, 0, 14), 1.0).unwrap();
        let sum = 38.0 * 0.15 + 1792.0 * 0.003 + 14.0 * 0.6;
        assert_eq!(mixed, sum / 1e6);
    }

    #[test]
    fn the_highest_tier_strictly_exceeded_wins_and_fills_from_the_base() {
        let mut price = flash();
        price.tiers = vec![Tier {
            size: 128_000,
            rates: rates(Some(0.3), Some(1.2), None, None),
        }];
        price.over_200k = Some(rates(Some(0.6), None, None, None));
        let at = |input: u64| {
            let u = usage(input, 0, 0, 10);
            (tier_of(&price, &u), price.cost(&u, 1.0).unwrap())
        };
        let ((above, base), _) = at(128_000);
        assert_eq!((above, base.input), (None, Some(0.15)));
        let ((above, tiered), _) = at(128_001);
        assert_eq!(above, Some(128_000));
        assert_eq!(tiered.input, Some(0.3));
        assert_eq!(tiered.output, Some(1.2));
        assert_eq!(tiered.cache_read, Some(0.003), "档里没写的用底价");
        let ((above, top), amount) = at(200_001);
        assert_eq!(above, Some(200_000));
        assert_eq!(top.input, Some(0.6));
        assert_eq!(top.output, Some(0.6), "没写的用底价的，不是下一档的");
        assert_eq!(amount, (200_001.0 * 0.6 + 10.0 * 0.6) / 1e6);
        // 输入算三项：没命中的不多，命中的多，照样过线。
        let (above, _) = tier_of(&price, &usage(1, 128_000, 0, 0));
        assert_eq!(above, Some(128_000));
    }

    #[test]
    fn a_tier_written_at_the_same_size_comes_before_over_200k() {
        let mut price = flash();
        price.tiers = vec![Tier {
            size: 200_000,
            rates: rates(Some(0.5), None, None, None),
        }];
        price.over_200k = Some(rates(Some(0.9), None, None, None));
        let (above, rates) = tier_of(&price, &usage(300_000, 0, 0, 0));
        assert_eq!((above, rates.input), (Some(200_000), Some(0.5)));
        assert_eq!(
            price.cost(&usage(300_000, 0, 0, 0), 1.0),
            Some(300_000.0 * 0.5 / 1e6)
        );
    }

    #[test]
    fn a_used_item_without_a_price_means_no_cost() {
        // 写缓存没有价：用了的不算，没用的照算。
        assert_eq!(flash().cost(&usage(10, 0, 5, 1), 1.0), None);
        assert!(flash().cost(&usage(10, 0, 0, 1), 1.0).is_some());
        let no_output = Price::of(rates(Some(1.0), None, None, None), "USD");
        assert_eq!(no_output.cost(&usage(10, 0, 0, 1), 1.0), None);
        let free = no_output.cost(&usage(10, 0, 0, 0), 1.0).unwrap();
        assert_eq!(
            tier_of(&no_output, &usage(10, 0, 0, 0)).1.output,
            None,
            "只写有的几项"
        );
        assert_eq!(free, 10.0 / 1e6);
    }

    #[test]
    fn a_zero_usage_costs_zero_without_asking_for_any_price() {
        let empty = Price::of(Rates::default(), "USD");
        assert_eq!(empty.cost(&usage(0, 0, 0, 0), 1.0), Some(0.0));
        assert_eq!(tier_of(&empty, &usage(0, 0, 0, 0)).1, Rates::default());
    }

    #[test]
    fn a_reasoning_price_unlike_the_output_price_means_no_cost() {
        let mut price = flash();
        price.reasoning = Some(2.0);
        assert_eq!(price.cost(&usage(10, 0, 0, 1), 1.0), None);
        price.reasoning = Some(0.6);
        assert!(price.cost(&usage(10, 0, 0, 1), 1.0).is_some());
    }

    #[test]
    fn the_currency_follows_the_price_and_the_multiplier_applies() {
        let price = Price::of(rates(Some(2.0), Some(8.0), None, None), "CNY");
        let cost = price.cost(&usage(1000, 0, 0, 100), 0.5).unwrap();
        assert_eq!(price.currency, "CNY");
        assert_eq!(cost, (1000.0 * 2.0 + 100.0 * 8.0) / 1e6 * 0.5);
    }

    /// 鲁棒性（2026-10-22）：用量是供应商报的任意 u64，报得离谱也不许溢出 panic。
    #[test]
    fn a_huge_usage_report_does_not_overflow() {
        let outcome = std::panic::catch_unwind(|| flash().cost(&usage(u64::MAX, 1, 1, 1), 1.0));
        assert!(outcome.is_ok(), "用量报成 u64::MAX 时算金额 panic 了");
        let odd = Usage {
            input: 1,
            output: 0,
            cache_read: u64::MAX,
            cache_write: u64::MAX,
        };
        assert!(std::panic::catch_unwind(|| flash().cost(&odd, 1.0)).is_ok());
    }

    /// 本机的服务四项都是 0；目录的币种是美元。
    #[test]
    fn the_free_price_is_zero_in_dollars() {
        let free = Price::free();
        assert_eq!(free.currency, USD);
        assert_eq!(free.cost(&usage(1000, 10, 10, 100), 1.0), Some(0.0));
    }
}
