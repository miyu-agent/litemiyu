//! `usage_update` 的 `cost` 那一格（SU-3）：照核心那一份账（[`Bill`]，同底栏、`session_usage`）写。

use lm2_core::price::bill::{Bill, ordered};
use lm2_ui::json::Value;

use super::super::rpc::obj;

/// `{"amount": …, "currency": …}`：规范里这一格只写得下一种币。照现在的模型的币种 `mine`；账里没有这种币的（现在的模型没有
/// 价格，或者换过模型、钱都花在别的币上），照排在最前的那一种（美元在前，同底栏的先后）。别的币不写；一笔都算不出的是 `None`
/// （不写这一格），一部分算不出的只算算得出的（同底栏）。全是 0（本机的服务）的照写 0。
pub(super) fn field(bill: &Bill, mine: Option<&str>) -> Option<Value> {
    let amounts = ordered(&bill.amounts);
    let picked = amounts.iter().find(|(c, _)| Some(c.as_str()) == mine);
    let (currency, amount) = picked.or(amounts.first())?;
    Some(obj([
        ("amount", (*amount).into()),
        ("currency", currency.as_str().into()),
    ]))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn bill(amounts: &[(&str, f64)], unpriced: u64) -> Bill {
        Bill {
            amounts: amounts.iter().map(|(c, a)| ((*c).to_owned(), *a)).collect(),
            unpriced,
        }
    }

    fn written(bill: &Bill, mine: Option<&str>) -> Option<String> {
        field(bill, mine).map(|v| v.to_string())
    }

    #[test]
    fn one_currency_is_written_as_the_bill_has_it() {
        assert_eq!(written(&bill(&[], 0), Some("USD")), None, "一笔都没有");
        assert_eq!(written(&bill(&[], 3), Some("USD")), None, "全都算不出");
        assert_eq!(
            written(&bill(&[("USD", 0.36)], 2), Some("USD")).as_deref(),
            Some(r#"{"amount":0.36,"currency":"USD"}"#),
            "一部分算不出的只写算得出的"
        );
        let free = field(&bill(&[("USD", 0.0)], 0), Some("USD")).expect("本机的服务照写");
        assert_eq!(
            (free["amount"].as_f64(), free["currency"].as_str()),
            (Some(0.0), Some("USD")),
            "本机的服务照写 0"
        );
        assert_eq!(
            written(&bill(&[("CNY", 1.3)], 0), None).as_deref(),
            Some(r#"{"amount":1.3,"currency":"CNY"}"#),
            "现在的模型没有价格：照账里的币"
        );
    }

    #[test]
    fn with_two_currencies_the_current_model_s_one_is_written() {
        let two = bill(&[("CNY", 1.3), ("USD", 0.42)], 0);
        assert_eq!(
            written(&two, Some("CNY")).as_deref(),
            Some(r#"{"amount":1.3,"currency":"CNY"}"#)
        );
        assert_eq!(
            written(&two, Some("USD")).as_deref(),
            Some(r#"{"amount":0.42,"currency":"USD"}"#)
        );
        assert_eq!(
            written(&two, Some("EUR")).as_deref(),
            Some(r#"{"amount":0.42,"currency":"USD"}"#),
            "账里没有现在的币：美元在前"
        );
    }
}
