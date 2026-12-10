//! 取目录（连本机的假服务器）：请求压缩、gzip 和不压缩的都认、坏的 gzip 不是目录；补不带 `ETag`、刷新带；304 只改时刻；
//! 失败的缓存不动；同一处缓存同一时刻只取一趟（同一个进程里、几个进程之间）；盘上只有新的那几样。

use std::time::Duration;

use super::tests::{TRIMMED, scratch, seed, want};
use super::tests_server::{Body, Reply, Server, header, stored_gzip};
use super::*;
use lm2_net::Cancel;

/// 只有一家 `p`、一个模型 `model` 的目录。
fn catalog(model: &str) -> String {
    format!(r#"{{"p": {{"id": "p", "models": {{"{model}": {{"limit": {{"context": 1000}}}}}}}}}}"#)
}

fn query(model: &str) -> Query<'_> {
    Query {
        provider: "p",
        model,
        ..Query::default()
    }
}

/// 要 `p` 的 `model`。
fn wanting(model: &str) -> Want {
    want(&[query(model)], &[])
}

/// 正常取一遍以后缓存目录里该有的几样。
fn expected(providers: &[&str]) -> Vec<String> {
    let mut names: Vec<String> = [META, PROVIDERS, ANSWERS_FILE, LOCK]
        .iter()
        .map(|n| (*n).to_owned())
        .collect();
    names.extend(providers.iter().map(|p| local::block_file(p)));
    names
}

/// 缓存目录里除了这几样，没有别的（临时文件都收拾了）。
fn only(cache: &std::path::Path, names: &[String]) {
    let mut left: Vec<String> = std::fs::read_dir(cache.join("models"))
        .expect("读得了")
        .map(|e| {
            e.expect("读得了")
                .file_name()
                .to_string_lossy()
                .into_owned()
        })
        .collect();
    left.sort();
    let mut want = names.to_vec();
    want.sort();
    assert_eq!(left, want);
}

#[test]
fn a_fetch_writes_the_cache_and_can_be_looked_up() {
    let cache = scratch("fetch");
    let text = catalog("fresh");
    let server = Server::start(vec![
        Reply::ok(&text, "\"v1\""),
        Reply::status(304),
        Reply::status(503),
        Reply::ok("{}", "\"v2\""),
        Reply::ok("[1, 2]", "\"v3\""),
        Reply::bytes(Body::Bytes(vec![0xff, 0xfe, b'{'])),
    ]);
    let cancel = Cancel::new();
    let w = wanting("fresh");
    assert_eq!(
        fetch(&cache, &server.url, &w, How::Need, &cancel),
        Ok(Fetched::Replaced)
    );
    let dir = cache.join("models");
    let meta = Meta::read(&dir).expect("写了 meta");
    assert_eq!(
        (meta.source.as_str(), meta.etag.as_deref()),
        (server.url.as_str(), Some("\"v1\""))
    );
    assert_eq!(
        lookup(&cache, &query("fresh")).and_then(|i| i.window),
        Some(1000)
    );
    let first = &server.received()[0];
    assert_eq!(
        header(first, "accept-encoding").as_deref(),
        Some("gzip"),
        "请求压缩"
    );
    assert_eq!(header(first, "if-none-match"), None, "补的不带 ETag");
    // 刷新：带上次的 ETag 去问，304 只改 meta 的时刻，代不变。
    let older = Meta {
        fetched: "2026-09-01T00:00:00.000Z".to_owned(),
        ..meta.clone()
    };
    older.write(&dir).expect("写得进");
    assert_eq!(
        fetch(&cache, &server.url, &w, How::Refresh, &cancel),
        Ok(Fetched::NotModified)
    );
    assert_eq!(
        header(&server.received()[1], "if-none-match").as_deref(),
        Some("\"v1\"")
    );
    let after = Meta::read(&dir).expect("有");
    assert!(
        after.fetched.as_str() > older.fetched.as_str(),
        "{}",
        after.fetched
    );
    assert_eq!(
        (after.etag.as_deref(), after.generation),
        (Some("\"v1\""), meta.generation)
    );
    // 503、一家供应商都没有的、不是一张表的、不是 UTF-8 的：失败，缓存不动。
    assert_eq!(
        fetch(&cache, &server.url, &w, How::Refresh, &cancel),
        Err(Unfetched::Status(503))
    );
    for _ in 0..3 {
        let got = fetch(&cache, &server.url, &w, How::Refresh, &cancel);
        assert!(matches!(got, Err(Unfetched::NotCatalog(_))), "{got:?}");
    }
    assert_eq!(generation(&cache), Some(meta.generation));
    assert_eq!(
        lookup(&cache, &query("fresh")).and_then(|i| i.window),
        Some(1000)
    );
    only(&cache, &expected(&["p"]));
}

