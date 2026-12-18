//! MCP 的客户端（阶段 3；照旧程序 `lm-engine/src/mcp/` 的行为、配置写法和给模型的字，不照它的
//! 结构：旧的建在 tokio 上，这里是标准库的线程和阻塞的读写）。
//!
//! 怎么接到主干上（窄接口）：会话的 [`crate::turn::Conn`] 拿着这个会话的一份 [`Servers`]（第一个回合开始时才照配置读，空闲的
//! 窗口什么都不读、不起）。每个回合开始时 [`Servers::face`] 交出这时的工具（并进请求的 `tools`，照名字排）和服务的说明（接在
//! 系统提示的最后）；模型调到 `mcp__<服务>__<工具>` 的，[`Servers::call`] 交给那个服务。
//!
//! - 配置：`[mcp.<名字>]`（[`config`]），开关 `features.mcp-<名字>`（读服务时关着的不要；会话中途关掉的从下一个回合起看不到
//!   它的工具和说明，再打开又能用）。
//! - 传输：本机的进程（stdio，`stdio.rs`），网址（Streamable HTTP，`http.rs`；POST 被拒了的、配置写明 `transport = "sse"`
//!   的走旧式的 HTTP+SSE，`sse.rs`）。认时代、握手、列工具、调工具在 `client.rs`。
//! - 什么时候连：有缓存的照缓存先列上工具，调到时才起；没缓存的开会话时在后台起一次列工具，不挡第一句话，列完的下一个回合
//!   才有。闲够了 [`IDLE`] 停，断了的下一次调用再起。程序退出时 [`stop_all`] 整组杀掉。
//! - 交进来的服务（`litemiyu acp` 的编辑器带来的 `mcpServers`，[`editor::read`]）：排在配置里的后面，开关照样管着，和配置里
//!   重名的不要；目录缓存照遮过的一份认，不替它落盘。
//!
//! - 服务说工具变了（`notifications/tools/list_changed`）：当场在后台再列一次（[`keeper::poke`]），下一个回合开始时换上
//!   工具面（同旧程序：工具面只在回合开始时换，这一轮里接着的请求不变）。
//! - 调工具带进度令牌（`_meta.progressToken`，每个连接 `p1` 起），服务推来的进度认得、不画（同旧程序：它交给界面，界面只认
//!   `miyu-progress: ` 打头的行，MCP 的进度从来没画出来）。
//!
//! 旧程序另有、这里没做的：新时代的 `subscriptions/listen`、预设按会话收窄开关（预设是阶段 3 别的一块）。

pub mod cache;
mod client;
pub mod config;
pub mod editor;
mod errlog;
mod failed;
mod http;
mod http_params;
pub mod instructions;
pub mod json;
pub(crate) mod keeper;
mod limits;
pub(crate) mod outlet;
mod result;
mod server;
pub mod spec;
mod sse;
mod stdio;

use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

pub use client::{Era, LEGACY, MODERN, Waits};
pub use config::{EnvValue, McpServer, Problem, Reach, Reference, configured};
pub use failed::{Failed, Stop};
pub use keeper::stop_all;
#[cfg(test)]
pub(crate) use stdio::stderr as stderr_file;

use json::J;
use server::Server;
use spec::Spec;

use crate::setup::Paths;
use crate::tools::Done;

/// 闲多久停：没有在跑的调用、最后一次调用完了以后十分钟（同旧程序）。
pub const IDLE: Duration = Duration::from_secs(600);

/// 后台起服务、列工具那条线程的栈：网址的服务要 TLS 握手。
const WARM_STACK: usize = 256 * 1024;

/// 服务 `server` 上次列到的工具有几件：照缓存（起它的命令、环境变量的写法变了的、没起过的没有）。配置界面的 MCP 页用。
#[optimize(size)]
pub fn remembered_tools(cache: &std::path::Path, server: &McpServer) -> Option<usize> {
    cache::read(&cache::path(cache, &server.name), server).map(|r| r.tools.len())
}

/// 名字像 MCP 的工具、这时没有这一件：照「没有这个工具」说（同旧程序的执行器）。
#[optimize(size)]
pub fn unknown_tool(name: &str) -> Done {
    result::unknown(name)
}

