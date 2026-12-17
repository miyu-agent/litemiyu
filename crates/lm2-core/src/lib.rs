//! litemiyu2 的主干：全屏界面（`lm2-ui`）和命令行（`lm2`）都建在它上面。
//!
//! - [`setup`]、[`toml`]：数据目录在哪、配置怎么说、HTTPS 信哪些证书。
//! - [`store`]、[`record`]：会话的目录、只追加的日志、中立的记录和拼请求的编码器。
//! - [`turn`]、[`openai`]、[`drivers`]：一个回合（发请求、流式收、跑工具）；三种接口的编码器、解码器。
//! - [`tools`]：读、写、改文件，跑命令；[`bang`]：人用 `!` 打的命令。
//! - [`catalog`]、[`prompt`]：模型目录，给模型看的字（阶段 3 接上记忆）；[`skills`]：技能（阶段 3 的 P10）。
//! - [`mcp`]：MCP 服务的客户端（阶段 3）：配置里的、编辑器带来的服务的工具交给模型用。
//! - [`jobs`]：会话的后台任务表（阶段 3 P2）：`shell` 放到后台的命令、它们的回报。
//! - [`mpsc`]：线程之间传消息的通道（同标准库的用法，只做不限长的一种，程序小一截）。
//! - [`agents`]：子代理（阶段 3 P1）：派子会话、跑它、它向上回报。
//! - [`packed`]：构建时压缩、用到时才解开的文字（命令行的帮助、设置页的字、shell 集成的钩子，ZT-1、ZT-2）。
//! - [`rescue`]：应急模式（阶段 3 的 P14）：什么都不写盘，配置读不到也能起来。
//! - `migrate`：只给旧会话的迁移工具（`lm2-migrate`，阶段 4）用的几个薄入口，只在 `migrate` 这个特性开着时编进来，主程序不开。

// 工具起的子进程起在新的会话里（2026-11-27 帮手五十九，`tools/shell/alone.rs`）：MCP 服务、没有跳板的入口时用标准库的
// `CommandExt::setsid`（nightly 的 `process_setsid`，跟踪号 105376）。
#![feature(process_setsid)]

// 只在少见的路上走的几个大函数（`history` 工具、压缩上下文写摘要）带 `#[optimize(size)]`（2026-11-28 帮手
// 六十七，程序文件大小）：照「尽量小」编；回合、拼请求、跑命令这些常走的路不带。
pub mod agents;
pub mod attach;
pub mod bang;
pub mod catalog;
pub mod clock;
pub mod conf;
pub mod door;
pub mod drivers;
pub mod fs;
pub mod jobs;
pub(crate) mod leftovers;
pub mod mcp;
#[cfg(feature = "migrate")]
pub mod migrate;
pub mod models;
pub mod mpsc;
pub(crate) mod named_env;
pub mod openai;
pub mod packed;
pub mod peers;
pub mod picture;
pub mod presets;
pub mod price;
pub mod private;
pub mod probe;
pub mod project;
pub mod prompt;
pub mod record;
pub mod rescue;
pub mod schedule;
pub mod secrets;
pub mod setup;
pub mod skills;
pub mod store;
pub mod toml;
pub mod tooldir;
pub mod tools;
pub mod turn;

/// 跳板的入口（`crates/lm2/src/main.rs` 头一件事调，`tools/shell/alone.rs`）：替模型、替配置起的命令经这个程序自己 `setsid` 再
/// `exec`，起在新的会话里。
pub use tools::shell::alone::bounce as new_session_trampoline;
