//! 配置界面要的目录（替旧 `lm-engine/src/settings/catalog.rs`，阶段 2 块五接上）：常用的几家、目录和档案里的每一家、一家的模型。
//!
//! 旧的进配置界面时把整份目录读进内存；这里照 `lm2_core::catalog` 缓存里的清单列（[`lm2_core::catalog::listed`]），只留每一家
//! 的几格（几百家，几十 kB）；一家的模型照落了盘的那几家的资料（配置里认出的），没落盘的从配置界面留着的正文里在后台现抽
//! （[`Kept`]，2026-12-01 帮手一百一十八），抽到以前列不出。缓存里还没有目录、读不懂的，读出来是空的目录
//! （[`Catalog::is_empty`]），照旧能用：常用的几家、全目录列不出一家（档案里认得的几家也不列），自定义的一家照配置、档案推，
//! 模型只列配置里写了的、供应商列出来的，资料照配置写的。

use std::path::{Path, PathBuf};

use lm2_core::setup::Paths;

use crate::compat::config::key::{fill, names};
use crate::compat::config::{Resolved, Value, Values};
use crate::compat::models::catalog::{Kept, Loaded};
use crate::compat::models::facts::{Facts, merged};
use crate::compat::models::onboard::Listed;
use crate::compat::models::provider;

/// 目录。
#[derive(Debug)]
pub struct Catalog {
    /// 缓存那一处（`<缓存>`）。
    cache: PathBuf,
    /// 目录和档案里的每一家；缓存里没有目录的是 `None`。
    /// 头一次要时才过一遍名字索引（只推一家、只列一家的模型时用不着）。
    listed: std::cell::OnceCell<Option<Vec<Listed>>>,
    /// 配置界面留着的（没有的只照缓存）。
    kept: Option<std::sync::Arc<Kept>>,
}

/// 一家的模型（旧 `Offer`）。
#[derive(Debug, Clone)]
pub struct Offer {
    /// 列的模型。
    pub models: Vec<OfferedModel>,
    /// 推不出这一家的原话。
    pub problem: Option<String>,
}

/// 列的一个模型（旧 `OfferedModel`）。
#[derive(Debug, Clone)]
pub struct OfferedModel {
    /// 模型名。
    pub name: String,
    /// 从哪列出来的：`config`、`provider`、`catalog`。
    pub from: &'static str,
    /// 资料；推不出这一家的没有。
    pub facts: Option<Facts>,
}

impl Catalog {
    /// 读缓存里的目录（`paths` 的缓存）：要列的时候才过一遍名字索引。没有、读不懂的是空的目录。
    ///
    /// # Errors
    ///
    /// 不会出错（旧的出厂档案读不进来时出错）。
    #[optimize(size)]
    pub fn load(paths: &Paths) -> Result<Catalog, String> {
        Ok(Catalog::at(&paths.cache))
    }

    /// 刚取到的目录。
    ///
    /// # Errors
    ///
    /// 不会出错。
    #[optimize(size)]
    pub fn with(loaded: Loaded) -> Result<Catalog, String> {
        Ok(Catalog::at(&loaded.cache))
    }

    #[optimize(size)]
    fn at(cache: &Path) -> Catalog {
        Catalog {
            cache: cache.to_path_buf(),
            listed: std::cell::OnceCell::new(),
            kept: None,
        }
    }

    /// 带上配置界面留着的（一家的模型缓存里没有的从它里面抽）。
    #[must_use]
    #[optimize(size)]
    pub fn keeping(mut self, kept: std::sync::Arc<Kept>) -> Catalog {
        self.kept = Some(kept);
        self
    }

    /// 目录和档案里的每一家：头一次要时过一遍名字索引。
    #[optimize(size)]
    fn listed(&self) -> &Option<Vec<Listed>> {
        self.listed
            .get_or_init(|| lm2_core::catalog::listed(&self.cache))
    }

    /// 缓存里没有目录：列不出一家，只能自定义。
    #[optimize(size)]
    pub fn is_empty(&self) -> bool {
        self.listed().is_none()
    }

    /// 缓存那一处：认供应商、查模型资料照它。没有目录的不查（交回 `None`）。
    #[optimize(size)]
    pub fn cache(&self) -> Option<&Path> {
        self.listed().as_ref().map(|_| self.cache.as_path())
    }

    /// 目录和档案里的每一家，照编号排；没有目录的一家都不列。
    #[optimize(size)]
    pub fn providers(&self) -> Vec<Listed> {
        self.listed().clone().unwrap_or_default()
    }

    /// 常用的几家，照 `featured.toml` 的先后，名字照 `language` 挑；目录、档案里没有的不列，没有目录的一家都不列。
    ///
    /// # Errors
    ///
    /// 不会出错（旧的 `featured.toml` 写错了时出错，门禁的指纹守着它）。
    #[optimize(size)]
    pub fn featured(&self, language: &str) -> Result<Vec<Listed>, String> {
        Ok(lm2_core::catalog::featured(
            self.listed().as_deref().unwrap_or_default(),
            language,
        ))
    }

    /// 推 `id` 这一家（[`provider::find`]，有目录的连目录一起认）。
    ///
    /// # Errors
    ///
    /// 推不出这一家。
    #[optimize(size)]
    pub fn provider(
        &self,
        values: &Values,
        id: &str,
    ) -> Result<provider::Found, provider::NoModel> {
        provider::find(values, self.cache(), id)
    }

