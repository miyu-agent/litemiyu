//! 没有终端的地方看、改预设：`_litemiyu/presets/…`（列出有哪几张的那一种在 `head/acp/phone/session.rs`），给手机应用和别的图形界面用。
//! 有哪几样、名称行不行、写进配置里是什么样子，都是画面用的那一份；这里只管拆参数、拼回答。属于 config 层，由 `config/rpc.rs` 交进来。

use super::*;
use crate::base::json::{Raw, esc};
use crate::base::rpc::{item, kn, kv};
use crate::config::rpc::{No, say as own, whole_file, word};
use crate::head::acp::jobs::Call;

pub type Done<T> = std::result::Result<T, No>;

const ASKED: &str = "_litemiyu/presets/tree\n_litemiyu/presets/create\n_litemiyu/presets/rename\n_litemiyu/presets/delete\n_litemiyu/presets/set\n_litemiyu/presets/all\n";

pub fn knows(method: &str) -> bool {
    table::index(ASKED, b'\n', method).is_some()
}

/// 办一句请求，回答接在 `out` 后面。
#[lean]
pub fn answer(c: &Conf, q: &Call, out: &mut Vec<u8>) -> Done<()> {
    whole_file(c)?;
    let (p, what) = (q.params, table::index(ASKED, b'\n', q.method).unwrap_or(0));
    if what == 1 {
        return create(c, p, out);
    }
    let name = word(p, "preset").ok_or_else(#[cold] || bad("preset"))?;
    let text = c.file("config.toml").unwrap_or_default();
    if !preset::names(&text).contains(&name) {
        let mut said = String::new();
        tx::NO_PRESET.put(&[S(&name)], &mut said);
        return Err(No::at("preset", "unknown_preset", said));
    }
    if preset::find(&name, &text).is_none() {
        return Err(broken());
    }
    if what > 0 && matches!(&*name, FULL | BARE) {
        return Err(No::at("preset", "built_in", if what == 3 { tx::NO_DELETE } else { tx::NO_EDIT_PRESET }.get().into()));
    }
    match what {
        2 => return rename(c, p, &name, out),
        3 => return drop_one(c, p, &name, out),
        4 => {
            let key = word(p, "feature").ok_or_else(#[cold] || bad("feature"))?;
            let page = page(c, &text, &name);
            let one = page.list.iter().find(#[cold] |x| x.key == key).ok_or_else(#[cold] || bad("feature"))?;
            let on = given(p, "on")?;
            // 已经没有了的一样，开着关着都是从名单里去掉。
            let new = one.group == GONE || one.on != on;
            if new {
                write(c, None, Change::One(&name, one))?;
            }
            sheet(&name, Some(new), out);
        }
        5 => {
            let list = page(c, &text, &name).list;
            let on = list.iter().any(#[cold] |x| x.group < GONE && !x.on);
            write(c, None, Change::All(&name, on, &list))?;
            sheet(&name, Some(true), out);
        }
        _ => sheet(&name, None, out),
    }
    Ok(())
}

/// 参数里 `field` 那一格不是该有的样子。
#[cold]
pub fn bad(field: &str) -> No {
    let mut said = String::new();
    own::BAD_VALUE.put(&[S(field)], &mut said);
    No::value(field, &said)
}

/// 参数里 `field` 那一格的真假。
#[cold]
pub fn given(p: Raw, field: &str) -> Done<bool> {
    match p.child(field).map(#[cold] |v| v.0) {
        Some("true") => Ok(true),
        Some("false") => Ok(false),
        _ => Err(bad(field)),
    }
}

/// 预设里有一行写坏了，说不清是哪一张的。
#[cold]
fn broken() -> No {
    No::at("config", "config_broken", say::BROKEN.get().into())
}

#[cold]
fn now() -> Conf {
    crate::config::read(None, String::new())
}

/// 改 `config.toml` 的哪里。写成一个类型，不各写一个闭包：一个闭包一张指针表，每个进程起来都要改写它。
pub enum Change<'a> {
    New(&'a str),
    Rename(&'a str, &'a str),
    Drop(&'a str),
    One(&'a str, &'a One),
    All(&'a str, bool, &'a [One]),
    /// 开关几个 `features.` 下面的键：头一个写关着的，后面的去掉。
    Keys(&'a [Option<String>], bool),
}

impl Change<'_> {
    #[lean]
    fn put(&self, was: &str) -> Option<String> {
        match *self {
            Change::New(name) => made(was, name),
            Change::Rename(name, to) => renamed(was, name, to),
            Change::Drop(name) => preset::dropped(was, name),
            Change::One(name, one) => flip(was, name, one),
            Change::All(name, on, list) => flip_all(was, name, on, list),
            Change::Keys(keys, on) => {
                let mut text = String::from(was);
                for (i, key) in keys.iter().flatten().enumerate() {
                    text = edit::set(&text, &["features.", key].concat(), if on || i > 0 { "" } else { "false" });
                }
                Some(text)
            }
        }
    }
}

/// 写进去，同画面那样写。改成、新建的名称是 `to`：收不收、写好以后读不读得回来，次序同画面里按下 `Enter`（[`App::preset_over`]）；合成一个函数，
/// `mi-config` 会大几十个字节。写不成的是别的程序刚改坏了、删了。
#[lean]
pub fn write(c: &Conf, to: Option<&str>, change: Change) -> Done<()> {
    let mut why = None;
    let wrote = file(c, "config.toml").and_then(#[cold] |f| {
        fsx::rewrite(&f, &mut #[cold] |was| {
            why = to.and_then(#[cold] |to| refused(to, was));
            if why.is_some() {
                return None;
            }
            let new = change.put(was).filter(#[cold] |new| to.is_none_or(#[cold] |to| preset::find(to, new).is_some()));
            why = new.is_none().then_some(say::BROKEN);
            new.filter(#[cold] |new| new != was)
        })
    });
    match why {
        // 画面上填不进换行、控制字符，说的是引号；这里填得进。
        Some(say::BAD_QUOTES) if to.is_some_and(#[cold] |to| to.contains(char::is_control)) => Err(wrong(say::BAD_NAME)),
        Some(why) => Err(wrong(why)),
        None => wrote.map_err(No::unsaved),
    }
}

/// 参数里的 `name`：没有给的是问，交回 `None`。
#[lean]
fn asked(p: Raw) -> Done<Option<String>> {
    match p.child("name").filter(#[cold] |v| v.0 != "null") {
        None => Ok(None),
        Some(_) => word(p, "name").map(#[cold] |n| Some(n.trim().to_owned())).ok_or_else(#[cold] || bad("name")),
    }
}

/// 名称收不下的是哪一种。
#[lean]
fn wrong(why: T) -> No {
    let reason = match why {
        say::BROKEN => return broken(),
        say::NEED_NAME => "name_empty",
        say::OWN_NAME => "name_built_in",
        say::TAKEN_NAME => "name_taken",
        _ => "name_bad",
    };
    No::at("name", reason, why.get().into())
}

/// 一张预设，同 `presets/list` 里的一项。
#[lean]
fn brief(c: &Conf, name: &str, out: &mut Vec<u8>) {
    out.extend_from_slice(b",\"preset\":{");
    kv(out, "id", name);
    kv(out, "name", words::preset(name));
    let yes = #[cold] |b: bool| S(if b { "true" } else { "false" });
    out.extend_from_slice(fmt::fill(",\"builtin\":%,\"default\":%}", &[yes(matches!(name, FULL | BARE)), yes(usual(c) == name)]).as_bytes());
}

/// 写好了以后的几格：说什么，和设置里「默认预设」那一项现在的样子。
#[lean]
fn wrote(c: &Conf, said: &str, out: &mut Vec<u8>) {
    kv(out, "said", said);
    out.extend_from_slice(b",\"setting\":");
    crate::config::rpc::usual(c, out);
    out.push(b'}');
}

#[lean]
fn create(c: &Conf, p: Raw, out: &mut Vec<u8>) -> Done<()> {
    let full = match p.child("base").filter(#[cold] |b| b.0 != "null").map(#[cold] |_| word(p, "base").unwrap_or_default()).as_deref() {
        None | Some(FULL) => true,
        Some(BARE) => false,
        _ => return Err(bad("base")),
    };
    let Some(to) = asked(p)? else {
        out.extend_from_slice(b"{\"created\":false,\"ask\":{");
        kv(out, "title", if full { say::NEW_PRESET.get() } else { own::NEW_BARE.get() });
        out.extend_from_slice(b"}}");
        return Ok(());
    };
    write(c, Some(&to), if full { Change::New(&to) } else { Change::All(&to, false, &[]) })?;
    let (c, mut said) = (now(), String::new());
    say::MADE.put(&[S(&to)], &mut said);
    out.extend_from_slice(b"{\"created\":true");
    brief(&c, &to, out);
    wrote(&c, &said, out);
    Ok(())
}

#[lean]
fn rename(c: &Conf, p: Raw, name: &str, out: &mut Vec<u8>) -> Done<()> {
    let Some(to) = asked(p)? else {
        out.extend_from_slice(b"{\"renamed\":false,\"ask\":{");
        kv(out, "title", say::PRESET_NAME.get());
        kv(out, "value", name);
        out.extend_from_slice(b"}}");
        return Ok(());
    };
    if to == name {
        out.extend_from_slice(b"{\"renamed\":false");
        brief(c, name, out);
        out.extend_from_slice(b",\"said\":null}");
        return Ok(());
    }
    write(c, Some(&to), Change::Rename(name, &to))?;
    let c = now();
    out.extend_from_slice(b"{\"renamed\":true");
    brief(&c, &to, out);
    wrote(&c, say::SAVED.get(), out);
    Ok(())
}

/// 问要不要删，或者就删。
#[lean]
fn drop_one(c: &Conf, p: Raw, name: &str, out: &mut Vec<u8>) -> Done<()> {
    let mut said = String::new();
    match p.child("how").filter(#[cold] |h| h.0 != "null").map(#[cold] |_| word(p, "how").unwrap_or_default()).as_deref() {
        None | Some("ask") => {
            say::DROP_PRESET.put(&[S(name)], &mut said);
            out.extend_from_slice(b"{\"deleted\":false,\"ask\":{");
            kv(out, "title", &said);
            kv(out, "text", say::DROP_KEEPS.get());
            // 画面上的按钮带着方括号。
            let [yes, no] = [say::DROP, say::CANCEL].map(#[cold] |t| S(t.get().trim_matches(['[', ']', ' '])));
            out.extend_from_slice(fmt::fill(",\"choices\":[\"@\",\"@\"]}}", &[yes, no]).as_bytes());
        }
        Some("now") => {
            write(c, None, Change::Drop(name))?;
            tx::DELETED.put(&[S(name)], &mut said);
            out.extend_from_slice(b"{\"deleted\":true");
            wrote(&now(), &said, out);
        }
        _ => return Err(bad("how")),
    }
    Ok(())
}

/// 配置 `text` 里叫 `name` 的那一张有哪几样。
#[lean]
fn page(c: &Conf, text: &str, name: &str) -> Page {
    let mut page = Page { skills: skills::known(c).0, ..Page::default() };
    page.read(text, name);
    page
}

/// 叫 `name` 的那一张整页，照文件现在的样子；改过的另说一句。
#[lean]
fn sheet(name: &str, changed: Option<bool>, out: &mut Vec<u8>) {
    let c = now();
    let text = c.file("config.toml").unwrap_or_default();
    let page = page(&c, &text, name);
    let yes = #[cold] |b: bool| S(if b { "true" } else { "false" });
    // 联网在工具页里整个关着的，这里开了也用不了。
    let offline = !crate::head::env::lit(&text, "web");
    out.push(b'{');
    if let Some(new) = changed {
        out.extend_from_slice(fmt::fill("\"changed\":%,\"said\":", &[yes(new)]).as_bytes());
        if new { esc(say::SAVED.get(), out) } else { out.extend_from_slice(b"null") }
    }
    let from = out.len();
    brief(&c, name, out);
    if changed.is_none() {
        // 前面没有别的格。
        out.remove(from);
    }
    out.extend_from_slice(b",\"groups\":[");
    for g in 0..=GONE {
        let (all, on) = page.list.iter().filter(#[cold] |x| x.group == g).fold((0, 0), #[cold] |n, x| (n.0 + 1, n.1 + x.on as u64));
        if all == 0 {
            continue;
        }
        item(out);
        kn(out, "group", g as u64);
        match GROUPS.get(g) {
            Some(title) => kv(out, "title", title.get()),
            None => out.extend_from_slice(b",\"title\":null"),
        }
        kn(out, "on", on);
        kn(out, "total", all);
        out.extend_from_slice(b",\"empty\":null}");
    }
    out.extend_from_slice(b"],\"features\":[");
    for x in &page.list {
        let (gone, shut) = (x.group == GONE, x.shut || x.key == "web" && offline);
        item(out);
        kv(out, "id", &x.key);
        kv(out, "name", x.key.strip_prefix(SKILL).or_else(#[cold] || x.key.strip_prefix(SERVER)).unwrap_or(&x.key));
        kv(out, "label", x.name());
        kn(out, "group", x.group as u64);
        out.extend_from_slice(fmt::fill(",\"on\":%,\"globalOff\":%,\"missing\":%", &[yes(x.on), yes(shut), yes(gone)]).as_bytes());
        // 同画面：后面写的那一句，开着的用警示色。
        let note = if x.group == TOOLS { own::TOOL_OFF.get() } else { x.note() };
        if gone || shut { kv(out, "note", note) } else { out.extend_from_slice(b",\"note\":null") }
        out.extend_from_slice(fmt::fill(",\"warn\":%}", &[yes(gone || shut && x.on)]).as_bytes());
    }
    let form = "],\"words\":{\"nameRow\":\"@\",\"toggleAll\":\"@\"}}";
    out.extend_from_slice(fmt::fill(form, &[S(say::PRESET_NAME.get()), S(own::TOGGLE_ALL.get())]).as_bytes());
}
