//! 目录旁边的 `meta`、什么时候取、配置怎么读（照 litemiyu `lm-engine/src/models/catalog.rs`、`refresh.rs`，
//! `lm-kernel/src/models/settings.rs` 的 `[models.catalog]`、`provider.rs` 的 `wants_catalog`）。
//!
//! - `meta`（`catalog-meta.json`）：`{"v":1,"gen":<代>,"source":<网址>,"fetched":<时刻>,"etag":…}`，时刻是 RFC 3339 的 UTC
//!   （`2026-10-01T03:25:54.000Z`）。没有、读不了、版本不对的当没有目录。别的几样文件头一行都记着代，和这里的对不上的当没有
//!   （2026-12-01 帮手一百一十八）。
//! - 什么时候取（[`next_try`]）：缓存里没有目录的马上取；旧过 `every` 的取；失败了的，缓存里有目录的一小时后、没有的五分钟后
//!   再试。
//! - 都是缓存，写的时候不刷盘（项目主人 2026-12-01：只为断电保护的刷盘没有意义）。

use std::fs::File;
use std::io::{self, BufReader, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use lm2_json::{Reader, Token, Writer};

use super::META;
use crate::toml::{Doc, Value};

/// 失败了多久以后再试：缓存里有目录的。
pub const RETRY: Duration = Duration::from_secs(60 * 60);

/// 失败了多久以后再试：缓存里还没有目录的（没有目录时窗口、价格都不知道，早点再试）。
pub const RETRY_EMPTY: Duration = Duration::from_secs(5 * 60);

/// 连上最多等多久：没网、连不上的早点认输。
pub const CONNECT: Duration = Duration::from_secs(5);

/// 整个最多多久。
pub const TIMEOUT: Duration = Duration::from_secs(30);

/// 最多多少字节：比真目录大出几倍的当是坏的。
pub const LIMIT: u64 = 32 * 1024 * 1024;

/// 缓存旧过这么久才再取（`[models.catalog] every` 出厂的值）。
pub const EVERY: Duration = Duration::from_secs(24 * 60 * 60);

/// 出厂的地址。
const URL: &str = "https://models.dev/api.json";

/// 一份目录旁边的 `meta`。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Meta {
    /// 这一代：每次拿到新的正文、抽完写好时换（304 不换）。
    pub generation: u64,
    /// 从哪取的。
    pub source: String,
    /// 什么时候取的：RFC 3339 的 UTC 时刻。
    pub fetched: String,
    /// 上次回的 `ETag`。
    pub etag: Option<String>,
}

impl Meta {
    /// 读 `dir`（`<缓存>/models`）里的 `meta`；没有的、坏的是空的。
    pub fn read(dir: &Path) -> Option<Meta> {
        let mut src = BufReader::with_capacity(1024, File::open(dir.join(META)).ok()?);
        let mut r = Reader::new(&mut src);
        let (mut source, mut fetched, mut etag) = (None, None, None);
        let (mut version, mut generation) = (None, None);
        r.object(&mut |k, r| {
            match k {
                "v" => version = Some(r.u64()?),
                "gen" => generation = Some(r.u64()?),
                "source" => source = Some(r.string()?),
                "fetched" => fetched = Some(r.string()?),
                "etag" if r.peek()? != Some(Token::Null) => etag = Some(r.string()?),
                _ => r.skip()?,
            }
            Ok(())
        })
        .ok()?;
        r.finish().ok()?;
        if version != Some(u64::from(super::format::VERSION)) {
            return None;
        }
        Some(Meta {
            generation: generation?,
            source: source?,
            fetched: fetched?,
            etag,
        })
    }

    /// 写进 `dir`：先写到旁边再改名。
    pub fn write(&self, dir: &Path) -> io::Result<()> {
        let mut out = Vec::new();
        let mut w = Writer::new(&mut out);
        w.begin_object()?;
        w.key("v")?;
        w.u64(u64::from(super::format::VERSION))?;
        w.key("gen")?;
        w.u64(self.generation)?;
        w.key("source")?;
        w.string(&self.source)?;
        w.key("fetched")?;
        w.string(&self.fetched)?;
        if let Some(etag) = &self.etag {
            w.key("etag")?;
            w.string(etag)?;
        }
        w.end_object()?;
        write_atomic(dir, META, &out)
    }
}

/// `dir` 里写 `name` 用的临时文件：`.<名字>.<进程号>-<计数>.tmp`。
pub(super) fn temp(dir: &Path, name: &str) -> PathBuf {
    static NEXT: AtomicU64 = AtomicU64::new(0);
    let n = NEXT.fetch_add(1, Ordering::Relaxed);
    dir.join(format!(".{name}.{}-{n}.tmp", std::process::id()))
}

