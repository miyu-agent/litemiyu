//! `/model`、`/effort` 要的（阶段 2 块四 T16、T20，照旧程序 `core/engine/models.rs`）：配好的几家各有哪些模型、能不能选；一个
//! 模型有哪几档思考程度。每次开框照这一刻的配置文件、存下的供应商列表、模型目录现排，排好就放，平常的对话不碰。
//!
//! 列哪些（LM-47、LM-50）：供应商报得出自己的模型列表的（存下的、不是空的）就照它的列表列，另加手动加的（`added = true`，
//! MM-1，`lm2_core::models::reported`）；报不出的照旧：
//! 配置里写的、正在用的（新会话默认的聊天模型、看图的模型）、模型目录里那一家的都列。

use std::collections::BTreeSet;

use lm2_core::models;
use lm2_core::setup::{self, Paths};
use lm2_core::toml;

use crate::core::{Choice, ChoiceState};

/// 新会话默认的聊天模型：`[models] chat`（退役的池不算，模型分级的一档算）。
pub(super) fn default_chat(doc: &toml::Doc) -> Option<String> {
    doc.str(&["models", "chat"])
        .filter(|chat| !chat.starts_with('@') || setup::tier_of(chat).is_some())
        .map(str::to_owned)
}

/// 用着的模型写在 `[models]` 的哪几行：对话、多模态、模型分级的三档（这些模型在供应商报不出列表时也列）。
pub(crate) const USED: [&str; 5] = ["chat", "vision", "flagship", "normal", "lite"];

/// 排出 `/model` 的一行行（读不了配置的是空的），另交回有没有哪一行要的模型目录资料本地没有（目录里那一家的模型列不出、一个模型的窗口查不了：2026-12-01
/// 帮手一百一十八，`/model` 照它在后台补取）。一次开框里同一处缓存只读一遍（`lm2_core::catalog::reading`）。
pub(super) fn listing(paths: &Paths) -> (Vec<Choice>, bool) {
    lm2_core::catalog::reading(&paths.cache, || listing_in(paths))
}

fn listing_in(paths: &Paths) -> (Vec<Choice>, bool) {
    let Ok(Some(doc)) = setup::config(paths) else {
        return (Vec::new(), false);
    };
    let mut lacking = false;
    let lists = crate::compat::providers::lists::stored(paths);
    // 模型分级的三档永远排最前（MP-1）：引用是 `@flagship` 这类，暗字写这一档填的模型，没填的标「未设置」。名字照界面语言
    // 换（`app/models.rs`）。
    // 应急模式不列（只换这一次运行里那一家的模型）。
    let tiers: &[&str] = match lm2_core::rescue::on() {
        true => &[],
        false => &setup::TIERS,
    };
    let mut out: Vec<Choice> = tiers
        .iter()
        .map(|tier| {
            let filled = setup::tier_model(&doc, tier);
            Choice {
                reference: format!("@{tier}"),
                name: format!("@{tier}"),
                detail: crate::tabs::printable(filled.unwrap_or_default()).into_owned(),
                state: match filled {
                    Some(_) => ChoiceState::Ok,
                    None => ChoiceState::Unset,
                },
            }
        })
        .collect();
    for id in models::providers(&doc) {
        // 推不出地址的那一家不列（同旧程序，`setup/usable.rs`）。
        if !setup::usable::reachable(paths, &doc, &id) {
            continue;
        }
        let key = models::key(paths, &doc, &id);
        let state = if key.written && key.value.is_none() {
            ChoiceState::NoKey
        } else {
            ChoiceState::Ok
        };
        let mut listed: BTreeSet<String> = BTreeSet::new();
        match lists.get(&id).filter(|list| !list.is_empty()) {
            // 报上来的，加上手动加的（`added = true`，MM-1）。
            Some(list) => listed.extend(
                models::reported(list, models::added_models(&doc, &id))
                    .into_iter()
                    .map(|(name, _)| name),
            ),
            None => {
                listed.extend(models::written_models(&doc, &id));
                let prefix = format!("{id}/");
                for key in USED {
                    if let Some(used) = doc
                        .str(&["models", key])
                        .and_then(|r| r.strip_prefix(&prefix))
                    {
                        listed.insert(used.to_owned());
                    }
                }
                match models::catalog_models_known(paths, &doc, &id) {
                    Some(names) => listed.extend(names),
                    None => lacking = true,
                }
            }
        }
        for model in listed {
            let reference = format!("{id}/{model}");
            let resolved = setup::resolve(paths, &doc, &reference).ok();
            if let Some(m) = &resolved {
                lacking |= lm2_core::catalog::status(&paths.cache, &models::query(m))
                    == lm2_core::catalog::Status::Missing;
            }
            let window = resolved.and_then(|m| models::facts(&paths.cache, &m).window);
            out.push(row(&doc, &id, &model, &reference, window, state));
        }
    }
    (out, lacking)
}

/// 一个模型那一行（同旧程序 `row`）：名字写配置里起的、没起的写模型名；暗字写供应商（起了名字的写完整的引用）和窗口。
fn row(
    doc: &toml::Doc,
    id: &str,
    model: &str,
    reference: &str,
    window: Option<u64>,
    state: ChoiceState,
) -> Choice {
    let named = doc
        .str(&["providers", id, "models", model, "name"])
        .map(str::to_owned);
    let shown = match named {
        None => id.to_owned(),
        Some(_) => reference.to_owned(),
    };
    let detail = match window {
        Some(window) => format!(
            "{shown}{}{}",
            crate::sheet::sep(),
            crate::meter::short(window)
        ),
        None => shown,
    };
    let name = named.unwrap_or_else(|| model.to_owned());
    Choice {
        reference: reference.to_owned(),
        name: crate::tabs::printable(&name).into_owned(),
        detail: crate::tabs::printable(&detail).into_owned(),
        state,
    }
}

/// `reference`（`None` 照默认的聊天模型）有哪几档思考程度：交回查到的引用和档位。解析不出的一档都没有。
pub(super) fn efforts(paths: &Paths, reference: Option<String>) -> (String, Vec<String>) {
    let doc = setup::config(paths).ok().flatten().unwrap_or_default();
    let reference = reference.or_else(|| default_chat(&doc)).unwrap_or_default();
    match setup::resolve(paths, &doc, &reference) {
        Ok(m) => {
            let resolved = match !m.provider.is_empty() && !m.name.is_empty() {
                true => format!("{}/{}", m.provider, m.name),
                false => reference,
            };
            (resolved, models::facts(&paths.cache, &m).levels)
        }
        Err(_) => (reference, Vec::new()),
    }
}
