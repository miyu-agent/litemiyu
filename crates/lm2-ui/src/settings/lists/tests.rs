//! 打开「供应商和模型」时在后台拉模型列表（配置 五，照 Miyu：开配置页时 `model.list` 列整份的，每家最多一分钟一次）：界面不等、
//! 状态行先说「正在获取…」，列到了存下、页里多出来；一分钟里再进不再拉，另一个进程（新的一份「拉过」）看存下的列表也不拉；拉不到的
//! 照实说一句；用不了的一家（没地址）不拉、不说话。全连本机现起的假服务器，不连外网。

use std::io::{Read, Write};
use std::net::TcpListener;
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::{Duration, Instant};

use lm2_core::setup::Paths;

use crate::settings::{Outcome, Settings, Tone};

/// 每个连接都照 `reply` 回的假服务器：交回地址和收到了几个连接。
fn serve(reply: &'static [u8]) -> (String, Arc<AtomicUsize>) {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let base = format!("http://{}/v1", listener.local_addr().unwrap());
    let count = Arc::new(AtomicUsize::new(0));
    let counted = Arc::clone(&count);
    std::thread::Builder::new()
        .spawn(move || {
            for stream in listener.incoming() {
                let Ok(mut stream) = stream else {
                    return;
                };
                counted.fetch_add(1, Ordering::SeqCst);
                let mut head = Vec::new();
                let mut byte = [0u8; 1];
                while !head.ends_with(b"\r\n\r\n") && matches!(stream.read(&mut byte), Ok(1)) {
                    head.push(byte[0]);
                }
                if stream.write_all(reply).is_err() {}
            }
        })
        .expect("起得了线程");
    (base, count)
}

/// 临时的数据目录，用完删掉。
struct Scratch(std::path::PathBuf);

impl Scratch {
    fn new(name: &str, config: &str) -> Scratch {
        let dir = crate::settings::test_root().join(format!(
            "litemiyu-settings-lists-{}-{name}",
            std::process::id()
        ));
        std::fs::create_dir_all(Paths::under(&dir).config).unwrap();
        std::fs::write(Paths::under(&dir).config_file(), config).unwrap();
        Scratch(dir)
    }

    fn paths(&self) -> Paths {
        Paths::under(&self.0)
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        if std::fs::remove_dir_all(&self.0).is_err() {}
    }
}

/// 照真的数据那样打开（`auto_lists` 开着），进「供应商和模型」。
fn open(paths: &Paths) -> Settings {
    let mut settings = Settings::at(paths.clone(), "zh", Outcome::Back).unwrap();
    settings.auto_lists = true;
    settings.show_models();
    settings
}

/// 等后台拉完，最多十秒。
fn wait_lists(settings: &mut Settings) {
    let deadline = Instant::now() + Duration::from_secs(10);
    while settings.fetching_lists() {
        assert!(Instant::now() < deadline, "十秒没拉完");
        settings.poll_lists();
        std::thread::sleep(Duration::from_millis(5));
    }
}

const LISTED: &[u8] = b"HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: 46\r\n\r\n{\"data\":[{\"id\":\"listed-1\"},{\"id\":\"listed-2\"}]}";

#[test]
fn opening_the_models_page_fetches_in_the_background_once_a_minute() {
    let (base, count) = serve(LISTED);
    let config = format!(
        "[providers.relay]\nname = \"中转\"\ndriver = \"openai-chat\"\nbase_url = \"{base}\"\n\n\
         [providers.nourl]\ndriver = \"openai-chat\"\n"
    );
    let scratch = Scratch::new("once", &config);
    let paths = scratch.paths();
    let mut settings = open(&paths);
    // 界面不等：进页当场回来，状态行说在拉；没地址的那一家用不了，不拉、不提。
    assert!(settings.fetching_lists());
    let (said, tone) = settings.status.clone().unwrap();
    assert_eq!(said, "正在获取 中转 的模型列表…");
    assert_eq!(tone, Tone::Busy);
    wait_lists(&mut settings);
    assert_eq!(
        settings.status.clone().unwrap(),
        ("中转 连接成功，已获取 2 个模型".to_string(), Tone::Good)
    );
    assert_eq!(
        settings.lists.get("relay").map(Vec::as_slice),
        Some(&["listed-1".to_string(), "listed-2".to_string()][..])
    );
    assert!(!settings.lists.contains_key("nourl"));
    assert_eq!(
        crate::compat::providers::lists::stored(&paths)
            .get("relay")
            .map(Vec::len),
        Some(2),
        "存下了，下次起来还在"
    );
    assert_eq!(count.load(Ordering::SeqCst), 1);

    // 一分钟里再进：不拉。
    settings.show_models();
    assert!(!settings.fetching_lists(), "这一回一分钟里拉过了");
    // 另一个进程（新的一份「拉过」）：存下的列表是一分钟以内的，也不拉。
    let mut other = open(&paths);
    assert!(!other.fetching_lists(), "刚存过的不再拉");
    other.poll_lists();
    assert_eq!(count.load(Ordering::SeqCst), 1, "一共只打了一次");
}