/// 把 `dir/name` 写成 `bytes`：先写临时文件再改名（别的进程读不到写了一半的）。不刷盘：断电留下的空的、半截的由读的一方认出来。
pub(super) fn write_atomic(dir: &Path, name: &str, bytes: &[u8]) -> io::Result<()> {
    let tmp = temp(dir, name);
    let wrote = (|| {
        let mut f = crate::private::create(&tmp)?;
        f.write_all(bytes)?;
        drop(f);
        std::fs::rename(&tmp, dir.join(name))
    })();
    if wrote.is_err() {
        let _ = std::fs::remove_file(&tmp);
    }
    wrote
}

/// 此刻，`meta` 里的写法。
pub(super) fn now_text() -> String {
    time_text(SystemTime::now())
}

/// `at` 写成 `2026-10-01T03:25:54.000Z`。
pub(super) fn time_text(at: SystemTime) -> String {
    let ms = at
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| i64::try_from(d.as_millis()).unwrap_or(i64::MAX));
    let secs = ms.div_euclid(1000);
    let (y, m, d) = crate::clock::date(secs.div_euclid(86_400));
    let day = secs.rem_euclid(86_400);
    format!(
        "{y:04}-{m:02}-{d:02}T{:02}:{:02}:{:02}.{:03}Z",
        day / 3600,
        day % 3600 / 60,
        day % 60,
        ms.rem_euclid(1000)
    )
}

/// `meta` 里的时刻：`YYYY-MM-DDTHH:MM:SS`，可以带小数，`Z` 结尾。读不懂的没有。
pub(super) fn parse_time(text: &str) -> Option<SystemTime> {
    let b = text.as_bytes();
    let rest = text.strip_suffix('Z').or_else(|| text.strip_suffix('z'))?;
    if b.len() < 20 || [b[4], b[7], b[10], b[13], b[16]] != *b"--T::" {
        return None;
    }
    let num = |from: usize, to: usize| -> Option<u32> {
        let part = rest.get(from..to)?;
        part.bytes()
            .all(|c| c.is_ascii_digit())
            .then(|| part.parse().ok())?
    };
    let (y, mo, d) = (num(0, 4)?, num(5, 7)?, num(8, 10)?);
    let (h, mi, s) = (num(11, 13)?, num(14, 16)?, num(17, 19)?);
    if !(1..=12).contains(&mo) || !(1..=31).contains(&d) || h > 23 || mi > 59 || s > 60 {
        return None;
    }
    let mut nanos = 0u32;
    if let Some(fraction) = rest.get(19..).filter(|f| !f.is_empty()) {
        let digits = fraction.strip_prefix('.')?;
        if digits.is_empty() || !digits.bytes().all(|c| c.is_ascii_digit()) {
            return None;
        }
        for (i, c) in digits.bytes().take(9).enumerate() {
            nanos += u32::from(c - b'0') * 10u32.pow(8 - i as u32);
        }
    }
    let days = crate::clock::days(i64::from(y), mo, d);
    let secs = days * 86_400 + i64::from(h * 3600 + mi * 60 + s);
    let secs = u64::try_from(secs).ok()?;
    Some(UNIX_EPOCH + Duration::new(secs, nanos))
}

/// 缓存 `cache` 里的目录上次取的时刻：没有目录（没有 `meta`、读不懂的）的没有；时刻读不懂的当最旧（`UNIX_EPOCH`）。
pub fn fetched_at(cache: &Path) -> Option<SystemTime> {
    let meta = Meta::read(&cache.join("models"))?;
    Some(parse_time(&meta.fetched).unwrap_or(UNIX_EPOCH))
}

/// 还要等多久再取：`fetched` 是缓存上次取的时刻（缓存里没有目录的没有：马上取），`failed` 是上次失败的时刻（缓存里有目录的
/// 一小时后，没有的五分钟后）。
pub fn next_try(
    now: SystemTime,
    fetched: Option<SystemTime>,
    every: Duration,
    failed: Option<SystemTime>,
) -> Duration {
    let due = match (failed, fetched) {
        (Some(failed), Some(_)) => failed + RETRY,
        (Some(failed), None) => failed + RETRY_EMPTY,
        (None, fetched) => fetched.map_or(now, |fetched| fetched + every),
    };
    due.duration_since(now).unwrap_or(Duration::ZERO)
}

/// 缓存 `cache` 里的目录这一刻该不该取（[`next_try`] 是 0）。开没开 `update`、有没有地址由调的一方先看（[`settings`]）。
pub fn due(cache: &Path, every: Duration, now: SystemTime, failed: Option<SystemTime>) -> bool {
    next_try(now, fetched_at(cache), every, failed) == Duration::ZERO
}

