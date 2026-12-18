//! 模型资料（窗口、看图、思考档位、价格）照模型目录落盘（2026-12-03 帮手二十七）。手机上从供应商清单加的一家，取目录的那一下
//! （`_litemiyu/providers/catalog`）它还不在配置里，那一趟只落了配置里有的几家；ACP 又从不像终端那样在用到时去取，所以它的模型
//! 资料一直没有：没有窗口就没有用量、没有价格算不出花费、也不知道能不能看图。
//!
//! 照终端的三处做（取法、取哪些、隔多久都是 `lm2_core::catalog` 现成的那一套，这里不另写）。什么时候只补缺的、什么时候也刷新
//! 旧了的，照项目主人 2026-12-01 定的：说话本身不因为旧过 `every` 去取，刷新只在列模型和配置界面里（2026-12-03 帮手二十八改回
//! 这一条：帮手二十七原来让开会话也刷新旧了的）。
//! - 加、改完一家（[`Remote::want_facts`]）：同终端设置页列一家的模型时（[`When::Listing`]），本地缺要的补，旧了的刷新（照目录
//!   取的那一家这时才在 [`Want::from_config`] 里）。在办这个请求的线程上做完，照 `Cancel` 停；取不到不算出错。
//! - 开会话（[`Tries::in_background`]，[`When::Opened`]）：同终端说一句话以后那一下（`core/engine/choose.rs` 的 `want_catalog`）：
//!   本地没有目录、配置要的资料本地没有的才补，只是旧了的不取。在一条做完就退的线程上取，不挡开会话。
//! - 列模型（`_litemiyu/providers/refresh`，[`Tries::now`]，[`When::Listing`]）：同终端列 `/model` 那一下（`choices`）：缺的补、
//!   旧过 `every` 的刷新。手机应用打开换模型的面板、进设置的「供应商和模型」页时调它。在办这个请求的线程上做完，照 `Cancel` 停。
//!
//! 后两处共用一份「上次没取到」（同终端一个引擎一份 `CatalogTry`）：补的五分钟、刷新的一小时以内不再试（同终端 `may_try`）。
//! `models.catalog.update` 关着的、目录帮不上的、应急模式的都不取。
//!
//! 取回来以后，开着的会话下一轮开始看目录换没换代（`lm2_core::catalog::generation`），换了的照新目录重备连供应商要的（同终端
//! `session/switch.rs` 的 `refresh_catalog`），那一层在 `lm2` 的 ACP 里。

use std::path::{Path, PathBuf};
use std::sync::{Mutex, MutexGuard, PoisonError};
use std::time::SystemTime;

use lm2_core::catalog::{self, How, Unfetched, Want};
use lm2_core::setup::Paths;
use lm2_core::toml::Doc;
use lm2_core::turn::Cancel;

use super::Remote;
use crate::compat::providers::lists;

/// 取目录那条线程的栈：连 HTTPS（TLS 握手）、边读边解析（同终端 `choose.rs` 的 `FETCH_STACK`）。
const STACK: usize = 256 * 1024;

/// 这时为什么要看目录：决定只补缺的，还是旧了的也刷新。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum When {
    /// 开会话（同终端说一句话以后的 `want_catalog`）：要的资料缺了才补，只是旧了的不取。
    Opened,
    /// 列模型、配置界面（同终端 `/model` 的 `choices`、设置页）：缺的补，旧过 `every` 的刷新。
    Listing,
}

/// 这一刻要不要取、怎么取（同终端 `choose.rs` 的 `choices`、`want_catalog`、`catalog_allowed`、`may_try`）：配置 `doc` 里没有
/// 目录帮得上的、关着 `update`、没有地址的、应急模式的不取；本地没有目录、配置要的资料本地没有的补（[`How::Need`]）；`Listing`
/// 的旧过 `every` 的刷新（[`How::Refresh`]）；都不是的不取。`failed` 是上次没取到的时刻和取法：补的五分钟
/// （[`catalog::RETRY_EMPTY`]）、刷新的一小时（[`catalog::RETRY`]）以内不再取。交回地址、要的、取法。
pub fn planned(
    paths: &Paths,
    doc: &Doc,
    when: When,
    now: SystemTime,
    failed: Option<(SystemTime, How)>,
) -> Option<(String, Want, How)> {
    if lm2_core::rescue::on() || !catalog::wants_catalog(doc) {
        return None;
    }
    let (update, url, every) = catalog::settings(doc);
    if !update || url.is_empty() {
        return None;
    }
    let want = Want::from_config(paths, doc, &lists::stored(paths));
    let how =
        if catalog::fetched_at(&paths.cache).is_none() || catalog::missing(&paths.cache, &want) {
            How::Need
        } else if when == When::Listing && catalog::due(&paths.cache, every, now, None) {
            How::Refresh
        } else {
            return None;
        };
    if let Some((at, last)) = failed {
        let wait = match (how, last) {
            (How::Refresh, How::Refresh) => catalog::RETRY,
            _ => catalog::RETRY_EMPTY,
        };
        if now.duration_since(at).unwrap_or_default() < wait {
            return None;
        }
    }
    Some((url, want, how))
}

