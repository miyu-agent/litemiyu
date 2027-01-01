//! AI 智能体的核心：会话、工具、模型接口、日志都在这里，没有界面。
//!
//! 从 [`Agent`] 用起，写法见仓库的 `docs/库.md` 和 `core/examples/ask.rs`。接口还不稳定，每一版都可能变。
//!
//! 里面有三层，依赖只许向下：`base`（系统和小工具）→ `net`（HTTP、TLS）→ `core`（会话、工具、几种接口）。
//!
//! 注释里的「旧版」是宿主改用这个库以前的版本（2026.12.3 及更早），日志和 `meta.json` 的格式沿用它的。
#![feature(stmt_expr_attributes)] // 闭包前面的 `#[cold]` 要它
#![feature(macro_attr)] // `#[boot]` 要它，见 `base/split.rs`
// `front` 用不到的几样只有 `Agent` 用；编着它的时候（测试、别的程序）照样查没有人用的代码。
#![cfg_attr(not(feature = "agent"), allow(dead_code))]
#[cfg(feature = "agent")]
mod agent;
mod base;
mod core;
mod net;

#[cfg(feature = "agent")]
pub use agent::{Agent, Error, Remote, Setup};
#[cfg(feature = "agent")]
pub use crate::core::tools::kit::Call;
pub use crate::core::SessionId as Session;
pub use crate::core::acp::{StopReason, ToolKind, ToolStatus, Update};
pub use crate::core::log::{Cost, Usage};

#[doc(hidden)]
pub mod front;
#[cfg(any(test, feature = "testing"))]
#[doc(hidden)]
pub mod testkit;

// 发出去的程序里不许带着测试用的一套。
#[cfg(all(feature = "testing", panic = "immediate-abort"))]
compile_error!("特性 testing 只给测试用，最小构建不能打开它");

/// 会话里的命令叫的是宿主的 `tool` 子命令，由程序那一边认（`src/head/tool.rs`）。测试这里的会话时，拿同一份源码编进测试程序，叫的就是它；
/// 只有名字、读标准输入和退出是这里的。
#[cfg(test)]
#[path = "."]
mod head {
    #[macro_use]
    mod own {
        macro_rules! own {
            () => { "testhost" };
            ($var:literal) => { concat!("TESTHOST_", $var) };
        }
        macro_rules! home {
            () => { "testhost" };
        }
        macro_rules! was {
            () => { "oldhost" };
            ($var:literal) => { concat!("OLD_HOST_", $var) };
        }
        pub use crate::testkit::WORDS;
        pub const SKILL: &str = "---\nname: make-one\ndescription: Write a new one.\n---\n\n放在 {skills}/ 里😀\n";
    }
    mod line {
        use crate::base::{disk, sys};

        #[allow(dead_code)]
        pub fn leave(code: i32, _: &[&str]) -> ! {
            disk::wait();
            std::process::exit(code)
        }

        pub fn stdin(_: usize, buf: &mut [u8]) -> usize {
            sys::read(sys::STDIN, buf).max(0) as usize
        }

        pub fn whole(said: String) -> String {
            said + "\n"
        }
    }
    #[allow(dead_code)]
    #[path = "../../src/head/cost.rs"]
    mod cost;
    #[allow(dead_code)]
    #[path = "../../src/head/env.rs"]
    pub mod env;
    #[allow(dead_code)] // 分派参数的几个只有程序用
    #[path = "../../src/head/tool.rs"]
    pub mod tool;
}