    /// 目录里 `vendor` 那一家的模型和资料（新发布的在前）：缓存里落了盘的照它；没有的照配置界面留着的正文里抽过的，还没抽的记下
    /// 等着在后台抽（配置界面照节拍收），这一次是空的。
    #[optimize(size)]
    pub fn models(&self, vendor: &str) -> Vec<(String, lm2_core::catalog::Info)> {
        let Some(cache) = self.cache() else {
            return Vec::new();
        };
        if let Some(models) = lm2_core::catalog::models_known(cache, vendor) {
            return models;
        }
        self.kept
            .as_ref()
            .and_then(|kept| kept.models(vendor))
            .unwrap_or_default()
    }

    /// 包着 `f` 的这一段里同一处缓存只读一遍（一家列几百个模型时每个都要查）。没有目录的直接做。
    #[optimize(size)]
    fn reading<T>(&self, f: impl FnOnce() -> T) -> T {
        match self.cache() {
            Some(cache) => lm2_core::catalog::reading(cache, f),
            None => f(),
        }
    }

    /// 配置 `values` 里 `id` 这一家的模型 `name` 在目录里对上的（CM-1）：认出的是 `vendor` 那一家的照它认（同推这一家时认出的，
    /// [`provider::find`]），没认出的照编号、手写的 `catalog` 认；模型写了 `catalog = "cp/cm"` 的照它。
    #[optimize(size)]
    fn looked(
        &self,
        cache: &Path,
        values: &Values,
        id: &str,
        vendor: Option<&str>,
        name: &str,
    ) -> lm2_core::catalog::Status {
        let text = |key: String| match values.get(&key) {
            Some(Value::Text(text)) => Some(text.to_string()),
            _ => None,
        };
        let written = text(fill("providers.<id>.catalog", &[id]));
        let model_catalog = text(fill("providers.<id>.models.<model>.catalog", &[id, name]));
        lm2_core::catalog::status(
            cache,
            &lm2_core::catalog::Query {
                provider: id,
                model: name,
                provider_catalog: vendor.or(written.as_deref()),
                model_catalog: model_catalog.as_deref(),
                base_url: None,
            },
        )
    }

    /// 一家列哪几个模型（旧 `offer`）：这一家报得出自己的模型列表的（`listed` 不是空的）照它列，一个不多一个不少；报不出的列
    /// 配置里写了的（连同主对话指到它的那个）、目录里对上的那一家的（新发布的在前）。一个名字只列一次；资料照配置写的压过目录
    /// 里对上的那一条。推不出这一家的不带资料，原话放在 `problem`。
    ///
    /// 目录里对上哪一条照会话用的同一套四层（[`lm2_core::catalog::status`]，CM-1）：认出的那一家没有这个模型的，照模型名从
    /// 别家借（`gemini-4-hydrogen` 经 opencode-go 列出来、目录里只有 google 等几家收了它）。本地答不了的（这一家的资料、这个
    /// 模型的答案还没落盘，配置界面留着的正文里现抽的那几家）才照那一家的模型里名字一模一样的那一条。
    #[optimize(size)]
    pub fn offer(
        &self,
        values: &Values,
        _resolved: &Resolved,
        id: &str,
        listed: &[String],
    ) -> Offer {
        let found = self.provider(values, id);
        let vendor = found
            .as_ref()
            .ok()
            .and_then(|found| found.recognized.clone());
        let rows = vendor
            .as_deref()
            .map(|vendor| self.models(vendor))
            .unwrap_or_default();
        let mut found_names: Vec<(String, &'static str)> = Vec::new();
        let mut push = |name: String, from: &'static str| {
            if !found_names.iter().any(|(have, _)| *have == name) {
                found_names.push((name, from));
            }
        };
        if listed.is_empty() {
            for name in names(values.keys(), "providers.<id>.models.<model>", &[id]) {
                push(name, "config");
            }
            if let Some(chat) = provider::chat(values)
                && let Some(model) = chat.strip_prefix(&format!("{id}/"))
            {
                push(model.to_string(), "config");
            }
            for (name, _) in &rows {
                push(name.clone(), "catalog");
            }
        } else {
            // 报上来的，加上手动加的（`added = true`，MM-1，`lm2_core::models::reported`）：手动加的来源写 `config`（能删）。
            let added = names(values.keys(), "providers.<id>.models.<model>", &[id])
                .into_iter()
                .filter(|name| {
                    let key = fill("providers.<id>.models.<model>.added", &[id, name]);
                    matches!(values.get(&key), Some(Value::Bool(true)))
                })
                .collect();
            for (name, mine) in lm2_core::models::reported(listed, added) {
                push(name, if mine { "config" } else { "provider" });
            }
        }
        let looked = |name: &str| match (&found, self.cache()) {
            (Ok(_), Some(cache)) => self.looked(cache, values, id, vendor.as_deref(), name),
            _ => lm2_core::catalog::Status::Missing,
        };
        let models = self.reading(|| {
            found_names
                .into_iter()
                .map(|(name, from)| {
                    let looked = match looked(&name) {
                        lm2_core::catalog::Status::Known(info) => Some(info),
                        lm2_core::catalog::Status::Missing => None,
                    };
                    let info = match &looked {
                        Some(info) => info.as_ref(),
                        None => rows
                            .iter()
                            .find(|(row, _)| *row == name)
                            .map(|(_, info)| info),
                    };
                    OfferedModel {
                        facts: found.is_ok().then(|| merged(values, id, &name, info)),
                        name,
                        from,
                    }
                })
                .collect()
        });
        Offer {
            models,
            problem: found.err().map(|missing| missing.0),
        }
    }
}
