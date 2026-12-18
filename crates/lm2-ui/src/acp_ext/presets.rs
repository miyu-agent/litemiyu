//! 列预设（`_litemiyu/presets/list`）、开会话时指定预设（`session/new` 的 `_meta.litemiyu.preset`），2026-12-07 帮手一百一十四。
//!
//! 列表照终端 `/preset` 的框（`app/presets.rs`、`ui/preset_list.rs`）：自带的两个在前，自己定义的照名字排（同一个
//! [`crate::compat::presets::read`]）；名字照终端写的（自带的「全部功能」「无功能」照界面语言，自己定义的是它在配置里的名字）；
//! 每一行后面的记号「自带」「默认」「当前会话」的字一起给，应用照终端拼。默认预设写的名字现在没有了的，照终端当成全部功能，另给写的
//! 那个名字。指定预设照终端 `/new <名字>`（[`lm2_core::presets::choose`]：自带的两个，或者配置里自己定义的），没有的回
//! `unknown_preset`，话是终端那一句「没有预设「名字」」。

use lm2_core::presets::{BARE, Chosen, FULL};
use lm2_core::setup::Paths;

use super::{Refusal, chosen_language, obj, said, texts};
use crate::config::Texts;
use crate::json::Value;

/// 能力号 `_meta.litemiyu.presets`：1 是列预设、开会话时指定预设；2 另能在会话里换预设（`_litemiyu/session/preset`）；3 另能编辑预设
/// （`_litemiyu/presets/tree`、`create`、`rename`、`delete`、`set`、`all`，`remote/presets.rs`，帮手一百二十五）。
pub const VERSION: u64 = 3;

/// `presets/list` 的回答：`{"presets": [{"id", "name", "builtin", "default"}…], "default": 用的默认预设, "missingDefault": 写的
/// 默认预设已经没了时写的那个名字（不然是 null）, "marks": {"builtin", "default", "current", "join"}}`。
#[optimize(size)]
pub(super) fn list(paths: &Paths, texts: &Texts) -> Value {
    let listed = crate::compat::presets::read(paths);
    let default = listed.effective_default().to_owned();
    let presets: Vec<Value> = listed
        .names()
        .map(|id| {
            obj([
                ("id", id.into()),
                ("name", shown_name(id, texts).into()),
                ("builtin", (id == FULL || id == BARE).into()),
                ("default", (id == default).into()),
            ])
        })
        .collect();
    let missing = match listed.default_missing() {
        true => Value::from(listed.default.as_str()),
        false => Value::Null,
    };
    let [builtin, default_mark, current] = &texts.presets.marks;
    let marks = obj([
        ("builtin", builtin.as_str().into()),
        ("default", default_mark.as_str().into()),
        ("current", current.as_str().into()),
        ("join", texts.presets.marks_join.as_str().into()),
    ]);
    obj([
        ("presets", Value::Array(presets)),
        ("default", default.into()),
        ("missingDefault", missing),
        ("marks", marks),
    ])
}

/// 终端写的名字：自带的两个照界面语言，自己定义的照原样。
#[optimize(size)]
fn shown_name(id: &str, texts: &Texts) -> String {
    match id {
        FULL => texts.presets.full.clone(),
        BARE => texts.presets.bare.clone(),
        other => other.to_owned(),
    }
}

/// `session/new` 的参数里要的预设（`_meta.litemiyu.preset`）：没给的（或者给的是 `null`）是 `None`，照默认预设开（同原来）；
/// 给了的照这一刻的配置查。`language` 是调的一方起来时认的语言（话照配置里的 `ui.language`，没选的照它）。
///
/// # Errors
///
/// 给的不是一段字（`bad_value`，话「「preset」的值不对」）、没有这个预设（`unknown_preset`，话同终端 `/new <名字>`）、读不了界面的字。
#[optimize(size)]
pub fn wanted(paths: &Paths, language: &str, params: &Value) -> Result<Option<Chosen>, Refusal> {
    let given = &params["_meta"]["litemiyu"]["preset"];
    match given.is_null() {
        true => Ok(None),
        false => named(paths, language, given).map(Some),
    }
}

/// 参数里的一个预设名 `given`（一段字）照这一刻的配置查：自带的两个，或者配置里自己定义的（同终端 `/new <名字>`、`/preset`）。
///
/// # Errors
///
/// 不是一段字（`bad_value`）、没有这个预设（`unknown_preset`，话同终端「没有预设「名字」」）、读不了界面的字。
#[optimize(size)]
pub fn named(paths: &Paths, language: &str, given: &Value) -> Result<Chosen, Refusal> {
    let language = chosen_language(paths, language);
    let Some(name) = given.as_str() else {
        let said = said(language, "bad_value", "preset");
        return Err(Refusal::params("preset", "bad_value", said));
    };
    let doc = (lm2_core::setup::config(paths).ok().flatten()).unwrap_or_default();
    match lm2_core::presets::choose(&doc, name) {
        Some(chosen) => Ok(chosen),
        None => {
            let texts = texts(language)?;
            let said = (texts.presets.unknown).replace("{name}", &crate::cli::clean(name));
            Err(Refusal::params("preset", "unknown_preset", said))
        }
    }
}

