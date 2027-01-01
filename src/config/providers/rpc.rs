//! 没有终端的地方看、改供应商和模型：`_litemiyu/providers/…`、`_litemiyu/models/…`，给手机应用和别的图形界面用。填一张和画面上一样的
//! 表单，检查、写文件都是它的；这里只管拆参数、拼回答。属于 config 层，由 `config/rpc.rs` 交进来；测试在 `head/acp/providers_tests.rs`。
//!
//! 要上网的几种（列目录、添加、改、刷新、测试）不在这里等：交回要另起的自己（`--vendors`、`--models`），跑完了再问一次。密钥只进不出：
//! 回答里只写有没有；另起的那一份自己从文件里读，参数和环境里都没有。

use super::*;
use crate::base::json::{Raw, esc};
use crate::base::rpc::{item, kn, kv};
use crate::core::Core;
use crate::config::rpc::{No, broken, say as own, whole_file, word};
use crate::head::acp::jobs::{Call, Ran};
use crate::head::acp::stamp;
use std::sync::Mutex;

type Done<T> = std::result::Result<T, No>;
/// 要另起的自己：参数，和跑完以后再问时带着的参数。
type Run = Option<(Vec<CString>, String)>;

const ASKED: &str = "_litemiyu/providers/list\n_litemiyu/providers/catalog\n_litemiyu/providers/add\n_litemiyu/providers/update\n_litemiyu/providers/remove\n_litemiyu/providers/refresh\n_litemiyu/providers/test\n_litemiyu/models/default\n_litemiyu/models/add\n_litemiyu/models/update\n_litemiyu/models/remove\n";

/// 表单里的一行在参数里叫什么：先是一家的，再是一个模型的。
const OF_VENDOR: &str = "id name baseUrl driver key key keyEnv model ";
const OF_MODEL: &str = "model effort window maxOutput inputs temperature ";
/// 系统说的「连接超时」是 [`tx::OS`] 里的第几句。
const LATE: usize = 14;
/// 一家的模型列表，至多每一分钟取一次，照旧版。
const AGAIN_MS: u64 = 60_000;

/// 上一次取到的名单，写法见 `core/models.rs` 的 `offered`，不到十 kB：添加的时候要里面的名字，不为它再取一遍。
static LIST: Mutex<String> = Mutex::new(String::new());
/// 哪一家什么时候去取过模型列表：没有取到的，一分钟以内也不再取。
static TRIED: Mutex<Vec<(String, u64)>> = Mutex::new(Vec::new());

pub fn knows(method: &str) -> bool {
    table::index(ASKED, b'\n', method).is_some()
}

/// 办一句请求，回答接在 `out` 后面。
#[lean]
pub fn answer(c: &Conf, q: &Call, out: &mut Vec<u8>) -> Done<Run> {
    let (p, text) = (q.params, c.whole());
    let what = table::index(ASKED, b'\n', q.method).unwrap_or(0);
    match what {
        0 => list(c, &text, out),
        1 => return catalog(p, q.ran, out),
        2 => return add(c, &text, p, q.ran, out),
        3 => return update(c, &text, p, q.ran, out),
        4 => {
            whole_file(c)?;
            remove(c, &text, p, out)?;
        }
        5 => return refresh(c, &text, p, q.ran, out),
        6 => return test(c, &text, p, q.ran, out),
        7 => defaults(c, p, out)?,
        _ => {
            whole_file(c)?;
            edit_model(c, &text, p, what - 8, out)?;
        }
    }
    Ok(None)
}

/// 一格：`val` 是写好的 JSON。
#[cold]
fn raw(out: &mut Vec<u8>, key: &str, val: &str) {
    if out.last() != Some(&b'{') {
        out.push(b',');
    }
    esc(key, out);
    out.push(b':');
    out.extend_from_slice(val.as_bytes());
}

/// 一格字，空的写成 `null`。
#[cold]
fn some(out: &mut Vec<u8>, key: &str, val: &str) {
    if val.is_empty() { raw(out, key, "null") } else { kv(out, key, val) }
}

#[cold]
fn flag(out: &mut Vec<u8>, key: &str, on: bool) {
    raw(out, key, if on { "true" } else { "false" });
}

/// 参数里 `key` 那一格的字：没有写的没有，`null` 是空的。`number` 是也收数，照原文。
#[lean]
fn given(p: Raw, key: &str, number: bool) -> Done<Option<String>> {
    let Some(v) = p.child(key) else { return Ok(None) };
    let mut s = String::new();
    if v.0 == "null" || v.unescape_into(&mut s) {
        return Ok(Some(s));
    }
    if number && v.0.starts_with(|c: char| c == '-' || c.is_ascii_digit()) {
        return Ok(Some(v.0.into()));
    }
    Err(No::value(key, own::BAD_TEXT.get()))
}

/// 参数里 `key` 说的那一家；配置里没有的不收。
#[lean]
fn whose(text: &str, p: Raw, key: &str) -> Done<String> {
    let id = word(p, key).ok_or_else(|| No::value(key, own::BAD_TEXT.get()))?;
    if has(&all(text), &id) { Ok(id) } else { Err(No::at(key, "unknown_provider", own::NO_VENDOR.get().into())) }
}

/// 参数表：另起的自己取 `id` 这一家的模型列表，跑完了照 `id` 再问。
#[lean]
fn fetch(id: &str) -> Done<Run> {
    let mut then = b"{".to_vec();
    kv(&mut then, "id", id);
    then.push(b'}');
    run(&["--models", id], String::from_utf8(then).unwrap_or_default())
}

