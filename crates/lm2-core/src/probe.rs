//! 试一家供应商通不通（阶段 2 块五，配置界面的「测试连接」；照 litemiyu `lm-engine/src/providers/probe.rs`、`probe/ask.rs` 的
//! 行为）：照推好的一家（[`Target`]：接口、地址、key、拿哪个模型试）GET 一次它的模型列表（不花额度），要的时候再发一句最小的话。
//!
//! - 人点名了一个模型的（[`Target::chosen`]）：列完模型**一定**拿它发一句（会花一点额度），照这一句报这个模型能不能用、用了
//!   多久（[`Outcome::Works`]）；列出几个另报。
//! - 没点名的：列得出来就是「连得上、列出 N 个」（[`Outcome::Listed`]）；列不出、又不是认证错的（404 这类），拿配置里写的或者
//!   目录里的一个模型发一句（[`Outcome::Spoke`]）。认证错、连不上、地址或 key 写不进请求的不再发：发了也是同一个错。
//! - 发的那一句是 `resources/core/models/probe.txt`：只有一条你说的话，没有系统提示、工具，输出最多 16 个 token，收到正文的
//!   第一段字就停。
//! - 整个（列模型连发那一句）一个时限；叫停的（`stop` 说停了）交回 `None`。
//! - 只连 `Target` 里的地址；本机的地址不走代理。key 只进请求头，不进任何一句给人看的话。

use std::io::{self, BufRead, BufReader, Read};
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use lm2_net::{Cancel, Client, Proxies, Request, Url};

use crate::drivers::{self, Driver, Frame, Item, Items, Media};
use crate::models::on_this_machine;
use crate::openai::Piece;

/// 发的那一句。
const PROBE: &str = include_str!(concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/../../resources/core/models/probe.txt"
));

/// 那一句最多输出几个 token。
const MAX_OUTPUT: u64 = 16;

/// 模型列表最多读多少字节。
const LIMIT: u64 = 16 * 1024 * 1024;

/// 试的结果。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Outcome {
    /// 通了：列出几个模型。
    Listed(usize),
    /// 列不出模型，拿这个模型发了一句，回话了。
    Spoke(String),
    /// 点名的模型发了一句、回话了：用了多少毫秒；列模型那一步列出几个（列不出的没有）。
    Works {
        model: String,
        ms: u64,
        listed: Option<usize>,
    },
    /// 发那一句没成：模型、供应商回的原话。
    Request { model: String, why: String },
    /// 认证错：状态码（401、403）。
    Auth(u16),
    /// 404：这个地址后面没有模型列表。
    NotFound,
    /// 别的不是 2xx 的状态码。
    Status(u16),
    /// 等到时限也没完：秒数。
    Timeout(u64),
    /// 连不上：原话（不带地址）。
    Connect(String),
    /// 回的不是模型列表。
    Garbled,
    /// 回到一半断了。
    Cut,
    /// 地址写得不对。
    BadUrl,
    /// key 写不进请求头（有控制字符）。
    BadKey,
    /// 推不出这一家、这个模型：原话。
    Config(String),
    /// 别的：原话。
    Other(String),
}

/// 推好的一家：照它发。
#[derive(Clone)]
pub struct Target {
    pub driver: Driver,
    /// 解好的地址。
    pub base_url: String,
    /// key；没配的不带认证头。
    pub key: Option<String>,
    /// 拿哪个模型发一句：挑不出的没有；挑的那个用不了的是原话。
    pub trial: Option<Result<String, String>>,
    /// `trial` 是人点名的：列得出也要拿它发一句。
    pub chosen: bool,
    /// 另配的头（档案的 [`crate::models::profile_headers`] 并上配置里手写的，[`crate::models::headers::with_written`]）：发那一句时
    /// 照 [`crate::models::headers::PROBE_SEED`] 换好带上（同旧程序 `probe/ask.rs`；列模型不带）。用到 `{model}` 这几格的不发
    /// （施工 PH-3：试连接不算一次模型请求，同 Miyu 的 `provider.test`）。
    pub headers: Vec<(String, crate::models::headers::Template)>,
    /// 配置里手写的头（施工 PH-1，[`crate::models::headers::resolved`]）：列模型也带，没用到 `{model}` 这几格的才发（档案的头列模型
    /// 照旧不带）。
    pub written: Vec<(String, crate::models::headers::Template)>,
}

/// `Debug` 不印 key。
impl std::fmt::Debug for Target {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Target")
            .field("driver", &self.driver)
            .field("base_url", &self.base_url)
            .field("key", &self.key.as_ref().map(|_| "…"))
            .field("trial", &self.trial)
            .field("chosen", &self.chosen)
            .finish()
    }
}

