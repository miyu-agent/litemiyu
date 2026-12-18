//! 编辑预设（`_litemiyu/presets/tree`、`create`、`rename`、`delete`、`set`、`all`，能力号 `presets = 3`，2026-12-07 帮手一百二十五）：
//! 参数拆成门面要的，结果拼成约定里的样子。字照终端预设页的那一份（`resources/tui/settings/<语言>.json` 的 `presets`）。

use super::settings::item;
use super::{Answer, bad_value, obj};
use crate::compat::presets::{BARE, DEFAULT, FULL};
use crate::json::Value;
use crate::remote::presets::{Listing, Page};
use crate::remote::{Refused, Remote};
use crate::settings::presets::{MISSING, shown};
use crate::settings::texts::fill;

/// 列表里的一项（同 `presets/list`）。
fn listing(one: &Listing) -> Value {
    obj([
        ("id", one.id.as_str().into()),
        ("name", one.name.as_str().into()),
        ("builtin", one.builtin.into()),
        ("default", one.default.into()),
    ])
}

/// 一个预设的样子：`{"preset", "groups", "features", "words"}`（终端的窗：组名后面「开着的/一共」，一组没有的写「还没有…」，
/// 一项后面写为什么用不了）。
fn page(remote: &Remote, page: &Page) -> Value {
    let words = &remote.texts.presets;
    let tree = &page.tree;
    let groups: Vec<Value> = (tree.groups.iter())
        .map(|&group| {
            let (on, total) = tree.tally(group);
            let title = words.groups.get(group).filter(|_| group < MISSING);
            let empty = match group {
                1 | 2 if total == 0 => Some(words.empty[group - 1].as_str()),
                _ => None,
            };
            obj([
                ("group", group.into()),
                ("title", title.map(String::as_str).into()),
                ("on", on.into()),
                ("total", total.into()),
                ("empty", empty.into()),
            ])
        })
        .collect();
    let features: Vec<Value> = (tree.features.iter())
        .map(|f| {
            let label = if f.shown.is_empty() {
                &f.name
            } else {
                &f.shown
            };
            let note = match (f.missing, f.global_off, f.group) {
                (true, ..) => Some(words.missing.clone()),
                (_, true, 0) => super::note(&remote.language, "tool_off"),
                (_, true, 1) => Some(words.mcp_off.clone()),
                (_, true, _) => Some(words.skill_off.clone()),
                _ => None,
            };
            obj([
                ("id", f.id.as_str().into()),
                ("name", f.name.as_str().into()),
                ("label", crate::cli::clean(label).into()),
                ("group", f.group.into()),
                ("on", f.on.into()),
                ("globalOff", f.global_off.into()),
                ("missing", f.missing.into()),
                ("note", note.into()),
                ("warn", (f.missing || (f.global_off && f.on)).into()),
            ])
        })
        .collect();
    let all = (words.window_hints.iter()).find(|[key, _]| key == "Ctrl+A");
    let names = obj([
        ("nameRow", words.name_row.as_str().into()),
        ("toggleAll", all.map(|[_, said]| said.as_str()).into()),
    ]);
    obj([
        ("preset", listing(&page.preset)),
        ("groups", groups.into()),
        ("features", features.into()),
        ("words", names),
    ])
}

/// 参数里要的预设名（一段字）。
fn preset_of(params: &Value) -> Result<&str, Refused> {
    params["preset"].as_str().ok_or_else(|| bad_value("preset"))
}

/// 参数里填的名字：没给的、给 `null` 的是 `None`（先问），给字的是它。
fn typed_of(params: &Value) -> Result<Option<&str>, Refused> {
    match &params["name"] {
        Value::Null => Ok(None),
        Value::String(text) => Ok(Some(text)),
        _ => Err(bad_value("name")),
    }
}

/// 设置列表（`settings/list`）里「默认预设」那一项的新样子：默认预设被改名、删掉以后跟着变。
fn default_setting(remote: &Remote) -> Value {
    let all = remote.settings().items;
    (all.iter().find(|one| one.key == DEFAULT)).map_or(Value::Null, item)
}

/// 页面上写的那一句（`said`）：改了的照 `words`，没改的 `null`。
fn said(changed: bool, words: &str) -> Value {
    changed.then_some(words).into()
}

/// `presets/tree`：`{preset}`，交回 [`page`]。
pub(super) fn tree(remote: &Remote, params: &Value) -> Result<Value, Refused> {
    Ok(page(remote, &remote.preset_page(preset_of(params)?)?))
}

