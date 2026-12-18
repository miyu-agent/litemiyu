//! 一个服务：用到才起，闲够了停（照旧程序 `mcp/server.rs`）。
//!
//! - 起：模型第一次调到它的工具（[`Server::client`]），或者开会话时它没有缓存、在后台先起一次列工具（[`super::Servers::warm`]）。
//!   起进程或者连网址、认时代（照缓存记着的直接说）、列工具；列完的换掉这个服务这时的那一份、写缓存，下一个回合开始时照它
//!   换工具面。几个调用同时来的只起一次。
//! - 跑着：服务说工具变了的，当场在后台再列一次（[`Server::relist_soon`]，看门的线程被叫醒时），下一个回合开始时换上工具面；
//!   没列成的回合开始时再列（[`Server::stale`]）。
//! - 停：闲够了（没有在跑的调用、最后一次调用完了以后 [`super::IDLE`]），或者它自己退出了、连接断了，由看门的那条线程
//!   （[`super::keeper`]）收掉；这个服务没人要了（会话结束）的当场整组杀掉。停了的下一次调用再起。
//!
//! 和旧程序一样，退出了不重启，下一次调用再起（起不来的那一次调用说暂时不可用）。MCP 的工具没有沙盒可套。

use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Condvar, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};

use super::cache::{self, Remembered};
use super::client::{Client, Era, Waits, Wire};
use super::config::{EnvValue, McpServer, Reach};
use super::failed::{Failed, Stop};
use super::http::Http;
use super::json::J;
use super::sse::Sse;
use super::stdio::{Launch, Pipe};
use crate::setup::Paths;

/// 网址的服务连之前备好的：解析好的网址、要带的请求头、发请求的客户端。
type Web = (lm2_net::Url, Vec<(String, String)>, lm2_net::Client);

/// 丢下客户端以后等它自己退出多久，没退的杀掉。
pub(crate) const GRACE: Duration = Duration::from_secs(5);

#[optimize(size)]
fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(PoisonError::into_inner)
}

/// 服务这时的工具那一份：照缓存的，或者这次列的。
#[derive(Debug, Clone, Default)]
pub(crate) struct Listing {
    pub tools: Vec<J>,
    pub instructions: Option<String>,
    pub era: Option<Era>,
    /// 有一份（缓存读到了，或者列过了）：没有的开会话时在后台先起一次。
    pub known: bool,
    /// 这一次列的时候有过了上限没收的工具（[`super::limits`]）。
    pub cut: bool,
}

/// 连着的一次。
struct Live {
    client: Arc<Client>,
    /// 列工具时服务说过几次「变了」：多了的再列。
    listed_at: u64,
}

/// 一个服务。
pub(crate) struct Server {
    pub config: McpServer,
    /// 缓存照什么认它：交进来的服务是遮过的一份。
    key: McpServer,
    paths: Paths,
    cache: PathBuf,
    dir: PathBuf,
    pub(crate) log: PathBuf,
    pub(crate) waits: Waits,
    pub(crate) idle: Duration,
    listing: Mutex<Listing>,
    slot: Mutex<Option<Live>>,
    /// 有人在起（真的时候）：几个调用同时来的只起一次，后来的等它（[`Starting`]）。
    starting: Mutex<bool>,
    started: Condvar,
    using: AtomicUsize,
    last: Mutex<Instant>,
    /// 后台在不在列（不重复起列的线程）。
    relisting: AtomicU64,
    /// 这一次列到的工具有没收的，已经提示过了（[`super::Servers::untold`]）；再列一次重来。
    pub(crate) told: AtomicBool,
    /// 只写了 `url` 的服务认出来只会旧式的 HTTP+SSE（新式的 POST 被拒了、旧式的连上了）：这个进程里再起它直接走旧式。
    old: AtomicBool,
}

/// 起服务的那一份（同一时刻只有一个）：别人在起的时候等它起完，每 [`super::outlet::TICK`] 看一眼调的一方停没停，停了的不等
/// （2026-11-28 审计「不合理」甲 6：原来是一把锁，后台第一次起服务时 `stop` 恒为假，拿着它握手、列工具，这时模型调到这个
/// 服务，会话线程等在锁上，`Esc` 停不下，最多等完探测和握手、列工具）。丢了就放给下一个。
struct Starting<'a>(&'a Server);

impl<'a> Starting<'a> {
    #[optimize(size)]
    fn take(
        server: &'a Server,
        stop: Stop<'_>,
        until: Option<Instant>,
    ) -> Result<Starting<'a>, Failed> {
        let mut busy = lock(&server.starting);
        while *busy {
            if stop() {
                return Err(Failed::Stopped);
            }
            if until.is_some_and(|at| Instant::now() >= at) {
                return Err(Failed::TimedOut);
            }
            busy = server
                .started
                .wait_timeout(busy, super::outlet::TICK)
                .unwrap_or_else(PoisonError::into_inner)
                .0;
        }
        *busy = true;
        Ok(Starting(server))
    }
}