/// 「没有预设「名字」」（终端 `/new <名字>` 那一句，照语言 `language`）：编辑预设时要的预设没有也说它（`remote/presets.rs`，终端
/// 碰到它什么都不说）。读不了界面的字的是 `None`。
#[optimize(size)]
pub(crate) fn unknown_said(language: &str, name: &str) -> Option<String> {
    let texts = texts(language).ok()?;
    Some((texts.presets.unknown).replace("{name}", &crate::cli::clean(name)))
}

/// 会话钉着的预设给人看的样子 `{"id", "name", "state"}`：`name` 照终端写的（`app::presets::named`：自带的照界面语言，改过了、
/// 删了的带上说明），`state` 是和这一刻配置里同名的那一张比的 `same`、`changed`、`gone`（同终端侧边栏、`/status`）。Android 上开会话
/// 的回答里那一格（`remote/preset.rs`）也照它。应急模式不说：`None`。
#[optimize(size)]
pub(crate) fn shown(texts: &Texts, paths: &Paths, chosen: &Chosen) -> Option<Value> {
    use crate::core::{PinState, Pinned};
    use lm2_core::presets::{Compared, compare};
    if lm2_core::rescue::on() {
        return None;
    }
    let text = std::fs::read_to_string(paths.config_file()).unwrap_or_default();
    let doc = lm2_core::toml::parse(text.trim_start_matches('\u{feff}')).unwrap_or_default();
    let (state, said) = match compare(chosen, &doc) {
        Compared::Same => (PinState::Same, "same"),
        Compared::Changed => (PinState::Changed, "changed"),
        Compared::Gone => (PinState::Gone, "gone"),
    };
    let pinned = Pinned {
        name: chosen.name().to_owned(),
        state,
    };
    let name = crate::app::presets::named(&pinned, texts);
    Some(obj([
        ("id", chosen.name().into()),
        ("name", name.into()),
        ("state", said.into()),
    ]))
}

/// 会话里换成 `to` 要给人看的几样（`_litemiyu/session/preset`，帮手一百一十四）：换以前问的那一句和三个选项（终端 `/preset` 的框里
/// 问的：`presets.ask`、`ask_choices`）、换成了以后的那一句（`presets.switched_to`「预设已换成「名字」」）、换成以后的样子
/// （[`shown`]；应急模式下是 `null`）。
#[derive(Debug, Clone, PartialEq)]
pub struct Switching {
    pub ask: Value,
    pub said: String,
    pub shown: Value,
}

/// 照这一刻的配置、语言拼 [`Switching`]。
///
/// # Errors
///
/// 读不了界面的字（安装坏了）。
#[optimize(size)]
pub fn switching(paths: &Paths, language: &str, to: &Chosen) -> Result<Switching, Refusal> {
    let texts = texts(chosen_language(paths, language))?;
    let words = &texts.presets;
    let choices: Vec<Value> = (words.ask_choices.iter())
        .map(|c| c.as_str().into())
        .collect();
    let ask = obj([
        ("text", words.ask.as_str().into()),
        ("choices", Value::Array(choices)),
    ]);
    let said = (words.switched_to).replace("{name}", &shown_name(to.name(), &texts));
    let shown = shown(&texts, paths, to).unwrap_or(Value::Null);
    Ok(Switching { ask, said, shown })
}

/// 把 `name` 记成默认预设（同终端 `/preset` 的回车：`sessions.default` 写成这个名字，照设置界面的写法，配置里原有的别的字不变）。
///
/// # Errors
///
/// 配置读不懂、写不进：给人看的话照设置界面的「没存成：为什么」。
#[optimize(size)]
pub fn set_default(paths: &Paths, language: &str, name: &str) -> Result<(), Refusal> {
    use crate::compat::settings::{Edit, Settings as Service};
    let language = chosen_language(paths, language);
    let texts = crate::settings::texts::Texts::load(language).map_err(|e| Refusal::internal(&e))?;
    let failed = |error: &dyn std::fmt::Display| {
        let why = crate::human::why::table(language).say(&error.to_string());
        Refusal::internal(&crate::settings::texts::fill(
            &texts.failed,
            &[("why", &why)],
        ))
    };
    let service = Service::new(paths.clone(), |name| std::env::var(name).ok());
    let snapshot = service.read().map_err(|e| failed(&e))?;
    let value = crate::compat::config::Value::Text(std::borrow::Cow::Owned(name.to_owned()));
    let edits = vec![Edit::Set(lm2_core::presets::DEFAULT.to_owned(), value)];
    service
        .preview(&snapshot, &edits, &[])
        .map_err(|e| failed(&e))?;
    crate::settings::write_edits(&service, edits, None).map_err(|e| failed(&e))?;
    Ok(())
}
