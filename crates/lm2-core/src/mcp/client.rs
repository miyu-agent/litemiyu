//! 客户端（照旧程序 `mcp/client.rs`、`client/era.rs`）：认时代、握手，之后列工具、调工具。
//!
//! 认时代照 MCP 2026-07-28 版的办法：先发 `server/discover`，答得上（或者说版本不对的 `-32022`）的是新时代，每个请求在 `_meta`
//! 里带版本、自己是谁、本事；答了别的错、限定时间里没答的是旧时代，退回 `initialize` 握手。规范留给自己用的错误码（`-32099` 到
//! `-32020`）算新时代的错：照它报，不退回。上一次认出来的是旧时代的直接握手，握不成再探。
//!
//! 和旧程序不一样的：不开 `subscriptions/listen`（新时代的服务推「工具变了」的那条长连接）；旧时代的、经回应推来的「工具变了」
//! 照旧数，下一次回合开始时再列一次。调工具不带进度令牌（新主干的工具没有进度那一条路）。

use std::time::Duration;

use super::failed::{Failed, Stop};
use super::http::Http;
use super::json::J;
use super::limits::Taken;
use super::sse::Sse;
use super::stdio::Pipe;

/// 新时代我们说的版本，挑的时候从新往旧排。
pub const MODERN: &[&str] = &["2026-07-28"];

/// 旧时代我们认得的版本，握手时报第一个。
pub const LEGACY: &[&str] = &["2025-11-25", "2025-06-18", "2025-03-26", "2024-11-05"];

/// 版本不对（新时代的 `UnsupportedProtocolVersionError`）。
const UNSUPPORTED_VERSION: i64 = -32022;

/// MCP 规范留给自己用的错误码：落在这里的是新时代的服务。
const MODERN_ERRORS: std::ops::RangeInclusive<i64> = -32099..=-32020;

/// 翻页最多翻几页。
const MOST_PAGES: usize = 1000;

/// 只带 `requestState` 的 `input_required` 最多照着重发几回。
const MOST_RETRIES: usize = 8;

/// 规范许回 `input_required` 的几个方法。
const MAY_ASK_INPUT: [&str; 3] = ["tools/call", "prompts/get", "resources/read"];

/// 说哪个时代、哪一版。缓存照它写。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Era {
    Modern(String),
    Legacy(String),
}

/// 各等多久：探 `server/discover`（旧时代的服务可能不答）、握手和列工具每一次。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Waits {
    pub probe: Duration,
    pub answer: Duration,
}

impl Default for Waits {
    #[optimize(size)]
    fn default() -> Waits {
        Waits {
            probe: Duration::from_secs(5),
            answer: Duration::from_secs(30),
        }
    }
}

/// 连着的那一头。
pub(crate) enum Wire {
    Pipe(Pipe),
    Http(Box<Http>),
    Sse(Box<Sse>),
}

impl Wire {
    #[optimize(size)]
    fn ask(
        &self,
        method: &str,
        params: J,
        wait: Option<Duration>,
        stop: Stop<'_>,
        cancel: bool,
    ) -> Result<J, Failed> {
        match self {
            Wire::Pipe(pipe) => pipe.ask(method, params, wait, stop, cancel),
            Wire::Http(http) => http.ask(method, params, wait, stop, cancel),
            Wire::Sse(sse) => sse.ask(method, params, wait, stop, cancel),
        }
    }

    #[optimize(size)]
    fn tell(&self, method: &str, params: J) {
        match self {
            Wire::Pipe(pipe) => pipe.tell(method, params),
            Wire::Http(http) => http.tell(method, params),
            Wire::Sse(sse) => sse.tell(method, params),
        }
    }

    #[optimize(size)]
    pub(crate) fn is_open(&self) -> bool {
        match self {
            Wire::Pipe(pipe) => pipe.is_open(),
            Wire::Http(http) => http.is_open(),
            Wire::Sse(sse) => sse.is_open(),
        }
    }

    #[optimize(size)]
    pub(crate) fn changes(&self) -> u64 {
        match self {
            Wire::Pipe(pipe) => pipe.changes(),
            Wire::Http(http) => http.changes(),
            Wire::Sse(sse) => sse.changes(),
        }
    }

    /// 停：进程的关标准输入、等 `grace`、整组杀掉；旧式网址的关掉事件流；新式网址的没有要收的。
    #[optimize(size)]
    pub(crate) fn finish(&self, grace: Duration) {
        match self {
            Wire::Pipe(pipe) => pipe.finish(grace),
            Wire::Sse(sse) => sse.finish(),
            Wire::Http(_) => {}
        }
    }
}