/// 试一次：列模型，要的时候发一句。交回结果、列出来的模型名（没列出来的是空的）。叫停了的交回 `None`。
/// `stop` 每隔一小会儿问一次，说停了就停（从别的线程叫停：照一个 [`Cancel`] 的是 `&|| cancel.is_cancelled()`）。
pub fn run(target: &Target, wait: Duration, stop: Stop<'_>) -> Option<(Outcome, Vec<String>)> {
    guarded(wait, stop, &|cancel| probe(target, wait, cancel))
        .map(|got| got.unwrap_or_else(|secs| (Outcome::Timeout(secs), Vec::new())))
}

/// 只列模型（不发那一句、不花额度）：同 [`run`] 的时限、叫停。
pub fn list(
    target: &Target,
    wait: Duration,
    stop: Stop<'_>,
) -> Option<Result<Vec<String>, Outcome>> {
    guarded(wait, stop, &|cancel| {
        if !has_host(&target.base_url) {
            return Err(Outcome::BadUrl);
        }
        let client = client(&target.base_url, wait)?;
        fetch(&client, target, cancel)
    })
    .map(|got| got.unwrap_or_else(|secs| Err(Outcome::Timeout(secs))))
}

/// 叫停的问法：说停了就停。
pub type Stop<'a> = &'a (dyn Fn() -> bool + Sync);

/// 在时限 `wait` 里跑 `work`（交给它一个自己的 [`Cancel`]）：另起一条小线程盯着时限和 `stop`，到了就取消。叫停的交回 `None`，
/// 到了时限的交回 `Some(Err(秒数))`。
fn guarded<T: Send>(
    wait: Duration,
    stop: Stop<'_>,
    work: &(dyn Fn(&Cancel) -> T + Sync),
) -> Option<Result<T, u64>> {
    let cancel = Cancel::new();
    let done = AtomicBool::new(false);
    let timed_out = AtomicBool::new(false);
    let deadline = Instant::now() + wait;
    let got = std::thread::scope(|scope| {
        let watch = std::thread::Builder::new()
            .name("probe-watch".to_owned())
            .stack_size(64 * 1024)
            .spawn_scoped(scope, || {
                while !done.load(Ordering::SeqCst) {
                    if stop() {
                        cancel.cancel();
                        return;
                    }
                    let now = Instant::now();
                    if now >= deadline {
                        timed_out.store(true, Ordering::SeqCst);
                        cancel.cancel();
                        return;
                    }
                    std::thread::sleep((deadline - now).min(Duration::from_millis(10)));
                }
            });
        let got = work(&cancel);
        done.store(true, Ordering::SeqCst);
        // 起不了盯着的线程的，照样试，只是到时限才停、叫停不灵。
        if let Ok(watch) = watch {
            let _ = watch.join();
        }
        got
    });
    if stop() {
        return None;
    }
    match timed_out.load(Ordering::SeqCst) {
        true => Some(Err(wait.as_secs().max(1))),
        false => Some(Ok(got)),
    }
}

/// 列一次，列不出、又连得上的拿模型发一句（见模块的说明）。
fn probe(target: &Target, wait: Duration, cancel: &Cancel) -> (Outcome, Vec<String>) {
    if !has_host(&target.base_url) {
        return (Outcome::BadUrl, Vec::new());
    }
    let client = match client(&target.base_url, wait) {
        Ok(client) => client,
        Err(outcome) => return (outcome, Vec::new()),
    };
    let (listed, names) = match fetch(&client, target, cancel) {
        Ok(names) => (Outcome::Listed(names.len()), names),
        Err(outcome) => (outcome, Vec::new()),
    };
    let unlisted = matches!(
        listed,
        Outcome::NotFound
            | Outcome::Status(_)
            | Outcome::Garbled
            | Outcome::Cut
            | Outcome::Other(_)
    );
    let reachable = unlisted || matches!(listed, Outcome::Listed(_));
    match &target.trial {
        Some(Ok(model)) if target.chosen && reachable => {
            let count = match listed {
                Outcome::Listed(n) => Some(n),
                _ => None,
            };
            match ask(&client, target, model, cancel) {
                Ok(ms) => (
                    Outcome::Works {
                        model: model.clone(),
                        ms,
                        listed: count,
                    },
                    names,
                ),
                Err(outcome) => (outcome, names),
            }
        }
        Some(Err(why)) if target.chosen && reachable => (Outcome::Config(why.clone()), names),
        Some(Ok(model)) if unlisted => match ask(&client, target, model, cancel) {
            Ok(_) => (Outcome::Spoke(model.clone()), Vec::new()),
            Err(outcome) => (outcome, Vec::new()),
        },
        Some(Err(why)) if unlisted => (Outcome::Config(why.clone()), Vec::new()),
        _ => (listed, names),
    }
}

