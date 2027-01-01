//! 程序 mi：只做参数分派。
//!
//! 注释里的「旧版」都是 2026.12.3 及更早的版本，这个程序是接着它重写的；写着的文件名、函数名是它的源码里的。
#![feature(stmt_expr_attributes)] // 闭包前面的 `#[cold]` 要它
#![feature(macro_attr)] // `#[boot]` 要它，见 `base/split.rs`
use yujian::front::{base, core};
#[cfg(test)]
use yujian::{front::net, testkit};
// 在另外两层前面：名字的几个宏（`head/own.rs`）写在它里面，后面的才用得到。
#[macro_use]
mod head;
// 平常只有 `mi-config` 用它，测试由这个程序带着跑。手机上没有终端，应用从 `mi acp` 改配置，规则用的是它的那一份；`phone` 是在
// 电脑上编出手机那一份的开关，见 `DESIGN.md`。
#[cfg(any(target_os = "android", test, phone))]
#[allow(dead_code)]
#[path = "config/mod.rs"]
mod config;
// 帮手是另一个程序，它的测试由这个程序带着跑。
#[cfg(test)]
mod mcp;

/// 改配置的几种请求交给谁办，见 [`head::acp::jobs::More`]；没有的转给旁边的配置程序。
#[cfg(any(target_os = "android", test, phone))]
const MORE: Option<head::acp::jobs::More> = Some(config::rpc::answer);
#[cfg(not(any(target_os = "android", test, phone)))]
const MORE: Option<head::acp::jobs::More> = None;

/// 测试里把自己当成配置程序起来。
#[cfg(test)]
const RPC: fn() -> i32 = config::rpc::serve;

/// 这个程序叫什么，写在崩溃记录里。
const NAME: &str = own!();

/// 输入框里写的是不是一个文件：是的（配置程序）制表符照原样留着，没有输入历史；这里不是，制表符换成空格，发给 AI 的就是空格。
const EDITS_FILE: bool = false;

/// macOS、Android 上不用系统的分配器，见 `head/heap.rs`。
#[cfg(any(target_os = "macos", target_os = "android"))]
#[global_allocator]
static HEAP: base::heap::Heap = head::heap::new();

use base::split::{boot, lean};
use head::line::{self, die, leave};
use head::tui::tx;

/// 隐藏的子命令 `--md <文件> <宽度>`：把一份 Markdown 排成纯文本印出来，验收排版用。
#[lean]
fn md(args: &[String]) -> ! {
    let [path, width] = args else { line::bad(tx::NO_VALUE, "--md") };
    let Ok(src) = std::fs::read_to_string(path) else { die(&[tx::UNREADABLE.get(), path]) };
    let (mut lines, mut out) = (Vec::new(), Vec::new());
    head::tui::md::layout(&src, base::fmt::parse_u64(width).unwrap_or(80).min(u16::MAX as u64) as u16, &mut lines);
    for l in &lines {
        out.extend_from_slice(l.text.as_bytes());
        out.push(b'\n');
    }
    base::sys::write_all(base::sys::STDOUT, &out);
    leave(0, &[])
}

#[boot]
fn main() {
    if base::guard::attend(head::env::GUARD) {
        return;
    }
    base::split::seldom();
    head::env::renamed();
    // 后台起的程序里 SIGQUIT 常常是忽略着的，不去动它。
    head::tui::term::catch(base::sys::OWN);
    tx::follow_system();
    // 不是 UTF-8 的字节换成 `\u{fffd}`，和标准输入一样。
    let mut list: Vec<String> = std::env::args_os().skip(1).map(|a| a.to_string_lossy().into_owned()).collect();
    // 改配置要上网时另起的一份，见 `head/acp/jobs.rs`：主程序被系统强行结束的，它也跟着没。没有网络超时，不然可能一直等着。
    if list.first().is_some_and(|a| a.as_bytes() == head::acp::jobs::HELD.to_bytes()) {
        base::sys::hang_up_with_parent(None);
        // 在上一句以前就没了的，收不到信号：接着标准输出的管道已经没有人读。
        if base::sys::ready(base::sys::STDOUT, false, 0) > 0 {
            return;
        }
        list.remove(0);
    }
    // `mi help ask` 就是 `mi ask --help`。
    if list.first().is_some_and(|a| a == "help") {
        list.remove(0);
        list.push("--help".into());
    }
    if list.first().is_some_and(|a| a == "tool") {
        head::tool::run(&list[1..]);
    }
    if list.first().is_some_and(|a| a == "--md") {
        md(&list[1..]);
    }
    if let [a, rest @ ..] = &list[..] && a == "reload" {
        line::reload(rest);
    }
    if let [a, rest @ ..] = &list[..] && a == "acp" {
        head::acp::run(rest, MORE);
    }
    if let [a, id] = &list[..] {
        match &**a {
            "--models" => line::models(id),
            "--vendors" => line::vendors(id),
            a if a.as_bytes() == head::env::WAKE.to_bytes() => head::wake::run(id),
            _ => {}
        }
    }
    // 多数时候什么都不写。
    let args = match list.first() {
        None => line::Args::default(),
        Some(a) if a == "shellhook" => head::shell::run(&list[1..]),
        Some(a) if a == "config" => head::shell::configure("", &list[1..]),
        Some(a) if a == "mcp" => head::shell::servers(&list),
        _ => line::args(&list),
    };
    if args.ask {
        line::ask(args);
    }
    let Ok(cwd) = std::env::current_dir() else { leave(1, &[tx::NO_CWD.get()]) };
    // 全屏界面（标准输入输出得是终端）。
    if let Err(e) = head::tui::app::run(&args, &cwd) {
        die(&[&head::tui::words::told(e)]);
    }
    leave(0, &[])
}
