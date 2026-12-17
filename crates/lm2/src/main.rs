//! litemiyu2 的程序：命令行（[`cli`]，阶段 1 先接 `ask`）和全屏界面（`lm2-ui`，阶段 2 从 litemiyu 搬来）。
//!
//! 线程：界面一条、读按键一条、会话一条，跑工具时临时一条。

mod cli;

use std::process::ExitCode;

/// macOS 上大块直接向系统要、放掉当场还（`lm2-macmem`，照旧版 LM-46）：系统的分配器把放掉的中等块留在 `phys_footprint` 里。
/// 别的系统照旧用系统的分配器。
#[cfg(target_os = "macos")]
#[global_allocator]
static HEAP: lm2_macmem::Direct = lm2_macmem::Direct;

fn main() -> ExitCode {
    // 跳板（2026-11-27 帮手五十九，`lm2-core/src/tools/shell/alone.rs`）：工具起的命令经这里 `setsid` 再 `exec`。放在最前面：
    // 每条命令都走一遍，别的事一样都不做。
    if let Some(code) = lm2_core::new_session_trampoline() {
        return code;
    }
    // `litemiyu tool …`（CT-1，`cli/tool.rs`）：经会话的通道调工具，一下就完；放在跳板后面、别的事前面，不切代码段、不读配置。
    if let Some(code) = cli::tool::entry() {
        return code;
    }
    // 把代码段的映射切成小段（VS-1，`lm2-macmem/src/split.rs`）：缺页时内核一次映射进来的出不了一段，常驻的代码只剩真碰到的
    // 那几段。要在别的线程起来以前；放在跳板后面：跳板马上 `exec`，切了也白切。没切成就照原样跑。
    #[cfg(any(target_os = "linux", target_os = "android"))]
    let _ = lm2_macmem::split_code();
    // macOS 上长时间开着的入口让系统的分配器省着用内存（MC-4，`lm2-macmem/src/thrifty.rs`）：分配器只在进程头一次分配以前读
    // 环境变量，所以换上设好的环境 `exec` 自己一次，进来的那一份把那几个变量删掉、照常往下走。要在别的线程起来以前。
    #[cfg(target_os = "macos")]
    if long_running() {
        lm2_macmem::thrifty();
    }
    // macOS 上读钥匙串的子进程（KC-1，`lm2-core/src/setup/tls/keychain.rs`）：读完交回证书就退出；别的命令行照常往下走。
    #[cfg(target_os = "macos")]
    if let Some(code) = lm2_core::setup::keychain_entry() {
        return code;
    }
    // 拿回终端前台的帮手（2026-11-27 帮手五十五，`lm2-ui/src/term/front.rs`）：别的命令行照常往下走。
    if let Some(code) = lm2_ui::take_terminal_helper() {
        return code;
    }
    match cli::start() {
        cli::Start::Done(code) => code,
        start => {
            let (open, config, setup, rescue, preset) = match start {
                cli::Start::Fullscreen(open, preset) => (open, false, false, None, preset),
                cli::Start::Config => (None, true, false, None, None),
                cli::Start::Rescue(args, preset) => (None, false, false, Some(args), preset),
                _ => (None, false, true, None, None),
            };
            // 会连网（设置页单独起来的那一种不连，要测连接时当场起）：macOS 上先在后台读钥匙串（KC-1）。
            if !config {
                lm2_core::setup::keychain_prefetch();
            }
            let ran = lm2_ui::run(lm2_ui::Start {
                open,
                config,
                setup,
                rescue,
                preset,
                // 首次引导里「shell 集成」那一步：shell 集成请来的配置引导不出现这一步（2026-11-30 帮手一百零五）。
                shell: (!setup).then_some(cli::SHELL_STEP),
            });
            // 后台命令、MCP 服务跟着程序走：界面收尾时引擎已经整组停过（`lm2-ui/src/core/engine.rs`）；到了总期限没停完的不在
            // 这里接着等（终端已经还原了，人看到提示符回来，进程却还在），它们挂在看门的进程上，进程一没跟着没（2026-11-27
            // 帮手四十七）。
            match ran {
                Ok(code) => code,
                Err(e) => {
                    cli::fullscreen_failed(&e.to_string());
                    ExitCode::FAILURE
                }
            }
        }
    }
}

/// 这一次是不是长时间开着的入口（MC-4）：全屏界面（不带参数、只带 `-` 开头的选项）、`config`、`acp`、shell 集成的后台进程
/// （`shellhook worker`）。`ask`、`help`、`--version`、shell 集成别的小命令、几个内部的子进程一下就完，不值得多 `exec` 一次。
#[cfg(target_os = "macos")]
fn long_running() -> bool {
    let mut args = std::env::args_os().skip(1);
    let Some(first) = args.next() else {
        return true;
    };
    let first = first.to_string_lossy();
    if first.starts_with('-') {
        // `--version`、`--help` 一下就完；`-c`、`-s`、`--preset` 这些进全屏。
        return !std::env::args_os()
            .skip(1)
            .any(|a| matches!(a.to_str(), Some("-V" | "--version" | "-h" | "--help")));
    }
    match first.as_ref() {
        "config" | "acp" => true,
        "shellhook" => args.next().is_some_and(|a| a == "worker"),
        _ => false,
    }
}
