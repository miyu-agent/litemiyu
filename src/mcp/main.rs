//! 帮手 `mi-mcp`：替 `mi` 起 MCP 服务、和它们说话。和 `mi` 用同一份源文件，各编各的：那几层里它用不到的东西不算错。
// 见 mi 的 main.rs
#![feature(stmt_expr_attributes)]
#![feature(macro_attr)]
use yujian::front::{base, core, net};
#[allow(dead_code)]
#[macro_use]
#[path = "../head/mod.rs"]
mod head;
#[path = "mod.rs"]
mod mcp;

// 见 mi 的 main.rs
const NAME: &str = concat!(own!(), "-mcp");
// 见 mi 的 main.rs
const EDITS_FILE: bool = false;
// 见 mi 的 main.rs。服务说的一句可能有几十 MB，用完了系统的分配器也不还。
#[cfg(any(target_os = "macos", target_os = "android"))]
#[global_allocator]
static HEAP: base::heap::Heap = head::heap::new();

fn main() {
    // 在看门以前：看门的那一份等着时也只占几片。
    base::split::thin();
    if base::guard::attend(mcp::GUARD) {
        return;
    }
    head::env::renamed();
    let list: Vec<String> = std::env::args_os().skip(1).map(|a| a.to_string_lossy().into_owned()).collect();
    std::process::exit(mcp::run(&list));
}