/// 一个说得上话的 MCP 服务。
pub(crate) struct Client {
    pub(crate) wire: Wire,
    era: Era,
    hello: (String, String),
    waits: Waits,
    instructions: Option<String>,
    /// 下一个进度令牌的编号（照旧程序：每个连接从 `p1` 起往上数）。
    tokens: std::sync::atomic::AtomicU64,
}

impl Client {
    /// 经 `wire` 认时代、握手。`known` 是上一次认出来的：旧时代的直接握手，握不成再探；新时代的、没有的先探。
    #[optimize(size)]
    pub(crate) fn connect(
        wire: Wire,
        hello: (String, String),
        known: Option<&Era>,
        waits: Waits,
        stop: Stop<'_>,
    ) -> Result<Client, Failed> {
        let mut client = Client {
            wire,
            era: Era::Legacy(String::new()),
            hello,
            waits,
            instructions: None,
            tokens: std::sync::atomic::AtomicU64::new(1),
        };
        // 旧式 HTTP+SSE 的服务只有旧时代（2024-11-05），直接握手。
        if matches!(client.wire, Wire::Sse(_)) {
            client.shake(stop)?;
            return Ok(client);
        }
        let legacy_first = matches!(known, Some(Era::Legacy(_)));
        if !legacy_first || client.shake(stop).is_err() {
            client.discover(stop)?;
        }
        Ok(client)
    }

    #[optimize(size)]
    pub(crate) fn era(&self) -> &Era {
        &self.era
    }

    #[optimize(size)]
    pub(crate) fn instructions(&self) -> Option<&str> {
        self.instructions.as_deref()
    }

    /// 列全工具（`tools/list`，照 `nextCursor` 翻页）：每一项的原文，照服务给的先后；过了 [`super::limits`] 的上限的不收
    /// （[`Taken::cut`]）。
    #[optimize(size)]
    pub(crate) fn tools(&self, stop: Stop<'_>) -> Result<Taken, Failed> {
        let mut tools = Taken::default();
        let mut cursor: Option<String> = None;
        for _ in 0..MOST_PAGES {
            let mut params = J::obj();
            if let Some(cursor) = cursor.take() {
                params.set("cursor", J::Str(cursor));
            }
            let mut result = self.ask("tools/list", params, Some(self.waits.answer), stop)?;
            let Some(J::Arr(page)) = result.take("tools") else {
                return Err(Failed::Malformed("tools/list without tools".to_owned()));
            };
            let more = tools.page(page);
            match result.text("nextCursor") {
                // 收满了的（`more` 是假的，已经记了没收的）不再翻。
                Some(next) if !next.is_empty() && more => cursor = Some(next.to_owned()),
                _ => return Ok(tools),
            }
        }
        Err(Failed::Malformed(format!(
            "tools/list went past {MOST_PAGES} pages"
        )))
    }

    /// 调工具 `name`，参数 `arguments`（一个对象）：最多等 `wait`，`stop` 了不等（发取消）。交回结果的原样。
    #[optimize(size)]
    pub(crate) fn call(
        &self,
        name: &str,
        arguments: J,
        wait: Duration,
        stop: Stop<'_>,
    ) -> Result<J, Failed> {
        // 带一个进度令牌（同旧程序 `call_reporting`，规范的「Progress」）：服务照它推 `notifications/progress`。旧程序把推来的进度
        // 交给界面那一步，界面只认 `miyu-progress: ` 打头的行，MCP 的进度从来没画出来；这里收到的照样不画（`stdio.rs`、`http.rs`
        // 认得、丢掉）。时限照旧从起服务算起，进度不续时限。
        let token = self
            .tokens
            .fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let params = J::obj()
            .with("name", J::str_of(name))
            .with("arguments", arguments)
            .with(
                "_meta",
                J::obj().with("progressToken", J::str_of(&format!("p{token}"))),
            );
        self.ask("tools/call", params, Some(wait), stop)
    }

