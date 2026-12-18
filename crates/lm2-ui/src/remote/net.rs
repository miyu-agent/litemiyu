//! 门面里联网的几件：拉一家的模型列表（同设置页存了一家以后在后台拉的那一下）、测试连接（同设置页按 `r`）、取模型目录（同进
//! 「供应商和模型」时取的那一下）。在调的线程上做完，照 `Cancel` 停。

use std::time::Duration;

use lm2_core::catalog::{How, Want};
use lm2_core::turn::Cancel;

use crate::compat::models::refresh::{Unfetched, fetch_until};
use crate::compat::providers::lists;
use crate::compat::providers::probe::{self, Outcome};
use crate::compat::settings::catalog::Catalog as Listing;

use super::{Refused, Remote};

/// 测试连接的结果：通没通、拿哪个模型试的（列得出模型、没发那一句的照推荐的那个）、给人看的一句话（同设置页状态行的那一句）。
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Tested {
    pub ok: bool,
    pub model: Option<String>,
    pub detail: String,
}

/// 能添加的供应商：目录在不在、常用的几家、全部；取不到的原因（给人看的话）。
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Catalog {
    pub available: bool,
    pub featured: Vec<Vendor>,
    pub all: Vec<Vendor>,
    pub error: Option<String>,
}

/// 目录里的一家：编号、名字、现在接不接得上、目录写的放 key 的环境变量。
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Vendor {
    pub id: String,
    pub name: String,
    pub supported: bool,
    pub env: Vec<String>,
}

/// 列模型时每一家最近一次拉列表的时刻（一个进程一份，同终端 `app/models.rs` 的 `Lists::claims`）。
static CLAIMS: std::sync::LazyLock<lists::Claims> =
    std::sync::LazyLock::new(lists::Claims::default);

/// 测试连接最多等多久（同设置页）。
const TESTING: Duration = crate::settings::probe::WAIT;

impl Remote {
    /// 拉 `id` 这一家的模型列表、存下（同设置页：只列模型，不发说话的请求）。最多等 `wait`，`cancel` 叫停了就停。
    ///
    /// # Errors
    ///
    /// 配置读不懂；没有这一家；这一家用不了（key 取不到、推不出地址）；没拉成（照约定的 `network`、`timeout`、`http`、
    /// `cancelled` 说，话照设置页「测试连接」没通时的那一句）。
    pub fn fetch_models(&self, id: &str, wait: Duration, cancel: &Cancel) -> Result<(), Refused> {
        let target = self.target(id, None)?;
        crate::settings::lists::fetch(self.paths(), id, &target, wait, &|| cancel.is_cancelled())
            .map(|_| ())
            .map_err(|failed| self.unreached(&failed, false, cancel))
    }

    /// 列模型时（`_litemiyu/providers/refresh`）拉 `id` 的模型列表：同终端 `/model` 开框那一下（[`lists::due`]），存下的是一分钟
    /// （[`lists::REFETCH`]）以内拉的、这个进程一分钟里已经拉过的不联网，照存下的回（2026-12-03 帮手二十八）。别的同
    /// [`Remote::fetch_models`]。
    ///
    /// # Errors
    ///
    /// 同 [`Remote::fetch_models`]（没有这一家、用不了的照样报，不看隔没隔够）。
    pub fn fetch_models_due(
        &self,
        id: &str,
        wait: Duration,
        cancel: &Cancel,
    ) -> Result<(), Refused> {
        let target = self.target(id, None)?;
        // 「拉过」照数据目录分开记：一个进程只有一个数据目录，分开记是让本机的单元测试各用各的目录、互不牵连。
        let claim = format!("{}\n{id}", self.paths().cache.display());
        if lists::fetched_within(self.paths(), id, lists::REFETCH)
            || !CLAIMS.claim(&claim, lists::REFETCH)
        {
            return Ok(());
        }
        crate::settings::lists::fetch(self.paths(), id, &target, wait, &|| cancel.is_cancelled())
            .map(|_| ())
            .map_err(|failed| self.unreached(&failed, false, cancel))
    }

