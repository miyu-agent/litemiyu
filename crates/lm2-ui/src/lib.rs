//! litemiyu2 的全屏界面：从 litemiyu `02f0b081` 的 `crates/litemiyu/src/` 整块搬来，脚下换成新主干。
//!
//! 全屏的终端界面从 Miyu 的终端搬来：底下一个圆角输入框，说的话交给会话那一侧（[`core`]），那一侧出的事变成
//! [`core::Update`] 送回来，界面照它画。阶段 2 块一的前一半（1a）：缝下面（`core/engine/`）还没有接上新主干，是一个桩
//! （`core/stub.rs`），说话时回一句「还没有接上」。
//!
//! - [`term`]：终端那一层（读事件、原始模式、转义），自己写的，不用 crossterm；
//! - [`terminal`]：进出全屏；
//! - [`reader`]：读按键的线程；
//! - [`screen`]：把一帧写给终端，上一帧只留每行的指纹；
//! - [`app`]：程序的状态，[`ui`]：画一帧。
//! - [`compat`]：旧内核、旧引擎里界面要用、新主干还没有的几样，只留界面真用到的（每一样写明从旧代码哪里来）。

// 设置页这些只在打开设置时才走的大函数带 `#[optimize(size)]`（2026-11-28 帮手六十七，程序文件大小）：照「尽量小」
// 编，画帧、Markdown、拼请求这些常走的路不带。
// 打开链接、文件时起的程序起在新的会话里（2026-11-27 帮手六十，`open.rs`）：标准库的 `CommandExt::setsid`（nightly 的
// `process_setsid`，跟踪号 105376，同 `lm2-core`）。
#![feature(process_setsid)]

/// 编进程序的界面 JSON（`resources/tui/` 下的路径）：引用构建脚本去掉了排版空白的那一份（`build.rs`），字一个不变。
/// `resources/core/human/` 的那两份同样去掉了，在 `human.rs` 直接引用。
macro_rules! tui_json {
    ($path:literal) => {
        include_str!(concat!(env!("OUT_DIR"), "/tui/", $path))
    };
}

/// 构建脚本去过空白、再压成 gzip 的那一份（ZT-1，`build.rs`）：用到时经 [`lm2_core::packed::unpack`] 解开。
macro_rules! tui_packed {
    ($path:literal) => {
        include_bytes!(concat!(env!("OUT_DIR"), "/tui/", $path, ".gz"))
    };
}

/// ACP 扩展里预设、MCP 的几个 `_litemiyu/…` 方法（2026-12-07 帮手一百一十四）：`litemiyu acp` 调它。同 [`remote`]，只有 Android 的
/// 程序编它（电脑上的 ACP 不认这几个方法，2026-12-07 帮手一百二十收回）；本机的单元测试也编。
#[cfg(any(target_os = "android", test))]
pub mod acp_ext;
mod app;
mod body_view;
mod caret;
mod cells;
mod cli;
mod clipboard;
mod commands;
mod compat;
mod config;
mod core;
mod crash;
mod diff;
mod drawer;
mod editor;
mod embed;
mod focus;
mod fuzzy;
mod herdr;
mod history;
mod human;
mod incoming;
mod input;
mod jobs;
/// 一棵 JSON 和它的读写（照 `serde_json` 界面用到的那一截）：`litemiyu acp` 读写协议的消息也用它（阶段 3）。
pub mod json;
mod language;
mod linebreak;
mod local;
mod markdown;
mod menu;
mod meter;
mod moves;
mod open;
mod pacing;
mod pixel_mouse;
mod pointer;
mod pulse;
mod ranked;
mod reader;
/// 设置的门面：`litemiyu acp` 的设置扩展（`_litemiyu/…`，2026-12-03 帮手五）调它，规则都是设置界面的那一份。只有 Android 的
/// 程序编它（桌面的 ACP 不认这组方法，程序里一个字节都没有）；本机的单元测试也编，规则照样有测试守着（2026-12-03 帮手十一）。
#[cfg(any(target_os = "android", test))]
pub mod remote;
mod rescue;
mod rng;
mod scratch;
mod screen;
mod scrollbar;
mod session_id;
mod session_list;
mod settings;
mod sheet;
/// shell 集成（`litemiyu shellhook`，阶段 3 的 P17）：命令行那一边调它。
pub mod shellhook;
mod side_select;
pub mod stdout_gone;
mod tabs;
mod term;
/// 拿回终端前台的帮手（`term/front.rs`）：`crates/lm2/src/main.rs` 头一件事调，命令行是帮手的才交回退出码。
pub use term::front::helper as take_terminal_helper;
mod terminal;
mod theme;
mod time;
mod tips;
mod transcript;
mod ui;
mod unbracketed;
mod zone;

mod run;

pub use run::{Start, run};
pub use settings::opening::shell::{ShellOffer, ShellStep};
pub use term::signals;

/// 命令行那一边（`lm2` 包：`ask`、ACP、报错的原因）也要读的几份 JSON：引用构建脚本去过空白的同一份（`build.rs`），程序里每份
/// 原文只有一份（2026-11-28 帮手六十七：原来命令行另编进去一份带排版空白的原文，一共多出约 100 kB）。都是 `(语言, 原文)`。
pub mod embedded {
    /// 界面上的字（`resources/tui/text/<语言>.json`）。
    pub const TEXT: [(&str, &str); 2] = [
        ("zh", tui_json!("text/zh.json")),
        ("en", tui_json!("text/en.json")),
    ];
    /// 命令行给人看的字（`resources/tui/cli/<语言>.json`）里聊天的进程会碰到的那些（ZT-1：`build.rs` 拆成两份，这一份不压）。
    pub const CLI: [(&str, &str); 2] = [
        ("zh", tui_json!("cli/zh.json")),
        ("en", tui_json!("cli/en.json")),
    ];
    /// 命令行给人看的字里压起来的那一份（ZT-1）：`--help` 的说明、用错参数时的报错、shell 集成的安装和检查印的字，同样形状的
    /// `{"cli":{…}}`，用到时经 [`lm2_core::packed::unpack`] 解开。和 [`CLI`] 合起来是原文的全部。
    pub const CLI_COLD: [(&str, &[u8]); 2] = [
        ("zh", tui_packed!("cli/zh.cold.json")),
        ("en", tui_packed!("cli/en.cold.json")),
    ];
    /// 基本那一包的工具给人看的样子（`resources/tui/human/basesystem/<语言>.json`）。
    pub const BASESYSTEM: [(&str, &str); 2] = [
        ("zh", tui_json!("human/basesystem/zh.json")),
        ("en", tui_json!("human/basesystem/en.json")),
    ];
    /// 定时触发那一包的工具给人看的样子（`resources/tui/human/loop/<语言>.json`）。
    pub const LOOP: [(&str, &str); 2] = [
        ("zh", tui_json!("human/loop/zh.json")),
        ("en", tui_json!("human/loop/en.json")),
    ];
    /// 内核替工具写的那几句（`resources/core/human/<语言>.json`）。
    pub const CORE_HUMAN: [(&str, &str); 2] = [
        (
            "zh",
            include_str!(concat!(env!("OUT_DIR"), "/core/human/zh.json")),
        ),
        (
            "en",
            include_str!(concat!(env!("OUT_DIR"), "/core/human/en.json")),
        ),
    ];
}