/// 半截断开的、太大的：失败，缓存不动（原来有的照旧，原来没有的照旧没有），临时文件收拾掉。
#[test]
fn a_cut_or_oversized_body_leaves_the_cache_alone() {
    let cache = seed("cut", &catalog("kept"), &wanting("kept"));
    let before = generation(&cache);
    let cut = catalog("cut");
    let server = Server::start(vec![
        Reply::bytes(Body::Cut {
            declared: cut.len() as u64,
            sent: cut.as_bytes()[..cut.len() / 2].to_vec(),
        }),
        Reply::bytes(Body::Cut {
            declared: LIMIT + 1,
            sent: Vec::new(),
        }),
        Reply::bytes(Body::Spaces(LIMIT + 1)),
    ]);
    let cancel = Cancel::new();
    let w = wanting("cut");
    assert_eq!(
        fetch(&cache, &server.url, &w, How::Need, &cancel),
        Err(Unfetched::Cut)
    );
    assert_eq!(
        fetch(&cache, &server.url, &w, How::Need, &cancel),
        Err(Unfetched::TooLarge),
        "报的长度就超了"
    );
    assert_eq!(
        fetch(&cache, &server.url, &w, How::Need, &cancel),
        Err(Unfetched::TooLarge),
        "读到关、读着读着超了"
    );
    assert_eq!(generation(&cache), before);
    let mut names = expected(&["p"]);
    names.retain(|n| n != LOCK);
    names.push(LOCK.to_owned());
    only(&cache, &names);
    assert_eq!(
        lookup(&cache, &query("kept")).and_then(|i| i.window),
        Some(1000)
    );

    let empty = scratch("cut-empty");
    let server = Server::start(vec![Reply::bytes(Body::Cut {
        declared: 100,
        sent: b"{\"p\":".to_vec(),
    })]);
    assert_eq!(
        fetch(&empty, &server.url, &w, How::Need, &cancel),
        Err(Unfetched::Cut)
    );
    only(&empty, &[LOCK.to_owned()]);
}

/// 压缩过的正文读得进（和不压缩的抽出来的一样）；坏的 gzip、不认得的压缩写法不是目录，缓存不动，不另要一份不压缩的；304 了
/// 缓存里却没有的也不是。
#[test]
fn a_gzip_body_is_read_and_a_broken_one_is_not_a_catalog() {
    let real = include_bytes!("../../../lm2-net/src/gzip/testdata/catalog-l6.gz").to_vec();
    // 校验和不对（正文解得开、读得懂，到尾上才认出来）、中间坏了一个字节（解出来的是乱的）。
    let mut broken = real.clone();
    let at = broken.len() - 6;
    broken[at] ^= 0x55;
    let mut garbled = real.clone();
    let at = garbled.len() / 2;
    garbled[at] ^= 0x55;
    let mut br = Reply::ok(&catalog("x"), "");
    br.headers.push(("Content-Encoding", "br".to_owned()));
    let server = Server::start(vec![
        Reply::gzip(real, "W/\"g1\""),
        Reply::gzip(stored_gzip(catalog("stored").as_bytes()), ""),
        Reply::gzip(broken, ""),
        Reply::gzip(garbled, ""),
        br,
        Reply::status(304),
    ]);
    let cancel = Cancel::new();
    let q = Query {
        provider: "newapi",
        model: "deepseek-v4.1-flash",
        base_url: Some("https://relay.example.invalid/v1"),
        ..Query::default()
    };
    let w = want(&[q], &["deepseek"]);
    let cache = scratch("gzip");
    assert_eq!(
        fetch(&cache, &server.url, &w, How::Need, &cancel),
        Ok(Fetched::Replaced)
    );
    let plain = seed("gzip-plain", TRIMMED, &w);
    assert_eq!(lookup(&cache, &q), lookup(&plain, &q));
    assert!(lookup(&cache, &q).is_some());
    assert_eq!(models_of(&cache, "deepseek"), models_of(&plain, "deepseek"));
    assert_eq!(
        Meta::read(&cache.join("models"))
            .and_then(|m| m.etag)
            .as_deref(),
        Some("W/\"g1\"")
    );
    let stored = scratch("gzip-stored");
    assert_eq!(
        fetch(&stored, &server.url, &wanting("stored"), How::Need, &cancel),
        Ok(Fetched::Replaced)
    );
    assert_eq!(
        lookup(&stored, &query("stored")).and_then(|i| i.window),
        Some(1000)
    );
    let before = generation(&cache);
    let mut more = w.clone();
    more.add(Asked::of(&query("other")));
    let got = fetch(&cache, &server.url, &more, How::Need, &cancel);
    assert!(
        matches!(got, Err(Unfetched::NotCatalog(ref why)) if why.contains("gzip")),
        "{got:?}"
    );
    let got = fetch(&cache, &server.url, &more, How::Need, &cancel);
    assert!(matches!(got, Err(Unfetched::NotCatalog(_))), "{got:?}");
    let got = fetch(&cache, &server.url, &more, How::Need, &cancel);
    assert!(
        matches!(got, Err(Unfetched::NotCatalog(ref why)) if why.contains("br")),
        "{got:?}"
    );
    assert_eq!(server.received().len(), 5, "坏的 gzip 不再要一份不压缩的");
    assert_eq!(generation(&cache), before, "缓存不动");
    let lonely = scratch("lonely");
    let got = fetch(&lonely, &server.url, &w, How::Refresh, &cancel);
    assert!(matches!(got, Err(Unfetched::NotCatalog(_))), "{got:?}");
}

