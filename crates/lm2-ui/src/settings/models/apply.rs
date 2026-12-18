//! 编辑窗存（Miyu 终端 `settings/forms/apply.rs`，蓝图「配置页」第 16 到 19 条、第 24 条）：照窗里的值算出要改的几项。只记
//! 动了的项。不收的交回出错的名字（`errors` 里的键）和要换进 `{name}` 的字。Miyu 先记进草稿再发 `config.set`；LiteMiyu 没有
//! 核心，算出来的交给配置服务一次改完（`keys.rs`）。新填的 key 另交出来：先存进密钥文件，配置里写引用。

use std::borrow::Cow;

use crate::compat::config::key::{fill, names};
use crate::compat::config::secret::{Reference, Secret, valid_env};
use crate::compat::config::{Number, Value};
use crate::compat::settings::Edit;

use super::data::Data;
use super::forms::{Field, Form, Target, Val, Written, name_ok, window_value};
use super::nav::{USES, Use};
use super::pick::Delete;

/// 不收：出错的名字、`{name}` 换成什么。
pub type Refused = (&'static str, String);

/// 算好的一次存。
#[derive(Debug, Default)]
pub struct Applied {
    /// 要改的几项。
    pub edits: Vec<Edit>,
    /// 新填的 key：哪一家（存成后照它起密钥的名字）、明文。
    pub secret: Option<(String, String)>,
    /// 存成了选中哪一样：供应商编号、`供应商/模型`。
    pub select: String,
}

/// 照窗里的值算出要改的几项。
///
/// # Errors
///
/// 编号、名字不合写法，撞了已有的，数字写得不对。
#[optimize(size)]
pub fn apply(form: &Form, view: &Data, written: &Written) -> Result<Applied, Refused> {
    match &form.target {
        Target::Provider(id) => provider(form, id.as_deref(), view, written),
        Target::Model(p, m) => model(form, p, m.as_deref(), view, written),
    }
}

#[optimize(size)]
fn text(value: &str) -> Value {
    Value::Text(Cow::Owned(value.to_string()))
}

#[optimize(size)]
fn provider(
    form: &Form,
    id: Option<&str>,
    view: &Data,
    written: &Written,
) -> Result<Applied, Refused> {
    let typed = form.text(Field::Id).trim().to_string();
    let renamed = id.filter(|id| *id != typed);
    if id.is_none() || renamed.is_some() {
        if !name_ok(&typed) {
            return Err(("bad_id", typed));
        }
        if view.provider(&typed).is_some() {
            return Err(("taken", typed));
        }
    }
    let mut out = Applied::default();
    // 改了编号：照旧编号写着的每一项搬到新编号下，指着它的引用（默认用途、池的成员）跟着换（Miyu 交给核心 `provider.rename`）。
    if let Some(old) = renamed {
        rename(&mut out.edits, written, old, &typed);
    }
    let id = typed;
    let key = |item: &str| fill(&format!("providers.<id>.{item}"), &[&id]);
    let new = id_new(form);
    let auth = form.choice(Field::Auth).unwrap_or("secret");
    let pasted = form.text(Field::Key).trim().to_string();
    if new && auth == "env" && pasted.is_empty() {
        return Err(("need_key", String::new()));
    }
    // 认证选「环境变量」、填的不像变量名（贴进来的 key）：不存，免得明文写进 `config.toml`（清单丙 3）。已经写着、没动的照旧。
    let touched = new || form.moved(Field::Key) || form.moved(Field::Auth);
    if auth == "env" && !pasted.is_empty() && touched && !valid_env(&pasted) {
        return Err(("env_like_key", String::new()));
    }
    let mut set = |key: String, value: Option<Value>| {
        out.edits.retain(|edit| edit.key() != key);
        out.edits.push(match value {
            Some(value) => Edit::Set(key, value),
            None => Edit::Unset(key),
        });
    };
    // 照目录加的：编号和目录的不一样（改成了合写法的、错开的、自己改了的）才写 `catalog`。
    if let Some(catalog) = form.catalog.as_deref().filter(|c| new && *c != id) {
        set(key("catalog"), Some(text(catalog)));
    }
    if new || form.moved(Field::Name) {
        let name = form.text(Field::Name).trim();
        set(key("name"), (!name.is_empty()).then(|| text(name)));
    }
    if new || form.moved(Field::BaseUrl) {
        let url = form.text(Field::BaseUrl).trim();
        let value = match url.strip_prefix("env:") {
            Some(env) => Some(Value::Secret(Reference::Env(env.trim().to_string()))),
            None => (!url.is_empty()).then(|| text(url)),
        };
        set(key("base_url"), value);
    }
    if form.moved(Field::Driver) {
        let driver = form.choice(Field::Driver).filter(|d| !d.is_empty());
        set(key("driver"), driver.map(text));
    }
    if !pasted.is_empty() {
        if auth == "env" {
            set(key("key"), Some(Value::Secret(Reference::Env(pasted))));
        } else {
            out.secret = Some((id.clone(), pasted));
        }
    }
    // 新加的一家什么都没写的（只填了 key、key 又没填）也要在配置里留下它：写对应目录里的哪一家。
    if new && out.edits.is_empty() && out.secret.is_none() {
        let vendor = form.catalog.clone().unwrap_or_else(|| id.clone());
        out.edits.push(Edit::Set(key("catalog"), text(&vendor)));
    }
    out.select = id;
    Ok(out)
}

/// 编号 `old` 改成 `new`：整张表搬过去（[`Edit::Move`]：清单里没有的键、值写错了的也搬，旧编号下面不留；2026-12-03 帮手十五：
/// 原来只搬认得的那几项，留下的几行让核心照样当旧编号那一家在），换引用。
#[optimize(size)]
fn rename(edits: &mut Vec<Edit>, written: &Written, old: &str, new: &str) {
    edits.push(Edit::Move(
        fill("providers.<id>", &[old]),
        fill("providers.<id>", &[new]),
    ));
    let head = format!("{old}/");
    let retarget = |reference: &str| {
        reference
            .strip_prefix(&head)
            .map(|model| format!("{new}/{model}"))
    };
    for (key, value) in written {
        match value {
            Value::Text(reference) if key.starts_with("models.") => {
                if let Some(moved) = retarget(reference) {
                    edits.push(Edit::Set(key.clone(), text(&moved)));
                }
            }
            _ => {}
        }
    }
}

#[optimize(size)]
fn id_new(form: &Form) -> bool {
    form.target == Target::Provider(None)
}

#[optimize(size)]
fn model(
    form: &Form,
    provider: &str,
    name: Option<&str>,
    view: &Data,
    written: &Written,
) -> Result<Applied, Refused> {
    let name = match name {
        Some(n) => n.to_string(),
        None => {
            let n = form.text(Field::Model).trim().to_string();
            if n.is_empty() || n.len() > 128 || n.chars().any(char::is_control) {
                return Err(("need_name", n));
            }
            if view.model(&format!("{provider}/{n}")).is_some() {
                return Err(("taken", n));
            }
            n
        }
    };
    let new = form.target == Target::Model(provider.to_string(), None);
    // 配置里已经有这张表（以前加的、没有 `added`，供应商报得出列表时不显示）：重新添加只补上 `added`，表单没动的格子一格不碰
    // （MM-2：原来照新模型把能收的输入写成表单默认的只收文字，原来写的图片那一项丢了）。
    let fresh = new
        && !names(
            written.keys().map(String::as_str),
            "providers.<id>.models.<model>",
            &[provider],
        )
        .contains(&name);
    let key = |item: &str| {
        fill(
            &format!("providers.<id>.models.<model>.{item}"),
            &[provider, &name],
        )
    };
    // 先查完再写：有一项不收，什么都不改。
    let tokens = |field: Field| -> Result<Option<u64>, Refused> {
        match form.text(field).trim() {
            "" => Ok(None),
            t => window_value(t)
                .map(Some)
                .ok_or(("bad_number", field.name().to_string())),
        }
    };
    let window = tokens(Field::Window)?;
    let max_output = tokens(Field::MaxOutput)?;
    let temperature = match form.text(Field::Temperature).trim() {
        "" => None,
        t => Some(
            t.parse::<f64>()
                .ok()
                .filter(|n| n.is_finite() && *n >= 0.0)
                .ok_or(("bad_number", "temperature".to_string()))?,
        ),
    };
    let mut out = Applied::default();
    let mut set = |key: String, value: Option<Value>| {
        out.edits.push(match value {
            Some(value) => Edit::Set(key, value),
            None => Edit::Unset(key),
        });
    };
    let int = |n: u64| Value::Int(i64::try_from(n).unwrap_or(i64::MAX));
    if fresh || form.moved(Field::Inputs) {
        let row = form.rows.iter().find(|r| r.field == Field::Inputs);
        let picked = match row.map(|r| &r.val) {
            Some(Val::Multi {
                options,
                on: Some(on),
            }) if on.iter().any(|b| *b) => Some(
                options
                    .iter()
                    .zip(on)
                    .filter(|(_, b)| **b)
                    .map(|(o, _)| text(o))
                    .collect::<Vec<_>>(),
            ),
            _ => None,
        };
        set(
            key("inputs"),
            picked.map(|list| Value::List(Cow::Owned(list))),
        );
    }
    if form.moved(Field::Window) {
        set(key("window"), window.map(int));
    }
    if form.moved(Field::MaxOutput) {
        set(key("max_output"), max_output.map(int));
    }
    if form.moved(Field::Effort) {
        let effort = form.choice(Field::Effort).filter(|e| !e.is_empty());
        set(key("effort"), effort.map(text));
    }
    if form.moved(Field::Temperature) {
        set(
            key("temperature"),
            temperature.map(|t| Value::Float(Number::new(t))),
        );
    }
    // 新加的模型一格都没写的：写下它能收文字，配置里才有它（Miyu 新加的模型默认勾着文字）。
    if fresh && out.edits.iter().all(|edit| matches!(edit, Edit::Unset(_))) {
        out.edits = vec![Edit::Set(
            key("inputs"),
            Value::List(Cow::Owned(vec![text("text")])),
        )];
    }
    // 手动加的记一笔（MM-1）：报得出列表的那一家也照样列它。改资料时不碰这一格。
    if new {
        out.edits.push(Edit::Set(key("added"), Value::Bool(true)));
    }
    out.select = format!("{provider}/{name}");
    Ok(out)
}

/// 算好的一次存里新填的 key（从 `popup_keys.rs` 的 `save_models_form` 抽出来，ACP 的设置扩展也照它存，`crate::remote`）：
/// 密钥的名字照编号起、和 `taken`（密钥文件里已有的名字）错开，配置里写引用（加进 `applied.edits`）。交回要交给写线程的
/// 编号、预计存成的名字、明文；没有新填的 key 的是 `None`。
///
/// # Errors
///
/// key 里有控制字符、接不出不撞的名字：`bad_key`。
#[optimize(size)]
pub fn secret(
    applied: &mut Applied,
    taken: &std::collections::BTreeSet<String>,
) -> Result<Option<(String, String, Secret)>, &'static str> {
    let Some((id, pasted)) = applied.secret.take() else {
        return Ok(None);
    };
    let value = Secret::new(&pasted).map_err(|_| "bad_key")?;
    let name =
        crate::compat::settings::free_name(&id, |name| taken.contains(name)).ok_or("bad_key")?;
    applied.edits.push(Edit::Set(
        fill("providers.<id>.key", &[&id]),
        Value::Secret(Reference::Secret(name.clone())),
    ));
    Ok(Some((id, name, value)))
}

