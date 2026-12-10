//! 取目录（照 litemiyu `lm-engine/src/models/refresh.rs`）：GET 一次，请求压缩；连接 5 秒、整个 30 秒、压缩前后各最多 32 MiB。
//!
//! 正文边收边解（`Content-Encoding: gzip` 的经 [`lm2_net::Gunzip`]，没写的照原样读，别的不认）边交给流式读法，一遍里抽出这一趟
//! 要的（`take.rs`），写进缓存（`store.rs`）。内存不跟着目录的大小涨：一次只拿着一家。解压出错的算这一趟没取到，不退回去再要
//! 一份不压缩的。
//!
//! - 两种取法（[`How`]，2026-12-01 帮手一百一十八）：**补**（本地没有要的东西）不带 `ETag`，要拿到正文；**刷新**（本地有、旧了）
//!   带上次的 `ETag`，回 304 只改 `meta` 的时刻。
//! - 200：抽完、写好，换一代（[`Fetched::Replaced`]）。304：[`Fetched::NotModified`]。别的、读不懂的、一家供应商都没有的、
//!   半截断开的、写不进的：失败（[`Unfetched`]），缓存不动。
//! - 地址在本机的不走代理，别的照环境变量的代理；`https` 的信 [`crate::setup::tls`] 的证书库。
//! - 同一处缓存一次只取一趟：同一个进程里的照 [`Turn`] 排，几个进程之间照 `<缓存>/models/catalog.lock` 上的 `flock` 排（等的时间
//!   算在整个的时限里）。轮到了先重读本地的：别人刚取到了、要的都有了的不再 GET。

use std::fs::File;
use std::io::{self, BufRead, Read};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Condvar, Mutex, PoisonError};
use std::time::{Duration, Instant};

use lm2_json::Reader;
use lm2_net::{Cancel, Client, Gunzip, Proxies, Request, Url};

use super::meta::{self, CONNECT, LIMIT, Meta, TIMEOUT};
use super::want::Want;
use super::{Info, take};

pub use super::fetch_types::{Fetched, Held, How, Unfetched};

/// 取到了什么：连同留着的正文（要了的）、只在内存里要的那几家的模型。
#[derive(Debug, Default)]
pub struct Got {
    pub fetched: Option<Fetched>,
    pub held: Option<Arc<Held>>,
    pub extra: Vec<(String, Vec<(String, Info)>)>,
}

/// 取一次 `url`，照 `want` 抽、写进缓存 `cache`（`<缓存>`）。`cancel` 从别的线程打断它。在调的线程上做完。
pub fn fetch(
    cache: &Path,
    url: &str,
    want: &Want,
    how: How,
    cancel: &Cancel,
) -> Result<Fetched, Unfetched> {
    fetch_with(cache, url, want, how, false, cancel)
        .map(|got| got.fetched.unwrap_or(Fetched::Replaced))
}

/// 同 [`fetch`]；`hold` 的把收到的正文（压缩着的原样）留着交回（配置界面开着时再从里面抽别的几家，第五节甲）。
pub fn fetch_with(
    cache: &Path,
    url: &str,
    want: &Want,
    how: How,
    hold: bool,
    cancel: &Cancel,
) -> Result<Got, Unfetched> {
    let started = Instant::now();
    let deadline = started + TIMEOUT;
    let dir = cache.join("models");
    let seen = mark(&dir);
    let _turn = Turn::take(&dir);
    crate::private::dirs(&dir).map_err(write)?;
    let _lock = lock(&dir, deadline, cancel)?;
    let now = mark(&dir);
    let someone = now.is_some() && now != seen;
    let skip = match how {
        How::Refresh => someone,
        How::Need => want.extra.is_empty() && !super::missing(cache, want),
    };
    if skip {
        return Ok(Got {
            fetched: Some(Fetched::Replaced),
            ..Got::default()
        });
    }
    let parsed = Url::parse(url).map_err(|e| Unfetched::Other(e.to_string()))?;
    let client = client(&parsed, url)?;
    let old = Meta::read(&dir);
    let etag = old
        .as_ref()
        .filter(|_| how == How::Refresh)
        .and_then(|meta| meta.etag.clone());
    let mut headers = vec![
        ("Accept", "application/json"),
        ("Accept-Encoding", "gzip"),
        ("User-Agent", crate::drivers::USER_AGENT),
    ];
    if let Some(etag) = &etag {
        headers.push(("If-None-Match", etag));
    }
    let request = Request {
        method: "GET",
        url: &parsed,
        headers: &headers,
        body: None,
    };
    let mut response = client.send_following(request, cancel, None).map_err(net)?;
    match response.status {
        304 => {
            let Some(mut meta) = old.filter(|_| etag.is_some()) else {
                return Err(Unfetched::NotCatalog(
                    "not modified without a cached copy".to_owned(),
                ));
            };
            meta.fetched = meta::now_text();
            meta.write(&dir).map_err(write)?;
            return Ok(Got {
                fetched: Some(Fetched::NotModified),
                ..Got::default()
            });
        }
        200..=299 => {}
        status => return Err(Unfetched::Status(status)),
    }
    let gzip = match response.header("content-encoding").map(str::trim) {
        None => false,
        Some(coding) if coding.eq_ignore_ascii_case("identity") || coding.is_empty() => false,
        Some(coding) if coding.eq_ignore_ascii_case("gzip") => true,
        Some(coding) => return Err(Unfetched::NotCatalog(format!("compressed body: {coding}"))),
    };
    let declared = response
        .header("content-length")
        .and_then(|n| n.trim().parse::<u64>().ok());
    if declared.is_some_and(|n| n > LIMIT) {
        return Err(Unfetched::TooLarge);
    }
    let etag = response.header("etag").map(str::to_owned);
    let mut tee = Tee {
        src: &mut response,
        total: 0,
        deadline,
        over: false,
        late: false,
        kept: hold.then(Vec::new),
    };
    let taken = read(&mut tee, gzip, want)?;
    let kept = tee.kept.take();
    super::store::write(
        &dir,
        &taken.rows,
        &taken
            .blocks
            .iter()
            .map(|b| super::store::Written {
                id: &b.id,
                npm: &b.npm,
                api: &b.api,
                models: &b.models,
            })
            .collect::<Vec<_>>(),
        &taken.answers,
        url,
        etag,
    )
    .map_err(write)?;
    Ok(Got {
        fetched: Some(Fetched::Replaced),
        held: kept.map(|bytes| Arc::new(Held { bytes, gzip })),
        extra: taken.extra,
    })
}

