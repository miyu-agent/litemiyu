//! 会话的配置项（`configOptions`：「模型」，照 litemiyu `cli/acp/session.rs` 的 `config_options`；「思考程度」是 litemiyu2 加的）
//! 和会话列表（`session/list`，照 `mod.rs` 的 `list`）。
//!
//! 能选的模型照全屏 `/model` 那一框的排法（`lm2-ui` 的 `core/engine/models.rs`）：供应商报得出自己的模型列表的（存下的、不是空的）
//! 照它的列表列，另加手动加的（`added = true`，`lm2_core::models::reported`）；报不出的列配置里写的、正在用的（`models.chat`、`models.vision`）、模型目录里那一家的。配置里写了 key、取不到
//! 的那一家不能选。

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};

use lm2_core::models;
use lm2_core::setup::{self, Paths};
use lm2_core::store;
use lm2_ui::json::Value;

use super::Server;
use super::rpc::{self, obj, put};

impl Server {
    /// `session/list`（2026-12-07 帮手一百一十四从 `mod.rs` 挪来腾行数）：一页交完，从来不发翻页的记号，带着记号来的照参数不对回。
    pub(super) fn list(&self, id: &Value, params: &Value) {
        if !params["cursor"].is_null() {
            let message = self.words().get("acp.bad_cursor");
            return self.rpc().error(id, rpc::INVALID_PARAMS, message, None);
        }
        let listed = Paths::from_env().and_then(|p| list(&p, params["cwd"].as_str()));
        match listed {
            Ok(result) => self.rpc().result(id, result),
            Err(message) => self
                .rpc()
                .error(id, rpc::INTERNAL, &self.why(&message), None),
        }
    }
}

/// 一个能列出来的模型。
pub struct Choice {
    /// `供应商/模型`。
    pub reference: String,
    pub name: String,
    pub detail: String,
    /// 有 key、能选。
    pub pickable: bool,
}

/// 照这一刻的配置排出能选的模型。读不了配置的是空的。
pub fn choices(paths: &Paths) -> Vec<Choice> {
    let Ok(Some(doc)) = setup::config(paths) else {
        return Vec::new();
    };
    let mut out = Vec::new();
    for id in models::providers(&doc) {
        // 推不出地址的那一家不列（同旧程序，`setup/usable.rs`）。
        if !setup::usable::reachable(paths, &doc, &id) {
            continue;
        }
        let key = models::key(paths, &doc, &id);
        let pickable = !(key.written && key.value.is_none());
        let mut listed: BTreeSet<String> = BTreeSet::new();
        match stored(paths, &id).filter(|list| !list.is_empty()) {
            // 报上来的，加上手动加的（`added = true`，MM-1）。
            Some(list) => listed.extend(
                models::reported(&list, models::added_models(&doc, &id))
                    .into_iter()
                    .map(|(name, _)| name),
            ),
            None => {
                listed.extend(models::written_models(&doc, &id));
                let prefix = format!("{id}/");
                for key in ["chat", "vision", "flagship", "normal", "lite"] {
                    if let Some(used) = doc
                        .str(&["models", key])
                        .and_then(|r| r.strip_prefix(&prefix))
                    {
                        listed.insert(used.to_owned());
                    }
                }
                listed.extend(models::catalog_models(paths, &doc, &id));
            }
        }
        for model in listed {
            let reference = format!("{id}/{model}");
            let named = doc
                .str(&["providers", &id, "models", &model, "name"])
                .map(str::to_owned);
            let detail = match named {
                None => id.clone(),
                Some(_) => reference.clone(),
            };
            out.push(Choice {
                name: named.unwrap_or_else(|| model.clone()),
                reference,
                detail,
                pickable,
            });
        }
    }
    out
}

/// 存下的这一家的模型列表（`<缓存>/models/providers/<编号>.json` 的 `models[].id`）；没有的、读不懂的是 `None`。
fn stored(paths: &Paths, id: &str) -> Option<Vec<String>> {
    let path = paths
        .model_cache()
        .join("providers")
        .join(format!("{id}.json"));
    let text = std::fs::read_to_string(path).ok()?;
    let json: Value = lm2_ui::json::from_str(&text).ok()?;
    json["models"]
        .as_array()?
        .iter()
        .map(|m| m["id"].as_str().map(str::to_owned))
        .collect()
}

/// 这个模型现在能不能选：在列出来的里面、有 key。
pub fn offers(choices: &[Choice], reference: &str) -> bool {
    choices
        .iter()
        .any(|c| c.reference == reference && c.pickable)
}

/// 「默认」那一项的值（会话不自己定，跟着配置；同全屏 `/effort` 的第一行）。
pub const EFFORT_DEFAULT: &str = "default";

/// 「思考程度」那一项要的：这个模型有哪几档、会话自己定的那一档、给人看的名字（项的名字、「默认」）。
pub struct Effort<'a> {
    pub levels: &'a [String],
    pub chosen: Option<&'a str>,
    pub name: &'a str,
    pub default: &'a str,
}