    /// 测试连接（同设置页按 `r`）：`model` 是点名的模型，不给的照配置、目录挑一个。列到的模型名存下。
    ///
    /// # Errors
    ///
    /// 配置读不懂；没有这一家；这一家用不了；叫停了（`cancelled`）。没通不算出错，`ok` 是假的。
    pub fn test(&self, id: &str, model: Option<&str>, cancel: &Cancel) -> Result<Tested, Refused> {
        let target = self.target(id, model)?;
        let shown = self.providers().providers.into_iter().find(|p| p.id == id);
        let vendor = shown.as_ref().and_then(|p| p.catalog.clone());
        let name = shown.map_or_else(|| id.to_string(), |p| p.name);
        let outcome = probe::run_until(&target, TESTING, &|| cancel.is_cancelled());
        let Some(outcome) = outcome.filter(|_| !cancel.is_cancelled()) else {
            return Err(Refused::new("id", "cancelled", None));
        };
        crate::settings::probe::keep(self.paths(), id, Some(&outcome));
        let (outcome, listed) = outcome;
        let (detail, _) =
            crate::settings::probe::said(&self.texts, &self.language, (&name, model), &outcome);
        let tried = target.trial.and_then(Result::ok);
        let (ok, model) = match outcome {
            Outcome::Works { model, .. } | Outcome::Spoke(model) => (true, Some(model)),
            // 只列了模型、没发那一句：配置、目录里挑得出的（`probe::target` 的 `pick`）照它，挑不出的照列出来的挑（同推荐的
            // 挑法）。约定：回答里要说拿哪个模型试的，首次引导拿它设成默认模型。
            Outcome::Listed(_) => (
                true,
                tried.or_else(|| self.recommended(vendor.as_deref(), &listed)),
            ),
            Outcome::Request { model, .. } => (false, Some(model)),
            _ => (false, tried),
        };
        Ok(Tested { ok, model, detail })
    }

    /// 能添加的供应商（同设置页「添加供应商」弹的目录）：本地没有目录、或者 `refresh` 的，先照 `[models.catalog]` 取一次（本地
    /// 有、只是要刷新的带上次的 `ETag`；配置里认出的哪一家资料本地没有的整份重取）。取不到的不算出错。
    ///
    /// # Errors
    ///
    /// 叫停了（`cancelled`）。
    pub fn catalog(&self, refresh: bool, cancel: &Cancel) -> Result<Catalog, Refused> {
        let paths = self.paths();
        let mut error = None;
        let have = lm2_core::catalog::fetched_at(&paths.cache).is_some();
        if !have || refresh {
            let values = self
                .service
                .read()
                .map(|snapshot| snapshot.resolved.values())
                .unwrap_or_default();
            let doc = crate::compat::models::provider::doc(&values);
            let (update, url, _) = lm2_core::catalog::settings(&doc);
            if update && !url.is_empty() {
                let want = Want::from_config(paths, &doc, &lists::stored(paths));
                let how = match have && !lm2_core::catalog::missing(&paths.cache, &want) {
                    true => How::Refresh,
                    false => How::Need,
                };
                let got = fetch_until(&paths.model_cache(), &url, &want, (how, false), cancel);
                if cancel.is_cancelled() {
                    return Err(Refused::new("refresh", "cancelled", None));
                }
                if let Err(why) = got {
                    error = Some(self.catalog_error(&why));
                }
            } else if !have {
                error = Some(
                    self.catalog_error(&Unfetched::Other("models.catalog.update = false".into())),
                );
            }
        }
        let listing = Listing::load(paths)
            .ok()
            .filter(|listing| !listing.is_empty());
        let Some(listing) = listing else {
            return Ok(Catalog {
                error,
                ..Catalog::default()
            });
        };
        let vendor = |one: crate::compat::models::onboard::Listed| Vendor {
            id: one.id,
            name: one.name,
            supported: one.supported,
            env: one.env,
        };
        Ok(Catalog {
            available: true,
            featured: listing
                .featured(&self.language)
                .unwrap_or_default()
                .into_iter()
                .map(vendor)
                .collect(),
            all: listing.providers().into_iter().map(vendor).collect(),
            error,
        })
    }

