//! 模型这一块里配置界面要的几样（替旧 `lm-kernel/src/models/` 和 `lm-engine/src/models/refresh.rs` 里界面用的那一点）：
//!
//! - [`facts`]：一个模型的资料（旧 `models/facts.rs` 的 `Facts`、`Fact`、`Source`、`Wire`）。旧的照配置、学到的、供应商列的、
//!   目录、驱动的默认一层层推；这里照配置里手写的、目录里对上的那一条推（[`facts::merged`]，阶段 2 块五），学到的、供应商列的
//!   那两层没有。
//! - [`provider`]：配置里有哪几家、主对话的模型（旧 `models/provider.rs` 的 `configured`、`chat`），推一家的接口、地址、key
//!   （[`provider::find`]，照 `lm2_core::models::find`，阶段 2 块五）。
//! - [`onboard`]：目录里的一家（旧 `models/onboard.rs` 的 `Listed`）。
//! - [`refresh`]：取模型目录（旧 `lm-engine/src/models/refresh.rs`）：取照 `lm2_core::catalog::fetch`（边下边写盘，阶段 2 块五
//!   接上）；什么时候该取照 `lm2_core::catalog::settings`、`due`（`settings/catalog_fetch.rs`）。
//! - [`catalog`]：刚取到的那一份（[`catalog::Loaded`]：只记缓存在哪，不把目录读进内存）、配置界面开着时留着的正文
//!   （[`catalog::Kept`]）。

/// 一个模型的资料。
pub mod facts {
    use crate::compat::config::{Value, Values, key::fill};

