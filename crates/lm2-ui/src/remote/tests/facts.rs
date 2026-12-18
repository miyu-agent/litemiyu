//! 从供应商清单加的一家，模型资料（窗口、看图、思考档位、价格）照目录落盘（2026-12-03 帮手二十七，`remote/catalog.rs`）。
//! 项目主人在手机上照清单加了 OpenCode Go：取目录那一下这一家还不在配置里，它的资料没落盘，之后也没人取，于是对话没有用量、
//! 看图、思考档位都不对。目录、供应商都是本机的假服务。

use std::sync::atomic::Ordering;
use std::time::{Duration, SystemTime};

use lm2_core::catalog::How;

use super::net::{UPDATE, catalog_config, serve_catalog};
use super::{FAKE_KEY, Home, Talk, provider, served_listing};
use crate::json::{Value, json};
use crate::remote::catalog::{Tries, When, planned};

/// 只有一家的目录（照 models.dev 的形状，同 opencode-go 那一条）：编号 `fakevendor`，地址是本机的假供应商；`m1` 有窗口、看图、
/// 三档思考、价格。
fn vendor_with_facts(base_url: &str) -> &'static str {
    let text = format!(
        r#"{{"fakevendor":{{"id":"fakevendor","name":"假供应商","api":"{base_url}","npm":"@ai-sdk/openai-compatible","env":["FAKE_VENDOR_KEY"],"models":{{"m1":{{"id":"m1","name":"模型一","reasoning":true,"reasoning_options":[{{"type":"effort","values":["low","high","max"]}}],"tool_call":true,"modalities":{{"input":["text","image"],"output":["text"]}},"limit":{{"context":128000,"output":8000}},"cost":{{"input":0.15,"output":0.6,"cache_read":0.003}}}}}}}}}}"#
    );
    Box::leak(text.into_boxed_str())
}

/// `fakevendor/m1` 这时的资料（同开会话时备连供应商要的那一步）。
fn facts(home: &Home) -> lm2_core::models::Facts {
    let paths = home.paths();
    let Ok(model) = lm2_core::setup::model(&paths, Some("fakevendor/m1")) else {
        panic!("配置里有 fakevendor/m1");
    };
    lm2_core::models::facts(&paths.cache, &model)
}

/// 列表里 `m1` 那一行。
fn m1(listed: &Value) -> Value {
    provider(listed, "fakevendor")["models"]
        .as_array()
        .and_then(|all| all.iter().find(|m| m["id"] == "m1").cloned())
        .unwrap_or_else(|| panic!("有 m1：{listed}"))
}

