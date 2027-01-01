//! 图形界面改配置：`_litemiyu/settings/…`、`_litemiyu/prompt/…` 四种请求；供应商和模型的在 `providers/rpc.rs`。有哪几项、值怎么检查、怎么写进文件，
//! 都用配置程序的那一份，这里只管拆参数、拼回答。属于 config 层。电脑上由 `mi acp` 起 `mi-config --rpc` 转过来，见 [`serve`]；手机上没有
//! 配置程序，由 `main.rs` 交给 `mi acp`。测试在 `head/acp/settings_tests.rs`，像图形界面那样从标准输入问。
//!
//! 每一句请求都重新读一遍文件：别的程序刚改过的也看得到，语言照这一刻的 `ui.language`。

use super::*;
use crate::base::json::Raw;
use crate::base::opt::{Bad, Why};
use crate::base::rpc::{self, item, kn, kv};
use crate::head::acp::jobs::{Call, Next, Ran};

pub mod say;

const LIST: &str = "_litemiyu/settings/list";
const SET: &str = "_litemiyu/settings/set";
const PROMPT: &str = "_litemiyu/prompt/get";
const SET_PROMPT: &str = "_litemiyu/prompt/set";
const METHODS: &str = "_litemiyu/settings/list\n_litemiyu/settings/set\n_litemiyu/prompt/get\n_litemiyu/prompt/set\n";

/// 从这里改得了的几项，各自后面是应用照着归组的编号，旧版有的照旧版。终端界面的几项里只有共享输入历史在，外观、按键、首页的不在。写成一段字：指针表每个进程起来都要改写。
const OPEN: &str = "ui.language display sessions.default new_session compaction.line compaction jobs.max_running sessions profile.name profile profile.preferred_reply_language profile profile.about profile tui.history_shared display tool.block_dangerous tools skills.agents_dir skills ";

/// 不照办的原因：错误码、`data`、给人看的话。
pub struct No(i32, String, String);

impl No {
    /// 参数里 `field` 那一格不收，`reason` 是代号。
    #[cold]
    #[inline(never)]
    pub fn at(field: &str, reason: &str, said: String) -> No {
        No(rpc::PARAMS, fmt::fill("{\"field\":\"%\",\"reason\":\"%\"}", &[S(field), S(reason)]), said)
    }

    /// 值不对：`said` 是那一格应当是什么。
    #[cold]
    pub fn value(field: &str, said: &str) -> No {
        No::at(field, "bad_value", said.trim_start().into())
    }

    /// 没有写成文件。
    #[cold]
    pub fn unsaved(e: Error) -> No {
        No(rpc::INTERNAL, String::from("{\"reason\":\"internal\"}"), why(super::say::NOT_SAVED, &e))
    }

    /// 没有取到：`data` 见 `providers/rpc.rs`。
    #[cold]
    pub fn away(data: String, said: String) -> No {
        No(-32050, data, said)
    }
}

/// 办一句请求，回答接在 `out` 后面。
#[lean]
pub fn answer(q: Call, out: &mut Vec<u8>) -> Next {
    let (id, p) = (q.id, q.params);
    if table::index(METHODS, b'\n', q.method).is_none() && !providers::rpc::knows(q.method) && !presets::rpc::knows(q.method) && !skills::rpc::knows(q.method) {
        return Next::No;
    }
    let c = read(None, String::new());
    // 直接接在 `out` 后面，没有办成的退回来：提示词可能很长，不另存一份。
    let from = out.len();
    rpc::reply(id, out);
    let done = match q.method {
        LIST => {
            list(&c, out);
            Ok(None)
        }
        SET => set(&c, p, out).map(|()| None),
        PROMPT => {
            prompt_of(&c, out);
            Ok(None)
        }
        SET_PROMPT => set_prompt(&c, p, out).map(|()| None),
        m if presets::rpc::knows(m) => presets::rpc::answer(&c, &q, out).map(|()| None),
        m if skills::rpc::knows(m) => skills::rpc::answer(&c, &q, out).map(|()| None),
        _ => providers::rpc::answer(&c, &q, out),
    };
    match done {
        Ok(None) => {
            out.extend_from_slice(b"}\n");
            return Next::Done;
        }
        Ok(Some((args, params))) => {
            out.truncate(from);
            return Next::Run(args, params);
        }
        Err(No(code, data, said)) => {
            out.truncate(from);
            rpc::fault(id, code, &said, &data, out);
        }
    }
    Next::Done
}