#[test]
fn a_failed_fetch_says_so_and_does_not_block() {
    let (base, count) = serve(b"HTTP/1.1 401 Unauthorized\r\nContent-Length: 0\r\n\r\n");
    let config = format!(
        "[providers.relay]\nname = \"中转\"\ndriver = \"openai-chat\"\nbase_url = \"{base}\"\n"
    );
    let scratch = Scratch::new("fails", &config);
    let mut settings = open(&scratch.paths());
    wait_lists(&mut settings);
    let (said, tone) = settings.status.clone().unwrap();
    assert_eq!(
        said,
        "未能获取 中转 的模型列表：密钥无效或没有权限（HTTP 401）"
    );
    assert_eq!(tone, Tone::Bad);
    assert!(
        settings.popup.is_none() && settings.models.is_some(),
        "不挡：还在这一页"
    );
    // 拉不成也算拉过：一分钟里再进不再打。
    settings.show_models();
    assert!(!settings.fetching_lists());
    assert_eq!(count.load(Ordering::SeqCst), 1);
}

#[test]
fn settings_opened_for_tests_do_not_fetch() {
    let (base, count) = serve(LISTED);
    let config = format!("[providers.relay]\ndriver = \"openai-chat\"\nbase_url = \"{base}\"\n");
    let scratch = Scratch::new("off", &config);
    let mut settings = Settings::at(scratch.paths(), "zh", Outcome::Back).unwrap();
    settings.show_models();
    assert!(!settings.fetching_lists());
    assert_eq!(count.load(Ordering::SeqCst), 0);
}

/// 缓存里存下的一家的模型列表读坏了（`fetched` 的秒带了多字节字）：读存下的列表（`lists::stored`，配置界面、引擎线程列模型时
/// 都调）照「不算」跳过这一家，别的照读（2026-11-28 帮手八十八：原来读时刻时切在字的中间 panic，整个程序结束）。
#[test]
fn a_stored_model_list_with_a_garbled_fetch_time_is_skipped() {
    let root = crate::settings::test_root().join(format!("garbled-fetched-{}", std::process::id()));
    drop(std::fs::remove_dir_all(&root));
    let paths = Paths::under(&root);
    let dir = paths.model_cache().join("providers");
    std::fs::create_dir_all(&dir).expect("建得了");
    std::fs::write(
        dir.join("relay.json"),
        r#"{"fetched":"2026-11-12T08:00:00.1中Z","models":[{"id":"模型一🙂"}]}"#,
    )
    .expect("写得进");
    std::fs::write(
        dir.join("good.json"),
        r#"{"fetched":"2026-11-12T08:00:00Z","models":[{"id":"模型二🌸"}]}"#,
    )
    .expect("写得进");
    let stored = crate::compat::providers::lists::stored(&paths);
    drop(std::fs::remove_dir_all(&root));
    assert!(!stored.contains_key("relay"));
    assert_eq!(
        stored.get("good").map(Vec::as_slice),
        Some(&["模型二🌸".to_owned()][..])
    );
}

/// 不出声的一批（2026-11-30：重走开头时一起来拉的；开头一起来自动从 Miyu 导入的那一批 MV-2 随导入去掉了）：照样拉、存下、
/// 页里多出来，状态行「正在获取…」「连接成功，已获取 N 个模型」都不说；没拉成的也不说。
#[test]
fn a_quiet_refresh_lists_and_stores_without_saying_anything() {
    let (base, _count) = serve(LISTED);
    let config = format!(
        "[providers.relay]\nname = \"中转站🙂\"\ndriver = \"openai-chat\"\nbase_url = \"{base}\"\n\n\
         [providers.broken]\nname = \"坏的\"\ndriver = \"openai-chat\"\nbase_url = \"http://127.0.0.1:9/v1\"\n"
    );
    let scratch = Scratch::new("quiet", &config);
    let paths = scratch.paths();
    let mut settings = Settings::at(paths.clone(), "zh", Outcome::Back).unwrap();
    settings.auto_lists = true;
    settings.refresh_lists_quietly();
    assert!(settings.fetching_lists());
    assert!(settings.status.is_none(), "{:?}", settings.status);
    wait_lists(&mut settings);
    assert!(settings.status.is_none(), "{:?}", settings.status);
    assert_eq!(
        settings.lists.get("relay").map(Vec::as_slice),
        Some(&["listed-1".to_string(), "listed-2".to_string()][..])
    );
    assert!(crate::compat::providers::lists::stored(&paths).contains_key("relay"));
}