/// 连不上的（没网、端口没人听）：很快认输，是连不上那一种；取消了的不连。
#[test]
fn an_unreachable_catalog_fails_quickly_and_a_cancelled_one_does_not_try() {
    let cache = scratch("refused");
    let port = std::net::TcpListener::bind("127.0.0.1:0")
        .and_then(|listener| listener.local_addr())
        .expect("占得到端口")
        .port();
    let started = std::time::Instant::now();
    let url = format!("http://127.0.0.1:{port}/api.json");
    let w = wanting("m");
    match fetch(&cache, &url, &w, How::Need, &Cancel::new()) {
        Err(Unfetched::Connect(why)) => assert!(!why.is_empty()),
        other => panic!("连不上：{other:?}"),
    }
    assert!(started.elapsed() < CONNECT + Duration::from_secs(1));
    let cancel = Cancel::new();
    cancel.cancel();
    assert_eq!(
        fetch(&cache, &url, &w, How::Need, &cancel),
        Err(Unfetched::Cancelled)
    );
    assert!(matches!(
        fetch(&cache, "not a url", &w, How::Need, &Cancel::new()),
        Err(Unfetched::Other(_))
    ));
    only(&cache, &[LOCK.to_owned()]);
}

/// 名字里有怪字符的：编号、模型名带控制字符的跳过，显示名里的控制字符去掉；盘上没有原文。
#[test]
fn odd_names_from_the_network_are_cleaned_when_read() {
    let cache = scratch("odd-names");
    let text = r#"{"p": {"name": "P\u001b[2J 家", "models": {"模型/a \"b\"": {"name": "名\u0007字"}, "x\ny": {}}}, "q\u001b": {"models": {}}}"#;
    let server = Server::start(vec![Reply::ok(text, "\"v1\"")]);
    let w = want(&[query("模型/a \"b\"")], &[]);
    assert_eq!(
        fetch(&cache, &server.url, &w, How::Need, &Cancel::new()),
        Ok(Fetched::Replaced)
    );
    assert_eq!(provider_models(&cache, &query("")), ["模型/a \"b\""]);
    let model = lookup(&cache, &query("模型/a \"b\"")).expect("有");
    assert_eq!(model.name.as_deref(), Some("名字"));
    let q = Query {
        provider: "q\u{1b}",
        ..query("")
    };
    assert!(
        provider_models(&cache, &q).is_empty(),
        "带控制字符的编号跳过"
    );
    only(&cache, &expected(&["p"]));
}

