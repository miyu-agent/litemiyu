//! 什么时候取、配置怎么读（从 litemiyu `lm-engine/tests/models/main.rs`、`lm-kernel/src/models/provider/tests.rs` 搬来，期望不改）：
//! 失败了五分钟或一小时后再试，旧过 `every` 的取。取目录本身（连本机的假服务器）在 `tests_get.rs`。

use std::time::{Duration, SystemTime};

use super::tests::{scratch, seed};
use super::*;

const OLD: &str = "2026-09-01T00:00:00.000Z";

#[test]
fn the_next_try_waits_for_every_or_after_a_failure() {
    let now = SystemTime::UNIX_EPOCH + Duration::from_secs(1_000_000);
    let day = Duration::from_secs(86_400);
    assert_eq!(
        next_try(now, None, day, None),
        Duration::ZERO,
        "缓存里没有：马上取"
    );
    let fetched = now - Duration::from_secs(3600);
    assert_eq!(
        next_try(now, Some(fetched), day, None),
        day - Duration::from_secs(3600)
    );
    assert_eq!(
        next_try(now, Some(now - 2 * day), day, None),
        Duration::ZERO,
        "旧过了"
    );
    let minute_ago = Some(now - Duration::from_secs(60));
    assert_eq!(
        next_try(now, Some(now - 2 * day), day, minute_ago),
        RETRY - Duration::from_secs(60),
        "缓存里有：失败了一小时后再试"
    );
    assert_eq!(
        next_try(now, None, day, minute_ago),
        RETRY_EMPTY - Duration::from_secs(60),
        "缓存里没有：失败了五分钟后再试"
    );
    assert_eq!(RETRY, Duration::from_secs(3600));
    assert_eq!(RETRY_EMPTY, Duration::from_secs(300));
    assert_eq!(CONNECT, Duration::from_secs(5), "连不上早点认输");
    assert_eq!(TIMEOUT, Duration::from_secs(30));
    assert_eq!(LIMIT, 32 * 1024 * 1024);
}