    /// 照列出来的模型 `listed` 挑一个（`lm2_core::catalog::recommend`：目录里有资料的照资料挑，都没有的取第一个）；`vendor` 是
    /// 目录里认出的那一家。列表是空的没有。
    fn recommended(&self, vendor: Option<&str>, listed: &[String]) -> Option<String> {
        let rows = match vendor {
            Some(vendor) => Listing::load(self.paths())
                .map(|c| c.models(vendor))
                .unwrap_or_default(),
            None => Vec::new(),
        };
        let offered: Vec<(String, Option<&lm2_core::catalog::Info>)> = listed
            .iter()
            .map(|name| {
                let info = rows
                    .iter()
                    .find(|(row, _)| row == name)
                    .map(|(_, info)| info);
                (name.clone(), info)
            })
            .collect();
        lm2_core::catalog::recommend(&offered)
    }

    /// 「未能获取模型目录：为什么」（设置页状态行的那一句）。
    fn catalog_error(&self, why: &Unfetched) -> String {
        let why = crate::settings::catalog_why(&self.texts, &self.language, why);
        self.texts
            .models
            .status("catalog_unreachable")
            .replace("{why}", &why)
    }

    /// 推 `id` 这一家（同设置页「测试连接」、拉列表推的那一下），`model` 是点名的模型。用不了的照约定说为什么。
    pub(super) fn target(&self, id: &str, model: Option<&str>) -> Result<probe::Target, Refused> {
        let snapshot = self.read()?;
        let shown = self
            .providers()
            .providers
            .into_iter()
            .find(|p| p.id == id)
            .ok_or_else(|| Refused::new("id", "unknown_provider", None))?;
        if shown.key == "missing" {
            return Err(Refused::new("id", "need_key", None));
        }
        if shown.reason.is_some() {
            return Err(Refused::new("id", "bad_url", shown.reason));
        }
        let catalog = Listing::load(self.paths())
            .map_err(|raw| Refused::new("id", "internal", Some(self.failed(&raw))))?;
        let env = |name: &str| self.env(name);
        probe::target(&self.service, &snapshot, &catalog, id, model, &env).map_err(|raw| {
            let said = crate::settings::probe::why_for(
                &self.texts,
                &self.language,
                &Outcome::Config(raw),
                false,
            );
            Refused::new("id", "bad_value", Some(said))
        })
    }

    /// 没通：照约定的代号说，话照设置页的那一句（`chosen` 是点名了模型）。叫停了的是 `cancelled`。
    pub(super) fn unreached(&self, failed: &Outcome, chosen: bool, cancel: &Cancel) -> Refused {
        let said = crate::settings::probe::why_for(&self.texts, &self.language, failed, chosen);
        let (field, reason, status) = match failed {
            _ if cancel.is_cancelled() => ("id", "cancelled", None),
            Outcome::Timeout(_) => ("id", "timeout", None),
            Outcome::Auth(status) | Outcome::Status(status) => ("id", "http", Some(*status)),
            Outcome::NotFound => ("id", "http", Some(404)),
            Outcome::BadUrl => ("baseUrl", "bad_url", None),
            Outcome::BadKey => ("key", "bad_value", None),
            Outcome::Config(_) => ("id", "bad_value", None),
            _ => ("id", "network", None),
        };
        let message = (reason != "cancelled").then_some(said);
        Refused {
            field,
            reason,
            status,
            message,
        }
    }
}