/// `presets/create`：`{name, base}`。`name` 没给的先问（交回填名字的窗的标题）；`base` 是 `null`、`full`、`bare`。
pub(super) fn create(remote: &Remote, params: &Value) -> Result<Value, Refused> {
    let base = match &params["base"] {
        Value::Null => None,
        Value::String(base) if base == FULL || base == BARE => Some(base.as_str()),
        _ => return Err(bad_value("base")),
    };
    let words = &remote.texts.presets;
    let Some(typed) = typed_of(params)? else {
        remote.preset_can_create()?;
        let title = match base {
            Some(base) => fill(&words.new_from, &[("name", &shown(&remote.texts, base))]),
            None => words.new.clone(),
        };
        let ask = obj([("title", title.into())]);
        return Ok(obj([("created", false.into()), ("ask", ask)]));
    };
    let made = remote.preset_create(typed, base)?;
    let said = fill(&words.created, &[("name", &made.name)]);
    Ok(obj([
        ("created", true.into()),
        ("preset", listing(&made)),
        ("said", said.into()),
        ("setting", default_setting(remote)),
    ]))
}

/// `presets/rename`：`{preset, name}`。`name` 没给的先问（交回改名的窗的标题和原来的名字）；和原来一样的不写（`renamed` 是假）。
pub(super) fn rename(remote: &Remote, params: &Value) -> Result<Value, Refused> {
    let old = preset_of(params)?;
    let words = &remote.texts.presets;
    let Some(typed) = typed_of(params)? else {
        remote.preset_can_rename(old)?;
        let ask = obj([
            ("title", words.name_row.as_str().into()),
            ("value", old.into()),
        ]);
        return Ok(obj([("renamed", false.into()), ("ask", ask)]));
    };
    let (now, changed) = remote.preset_rename(old, typed)?;
    Ok(obj([
        ("renamed", changed.into()),
        ("preset", listing(&now)),
        ("said", said(changed, &words.saved)),
        ("setting", default_setting(remote)),
    ]))
}

/// `presets/delete`：`{preset, how}`。`how` 是 `ask`（不写的同）先交回终端问的那几句；`now` 删。
pub(super) fn delete(remote: &Remote, params: &Value) -> Result<Value, Refused> {
    let name = preset_of(params)?;
    let ask = match &params["how"] {
        Value::Null => true,
        Value::String(how) if how == "ask" => true,
        Value::String(how) if how == "now" => false,
        _ => return Err(bad_value("how")),
    };
    let words = &remote.texts.presets;
    let shown = remote.preset_can_delete(name)?;
    if ask {
        let [title, text, yes, no] = &words.delete_ask;
        let ask = obj([
            ("title", fill(title, &[("name", &shown)]).into()),
            ("text", text.as_str().into()),
            (
                "choices",
                vec![Value::from(yes.as_str()), no.as_str().into()].into(),
            ),
        ]);
        return Ok(obj([("deleted", false.into()), ("ask", ask)]));
    }
    remote.preset_delete(name)?;
    Ok(obj([
        ("deleted", true.into()),
        ("said", fill(&words.deleted, &[("name", &shown)]).into()),
        ("setting", default_setting(remote)),
    ]))
}

/// `presets/set`：`{preset, feature, on}`，交回改完的 [`page`]，另带 `changed`、`said`。
pub(super) fn set(remote: &Remote, params: &Value) -> Result<Value, Refused> {
    let name = preset_of(params)?;
    let feature = params["feature"]
        .as_str()
        .ok_or_else(|| bad_value("feature"))?;
    let on = params["on"].as_bool().ok_or_else(|| bad_value("on"))?;
    let (now, changed) = remote.preset_set(name, feature, on)?;
    Ok(edited(remote, &now, changed))
}

/// `presets/all`：`{preset}`，全开全关，交回改完的 [`page`]，另带 `changed`、`said`。
pub(super) fn all(remote: &Remote, params: &Value) -> Result<Value, Refused> {
    let now = remote.preset_all(preset_of(params)?)?;
    Ok(edited(remote, &now, true))
}

/// 改了一项以后的回答：[`page`] 加 `changed`、`said`（终端状态行那一句「已保存」）。
fn edited(remote: &Remote, now: &Page, changed: bool) -> Value {
    let mut out = page(remote, now);
    if let Some(map) = out.as_object_mut() {
        map.insert("changed".into(), changed.into());
        map.insert("said".into(), said(changed, &remote.texts.presets.saved));
    }
    out
}

/// 去掉前缀以后叫 `name` 的请求写成了配置的话，交回动到的预设名（参数里的 `preset`、回答里的 `preset.id`）：会话正在用的要告诉
/// 应用（`lm2` 的薄壳照它发 `_litemiyu/session/preset/state`）。没写的、不是编辑预设的交回空的。
pub fn touched(name: &str, params: &Value, answer: &Answer) -> Vec<String> {
    let Answer::Done(result) = answer else {
        return Vec::new();
    };
    let wrote = ["created", "renamed", "deleted", "changed"];
    if !name.starts_with("presets/") || !wrote.iter().any(|key| result[*key] == true) {
        return Vec::new();
    }
    let mut out: Vec<String> = Vec::new();
    for one in [&params["preset"], &result["preset"]["id"]] {
        if let Some(one) = one.as_str()
            && !out.iter().any(|have| have == one)
        {
            out.push(one.to_owned());
        }
    }
    out
}