/// 地址有 `http(s)://` 和主机。
fn has_host(base_url: &str) -> bool {
    base_url
        .strip_prefix("https://")
        .or_else(|| base_url.strip_prefix("http://"))
        .is_some_and(|rest| !rest.is_empty() && !rest.starts_with('/'))
}

/// 照地址挑客户端：在本机的不走代理。
fn client(base_url: &str, wait: Duration) -> Result<Client, Outcome> {
    let proxies = match on_this_machine(base_url) {
        true => Proxies::none(),
        false => Proxies::from_env(),
    };
    let tls = crate::setup::tls().map_err(Outcome::Other)?;
    // 连接、读的时限比整个的长一点：到了整个的时限由盯着的线程取消，说成超时。
    let slack = wait + Duration::from_secs(1);
    Ok(Client::new(tls, proxies)
        .connect_timeout(slack)
        .read_timeout(slack))
}

/// `<地址><路径>`。
fn url(target: &Target, path: &str) -> Result<Url, Outcome> {
    Ok(Url::parse(&target.base_url)
        .map_err(|_| Outcome::BadUrl)?
        .join(path))
}

/// 发不出去、读不到头的错照哪一种说。
fn failed(e: lm2_net::Error) -> Outcome {
    match e {
        lm2_net::Error::Url(_) => Outcome::BadUrl,
        lm2_net::Error::Request(_) => Outcome::BadKey,
        // 原话去掉前面的地址（`127.0.0.1:9：Connection refused (os error 111)`）。
        lm2_net::Error::Connect(why) => Outcome::Connect(match why.rsplit_once('：') {
            Some((_, inner)) => inner.to_owned(),
            None => why,
        }),
        lm2_net::Error::Timeout => Outcome::Other("timed out".to_owned()),
        e => Outcome::Other(e.to_string()),
    }
}

/// GET 一次模型列表：列出来的是模型名，别的是认出来的那一种错。
fn fetch(client: &Client, target: &Target, cancel: &Cancel) -> Result<Vec<String>, Outcome> {
    let url = url(target, target.driver.models_path())?;
    let mut owned: Vec<(String, String)> = target
        .driver
        .auth(target.key.as_deref())
        .into_iter()
        .map(|(k, v)| (k.to_owned(), v))
        .collect();
    owned.push((
        "User-Agent".to_owned(),
        crate::drivers::USER_AGENT.to_owned(),
    ));
    let seed = crate::models::headers::PROBE_SEED;
    crate::models::headers::apply(&mut owned, &target.written, seed, None);
    let headers: Vec<(&str, &str)> = owned
        .iter()
        .map(|(k, v)| (k.as_str(), v.as_str()))
        .collect();
    let request = Request {
        method: "GET",
        url: &url,
        headers: &headers,
        body: None,
    };
    let mut response = client
        .send_following(request, cancel, None)
        .map_err(failed)?;
    match response.status {
        401 | 403 => return Err(Outcome::Auth(response.status)),
        404 => return Err(Outcome::NotFound),
        200..=299 => {}
        status => return Err(Outcome::Status(status)),
    }
    let mut body = BufReader::with_capacity(8 * 1024, (&mut response).take(LIMIT));
    let names = models(&mut body);
    // 读完的把剩下的读干净，连接才还得回去；读不完的照旧关掉。
    drop(body);
    let _ = io::copy(&mut (&mut response).take(64 * 1024), &mut io::sink());
    names
}

/// 读 `{"data":[{"id":…},…]}`：读到一半断了的是 [`Outcome::Cut`]，读不懂的、不是列表的是 [`Outcome::Garbled`]。
fn models(body: &mut dyn BufRead) -> Result<Vec<String>, Outcome> {
    let mut names = Vec::new();
    let mut listed = false;
    let mut r = lm2_json::Reader::new(body);
    let read = r.object(&mut |k, r| {
        if k != "data" {
            return r.skip();
        }
        listed = true;
        r.array(&mut |r| {
            r.object(&mut |k, r| match k {
                "id" => {
                    names.push(r.string()?);
                    Ok(())
                }
                _ => r.skip(),
            })
        })
    });
    match read.and_then(|()| r.finish()) {
        Ok(()) if listed => Ok(names),
        Ok(()) => Err(Outcome::Garbled),
        Err(lm2_json::Error::Io(e)) if e.kind() != io::ErrorKind::InvalidData => Err(Outcome::Cut),
        Err(_) => Err(Outcome::Garbled),
    }
}

