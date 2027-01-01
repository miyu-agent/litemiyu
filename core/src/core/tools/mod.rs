//! 原生工具（`shell`、`view`、`schedule_wakeup`）和它们共用的参数检查。

use crate::base::split::lean;
use std::path::Path;

use crate::base::{fmt, fsx};
pub use crate::base::fmt::{Arg, fill};
use crate::base::json::{self, Raw};

use super::conf::Conf;

mod danger;
#[cfg(feature = "agent")]
pub mod kit;
#[cfg(any(target_os = "android", test, feature = "testing", phone))]
pub mod linux;
pub mod shell;
pub mod view;
pub mod wakeup;

pub struct Image {
    /// 存着的那一份的名字，见 [`super::pics`]；没有存的是空的。
    pub blob: String,
    pub path: String,
    pub mime: &'static str,
    pub size: u64,
    pub width: u32,
    pub height: u32,
}

/// 一次调用的结果。
pub struct Done {
    pub ok: bool,
    pub output: String,
    pub image: Option<Image>,
}

pub enum Outcome {
    Done(Done),
    /// 看得了的图，还没有存。
    Picture(Box<(Image, std::fs::File)>),
    /// shell 起来了，等事件循环里的输出和退出。
    Running(Box<shell::Shell>),
}

pub struct Ctx<'a> {
    pub cwd: &'a Path,
    pub vision: bool,
    pub model: &'a str,
    pub effort: &'a str,
    /// 会话目录（命令的环境变量里也有，见 `prompt` 的 `word::DIR`）。不留在硬盘上的会话是空的：照样设，外面那个会话的不能漏进来。
    pub dir: &'a Path,
    pub prog: &'a shell::Prog,
    /// 名字里带着哪些词的环境变量也不交给命令，用空格隔开。
    pub hide: &'a str,
    /// 能不能在后台跑命令。
    pub background: bool,
    pub env: Option<fsx::Var>,
    /// 数据、配置放在哪里，见 [`danger`]：AI 要运行的命令先看一遍，最危险的几种不运行。人自己运行的是 `None`，不看。
    pub own: Option<&'a Conf>,
    /// 告诉过模型的本机那一句，见 [`linux`]。
    #[cfg(any(target_os = "android", test, feature = "testing", phone))]
    pub machine: &'a str,
}

pub fn failed(output: String) -> Outcome {
    Outcome::Done(Done { ok: false, output, image: None })
}

pub fn not_an_object(name: &str) -> Outcome {
    failed(say(&["The arguments for \"", name, "\" are not a JSON object."]))
}

/// 几段字接起来。
pub fn join(parts: &[&str]) -> String {
    let mut s = String::new();
    fmt::put(&mut s, parts);
    s
}

/// 拼一句：几段字接起来，补上行尾的换行。
#[cold]
pub fn say(parts: &[&str]) -> String {
    let mut s = join(parts);
    s.push('\n');
    s
}

#[cold]
#[inline(never)]
fn bad_args(error: &[&str]) -> Outcome {
    let mut s = String::from("Bad arguments: ");
    for p in error {
        s.push_str(p);
    }
    s.push_str(".\n");
    failed(s)
}

/// 「got …」那半句：给的值是什么。
#[cold]
#[inline(never)]
fn got(v: Raw) -> String {
    let mut s = String::new();
    match v.0.as_bytes().first() {
        Some(b'"') => {
            let mut text = String::new();
            v.unescape_into(&mut text);
            s.push_str("the string `");
            for (n, c) in text.chars().enumerate() {
                if n == 40 {
                    s.push('…');
                    break;
                }
                s.push(c);
            }
            s.push('`');
        }
        Some(b'[') => s.push_str("an array"),
        Some(b'{') => s.push_str("an object"),
        Some(b't' | b'f' | b'n') => {
            s.push('`');
            s.push_str(v.0);
            s.push('`');
        }
        _ => {
            s.push_str("the number `");
            s.push_str(v.0);
            s.push('`');
        }
    }
    s
}

/// 交给模型的一块里的内容接到 `out` 后面：里面提前写出的收尾标签 `close`（不分大小写）从 `</x` 中和成 `<\/x`，模型不会
/// 把它当成这一块的结尾。
#[cold]
pub fn defuse(text: &str, close: &str, out: &mut String) {
    let at = out.len();
    out.push_str(text);
    soften(out, at, close);
}

/// 同 [`defuse`]，已经在 `out` 里的，从第 `at` 个字节起就地改。
#[lean]
pub fn soften(out: &mut String, mut at: usize, close: &str) {
    while let Some(i) = out.as_bytes()[at..].windows(close.len()).position(|b| b.eq_ignore_ascii_case(close.as_bytes())) {
        at += i + 1;
        out.insert(at, '\\');
    }
}

/// 必填的字符串参数 `name` 的原文（引号里面，还转义着）；`found` 是在参数里找到的值。没有、类型不对的交回报错的结果。
fn need_str<'a>(found: Option<Raw<'a>>, name: &str) -> Result<&'a str, Outcome> {
    match found {
        None => Err(bad_args(&["`", name, "` is required"])),
        Some(v) => v.as_str_raw().ok_or_else(|| bad_args(&["`", name, "` takes a string; got ", &got(v)])),
    }
}

/// 参数原文整理成一个 JSON 对象：空白的当 `{}`；不是对象的是 `None`。
pub fn object(args: &str) -> Option<Raw<'_>> {
    let args = args.trim();
    if args.is_empty() {
        return Some(Raw("{}"));
    }
    // 整段恰好是这一个值（后面没有别的东西）。
    json::root(args).filter(|r| r.is_object() && r.0.len() == args.len())
}

/// 界面上的显示名称：参数里的 `description`，没有就是空的。
pub fn title(args: &str, out: &mut String) {
    out.clear();
    if let Some(d) = object(args).and_then(|a| a.child("description")) {
        d.unescape_into(out);
    }
}

/// 开始一次调用。`view` 当场做完，`shell` 交回跑着的命令。参数整个交过来：`shell` 的命令就在它里面原地用，
/// 不另拷一份。
#[inline(never)] // 内联进调用它的那一处，平常的代码大 1 kB
pub fn start(name: &str, args: String, ctx: &Ctx) -> Outcome {
    match name {
        "shell" => shell::start(args, ctx),
        "view" => object(&args).map_or_else(|| not_an_object(name), |a| view::run(a, ctx)),
        _ => unknown(name),
    }
}

pub fn unknown(name: &str) -> Outcome {
    failed(say(&["There is no tool named \"", name, "\"."]))
}

#[cfg(test)]
#[path = "tests.rs"]
mod tests;
