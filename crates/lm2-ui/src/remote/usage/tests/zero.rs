//! 花费是零（主线 ZC-1）时手机用量那一行的花费段。

use super::*;

/// Android 用量那一行（2026-12-11 项目主人：「footer 金额为零时不应该显示金额的部分。安卓也是。」，主线 ZC-1）：免费的模型用了
/// token、一分钱没花，`session.parts` 只有累计那一段、没有 `cost`；同一轮换成有价格的模型，花了钱，金额那一段照写在累计后面，
/// 和 `cost` 是同一串。报文形状不变：`parts` 少一段字、`cost` 不给，应用（`UsageCell`）本来就照这样画。
#[test]
fn a_free_model_has_no_cost_in_the_android_usage_row() {
    let reply = Reply {
        text: "好🙂".into(),
        usage: record::Usage {
            input: 1_000,
            output: 100,
            ..record::Usage::default()
        },
        ..Reply::default()
    };
    let replied = lm2_core::turn::Event::Replied {
        reply: &reply,
        first_ms: Some(100),
        ms: 600,
        cut: None,
    };
    let priced = lm2_core::setup::Price::of(
        lm2_core::price::Rates {
            input: Some(0.14),
            output: Some(0.28),
            ..lm2_core::price::Rates::default()
        },
        lm2_core::price::USD,
    );
    let session = |price: lm2_core::setup::Price| {
        let mut b = Book::new(words(), Some(price), (Some(1_000_000), Some(850_000)));
        b.start();
        b.event(&replied, "fake/m");
        b.session()
    };
    let free = session(lm2_core::setup::Price::free());
    assert_eq!(parts(&free), ["Σ1.1k(C0%)"], "免费的模型：没有金额那一段");
    assert!(free.get("cost").is_none(), "免费的模型：不给 cost");
    assert!(!parts(&free).iter().any(|p| p.contains('$')));
    let paid = session(priced);
    let cost = paid["cost"].as_str().expect("花了钱：给 cost").to_owned();
    assert!(cost.starts_with('$') && cost != "$0.00", "{cost}");
    assert_eq!(parts(&paid), ["Σ1.1k(C0%)".to_owned(), cost]);
}
