//! 门面的供应商这一半里不联网、不改供应商的：列配置里的供应商（照设置页「供应商和模型」的合并规则）、设默认模型（照设置页选默认
//! 模型的窗）。

use crate::compat::config::Value;
use crate::compat::config::secret::{Reference, Secret};
use crate::compat::models::provider::{Address, KeyRef};
use crate::compat::providers::lists;
use crate::compat::settings::catalog::Catalog;
use crate::compat::settings::{Edit, Snapshot};
use crate::settings::models::data::{self, Data};
use crate::settings::models::nav::Use;
use crate::settings::models::pick::{Item, Pick};

use super::{Refused, Remote, text};

/// 配置里的供应商和两个默认模型。配置读不懂的：`broken` 是原因，`providers` 是空的。
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Providers {
    pub providers: Vec<Provider>,
    pub chat: Option<String>,
    pub vision: Option<String>,
    pub broken: Option<String>,
}

/// 一家供应商（约定里的「供应商对象」）。`key` 是 `none`、`secret`、`env`、`missing`；`driver`、`base_url` 是推出来的最终结果，
/// 推不出来的是 `None`。`usable` 是假的、又没有现成的话说原因的（key 取不到），`reason` 是 `None`。`fetched_at` 是模型列表上次
/// 取回来的时刻。`reported` 是这一家报出过自己的模型列表（这时列它报的和标了 `added` 的手动加的，同终端，MM-1）。
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Provider {
    pub id: String,
    pub name: String,
    pub catalog: Option<String>,
    pub driver: Option<String>,
    pub base_url: Option<String>,
    pub key: &'static str,
    pub usable: bool,
    pub reason: Option<String>,
    pub models: Vec<Model>,
    pub fetched_at: Option<String>,
    pub reported: bool,
}

/// 一家的一个模型。`custom` 是只在配置里写着的；`selectable` 是这一家能用；`items` 是编辑窗里那五项（2026-12-04 帮手四十二）。
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Model {
    pub id: String,
    pub name: String,
    pub selectable: bool,
    pub images: bool,
    pub custom: bool,
    pub efforts: Vec<String>,
    pub items: super::models::Items,
}

impl Remote {
    /// 配置里的供应商，和两个默认模型（不联网）。
    pub fn providers(&self) -> Providers {
        let snapshot = match self.read() {
            Ok(snapshot) => snapshot,
            Err(refused) => {
                return Providers {
                    broken: Some(refused.message.unwrap_or_default()),
                    ..Providers::default()
                };
            }
        };
        let (data, catalog) = self.data(&snapshot);
        let values = snapshot.resolved.values();
        let mut items = self.items(&snapshot, &data, catalog.as_ref());
        // 写着 `driver = "acp"` 的一家（主线 RM-1 停用的）照配置文件认：设置界面那一份读法不收这个值。
        let written = lm2_core::setup::config(self.paths()).ok().flatten();
        let retired = |id: &str| {
            let doc = written.as_ref();
            doc.is_some_and(|doc| lm2_core::setup::usable::retired_agent(doc, id))
        };
        Providers {
            providers: data
                .providers
                .iter()
                .map(|p| {
                    let at = (catalog.as_ref(), retired(&p.id));
                    self.provider(p, &values, at, &mut items)
                })
                .collect(),
            chat: data.chat,
            vision: data.vision,
            broken: None,
        }
    }