/// `mi-config --rpc`：替 `mi acp` 办上面的几种请求，一行一句，写法见 `head/acp/clerk.rs`。连接在标准输出上，断了就退出。
#[lean]
pub fn serve() -> i32 {
    // 少了模型、密钥时只说少什么，同手机上。
    words::SETTINGS.store(3, std::sync::atomic::Ordering::Relaxed);
    let line = sys::STDOUT;
    let mut lines = rpc::Lines::new(0);
    let mut out = Vec::from(concat!("{\"version\":\"", env!("CARGO_PKG_VERSION"), "\"}\n"));
    while sys::write_all(line, &out) == 0 && lines.fill(line) {
        out.clear();
        while let Some(got) = lines.line() {
            if let Ok(l) = got {
                hear(&l, &mut out);
            }
        }
    }
    0
}

/// 一句请求，回答接在 `out` 后面；不是请求的不答。
#[lean]
fn hear(line: &str, out: &mut Vec<u8>) {
    let Ok(c) = rpc::read(line) else { return };
    let (mut args, mut said) = (Vec::new(), String::new());
    let ran = crate::base::json::get(line, &["ran"]);
    if let Some(ran) = ran {
        let list = ran.child("args").unwrap_or(Raw("[]"));
        while let Some(a) = word(list, &fmt::fill("%", &[N(args.len() as u64)])) {
            args.push(std::ffi::CString::new(a).unwrap_or_default());
        }
        said = word(ran, "said").unwrap_or_default();
    }
    let ran = ran.map(|r| Ran { args: &args, code: r.child("code").and_then(|c| c.as_u64()).map(|c| c as i32), said: &said });
    match answer(Call { id: c.id, method: &c.method, params: c.params, ran }, out) {
        Next::No => rpc::fault(c.id, rpc::NO_METHOD, "Method not found", "", out),
        Next::Done => {}
        Next::Run(args, params) => {
            out.extend_from_slice(b"{\"run\":[");
            for (i, a) in args.iter().enumerate() {
                out.extend_from_slice(if i > 0 { b"," } else { b"" });
                crate::base::json::esc(&a.to_string_lossy(), out);
            }
            out.extend_from_slice(fmt::fill("],\"params\":%}\n", &[S(&params)]).as_bytes());
        }
    }
}

/// 整份配置读不出来的不写。
#[cold]
pub fn whole_file(c: &Conf) -> std::result::Result<(), No> {
    broken(c).map_or(Ok(()), |why| Err(No::at("config", "config_broken", why)))
}

/// 整份配置读不出来的（不是 UTF-8、没有权限）：为什么。这时一项都不改，不然人写的就没有了。写坏了几行的不算，读得懂的照用。
#[lean]
pub fn broken(c: &Conf) -> Option<String> {
    let b = c.bad.iter().find(|b| whole(b))?;
    Some(told(b))
}

#[cold]
fn whole(b: &Bad) -> bool {
    b.key == "config.toml" && matches!(b.why, Why::File(_))
}

#[cold]
fn told(b: &Bad) -> String {
    let mut said = String::new();
    line::bad_config(b, &mut said);
    said
}

/// 叫 `key` 的一项在哪一组；从这里改不了的没有。
#[cold]
fn group(key: &str) -> Option<&'static str> {
    // 手机的输入框没有 `↑` 和 `Ctrl+R`。
    if cfg!(any(target_os = "android", phone)) && key == "tui.history_shared" {
        return None;
    }
    let at = table::index(OPEN, b' ', key).filter(|at| at % 2 == 0)?;
    Some(table::nth(OPEN, ' ', at + 1))
}

/// 改得了的几项，各是哪一组：编号、名字。先后同配置程序。
#[lean]
fn open() -> Vec<(&'static Item, &'static str, T)> {
    let mut all = Vec::new();
    for (title, _, items) in &PAGES {
        // 不分组的一页，这一页就是一组。
        let mut name = Some(*title);
        for i in *items {
            name = i.group.or(name);
            if let (Some(group), Some(name)) = (group(i.key), name) {
                all.push((i, group, name));
            }
        }
    }
    all.extend(group(AGENTS.key).map(|group| (&AGENTS, group, super::say::SKILLS)));
    all
}