/// 要不要取照缓存里那一份的 `meta`：没有目录的取；时刻读不懂的当最旧；刚取过的不取。
#[test]
fn due_follows_the_cached_copy() {
    let day = Duration::from_secs(86_400);
    let now = SystemTime::now();
    assert!(due(&scratch("due-none"), day, now, None), "缓存里没有");
    let cache = seed("due", r#"{"p": {"models": {"m": {}}}}"#, &Want::default());
    let dir = cache.join("models");
    let mut old = Meta::read(&dir).expect("写了 meta");
    old.fetched = "not a time".to_owned();
    old.write(&dir).expect("写得进");
    assert!(due(&cache, day, now, None), "时刻读不懂：当最旧");
    let fresh = Meta {
        generation: old.generation,
        source: "u".to_owned(),
        fetched: meta::now_text(),
        etag: None,
    };
    fresh.write(&dir).expect("写得进");
    assert!(!due(&cache, day, now, None), "刚取过");
    assert!(due(&cache, day, now + 2 * day, None), "旧过了");
    assert!(
        !due(&cache, day, now + 2 * day, Some(now + 2 * day)),
        "刚失败过：一小时后再试"
    );
    let at = meta::parse_time(OLD).expect("读得懂");
    assert_eq!(meta::time_text(at), OLD, "写法读回来一样");
    assert_eq!(
        meta::parse_time("2026-10-01T03:25:54Z"),
        meta::parse_time("2026-10-01T03:25:54.000Z")
    );
    for bad in [
        "",
        "2026-10-01",
        "2026-13-01T00:00:00Z",
        "2026-10-01T00:00:00",
        "2026-10-01T00:00:00.Z",
    ] {
        assert_eq!(meta::parse_time(bad), None, "{bad:?}");
    }
}

/// `[models.catalog]`：出厂的、写了的、写错的、环境变量压过的、地址写成环境变量的引用的。
#[test]
fn the_settings_read_with_their_defaults() {
    let read = |text: &str, env: &[(&str, &str)]| {
        let doc = crate::toml::parse(text).expect("写法对");
        let env = |name: &str| {
            env.iter()
                .find(|(k, _)| *k == name)
                .map(|(_, v)| (*v).to_owned())
        };
        meta::settings_with(&doc, &env)
    };
    let day = Duration::from_secs(86_400);
    let default = (true, "https://models.dev/api.json".to_owned(), day);
    assert_eq!(read("", &[]), default);
    assert_eq!(
        read(
            "[models.catalog]\nupdate = false\nurl = \"http://127.0.0.1:9/x\"\nevery = \"2h\"\n",
            &[]
        ),
        (
            false,
            "http://127.0.0.1:9/x".to_owned(),
            Duration::from_secs(7200)
        )
    );
    let forced = read(
        "[models.catalog]\nupdate = false\n",
        &[("LITEMIYU_CATALOG_UPDATE", " TRUE ")],
    );
    assert!(forced.0, "环境变量压过配置");
    assert!(!read("", &[("LITEMIYU_CATALOG_UPDATE", "false")]).0);
    assert!(
        read("", &[("LITEMIYU_CATALOG_UPDATE", "0")]).0,
        "读不懂的当没设"
    );
    for every in ["\"30m\"", "\"31d\"", "\"0\"", "\"1.5h\"", "86400"] {
        assert_eq!(
            read(&format!("[models.catalog]\nevery = {every}\n"), &[]).2,
            day,
            "{every}"
        );
    }
    assert_eq!(
        read("[models.catalog]\nevery = \"3600\"\n", &[]).2,
        Duration::from_secs(3600)
    );
    assert_eq!(
        read("[models.catalog]\nurl = \"ftp://x\"\n", &[]).1,
        default.1,
        "写错的照出厂的"
    );
    let env_url = "[models.catalog]\nurl = { env = \"CAT_URL\" }\n";
    assert_eq!(
        read(env_url, &[("CAT_URL", "http://127.0.0.1:1/a")]).1,
        "http://127.0.0.1:1/a"
    );
    assert_eq!(read(env_url, &[]).1, "", "没设：没有地址");
    assert_eq!(read(env_url, &[("CAT_URL", "")]).1, "", "设成空的");
}

/// 目录帮不帮得上：都在本机、没写 `catalog` 的用不着取目录；有一家网上的、写了 `catalog` 的、地址是环境变量的要。
#[test]
fn only_providers_on_the_network_want_the_catalog() {
    let wants = |text: &str| wants_catalog(&crate::toml::parse(text).expect("写法对"));
    assert!(!wants(""), "一家都没配");
    let local = "[providers.a]\nbase_url = \"http://127.0.0.1:8080/v1\"\n[providers.b]\nbase_url = \"http://localhost:11434/v1\"\n[providers.c]\nbase_url = \"https://lan.example/v1\"\nlocal = true\n";
    assert!(!wants(local), "都在本机");
    assert!(wants(&format!(
        "{local}[providers.d]\nbase_url = \"https://api.deepseek.com\"\n"
    )));
    assert!(wants(
        "[providers.a]\nbase_url = \"http://127.0.0.1:8080/v1\"\ncatalog = \"deepseek\"\n"
    ));
    assert!(
        wants("[providers.deepseek]\nkey = { env = \"K\" }\n"),
        "没写地址：照目录认"
    );
    assert!(wants("[providers.a]\nbase_url = { env = \"URL\" }\n"));
    assert!(wants(
        "[providers.a]\nbase_url = \"http://127.0.0.1:1/v1\"\nlocal = false\n"
    ));
}

#[test]
fn an_address_on_this_machine_is_recognized() {
    for url in [
        "http://127.0.0.1:8080/v1",
        "http://LOCALHOST/v1",
        "http://[::1]:1/",
        "localhost:3000",
    ] {
        assert!(on_this_machine(url), "{url}");
    }
    for url in [
        "https://api.deepseek.com",
        "http://127.0.0.2:1/",
        "http://localhost.example/",
    ] {
        assert!(!on_this_machine(url), "{url}");
    }
}