/// 开会话、列模型时取目录的那一趟（一个进程一份，同终端 `choose.rs` 的 `CatalogTry`）：照缓存目录分开记在不在取、上次没取到
/// 的时刻和取法（一个进程只有一个数据目录；分开记是为了本机的单元测试各用各的目录、互不牵连）。
#[derive(Debug, Default)]
pub struct Tries(Mutex<Vec<Try>>);

/// 一个缓存目录的那一份。
#[derive(Debug)]
struct Try {
    cache: PathBuf,
    running: bool,
    failed: Option<(SystemTime, How)>,
}

impl Tries {
    /// 一份空的（`static` 用）。
    #[must_use]
    pub const fn new() -> Tries {
        Tries(Mutex::new(Vec::new()))
    }

    fn lock(&self) -> MutexGuard<'_, Vec<Try>> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// 照这一刻的配置（[`planned`]）该取的，记下「在取」，交回怎么取；正在取的、不该取的是 `None`。
    fn start(&self, paths: &Paths, when: When) -> Option<(String, Want, How)> {
        let doc = lm2_core::setup::config(paths).ok().flatten()?;
        let mut all = self.lock();
        let at = match all.iter().position(|t| t.cache == paths.cache) {
            Some(at) => at,
            None => {
                all.push(Try {
                    cache: paths.cache.clone(),
                    running: false,
                    failed: None,
                });
                all.len() - 1
            }
        };
        let one = &mut all[at];
        if one.running {
            return None;
        }
        let plan = planned(paths, &doc, when, SystemTime::now(), one.failed)?;
        one.running = true;
        Some(plan)
    }

    /// 取完了：没取到的记下时刻和取法（过一阵再试）；叫停的不算没取到。
    fn done(&self, cache: &Path, how: How, got: &Result<catalog::Fetched, Unfetched>) {
        let mut all = self.lock();
        if let Some(one) = all.iter_mut().find(|t| t.cache == cache) {
            one.running = false;
            match got {
                Ok(_) => one.failed = None,
                Err(Unfetched::Cancelled) => {}
                Err(_) => one.failed = Some((SystemTime::now(), how)),
            }
        }
    }

    /// 开了一个会话（[`When::Opened`]）：该补的在一条做完就退的线程里取一次，存进缓存；正在取的不再起一趟。没有谁等它，交回
    /// 起没起（测试等它用）。
    pub fn in_background(&'static self, paths: &Paths) -> Option<std::thread::JoinHandle<()>> {
        self.in_background_then(paths, || {})
    }

    /// 同 [`Tries::in_background`]，取成了以后在取的那条线程上调 `then`（开着的会话不等下一轮、当场照新目录重备，`lm2` 的
    /// `cli/acp/session/facts.rs`，2026-12-16 帮手一百五十八）；没取成、没去取的不调。
    pub fn in_background_then(
        &'static self,
        paths: &Paths,
        then: impl FnOnce() + Send + 'static,
    ) -> Option<std::thread::JoinHandle<()>> {
        let (url, want, how) = self.start(paths, When::Opened)?;
        let cache = paths.cache.clone();
        let spawned = std::thread::Builder::new()
            .name("catalog".into())
            .stack_size(STACK)
            .spawn(move || {
                // 取不到的不打扰（同终端）：窗口、价格照配置的；记下时刻和取法，过一阵再试。
                let got = catalog::fetch(&cache, &url, &want, how, &Cancel::new());
                self.done(&cache, how, &got);
                if got.is_ok() {
                    then();
                }
            });
        match spawned {
            Ok(handle) => Some(handle),
            Err(_) => {
                // 线程起不来：没去取，只放下「在取」（照叫停的办，不记成没取到）。
                self.done(&paths.cache, how, &Err(Unfetched::Cancelled));
                None
            }
        }
    }

    /// 列模型（[`When::Listing`]）：该补、该刷新的在调的线程上取一次，`cancel` 叫停了就停。交回取没取成（没去取的是 `None`）。
    pub fn now(&self, paths: &Paths, cancel: &Cancel) -> Option<bool> {
        let (url, want, how) = self.start(paths, When::Listing)?;
        let got = catalog::fetch(&paths.cache, &url, &want, how, cancel);
        self.done(&paths.cache, how, &got);
        Some(got.is_ok())
    }
}

/// 开会话、列模型共用的那一份（一个进程一份）。
pub static TRIES: Tries = Tries::new();

impl Remote {
    /// 加、改完一家、拉过它的模型列表以后：照这一刻的配置（[`planned`]，[`When::Listing`]，这一家已经在里面了）该取的取一次
    /// 目录，让它的模型资料落盘（同终端设置页列一家的模型时补取那一下）。在调的线程上做完，`cancel` 叫停了就停；取不到不算
    /// 出错，交回取没取成（没去取的是 `None`）。这是人点的一下，不看上次没取到的时刻（同 `providers/catalog`）。
    pub fn want_facts(&self, cancel: &Cancel) -> Option<bool> {
        let values = self
            .service
            .read()
            .map(|snapshot| snapshot.resolved.values())
            .ok()?;
        let doc = crate::compat::models::provider::doc(&values);
        let (url, want, how) = planned(self.paths(), &doc, When::Listing, SystemTime::now(), None)?;
        Some(catalog::fetch(&self.paths().cache, &url, &want, how, cancel).is_ok())
    }
}