impl Drop for Starting<'_> {
    #[optimize(size)]
    fn drop(&mut self) {
        *lock(&self.0.starting) = false;
        self.0.started.notify_all();
    }
}

/// 在跑的一个调用：丢了（调用完了）记下时刻，闲着的计时从这时起。
pub(crate) struct Using<'a>(&'a Server);

impl Drop for Using<'_> {
    #[optimize(size)]
    fn drop(&mut self) {
        *lock(&self.0.last) = Instant::now();
        self.0.using.fetch_sub(1, Ordering::SeqCst);
    }
}

impl Server {
    /// 配置里的 `config`（交进来的服务带着 `handed`），东西放在 `paths` 的几处。
    #[optimize(size)]
    pub(crate) fn new(
        config: McpServer,
        handed: bool,
        paths: &Paths,
        (waits, idle): (Waits, Duration),
    ) -> Server {
        let name = config.name.clone();
        let key = if handed {
            cache::masked(&config)
        } else {
            config.clone()
        };
        let cache = cache::path(&paths.cache, &name);
        let listing = cache::read(&cache, &key).map_or_else(Listing::default, |r| Listing {
            tools: r.tools,
            instructions: r.instructions,
            era: Some(r.era),
            known: true,
            cut: false,
        });
        Server {
            dir: paths.state.join("mcp").join(&name),
            log: paths.state.join("logs").join(format!("mcp-{name}.stderr")),
            paths: paths.clone(),
            cache,
            key,
            config,
            waits,
            idle,
            listing: Mutex::new(listing),
            slot: Mutex::new(None),
            starting: Mutex::new(false),
            started: Condvar::new(),
            using: AtomicUsize::new(0),
            last: Mutex::new(Instant::now()),
            relisting: AtomicU64::new(0),
            told: AtomicBool::new(false),
            old: AtomicBool::new(false),
        }
    }

    #[optimize(size)]
    pub(crate) fn name(&self) -> &str {
        &self.config.name
    }

    #[optimize(size)]
    pub(crate) fn listing(&self) -> Listing {
        lock(&self.listing).clone()
    }