    /// 一格资料从哪来（旧 `Source`，各格带的细节界面不用，不留）。
    #[allow(
        dead_code,
        reason = "这一步照配置、目录推，别的两层（学到的、供应商列的）接上以后才造"
    )]
    #[derive(Debug, Clone, PartialEq, Eq)]
    pub enum Source {
        /// 配置里手写的。
        Config {},
        /// 会话学到的。
        Learned {},
        /// 供应商列的。
        Provider {},
        /// 目录。
        Catalog {},
        /// 驱动的保守默认。
        Default,
    }

    /// 一格资料：值和来源。
    #[derive(Debug, Clone, PartialEq)]
    pub struct Fact<T> {
        /// 值。
        pub value: T,
        /// 从哪来。
        pub source: Source,
    }

    /// 请求的接法（旧 `Wire`：目录里的包名、思考的交错写法；界面不读，只为造得出 [`Facts`]）。
    #[derive(Debug, Clone, Default, PartialEq, Eq)]
    pub struct Wire {
        /// 目录里写的包名。
        pub npm: Option<String>,
        /// 思考的交错写法。
        pub interleaved: Option<String>,
    }

    /// 一个模型的资料。
    #[derive(Debug, Clone, PartialEq)]
    pub struct Facts {
        /// 上下文窗口。
        pub window: Fact<Option<u64>>,
        /// 最大输出。
        pub max_output: Fact<Option<u64>>,
        /// 能收哪几种输入。
        pub inputs: Fact<Vec<String>>,
        /// 能不能调工具。
        pub tools: Fact<Option<bool>>,
        /// 思考强度有哪几档。
        pub reasoning: Fact<Option<Vec<String>>>,
        /// 默认的思考强度。
        pub effort: Fact<Option<String>>,
        /// 收不收温度。
        pub takes_temperature: Fact<Option<bool>>,
        /// 默认的温度。
        pub temperature: Fact<Option<f64>>,
        /// 给人看的名字。
        pub name: Fact<String>,
        /// 状态（旧的：目录里标的弃用这类）。
        pub status: Fact<Option<String>>,
        /// 请求的接法。
        pub wire: Wire,
    }

    impl Facts {
        /// 思考强度这时有哪几档：没有的是空的。
        #[optimize(size)]
        pub fn levels(&self) -> &[String] {
            self.reasoning.value.as_deref().unwrap_or_default()
        }
    }

    #[optimize(size)]
    fn fact<T>(value: Option<T>, empty: T) -> Fact<T> {
        match value {
            Some(value) => Fact {
                value,
                source: Source::Config {},
            },
            None => Fact {
                value: empty,
                source: Source::Default,
            },
        }
    }

    #[optimize(size)]
    fn texts(value: Option<&Value>) -> Option<Vec<String>> {
        match value? {
            Value::List(values) => Some(
                values
                    .iter()
                    .filter_map(|value| match value {
                        Value::Text(text) => Some(text.to_string()),
                        _ => None,
                    })
                    .collect(),
            ),
            _ => None,
        }
    }

    /// 配置里手写的（`[providers.<id>.models."<model>"]`）压过目录里对上的那一条 `info`（阶段 2 块五）：两边都没写的照驱动的
    /// 保守默认（空着、只收文字）。
    #[optimize(size)]
    pub fn merged(
        values: &Values,
        provider: &str,
        model: &str,
        info: Option<&lm2_core::catalog::Info>,
    ) -> Facts {
        let mut facts = written(values, provider, model);
        let Some(info) = info else {
            usual_levels(&mut facts, values, provider, model, None);
            return facts;
        };
        let catalog = |source: &Source| *source == Source::Default;
        if catalog(&facts.window.source) && info.window.is_some() {
            facts.window = from_catalog(info.window);
        }
        if catalog(&facts.max_output.source) && info.max_output.is_some() {
            facts.max_output = from_catalog(info.max_output);
        }
        if catalog(&facts.inputs.source)
            && let Some(inputs) = info.inputs.filter(|inputs| !inputs.is_empty())
        {
            facts.inputs = from_catalog(inputs.names().map(str::to_string).collect());
        }
        if catalog(&facts.tools.source) && info.tool_call.is_some() {
            facts.tools = from_catalog(info.tool_call);
        }
        let levels = lm2_core::catalog::levels(info, false);
        if catalog(&facts.reasoning.source) && !levels.is_empty() {
            facts.reasoning = from_catalog(Some(levels));
        }
        if catalog(&facts.effort.source) && info.effort.is_some() {
            facts.effort = from_catalog(info.effort.clone());
        }
        if info.temperature.is_some() {
            facts.takes_temperature = from_catalog(info.temperature);
        }
        if let Some(name) = &info.name {
            facts.name = from_catalog(name.clone());
        }
        if info.status.is_some() {
            facts.status = from_catalog(info.status.clone());
        }
        facts.wire = Wire {
            npm: info.npm.clone(),
            interleaved: info.interleaved.clone(),
        };
        usual_levels(&mut facts, values, provider, model, info.npm.as_deref());
        facts
    }

    /// 配置写了默认的思考强度、没写有哪几档、目录也没给的，档位照接口的常见几档（CT-9k，同核心
    /// [`lm2_core::models::facts`]），来源记成驱动的默认。
    #[optimize(size)]
    fn usual_levels(
        facts: &mut Facts,
        values: &Values,
        provider: &str,
        model: &str,
        npm: Option<&str>,
    ) {
        if facts.reasoning.value.is_some() || facts.effort.source != (Source::Config {}) {
            return;
        }
        let written = match values.get(&fill("providers.<id>.driver", &[provider])) {
            Some(Value::Text(name)) => lm2_core::drivers::Driver::parse(name),
            _ => None,
        };
        facts.reasoning = Fact {
            value: Some(lm2_core::models::levels::common_of(
                provider, model, written, npm,
            )),
            source: Source::Default,
        };
    }

    #[optimize(size)]
    fn from_catalog<T>(value: T) -> Fact<T> {
        Fact {
            value,
            source: Source::Catalog {},
        }
    }

    /// 配置里手写的那几格。
    #[optimize(size)]
    fn written(values: &Values, provider: &str, model: &str) -> Facts {
        let get = |leaf: &str| {
            values.get(&fill(
                &format!("providers.<id>.models.<model>.{leaf}"),
                &[provider, model],
            ))
        };
        let count = |leaf: &str| match get(leaf) {
            Some(Value::Int(n)) => u64::try_from(*n).ok(),
            _ => None,
        };
        Facts {
            window: fact(count("window").map(Some), None),
            max_output: fact(count("max_output").map(Some), None),
            inputs: fact(texts(get("inputs")), vec!["text".to_string()]),
            tools: fact(
                match get("tools") {
                    Some(Value::Bool(on)) => Some(Some(*on)),
                    _ => None,
                },
                None,
            ),
            reasoning: fact(texts(get("reasoning")).map(Some), None),
            effort: fact(
                match get("effort") {
                    Some(Value::Text(text)) => Some(Some(text.to_string())),
                    _ => None,
                },
                None,
            ),
            takes_temperature: fact(None, None),
            temperature: fact(
                match get("temperature") {
                    Some(Value::Float(number)) => Some(Some(number.get())),
                    _ => None,
                },
                None,
            ),
            name: fact(None, String::new()),
            status: fact(None, None),
            wire: Wire::default(),
        }
    }
}

/// 配置里的几家供应商。
pub mod provider {
    use std::path::Path;