/// 发那一句：通了交回从发出到收完（收到正文的第一段字就停）的毫秒数；没通的照分类说（认证错的是 [`Outcome::Auth`]，别的带
/// 模型名和原话，有状态码的前面写上）。
fn ask(client: &Client, target: &Target, model: &str, cancel: &Cancel) -> Result<u64, Outcome> {
    let failure = |why: String| Outcome::Request {
        model: model.to_owned(),
        why,
    };
    let url = url(target, target.driver.path())?;
    let body = body(target.driver, model).map_err(|e| failure(e.to_string()))?;
    let mut owned: Vec<(String, String)> = vec![
        ("Content-Type".to_owned(), "application/json".to_owned()),
        ("Accept".to_owned(), "text/event-stream".to_owned()),
        (
            "User-Agent".to_owned(),
            crate::drivers::USER_AGENT.to_owned(),
        ),
    ];
    owned.extend(
        target
            .driver
            .auth(target.key.as_deref())
            .into_iter()
            .map(|(k, v)| (k.to_owned(), v)),
    );
    // 另配的：同名的盖掉前面的。
    let seed = crate::models::headers::PROBE_SEED;
    crate::models::headers::apply(&mut owned, &target.headers, seed, None);
    let headers: Vec<(&str, &str)> = owned
        .iter()
        .map(|(k, v)| (k.as_str(), v.as_str()))
        .collect();
    let mut payload = body.as_slice();
    let request = Request {
        method: "POST",
        url: &url,
        headers: &headers,
        body: Some(&mut payload),
    };
    let started = Instant::now();
    let mut response = client
        .send_following(request, cancel, None)
        .map_err(|e| failure(e.to_string()))?;
    if response.status / 100 != 2 {
        let mut text = String::new();
        let _ = (&mut response).take(4096).read_to_string(&mut text);
        let status = response.status;
        if matches!(status, 401 | 403) {
            return Err(Outcome::Auth(status));
        }
        let message = crate::turn::error_message(&text);
        return Err(failure(match message.contains(&status.to_string()) {
            true => message,
            false => format!("HTTP {status}: {message}"),
        }));
    }
    let decode = match target.driver {
        Driver::Chat => crate::openai::stream,
        Driver::Anthropic => drivers::anthropic::stream,
        Driver::Responses => drivers::responses::stream,
    };
    let spoke = AtomicBool::new(false);
    let mut body = BufReader::with_capacity(8 * 1024, &mut response);
    let read = decode(&mut body, &mut |piece| {
        if let Piece::Text(text) = piece
            && !text.is_empty()
            && !spoke.swap(true, Ordering::SeqCst)
        {
            // 收到第一段字就够了：关掉连接，读的一方报取消。
            cancel.cancel();
        }
    });
    let ms = u64::try_from(started.elapsed().as_millis()).unwrap_or(u64::MAX);
    match read {
        Ok(_) => Ok(ms),
        Err(_) if spoke.load(Ordering::SeqCst) => Ok(ms),
        Err(cut) => Err(failure(cut.1)),
    }
}

/// 那一句的请求体：只有一条你说的话，输出上限 16。
fn body(driver: Driver, model: &str) -> io::Result<Vec<u8>> {
    let mut text = Vec::new();
    lm2_json::Writer::new(&mut text).string(PROBE.trim_end())?;
    let mut out = Vec::new();
    if driver == Driver::Chat {
        let mut w = lm2_json::Writer::new(&mut out);
        w.begin_object()?;
        w.key("model")?;
        w.string(model)?;
        w.key("messages")?;
        w.begin_array()?;
        w.begin_object()?;
        w.key("role")?;
        w.string("user")?;
        w.key("content")?;
        w.raw(&String::from_utf8_lossy(&text))?;
        w.end_object()?;
        w.end_array()?;
        w.key("stream")?;
        w.bool(true)?;
        w.key("max_tokens")?;
        w.u64(MAX_OUTPUT)?;
        w.end_object()?;
        return Ok(out);
    }
    struct One(Vec<u8>);
    impl Items for One {
        fn each(&mut self, each: &mut dyn FnMut(Item<'_>) -> io::Result<()>) -> io::Result<()> {
            each(Item {
                line: None,
                before: Some(&self.0),
                after: None,
            })
        }
    }
    let frame = Frame {
        model,
        max_output: Some(MAX_OUTPUT),
        ..Frame::default()
    };
    let media = Media {
        sees: false,
        blobs: std::path::Path::new(""),
        counting: false,
        replay: crate::models::Replay::Echo,
    };
    drivers::write(driver, &frame, &media, &mut One(text), &mut out)?;
    Ok(out)
}

#[cfg(test)]
mod tests;
