//! 设置扩展的供应商、默认模型：参数拆成门面要的，结果拼成约定里的样子（2026-12-03 帮手五写在 `lm2` 的 `cli/acp/ext/`，帮手十一
//! 原样挪过来）。

use std::time::Duration;

use lm2_core::turn::Cancel;

use super::{bad_value, cancelled, flag, obj, optional, put, said, string};
use crate::json::Value;
use crate::remote::{NewProvider, Provider, ProviderChange, Refused, Remote, Vendor};

/// `_litemiyu/providers/list`：配置里的供应商、两个默认模型、配置读不懂的原因。
pub(super) fn list(remote: &Remote) -> Value {
    let listed = remote.providers();
    let providers: Vec<Value> = listed
        .providers
        .iter()
        .map(|p| provider(remote, p))
        .collect();
    obj([
        ("providers", providers.into()),
        ("chat", listed.chat.into()),
        ("vision", listed.vision.into()),
        ("broken", listed.broken.into()),
    ])
}

/// `_litemiyu/models/default`：两个都可省（不动）、给 `null` 的清掉；不带参数就是只读。
pub(super) fn defaults(remote: &Remote, params: &Value) -> Result<Value, Refused> {
    let chat = optional(params, "chat")?;
    let vision = optional(params, "vision")?;
    let (chat, vision) = remote.defaults(chat, vision)?;
    Ok(obj([("chat", chat.into()), ("vision", vision.into())]))
}

/// 加、改完以后拉这一家的模型列表最多等多久（约定：最多等 10 秒）。
const LISTING: Duration = Duration::from_secs(10);

/// `refresh` 拉模型列表最多等多久（同设置页在后台拉列表的 30 秒，`settings/lists.rs` 的 `WAIT`）。
const REFRESHING: Duration = Duration::from_secs(30);

/// `_litemiyu/providers/add`：`{"catalog", "key"}` 照目录加，`{"custom": {…}}` 自定义。写完拉一次模型列表（拉不到不算出错），
/// 回供应商对象、另带 `modelsError`。
pub(super) fn add(remote: &Remote, params: &Value, cancel: &Cancel) -> Result<Value, Refused> {
    let new = match (params.get("catalog"), params.get("custom")) {
        (Some(_), None) => NewProvider {
            catalog: string(params, "catalog")?,
            key: string(params, "key")?,
            ..NewProvider::default()
        },
        (None, Some(custom)) if custom.is_object() => NewProvider {
            id: string(custom, "id")?,
            name: string(custom, "name")?,
            base_url: string(custom, "baseUrl")?,
            driver: string(custom, "driver")?,
            key: string(custom, "key")?,
            key_env: string(custom, "keyEnv")?,
            catalog: None,
        },
        _ => return Err(bad_value("catalog")),
    };
    if cancel.is_cancelled() {
        return Err(cancelled());
    }
    let id = remote.add(new)?;
    listed(remote, &id, cancel)
}

/// `_litemiyu/providers/update`：只改给了的字段，给 `null` 的恢复成不写。回同 `add`。
pub(super) fn update(remote: &Remote, params: &Value, cancel: &Cancel) -> Result<Value, Refused> {
    let id = params["id"].as_str().ok_or_else(|| bad_value("id"))?;
    let change = ProviderChange {
        name: optional(params, "name")?,
        base_url: optional(params, "baseUrl")?,
        driver: optional(params, "driver")?,
        key: optional(params, "key")?,
    };
    if cancel.is_cancelled() {
        return Err(cancelled());
    }
    remote.update(id, change)?;
    listed(remote, id, cancel)
}

/// `_litemiyu/providers/refresh`：`{"id"}`，重新拉这一家的模型列表（最多等 30 秒，同设置页在后台拉的那一下；同终端 `/model`
/// 每家一分钟最多拉一次，一分钟以内拉过的照存下的回，`Remote::fetch_models_due`），再照终端列 `/model` 时的规矩办目录的事（缺的补、旧过 `every` 的刷新，上次没取到的隔一阵再试，`remote::catalog::Tries::now`；取不到
/// 不算出错），回供应商对象。手机应用打开换模型的面板、进设置的「供应商和模型」页时调它。拉不到列表的照约定回 `-32050`。
pub(super) fn refresh(remote: &Remote, params: &Value, cancel: &Cancel) -> Result<Value, Refused> {
    let id = params["id"].as_str().ok_or_else(|| bad_value("id"))?;
    let fetched = remote.fetch_models_due(id, REFRESHING, cancel);
    if !cancel.is_cancelled() {
        let _ = crate::remote::catalog::TRIES.now(remote.paths(), cancel);
    }
    fetched?;
    if cancel.is_cancelled() {
        return Err(cancelled());
    }
    Ok(shown(remote, id, None))
}

/// `_litemiyu/providers/test`：`{"id", "model"}`（`model` 可省），回 `{ok, model, detail}`。
pub(super) fn test(remote: &Remote, params: &Value, cancel: &Cancel) -> Result<Value, Refused> {
    let id = params["id"].as_str().ok_or_else(|| bad_value("id"))?;
    let model = string(params, "model")?;
    let tested = remote.test(id, model.as_deref(), cancel)?;
    Ok(obj([
        ("ok", tested.ok.into()),
        ("model", tested.model.into()),
        ("detail", tested.detail.into()),
    ]))
}

