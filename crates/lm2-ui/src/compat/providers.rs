//! 供应商的几件事（替旧 `lm-engine/src/providers/`）：存下的模型列表（[`lists`]）、试一家通不通（[`probe`]）。
//!
//! 存下的列表（`<缓存>/models/providers/<编号>.json`）、什么时候该拉照旧。试一家、拉列表阶段 2 块五接上 `lm2_core::probe`：这里
//! 只照配置界面手里的那一份（还没存的一家也算进去）推出接口、地址、key、拿哪个模型试。

/// 供应商的模型列表存下来（旧 `providers/lists.rs`）。
pub mod lists {
    use std::collections::BTreeMap;
    use std::io;
    use std::path::PathBuf;
    use std::sync::{Arc, Mutex, PoisonError};
    use std::time::{Duration, Instant};

    use lm2_core::setup::Paths;

    /// 存在哪：`<缓存>/models/providers/`。
    #[optimize(size)]
    fn dir(paths: &Paths) -> PathBuf {
        paths.model_cache().join("providers")
    }

    /// 一份存下的列表（旧 `ProviderList`：`{"fetched":"…","models":[{"id":…}]}`）：什么时候拉的（Unix 毫秒）、模型名。
    #[optimize(size)]
    fn parse(text: &str) -> Option<(i64, Vec<String>)> {
        let json: crate::json::Value = crate::json::from_str(text).ok()?;
        let fetched: crate::time::Timestamp = json["fetched"].as_str()?.parse().ok()?;
        let models = json["models"]
            .as_array()?
            .iter()
            .map(|model| model["id"].as_str().map(str::to_string))
            .collect::<Option<Vec<_>>>()?;
        Some((fetched.unix_millis(), models))
    }

    /// 存下的每一家的列表：编号到模型名。读不了的、读不懂的不算。
    #[optimize(size)]
    pub fn stored(paths: &Paths) -> BTreeMap<String, Vec<String>> {
        let mut lists = BTreeMap::new();
        let Ok(entries) = std::fs::read_dir(dir(paths)) else {
            return lists;
        };
        for entry in entries.flatten() {
            let path = entry.path();
            let Some(id) = path
                .file_name()
                .and_then(|name| name.to_str())
                .and_then(|name| name.strip_suffix(".json"))
            else {
                continue;
            };
            if let Some((_, models)) = std::fs::read_to_string(&path)
                .ok()
                .and_then(|text| parse(&text))
            {
                lists.insert(id.to_string(), models);
            }
        }
        lists
    }

    /// 存一家的列表（同旧程序：`{"fetched":"<时刻>","models":[{"id":…},…]}`），写到旁边再改名。
    ///
    /// # Errors
    ///
    /// 建不了目录、写不进。
    #[optimize(size)]
    pub fn store(paths: &Paths, id: &str, names: &[String]) -> io::Result<()> {
        let dir = dir(paths);
        lm2_core::private::dirs(&dir)?;
        let fetched = crate::time::Timestamp::now()
            .to_zoned(crate::time::TimeZone::UTC)
            .strftime("%Y-%m-%dT%H:%M:%SZ");
        let mut out = Vec::new();
        let mut w = lm2_json::Writer::new(&mut out);
        w.begin_object()?;
        w.key("fetched")?;
        w.string(&fetched)?;
        w.key("models")?;
        w.begin_array()?;
        for name in names {
            w.begin_object()?;
            w.key("id")?;
            w.string(name)?;
            w.end_object()?;
        }
        w.end_array()?;
        w.end_object()?;
        let file = dir.join(format!("{id}.json"));
        let tmp = dir.join(format!(".{id}.json.{}.tmp", std::process::id()));
        lm2_core::private::write(&tmp, &out)?;
        std::fs::rename(&tmp, file)
    }

    /// 存下的 `id` 那一份是什么时候拉的：文件里写的原样（`2026-12-03T02:00:00Z`）；没有、读不懂的没有（ACP 的设置扩展报给
    /// 应用，`crate::remote`，同它一样只在 Android 上编）。
    #[cfg(any(target_os = "android", test))]
    #[optimize(size)]
    pub fn fetched(paths: &Paths, id: &str) -> Option<String> {
        let text = std::fs::read_to_string(dir(paths).join(format!("{id}.json"))).ok()?;
        parse(&text)?;
        let json: crate::json::Value = crate::json::from_str(&text).ok()?;
        json["fetched"].as_str().map(str::to_string)
    }

    /// 一家最多多久拉一次。
    pub const REFETCH: Duration = Duration::from_secs(60);

    /// 这一个进程里每一家最近一次在后台拉的时刻（配置界面、`/model` 共用一份）。
    #[derive(Debug, Clone, Default)]
    pub struct Claims(Arc<Mutex<BTreeMap<String, Instant>>>);

