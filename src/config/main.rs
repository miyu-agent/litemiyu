//! 配置程序 `mi-config`。和 `mi` 用同一份源文件，各编各的：那几层里它用不到的东西不算错。
// 见 mi 的 main.rs
#![feature(stmt_expr_attributes)]
#![feature(macro_attr)]
use yujian::front::{base, core, net};
#[allow(dead_code)]
#[macro_use]
#[path = "../head/mod.rs"]
mod head;
#[path = "mod.rs"]
mod config;

// 见 mi 的 main.rs
const NAME: &str = concat!(own!(), "-config");
// 见 mi 的 main.rs
const EDITS_FILE: bool = true;
// 见 mi 的 main.rs。这个程序用系统的分配器，这一份一直是空的：`head` 里叫它的几处照样编得过。
#[cfg(any(target_os = "macos", target_os = "android"))]
static HEAP: base::heap::Heap = head::heap::new();

fn main() {
    base::split::seldom();
    head::env::renamed();
    // 表单里填的密钥在内存里。从 `mi` 里打开的也不靠它设好：它平常不设。
    base::sys::no_dump();
    head::tui::term::catch(base::sys::OWN);
    head::tui::tx::follow_system();
    let list: Vec<String> = std::env::args_os().skip(1).map(|a| a.to_string_lossy().into_owned()).collect();
    if let [a] = &list[..] && a == "--rpc" {
        std::process::exit(config::rpc::serve());
    }
    std::process::exit(if list.first().is_some_and(|a| a == "shellhook") { config::shell::run(&list[1..]) } else { config::run(&list) });
}