/// 项目主人的路：取清单 → 照清单加 → 设默认模型 → 列出来。加完那一下补取了目录，这一家的窗口、看图、思考档位、价格都有。
#[test]
fn a_provider_added_from_the_catalog_gets_its_model_facts() {
    let server = served_listing(r#"{"data":[{"id":"m1"}]}"#, vec![]);
    let (url, count) = serve_catalog(vendor_with_facts(&server.base_url));
    let home = Home::new("facts-add");
    home.write_config(&catalog_config(&url));
    let mut talk = Talk::start_with(&home, &UPDATE);
    talk.ok("_litemiyu/providers/catalog", json!({"refresh": true}));
    assert_eq!(count.load(Ordering::SeqCst), 1);
    let added = talk.ok(
        "_litemiyu/providers/add",
        json!({"catalog": "fakevendor", "key": FAKE_KEY}),
    );
    assert_eq!(count.load(Ordering::SeqCst), 2, "加完补取了一次目录");
    let model = added["models"]
        .as_array()
        .and_then(|all| all.iter().find(|m| m["id"] == "m1").cloned())
        .expect("回答里有 m1");
    assert_eq!(model["images"], true, "加完的回答里就看得出能看图：{added}");
    talk.ok("_litemiyu/models/default", json!({"chat": "fakevendor/m1"}));
    let listed = talk.ok("_litemiyu/providers/list", json!({}));
    let row = m1(&listed);
    assert_eq!(row["images"], true, "{row}");
    assert_eq!(row["efforts"], json!(["low", "high", "max"]), "{row}");
    let got = facts(&home);
    assert_eq!(got.window, Some(128_000), "知道窗口才发用量");
    assert!(got.sees);
    assert!(
        got.price.is_some(),
        "有价格才算得出花费（假供应商在本机，照 0 算）"
    );
    // 写明不在本机的照目录的价格。
    let text = home.config_text().replace(
        "[providers.fakevendor]\n",
        "[providers.fakevendor]\nlocal = false\n",
    );
    home.write_config(&text);
    let priced = facts(&home).price.expect("有价格");
    assert!(
        priced.rates.input.is_some_and(|rate| rate > 0.0),
        "照目录的价格"
    );
    // 资料都有了：再改这一家不再取。
    talk.ok(
        "_litemiyu/providers/update",
        json!({"id": "fakevendor", "name": "改个名🙂"}),
    );
    assert_eq!(count.load(Ordering::SeqCst), 2, "要的都在本地的不取");
    talk.finish();
}

/// 改一家（换地址、换 key）以后它的资料本地没有的，同样补取。
#[test]
fn updating_a_provider_fetches_facts_that_are_missing() {
    let server = served_listing(r#"{"data":[{"id":"m1"}]}"#, vec![]);
    let (url, count) = serve_catalog(vendor_with_facts(&server.base_url));
    let home = Home::new("facts-update");
    home.write_config(&catalog_config(&url));
    let mut talk = Talk::start_with(&home, &UPDATE);
    talk.ok("_litemiyu/providers/catalog", json!({}));
    talk.ok(
        "_litemiyu/providers/add",
        json!({"catalog": "fakevendor", "key": FAKE_KEY}),
    );
    assert_eq!(count.load(Ordering::SeqCst), 2);
    // 缓存被清掉了（系统清了应用的缓存）：改一下这一家就补回来。
    std::fs::remove_dir_all(home.paths().cache.join("models")).expect("删得了缓存");
    assert_eq!(facts(&home).window, None);
    let updated = talk.ok(
        "_litemiyu/providers/update",
        json!({"id": "fakevendor", "key": "sk-换一个-假的"}),
    );
    assert_eq!(count.load(Ordering::SeqCst), 3, "{updated}");
    assert_eq!(facts(&home).window, Some(128_000));
    talk.finish();
}

/// 关着 `update` 的不取：加照样加上，资料照配置的（没有）。
#[test]
fn nothing_is_fetched_when_updates_are_off() {
    let server = served_listing(r#"{"data":[{"id":"m1"}]}"#, vec![]);
    let (url, count) = serve_catalog(vendor_with_facts(&server.base_url));
    let home = Home::new("facts-off");
    home.write_config(&catalog_config(&url));
    let mut talk = Talk::start_with(&home, &UPDATE);
    talk.ok("_litemiyu/providers/catalog", json!({}));
    home.write_config(&format!("{}update = false\n", catalog_config(&url)));
    let mut off = Talk::start(&home);
    let added = off.ok(
        "_litemiyu/providers/add",
        json!({"catalog": "fakevendor", "key": FAKE_KEY}),
    );
    assert_eq!(added["id"], "fakevendor", "{added}");
    assert_eq!(count.load(Ordering::SeqCst), 1, "关着的不取");
    talk.finish();
    off.finish();
}

/// 一家照目录配好、默认模型指着它的配置（目录地址 `url`）。
fn configured(url: &str) -> String {
    format!(
        "[ui]\nlanguage = \"zh\"\n\n[providers.fakevendor]\nkey = {{ env = \"LITEMIYU_TEST_KEY\" }}\n\n\
         [models]\nchat = \"fakevendor/m1\"\n\n[models.catalog]\nurl = \"{url}\"\n"
    )
}

/// 缓存里的目录记成很久以前取的（`catalog-meta.json` 的 `fetched` 改成 2020 年）：造「旧过 `every`」。
fn age(home: &Home) {
    let meta = home.paths().cache.join("models").join("catalog-meta.json");
    let text = std::fs::read_to_string(&meta).expect("取过目录");
    let key = r#""fetched":""#;
    let start = text.find(key).expect("记着时刻") + key.len();
    let end = start + text[start..].find('"').expect("时刻是字符串");
    let aged = format!("{}2020-01-01T00:00:00.000Z{}", &text[..start], &text[end..]);
    std::fs::write(&meta, aged).expect("写得进");
}

/// 什么时候取、怎么取：开会话（同终端说一句话以后那一下）只补缺的，旧过 `every` 的不取；列模型（同终端 `/model`）缺的补、
/// 旧的刷新。没取到的补的五分钟、刷新的一小时以内不再取；关着 `update` 的不取。
#[test]
fn opening_only_fills_gaps_and_listing_also_refreshes() {
    let server = served_listing(r#"{"data":[{"id":"m1"}]}"#, vec![]);
    let (url, _) = serve_catalog(vendor_with_facts(&server.base_url));
    let home = Home::new("facts-plan");
    home.write_config(&configured(&url));
    let paths = home.paths();
    let doc = lm2_core::setup::config(&paths)
        .expect("读得懂")
        .expect("有配置");
    let now = SystemTime::now();
    let how = |when, at: SystemTime, failed| {
        planned(&paths, &doc, when, at, failed).map(|(_, _, how)| how)
    };
    for when in [When::Opened, When::Listing] {
        assert_eq!(how(when, now, None), Some(How::Need), "没有目录的补");
    }
    let minute = Duration::from_secs(60);
    assert_eq!(
        how(When::Opened, now, Some((now - minute, How::Need))),
        None,
        "补失败五分钟以内不再试"
    );
    assert_eq!(
        how(When::Opened, now, Some((now - 6 * minute, How::Need))),
        Some(How::Need)
    );
    let (url_planned, want, need) = planned(&paths, &doc, When::Opened, now, None).expect("要取");
    assert_eq!(url_planned, url);
    lm2_core::catalog::fetch(
        &paths.cache,
        &url,
        &want,
        need,
        &lm2_core::turn::Cancel::new(),
    )
    .expect("取得到");
    for when in [When::Opened, When::Listing] {
        assert_eq!(how(when, now, None), None, "要的都在、没旧的不取");
    }
    let later = now + Duration::from_secs(25 * 3600);
    assert_eq!(
        how(When::Opened, later, None),
        None,
        "开会话不因为旧过 24 小时去取（项目主人 2026-12-01）"
    );
    assert_eq!(
        how(When::Listing, later, None),
        Some(How::Refresh),
        "列模型时旧过 24 小时的刷新"
    );
    assert_eq!(
        how(
            When::Listing,
            later,
            Some((later - 30 * minute, How::Refresh))
        ),
        None,
        "刷新失败一小时以内不再试"
    );
    assert_eq!(
        how(
            When::Listing,
            later,
            Some((later - 61 * minute, How::Refresh))
        ),
        Some(How::Refresh)
    );
    // 这一家的资料没了（缓存被清了一部分）：开会话也补。
    let block = paths
        .cache
        .join("models")
        .join(lm2_core::catalog::block_file("fakevendor"));
    std::fs::remove_file(&block).expect("落过这一家的资料");
    assert_eq!(how(When::Opened, later, None), Some(How::Need), "缺了的补");
    home.write_config(
        &configured(&url).replace("[models.catalog]\n", "[models.catalog]\nupdate = false\n"),
    );
    let off = lm2_core::setup::config(&paths)
        .expect("读得懂")
        .expect("有配置");
    for when in [When::Opened, When::Listing] {
        assert_eq!(
            planned(&paths, &off, when, later, None).map(|(_, _, h)| h),
            None,
            "关着的不取"
        );
    }
}

/// 目录帮不上的（只配了本机的服务）不取。
#[test]
fn only_local_providers_need_no_catalog() {
    let home = Home::new("facts-local");
    home.write_config(
        "[providers.mine]\ndriver = \"openai-chat\"\nbase_url = \"http://127.0.0.1:9/v1\"\n\n[models]\nchat = \"mine/m\"\n\n\
         [models.catalog]\nurl = \"http://127.0.0.1:9/api.json\"\n",
    );
    let paths = home.paths();
    let doc = lm2_core::setup::config(&paths)
        .expect("读得懂")
        .expect("有配置");
    for when in [When::Opened, When::Listing] {
        assert!(planned(&paths, &doc, when, SystemTime::now(), None).is_none());
    }
}

/// 开会话时在后台取：取到了资料落盘；正在取、刚取完都不再起一趟。
#[test]
fn a_session_fetches_in_the_background_once() {
    static TRIES: Tries = Tries::new();
    let server = served_listing(r#"{"data":[{"id":"m1"}]}"#, vec![]);
    let (url, count) = serve_catalog(vendor_with_facts(&server.base_url));
    let home = Home::new("facts-background");
    home.write_config(&configured(&url));
    assert_eq!(facts(&home).window, None, "开始时不知道窗口");
    let fetching = TRIES.in_background(&home.paths()).expect("起了一趟");
    fetching.join().expect("取的那条线程没崩");
    assert_eq!(count.load(Ordering::SeqCst), 1);
    assert_eq!(facts(&home).window, Some(128_000));
    assert!(
        lm2_core::catalog::generation(&home.paths().cache).is_some(),
        "换了一代：开着的会话下一轮照它重备"
    );
    assert!(
        TRIES.in_background(&home.paths()).is_none(),
        "要的都在了不再取"
    );
    assert_eq!(count.load(Ordering::SeqCst), 1);
}

/// 后台没取到：记下，五分钟以内再开会话不再试。
#[test]
fn a_failed_background_fetch_waits_before_trying_again() {
    static TRIES: Tries = Tries::new();
    let home = Home::new("facts-background-down");
    home.write_config(&configured("http://127.0.0.1:9/api.json"));
    let fetching = TRIES.in_background(&home.paths()).expect("起了一趟");
    fetching.join().expect("取的那条线程没崩");
    assert!(
        TRIES.in_background(&home.paths()).is_none(),
        "刚失败的不再试"
    );
}

/// 开会话只补缺的：资料都在、只是旧过 `every` 的不取（项目主人 2026-12-01：说话本身不因为旧了去取）；列模型那一下照终端
/// `/model` 刷新，两处共用一份。
#[test]
fn opening_a_session_leaves_a_stale_catalog_to_the_model_list() {
    static TRIES: Tries = Tries::new();
    let server = served_listing(r#"{"data":[{"id":"m1"}]}"#, vec![]);
    let (url, count) = serve_catalog(vendor_with_facts(&server.base_url));
    let home = Home::new("facts-stale");
    home.write_config(&configured(&url));
    let fetching = TRIES.in_background(&home.paths()).expect("缺的补");
    fetching.join().expect("取的那条线程没崩");
    assert_eq!(count.load(Ordering::SeqCst), 1);
    age(&home);
    assert!(
        TRIES.in_background(&home.paths()).is_none(),
        "只是旧了的，开会话不取"
    );
    assert_eq!(count.load(Ordering::SeqCst), 1);
    let cancel = lm2_core::turn::Cancel::new();
    assert_eq!(
        TRIES.now(&home.paths(), &cancel),
        Some(true),
        "列模型时刷新"
    );
    assert_eq!(count.load(Ordering::SeqCst), 2);
    assert_eq!(TRIES.now(&home.paths(), &cancel), None, "刚刷新过的不再取");
}

/// 列模型时没取到：记下，刷新的一小时、补的五分钟以内再列不再试（同终端 `may_try`）。
#[test]
fn a_failed_listing_fetch_waits_before_trying_again() {
    static TRIES: Tries = Tries::new();
    let home = Home::new("facts-listing-down");
    home.write_config(&configured("http://127.0.0.1:9/api.json"));
    let cancel = lm2_core::turn::Cancel::new();
    assert_eq!(TRIES.now(&home.paths(), &cancel), Some(false), "去取了");
    assert_eq!(TRIES.now(&home.paths(), &cancel), None, "刚失败的不再试");
    assert!(
        TRIES.in_background(&home.paths()).is_none(),
        "开会话那一下也照同一份等"
    );
}

/// `_litemiyu/providers/refresh`：照终端列 `/model` 办目录：没旧的不取，旧过 `every` 的刷新（模型列表一分钟以内拉过的不再拉）。
#[test]
fn refreshing_a_provider_also_refreshes_a_stale_catalog() {
    let server = served_listing(r#"{"data":[{"id":"m1"}]}"#, vec![]);
    let (url, count) = serve_catalog(vendor_with_facts(&server.base_url));
    let home = Home::new("facts-refresh");
    home.write_config(&catalog_config(&url));
    let mut talk = Talk::start_with(&home, &UPDATE);
    talk.ok("_litemiyu/providers/catalog", json!({}));
    talk.ok(
        "_litemiyu/providers/add",
        json!({"catalog": "fakevendor", "key": FAKE_KEY}),
    );
    assert_eq!(count.load(Ordering::SeqCst), 2);
    let listings = || {
        server
            .received()
            .iter()
            .filter(|r| r.path.ends_with("/models"))
            .count()
    };
    let before = listings();
    let refreshed = talk.ok("_litemiyu/providers/refresh", json!({"id": "fakevendor"}));
    assert_eq!(listings(), before, "加的时候刚拉过列表：一分钟以内不再拉");
    assert_eq!(
        count.load(Ordering::SeqCst),
        2,
        "目录没旧的不取：{refreshed}"
    );
    age(&home);
    let refreshed = talk.ok("_litemiyu/providers/refresh", json!({"id": "fakevendor"}));
    assert_eq!(count.load(Ordering::SeqCst), 3, "旧了的刷新：{refreshed}");
    let row = refreshed["models"]
        .as_array()
        .and_then(|all| all.iter().find(|m| m["id"] == "m1").cloned())
        .unwrap_or_else(|| panic!("回答里有 m1：{refreshed}"));
    assert_eq!(row["images"], true, "{refreshed}");
    talk.finish();
}