    /// 照认出来的时代发一个请求：新时代的参数里带 `_meta`、结果要是完整的；只带 `requestState` 的 `input_required` 原样重发。
    #[optimize(size)]
    fn ask(
        &self,
        method: &str,
        mut params: J,
        wait: Option<Duration>,
        stop: Stop<'_>,
    ) -> Result<J, Failed> {
        if let Era::Modern(version) = &self.era {
            // 版本、自己是谁、本事在前，调的一方写了的（进度令牌）接在后面（同旧程序并成一份；键不重）。
            let mut meta = self.meta(version);
            if let Some(J::Obj(theirs)) = params.take("_meta") {
                for (k, v) in theirs {
                    if meta.get(&k).is_none() {
                        meta.set(&k, v);
                    }
                }
            }
            params.set("_meta", meta);
        }
        for _ in 0..=MOST_RETRIES {
            let result = self.wire.ask(method, params.clone(), wait, stop, true)?;
            match result.text("resultType") {
                None | Some("complete") => return Ok(result),
                Some("input_required") if MAY_ASK_INPUT.contains(&method) => {
                    let wants_input = matches!(result.get("inputRequests"), Some(J::Obj(asked)) if !asked.is_empty());
                    match result.text("requestState") {
                        Some(state) if !wants_input => params.set("requestState", J::str_of(state)),
                        _ => return Err(Failed::InputRequired),
                    }
                }
                Some(other) => {
                    return Err(Failed::Malformed(format!(
                        "{method} answered with resultType {other}"
                    )));
                }
            }
        }
        Err(Failed::Malformed(format!(
            "{method} kept asking to be sent again"
        )))
    }

    /// 新时代每个请求带的 `_meta`。
    #[optimize(size)]
    fn meta(&self, version: &str) -> J {
        J::obj()
            .with(
                "io.modelcontextprotocol/protocolVersion",
                J::str_of(version),
            )
            .with(
                "io.modelcontextprotocol/clientInfo",
                J::obj()
                    .with("name", J::str_of(&self.hello.0))
                    .with("version", J::str_of(&self.hello.1)),
            )
            .with("io.modelcontextprotocol/clientCapabilities", J::obj())
    }

    /// 探：`server/discover`。新时代的照它列的挑版本；版本不对的照错里列的挑；别的错、没答的退回握手。
    #[optimize(size)]
    fn discover(&mut self, stop: Stop<'_>) -> Result<(), Failed> {
        let mut version = MODERN[0].to_owned();
        for _ in 0..2 {
            let params = J::obj().with("_meta", self.meta(&version));
            let probed = self.wire.ask(
                "server/discover",
                params,
                Some(self.waits.probe),
                stop,
                false,
            );
            let offered = match probed {
                Ok(result) => {
                    self.instructions = result.text("instructions").map(str::to_owned);
                    versions(result.get("supportedVersions"))
                }
                Err(Failed::Rpc { code, data, .. }) if code == UNSUPPORTED_VERSION => {
                    versions(data.as_ref().and_then(|data| data.get("supported")))
                }
                Err(Failed::Rpc { code, .. }) if !MODERN_ERRORS.contains(&code) => {
                    return self.shake(stop);
                }
                // 网址的服务被拒了（规范：探时代的那一次回 400 而回应体不是新式的错的，退回 `initialize`）。
                Err(Failed::TimedOut | Failed::Malformed(_) | Failed::Refused(_)) => {
                    return self.shake(stop);
                }
                Err(other) => return Err(other),
            };
            let Some(common) = MODERN
                .iter()
                .find(|ours| offered.iter().any(|theirs| theirs == *ours))
            else {
                return Err(Failed::NoCommonVersion(offered));
            };
            if *common == version {
                self.era = Era::Modern(version);
                return Ok(());
            }
            version = (*common).to_owned();
        }
        Err(Failed::Malformed(
            "server/discover kept changing its versions".to_owned(),
        ))
    }

    /// 旧时代的握手：报我们认得的最新一版，服务答的那一版我们认得就照它说，再发 `notifications/initialized`。
    #[optimize(size)]
    fn shake(&mut self, stop: Stop<'_>) -> Result<(), Failed> {
        let params = J::obj()
            .with("protocolVersion", J::str_of(LEGACY[0]))
            .with("capabilities", J::obj())
            .with(
                "clientInfo",
                J::obj()
                    .with("name", J::str_of(&self.hello.0))
                    .with("version", J::str_of(&self.hello.1)),
            );
        let result = self
            .wire
            .ask("initialize", params, Some(self.waits.answer), stop, false)?;
        let Some(version) = result.text("protocolVersion") else {
            return Err(Failed::Malformed(
                "initialize without protocolVersion".to_owned(),
            ));
        };
        if !LEGACY.contains(&version) {
            return Err(Failed::NoCommonVersion(vec![version.to_owned()]));
        }
        self.instructions = result.text("instructions").map(str::to_owned);
        self.wire.tell("notifications/initialized", J::obj());
        self.era = Era::Legacy(version.to_owned());
        Ok(())
    }
}

/// 一串版本：不是数组的当空的，不是字的不算。
#[optimize(size)]
fn versions(value: Option<&J>) -> Vec<String> {
    value
        .and_then(J::as_array)
        .into_iter()
        .flatten()
        .filter_map(J::as_str)
        .map(str::to_owned)
        .collect()
}