#[lean]
fn run(args: &[&str], then: String) -> Done<Run> {
    let mut all = Vec::new();
    for a in args {
        all.push(CString::new(*a).map_err(|_| No::value("model", own::BAD_TEXT.get()))?);
    }
    Ok(Some((all, then)))
}

/// 说的是不是系统的「连接超时」：中文界面里换过说法（`tx::OS`），英文的照系统的原话，在最后一个冒号后面。
#[lean]
fn late(said: &str) -> bool {
    let ours = tx::OS.at(LATE).get();
    let last = said.trim().rsplit(':').next().unwrap_or_default().trim_start();
    fsx::named(last) == Some(LATE) || !ours.is_empty() && fmt::find(said.as_bytes(), ours.as_bytes()).is_some()
}

/// 另起的那一份没有取到：照它说的话分出是哪一种。没有网络超时，`timeout` 是系统说的。`said` 是给人看的。
#[lean]
fn away(ran: Ran, said: String) -> No {
    let code = fmt::find(ran.said.as_bytes(), b"HTTP ").and_then(|i| fmt::parse_u64(ran.said.get(i + 5..i + 8)?));
    let mut data = b"{".to_vec();
    match code {
        Some(code) => {
            kv(&mut data, "reason", "http");
            kn(&mut data, "status", code);
        }
        _ if late(ran.said) => kv(&mut data, "reason", "timeout"),
        _ => kv(&mut data, "reason", "network"),
    }
    data.push(b'}');
    No::away(String::from_utf8(data).unwrap_or_default(), said)
}

/// 另起的那一份说的为什么，写成一行；没有来得及说的替它说。
#[lean]
fn why_not(ran: Ran) -> String {
    let said = ran.said.trim();
    if said.is_empty() {
        return words::told("cannot get the model list: the process exited unexpectedly");
    }
    text::one_line(said.strip_prefix(concat!(own!(), ": ")).unwrap_or(said), &mut String::new()).into()
}

#[lean]
fn list(c: &Conf, text: &str, out: &mut Vec<u8>) {
    let broken = broken(c);
    out.extend_from_slice(b"{\"providers\":[");
    for (id, name, _) in all(text).iter().filter(|_| broken.is_none()) {
        vendor_in(c, text, id, name, out);
        out.push(b'}');
    }
    out.push(b']');
    chosen(c, &c.file("config.toml").unwrap_or_default(), out);
    some(out, "broken", broken.as_deref().unwrap_or(""));
    out.push(b'}');
}

/// 默认的两个模型、模型分级的三档，自己的配置写成 `own` 时各是什么；`shared` 是其中来自共用的配置的几项。照配置程序那两页：自己没有写的看共用的，
/// 一档里又写着一档的不算填了。
#[lean]
fn chosen(c: &Conf, own: &str, out: &mut Vec<u8>) {
    let common = kept(c);
    let mut shared = String::from("[");
    for i in &MODELS {
        let val = i.model(i.from(own, &common));
        // 哪种语言写的一档，回答里都是同一种写法。
        let val = match tier::of(&val) {
            0 => &val,
            _ if tier::takes(i.key) => "",
            n => Core::tier_name(n, None),
        };
        some(out, called_by(i), val);
        if i.lent(own, &common) {
            let sep = if shared.len() > 1 { ",\"" } else { "\"" };
            fmt::put(&mut shared, &[sep, called_by(i), "\""]);
        }
    }
    shared.push(']');
    raw(out, "shared", &shared);
}

