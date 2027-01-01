//! 交给核心的名字，和 `env.rs`、`tool.rs` 里写的名字：核心的测试把这两个文件编进自己的测试程序，那里换一个名字（`core/src/lib.rs`）。

use crate::core::words;

/// `own!()` 是命令的名字，`own!("KEY")` 是环境变量的名字。这几个都写成宏：拼进一句话里的也是编译时拼好的。
macro_rules! own {
    () => { "mi" };
    ($var:literal) => { concat!("MI_AGENT_", $var) };
}

/// 目录的名字（`~/.mi-agent`、`share/mi-agent`），也是写进别人的文件、报给别的程序，凭它认出是这个程序的那个名字：`mi` 只有两个字母，别人也会用。
macro_rules! home {
    () => { "mi-agent" };
}

/// 给人和模型看的名字。
macro_rules! title {
    () => { "mi" };
}

/// 2026.12.3 和更早的版本用的名字，写法同 `own!`：找它留下的东西，认旧的环境变量、旧的命令。
macro_rules! was {
    () => { "litemiyu" };
    ($var:literal) => { concat!("LITEMIYU_", $var) };
}

/// 交给核心的那几句，见 `prompt` 的 `words`。
pub const WORDS: &str = words!(own!(""), title!(), home!(), env!("CARGO_PKG_VERSION"), concat!(" Executables in .", home!(), "/tools/ are tools too."), was!(""));

/// 自带的一个技能，教 AI 怎样写技能；`{skills}` 由核心换成用户放技能的文件夹。
pub const SKILL: &str = include_str!("skill-creator.md");

/// 有的测试不读配置就开会话（见 [`super::env::host`]），名字没有人交给核心：起来时先交好。
#[cfg(test)]
#[used]
#[crate::base::split::section(".init_array")]
static NAMED: extern "C" fn() = {
    extern "C" fn named() {
        crate::core::name(WORDS);
    }
    named
};

#[cfg(test)]
#[path = "own_tests.rs"]
mod tests;
