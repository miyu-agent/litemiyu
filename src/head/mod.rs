//! 头：只通过 core 公开的接口用核心。
#[macro_use]
mod own;
pub mod acp;
pub mod clip;
mod cost;
pub mod env;
#[cfg(any(target_os = "macos", target_os = "android"))]
pub mod heap;
pub mod line;
pub mod shell;
pub mod tool;
mod wire;
pub mod tui;
pub mod wake;