/// `_litemiyu/providers/catalog`：`{"refresh"}`（可省），回能添加的供应商；取不到的 `available` 为假、带 `error`。
pub(super) fn catalog(remote: &Remote, params: &Value, cancel: &Cancel) -> Result<Value, Refused> {
    let refresh = flag(params, "refresh")?;
    let got = remote.catalog(refresh, cancel)?;
    let vendors = |list: &[Vendor]| -> Value {
        let all: Vec<Value> = list
            .iter()
            .map(|v| {
                let env: Vec<Value> = v.env.iter().map(|e| e.as_str().into()).collect();
                obj([
                    ("id", v.id.as_str().into()),
                    ("name", v.name.as_str().into()),
                    ("supported", v.supported.into()),
                    ("env", env.into()),
                ])
            })
            .collect();
        all.into()
    };
    Ok(obj([
        ("available", got.available.into()),
        ("featured", vendors(&got.featured)),
        ("all", vendors(&got.all)),
        ("error", got.error.into()),
    ]))
}

/// `_litemiyu/providers/remove`：`{"id", "forgetKey"}`。
pub(super) fn remove(remote: &Remote, params: &Value) -> Result<Value, Refused> {
    let id = params["id"].as_str().ok_or_else(|| bad_value("id"))?;
    let forget = flag(params, "forgetKey")?;
    let cleared = remote.remove(id, forget)?;
    let mut answer = obj([]);
    with_cleared(&mut answer, cleared);
    Ok(answer)
}

/// 删一家、一个模型时连带清掉了指着它的设置（DP-1）：回答里另带 `cleared`，列清掉了的配置键（`models.chat`、
/// `models.vision`、`models.flagship`、`models.normal`、`models.lite` 里的几个，照这个先后）；什么都没清的不带，回答照旧。
pub(super) fn with_cleared(answer: &mut Value, cleared: Vec<String>) {
    if !cleared.is_empty() {
        let keys: Vec<Value> = cleared.into_iter().map(Value::from).collect();
        put(answer, "cleared", keys.into());
    }
}

/// 写完以后：拉一次这一家的模型列表，它的模型资料本地没有的照目录补取（取不到不算出错，`Remote::want_facts`），回供应商对象、
/// 另带 `modelsError`（拉不到列表的原因，拉到了是 `null`）。
fn listed(remote: &Remote, id: &str, cancel: &Cancel) -> Result<Value, Refused> {
    let fetched = remote.fetch_models(id, LISTING, cancel);
    if !cancel.is_cancelled() {
        // 取没取成都照样回：取不到的窗口、看图照配置的。
        let _ = remote.want_facts(cancel);
    }
    // 拉的时候被取消了：回「请求被取消」（约定），已经写进配置的不撤回。
    if cancel.is_cancelled() {
        return Err(cancelled());
    }
    let failed = fetched.err().map(|refused| {
        refused
            .message
            .unwrap_or_else(|| said(&remote.language, refused.reason, refused.field))
    });
    Ok(shown(remote, id, failed))
}

/// 改完、拉完以后的这一家（供应商对象，另带 `modelsError`）；列表里找不到的只有编号。
fn shown(remote: &Remote, id: &str, failed: Option<String>) -> Value {
    let mut out = found(remote, id);
    put(&mut out, "modelsError", failed.into());
    out
}

/// 这一刻的这一家（供应商对象）；列表里找不到的只有编号。
pub(super) fn found(remote: &Remote, id: &str) -> Value {
    let found = remote
        .providers()
        .providers
        .into_iter()
        .find(|p| p.id == id);
    found.map_or_else(|| obj([("id", id.into())]), |p| provider(remote, &p))
}

/// 约定里的「供应商对象」。用不了、门面又没有现成的话说原因的（key 取不到），照 `no_key` 那一句说。
fn provider(remote: &Remote, p: &Provider) -> Value {
    let reason = match (&p.reason, p.usable) {
        (Some(reason), _) => Some(reason.clone()),
        (None, false) => Some(said(&remote.language, "no_key", "")),
        (None, true) => None,
    };
    let models: Vec<Value> = p
        .models
        .iter()
        .map(|m| {
            let efforts: Vec<Value> = m.efforts.iter().map(|e| e.as_str().into()).collect();
            let mut one = obj([
                ("id", m.id.as_str().into()),
                ("name", m.name.as_str().into()),
                ("selectable", m.selectable.into()),
                ("images", m.images.into()),
                ("efforts", efforts.into()),
                ("custom", m.custom.into()),
            ]);
            for (key, value) in super::models::items(remote, &m.items) {
                put(&mut one, key, value);
            }
            one
        })
        .collect();
    obj([
        ("id", p.id.as_str().into()),
        ("name", p.name.as_str().into()),
        ("catalog", p.catalog.clone().into()),
        ("driver", p.driver.clone().into()),
        ("baseUrl", p.base_url.clone().into()),
        ("key", p.key.into()),
        ("usable", p.usable.into()),
        ("reason", reason.into()),
        ("models", models.into()),
        ("modelsFetchedAt", p.fetched_at.clone().into()),
        ("reported", p.reported.into()),
    ])
}