    impl Claims {
        /// 记下这一回要拉 `id`：`every` 里拉过的不记，交回假。
        #[optimize(size)]
        pub fn claim(&self, id: &str, every: Duration) -> bool {
            let now = Instant::now();
            let mut claimed = self.0.lock().unwrap_or_else(PoisonError::into_inner);
            if claimed
                .get(id)
                .is_some_and(|at| now.saturating_duration_since(*at) < every)
            {
                return false;
            }
            claimed.insert(id.to_string(), now);
            true
        }
    }

    /// 存下的 `id` 那一份是 `within` 以内拉的。
    #[optimize(size)]
    pub fn fetched_within(paths: &Paths, id: &str, within: Duration) -> bool {
        let Some((fetched, _)) = std::fs::read_to_string(dir(paths).join(format!("{id}.json")))
            .ok()
            .and_then(|text| parse(&text))
        else {
            return false;
        };
        let age = crate::time::Timestamp::now()
            .unix_millis()
            .saturating_sub(fetched);
        (0..i64::try_from(within.as_millis()).unwrap_or(i64::MAX)).contains(&age)
    }

    /// 到了该拉 `id` 的时候：存下的不是一分钟以内拉的，这一个进程一分钟里也没拉过（记下这一回）。
    #[optimize(size)]
    pub fn due(paths: &Paths, claims: &Claims, id: &str) -> bool {
        !fetched_within(paths, id, REFETCH) && claims.claim(id, REFETCH)
    }
}

/// 试一家供应商通不通（旧 `providers/probe.rs`，阶段 2 块五接上 `lm2_core::probe`）。
pub mod probe {
    use lm2_core::mpsc;
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::sync::{Mutex, PoisonError};
    use std::time::Duration;

    pub use lm2_core::probe::Outcome;

    use crate::compat::config::key::names;
    use crate::compat::config::secret::{Reference, Secret};
    use crate::compat::models::provider::{self, Address, KeyRef};
    use crate::compat::settings::catalog::Catalog;
    use crate::compat::settings::{Settings, Snapshot};

    /// 推好的一家（旧 `Target`）：照它发。
    #[derive(Debug)]
    pub struct Target {
        /// 拿来发一句的模型；挑不出的没有，挑的那个用不了的是原话。
        pub trial: Option<Result<String, String>>,
        core: lm2_core::probe::Target,
    }

    /// 推 `id` 这一家（`model` 是点名的模型）。
    ///
    /// # Errors
    ///
    /// 推不出这一家（没写地址）、地址的环境变量没设、key 取不到：原话。
    #[optimize(size)]
    pub fn target(
        settings: &Settings,
        snapshot: &Snapshot,
        catalog: &Catalog,
        id: &str,
        model: Option<&str>,
        env: &dyn Fn(&str) -> Option<String>,
    ) -> Result<Target, String> {
        target_typed(settings, snapshot, catalog, (id, model), env, None)
    }

    /// 同 [`target`]，`typed` 是刚贴进来、还没存的 key（名字、值）：引用是它的照它取（第一次运行的开头先试、选好模型才存：
    /// `snapshot` 是把这一家算进去、还没写盘的那一份）。
    ///
    /// # Errors
    ///
    /// 同 [`target`]。
    #[optimize(size)]
    pub fn target_typed(
        settings: &Settings,
        snapshot: &Snapshot,
        catalog: &Catalog,
        (id, model): (&str, Option<&str>),
        env: &dyn Fn(&str) -> Option<String>,
        typed: Option<(&str, &Secret)>,
    ) -> Result<Target, String> {
        let values = snapshot.resolved.values();
        let found = catalog.provider(&values, id).map_err(|missing| missing.0)?;
        let stored = lm2_core::secrets::read(settings.paths()).unwrap_or_default();
        let secret = |reference: &Reference| match reference {
            Reference::Secret(name) => match typed {
                Some((typed, value)) if typed == name => Some(value.expose().to_string()),
                _ => stored.get(name).map(str::to_string),
            },
            Reference::Env(name) => env(name).filter(|value| Secret::new(value).is_ok()),
        };
        let base_url = match &found.base_url {
            Address::Literal(url) => url.clone(),
            Address::Env(name) => secret(&Reference::Env(name.clone()))
                .ok_or_else(|| format!("provider {id:?} has no usable base_url"))?,
        };
        let key = match &found.key {
            None => None,
            Some(KeyRef::Literal(key)) => Some(key.clone()),
            Some(KeyRef::Secret(name)) => Some(
                secret(&Reference::Secret(name.clone()))
                    .ok_or_else(|| format!("key secret:{name} is not set"))?,
            ),
            Some(KeyRef::Env(name)) => Some(
                secret(&Reference::Env(name.clone()))
                    .ok_or_else(|| format!("key env:{name} is not set"))?,
            ),
        };
        // 配置里手写的头（施工 PH-1）：引用照同一个取法取，取不到的同 key 取不到，这一次不试。
        let doc =
            lm2_core::toml::parse(snapshot.text.trim_start_matches('\u{feff}')).unwrap_or_default();
        let lookup = |wanted: &lm2_core::models::headers::Ref| match wanted {
            lm2_core::models::headers::Ref::Secret(name) => {
                secret(&Reference::Secret(name.clone()))
            }
            lm2_core::models::headers::Ref::Env(name) => secret(&Reference::Env(name.clone())),
        };
        let written = lm2_core::models::headers::resolved(&doc, id, &lookup)?;
        let trial = match model {
            Some(model) => Some(Ok(model.to_string())),
            None => pick(&values, catalog, id, found.recognized.as_deref()).map(Ok),
        };
        Ok(Target {
            trial: trial.clone(),
            core: lm2_core::probe::Target {
                driver: found.driver,
                base_url,
                key: key.map(|key| key.trim().to_string()),
                trial,
                chosen: model.is_some(),
                // 档案另配的头（opencode 那几家）：照编号，编号对不上档案的照目录认出来的那一家；手写的同名的盖过它。
                headers: lm2_core::models::headers::with_written(
                    &lm2_core::models::profile_headers(id, found.recognized.as_deref()),
                    &written,
                ),
                written,
            },
        })
    }