/// `[models.catalog]`：取不取（`update`，出厂开着；环境变量 `LITEMIYU_CATALOG_UPDATE` 写 `true`、`false` 的压过，不分大小写）、
/// 从哪取（`url`，出厂 `https://models.dev/api.json`；可以写 `{ env = "…" }`，照这一刻的环境取，没设、设成空的交回空的：
/// 空的不取）、隔多久（`every`：`24h`、`90m`、`3600s` 这样的写法，一小时到三十天，出厂 24 小时）。写错的照出厂的。
pub fn settings(doc: &Doc) -> (bool, String, Duration) {
    settings_with(doc, &|name| std::env::var(name).ok())
}

/// [`settings`]，环境变量照 `env` 取（测试用）。
pub(super) fn settings_with(
    doc: &Doc,
    env: &dyn Fn(&str) -> Option<String>,
) -> (bool, String, Duration) {
    fn path(last: &str) -> [&str; 3] {
        ["models", "catalog", last]
    }
    let mut update = !matches!(doc.get(&path("update")), Some(Value::Bool(false)));
    match env("LITEMIYU_CATALOG_UPDATE").map(|v| v.trim().to_ascii_lowercase()) {
        Some(v) if v == "true" => update = true,
        Some(v) if v == "false" => update = false,
        _ => {}
    }
    let url = match doc.get(&path("url")) {
        Some(Value::Str(url)) if is_url(url) => url.clone(),
        Some(Value::Str(_)) => URL.to_owned(),
        _ => match doc.str(&["models", "catalog", "url", "env"]) {
            Some(name) => env(name).map(|v| v.trim().to_owned()).unwrap_or_default(),
            None => URL.to_owned(),
        },
    };
    let every = doc
        .str(&path("every"))
        .and_then(duration)
        .filter(|d| (3600..=2_592_000).contains(&d.as_secs()))
        .unwrap_or(EVERY);
    (update, url, every)
}

/// 网址的写法：`http://`、`https://` 开头（不分大小写），主机名不是空的，整串没有空白和控制字符。
fn is_url(text: &str) -> bool {
    let lower = text.to_ascii_lowercase();
    let Some(rest) = lower
        .strip_prefix("https://")
        .or_else(|| lower.strip_prefix("http://"))
    else {
        return false;
    };
    let host = rest.split(['/', '?', '#']).next().unwrap_or_default();
    !host.is_empty() && !text.chars().any(|c| c.is_whitespace() || c.is_control())
}

/// 时长的写法：正整数，后面可以跟单位 `s`、`m`、`h`，不写是秒。0、负数、小数、别的单位、乘出来溢出的读不成。
pub(super) fn duration(text: &str) -> Option<Duration> {
    let (number, scale) = match text.as_bytes().last()? {
        b's' => (&text[..text.len() - 1], 1),
        b'm' => (&text[..text.len() - 1], 60),
        b'h' => (&text[..text.len() - 1], 3600),
        _ => (text, 1),
    };
    if number.is_empty() || !number.bytes().all(|byte| byte.is_ascii_digit()) {
        return None;
    }
    let seconds = number.parse::<u64>().ok()?.checked_mul(scale)?;
    (seconds > 0).then(|| Duration::from_secs(seconds))
}

/// 配好的几家里有没有目录帮得上的：models.dev 的目录只记网上的服务，每一家都是本机的服务（写了 `local = true`，或者写死的
/// 地址在本机）、又没手写 `catalog` 的，目录认不出、帮不上。一家都没配的也用不着。地址是环境变量的引用、没写地址、写了
/// `local = false` 的算网上的。
pub fn wants_catalog(doc: &Doc) -> bool {
    let mut seen: Vec<&str> = Vec::new();
    for (path, _) in &doc.entries {
        let [first, id, ..] = path.as_slice() else {
            continue;
        };
        let id = id.as_str();
        if first != "providers" || seen.contains(&id) {
            continue;
        }
        seen.push(id);
        let at = |last: &str| doc.get(&["providers", id, last]);
        if matches!(at("catalog"), Some(Value::Str(_))) {
            return true;
        }
        let local = match at("local") {
            Some(Value::Bool(local)) => *local,
            _ => match at("base_url") {
                Some(Value::Str(url)) => on_this_machine(url),
                _ => false,
            },
        };
        if !local {
            return true;
        }
    }
    false
}

/// 地址在本机：主机名是 `127.0.0.1`、`localhost`、`::1`（写成 `[::1]`），不分大小写。
pub fn on_this_machine(base_url: &str) -> bool {
    let rest = base_url
        .split_once("://")
        .map_or(base_url, |(_, rest)| rest);
    let authority = rest.split(['/', '?', '#']).next().unwrap_or_default();
    let host = match authority.strip_prefix('[') {
        Some(inside) => inside.split(']').next().unwrap_or_default(),
        None => authority.split(':').next().unwrap_or_default(),
    };
    ["127.0.0.1", "localhost", "::1"]
        .iter()
        .any(|local| host.eq_ignore_ascii_case(local))
}
