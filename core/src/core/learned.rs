//! 用出来的事，记在状态目录的 `models/learned.json` 里，下一次运行也照它：
//!
//! - 窗口：对方报太长时写着的上限（见 [`super::fault::limit`]）。配置里写了的照配置，没有写的，它比模型目录先算。
//! - 不收图：哪里都没有写看不看得了图的模型，去掉图才收下请求（见 [`super::Core::strip`]）。配置、资料里写了的照写的。
//!
//! 窗口的格式和旧版的一样；不收图是后来加的，旧版不认它，再学到这个模型的窗口时会丢掉，下次再试一回：
//! `{"<供应商>/<模型>":{"window":{"value":40000},"inputs":{"value":["text"],"base_url":"https://…"}}}`。记着地址：同一个编号换了地址，就是另一家了。
//!
//! 坏了的文件当没有。写不进去的不管：下次再学。
//!
//! 小得离谱的窗口（[`LEAST`]）也当没有，学到对的就盖掉：旧版早先会把中转站临时转给别的模型时报的窗口也记下来。

use crate::base::split::lean;
use std::path::PathBuf;

use super::conf::Conf;
use super::route::Route;
use crate::base::opt::split;
use crate::base::split::boot;
use crate::base::{disk, fmt, fsx, json};

/// 能对话的模型，窗口几乎没有比它还小的。
const LEAST: u64 = 4_000;

#[boot]
fn path(c: &Conf) -> Option<PathBuf> {
    // 状态目录和缓存目录挨着。
    Some(c.cache.parent()?.join("state/models/learned.json"))
}

/// `model`（`供应商/模型`）学到的窗口，没有的是 0；和它在哪个地址上不收图（见 [`place`]），没有记过的是空的。
#[boot]
pub fn known(c: &Conf, model: &str) -> (u32, String) {
    let text = path(c).and_then(|p| std::fs::read_to_string(p).ok()).unwrap_or_default();
    let window = json::get(&text, &[model, "window", "value"]).and_then(|v| v.as_u64()).filter(|&n| n >= LEAST);
    let blind = json::get(&text, &[model, "inputs", "base_url"]).and_then(|v| v.as_str_raw());
    (window.unwrap_or(0).min(u32::MAX as u64) as u32, blind.unwrap_or("").into())
}

/// 地址 `url` 记成什么：问号后面的不要，有的把密钥写在那里。
#[boot]
#[inline(never)]
pub fn place(url: &str) -> &str {
    split(url, '?').map_or(url, |x| x.0)
}

/// 对方说 `model` 的窗口只有 `n`：记下来。已经记着更小的不动，小得离谱的不记。
#[lean]
pub fn learn(c: &Conf, model: &str, n: u64) {
    if n >= LEAST {
        let mut new = String::from("{\"value\":");
        fmt::num(n, &mut new);
        note(c, model, "window", new + "}", n);
    }
}

/// `route` 去掉图才收下请求：记下来。没有供应商的（临时换了地址）只在这一次运行里算数。
#[lean]
pub fn blind(c: &Conf, route: &Route) {
    if !route.id().is_empty() {
        let mut new = b"{\"value\":[\"text\"],\"base_url\":".to_vec();
        json::esc(place(&route.url), &mut new);
        new.push(b'}');
        note(c, &route.model, "inputs", String::from_utf8(new).unwrap_or_default(), 0);
    }
}

/// `model` 的 `name` 这一样记成 `new`，它的别的几样、别的模型的原样留着。`n` 不是 0 的，已经记着的不比它大就不动。应急模式什么都不往硬盘上写。
#[lean]
fn note(c: &Conf, model: &str, name: &'static str, new: String, n: u64) {
    let Some(path) = path(c).filter(#[cold] |_| !c.rescue) else { return };
    let mut key = Vec::new();
    json::esc_inner(model, &mut key);
    disk::task(Box::new(#[cold] move || {
        let _ = fsx::rewrite(&path, &mut #[cold] |was| {
            let (key, mut out, mut own, mut known) = (core::str::from_utf8(&key).unwrap_or(""), String::from("{"), String::new(), false);
            if let Some(all) = json::root(was) {
                all.fields(&mut #[cold] |k, v| {
                    if k != key {
                        return fmt::put(&mut out, &["\"", k, "\":", v.0, ","]);
                    }
                    v.fields(&mut #[cold] |k, v| {
                        if k != name {
                            fmt::put(&mut own, &["\"", k, "\":", v.0, ","]);
                        } else {
                            known = v.0 == new || v.child("value").and_then(#[cold] |w| w.as_u64()).is_some_and(#[cold] |w| (LEAST..=n).contains(&w));
                        }
                    });
                });
            }
            fmt::put(&mut out, &["\"", key, "\":{", &own, "\"", name, "\":", &new, "}}"]);
            (!known).then_some(out)
        });
    }));
}

#[cfg(test)]
#[path = "learned_tests.rs"]
mod tests;
