//! 设置扩展的模型这一层（2026-12-04 帮手四十二，约定「核心经 ACP 补的几样（续）」第四节）：`models/add`、`models/update`、
//! `models/remove` 的参数拆成门面要的，回改完的那一家（供应商对象）；`providers/list` 里每个模型多带的那五项也在这里拼。

use super::{bad_value, obj, optional};
use crate::json::Value;
use crate::remote::{Item, Items, ModelChange, Refused, Remote};

/// `_litemiyu/models/add`：`{"provider", "model", 五项…}`，回这一家。
pub(super) fn add(remote: &Remote, params: &Value) -> Result<Value, Refused> {
    let (provider, model) = named(params)?;
    remote.add_model(provider, model, &change(params)?)?;
    Ok(super::providers::found(remote, provider))
}

/// `_litemiyu/models/update`：给了的几项改，给 `null` 的恢复成不写，回这一家。
pub(super) fn update(remote: &Remote, params: &Value) -> Result<Value, Refused> {
    let (provider, model) = named(params)?;
    remote.update_model(provider, model, &change(params)?)?;
    Ok(super::providers::found(remote, provider))
}

/// `_litemiyu/models/remove`：`{"provider", "model"}`，只删手动加的，回这一家。指着它的默认模型、模型分级一并清掉（DP-1），
/// 清掉了的另带 `cleared`（配置键）；没有的不带。
pub(super) fn remove(remote: &Remote, params: &Value) -> Result<Value, Refused> {
    let (provider, model) = named(params)?;
    let cleared = remote.remove_model(provider, model)?;
    let mut found = super::providers::found(remote, provider);
    super::providers::with_cleared(&mut found, cleared);
    Ok(found)
}

/// 参数里的 `provider`、`model`（都得是字）。
fn named(params: &Value) -> Result<(&str, &str), Refused> {
    let provider = params["provider"]
        .as_str()
        .ok_or_else(|| bad_value("provider"))?;
    let model = params["model"].as_str().ok_or_else(|| bad_value("model"))?;
    Ok((provider, model))
}

/// 参数里的五项：省掉的不动，`null` 的恢复成不写；数照编辑窗里打的字交给门面（整数、小数、`"128k"` 这样的字都收）。
fn change(params: &Value) -> Result<ModelChange, Refused> {
    let inputs = match params.get("inputs") {
        None => None,
        Some(Value::Null) => Some(None),
        Some(Value::Array(all)) => Some(Some(
            all.iter()
                .map(|one| one.as_str().map(str::to_string))
                .collect::<Option<Vec<_>>>()
                .ok_or_else(|| bad_value("inputs"))?,
        )),
        Some(_) => return Err(bad_value("inputs")),
    };
    Ok(ModelChange {
        inputs,
        window: number(params, "window")?,
        max_output: number(params, "maxOutput")?,
        effort: optional(params, "effort")?,
        temperature: number(params, "temperature")?,
    })
}

/// 一格数：没给的是 `None`，`null` 的是 `Some(None)`，数和字照字交出去（校验在编辑窗那一份里）；别的写法不收。
fn number(params: &Value, field: &'static str) -> Result<Option<Option<String>>, Refused> {
    match params.get(field) {
        Some(Value::Number(n)) => Ok(Some(Some(n.to_string()))),
        _ => optional(params, field),
    }
}

/// 供应商对象里一个模型多带的五格（约定第四节）。`sourceLabel` 照来源名取终端编辑窗写的那几个字。
pub(super) fn items(remote: &Remote, items: &Items) -> [(&'static str, Value); 5] {
    let label = |source: Option<&'static str>| -> Value {
        source.map_or(Value::Null, |s| remote.texts.models.source(s).into())
    };
    let item = |item: Item<Value>| -> Value {
        obj([
            ("value", item.value.unwrap_or(Value::Null)),
            ("own", item.own.unwrap_or(Value::Null)),
            ("inherited", item.inherited.unwrap_or(Value::Null)),
            ("source", item.source.into()),
            ("sourceLabel", label(item.source)),
        ])
    };
    let list =
        |list: Vec<String>| -> Value { Value::Array(list.into_iter().map(Value::from).collect()) };
    let mut temperature = item(map(&items.temperature, |t| (*t).into()));
    super::put(
        &mut temperature,
        "supported",
        items.takes_temperature.into(),
    );
    [
        ("inputs", item(map(&items.inputs, |l| list(l.clone())))),
        ("window", item(map(&items.window, |n| (*n).into()))),
        ("maxOutput", item(map(&items.max_output, |n| (*n).into()))),
        ("effort", item(map(&items.effort, |e| e.as_str().into()))),
        ("temperature", temperature),
    ]
}

/// 一项的几个值换成 JSON。
fn map<T>(item: &Item<T>, to: impl Fn(&T) -> Value) -> Item<Value> {
    Item {
        value: item.value.as_ref().map(&to),
        own: item.own.as_ref().map(&to),
        inherited: item.inherited.as_ref().map(&to),
        source: item.source,
    }
}