/// 这一刻交给模型的：工具（请求里那一项的原文，照服务的先后）和服务的说明（照服务名排好的几段）。
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct Face {
    pub specs: Vec<Spec>,
    pub blocks: Vec<String>,
}

/// 一个会话的 MCP 服务：每个会话各有一份、各起各的进程，主会话派的子会话也是自己起（`turn/conn.rs` 的 `mcp_servers`；
/// 2026-11-28 项目主人定的，子会话不借用主会话的那一份）。
pub struct Servers {
    paths: Paths,
    servers: Vec<Arc<Server>>,
    problems: Vec<Problem>,
    /// 上一个回合开始时交出的工具：请求里的名字到第几个服务、服务给的原名、时限。
    current: Mutex<Vec<(String, usize, String)>>,
    /// 工具过了上限没收全、还没提示的服务（[`Servers::untold`]）。
    untold: Mutex<Vec<String>>,
    /// 上一次 [`Servers::face`] 时有开着的服务还没列出工具（CT-7d）：它后来列完了，[`Servers::settle`] 也要叫调的一方换一次。
    blind: std::sync::atomic::AtomicBool,
}

/// 读服务时可以改的几样（测试用短的）。
#[derive(Debug, Clone, Copy)]
pub struct Options {
    pub waits: Waits,
    pub idle: Duration,
}

impl Default for Options {
    #[optimize(size)]
    fn default() -> Options {
        Options {
            waits: Waits::default(),
            idle: IDLE,
        }
    }
}

/// [`Servers::settle`] 等别人正在起的服务最多等多久。
const SETTLE: std::time::Duration = std::time::Duration::from_secs(10);

impl Servers {
    /// 照 `paths` 那一处的配置文件读：开关关掉的不要，缓存对得上的照缓存先有一份工具。`handed` 是调的一方另交进来的
    /// （`litemiyu acp`）：排在配置里的后面，和已经有的重名的不要。读不了配置的照没写办。不起服务（[`Servers::warm`] 起）。
    #[optimize(size)]
    pub fn read(paths: &Paths, handed: &[McpServer]) -> Servers {
        Servers::read_with(paths, handed, Options::default())
    }

    #[optimize(size)]
    pub fn read_with(paths: &Paths, handed: &[McpServer], options: Options) -> Servers {
        Servers::read_in(paths, handed, options, &crate::presets::Chosen::Full)
    }

    /// 同 [`Servers::read`]，只要预设 `preset` 开着的（阶段 3 P7：`mcp-<名字>` 在预设里关着的不读、不起）。
    #[optimize(size)]
    pub fn read_preset(
        paths: &Paths,
        handed: &[McpServer],
        preset: &crate::presets::Chosen,
    ) -> Servers {
        Servers::read_in(paths, handed, Options::default(), preset)
    }

    #[optimize(size)]
    fn read_in(
        paths: &Paths,
        handed: &[McpServer],
        options: Options,
        preset: &crate::presets::Chosen,
    ) -> Servers {
        let text = std::fs::read_to_string(paths.config_file()).unwrap_or_default();
        let (configured, problems) = configured(&text);
        let doc = crate::toml::parse(text.trim_start_matches('\u{feff}')).unwrap_or_default();
        let mut taken: Vec<(McpServer, bool)> =
            configured.into_iter().map(|s| (s, false)).collect();
        for server in handed {
            if !taken.iter().any(|(had, _)| had.name == server.name) {
                taken.push((server.clone(), true));
            }
        }
        let servers = taken
            .into_iter()
            .filter(|(server, _)| {
                let id = server.feature_id();
                config::switched_on(&doc, &id) && preset.allows(&id)
            })
            .map(|(server, handed)| {
                Arc::new(Server::new(
                    server,
                    handed,
                    paths,
                    (options.waits, options.idle),
                ))
            })
            .collect();
        Servers {
            paths: paths.clone(),
            servers,
            problems,
            current: Mutex::new(Vec::new()),
            untold: Mutex::new(Vec::new()),
            blind: std::sync::atomic::AtomicBool::new(false),
        }
    }