    use lm2_core::toml;

    use crate::compat::config::key::{names, split};
    use crate::compat::config::{Value, Values};

    pub use lm2_core::models::{Address, Found, KeyRef};

    /// 推不出这一家（旧 `NoModel`）：原话。
    #[derive(Debug, Clone, PartialEq, Eq)]
    pub struct NoModel(pub String);

    /// 配置里有哪几家供应商：照编号排。
    #[optimize(size)]
    pub fn configured(values: &Values) -> Vec<String> {
        names(values.keys(), "providers.<id>", &[])
    }

    /// 主对话的模型（`models.chat`）。
    #[optimize(size)]
    pub fn chat(values: &Values) -> Option<String> {
        match values.get("models.chat") {
            Some(Value::Text(text)) => Some(text.to_string()),
            _ => None,
        }
    }

    /// 推 `id` 这一家（`lm2_core::models::find`：配置、出厂的档案、目录里认出的那一家）。`values` 是配置界面手里的那一份（还没
    /// 存的也算进去）；`cache` 是缓存那一处（没有目录的不查）。
    ///
    /// # Errors
    ///
    /// 没有这一家、推不出地址。
    #[optimize(size)]
    pub fn find(values: &Values, cache: Option<&Path>, id: &str) -> Result<Found, NoModel> {
        lm2_core::models::find(cache, &doc(values), id).map_err(NoModel)
    }

    /// 一份最终值写回「路径 → 值」的样子（引用摊成 `<键>.secret`、`<键>.env`，同读 `config.toml` 摊平的那样）：交给主干照
    /// 配置推的那几样（推一家、取目录）。
    #[optimize(size)]
    pub(crate) fn doc(values: &Values) -> toml::Doc {
        #[optimize(size)]
        fn one(value: &Value) -> toml::Value {
            match value {
                Value::Text(text) => toml::Value::Str(text.to_string()),
                Value::Bool(on) => toml::Value::Bool(*on),
                Value::Int(number) => toml::Value::Int(*number),
                Value::Float(number) => toml::Value::Float(number.get()),
                Value::List(values) => toml::Value::Array(values.iter().map(one).collect()),
                Value::Secret(reference) => {
                    let (kind, name) = reference.parts();
                    toml::Value::Table(vec![(
                        vec![kind.to_string()],
                        toml::Value::Str(name.to_string()),
                    )])
                }
            }
        }
        let mut entries = Vec::new();
        for key in values.keys() {
            let (Some(path), Some(value)) = (split(key), values.get(key)) else {
                continue;
            };
            match value {
                Value::Secret(reference) => {
                    let (kind, name) = reference.parts();
                    let mut path = path;
                    path.push(kind.to_string());
                    entries.push((path, toml::Value::Str(name.to_string())));
                }
                value => entries.push((path, one(value))),
            }
        }
        toml::Doc { entries }
    }
}

/// 目录里的一家。
pub mod onboard {
    /// 目录里的一家（旧 `onboard::Listed`；`lm2_core::catalog::Choice`：编号、名字、接得上没有、放 key 的环境变量）。
    pub use lm2_core::catalog::Choice as Listed;
}

/// 缓存里的模型目录。
pub mod catalog {
    use std::collections::HashMap;
    use std::sync::{Arc, Mutex, PoisonError};

    use lm2_core::catalog::{Held, Info};

    /// 刚取到的一份目录（旧 `models/catalog.rs` 的 `Loaded`）：只记缓存在哪（`<缓存>`，不是 `<缓存>/models`），目录不读进内存
    /// （`lm2_core::catalog` 照缓存里的清单、资料列）；连同留着的正文、这一趟另抽的几家（配置界面要的）。
    #[derive(Debug, Default)]
    pub struct Loaded {
        /// 缓存那一处。
        pub cache: std::path::PathBuf,
        /// 收到的正文（配置界面要留的）。
        pub held: Option<Arc<Held>>,
        /// 另抽的几家：编号、模型。
        pub extra: Vec<(String, Vec<(String, Info)>)>,
    }

    /// 配置界面开着时留着的（2026-12-01 帮手一百一十八，设计第五节甲）：那一趟取到的压缩正文、从它里面抽过的几家的模型、等着抽
    /// 的几家。配置界面关了一起放掉。
    #[derive(Debug, Default)]
    pub struct Kept {
        body: Mutex<Option<Arc<Held>>>,
        models: Mutex<HashMap<String, Vec<(String, Info)>>>,
        pending: Mutex<Vec<String>>,
    }