#[lean]
fn list(c: &Conf, out: &mut Vec<u8>) {
    let broken = broken(c);
    let text = c.file("config.toml").unwrap_or_default();
    out.extend_from_slice(b"{\"items\":[");
    for i in open().into_iter().filter(|_| broken.is_none()) {
        one(c, &text, i, i.0.stands(&text), out);
    }
    out.extend_from_slice(b"],\"broken\":");
    match &broken {
        Some(why) => crate::base::json::esc(why, out),
        None => out.extend_from_slice(b"null"),
    }
    out.extend_from_slice(b",\"ignored\":[");
    let mut sep = "";
    for said in line::ignored(&c.bad, &c.odd).iter().filter(|_| broken.is_none()) {
        out.extend_from_slice(sep.as_bytes());
        crate::base::json::esc(said, out);
        sep = ",";
    }
    out.extend_from_slice(b"]}");
}

/// 「默认预设」那一项现在的样子。
#[lean]
pub fn usual(c: &Conf, out: &mut Vec<u8>) {
    let text = c.file("config.toml").unwrap_or_default();
    for i in open().into_iter().filter(#[cold] |i| i.0.key == conf::DEFAULT) {
        one(c, &text, i, i.0.stands(&text), out);
    }
}

/// 一项现在的样子，`own` 是配置里写着它。预设有哪几张，看配置的原文 `text`。
#[lean]
fn one(c: &Conf, text: &str, (i, group, name): (&Item, &str, T), own: bool, out: &mut Vec<u8>) {
    item(out);
    // 图形界面里没有概要行。
    let help = if i.key == "ui.language" { say::LANGUAGE_IS.get() } else { i.about.get() };
    for (key, val) in [("key", i.key), ("group", group), ("groupLabel", name.get()), ("label", i.name.get()), ("help", help)] {
        kv(out, key, val);
    }
    let kind = |out: &mut Vec<u8>, kind: &str| kv(out, "kind", kind);
    let vals = [false, true].map(|default| i.value(default));
    let names = [("value", 0), ("default", 1)];
    let mut choices = Vec::new();
    match i.how {
        How::Pick(nth) => {
            kind(out, "choice");
            choices.extend((0..).map_while(nth).map(|(code, label)| (code.to_owned(), label.to_owned())));
            names.iter().for_each(|&(key, n)| kv(out, key, nth(i.picked(vals[n])).map_or("", |x| x.0)));
        }
        How::Preset => {
            kind(out, "choice");
            choices.extend(presets::usable(text).into_iter().map(|name| (name.clone(), words::preset(&name).to_owned())));
            kv(out, "value", &presets::usual(c));
            kv(out, "default", preset::FULL);
        }
        How::Num(..) => {
            kind(out, "int");
            names.iter().for_each(|&(key, n)| kn(out, key, vals[n] as u64));
        }
        How::Who(n) => {
            kind(out, if n == prompt::ABOUT { "multiline" } else { "text" });
            match c.user[n].trim() {
                "" => out.extend_from_slice(b",\"value\":null"),
                val => kv(out, "value", val),
            }
            out.extend_from_slice(b",\"default\":null");
            kn(out, "maxLength", prompt::most(n) as u64);
        }
        _ => {
            kind(out, "duration");
            names.iter().for_each(|&(key, n)| kv(out, key, &fmt::span_text(vals[n])));
        }
    }
    let (low, high) = match i.kind() {
        Kind::Num(low, high) if matches!(i.how, How::Num(..)) => (low, high),
        Kind::Time(high) => (0, high),
        _ => (0, 0),
    };
    if high > 0 {
        kn(out, "min", low as u64);
        kn(out, "max", high as u64);
    }
    if !choices.is_empty() {
        out.extend_from_slice(b",\"choices\":[");
        for (value, label) in &choices {
            item(out);
            kv(out, "value", value);
            kv(out, "label", label);
            out.push(b'}');
        }
        out.push(b']');
    }
    out.extend_from_slice(if own { b",\"isDefault\":false}" } else { b",\"isDefault\":true}" });
}

/// 改一项，交回改完以后重新读到的样子。`value` 是空的（`null`、没有写、只有空白的字）是恢复默认。
#[lean]
fn set(c: &Conf, p: Raw, out: &mut Vec<u8>) -> std::result::Result<(), No> {
    let key = word(p, "key").ok_or_else(|| No::at("key", "bad_value", say::NO_SETTING.get().into()))?;
    let at = open().into_iter().find(|i| i.0.key == key).ok_or_else(|| No::at("key", "unknown_key", say::NO_SETTING.get().into()))?;
    whole_file(c)?;
    // 别的几项用不着原文。
    let text = if let How::Preset = at.0.how { c.file("config.toml").unwrap_or_default() } else { String::new() };
    let val = p.child("value").filter(|v| v.0 != "null").map_or(Ok(String::new()), |v| form(&text, at.0, v))?;
    put(c, at.0, &val).map_err(No::unsaved)?;
    one(&read(None, String::new()), &text, at, !val.is_empty(), out);
    Ok(())
}