    /// 会话当中换了预设（2026-11-30，[`crate::turn::Conn::switch_preset`]）：和旧的那一份里配置一样的服务换成旧的那一个（连着的
    /// 接着用，不重起），别的照新读的。旧的那一份放掉时没接过来的整组杀掉（[`Server`] 的 `Drop`）。
    #[optimize(size)]
    pub fn reusing(mut self, old: &Servers) -> Servers {
        for server in &mut self.servers {
            if let Some(had) = old.servers.iter().find(|had| had.config == server.config) {
                *server = Arc::clone(had);
            }
        }
        self
    }

    /// 一个服务都没有。
    #[optimize(size)]
    pub fn is_empty(&self) -> bool {
        self.servers.is_empty()
    }

    /// 配置里写错了、整个不收的服务的名字（`mcp` 整个没写成表的是 `mcp`），照写的先后（「以下内容无效，已忽略」用）。
    #[optimize(size)]
    pub fn refused(&self) -> Vec<String> {
        self.problems
            .iter()
            .filter_map(|p| p.server.clone())
            .collect()
    }

    /// 没有缓存的服务在后台起一次、列工具（不挡调的一方）；列完了闲够了照常停。起不来的模型调到时再起一次。
    #[optimize(size)]
    pub fn warm(&self) {
        for server in &self.servers {
            if server.listing().known {
                continue;
            }
            let server = Arc::clone(server);
            let _ = std::thread::Builder::new()
                .name("mcp-warm".into())
                .stack_size(WARM_STACK)
                .spawn(move || drop(server.client(&|| false)));
        }
    }

    /// 还没列出工具的服务（回合开始时还在后台起）等它起完、列完（CT-4：`tool list`、调一件这时还没有的 MCP 命令时现查，刚配好的
    /// 服务头一轮也用得上）：别人正在起的最多等 [`SETTLE`]，`stop` 交回真的不等了。交回有没有这样的服务；上一次交出工具面时还
    /// 没列出工具、这时已经列完了的服务也算（CT-7d：回合当中列完的，这一轮就要换上）。
    #[optimize(size)]
    pub fn settle(&self, stop: failed::Stop<'_>) -> bool {
        let mut waited = self.blind.load(std::sync::atomic::Ordering::SeqCst);
        for server in &self.servers {
            if !server.listing().known {
                waited = true;
                drop(server.client_by(stop, Some(std::time::Instant::now() + SETTLE)));
            }
        }
        waited
    }

    /// 这时连着的服务名（有进程、有连接），照配置的先后。
    #[optimize(size)]
    pub fn live(&self) -> Vec<String> {
        self.servers
            .iter()
            .filter(|s| s.is_live())
            .map(|s| s.name().to_owned())
            .collect()
    }

    /// 回合开始：这一刻的开关开着的服务这时的工具和说明；记下来，这一轮调得到的就是这几件。服务说过工具变了的，在后台再列
    /// 一次，下一个回合换上。
    #[optimize(size)]
    pub fn face(&self) -> Face {
        let text = std::fs::read_to_string(self.paths.config_file()).unwrap_or_default();
        let doc = crate::toml::parse(text.trim_start_matches('\u{feff}')).unwrap_or_default();
        let mut face = Face::default();
        let mut current = Vec::new();
        let mut blocks: Vec<(&str, String)> = Vec::new();
        // 几个服务合起来交给模型的工具最多 [`limits::MOST_ALL_BYTES`]，照配置的先后，后面放不下的不交（审计 L-6）。
        let mut room = limits::MOST_ALL_BYTES;
        let mut blind = false;
        for (at, server) in self.servers.iter().enumerate() {
            if !config::switched_on(&doc, &server.config.feature_id()) {
                continue;
            }
            if let Some(client) = server.stale() {
                let server = Arc::clone(server);
                let _ = std::thread::Builder::new()
                    .name("mcp-relist".into())
                    .stack_size(WARM_STACK)
                    .spawn(move || server.relist(&client));
            }
            let listing = server.listing();
            blind |= !listing.known;
            let mut specs = spec::specs(server.name(), &listing.tools);
            let fits = specs
                .iter()
                .take_while(|s| match room.checked_sub(s.entry.len()) {
                    Some(left) => {
                        room = left;
                        true
                    }
                    None => {
                        room = 0;
                        false
                    }
                })
                .count();
            let cut = listing.cut || fits < specs.len();
            specs.truncate(fits);
            if cut && !server.told.swap(true, std::sync::atomic::Ordering::SeqCst) {
                self.untold
                    .lock()
                    .unwrap_or_else(PoisonError::into_inner)
                    .push(server.name().to_owned());
            }
            if specs.is_empty() {
                continue;
            }
            if let Some(text) = &listing.instructions {
                blocks.push((server.name(), instructions::block(server.name(), text)));
            }
            current.extend(
                specs
                    .iter()
                    .map(|s| (s.name.clone(), at, s.original.clone())),
            );
            face.specs.extend(specs);
        }
        blocks.sort_by(|a, b| a.0.cmp(b.0));
        face.blocks = blocks.into_iter().map(|(_, block)| block).collect();
        *self.current.lock().unwrap_or_else(PoisonError::into_inner) = current;
        self.blind.store(blind, std::sync::atomic::Ordering::SeqCst);
        face
    }