/// 正文（`src`，压缩着的照 `gzip` 解）交给读法过一遍。读错的照是谁出的错报。
fn read(tee: &mut Tee<'_>, gzip: bool, want: &Want) -> Result<take::Taken, Unfetched> {
    let (taken, over, bad) = run(tee, gzip, want);
    let taken = taken.map_err(|e| {
        if over || tee.over {
            return Unfetched::TooLarge;
        }
        if tee.late {
            return Unfetched::Timeout;
        }
        if let Some(why) = bad {
            return Unfetched::NotCatalog(why);
        }
        match e {
            lm2_json::Error::Io(e) => net(lm2_net::Error::from(e)),
            e => Unfetched::NotCatalog(format!("catalog not readable: {e}")),
        }
    })?;
    if taken.rows.is_empty() {
        return Err(Unfetched::NotCatalog("catalog has no providers".to_owned()));
    }
    Ok(taken)
}

/// 过一遍（压缩着的照 `gzip` 先解），交回结果、解出来的超没超、底下报的坏数据。只用一种读法的类型（`dyn BufRead`），
/// 程序里不为每种来源各生一份。
fn run(
    src: &mut dyn BufRead,
    gzip: bool,
    want: &Want,
) -> (Result<take::Taken, lm2_json::Error>, bool, Option<String>) {
    let mut unzipped;
    let inner: &mut dyn BufRead = if gzip {
        unzipped = Gunzip::new(src);
        &mut unzipped
    } else {
        src
    };
    let mut body = Limited::new(inner);
    let taken = take::pass(&mut Reader::new(&mut body), want);
    (taken, body.over, body.bad)
}

/// 留着的正文里再抽几家（配置界面选了一家没配的）：只在内存里，交回每一家的模型（`models_of` 的排法）。读不懂的是空的。
pub fn extract(held: &Held, providers: &[String]) -> Vec<(String, Vec<(String, Info)>)> {
    let want = Want {
        extra: providers.to_vec(),
        ..Want::default()
    };
    let mut src: &[u8] = &held.bytes;
    let (taken, ..) = run(&mut src, held.gzip, &want);
    taken.map(|t| t.extra).unwrap_or_default()
}

/// 解出来的（或者不压缩的正文）数着：超过 [`LIMIT`] 的算太大；底下报了坏数据的（解压出错）记下原话。
struct Limited<R> {
    src: R,
    total: u64,
    over: bool,
    bad: Option<String>,
}

impl<R> Limited<R> {
    fn new(src: R) -> Limited<R> {
        Limited {
            src,
            total: 0,
            over: false,
            bad: None,
        }
    }
}

impl<R: BufRead> Read for Limited<R> {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        let n = {
            let got = self.fill_buf()?;
            let n = got.len().min(buf.len());
            buf[..n].copy_from_slice(&got[..n]);
            n
        };
        self.consume(n);
        Ok(n)
    }
}

impl<R: BufRead> BufRead for Limited<R> {
    fn fill_buf(&mut self) -> io::Result<&[u8]> {
        if self.over {
            return Err(io::Error::other("too large"));
        }
        match self.src.fill_buf() {
            Ok(got) => Ok(got),
            Err(e) => {
                if e.kind() == io::ErrorKind::InvalidData {
                    self.bad = Some(e.to_string());
                }
                Err(e)
            }
        }
    }

    fn consume(&mut self, n: usize) {
        self.src.consume(n);
        self.total += n as u64;
        if self.total > LIMIT {
            self.over = true;
        }
    }
}