/// 取到新的目录：换一代，照新的；没回 ETag 的刷新不带 If-None-Match。
#[test]
fn a_new_catalog_replaces_the_old_one() {
    let w = wanting("m");
    let cache = seed("forget", &catalog("m"), &w);
    let before = generation(&cache);
    assert_eq!(
        lookup(&cache, &query("m")).and_then(|i| i.window),
        Some(1000)
    );
    let fresh = r#"{"p": {"models": {"m": {"limit": {"context": 2000}}}}}"#;
    let server = Server::start(vec![Reply::ok(fresh, ""), Reply::ok(fresh, "")]);
    assert_eq!(
        fetch(&cache, &server.url, &w, How::Refresh, &Cancel::new()),
        Ok(Fetched::Replaced)
    );
    assert_ne!(generation(&cache), before);
    assert_eq!(
        lookup(&cache, &query("m")).and_then(|i| i.window),
        Some(2000)
    );
    assert_eq!(Meta::read(&cache.join("models")).and_then(|m| m.etag), None);
    assert_eq!(
        fetch(&cache, &server.url, &w, How::Refresh, &Cancel::new()),
        Ok(Fetched::Replaced)
    );
    assert_eq!(header(&server.received()[1], "if-none-match"), None);
}

/// 同一个进程里同一处缓存一次只取一趟：后来的等前一趟取完，前一趟取到了、要的都有了的不再 GET。
#[test]
fn two_fetches_of_one_cache_go_out_once() {
    let cache = scratch("once");
    let mut slow = Reply::ok(&catalog("m"), "\"v1\"");
    slow.delay = Duration::from_millis(400);
    let server = Server::start(vec![slow, Reply::status(500)]);
    let (url, other) = (server.url.clone(), cache.clone());
    let first = std::thread::Builder::new()
        .stack_size(256 * 1024)
        .spawn(move || fetch(&other, &url, &wanting("m"), How::Need, &Cancel::new()))
        .expect("起得了线程");
    std::thread::sleep(Duration::from_millis(100));
    assert_eq!(
        fetch(
            &cache,
            &server.url,
            &wanting("m"),
            How::Need,
            &Cancel::new()
        ),
        Ok(Fetched::Replaced)
    );
    assert_eq!(first.join().expect("没有 panic"), Ok(Fetched::Replaced));
    assert_eq!(server.received().len(), 1, "只 GET 了一次");
}

/// 几个进程之间（协调人 2026-12-01 要求 A）：别的进程拿着 `catalog.lock` 在取，这边等它放开；它取到了、要的都有了，这边不 GET，
/// 两边读到的是同一代。别的进程用另一个打开的文件演（`flock` 跟着打开的文件走，同一个进程里两个句柄也互相挡）。
#[test]
fn another_process_fetching_is_waited_for_and_not_repeated() {
    let cache = scratch("process");
    let dir = cache.join("models");
    let server = Server::start(vec![Reply::status(500)]);
    let held = crate::private::options()
        .create(true)
        .truncate(false)
        .write(true)
        .open(dir.join(LOCK))
        .expect("打得开");
    held.lock().expect("拿得到");
    let (other, text) = (cache.clone(), catalog("m"));
    let writer = std::thread::Builder::new()
        .stack_size(256 * 1024)
        .spawn(move || {
            std::thread::sleep(Duration::from_millis(300));
            take_in(&other, "u", &mut text.as_bytes(), &wanting("m")).expect("写得进");
            let theirs = generation(&other);
            drop(held);
            theirs
        })
        .expect("起得了线程");
    let started = std::time::Instant::now();
    assert_eq!(
        fetch(
            &cache,
            &server.url,
            &wanting("m"),
            How::Need,
            &Cancel::new()
        ),
        Ok(Fetched::Replaced)
    );
    assert!(
        started.elapsed() >= Duration::from_millis(250),
        "等了别的进程"
    );
    let theirs = writer.join().expect("没有 panic");
    assert_eq!(generation(&cache), theirs, "读到的是同一代");
    assert!(server.received().is_empty(), "没有 GET");
}

/// 旧版本留下的原文、名字索引、它们的 meta、查过的小文件：头一次取的时候删掉。
#[test]
fn files_left_by_the_old_version_are_removed() {
    let cache = scratch("upgrade");
    let dir = cache.join("models");
    for name in [
        "models-dev.json",
        "models-dev.index",
        "models-dev.meta.json",
        "lm2-p-m.json",
    ] {
        std::fs::write(dir.join(name), "old").expect("写得进");
    }
    std::fs::create_dir_all(dir.join("providers")).expect("建得了");
    let server = Server::start(vec![Reply::ok(&catalog("m"), "")]);
    assert_eq!(
        fetch(
            &cache,
            &server.url,
            &wanting("m"),
            How::Need,
            &Cancel::new()
        ),
        Ok(Fetched::Replaced)
    );
    let mut names = expected(&["p"]);
    names.push("providers".to_owned());
    only(&cache, &names);
}