    /// 工具过了上限（[`limits`]）没收全、还没提示过的服务，各一句给人看的提示（回合开始时交给界面，[`crate::turn::Event::Notice`]）。
    /// 每列一次只提示一次。
    #[optimize(size)]
    pub fn untold(&self) -> Vec<crate::tools::Said> {
        let names =
            std::mem::take(&mut *self.untold.lock().unwrap_or_else(PoisonError::into_inner));
        names.iter().map(|name| limits::said(name)).collect()
    }

    /// 给人看的名字（服务给的 `title`）：这一轮交出的工具里有、服务给了的才有。
    #[optimize(size)]
    pub fn title(&self, name: &str) -> Option<String> {
        let (at, original) = self.find(name)?;
        let listing = self.servers[at].listing();
        let tool = listing
            .tools
            .iter()
            .find(|t| t.text("name") == Some(original.as_str()))?;
        tool.text("title")
            .map(str::trim)
            .filter(|t| !t.is_empty())
            .map(str::to_owned)
    }

    #[optimize(size)]
    fn find(&self, name: &str) -> Option<(usize, String)> {
        let current = self.current.lock().unwrap_or_else(PoisonError::into_inner);
        current
            .iter()
            .find(|(n, _, _)| n == name)
            .map(|(_, at, original)| (*at, original.clone()))
    }

    /// 跑模型调的一件 MCP 工具 `name`（参数是原文 `arguments`）：不是 MCP 的名字交回 `None`。这一轮没有这一件的照「没有这个
    /// 工具」说。起服务、等它答都算在这个服务的时限里；`stop` 了不等，服务收到取消。
    #[optimize(size)]
    pub fn call(&self, name: &str, arguments: &str, stop: Stop<'_>) -> Option<Done> {
        spec::service_of(name)?;
        let Some((at, original)) = self.find(name) else {
            return Some(result::unknown(name));
        };
        let server = &self.servers[at];
        let _using = server.using();
        let timeout_ms = server.config.timeout_ms;
        let started = std::time::Instant::now();
        // 同旧程序：读不成 JSON 的参数当空的对象发。
        let arguments = J::parse(arguments.as_bytes()).unwrap_or_else(|_| J::obj());
        // 别人（后台第一次起它的那条线程）正在起的：等它最多到这个服务的时限，`stop` 了不等（审计「不合理」甲 6）。
        let until = started + Duration::from_millis(timeout_ms);
        let asked = server.client_by(stop, Some(until)).and_then(|client| {
            let left = Duration::from_millis(timeout_ms).saturating_sub(started.elapsed());
            if left.is_zero() {
                return Err(Failed::TimedOut);
            }
            client.call(&original, arguments, left, stop)
        });
        Some(match asked {
            Ok(result) => result::done(&result),
            Err(why) => result::failed(name, timeout_ms, why),
        })
    }
}

#[cfg(test)]
pub(crate) mod tests;
#[cfg(test)]
mod tests_changes;
#[cfg(test)]
mod tests_http;
#[cfg(test)]
mod tests_http_cancel;
#[cfg(test)]
mod tests_races;
#[cfg(test)]
mod tests_sse;
#[cfg(test)]
mod tests_sse_fake;
#[cfg(test)]
mod tests_stuck;