    /// 没点名模型时拿哪个试（旧 `Catalog::trial`）：配置里这一家写了的（连同主对话指到它的那个），没写的照目录里对上的那一家的；
    /// 照推荐挑（`lm2_core::catalog::recommend`）。
    #[optimize(size)]
    fn pick(
        values: &crate::compat::config::Values,
        catalog: &Catalog,
        id: &str,
        vendor: Option<&str>,
    ) -> Option<String> {
        let mut written = names(values.keys(), "providers.<id>.models.<model>", &[id]);
        if let Some(model) = provider::chat(values)
            .as_deref()
            .and_then(|chat| chat.strip_prefix(&format!("{id}/")))
            && !written.iter().any(|name| name == model)
        {
            written.push(model.to_string());
        }
        let rows = vendor
            .map(|vendor| catalog.models(vendor))
            .unwrap_or_default();
        let offered: Vec<(String, Option<&lm2_core::catalog::Info>)> = match written.is_empty() {
            true => rows
                .iter()
                .map(|(name, info)| (name.clone(), Some(info)))
                .collect(),
            false => written
                .into_iter()
                .map(|name| {
                    let info = rows
                        .iter()
                        .find(|(row, _)| *row == name)
                        .map(|(_, info)| info);
                    (name, info)
                })
                .collect(),
        };
        lm2_core::catalog::recommend(&offered)
    }

    /// 发一句、列模型（`lm2_core::probe::run`）：等 `wait` 为止。叫停了的（`cancelled` 那一头发了一下，或者放下了，同旧的
    /// `oneshot`）交回 `None`。
    #[optimize(size)]
    pub fn run(
        target: &Target,
        wait: Duration,
        cancelled: mpsc::Receiver<()>,
    ) -> Option<(Outcome, Vec<String>)> {
        let stop = Stopper::new(cancelled);
        run_until(target, wait, &|| stop.stopped())
    }

    /// 同 [`run`]，`stop` 说停了就停（ACP 的设置扩展照一个 `Cancel` 停，`crate::remote`）。
    #[optimize(size)]
    pub fn run_until(
        target: &Target,
        wait: Duration,
        stop: &(dyn Fn() -> bool + Sync),
    ) -> Option<(Outcome, Vec<String>)> {
        lm2_core::probe::run(&target.core, wait, stop)
    }

    /// 只列模型（不发那一句、不花额度）：同 [`run`] 的时限、叫停。
    #[optimize(size)]
    pub fn list(
        target: &Target,
        wait: Duration,
        cancelled: mpsc::Receiver<()>,
    ) -> Option<Result<Vec<String>, Outcome>> {
        let stop = Stopper::new(cancelled);
        list_until(target, wait, &|| stop.stopped())
    }

    /// 同 [`list`]，`stop` 说停了就停（ACP 的设置扩展照一个 `Cancel` 停，`crate::remote`）。
    #[optimize(size)]
    pub fn list_until(
        target: &Target,
        wait: Duration,
        stop: &(dyn Fn() -> bool + Sync),
    ) -> Option<Result<Vec<String>, Outcome>> {
        lm2_core::probe::list(&target.core, wait, stop)
    }

    /// 叫停的那一头：发了一下或者放下了就算停了，以后一直算。
    struct Stopper {
        cancelled: Mutex<mpsc::Receiver<()>>,
        seen: AtomicBool,
    }

    impl Stopper {
        #[optimize(size)]
        fn new(cancelled: mpsc::Receiver<()>) -> Stopper {
            Stopper {
                cancelled: Mutex::new(cancelled),
                seen: AtomicBool::new(false),
            }
        }

        #[optimize(size)]
        fn stopped(&self) -> bool {
            if self.seen.load(Ordering::SeqCst) {
                return true;
            }
            let heard = self
                .cancelled
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .try_recv();
            let stopped = !matches!(heard, Err(mpsc::TryRecvError::Empty));
            if stopped {
                self.seen.store(true, Ordering::SeqCst);
            }
            stopped
        }
    }
}