    /// 设默认的对话模型、看图模型：外层 `None` 的不动，内层 `None` 的清掉。只收设置页选默认模型的窗里列得出来的（看图的只列能看图
    /// 的）。交回改完的两个。
    ///
    /// # Errors
    ///
    /// 配置读不懂；给的模型列不出来；写不进。
    pub fn defaults(
        &self,
        chat: Option<Option<String>>,
        vision: Option<Option<String>>,
    ) -> Result<(Option<String>, Option<String>), Refused> {
        let snapshot = self.read()?;
        let mut edits = Vec::new();
        if chat.is_some() || vision.is_some() {
            let (data, _) = self.data(&snapshot);
            for (usage, wanted, field) in
                [(Use::Chat, chat, "chat"), (Use::Vision, vision, "vision")]
            {
                match wanted {
                    None => {}
                    Some(None) => edits.push(Edit::Unset(usage.key().to_string())),
                    Some(Some(reference)) => {
                        let offered = Pick::open(usage, &data).items(&data).into_iter().any(
                            |item| matches!(item, Item::Choice { reference: r, .. } if r == reference),
                        );
                        if !offered {
                            return Err(self.bad_value(field, &reference));
                        }
                        edits.push(Edit::Set(usage.key().to_string(), text(&reference)));
                    }
                }
            }
        }
        if !edits.is_empty() {
            self.commit(&snapshot, edits, None, "chat")?;
        }
        let now = self.read()?;
        let used = |key: &str| match now.written.get(key) {
            Some(Value::Text(reference)) if !reference.is_empty() => Some(reference.to_string()),
            _ => None,
        };
        Ok((used("models.chat"), used("models.vision")))
    }

    /// 照 `snapshot` 拼设置页「供应商和模型」看的那一份（目录照缓存，模型列表照存下的）。
    pub(super) fn data(&self, snapshot: &Snapshot) -> (Data, Option<Catalog>) {
        let catalog = Catalog::load(self.paths()).ok();
        let listed = lists::stored(self.paths());
        (Data::read(snapshot, catalog.as_ref(), &listed), catalog)
    }

    /// 一家写成约定里的样子。
    fn provider(
        &self,
        p: &data::Provider,
        values: &crate::compat::config::Values,
        (catalog, retired): (Option<&Catalog>, bool),
        items: &mut Vec<(String, super::models::Items)>,
    ) -> Provider {
        let env = |name: &str| self.env(name).filter(|v| Secret::new(v).is_ok());
        let found = match catalog {
            Some(catalog) => catalog.provider(values, &p.id).ok(),
            None => crate::compat::models::provider::find(values, None, &p.id).ok(),
        };
        let base_url = found.as_ref().and_then(|found| match &found.base_url {
            Address::Literal(url) => Some(url.clone()),
            Address::Env(name) => env(name),
        });
        let key = match (&p.key, found.as_ref().and_then(|f| f.key.as_ref())) {
            (Some((Reference::Secret(_), true)), _) | (None, Some(KeyRef::Literal(_))) => "secret",
            (Some((Reference::Env(name), _)), _) if env(name).is_some() => "env",
            (Some(_), _) => "missing",
            (None, _) => "none",
        };
        let texts = &self.texts.models;
        // `retired`：写着 `driver = "acp"` 的一家（以前的「把别的 agent 当模型」，主线 RM-1 去掉了）停用，原因照终端配置界面
        // 主菜单最下面那一句（`settings/extras.rs` 的 `Code::Retired`），不照「缺少 Base URL」。
        let reason = match (&p.problem, &base_url) {
            _ if retired => Some(self.texts.extras.ignored_why[4].clone()),
            (Some(_), _) => Some(crate::settings::models::no_models(p, texts)),
            (None, None) => Some(texts.status("no_base_url")),
            (None, Some(_)) => None,
        };
        let usable = reason.is_none() && key != "missing";
        let models = p
            .models
            .iter()
            .map(|m| {
                let named = m.facts.as_ref().map(|f| f.name.value.clone());
                Model {
                    id: m.name.clone(),
                    name: named
                        .filter(|n| !n.is_empty())
                        .unwrap_or_else(|| m.name.clone()),
                    selectable: usable,
                    images: m.sees(),
                    custom: m.custom(),
                    efforts: m
                        .facts
                        .as_ref()
                        .map(|f| f.levels().to_vec())
                        .unwrap_or_default(),
                    items: items
                        .iter()
                        .position(|(reference, _)| *reference == m.reference)
                        .map(|at| items.swap_remove(at).1)
                        .unwrap_or_default(),
                }
            })
            .collect();
        Provider {
            id: p.id.clone(),
            name: p.shown().to_string(),
            catalog: found.as_ref().and_then(|found| found.recognized.clone()),
            driver: found.as_ref().map(|found| found.driver.name().to_string()),
            base_url,
            key,
            usable,
            reason,
            models,
            fetched_at: lists::fetched(self.paths(), &p.id),
            reported: p.reported,
        }
    }
}
