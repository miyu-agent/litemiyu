//! 取目录的那一遍要抽出哪些（2026-12-01 帮手一百一十八）：照这一刻的配置算。
//!
//! - 配好的每一家：（编号，地址，手写的 `catalog`）。同一家照三种地址各认一次：照解析好的地址（查模型、`/model` 推档案时用的，
//!   [`crate::setup::resolve`]）、照写死的地址（`/model` 列目录里那一家的模型时用的，[`crate::models::catalog_models`]）、照写死的或者
//!   档案的地址（推这一家、配置界面列模型时用的，[`crate::models::find`]）。三种认出的多半是同一家；认出的那几家的模型资料落盘。
//! - 要答的模型：配置里写了的、`models.chat`、`models.vision` 指到它的、供应商自己报的模型列表里的（`/model` 照它列）。每个照
//!   `resolve` 拼好的样子查（同 [`crate::models::query`]）。
//! - 只在内存里要的几家（配置界面选了一家没配的）：[`Want::extra`]。
//!
//! 认一家只看编号、地址、手写的 `catalog` 三样，第 3、4 层只看认出的那一家和模型名（见 `matching.rs`），所以这里记的地址和查的
//! 时候的地址不一样也不要紧：不一样只在「没写地址、档案也没有，照认出那一家的 `api`」时，那时认出它靠的是前三种认法，换上它的
//! `api` 以后认出的还是它。

use std::collections::BTreeMap;

use super::Query;
use crate::setup::Paths;
use crate::toml;

/// 一家配好的供应商：编号、地址、手写的 `catalog`。
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub struct Asking {
    pub provider: String,
    pub base_url: Option<String>,
    pub catalog: Option<String>,
}

/// 要答的一个模型（[`Query`] 的有主的样子）。
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub struct Asked {
    pub provider: String,
    pub model: String,
    pub provider_catalog: Option<String>,
    pub model_catalog: Option<String>,
    pub base_url: Option<String>,
}

impl Asked {
    pub fn of(q: &Query<'_>) -> Asked {
        Asked {
            provider: q.provider.to_owned(),
            model: q.model.to_owned(),
            provider_catalog: q.provider_catalog.map(str::to_owned),
            model_catalog: q.model_catalog.map(str::to_owned),
            base_url: q.base_url.map(str::to_owned),
        }
    }

    pub fn query(&self) -> Query<'_> {
        Query {
            provider: &self.provider,
            model: &self.model,
            provider_catalog: self.provider_catalog.as_deref(),
            model_catalog: self.model_catalog.as_deref(),
            base_url: self.base_url.as_deref(),
        }
    }

    /// 它那一家（照查的时候的地址）。
    pub fn asking(&self) -> Asking {
        Asking {
            provider: self.provider.clone(),
            base_url: self.base_url.clone(),
            catalog: self.provider_catalog.clone(),
        }
    }
}

/// 这一趟要的。
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Want {
    pub providers: Vec<Asking>,
    pub models: Vec<Asked>,
    /// 只在内存里要的几家（目录里的编号）。
    pub extra: Vec<String>,
}

impl Want {
    /// 照配置 `doc` 算；`lists` 是存下的各家自己报的模型列表（编号 → 模型名）。
    pub fn from_config(
        paths: &Paths,
        doc: &toml::Doc,
        lists: &BTreeMap<String, Vec<String>>,
    ) -> Want {
        let mut want = Want::default();
        for id in crate::models::providers(doc) {
            let model = crate::setup::resolve(paths, doc, &format!("{id}/x")).ok();
            let catalog = doc.str(&["providers", &id, "catalog"]).map(str::to_owned);
            let resolved = model.as_ref().map(|m| m.base_url.clone());
            let literal = doc.str(&["providers", &id, "base_url"]).map(str::to_owned);
            let profiled = literal
                .clone()
                .or_else(|| crate::models::profile(catalog.as_deref().unwrap_or(&id)).1);
            for base_url in [resolved.clone(), literal, profiled] {
                want.providers.push(Asking {
                    provider: id.clone(),
                    base_url,
                    catalog: catalog.clone(),
                });
            }
            let mut names = crate::models::written_models(doc, &id);
            let prefix = format!("{id}/");
            for key in ["chat", "vision", "flagship", "normal", "lite"] {
                if let Some(used) = doc
                    .str(&["models", key])
                    .and_then(|r| r.strip_prefix(&prefix))
                {
                    names.push(used.to_owned());
                }
            }
            names.extend(lists.get(&id).into_iter().flatten().cloned());
            for name in names {
                let model_catalog = doc
                    .str(&["providers", &id, "models", &name, "catalog"])
                    .map(str::to_owned);
                want.models.push(Asked {
                    provider: id.clone(),
                    model: name,
                    provider_catalog: model
                        .as_ref()
                        .map_or(catalog.clone(), |m| m.catalog.clone()),
                    model_catalog,
                    base_url: resolved.clone(),
                });
            }
        }
        want.tidy();
        want
    }

    /// 再要一个（触发这一趟的那一个）。
    pub fn add(&mut self, asked: Asked) {
        self.models.push(asked);
        self.tidy();
    }

    /// 每一家、每个模型只留一份，要答的模型那一家也算进「配好的每一家」。
    pub fn tidy(&mut self) {
        let extra: Vec<Asking> = self.models.iter().map(Asked::asking).collect();
        self.providers.extend(extra);
        self.providers.sort_unstable();
        self.providers.dedup();
        self.models.sort_unstable();
        self.models.dedup();
        self.extra.sort_unstable();
        self.extra.dedup();
    }
}
