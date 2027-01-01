//! 一个服务有哪些工具：`tools/list` 列出来的，存在 `cache/mcp/<服务>.json`，一行 JSON。`tool list` 只看它，不起服务。
//!
//! `{"key":"…","about":"服务自带的说明","tools":[{"name":…,"description":…,"inputSchema":…}]}`。`key` 是怎么起它的那几样混成的数（[`super::conf::Spec::key`]），
//! 配置改了就对不上，不算数。写进去的只有这几格，别的不留。
use std::path::{Path, PathBuf};

use crate::base::fmt::{self, Arg::{N, S}, fill};
use crate::base::json::{self, Raw};
use crate::base::rpc::{item, kv};
use crate::base::split::lean;
use crate::base::disk;

/// 一个服务最多留几件工具，一件、合起来最多多少字节，说明最多多少个字。
const TOOLS: usize = 1000;
const ONE: usize = 64 << 10;
const ALL: usize = 4 << 20;
const SAID: usize = 2048;
/// 服务自带的说明最多多少个字。
pub const ABOUT: usize = 4000;

/// 正在列的：收下的几件写成的 JSON，有几件。
#[derive(Default)]
pub struct Pile {
    tools: Vec<u8>,
    n: usize,
    /// 名字，一行一个：重名的后一件不要。
    names: String,
}

/// `text` 的前 `most` 个字。
#[cold]
pub fn head(text: &str, most: usize) -> &str {
    text.char_indices().nth(most).map_or(text, #[cold] |(at, _)| &text[..at])
}

/// 字符串 `v` 解了转义；不是字符串的是空的。
#[cold]
pub fn text(v: Option<Raw>) -> String {
    let mut out = String::new();
    v.map(#[cold] |v| v.unescape_into(&mut out));
    out
}

/// 命令行上写的名字：字母、数字、`_-.` 以外的换成 `_`。
#[lean]
pub fn plain(name: &str) -> String {
    name.chars().map(#[cold] |c| if c.is_ascii_alphanumeric() || "_-.".contains(c) { c } else { '_' }).collect()
}

impl Pile {
    /// 收下一页。没有名字的、参数格式不是对象的不要；太大的、装不下的也不要。`strict` 是要抄进请求头的标记写错了的也不要，交回不要了哪几件、为什么，一行一件。
    #[lean]
    pub fn add(&mut self, page: Raw, strict: bool) -> String {
        let mut left = String::new();
        page.child("tools").unwrap_or(Raw("[]")).each(&mut #[cold] |t| {
            let (name, schema) = (text(t.child("name")), t.child("inputSchema").unwrap_or(Raw("")));
            let known = plain(&name);
            if name.is_empty() || !schema.is_object() || self.n >= TOOLS || self.names.lines().any(#[cold] |n| n == known) {
                return;
            }
            if let (true, Err(why)) = (strict, super::net::marks(schema)) {
                left += &fill("The tool % is left out: %\n", &[S(&known), S(&super::clean(&why))]);
                return;
            }
            let said = text(t.child("description"));
            let was = self.tools.len();
            item(&mut self.tools);
            kv(&mut self.tools, "name", &name);
            kv(&mut self.tools, "description", head(said.trim(), SAID));
            self.tools.extend_from_slice(b",\"inputSchema\":");
            // 一行一份：中间有换行的，只会是格式用的空白。
            self.tools.extend(schema.0.bytes().map(#[cold] |b| if b < b' ' { b' ' } else { b }));
            self.tools.push(b'}');
            if self.tools.len() - was > ONE || self.tools.len() > ALL {
                return self.tools.truncate(was);
            }
            self.n += 1;
            fmt::put(&mut self.names, &[&known, "\n"]);
        });
        left
    }

    #[cold]
    pub fn whole(&self, key: u64, about: &str) -> String {
        fill("{\"key\":\"%\",\"about\":\"@\",\"tools\":[%]}", &[N(key), S(head(about, ABOUT)), S(core::str::from_utf8(&self.tools).unwrap_or(""))])
    }
}

/// 服务 `name` 的目录放在哪，`cache` 是缓存目录。
#[cold]
pub fn file(cache: &Path, name: &str) -> PathBuf {
    cache.join("mcp").join([name, ".json"].concat())
}

/// 存下来；写不进的照常用，下一次再列。
#[cold]
pub fn save(cache: &Path, name: &str, whole: &str) {
    disk::replace(file(cache, name), [whole, "\n"].concat().into_bytes(), true);
}

/// 上次列出来的；没有的、写坏了的、配置改过的是 `None`。
#[lean]
pub fn load(cache: &Path, name: &str, key: u64) -> Option<String> {
    let text = std::fs::read_to_string(file(cache, name)).ok()?;
    let same = json::valid(&text) && json::get(&text, &["key"])?.0.trim_matches('"') == fill("%", &[N(key)]);
    same.then_some(text)
}

/// 目录 `whole` 里的每一件：命令行上的名字、那一件的原文。
#[lean]
pub fn each<'a>(whole: &'a str, f: &mut dyn FnMut(&str, Raw<'a>)) {
    json::get(whole, &["tools"]).unwrap_or(Raw("[]")).each(&mut #[cold] |t| f(&plain(&text(t.child("name"))), t));
}