/// 「思考程度」一项（`category: thought_level`，规范 v1 的会话配置项）：第一行「默认」，接着是这个模型的每一档（同全屏
/// `/effort` 那一框）。会话定的那一档这个模型没有的（换过模型），现在用的照「默认」显示。模型一档都没有的不列这一项
/// （同全屏「这个模型没有可选的思考程度」）。
pub fn effort_option(effort: &Effort<'_>) -> Option<Value> {
    if effort.levels.is_empty() {
        return None;
    }
    let current = effort
        .chosen
        .filter(|c| effort.levels.iter().any(|l| l == c))
        .unwrap_or(EFFORT_DEFAULT);
    let mut options = vec![obj([
        ("value", EFFORT_DEFAULT.into()),
        ("name", effort.default.into()),
    ])];
    options.extend(
        effort
            .levels
            .iter()
            .map(|l| obj([("value", l.as_str().into()), ("name", l.as_str().into())])),
    );
    Some(obj([
        ("id", "effort".into()),
        ("name", effort.name.into()),
        ("category", "thought_level".into()),
        ("type", "select".into()),
        ("currentValue", current.into()),
        ("options", options.into()),
    ]))
}

/// 会话的配置项：「模型」一项（名字 `name`），能选的是列出来、有 key 的；现在用的 `current` 不在里面的（配置改过）也列上，不然
/// 编辑器没法显示它。还没有模型的（没有默认的聊天模型时开的会话，DP-1b：`current` 是空的）那一项写 `unset`。模型有思考程度的，
/// 后面接「思考程度」一项（[`effort_option`]）。
pub fn config_options(
    choices: &[Choice],
    current: &str,
    (name, unset): (&str, &str),
    effort: &Effort<'_>,
) -> Value {
    let mut options: Vec<Value> = choices
        .iter()
        .filter(|c| c.pickable)
        .map(|c| {
            obj([
                ("value", c.reference.as_str().into()),
                ("name", c.name.as_str().into()),
                ("description", c.detail.as_str().into()),
            ])
        })
        .collect();
    if !offers(choices, current) {
        let shown = if current.is_empty() { unset } else { current };
        options.insert(0, obj([("value", current.into()), ("name", shown.into())]));
    }
    let model = obj([
        ("id", "model".into()),
        ("name", name.into()),
        ("category", "model".into()),
        ("type", "select".into()),
        ("currentValue", current.into()),
        ("options", options.into()),
    ]);
    Value::Array(
        std::iter::once(model)
            .chain(effort_option(effort))
            .collect(),
    )
}

/// `session/list`：磁盘上的会话，最近有动静的在前；`only` 给了的只列那个工作目录的（两边都解开链接再比）。每一项是编号、
/// 工作目录、最后有动静的时刻，和标题（没起标题的写第一句话的第一行，两样都没有的不写）。
pub fn list(paths: &Paths, only: Option<&str>) -> Result<Value, String> {
    let only = only.map(|cwd| same_place(Path::new(cwd)));
    let listed = store::list(&paths.data).map_err(|e| e.to_string())?;
    let sessions: Vec<Value> = listed
        .into_iter()
        .filter(|m| {
            only.as_ref()
                .is_none_or(|only| same_place(Path::new(&m.cwd)) == *only)
        })
        .map(|m| {
            let mut entry = obj([
                ("sessionId", m.id.as_str().into()),
                ("cwd", m.cwd.as_str().into()),
                ("updatedAt", stamp(m.updated).into()),
            ]);
            let title = match m.title.is_empty() {
                true => m.preview,
                false => m.title,
            };
            if !title.is_empty() {
                put(&mut entry, "title", title.into());
            }
            // 留着几封别的会话发来的话（`session/peers.rs`，只在 Android 上）。
            #[cfg(target_os = "android")]
            super::session::peers::mark(&mut entry, &paths.data, &m.id);
            entry
        })
        .collect();
    Ok(obj([("sessions", sessions.into())]))
}

/// 比两个工作目录是不是同一个用的写法：解开链接的；解不开的（目录没了）照原样。
pub fn same_place(path: &Path) -> PathBuf {
    path.canonicalize().unwrap_or_else(|_| path.to_path_buf())
}

/// 毫秒时刻写成 RFC 3339 的 UTC（同旧程序的 `Timestamp` 的写法：秒以下有的才写，末尾的 0 去掉）。
pub fn stamp(ms: u64) -> String {
    let secs = (ms / 1000) as i64;
    let (y, mo, d) = lm2_core::clock::date(secs.div_euclid(86400));
    let rest = secs.rem_euclid(86400);
    let mut out = format!(
        "{y:04}-{mo:02}-{d:02}T{:02}:{:02}:{:02}",
        rest / 3600,
        rest % 3600 / 60,
        rest % 60
    );
    let frac = ms % 1000;
    if frac != 0 {
        let digits = format!("{frac:03}");
        out.push('.');
        out.push_str(digits.trim_end_matches('0'));
    }
    out.push('Z');
    out
}

#[cfg(test)]
mod tests {
    use super::stamp;

    #[test]
    fn stamps_are_utc_and_drop_trailing_zeros() {
        assert_eq!(stamp(0), "1970-01-01T00:00:00Z");
        assert_eq!(stamp(1_764_000_000_120), "2025-11-24T16:00:00.12Z");
    }
}