/// 删一家供应商、一个模型要改的几项（[`deletes`]）。
#[derive(Debug, Default)]
pub struct Deleted {
    /// 要改的几项：那一样在配置里写着的键，连同指着它的用途。
    pub edits: Vec<Edit>,
    /// 连带清掉了哪几种用途（照 [`USES`] 的先后）；没有指着它的是空的。
    pub cleared: Vec<Use>,
}

/// 引用 `reference`（`models.chat` 这类那一行的值）指不指着要删的那一样：删一家的是这一家的任何一个模型（`<编号>/…`），删
/// 一个模型的是这一个（`<编号>/<模型>`）。写成模型分级一档（`@flagship`）的不算：那一档指着它的另清。
#[optimize(size)]
pub fn points_at(ask: &Delete, reference: &str) -> bool {
    match ask {
        Delete::Provider(id) => reference
            .strip_prefix(id.as_str())
            .is_some_and(|rest| rest.starts_with('/')),
        Delete::Model(p, m) => reference
            .strip_prefix(p.as_str())
            .and_then(|rest| rest.strip_prefix('/'))
            .is_some_and(|rest| rest == m),
    }
}

/// 删一家供应商、一个模型（DP-1，2026-12-10 项目主人：删了一家以后指着它的默认模型还留着，「严重影响使用」）：配置里那一张表
/// 下面写着的全删，清单里没有的键、值写错了的也删（[`Edit::Drop`]；2026-12-03 帮手十四：原来只删认得的那几项，留下的几行让核心
/// 照样当这一家在）；默认对话模型、默认多模态模型、模型分级三档里指着它的（[`points_at`]）一并清掉，同一次写。设置页「删除」那一下
/// 和 ACP 的设置扩展（`crate::remote` 的删一家、删一个模型）都照它算。密钥文件里的照留着（别处可能还引用它）；会话日志里记着的
/// 模型不动。
#[optimize(size)]
pub fn deletes(ask: &Delete, written: &Written) -> Deleted {
    let table = match ask {
        Delete::Provider(id) => fill("providers.<id>", &[id]),
        Delete::Model(p, m) => fill("providers.<id>.models.<model>", &[p, m]),
    };
    let mut out = Deleted {
        edits: vec![Edit::Drop(table)],
        cleared: Vec::new(),
    };
    for usage in USES {
        if let Some(Value::Text(reference)) = written.get(usage.key())
            && points_at(ask, reference)
        {
            out.edits.push(Edit::Unset(usage.key().to_string()));
            out.cleared.push(usage);
        }
    }
    out
}