    #[optimize(size)]
    fn lock<T>(m: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
        m.lock().unwrap_or_else(PoisonError::into_inner)
    }

    impl Kept {
        /// 留着的正文。
        #[optimize(size)]
        pub fn body(&self) -> Option<Arc<Held>> {
            lock(&self.body).clone()
        }

        /// 换上一份正文（新取到的）：以前抽过的作废。
        #[optimize(size)]
        pub fn hold(&self, body: Arc<Held>) {
            *lock(&self.body) = Some(body);
            lock(&self.models).clear();
        }

        /// 抽到的几家记下，从等着的里去掉。
        #[optimize(size)]
        pub fn took(&self, extra: Vec<(String, Vec<(String, Info)>)>) {
            let mut models = lock(&self.models);
            let mut pending = lock(&self.pending);
            for (id, list) in extra {
                pending.retain(|p| *p != id);
                models.insert(id, list);
            }
        }

        /// 抽过的那一家的模型；没抽过的记成等着抽，交回 `None`。
        #[optimize(size)]
        pub fn models(&self, vendor: &str) -> Option<Vec<(String, Info)>> {
            if let Some(list) = lock(&self.models).get(vendor) {
                return Some(list.clone());
            }
            let mut pending = lock(&self.pending);
            if !pending.iter().any(|p| p == vendor) {
                pending.push(vendor.to_owned());
            }
            None
        }

        /// 等着抽的几家。
        #[optimize(size)]
        pub fn pending(&self) -> Vec<String> {
            lock(&self.pending).clone()
        }

        /// 不等了（没取到）：放下这几家，下次要时再记。
        #[optimize(size)]
        pub fn give_up(&self, ids: &[String]) {
            lock(&self.pending).retain(|p| !ids.contains(p));
        }
    }
}

/// 取模型目录。
pub mod refresh {
    use std::path::Path;

    use super::catalog::Loaded;

    /// 目录最大多少字节（同 `lm2_core::catalog::LIMIT`）。
    pub const LIMIT: usize = lm2_core::catalog::LIMIT as usize;

    /// 没取到（旧 `Unfetched`）。
    #[derive(Debug, Clone, PartialEq, Eq)]
    pub enum Unfetched {
        /// 连不上：原话。
        Connect(String),
        /// 超时。
        Timeout,
        /// 状态码不对。
        Status(u16),
        /// 太大。
        TooLarge,
        /// 断了。
        Cut,
        /// 不是目录。
        NotCatalog(String),
        /// 写不进缓存：原话。
        Write(String),
        /// 别的：原话。
        Other(String),
    }

    /// 取一次（旧 `fetch_now`，接 `lm2_core::catalog::fetch_with`：请求压缩、边下边解边抽、写进缓存）：`cache` 是
    /// `<缓存>/models`。`want` 是这一趟要的，`how` 是补还是刷新；正文留着交回（配置界面开着时从里面再抽别的几家）。取到新的交回
    /// [`Loaded`]，和缓存里的一样的交回 `None`。
    ///
    /// # Errors
    ///
    /// 没取到的那一种。
    #[optimize(size)]
    pub fn fetch_now(
        cache: &Path,
        url: &str,
        want: &lm2_core::catalog::Want,
        how: lm2_core::catalog::How,
    ) -> Result<Option<Loaded>, Unfetched> {
        use lm2_core::catalog::{Fetched, Unfetched as Core};
        let root = cache.parent().unwrap_or(cache);
        match lm2_core::catalog::fetch_with(
            root,
            url,
            want,
            how,
            true,
            &lm2_core::turn::Cancel::new(),
        ) {
            Ok(got) if got.fetched == Some(Fetched::NotModified) => Ok(None),
            Ok(got) => Ok(Some(Loaded {
                cache: root.to_path_buf(),
                held: got.held,
                extra: got.extra,
            })),
            Err(Core::Connect(why)) => Err(Unfetched::Connect(why)),
            Err(Core::Timeout) => Err(Unfetched::Timeout),
            Err(Core::Status(status)) => Err(Unfetched::Status(status)),
            Err(Core::TooLarge) => Err(Unfetched::TooLarge),
            Err(Core::Cut) => Err(Unfetched::Cut),
            Err(Core::NotCatalog(why)) => Err(Unfetched::NotCatalog(why)),
            Err(Core::Write(why)) => Err(Unfetched::Write(why)),
            Err(error @ (Core::Cancelled | Core::Other(_))) => {
                Err(Unfetched::Other(error.to_string()))
            }
        }
    }
}
