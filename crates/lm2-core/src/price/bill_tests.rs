//! [`super`] 的测试：每一条照它记的模型的价、`spent` 算进去、子代理并进来、几种币和倍率、算不出的不编数、价格照配置取。

use std::path::{Path, PathBuf};

use super::*;
use crate::openai::Reply;
use crate::price::Rates;
use crate::record;
use crate::store::Lineage;

/// 测试的数据目录（在 `target/` 下，不放内存盘）。
fn root(name: &str) -> PathBuf {
    let root = PathBuf::from(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../target/lm2-test/bill"
    ))
    .join(format!("{name}-{}", std::process::id()));
    drop(std::fs::remove_dir_all(&root));
    root
}

fn answer(model: &str, u: Usage) -> Vec<u8> {
    let reply = Reply {
        text: "好了 ✅".into(),
        usage: u,
        ..Reply::default()
    };
    record::assistant(&reply, model)
}

fn usage(input: u64, cache_read: u64, cache_write: u64, output: u64) -> Usage {
    Usage {
        input,
        output,
        cache_read,
        cache_write,
    }
}

fn price(input: f64, output: f64, currency: &str) -> Price {
    Price::of(
        Rates {
            input: Some(input),
            output: Some(output),
            cache_read: Some(input / 10.0),
            cache_write: Some(input * 1.25),
        },
        currency,
    )
}

fn started(session: &str) -> Vec<u8> {
    let said = crate::tools::Said {
        key: "agent/started",
        fields: vec![
            ("job", "j1".to_owned()),
            ("title", "查一下".to_owned()),
            ("session", session.to_owned()),
        ],
        one: false,
    };
    record::tool_said("c1", "subagent", true, "Started j1.", Some(&said), false)
}

/// 换过模型（两个价不同、币种不同、一个带倍率）的会话：每一条照它记的模型的价；带缓存读写的照四项算；`spent` 算进去；
/// 子代理（连孙代理）并进来，fork 的子会话接过来的那一截不算。
#[test]
fn each_request_at_its_own_model_s_price_with_spent_and_agents() {
    let data = root("tree");
    let w = Path::new("/w");
    let s = store::create(&data, "p0000001", w, "p/a").expect("建得了");
    let (ua, ub, us) = (
        usage(1200, 300, 100, 80),
        usage(5000, 0, 0, 400),
        usage(9000, 0, 0, 700),
    );
    s.append(&record::user("先用 a 🙂", None)).expect("写得进");
    s.append(&answer("p/a", ua)).expect("写得进");
    s.append(&record::model("p/b")).expect("写得进");
    s.append(&answer("p/b", ub)).expect("写得进");
    s.append(&record::spent(&us, "p/b")).expect("写得进");
    s.append(&answer("p/b", Usage::default())).expect("写得进");
    s.append(&started("k0000001")).expect("写得进");
    s.append(&started("f0000001")).expect("写得进");
    let lineage = |fork| Lineage {
        parent: "p0000001".into(),
        job: "j1".into(),
        depth: 1,
        fork,
    };
    let kid = store::create_child(&data, ("k0000001", w, "p/a"), lineage(None)).expect("建得了");
    let uk = usage(700, 0, 0, 30);
    kid.append(&answer("p/a", uk)).expect("写得进");
    kid.append(&started("g0000001")).expect("写得进");
    let grand = store::create_child(&data, ("g0000001", w, "p/a"), lineage(None)).expect("建得了");
    grand.append(&record::spent(&uk, "p/a")).expect("写得进");
    // fork 的：开头两行接着父会话（里面 p/a 那一次不算）。
    let fork =
        store::create_child(&data, ("f0000001", w, "p/a"), lineage(Some(2))).expect("建得了");
    fork.append(&answer("p/b", ub)).expect("写得进");
    let a = price(2.0, 8.0, USD);
    let mut b = price(3.0, 12.0, "HKD");
    b.multiplier = 0.5;
    let mut prices = Prices::new(crate::setup::Paths::under(&data))
        .known("p/a", Some(a.clone()))
        .known("p/b", Some(b.clone()));
    let bill = tree(&data, s.log(), &mut prices);
    let charge = |p: &Price, u: &Usage| p.charge(u).expect("算得出");
    let usd = charge(&a, &ua) + charge(&a, &uk) + charge(&a, &uk);
    let hkd = charge(&b, &ub) + charge(&b, &us) + charge(&b, &ub);
    assert_eq!(bill.unpriced, 0, "{bill:?}");
    assert_eq!(bill.amounts.keys().collect::<Vec<_>>(), ["HKD", "USD"]);
    assert!((bill.amounts["USD"] - usd).abs() < 1e-12, "{bill:?}");
    assert!((bill.amounts["HKD"] - hkd).abs() < 1e-12, "{bill:?}");
    let written = bill.written().expect("有数");
    assert_eq!(
        written,
        format!(
            "${} + {} HKD",
            crate::price::money::amount(usd),
            crate::price::money::amount(hkd)
        )
    );
    assert!(written.starts_with('$'), "美元在前：{written}");
    drop((s, kid, grand, fork));
    drop(std::fs::remove_dir_all(&data));
}

