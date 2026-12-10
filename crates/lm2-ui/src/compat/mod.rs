//! 旧内核（`lm-kernel`）、旧引擎（`lm-engine`）里界面要用、新主干（`lm2-core`）还没有的几样的替身（阶段 2
//! 块一 1a）。只留界面真用到的字段和函数，每一样写明从旧代码哪里来；旧的整份不搬。新主干的那一侧接上
//! 用到它们的那一块时（1b 起逐块），这里的东西换成主干交来的，或者挪进主干。
//!
//! 子模块照旧代码的出处分：[`event`]（旧内核的事件、回答）、[`session`]（旧引擎交给界面的会话的几样）、[`presets`]、
//! [`checkup`]、[`schedule`]、[`tool`]（图片附件）。配置界面要的（配置的结构、设置的定义、供应商、模型目录）在
//! [`config`]、[`settings`]。

pub mod checkup;
pub mod config;
pub mod event;
#[cfg(test)]
mod event_json;
pub mod mcp;
pub mod models;
pub mod presets;
pub mod providers;
pub mod schedule;
pub mod session;
pub mod settings;
pub mod skills;
pub mod template;
pub mod tool;