/// 选模型的一项在参数、回答里叫什么。
#[cold]
fn called_by(i: &'static Item) -> &'static str {
    i.key.strip_prefix("models.").unwrap_or(i.key)
}

/// 同 [`listed`]，拼在一起：这里要的只是一家。
#[lean]
fn listing(c: &Conf, text: &str, id: &str, sight: bool) -> (String, usize) {
    let mut all = String::new();
    let own = listed(c, text, id, sight, &mut |l| fmt::put(&mut all, &[l, "\n"]));
    (all, own)
}

/// 一家现在的样子，最后的 `}` 没有写。
#[lean]
fn vendor_in(c: &Conf, text: &str, id: &str, name: &str, out: &mut Vec<u8>) {
    let head = prefix(id, None).unwrap_or_default();
    let got = |key: &str| written(text, &head, key);
    let mut r = Route::open(c, text, &[id, "/"].concat(), "");
    let mut names = Vec::new();
    let shared = !has(&all(&c.file("config.toml").unwrap_or_default()), id);
    let (rows, mine) = listing(c, text, id, false);
    // 接口：写着的；知道地址的照那一家的；不然照资料里头一个模型的。
    let from = rows.lines().find(|l| !table::nth(l, '\t', 1).is_empty()).unwrap_or_default();
    let driver = match got("driver") {
        d if !d.is_empty() => d,
        _ if from.is_empty() || !r.url.is_empty() => table::nth(DRIVERS, '\n', r.api() as usize).into(),
        _ => table::nth(from, '\t', 1).into(),
    };
    if r.url.is_empty() {
        r.reach(table::nth(from, '\t', 2));
    }
    let (secret, env) = (got("key.secret"), got("key.env"));
    let key = match (r.locked, secret.is_empty(), env.is_empty()) {
        (true, ..) => "missing",
        (_, false, _) => "secret",
        (_, _, false) => "env",
        // 密钥直接写在配置里的用不了。
        _ if !got("key").is_empty() => "missing",
        _ => "none",
    };
    // 只说缺什么：主程序的那几句后面写着去配置程序里填，手机上没有它。
    let why = match key {
        "missing" if !env.is_empty() && !guide::set(&env) => {
            let mut said = String::new();
            say::NO_ENV.put(&[S(&env)], &mut said);
            said
        }
        "missing" => say::KEY_UNSET.get().into(),
        _ if r.url.is_empty() => own::NO_ADDRESS.get().into(),
        _ => words::told(&r.lack()),
    };
    let known = route::twin(text, id);
    item(out);
    kv(out, "id", id);
    kv(out, "name", name);
    if shared {
        flag(out, "shared", true);
    }
    some(out, "catalog", if known.is_empty() && r.listed { id } else { &known });
    some(out, "driver", if r.url.is_empty() { "" } else { &driver });
    some(out, "baseUrl", &r.url);
    kv(out, "key", key);
    flag(out, "usable", why.is_empty());
    some(out, "reason", &why);
    // 自己写过东西的几个；别的不用去配置里找，一家可能有几百个模型。
    conf::each(text, &mut Vec::new(), &mut |_, key, _| {
        if let Some((name, _)) = models::own(key, id) && !names.iter().any(|n| n == name) {
            names.push(String::from(name));
        }
        Ok(())
    });
    raw(out, "models", "[");
    for (i, row) in rows.lines().enumerate() {
        let own = if names.iter().any(|n| n == model(row)) { text } else { "" };
        model_in(&settings(c, text, id, row, own), i < mine, why.is_empty(), out);
    }
    out.push(b']');
    let file = c.models(id, ".tsv");
    some(out, "modelsFetchedAt", &fsx::stat(&file).map_or(String::new(), |s| stamp(s.ms() / 1000 * 1000)));
    flag(out, "reported", models::offers(&std::fs::read_to_string(file).unwrap_or_default()));
}

/// 一个模型：画面上表单的几行（见 [`settings`]），一行一格。
#[lean]
fn model_in(all: &[Field], custom: bool, usable: bool, out: &mut Vec<u8>) {
    let [name, effort, window, most, inputs, heat] = all else { return };
    item(out);
    kv(out, "id", &name.val);
    kv(out, "name", &name.val);
    flag(out, "selectable", usable);
    flag(out, "images", inputs.sees());
    raw(out, "efforts", "[");
    if let Cell::Pick(levels) = &effort.cell {
        for l in levels.lines().filter(|l| !l.is_empty()) {
            if out.last() != Some(&b'[') {
                out.push(b',');
            }
            esc(l, out);
        }
    }
    out.push(b']');
    flag(out, "custom", custom);
    let number = |s: &str| fmt::parse_u64(s).map_or_else(|| "null".into(), |n| decimal(n as usize));
    let word = |s: &str| if s.is_empty() { "null".into() } else { fmt::fill("\"@\"", &[S(s)]) };
    // 资料里没有写看不看得了图的，图照发。
    let sees = if inputs.known { &inputs.other } else { IMAGE };
    for (f, key, own, known) in [
        (inputs, "inputs", if inputs.val.is_empty() { "null".into() } else { inputs.val.clone() }, String::from(sees)),
        (window, "window", number(&window.val), number(&window.other)),
        (most, "maxOutput", number(&most.val), number(&most.other)),
        (effort, "effort", word(&effort.val), "null".into()),
        (heat, "temperature", fmt::micro(&heat.val).map_or("null".into(), coin), "null".into()),
    ] {
        // 温度那一行，「目录里来的」说的是不收。
        let (from, label) = if f.known && key != "temperature" { ("catalog", say::CATALOG) } else { ("default", say::BY_DEFAULT) };
        raw(out, key, "{");
        raw(out, "value", if own == "null" { &known } else { &own });
        raw(out, "own", &own);
        raw(out, "inherited", &known);
        kv(out, "source", from);
        kv(out, "sourceLabel", label.get());
        if key == "temperature" {
            flag(out, "supported", !f.known);
        }
        out.push(b'}');
    }
    out.push(b'}');
}

/// 重新读一遍，写出 `id` 这一家，最后的 `}` 没有写；没有了的只有编号。
#[lean]
fn show(id: &str, out: &mut Vec<u8>) {
    let c = read(None, String::new());
    let text = c.whole();
    match all(&text).iter().find(|x| x.0 == id) {
        Some((_, name, _)) => vendor_in(&c, &text, id, name, out),
        None => {
            out.push(b'{');
            kv(out, "id", id);
        }
    }
}

/// 能添加的几家。取不到的不算出错，写为什么。
#[lean]
fn catalog(p: Raw, ran: Option<Ran>, out: &mut Vec<u8>) -> Done<Run> {
    let mut all = LIST.lock().unwrap_or_else(|e| e.into_inner());
    let mut why = String::new();
    match ran {
        Some(ran) => match took(ran) {
            Ok(list) => *all = list,
            // 原来取到的留着：添加的时候还用得上。
            Err(said) => why = said,
        },
        None if all.is_empty() || p.child("refresh").is_some_and(|r| r.0 == "true") => return run(&["--vendors", ""], String::from("{}")),
        None => {}
    }
    out.push(b'{');
    flag(out, "available", why.is_empty());
    let one = |id: &str, name: &str, key: &str, out: &mut Vec<u8>| {
        item(out);
        kv(out, "id", id);
        kv(out, "name", name);
        flag(out, "supported", true);
        raw(out, "env", "[");
        if !key.is_empty() {
            esc(key, out);
        }
        out.extend_from_slice(b"]}");
    };
    raw(out, "featured", "[");
    for id in VENDORS.lines().filter(|_| why.is_empty()) {
        one(id, vendor(id), all.lines().find(|l| table::nth(l, '\t', 1) == id).map_or("", |l| table::nth(l, '\t', 2)), out);
    }
    out.push(b']');
    raw(out, "all", "[");
    // 它在标准错误里说的也在一起，那几行没有制表符。
    for l in all.lines().filter(|l| why.is_empty() && l.contains('\t')) {
        let [name, id, key] = [0, 1, 2].map(|i| table::nth(l, '\t', i));
        one(id, name, key, out);
    }
    out.push(b']');
    some(out, "error", &why);
    out.push(b'}');
    Ok(None)
}

/// 取名单的那一份跑完了：名单，或者为什么没有取到。
#[lean]
fn took(ran: Ran) -> std::result::Result<String, String> {
    match ran.code {
        Some(0) => Ok(ran.said.into()),
        Some(OFF) => Err(say::NO_CATALOG.get().into()),
        _ => Err([say::NOT_LISTED.get(), &why_not(ran)].concat()),
    }
}

/// 添加一家。目录里的、不认识的一家，先取名单（取过的不用），再看它的接口用不用得了，然后才写；写完了取它的模型列表。
#[lean]
fn add(c: &Conf, text: &str, p: Raw, ran: Option<Ran>, out: &mut Vec<u8>) -> Done<Run> {
    let mut way = "";
    if let Some(ran) = ran {
        match ran.args.iter().map(|a| a.to_bytes()).collect::<Vec<_>>()[..] {
            [b"--models", _] => return fetched(c, text, p, ran, out),
            [_, b""] => {
                let list = took(ran).map_err(|said| if ran.code == Some(OFF) { No::value("catalog", &said) } else { away(ran, said) })?;
                *LIST.lock().unwrap_or_else(|e| e.into_inner()) = list;
            }
            _ => way = ran.said,
        }
    }
    whole_file(c)?;
    let mut page = Page::default();
    page.read(c, "", "");
    let mut f = match (given(p, "catalog", false)?, p.child("custom").filter(|v| v.0.starts_with('{'))) {
        (Some(id), None) => {
            let (key, env) = keys(p)?;
            if key.trim().is_empty() && env.is_empty() {
                return Err(No::at("key", "need_key", say::NEED_KEY.get().into()));
            }
            let mut one = [vendor(&id), "\t", &id, "\t"].concat();
            if table::index(VENDORS, b'\n', &id).is_none() {
                let list = LIST.lock().unwrap_or_else(|e| e.into_inner());
                let found = list.lines().find(|l| table::nth(l, '\t', 1) == id);
                match (found, ran) {
                    // 名单在这中间没有了的（另一句没有取到），也再取。
                    (None, r) if r.is_none_or(|r| !r.args[1].is_empty()) => return run(&["--vendors", ""], p.0.into()),
                    (None, _) => return Err(No::at("catalog", "unknown_provider", own::NO_VENDOR.get().into())),
                    (Some(l), _) => one = l.into(),
                }
                let name = table::nth(&one, '\t', 0);
                match ran {
                    Some(r) if r.args[1].is_empty() => return run(&["--vendors", &id], p.0.into()),
                    None => return run(&["--vendors", &id], p.0.into()),
                    Some(r) if r.code == Some(0) => {}
                    Some(r) => {
                        let mut said = String::new();
                        if r.code == Some(UNFIT) {
                            say::UNFIT_VENDOR.put(&[S(name)], &mut said);
                            return Err(No::value("catalog", &said));
                        }
                        say::NOT_LOOKED.put(&[S(name)], &mut said);
                        said.push_str(&why_not(r));
                        return Err(away(r, said));
                    }
                }
            }
            let mut f = page.from_catalog(c, &one, way.trim(), false);
            f.fields[AUTH].val = if env.is_empty() { "secret" } else { "env" }.into();
            put_in(&mut f, KEY, &key);
            put_in(&mut f, ENV, &env);
            f
        }
        (None, Some(p)) => custom(c, &page, p)?,
        _ => return Err(No::value("catalog", own::BAD_TEXT.get())),
    };
    let id = f.fields[0].val.clone();
    keep(c, &page, &mut f, (&id, None))?;
    fetch(&id)
}

/// 密钥、写着密钥的环境变量，至多给一个。
#[lean]
fn keys(p: Raw) -> Done<(String, String)> {
    let [key, env] = ["key", "keyEnv"].map(|k| given(p, k, false).map(Option::unwrap_or_default));
    let (key, env) = (key?, env?);
    if key.is_empty() || env.is_empty() { Ok((key, env)) } else { Err(No::value("keyEnv", own::ONE_KEY.get())) }
}

/// 自己填的一家。没有给编号的照名字起，名字里一个能用的字都没有的叫 `custom`。
#[lean]
fn custom(c: &Conf, page: &Page, p: Raw) -> Done<Form> {
    let mut f = page.provider(c, "", true);
    let [id, name, url, driver] = ["id", "name", "baseUrl", "driver"].map(|k| given(p, k, false).map(Option::unwrap_or_default));
    let (mut id, name, url, (key, env)) = (id?, name?, url?, keys(p)?);
    if url.is_empty() {
        return Err(No::at("baseUrl", "bad_url", say::NEED_ADDRESS.get().into()));
    }
    if id.is_empty() {
        let like = name.bytes().any(|b| b.is_ascii_alphanumeric());
        id = free(stem(if like { &name } else { "custom" }).trim_end_matches('-'), &|id| has(&page.ids, id));
    }
    f.fields[AUTH].val = if !key.is_empty() { "secret" } else if !env.is_empty() { "env" } else { "none" }.into();
    for (i, val) in [(0, id), (1, name), (URL, url), (API, driver?), (KEY, key), (ENV, env)] {
        put_in(&mut f, i, &val);
    }
    Ok(f)
}

/// 表单的第 `i` 行填成 `val`，和人填的一样收拾过。
#[cold]
fn put_in(f: &mut Form, i: usize, val: &str) {
    f.at = i;
    f.set(val);
}

/// 看过表单再写进文件。不对的照约定说是哪一格。
#[lean]
fn keep(c: &Conf, page: &Page, f: &mut Form, at: (&str, Option<&str>)) -> Done<()> {
    let names = if f.model.is_some() { OF_MODEL } else { OF_VENDOR };
    // 画面上是挑的，填不出别的。
    for (i, one) in f.fields.iter().enumerate() {
        if let Cell::Pick(all) = &one.cell && table::index(all, b'\n', &one.val).is_none() {
            return Err(No::value(table::nth(names, ' ', i), if f.model.is_some() { own::BAD_LEVEL } else { own::BAD_DRIVER }.get()));
        }
    }
    if !f.check(page) {
        let val = &f.fields[f.at].val;
        let reason = match (&f.model, f.at) {
            (Some(_), 0) if page.list.lines().any(|l| model(l) == val) => "id_taken",
            (Some(_), _) => "bad_value",
            (_, 0) if has(&page.ids, val) => "id_taken",
            (_, 0) => "bad_id",
            (_, URL) => "bad_url",
            (_, AUTH) => return Err(No::at("baseUrl", "bad_url", core::mem::take(&mut f.wrong))),
            (_, KEY | ENV) if val.is_empty() => "need_key",
            (_, ENV) => "env_like_key",
            _ => "bad_value",
        };
        return Err(No::at(table::nth(names, ' ', f.at), reason, core::mem::take(&mut f.wrong)));
    }
    put_form(c, f, at, None).1.map_err(No::unsaved)
}

/// 改一家给了的几格，`null` 是恢复成没有写。动了连不连得上的几样，接着取一次它的模型列表，同画面上。
#[lean]
fn update(c: &Conf, text: &str, p: Raw, ran: Option<Ran>, out: &mut Vec<u8>) -> Done<Run> {
    if let Some(ran) = ran {
        return fetched(c, text, p, ran, out);
    }
    whole_file(c)?;
    let id = whose(text, p, "id")?;
    let mut page = Page { wide: true, ..Page::default() };
    page.read(c, &id, "");
    let mut f = page.provider(c, &id, false);
    for i in [1, URL, API] {
        if let Some(val) = given(p, table::nth(OF_VENDOR, ' ', i), false)? {
            put_in(&mut f, i, &val);
        }
    }
    if let Some(key) = given(p, "key", false)? {
        // `null` 只去掉配置里的那一行，密钥还留在文件里。
        f.fields[AUTH].val = if p.child("key").is_some_and(|k| k.0 == "null") { "none" } else { "secret" }.into();
        put_in(&mut f, KEY, &key);
    }
    let moved = (URL..f.fields.len()).any(|i| f.has(i) && f.fields[i].val != f.fields[i].was);
    keep(c, &page, &mut f, (&id, None))?;
    if moved {
        return fetch(&id);
    }
    show(&id, out);
    raw(out, "modelsError", "null");
    out.push(b'}');
    Ok(None)
}

/// 取模型列表的那一份跑完了：写出这一家，没有取到的写为什么。
#[lean]
fn fetched(c: &Conf, text: &str, p: Raw, ran: Ran, out: &mut Vec<u8>) -> Done<Run> {
    let id = still(c, text, p)?;
    show(&id, out);
    some(out, "modelsError", &if ran.code == Some(0) { String::new() } else { said(c, text, &id, ran) });
    out.push(b'}');
    Ok(None)
}

/// 取完了，那一家还在不在：正在取的时候删掉了的，取来的不留。
#[lean]
fn still(c: &Conf, text: &str, p: Raw) -> Done<String> {
    whose(text, p, "id").inspect_err(|_| {
        if let Some(id) = word(p, "id") {
            let _ = std::fs::remove_file(c.models(&id, ".tsv"));
        }
    })
}

/// 测试连接以后说的那句话，见 [`reported`]。
#[lean]
fn said(c: &Conf, text: &str, id: &str, ran: Ran) -> String {
    let why = if ran.said.trim().is_empty() && ran.code != Some(0) { why_not(ran) } else { ran.said.into() };
    reported(c, id, ran.code == Some(0), &why, &called(text, id))
}

/// 删掉一家。`forgetKey` 是它的密钥也删，别的几家还用着的留着。
#[lean]
fn remove(c: &Conf, text: &str, p: Raw, out: &mut Vec<u8>) -> Done<()> {
    let id = whose(text, p, "id")?;
    let own = c.file("config.toml").unwrap_or_default();
    if !has(&all(&own), &id) {
        return Err(No::at("id", "shared_provider", own::SHARED.get().into()));
    }
    let forget = p.child("forgetKey").is_some_and(|f| f.0 == "true");
    let name = written(&own, &prefix(&id, None).unwrap_or_default(), "key.secret");
    out.push(b'{');
    drop_it(c, (&id, None), out)?;
    out.push(b'}');
    let _ = std::fs::remove_file(c.models(&id, ".tsv"));
    if let Some(at) = edit::word(&name).filter(|_| forget && plain(&name) && !used(&c.file("config.toml").unwrap_or_default(), "", &name)) {
        file(c, "secrets.toml").and_then(|f| swap(&f, &[(&at, "")])).map_err(No::unsaved)?;
    }
    Ok(())
}

/// 删掉（见 [`drop_from`]），连带清掉了的几项写在 `cleared` 里，一项都没有的不写。
#[lean]
fn drop_it(c: &Conf, at: (&str, Option<&str>), out: &mut Vec<u8>) -> Done<()> {
    let mut cleared = Vec::new();
    drop_from(c, at, &mut cleared).map_err(No::unsaved)?;
    if !cleared.is_empty() {
        raw(out, "cleared", "[");
        for (n, i) in cleared.iter().enumerate() {
            out.extend_from_slice(if n > 0 { b"," } else { b"" });
            esc(i.key, out);
        }
        out.push(b']');
    }
    Ok(())
}

/// 没有密钥的不用去问。
#[lean]
fn ready(c: &Conf, text: &str, id: &str) -> Done<()> {
    let locked = Route::open(c, text, &[id, "/"].concat(), "").locked;
    if locked { Err(No::at("id", "need_key", say::KEY_UNSET.get().into())) } else { Ok(()) }
}

/// 重新取一次模型列表；一分钟以内取过的照存下的回答。
#[lean]
fn refresh(c: &Conf, text: &str, p: Raw, ran: Option<Ran>, out: &mut Vec<u8>) -> Done<Run> {
    let mut tried = TRIED.lock().unwrap_or_else(|e| e.into_inner());
    let now = fmt::mono_ms();
    if let Some(ran) = ran {
        let id = still(c, text, p)?;
        // 跑完了才记：叫停了的，再刷新照样去取。
        tried.retain(|x| x.0 != id);
        tried.push((id.clone(), now));
        if ran.code != Some(0) {
            return Err(away(ran, said(c, text, &id, ran)));
        }
        return fetched(c, text, p, ran, out);
    }
    whole_file(c)?;
    let id = whose(text, p, "id")?;
    ready(c, text, &id)?;
    let fresh = fsx::stat(&c.models(&id, ".tsv")).is_ok_and(|s| fmt::now_ms().saturating_sub(s.ms()) < AGAIN_MS);
    if !fresh && !tried.iter().any(|x| x.0 == id && now - x.1 < AGAIN_MS) {
        return fetch(&id);
    }
    show(&id, out);
    raw(out, "modelsError", "null");
    out.push(b'}');
    Ok(None)
}

/// 测试连接：取一次它的模型列表，同画面上按 `r`；点了名的模型，用它说一句，要花一点钱。没有连上的不算出错。
#[lean]
fn test(c: &Conf, text: &str, p: Raw, ran: Option<Ran>, out: &mut Vec<u8>) -> Done<Run> {
    whole_file(c)?;
    let id = if ran.is_some() { still(c, text, p)? } else { whose(text, p, "id")? };
    let mut name = given(p, "model", false)?.unwrap_or_default();
    let Some(ran) = ran else {
        ready(c, text, &id)?;
        let whole = [&*id, if name.is_empty() { "" } else { "/" }, &name].concat();
        let args: [&str; 6] = ["ask", "--bare", "--ephemeral", "Hi", if name.is_empty() { "--models" } else { "--model" }, &whole];
        return run(&args[if name.is_empty() { 4 } else { 0 }..], p.0.into());
    };
    let ok = ran.code == Some(0);
    let detail = match name.is_empty() {
        true => said(c, text, &id, ran),
        _ if ok => {
            let mut said = String::new();
            own::WORKS.put(&[S(&called(text, &id))], &mut said);
            said
        }
        _ => why_not(ran),
    };
    // 没有点名的，说一个用得了的：默认的那个是这一家的就是它，不然是列表里头一个。
    if ok && name.is_empty() {
        let usual = edit::get(text, MODELS[0].key).unwrap_or_default();
        name = usual.strip_prefix(&[&id, "/"].concat()).unwrap_or("").into();
        if name.is_empty() {
            name = listing(c, text, &id, false).0.lines().next().map_or("", |l| model(l)).into();
        }
    }
    out.push(b'{');
    flag(out, "ok", ok);
    some(out, "model", &name);
    kv(out, "detail", &detail);
    out.push(b'}');
    Ok(None)
}

/// 设默认的两个模型、模型分级的三档：没有给的不动，`null` 是清掉。都照改完以后的样子查（见 [`refused`]），有一个不收的，一个都不写。
#[lean]
fn defaults(c: &Conf, p: Raw, out: &mut Vec<u8>) -> Done<()> {
    let mut new = Vec::new();
    for i in &MODELS {
        let Some(mut whole) = given(p, called_by(i), false)? else { continue };
        let n = tier::of(&whole);
        if n > 0 {
            whole = Core::tier_name(n, None).into();
        }
        let val = if whole.is_empty() { Some(String::new()) } else { edit::quote(&whole) };
        new.push((i, whole, val.ok_or_else(|| No::value(called_by(i), own::NOT_LISTED.get()))?));
    }
    let mut mine = c.file("config.toml").unwrap_or_default();
    if !new.is_empty() {
        whole_file(c)?;
        let vals: Vec<_> = new.iter().map(|(i, _, val)| (i.key, &**val)).collect();
        let text = c.over(vals.iter().fold(mine, |t, (key, val)| edit::set(&t, key, val)));
        for (i, whole, _) in &new {
            refused(c, &text, i, whole)?;
        }
        mine = file(c, "config.toml").and_then(|f| swap(&f, &vals)).map_err(No::unsaved)?;
    }
    out.push(b'{');
    chosen(c, &mine, out);
    out.push(b'}');
    Ok(())
}

/// `i` 这一项能不能填 `whole`，`text` 是改完以后的配置。只收列表里有的，看图的要看得了图；写成一档的看它填着的那一个，三档自己不能又写成一档。
#[lean]
fn refused(c: &Conf, text: &str, i: &'static Item, whole: &str) -> Done<()> {
    let (key, n, sight) = (called_by(i), tier::of(whole), i.key == "models.vision");
    let about = |form: own::T| {
        let mut said = String::new();
        form.put(&[S(words::tier(n))], &mut said);
        said
    };
    if n > 0 && tier::takes(i.key) {
        return Err(No::value(key, own::NOT_TIER.get()));
    }
    // 三档在 `MODELS` 里接在默认的两个后面。
    let real = if n > 0 { MODELS[n as usize + 1].model(text) } else { whole.into() };
    let (id, name) = table::split(&real, '/').unwrap_or_default();
    // 又写成了一档的、不是「供应商/模型」的，同样不算填了。
    if n > 0 && (id.is_empty() || name.is_empty()) {
        return Err(No::at(key, "tier_unset", about(own::TIER_UNSET)));
    }
    let there = |sight| has(&all(text), id) && listing(c, text, id, sight).0.lines().any(|l| model(l) == name);
    // 清掉的不用查；用一档对话的，那一档填着的模型还在不在，填它的时候看过。
    if whole.is_empty() || n > 0 && !sight || there(sight) {
        return Ok(());
    }
    Err(if n > 0 && there(false) { No::value(key, &about(own::TIER_BLIND)) } else { No::value(key, own::NOT_LISTED.get()) })
}

/// 模型：添加（0）、改（1）、删掉（2），交回那一家。
#[lean]
fn edit_model(c: &Conf, text: &str, p: Raw, how: usize, out: &mut Vec<u8>) -> Done<()> {
    let id = whose(text, p, "provider")?;
    let name = word(p, "model").ok_or_else(|| No::value("model", own::BAD_TEXT.get()))?;
    let mut page = Page { wide: true, ..Page::default() };
    page.read(c, &id, &name);
    if how > 0 && (page.row().is_empty() || model(page.row()) != name) {
        return Err(No::at("model", "unknown_model", own::NO_MODEL.get().into()));
    }
    if how == 2 {
        // 共用的配置里加的也删不了：这里只改自己的那一份。
        if !page.mine() || !written_here(c, &id, &name) {
            return Err(No::at("model", "not_custom", say::NOT_OWN.get().into()));
        }
        let mut cleared = b"{".to_vec();
        drop_it(c, (&id, Some(&name)), &mut cleared)?;
        show(&id, out);
        if cleared.len() > 1 {
            out.push(b',');
            out.extend_from_slice(&cleared[1..]);
        }
        out.push(b'}');
        return Ok(());
    }
    let mut f = page.model(c, how == 0);
    if how == 0 {
        if name.len() > 128 || name.contains(fmt::barred) {
            return Err(No::value("model", own::LONG_NAME.get()));
        }
        put_in(&mut f, 0, &name);
    }
    fill(&mut f, p)?;
    let name = f.fields[0].val.clone();
    keep(c, &page, &mut f, (&id, Some(&name)))?;
    show(&id, out);
    out.push(b'}');
    Ok(())
}

/// 参数里给了的几项填进表单，`null` 是恢复成没有写。
#[lean]
fn fill(f: &mut Form, p: Raw) -> Done<()> {
    for i in [1, 2, 3, 5] {
        let Some(mut val) = given(p, table::nth(OF_MODEL, ' ', i), i != 1)? else { continue };
        if i == 5 && f.fields[i].known && !val.is_empty() {
            return Err(No::value(table::nth(OF_MODEL, ' ', i), say::NOT_TAKEN.get()));
        }
        if i == 2 || i == 3 {
            val = tokens(val.trim());
        }
        // 约定里 0 不收，要恢复默认写 `null`；配置程序收。
        if i == 2 && !val.is_empty() && !table::value(TOKENS, &val).is_ok_and(|n| n > 0) {
            let mut said = String::new();
            tx::BAD_NUM.put(&[N(1), N(100_000_000)], &mut said);
            return Err(No::value(table::nth(OF_MODEL, ' ', i), &said));
        }
        put_in(f, i, &val);
    }
    let Some(list) = p.child("inputs") else { return Ok(()) };
    let (mut n, mut image, mut odd) = (0, false, list.0 != "null" && !list.0.starts_with('['));
    while let Some(v) = list.child(&fmt::fill("%", &[N(n)])) {
        n += 1;
        image |= v.0 == "\"image\"";
        odd |= !matches!(v.0, "\"text\"" | "\"image\"");
    }
    if odd {
        return Err(No::value("inputs", own::BAD_INPUTS.get()));
    }
    // 文字总有。
    f.fields[4].val = if n == 0 { "" } else if image { IMAGE } else { TEXT }.into();
    Ok(())
}

/// `128k`、`1m` 写成数；别的写法照原样，由表单说不对。
#[lean]
fn tokens(s: &str) -> String {
    let (n, unit) = match s.as_bytes().last() {
        Some(b'k' | b'K') => (&s[..s.len() - 1], 1000),
        Some(b'm' | b'M') => (&s[..s.len() - 1], 1),
        _ => return s.into(),
    };
    fmt::micro(n.trim()).map_or_else(|| s.into(), |n| decimal((n / unit) as usize))
}

#[cfg(test)]
mod tests {
    use super::*;

    thread_local! { static AT: std::cell::RefCell<[Option<PathBuf>; 2]> = const { std::cell::RefCell::new([None, None]) }; }

    /// 用户的、发行版的两份共用的都有：同一项照用户的，各自才有的都算，来源都是共用。
    #[test]
    fn the_shared_one_of_the_user_covers_the_one_of_the_system() {
        let _back = table::Back;
        let dir = fsx::test_dir("tier-shared-both");
        let vendor = "[providers.z]\nbase_url = \"https://z.example/v1\"\n[models]\n";
        for (at, text) in [("own", "[models]\nnormal = \"z/自己\"\n".into()), ("user", [vendor, "chat = \"z/用户\"\nnormal = \"z/用户\"\nlite = \"z/用户\"\n"].concat()), ("etc", [vendor, "chat = \"z/系统\"\nnormal = \"z/系统\"\nflagship = \"z/系统\"\n"].concat())] {
            std::fs::create_dir_all(dir.join(at)).unwrap();
            std::fs::write(dir.join(at).join("config.toml"), text).unwrap();
        }
        AT.set(["user", "etc"].map(|at| Some(dir.join(at))));
        let ask = |params: &str| {
            let c = reread(&dir.join("own"), Some((|| AT.with_borrow(Clone::clone), Conf::join)));
            let mut out = Vec::new();
            assert!(defaults(&c, Raw(params), &mut out).is_ok());
            String::from_utf8(out).unwrap()
        };
        assert_eq!(ask("{}"), r#"{"chat":"z/用户","vision":null,"flagship":"z/系统","normal":"z/自己","lite":"z/用户","shared":["chat","flagship","lite"]}"#);
        assert_eq!(ask("{\"normal\":null}"), r#"{"chat":"z/用户","vision":null,"flagship":"z/系统","normal":"z/用户","lite":"z/用户","shared":["chat","flagship","normal","lite"]}"#);
    }

    /// 五个值里哪几项来自共用的配置：用户的那一份、发行版的那一份都算；看的是这一项自己写在哪里。清掉自己的，同一个回答里就是共用的。
    #[test]
    fn what_is_shared_is_told_by_where_it_is_written() {
        let _back = table::Back;
        let vendor = "[providers.z]\nbase_url = \"https://z.example/v1\"\n[models]\n";
        for (n, at) in [None, Some(0), Some(1)].into_iter().enumerate() {
            let dir = fsx::test_dir(&["tier-shared-", &decimal(n)].concat());
            let mine = "# 手写的😀\n[providers.a]\nbase_url = \"http://a\"\n[models]\nnormal = \"a/我\" # 留着\n";
            for (file, text) in [("own/config.toml", mine), ("common/config.toml", &[vendor, "chat = \"@轻量\"\nvision = \"z/图\"\nflagship = \"@lite\"\nlite = \"z/甲/乙\"\n"].concat()), ("own/cache/models/z.tsv", "甲/乙\topenai-chat\t\t9\t9\tt\t\n图\topenai-chat\t\t9\t9\ti\t\n"), ("own/cache/models/a.tsv", "我\n")] {
                let file = dir.join(file);
                std::fs::create_dir_all(file.parent().unwrap()).unwrap();
                std::fs::write(file, text).unwrap();
            }
            let mut both = [None, None];
            if let Some(at) = at {
                both[at] = Some(dir.join("common"));
            }
            AT.set(both);
            let ask = |params: &str| {
                let shelf: conf::Shelf = (|| AT.with_borrow(Clone::clone), Conf::join);
                let c = reread(&dir.join("own"), at.map(|_| shelf));
                let mut out = Vec::new();
                let done = defaults(&c, Raw(params), &mut out);
                done.map(|()| String::from_utf8(out).unwrap()).map_err(|_| ())
            };
            let read = || std::fs::read_to_string(dir.join("own/config.toml")).unwrap();
            let whole = |v: [&str; 5], shared: &str| {
                let v = v.map(|v| if v.is_empty() { "null".into() } else { ["\"", v, "\""].concat() });
                Ok(format!("{{\"chat\":{},\"vision\":{},\"flagship\":{},\"normal\":{},\"lite\":{},\"shared\":[{shared}]}}", v[0], v[1], v[2], v[3], v[4]))
            };
            if at.is_none() {
                assert_eq!(ask("{}"), whole(["", "", "", "a/我", ""], ""));
                assert_eq!(ask("{\"lite\":\"z/甲/乙\"}"), Err(()), "没有这一家");
                assert_eq!(ask("{\"normal\":null}"), whole([""; 5], ""));
                continue;
            }
            assert_eq!(ask("{}"), whole(["@lite", "z/图", "", "a/我", "z/甲/乙"], "\"chat\",\"vision\",\"lite\""));
            // 一档指着共用的那一档：它自己写在这里。
            assert_eq!(ask("{\"chat\":\"@轻量\"}"), whole(["@lite", "z/图", "", "a/我", "z/甲/乙"], "\"vision\",\"lite\""));
            // 写着一样的，算自己的。
            assert_eq!(ask("{\"lite\":\"z/甲/乙\",\"vision\":\"z/图\"}"), whole(["@lite", "z/图", "", "a/我", "z/甲/乙"], ""));
            assert_eq!(ask("{\"lite\":\"a/我\",\"flagship\":\"z/图\"}"), whole(["@lite", "z/图", "z/图", "a/我", "a/我"], ""));
            // 清掉以后又是共用的；共用的里还有这一档，照样能用它。
            assert_eq!(ask("{\"lite\":null,\"flagship\":null,\"chat\":\"@lite\"}"), whole(["@lite", "z/图", "", "a/我", "z/甲/乙"], "\"lite\""));
            assert_eq!(ask("{\"chat\":null,\"vision\":null}"), whole(["@lite", "z/图", "", "a/我", "z/甲/乙"], "\"chat\",\"vision\",\"lite\""));
            assert_eq!(read(), mine);
            // 看图的那一档，模型在共用的里，照样查。
            assert_eq!((ask("{\"vision\":\"@lite\"}"), read()), (Err(()), mine.into()));
            // 自己写了、写成空的，也是自己的。
            std::fs::write(dir.join("own/config.toml"), [mine, "chat = \"\"\n"].concat()).unwrap();
            assert_eq!(ask("{}"), whole(["", "z/图", "", "a/我", "z/甲/乙"], "\"vision\",\"lite\""));
        }
    }
}