/// 一部分没有价格的：同底栏，只写算得出的那部分（记下算不出的几次）；全部没有价格、本机的服务（0）的都不写。
#[test]
fn unpriced_requests_are_left_out_and_nothing_is_written_without_an_amount() {
    let data = root("unpriced");
    let s = store::create(&data, "p0000002", Path::new("/w"), "p/a").expect("建得了");
    s.append(&answer("p/a", usage(1000, 0, 0, 100)))
        .expect("写得进");
    s.append(&answer("q/none", usage(1000, 0, 0, 100)))
        .expect("写得进");
    let a = price(2.0, 8.0, USD);
    let paths = crate::setup::Paths::under(&data);
    let mut prices = Prices::new(paths.clone()).known("p/a", Some(a.clone()));
    let bill = tree(&data, s.log(), &mut prices);
    assert_eq!(bill.unpriced, 1, "配置里没有的 q/none 算不出");
    assert_eq!(bill.written().as_deref(), Some("$0.0028"));
    // 全部没有价格。
    let mut none = Prices::new(paths.clone()).known("p/a", None);
    let bill = tree(&data, s.log(), &mut none);
    assert_eq!((bill.written(), bill.unpriced), (None, 2));
    // 本机的服务：四项都是 0，写出来是 0 的不写（同底栏）。
    let mut free = Prices::new(paths)
        .known("p/a", Some(Price::free()))
        .known("q/none", Some(Price::free()));
    let bill = tree(&data, s.log(), &mut free);
    assert_eq!((bill.written(), bill.unpriced), (None, 0));
    drop(s);
    drop(std::fs::remove_dir_all(&data));
}

/// 不在手里的模型照配置取价：手写的价格和倍率（同开连接时的 `models::facts`），本机地址没写价格的算 0，配置里没有的没有。
#[test]
fn prices_follow_the_config_like_a_connection() {
    let data = root("config");
    let paths = crate::setup::Paths::under(&data);
    std::fs::create_dir_all(&paths.config).expect("建得了");
    std::fs::write(
        paths.config_file(),
        "[providers.relay]\nbase_url = \"https://relay.invalid/v1\"\n\n[providers.relay.models.\"m-1\"]\n\
         price = { input = 1000.0, output = 2000, currency = \"CNY\" }\nprice_multiplier = 0.5\n\n\
         [providers.home]\nbase_url = \"http://127.0.0.1:9/v1\"\n\n[providers.home.models.\"m-2\"]\n",
    )
    .expect("写得进");
    let mut prices = Prices::new(paths);
    let relay = prices.of("relay/m-1").cloned().expect("写了价格");
    assert_eq!(
        (
            relay.currency.as_str(),
            relay.rates.output,
            relay.multiplier
        ),
        ("CNY", Some(2000.0), 0.5)
    );
    assert_eq!(prices.of("home/m-2"), Some(&Price::free()));
    assert_eq!(prices.of("gone/m-3"), None);
    drop(std::fs::remove_dir_all(&data));
}
