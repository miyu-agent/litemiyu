//! SU-1：底栏和 `session_usage` 是同一个数。同一份日志（换过模型的两个价、两种币、倍率、缓存读写、`spent`、子代理连孙代理）
//! 喂两边：界面重开会话的那一路（`Replay` 一路加账、以前派的子代理 [`super::earlier`]，照 `Talk::spent` 合起来）、跑着的时候那一路
//! （`Tally` 每次请求照那时的价加、换模型 `reprice`、子代理一笔笔交 `Billed`），和核心 `session_usage` 照的
//! [`lm2_core::price::bill::tree`]，写出来逐字相同。

use std::path::{Path, PathBuf};

use lm2_core::openai::Reply;
use lm2_core::price::bill::{self, Prices};
use lm2_core::price::{Price, Rates, USD};
use lm2_core::record::{self, Usage};
use lm2_core::store::{self, Lineage};

use super::super::super::meter::Tally;
use super::super::super::replay::Replay;

fn answer(model: &str, usage: Usage) -> Vec<u8> {
    let reply = Reply {
        text: "好了 🙂".into(),
        usage,
        ..Reply::default()
    };
    record::assistant(&reply, model)
}

fn started(session: &str) -> Vec<u8> {
    let said = lm2_core::tools::Said {
        key: "agent/started",
        fields: vec![("job", "j1".to_owned()), ("session", session.to_owned())],
        one: false,
    };
    record::tool_said("c1", "subagent", true, "Started j1.", Some(&said), false)
}

fn price(input: f64, output: f64, currency: &str, multiplier: f64) -> Price {
    let mut price = Price::of(
        Rates {
            input: Some(input),
            output: Some(output),
            cache_read: Some(input / 10.0),
            cache_write: Some(input * 1.25),
        },
        currency,
    );
    price.multiplier = multiplier;
    price
}

#[test]
fn the_status_bar_and_session_usage_write_the_same_amount() {
    let data = PathBuf::from(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../target/lm2-test/same-bill"
    ))
    .join(std::process::id().to_string());
    drop(std::fs::remove_dir_all(&data));
    let w = Path::new("/w");
    let (a, b) = (price(3.0, 15.0, USD, 1.0), price(2.0, 8.0, "CNY", 0.5));
    let (ua, ub, us, uk) = (
        Usage {
            input: 12_000,
            output: 800,
            cache_read: 9_000,
            cache_write: 1_000,
        },
        Usage {
            input: 30_000,
            output: 1_200,
            cache_read: 0,
            cache_write: 0,
        },
        Usage {
            input: 40_000,
            output: 2_000,
            cache_read: 0,
            cache_write: 0,
        },
        Usage {
            input: 5_000,
            output: 300,
            cache_read: 4_000,
            cache_write: 0,
        },
    );
    let main = store::create(&data, "p0000001", w, "p/a").expect("建得了");
    let lines: Vec<Vec<u8>> = vec![
        record::user("算一下 😀", None),
        answer("p/a", ua),
        started("k0000001"),
        record::model("p/b"),
        answer("p/b", ub),
        record::spent(&us, "p/b"),
    ];
    for line in &lines {
        main.append(line).expect("写得进");
    }
    let lineage = Lineage {
        parent: "p0000001".into(),
        job: "j1".into(),
        depth: 1,
        fork: None,
    };
    let kid = store::create_child(&data, ("k0000001", w, "p/a"), lineage.clone()).expect("建得了");
    kid.append(&answer("p/a", uk)).expect("写得进");
    kid.append(&started("g0000001")).expect("写得进");
    let grand = store::create_child(&data, ("g0000001", w, "p/a"), lineage).expect("建得了");
    grand.append(&answer("p/a", uk)).expect("写得进");
    grand.append(&record::spent(&uk, "p/a")).expect("写得进");
    let prices = || {
        Prices::new(lm2_core::setup::Paths::under(&data))
            .known("p/a", Some(a.clone()))
            .known("p/b", Some(b.clone()))
    };
    // 核心：`session_usage` 写的那个数。
    let tool = bill::tree(&data, main.log(), &mut prices())
        .written()
        .expect("有数");
    // 界面重开会话：一路加账（现在在用 p/b），以前派的子代理另算一份，合起来照 `Talk::spent`。
    let mut replay = Replay::new(false);
    replay.tally = Some(Tally::new("p/b", Some(b.clone()), None));
    replay.prices = Some(prices());
    let mut out = Vec::new();
    let mut buf = Vec::new();
    for i in 0..main.len() {
        main.read(i, &mut buf).expect("读得了");
        replay.read(
            i,
            record::Record::parse(&buf, false).expect("读得懂"),
            &mut out,
        );
    }
    let mut reopened = replay.tally.take().expect("有账").meter();
    let agents = super::earlier(
        &data,
        main.log(),
        Tally::new("p/b", Some(b.clone()), None),
        Some(prices()),
    )
    .expect("派过");
    reopened.merge(&agents);
    let shown = lm2_core::price::money::amounts(&reopened.spent());
    // 跑着的时候：每次请求照那时的价，换了模型以后照新的；子代理每次请求交一笔，界面加进主会话。
    let mut live = Tally::new("p/a", Some(a.clone()), None);
    live.add(&ua);
    live.reprice("p/b", Some(b.clone()), None);
    live.add(&ub);
    live.add_aside(&us);
    let mut running = live.meter();
    let child = Tally::new("p/a", Some(a.clone()), None);
    for u in [uk, uk, uk] {
        let (currency, amount) = child.cost_of(&u).expect("有价");
        *running.amounts.entry(currency).or_default() += amount;
    }
    let bar = lm2_core::price::money::amounts(&running.spent());
    assert!(
        tool.starts_with('$') && tool.contains(" + ¥"),
        "两种币，美元在前：{tool}"
    );
    assert_eq!(shown.as_deref(), Some(tool.as_str()), "重开以后的底栏");
    assert_eq!(bar.as_deref(), Some(tool.as_str()), "跑着时的底栏");
    drop((main, kid, grand));
    drop(std::fs::remove_dir_all(&data));
}