/// `v` 写进配置里的样子，照配置程序的小窗检查。
#[lean]
fn form(conf: &str, i: &Item, v: Raw) -> std::result::Result<String, No> {
    let mut said = String::new();
    let text = v.unescape_into(&mut said).then(|| said.trim());
    if text == Some("") {
        return Ok(String::new());
    }
    let got = match (&i.how, text) {
        (How::Pick(nth), Some(s)) => (0..).map_while(nth).find(|x| x.0 == s).map(|x| coded(x.0)),
        (How::Preset, Some(s)) => presets::usable(conf).iter().find(|x| *x == s).and_then(|x| edit::quote(x)),
        // 数也收写成字的，同小窗；时长只有写成字的。
        (How::Num(..), s) => i.read(s.unwrap_or(v.0)).map(|n| i.form(n)),
        (How::Span, Some(s)) => i.read(s).map(|n| i.form(n)),
        (&How::Who(n), Some(s)) if long(n, s) => return Err(No::value("value", &too_long(n))),
        (&How::Who(n), Some(s)) => (!s.contains(|x: char| x.is_control() && !(n == prompt::ABOUT && matches!(x, '\n' | '\t')))).then(|| quoted(s)),
        _ => None,
    };
    got.ok_or_else(|| No::value("value", &wants(i)))
}

/// 这一项应当写成什么，和配置写错时说的一样。
#[lean]
fn wants(i: &Item) -> String {
    let mut said = String::new();
    match (&i.how, i.kind()) {
        (How::Preset, _) => said.push_str(say::NO_PRESET.get()),
        (How::Who(_), _) => said.push_str(say::BAD_TEXT.get()),
        (_, Kind::Num(low, high)) => tx::BAD_NUM.put(&[N(low as u64), N(high as u64)], &mut said),
        (_, Kind::Time(high)) => tx::BAD_SPAN.put(&[S(&fmt::span_text(high))], &mut said),
        (_, Kind::Flag) => said.push_str(tx::BAD_FLAG.get()),
        (_, Kind::Text(rule)) => words::said(rule).put(&[S(&String::from(tx::CHOICES))], &mut said),
        _ => {}
    }
    said
}

/// `p` 里 `key` 那一格的字；没有、不是字的没有。
#[cold]
pub fn word(p: Raw, key: &str) -> Option<String> {
    let mut out = String::new();
    p.child(key)?.unescape_into(&mut out).then_some(out)
}

/// 现在用着的提示词；`builtin` 是没有自己写的文件。读不出来的是空的，为什么写在 `ignored` 里。
#[lean]
fn prompt_of(c: &Conf, out: &mut Vec<u8>) {
    let own = file(c, "prompt.md").is_ok_and(|f| !matches!(std::fs::symlink_metadata(f), Err(e) if e.kind() == NotFound));
    out.push(b'{');
    kv(out, "text", &c.system);
    out.extend_from_slice(if own { b",\"builtin\":false}" } else { b",\"builtin\":true}" });
}

/// 写提示词，或者恢复成没有写过。写成空的也是恢复：没有自带的一份，两种一样。
#[lean]
fn set_prompt(c: &Conf, p: Raw, out: &mut Vec<u8>) -> std::result::Result<(), No> {
    let reset = p.child("reset").map_or("null", |r| r.0);
    let mut text = match (word(p, "text"), reset) {
        (Some(text), "null" | "false") => text,
        (None, "true") if p.child("text").is_none_or(|t| t.0 == "null") => String::new(),
        _ => return Err(No::value("text", say::BAD_PROMPT.get())),
    };
    text.truncate(text.trim_end().len());
    let wrote = file(c, "prompt.md").and_then(|f| {
        if text.is_empty() {
            return std::fs::remove_file(f).or_else(|e| if e.kind() == NotFound { Ok(()) } else { Err(e) });
        }
        ended(&mut text);
        // 只有末尾的空白不同的不动它。
        if std::fs::read_to_string(&f).is_ok_and(|was| was.trim_end() == text.trim_end()) { Ok(()) } else { guide::put(&f, &text) }
    });
    wrote.map_err(No::unsaved)?;
    prompt_of(&read(None, String::new()), out);
    Ok(())
}