/// 回应的正文：数着收了多少（压缩着的）、看着整个的时限；要留的照原样记下。
struct Tee<'a> {
    src: &'a mut dyn BufRead,
    total: u64,
    deadline: Instant,
    over: bool,
    late: bool,
    kept: Option<Vec<u8>>,
}

impl Read for Tee<'_> {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        let n = {
            let got = self.fill_buf()?;
            let n = got.len().min(buf.len());
            buf[..n].copy_from_slice(&got[..n]);
            n
        };
        self.consume(n);
        Ok(n)
    }
}

impl BufRead for Tee<'_> {
    fn fill_buf(&mut self) -> io::Result<&[u8]> {
        if self.over {
            return Err(io::Error::other("too large"));
        }
        if Instant::now() > self.deadline {
            self.late = true;
            return Err(io::Error::new(io::ErrorKind::TimedOut, "timed out"));
        }
        self.src.fill_buf()
    }

    fn consume(&mut self, n: usize) {
        if n == 0 {
            return;
        }
        if let Some(kept) = &mut self.kept
            && let Ok(got) = self.src.fill_buf()
        {
            kept.extend_from_slice(&got[..n.min(got.len())]);
        }
        self.src.consume(n);
        self.total += n as u64;
        if self.total > LIMIT {
            self.over = true;
        }
    }
}

/// 一次 GET 没成是哪一种。
fn net(e: lm2_net::Error) -> Unfetched {
    use lm2_net::Error as E;
    match e {
        E::Connect(why) | E::Tls(why) => Unfetched::Connect(why),
        E::Timeout => Unfetched::Timeout,
        E::Cancelled => Unfetched::Cancelled,
        E::Io(e) if e.kind() == io::ErrorKind::UnexpectedEof => Unfetched::Cut,
        E::Io(e) => Unfetched::Other(e.to_string()),
        E::Url(why) | E::Request(why) | E::Protocol(why) => Unfetched::Other(why.to_owned()),
    }
}

fn write(e: io::Error) -> Unfetched {
    Unfetched::Write(e.to_string())
}

/// 取目录的客户端：地址在本机的不走代理；`http` 的不读证书库（用不着）。
fn client(parsed: &Url, url: &str) -> Result<Client, Unfetched> {
    let tls = if parsed.https {
        crate::setup::tls().map_err(Unfetched::Other)?
    } else {
        let provider = lm2_net::provider();
        let config = rustls::ClientConfig::builder_with_provider(provider)
            .with_safe_default_protocol_versions()
            .map_err(|e| Unfetched::Other(e.to_string()))?
            .with_root_certificates(rustls::RootCertStore::empty())
            .with_no_client_auth();
        Arc::new(config)
    };
    let proxies = if meta::on_this_machine(url) {
        Proxies::none()
    } else {
        Proxies::from_env()
    };
    Ok(Client::new(tls, proxies)
        .connect_timeout(CONNECT)
        .read_timeout(TIMEOUT))
}

/// 缓存里那一代（没有的没有）：等前一趟以前记一次，轮到了再看一次，变了的是别人在这中间取到了。
fn mark(dir: &Path) -> Option<(u64, String)> {
    Meta::read(dir).map(|meta| (meta.generation, meta.fetched))
}

/// 几个进程之间排队：拿 `<缓存>/models/catalog.lock` 的 `flock`，拿不到的隔一会儿再试，到整个的时限还拿不到的算超时。
fn lock(dir: &Path, deadline: Instant, cancel: &Cancel) -> Result<File, Unfetched> {
    let file = crate::private::options()
        .create(true)
        .truncate(false)
        .write(true)
        .open(dir.join(super::LOCK))
        .map_err(write)?;
    loop {
        match file.try_lock() {
            Ok(()) => return Ok(file),
            Err(std::fs::TryLockError::WouldBlock) => {}
            Err(std::fs::TryLockError::Error(e)) => return Err(write(e)),
        }
        if cancel.is_cancelled() {
            return Err(Unfetched::Cancelled);
        }
        if Instant::now() >= deadline {
            return Err(Unfetched::Timeout);
        }
        std::thread::sleep(Duration::from_millis(20));
    }
}

/// 正在取的几处缓存。
static BUSY: Mutex<Vec<PathBuf>> = Mutex::new(Vec::new());
static FREED: Condvar = Condvar::new();

/// 轮到这一处缓存取了：放下时让等着的接着来。
struct Turn(PathBuf);

impl Turn {
    fn take(dir: &Path) -> Turn {
        let mut busy = BUSY.lock().unwrap_or_else(PoisonError::into_inner);
        while busy.iter().any(|d| d == dir) {
            busy = FREED.wait(busy).unwrap_or_else(PoisonError::into_inner);
        }
        busy.push(dir.to_path_buf());
        Turn(dir.to_path_buf())
    }
}

impl Drop for Turn {
    fn drop(&mut self) {
        let mut busy = BUSY.lock().unwrap_or_else(PoisonError::into_inner);
        busy.retain(|d| *d != self.0);
        FREED.notify_all();
    }
}