    /// 开始一个调用：调用完了丢掉交回的那个。
    #[optimize(size)]
    pub(crate) fn using(&self) -> Using<'_> {
        self.using.fetch_add(1, Ordering::SeqCst);
        Using(self)
    }

    /// 这时连着没有。
    #[optimize(size)]
    pub(crate) fn is_live(&self) -> bool {
        lock(&self.slot)
            .as_ref()
            .is_some_and(|live| live.client.wire.is_open())
    }

    /// 连着的客户端：没起的这时起（起进程或者连网址、认时代、列工具）。
    ///
    /// # Errors
    ///
    /// 起不来、连不上、列不出工具：都当这个服务这时不可用（[`Failed::Closed`]）；调的一方停了的是 [`Failed::Stopped`]。
    #[optimize(size)]
    pub(crate) fn client(self: &Arc<Self>, stop: Stop<'_>) -> Result<Arc<Client>, Failed> {
        self.client_by(stop, None)
    }

    /// 同 [`Server::client`]；别人正在起它的时候最多等到 `until`（调用的时限），到了的是 [`Failed::TimedOut`]。自己起的不受它管
    /// （起得慢的服务照旧起完，下一次调用接着用）。
    #[optimize(size)]
    pub(crate) fn client_by(
        self: &Arc<Self>,
        stop: Stop<'_>,
        until: Option<Instant>,
    ) -> Result<Arc<Client>, Failed> {
        let _starting = Starting::take(self, stop, until)?;
        if let Some(live) = lock(&self.slot).as_ref()
            && live.client.wire.is_open()
        {
            return Ok(Arc::clone(&live.client));
        }
        let dead = lock(&self.slot).take();
        if let Some(dead) = dead {
            dead.client.wire.finish(Duration::ZERO);
        }
        let (client, listed_at) = match self.start(stop) {
            Ok((client, listed_at)) => (Arc::new(client), listed_at),
            Err(Failed::Stopped) => return Err(Failed::Stopped),
            Err(_) => return Err(Failed::Closed),
        };
        *lock(&self.last) = Instant::now();
        *lock(&self.slot) = Some(Live {
            listed_at,
            client: Arc::clone(&client),
        });
        let kept: std::sync::Weak<dyn super::keeper::Kept> =
            Arc::downgrade(self) as std::sync::Weak<Server>;
        super::keeper::watch(kept);
        // 列的这一会儿服务说过变了（那时还没登记、看门的叫不到它）：当场再列。
        self.relist_soon();
        Ok(client)
    }

    /// 环境变量、请求头里引用的值这一刻取出来；取不到的不要。
    #[optimize(size)]
    fn resolve(&self, pairs: &[(String, EnvValue)]) -> Vec<(String, String)> {
        pairs
            .iter()
            .filter_map(|(name, value)| Some((name.clone(), value.resolve(&self.paths)?)))
            .collect()
    }

    /// 网址的服务：解析好的网址、要带的请求头、建好的客户端。令牌不明文发到别的机器上：`http://` 只给本机地址。
    #[optimize(size)]
    fn web(
        &self,
        url: &str,
        bearer: Option<&EnvValue>,
        headers: &[(String, EnvValue)],
    ) -> Result<Web, Failed> {
        if url.starts_with("http://") && !crate::models::on_this_machine(url) {
            return Err(Failed::Closed);
        }
        let parsed = lm2_net::Url::parse(url).map_err(|_| Failed::Closed)?;
        let tls = crate::setup::tls().map_err(|_| Failed::Closed)?;
        let client = lm2_net::Client::new(tls, lm2_net::Proxies::from_env());
        let mut sent: Vec<(String, String)> = Vec::new();
        // `bearer` 单独解开、单独冠上 `Bearer `：配置里自己写的请求头照原样发。
        if let Some(token) = bearer.and_then(|b| b.resolve(&self.paths)) {
            sent.push(("Authorization".to_owned(), format!("Bearer {token}")));
        }
        sent.extend(self.resolve(headers));
        Ok((parsed, sent, client))
    }

    /// 旧式 HTTP+SSE 的服务：开事件流、等它给收消息的地址（最多照握手的时限）。事件流另用一个读不限时的客户端。
    #[optimize(size)]
    fn old_wire(
        &self,
        (url, bearer, headers): (&str, Option<&EnvValue>, &[(String, EnvValue)]),
        stop: Stop<'_>,
    ) -> Result<Wire, Failed> {
        let (parsed, sent, post) = self.web(url, bearer, headers)?;
        let tls = crate::setup::tls().map_err(|_| Failed::Closed)?;
        let stream =
            lm2_net::Client::new(tls, lm2_net::Proxies::from_env()).read_timeout(Duration::ZERO);
        let opened = Sse::open(
            (post, stream),
            parsed,
            sent,
            self.log.clone(),
            (self.waits.answer, stop),
        )?;
        Ok(Wire::Sse(Box::new(opened)))
    }

    /// 起一次：拉起进程或者接上网址、认时代、列工具。没成的收掉起了的那一头。
    #[optimize(size)]
    fn start(&self, stop: Stop<'_>) -> Result<(Client, u64), Failed> {
        let wire = match &self.config.reach {
            Reach::Command { command, env } => {
                let (program, args) = command.split_first().ok_or(Failed::Closed)?;
                let launch = Launch {
                    program: program.clone(),
                    args: args.to_vec(),
                    env: self.resolve(env),
                };
                Wire::Pipe(Pipe::spawn(&launch, &self.dir, &self.log).map_err(|_| Failed::Closed)?)
            }
            Reach::Url {
                url,
                bearer,
                headers,
            } if !self.old.load(Ordering::SeqCst) => {
                let (parsed, sent, client) = self.web(url, bearer.as_ref(), headers)?;
                Wire::Http(Box::new(Http::new(client, parsed, sent, self.log.clone())))
            }
            Reach::Url {
                url,
                bearer,
                headers,
            }
            | Reach::Sse {
                url,
                bearer,
                headers,
            } => self.old_wire((url, bearer.as_ref(), headers), stop)?,
        };
        let known = self.listing().era;
        let hello = ("litemiyu".to_owned(), crate::prompt::VERSION.to_owned());
        let mut connected = Client::connect(wire, hello.clone(), known.as_ref(), self.waits, stop);
        // 规范的向后兼容：新式的 POST 被 400、404、405 拒了的，GET 同一个网址等 `endpoint`，等到了就是旧式的 HTTP+SSE。
        if let (
            Err(Failed::Refused(_)),
            Reach::Url {
                url,
                bearer,
                headers,
            },
        ) = (&connected, &self.config.reach)
        {
            connected = self
                .old_wire((url, bearer.as_ref(), headers), stop)
                .and_then(|wire| Client::connect(wire, hello, known.as_ref(), self.waits, stop));
            if connected.is_ok() {
                self.old.store(true, Ordering::SeqCst);
            }
        }
        let client = match connected {
            Ok(client) => client,
            Err(why) => {
                // 探的时候服务退出了的（旧时代的服务有的收到不认识的请求就退出）：下次照旧时代起它。
                if why == Failed::Closed && known.is_none() {
                    lock(&self.listing).era =
                        Some(Era::Legacy(super::client::LEGACY[0].to_owned()));
                }
                return Err(why);
            }
        };
        // 列以前记下服务说过几次变了：列的这一会儿又说的，算没列到。
        let changes = client.wire.changes();
        if let Err(why) = self.list(&client, stop) {
            client.wire.finish(GRACE);
            return Err(why);
        }
        Ok((client, changes))
    }

    /// 列工具：换掉这时的那一份、写缓存。
    #[optimize(size)]
    fn list(&self, client: &Client, stop: Stop<'_>) -> Result<(), Failed> {
        let taken = client.tools(stop)?;
        let remembered = Remembered {
            era: client.era().clone(),
            tools: taken.tools,
            instructions: client.instructions().map(str::to_owned),
        };
        cache::write(&self.cache, &self.key, &remembered);
        *lock(&self.listing) = Listing {
            tools: remembered.tools,
            instructions: remembered.instructions,
            era: Some(remembered.era),
            known: true,
            cut: taken.cut,
        };
        self.told.store(false, Ordering::SeqCst);
        Ok(())
    }

    /// 连着、服务说过工具变了、后台没在列：交回那个客户端，调的一方在后台再列一次（[`Server::relist`]）。
    #[optimize(size)]
    pub(crate) fn stale(&self) -> Option<Arc<Client>> {
        let slot = lock(&self.slot);
        let live = slot.as_ref()?;
        let now = live.client.wire.changes();
        (now > live.listed_at && self.relisting.swap(1, Ordering::SeqCst) == 0)
            .then(|| Arc::clone(&live.client))
    }

    /// 服务说过工具变了、后台没在列：当场起一条线程再列一次（看门的被 [`super::keeper::poke`] 叫醒时调，同旧程序收到「变了」
    /// 就列；回合开始时 [`super::Servers::face`] 也照样看一眼，没列成的那时再列）。列完换掉这时的那一份，下一个回合换上工具面。
    #[optimize(size)]
    pub(crate) fn relist_soon(self: &Arc<Self>) {
        if let Some(client) = self.stale() {
            let server = Arc::clone(self);
            let started = std::thread::Builder::new()
                .name("mcp-relist".into())
                .stack_size(super::WARM_STACK)
                .spawn(move || server.relist(&client));
            if started.is_err() {
                self.relisting.store(0, Ordering::SeqCst);
            }
        }
    }

    /// 后台再列一次（[`Server::stale`] 交回的客户端）。
    #[optimize(size)]
    pub(crate) fn relist(&self, client: &Client) {
        loop {
            let changes = client.wire.changes();
            let listed = {
                let _using = self.using();
                self.list(client, &|| false).is_ok()
            };
            if listed
                && let Some(live) = lock(&self.slot).as_mut()
                && std::ptr::eq(Arc::as_ptr(&live.client), client)
            {
                live.listed_at = changes;
            }
            self.relisting.store(0, Ordering::SeqCst);
            // 列的这一会儿服务又说了变了（看门的那时见「在列」没起）：接着再列一次。
            if !listed
                || client.wire.changes() == changes
                || self.relisting.swap(1, Ordering::SeqCst) != 0
            {
                return;
            }
        }
    }

    /// 看门的线程问：该收掉了没有（断了的，或者闲够了的）。该收的拿掉客户端交回；没到的交回下一次再看的时刻。
    #[optimize(size)]
    pub(crate) fn due(&self) -> Result<Option<Arc<Client>>, Instant> {
        let mut slot = lock(&self.slot);
        let Some(live) = slot.as_ref() else {
            return Ok(None);
        };
        if !live.client.wire.is_open() {
            return Ok(slot.take().map(|live| live.client));
        }
        let last = *lock(&self.last);
        if self.using.load(Ordering::SeqCst) > 0 {
            return Err(Instant::now() + self.idle);
        }
        if last.elapsed() < self.idle {
            return Err(last + self.idle);
        }
        Ok(slot.take().map(|live| live.client))
    }

    /// 当场收掉（程序退出）：不等它自己退出，整组杀掉。
    #[optimize(size)]
    pub(crate) fn kill(&self) {
        if let Some(live) = lock(&self.slot).take() {
            live.client.wire.finish(Duration::ZERO);
        }
    }
}

impl Drop for Server {
    /// 没人要了（会话结束）：整组杀掉。
    #[optimize(size)]
    fn drop(&mut self) {
        self.kill();
    }
}
