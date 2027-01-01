//! 核心：会话（日志、回合、工具）和协议驱动。向外只发 ACP 更新（[`acp::Update`]）、只收 ACP 请求；
//! 不知道有没有界面。头用的主要是 [`Core`]、[`SessionId`]、`acp` 里的类型和 `log` 里读日志的接口，全部列在 `front.rs` 里；
//! 宿主的 `tool` 子命令另外用 `peers`：它在别的进程里，不开 [`Core`]。配置程序另外用 `conf`、`edit`、`opt`、`preset`、`prompt`：它改的就是核心读的那个文件。
pub mod acp;
mod api;
mod body;
// 手机上没有别的程序和它共用一份配置。
#[cfg_attr(not(any(feature = "agent", not(any(target_os = "android", phone)))), path = "alone.rs")]
pub mod common;
pub mod conf;
mod door;
pub mod edit;
mod fault;
pub(crate) mod jobs;
mod learned;
mod list;
pub mod log;
mod memory;
pub mod skills;
mod meta;
pub mod models;
pub mod opt;
pub mod peers;
mod pics;
pub mod preset;
mod price;
pub mod prompt;
mod recent;
mod watch;
pub mod route;
mod session;
#[cfg(any(feature = "agent", not(any(target_os = "android", phone))))]
pub mod shared;
pub mod tier;
pub(crate) mod tools;

#[cfg(any(test, feature = "testing"))]
pub use api::Enc;
pub use meta::{Ask, Asked, Fits, Listing, Live, Meta, Uid};
pub use conf::{Conf, Extra};
#[cfg(test)]
pub use edit::get as written;
#[cfg(test)]
pub use prompt::name;
pub use pics::Keeper;
pub use session::Core;
pub use tools::shell::script;
pub use session::JobAt;
pub use session::Doing;
pub use session::Mate;
pub use session::{NO_LAST, NO_SUCH, UNDONE};
#[allow(unused_imports)] // 多会话的头（下一单的界面）要用；行式的头只有一个会话。
pub use session::SessionId;
/// 模型服务要求等很久时，回合的错以这一句和要等多久结尾。
pub use session::ASKED;
