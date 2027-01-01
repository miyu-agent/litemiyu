//! 没有终端的地方看、开关技能和随应用带的工具：`_litemiyu/skills/…`、`_litemiyu/tools/…`，给手机应用和别的图形界面用。有哪几个、算不算开着，
//! 都是「技能」页、`tool` 命令用的那一份；写进配置里的样子同配置程序：打开就是删掉关着它的那一行。属于 config 层，由 `config/rpc.rs` 交进来。

use super::*;
use crate::base::json::{Raw, esc};
use crate::base::rpc::{item, kv};
use crate::config::presets::rpc::{Change, Done, bad, given, write};
use crate::config::rpc::{No, say as own, whole_file, word};
use crate::head::acp::jobs::Call;
use crate::head::tool;

const ASKED: &str = "_litemiyu/skills/list\n_litemiyu/skills/set\n_litemiyu/tools/list\n_litemiyu/tools/set\n";

pub fn knows(method: &str) -> bool {
    table::index(ASKED, b'\n', method).is_some()
}

/// 办一句请求，回答接在 `out` 后面。
#[lean]
pub fn answer(c: &Conf, q: &Call, out: &mut Vec<u8>) -> Done<()> {
    let show = if q.method.contains("/tools/") { tools } else { all };
    let kind = if q.method.contains("/tools/") { "tool" } else { "skill" };
    if q.method.ends_with("/list") {
        out.extend_from_slice(fmt::fill("{\"%s\":[", &[S(kind)]).as_bytes());
        show(c, None, out);
        out.push(b']');
        if kind == "skill" {
            out.extend_from_slice(b",\"broken\":[");
            // 同名的有另一个可用，也写在里面，同「技能」页。
            for (i, why) in known(c).1.iter().enumerate() {
                if i > 0 {
                    out.push(b',');
                }
                esc(why, out);
            }
            out.push(b']');
        }
        out.push(b'}');
        return Ok(());
    }
    let p: Raw = q.params;
    let name = word(p, "name").ok_or_else(#[cold] || bad("name"))?;
    let on = given(p, "on")?;
    whole_file(c)?;
    let from = out.len();
    out.extend_from_slice(fmt::fill("{\"%\":", &[S(kind)]).as_bytes());
    let blank = out.len();
    show(c, Some(&name), out);
    if out.len() == blank {
        let (reason, said) = if kind == "tool" { ("unknown_tool", own::NO_TOOL) } else { ("unknown_skill", own::NO_SKILL) };
        return Err(No::at("name", reason, said.get().into()));
    }
    // 随应用带的工具有的从前是技能，那时写下的一行一起去掉。
    let keys = [if kind == "tool" { edit::word(&name) } else { None }, edit::word(&[SKILL, &name].concat())];
    // 两种引号都有的写不成键名。
    if keys[1].is_none() {
        return Err(bad("name"));
    }
    write(c, None, Change::Keys(&keys, on))?;
    // 照文件现在的样子。
    out.truncate(from);
    out.extend_from_slice(fmt::fill("{\"%\":", &[S(kind)]).as_bytes());
    show(&crate::config::read(None, String::new()), Some(&name), out);
    out.push(b'}');
    Ok(())
}

/// 一项接到 `out` 后面。
#[lean]
fn one(name: &str, shown: &str, summary: &str, source: &str, on: bool, out: &mut Vec<u8>) {
    item(out);
    let more = if source.is_empty() { &[][..] } else { &[("source", source)] };
    for (key, val) in [("name", name), ("shown", shown), ("summary", summary)].iter().chain(more) {
        kv(out, key, val);
    }
    out.extend_from_slice(if on { b",\"on\":true}" } else { b",\"on\":false}" });
}

/// 用得了的技能，给了 `only` 的只要叫这个名字的。
#[lean]
fn all(c: &Conf, only: Option<&str>, out: &mut Vec<u8>) {
    for x in skills::shown(c, say::lang()) {
        let k = x.skill;
        if k.bad.is_none() && only.is_none_or(#[cold] |only| only == k.name) {
            let source = if k.path.as_os_str().is_empty() { "builtin" } else if k.path.starts_with(c.cache.join("skills")) { "bundled" } else { "user" };
            one(&k.name, &x.title, text::one_line(&k.about, &mut String::new()), source, x.on, out);
        }
    }
}

/// 随应用带的工具，同 [`all`]。
#[lean]
fn tools(c: &Conf, only: Option<&str>, out: &mut Vec<u8>) {
    let text = c.file("config.toml").unwrap_or_default();
    for name in tool::bundled().iter().filter(#[cold] |n| only.is_none_or(#[cold] |only| only == **n)) {
        let (shown, summary) = if name == "web" { (say::WEB.get(), say::WEB_IS.get()) } else { (&**name, "") };
        one(name, shown, summary, "", env::lit(&text, name), out);
    }
}
