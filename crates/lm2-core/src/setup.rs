//! 起来时要的三样：数据目录在哪、配置怎么说、HTTPS 信哪些证书。
//!
//! 数据目录同 litemiyu：给了 `LITEMIYU_HOME` 的，下面分 `config/`、`data/`、`cache/`、`state/`；没给的照 XDG
//! （`~/.config/litemiyu` 等）。

use std::path::{Path, PathBuf};

use crate::toml;

mod priced;
mod tls;
pub mod usable;

#[cfg(target_os = "macos")]
pub use tls::{KEYCHAIN_SUB, keychain_entry};
pub use tls::{client_for, keychain_prefetch, tls, tls_unless, tls_unused};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Paths {
    pub config: PathBuf,
    pub data: PathBuf,
    pub cache: PathBuf,
    /// 状态：输入历史、终端颜色的记录、崩溃记录这类给人查的（全屏界面用）。
    pub state: PathBuf,
}

impl Paths {
    /// 照环境找。应急模式（[`crate::rescue`]）找不到家目录的照一处不存在的地方（什么都读不到，也不会建）。
    pub fn from_env() -> Result<Paths, String> {
        match Paths::located() {
            Err(_) if crate::rescue::on() => Ok(Paths::under(Path::new(crate::rescue::NOWHERE))),
            located => located,
        }
    }

    fn located() -> Result<Paths, String> {
        let var = |k: &str| {
            std::env::var_os(k)
                .filter(|v| !v.is_empty())
                .map(PathBuf::from)
        };
        if let Some(root) = var("LITEMIYU_HOME") {
            return Ok(Paths::under(&root));
        }
        // 同旧程序的原话（界面照 `why.exact` 换成「找不到存放数据的位置：…」）。
        let home =
            var("HOME").ok_or("no place for the data: neither LITEMIYU_HOME nor HOME is set")?;
        let xdg = |k: &str, fallback: &str| {
            // XDG 的变量照规范只认绝对路径，写了相对路径的当没写（同旧程序 `store/paths.rs` 的 `locate`），数据不落进当前目录。
            var(k)
                .filter(|dir| dir.is_absolute())
                .unwrap_or_else(|| home.join(fallback))
                .join("litemiyu")
        };
        Ok(Paths {
            config: xdg("XDG_CONFIG_HOME", ".config"),
            data: xdg("XDG_DATA_HOME", ".local/share"),
            cache: xdg("XDG_CACHE_HOME", ".cache"),
            state: xdg("XDG_STATE_HOME", ".local/state"),
        })
    }

    /// 四处都在 `root` 下面（`LITEMIYU_HOME` 的写法）。
    pub fn under(root: &Path) -> Paths {
        Paths {
            config: root.join("config"),
            data: root.join("data"),
            cache: root.join("cache"),
            state: root.join("state"),
        }
    }

    /// `config.toml`。
    pub fn config_file(&self) -> PathBuf {
        self.config.join("config.toml")
    }

    /// 密钥：`secrets.toml`。
    pub fn secrets_file(&self) -> PathBuf {
        self.config.join("secrets.toml")
    }

    /// 技能：`skills/`。
    pub fn skills(&self) -> PathBuf {
        self.config.join("skills")
    }

    /// 模型目录和供应商的模型列表：`<缓存>/models`。
    pub fn model_cache(&self) -> PathBuf {
        self.cache.join("models")
    }
}

/// 在用的那一个模型：哪家、叫什么、地址、key；配置里写了的窗口、价格（`[providers.<家>.models."<模型>"]` 的 `window`、
/// `price`，阶段 2 块二：侧边栏、底栏的账照它算；没写的照模型目录）。
#[derive(Clone, Debug, Default)]
pub struct Model {
    pub provider: String,
    pub name: String,
    pub base_url: String,
    pub key: Option<String>,
    pub window: Option<u64>,
    /// 用出来的窗口（[`crate::models::learned`]）：配置里没写窗口的照它，比模型目录的先算。
    pub learned: Option<u64>,
    pub price: Option<Price>,
    /// 压缩触发线：上下文用到窗口的百分之几时自动压缩（配置 `compaction.line`，20 到 95，出厂 85；阶段 2 块三）。
    pub compaction_line: Option<u64>,
    /// 提前在后台压好一份（配置 `compaction.prepare`，出厂开着；阶段 3，`turn/prepare.rs`）：没写的是 `None`。
    pub compaction_prepare: Option<bool>,
    /// 阶段 2 块四：配置里那一家写的接口（`driver`；没写的照档案、模型目录推，[`crate::models::driver`]）。
    pub driver: Option<crate::drivers::Driver>,
    /// 配置里这个模型写的能收哪几种输入（`inputs = ["text", "image"]`）；没写的照模型目录。
    pub inputs: Option<Vec<String>>,
    /// 配置里这个模型写的思考强度有哪几档（`reasoning = [...]`）；没写的照模型目录，目录也没有、写了 `effort` 的照接口的常见几档
    /// （[`crate::models::levels`]）。
    pub reasoning: Option<Vec<String>>,
    /// 配置里这个模型默认的思考强度（`effort`）。
    pub effort: Option<String>,
    /// 配置里这个模型写的最大输出（`max_output`）；没写的照模型目录。
    pub max_output: Option<u64>,
    /// 配置里这个模型写的价格倍率（`price_multiplier`，0 到 1000，同旧程序；M-12）：花费照它乘，没写的照 1。
    pub price_multiplier: Option<f64>,
    /// 配置里这个模型默认的温度（`temperature`，同旧程序：小数或整数，0 到 2，别的照没写）；这个模型用不用得了另查
    /// （[`crate::models::Facts::temperature`]）。
    pub temperature: Option<f64>,
    /// 这一家是本机的服务（`local`；没写的照地址认）：价格照 0 算。
    pub local: Option<bool>,
    /// 这一家对上模型目录里的哪一家（`catalog`）、这个模型对上目录里的哪一条（模型的 `catalog`，`"供应商/模型"`）。
    pub catalog: Option<String>,
    pub model_catalog: Option<String>,
    /// 配置里这一家写的显示名（`providers.<编号>.name`，去掉两头的空白，空的不算）：回合开始带的模型那一行照它写（同旧程序
    /// `session/route/identity.rs`），没写的写编号（[`Model::provider_shown`]）。
    pub provider_name: Option<String>,
    /// 这一家这时用不上（配置里没有、推不出地址、key 取不到，`setup/usable.rs`）：旧程序的那一句原话。连供应商要的照样备
    /// （[`crate::turn::Conn`]），回合不发请求，照「没有可用的模型」（`no_model`）结束。
    pub unusable: Option<String>,
    /// 配置里这一家手写的另配的头（`providers.<编号>.headers`，施工 PH-1，[`crate::models::headers::resolved`]）：引用的密钥、
    /// 环境变量取好了，种子和这一次请求的几格（施工 PH-3）发的时候再填。写错了的整个不收（界面列「已忽略」）。
    pub headers: Vec<(String, crate::models::headers::Template)>,
    /// 照模型分级的哪一档取的（引用写成 `@flagship` 这类，[`tier_of`]）：会话记的、界面写的是那一档，请求照这一档这时填的模型发。
    pub tier: Option<&'static str>,
}

/// 价格（阶段 2 块四换成带分档的那一份，[`crate::price`]）。
pub use crate::price::Price;

impl Model {
    /// 回合开始带的模型那一行写的供应商：配置里写的显示名，没写的是编号。
    pub fn provider_shown(&self) -> &str {
        self.provider_name.as_deref().unwrap_or(&self.provider)
    }

    /// `供应商/模型`：真正发请求的那一个（日志里每条回答记的、回答末尾那一行写的）。没填模型的那一档（[`usable::tier_unset`]）
    /// 没有供应商，写那一档的引用。
    pub fn label(&self) -> String {
        match self.provider.is_empty() {
            true => self.name.clone(),
            false => format!("{}/{}", self.provider, self.name),
        }
    }

    /// 会话用的引用：照模型分级取的写那一档（`@flagship`），别的同 [`Model::label`]。会话的 `meta.json`、底栏、`/model` 的「当前」照它。
    pub fn reference(&self) -> String {
        match self.tier {
            Some(tier) => format!("@{tier}"),
            None => self.label(),
        }
    }
}

/// 模型分级的三档（MP-1，2026-12-08 项目主人定）：配置 `[models]` 里的 `flagship`、`normal`、`lite`，每档填一个模型（`供应商/模型`），
/// 都可以不写。派子代理时 `subagent` 的 `model` 参数照它选；写模型的地方写 `@flagship` 这类引用的，用那一档这时填的模型。
pub const TIERS: [&str; 3] = ["flagship", "normal", "lite"];

/// 三档的中文写法（人打字时也认：`/model @轻量`、`--model @轻量`）。
const TIER_NAMES_ZH: [&str; 3] = ["旗舰", "普通", "轻量"];

/// `reference` 是模型分级的某一档（`@flagship`，也认 `@旗舰`）：交回那一档的编号。
pub fn tier_of(reference: &str) -> Option<&'static str> {
    let name = reference.trim().strip_prefix('@')?;
    TIERS
        .iter()
        .zip(TIER_NAMES_ZH)
        .find(|(tier, zh)| **tier == name || *zh == name)
        .map(|(tier, _)| *tier)
}

/// 配置里 `tier` 那一档填的模型（`供应商/模型`）；没填、写法不对的（又写成一档的也算）是 `None`。
pub fn tier_model<'d>(doc: &'d toml::Doc, tier: &str) -> Option<&'d str> {
    doc.str(&["models", tier]).filter(|r| is_reference(r))
}

/// 写成了 `供应商/模型`（两段都不空，不是 `@` 开头的）。
fn is_reference(reference: &str) -> bool {
    !reference.starts_with('@')
        && reference
            .split_once('/')
            .is_some_and(|(p, n)| !p.is_empty() && !n.is_empty())
}

/// 拿不到能用的模型。
pub enum Unready {
    /// 没配：没有配置文件，或者没写 `[models] chat`（litemiyu 的「没有可用的模型」，`ask` 以 5 退出）。
    NoModel,
    /// 配置读不了、写得不对：原因。
    Config(String),
    /// 点名要的模型（`ask --model`、会话记着的）配置里没有：原因。
    Unknown(String),
}

/// 读配置：没有配置文件的是 `None`；读不了、不是 TOML 的交回原因。应急模式照这一次运行的那一份（[`crate::rescue::doc`]），不读文件。
pub fn config(paths: &Paths) -> Result<Option<toml::Doc>, String> {
    if let Some(doc) = crate::rescue::doc() {
        return Ok(Some(crate::named_env::noted(doc)));
    }
    // 同旧程序（`config/problem.rs` 的 `TooBig`、`NotUtf8`、`Unreadable`）：超过 1 MiB 的不读，不是 UTF-8 的、读不了的报
    // 「config.toml: <原因>」，不带完整路径（应急模式读配置的那一份同样写，`rescue.rs` 的 `load`）。
    let text = match crate::conf::read(&paths.config_file()) {
        Ok(Some(read)) => read.text,
        Ok(None) => return Ok(None),
        Err(e) => return Err(format!("config.toml: {e}")),
    };
    toml::parse(&text)
        .map(|doc| Some(crate::named_env::noted(doc)))
        // 同旧程序的原话（界面照 `why.patterns` 换成「config.toml 第 1 行第 5 列有 TOML 语法错误」这类）。
        .map_err(|e| {
            format!(
                "config.toml: not valid TOML at line {}, column {}",
                e.line, e.column
            )
        })
}

/// 密钥文件读得懂（同旧程序：配置连同 `secrets.toml` 一起读，密钥文件读不了、写坏了的整个配置读不了，报「secrets.toml 第几行第几列
/// 有 TOML 语法错误」，不管 key 是不是从这里取）。没有这份文件的算读得懂；应急模式照它那一份（`rescue.rs` 的 `load` 另查过）。
/// 报的话里只有第几行第几列，不带原文（原文就是密钥）。
fn secrets_readable(paths: &Paths) -> Result<(), String> {
    if crate::rescue::on() {
        return Ok(());
    }
    match crate::conf::read(&paths.secrets_file()) {
        Ok(Some(read)) => toml::parse(&read.text).map(drop).map_err(|e| {
            format!(
                "secrets.toml: not valid TOML at line {}, column {}",
                e.line, e.column
            )
        }),
        Ok(None) => Ok(()),
        Err(e) => Err(format!("secrets.toml: {e}")),
    }
}

/// 照配置取模型：`wanted`（`供应商/模型`）给了的取它，没给的取 `[models] chat`。
pub fn model(paths: &Paths, wanted: Option<&str>) -> Result<Model, Unready> {
    let doc = config(paths).map_err(Unready::Config)?;
    let Some(doc) = doc else {
        return Err(Unready::NoModel);
    };
    secrets_readable(paths).map_err(Unready::Config)?;
    let line = match doc.get(&["compaction", "line"]) {
        Some(toml::Value::Int(n)) => u64::try_from(*n).ok().map(|n| n.clamp(20, 95)),
        _ => None,
    };
    let picked = match wanted {
        // 点名要的（`ask --model`、会话记着的）配置里要有这一家（同旧程序 `reference::record`），用不用得上到发请求时才看。
        // 照模型分级取的那一档的模型用不上的（没填、那一家没了）也照开，到发请求时照用不上报（同 `[models] chat`）。
        Some(wanted) => resolve(paths, &doc, wanted)
            .and_then(|m| match &m.unusable {
                Some(why) if m.tier.is_none() && !usable::listed(&doc, &m.provider) => {
                    Err(why.clone())
                }
                _ => Ok(m),
            })
            .map_err(Unready::Unknown),
        None => {
            let chat = doc.str(&["models", "chat"]).ok_or(Unready::NoModel)?;
            // LM-8 砍了模型池：还指着池（`@名字`）的照没配模型（同旧程序，提示点名 `models.chat`）；写法不对的也是（旧程序读配置
            // 时丢掉写错的值）。写成模型分级的一档（`@normal`，MP-1）的照那一档。
            if tier_of(chat).is_none() && !is_reference(chat) {
                return Err(Unready::NoModel);
            }
            resolve(paths, &doc, chat).map_err(Unready::Config)
        }
    };
    let prepare = match doc.get(&["compaction", "prepare"]) {
        Some(toml::Value::Bool(on)) => Some(*on),
        _ => None,
    };
    picked.map(|m| Model {
        compaction_line: line,
        compaction_prepare: prepare,
        ..m
    })
}

/// `供应商/模型` 照配置里那一家的地址、key 拼好。
pub fn resolve(paths: &Paths, doc: &toml::Doc, reference: &str) -> Result<Model, String> {
    // 模型分级的一档（MP-1）：照那一档这时填的模型拼，记下是哪一档；没填的照用不上（到发请求时报 [`usable::tier_unset`]）。
    if let Some(tier) = tier_of(reference) {
        let model = match tier_model(doc, tier) {
            Some(filled) => resolve(paths, doc, filled)?,
            None => Model {
                name: format!("@{tier}"),
                unusable: Some(usable::tier_unset(tier)),
                ..Model::default()
            },
        };
        return Ok(Model {
            tier: Some(tier),
            ..model
        });
    }
    let (provider, name) = reference
        .split_once('/')
        .filter(|(p, n)| !p.is_empty() && !n.is_empty())
        .ok_or_else(|| usable::not_a_model(reference))?;
    // 配置里没有这一家的、推不出地址的、key 取不到的照旧程序到发请求时才报「没有可用的模型」（`setup/usable.rs`）：会话照开，
    // 这一轮不发。
    if !usable::listed(doc, provider) {
        return Ok(Model {
            provider: provider.to_owned(),
            name: name.to_owned(),
            unusable: Some(usable::no_provider(provider)),
            ..Model::default()
        });
    }
    // 写着 `driver = "acp"` 的（以前的「把别的 agent 当模型」，RM-1 去掉了）：这一家停用，照用不上的那样报明白的一句。
    if usable::retired_agent(doc, provider) {
        return Ok(Model {
            provider: provider.to_owned(),
            name: name.to_owned(),
            unusable: Some(usable::retired(provider)),
            ..Model::default()
        });
    }
    // 没写地址的照档案（写了 `catalog` 的照它），再照目录里认出的那一家的 `api`（同旧程序 `provider::provider`；配置界面里照目录
    // 加的一家只写 key，阶段 2 块五）。
    let (base_url, mut unusable) = match usable::base_url(paths, doc, provider) {
        Ok(url) => (url, None),
        Err(why) => (String::new(), Some(why)),
    };
    let key = crate::models::key(paths, doc, provider).value;
    if unusable.is_none() && key.is_none() && usable::key_is_a_reference(doc, provider) {
        unusable = Some(usable::no_usable_key(provider));
    }
    // 手写的头里引用的密钥、环境变量照 key 的取法取（施工 PH-1）：取不到的这一家这一次用不上，同 key 取不到。
    let headers = crate::models::headers::configured(paths, doc, provider).unwrap_or_else(|why| {
        unusable.get_or_insert(why);
        Vec::new()
    });
    let window = match doc.get(&["providers", provider, "models", name, "window"]) {
        Some(toml::Value::Int(w)) => u64::try_from(*w).ok(),
        _ => None,
    };
    let at_model = |what: &str| doc.get(&["providers", provider, "models", name, what]);
    let words = |v: Option<&toml::Value>| match v {
        Some(toml::Value::Array(items)) => Some(
            items
                .iter()
                .filter_map(|v| match v {
                    toml::Value::Str(s) => Some(s.clone()),
                    _ => None,
                })
                .collect(),
        ),
        _ => None,
    };
    Ok(Model {
        provider: provider.to_owned(),
        provider_name: doc
            .str(&["providers", provider, "name"])
            .map(str::trim)
            .filter(|n| !n.is_empty())
            .map(str::to_owned),
        name: name.to_owned(),
        base_url,
        key,
        window,
        learned: crate::models::learned::window(&paths.state, provider, name),
        price: priced::written(doc, provider, name),
        compaction_line: None,
        compaction_prepare: None,
        driver: doc
            .str(&["providers", provider, "driver"])
            .and_then(crate::drivers::Driver::parse),
        inputs: words(at_model("inputs")),
        reasoning: words(at_model("reasoning")),
        effort: match at_model("effort") {
            Some(toml::Value::Str(s)) => Some(s.clone()),
            _ => None,
        },
        max_output: match at_model("max_output") {
            Some(toml::Value::Int(n)) => u64::try_from(*n).ok(),
            _ => None,
        },
        price_multiplier: priced::multiplier(at_model("price_multiplier")),
        temperature: temperature(at_model("temperature")),
        local: match doc.get(&["providers", provider, "local"]) {
            Some(toml::Value::Bool(b)) => Some(*b),
            _ => None,
        },
        catalog: doc
            .str(&["providers", provider, "catalog"])
            .map(str::to_owned),
        model_catalog: match at_model("catalog") {
            Some(toml::Value::Str(s)) => Some(s.clone()),
            _ => None,
        },
        unusable,
        headers,
        tier: None,
    })
}

/// 配置里写的温度（同旧程序配置清单的 `kind: float [0, 2]`：小数也收整数，有限、在 0 到 2 之间的才算，别的照没写）。
fn temperature(value: Option<&toml::Value>) -> Option<f64> {
    let t = match value? {
        toml::Value::Float(f) => *f,
        toml::Value::Int(i) => *i as f64,
        _ => return None,
    };
    (t.is_finite() && (0.0..=2.0).contains(&t)).then_some(t)
}

#[cfg(test)]
mod headers_tests;

#[cfg(test)]
mod tests {
    use super::{Paths, resolve, temperature, tier_of, usable};
    use crate::toml::Value;

    /// 模型分级（MP-1）：`@lite`（也认 `@轻量`）照那一档填的模型拼、记下是哪一档；没填的照用不上（那一句认得出）；退役的池照旧
    /// 不是模型；`chat = "@lite"` 照那一档开。
    #[test]
    fn a_tier_resolves_to_its_model_and_remembers_the_tier() {
        let paths = Paths::under(std::path::Path::new("/nonexistent/lm2-tier"));
        let doc = crate::toml::parse(
            "[providers.p]\nbase_url = \"http://127.0.0.1:9/v1\"\n[models]\nchat = \"p/a\"\nlite = \"p/small\"\nnormal = \"@lite\"\n",
        )
        .expect("写法对");
        let lite = resolve(&paths, &doc, "@lite").expect("拼得出");
        assert_eq!(
            (lite.label(), lite.reference()),
            ("p/small".into(), "@lite".into())
        );
        assert!(lite.unusable.is_none() && lite.base_url.starts_with("http://127.0.0.1:9"));
        assert_eq!(
            resolve(&paths, &doc, "@轻量")
                .expect("中文也认")
                .reference(),
            "@lite"
        );
        let unset = resolve(&paths, &doc, "@normal").expect("没填的照开");
        let why = unset.unusable.clone().expect("用不上");
        assert_eq!(
            why, "no model is set for the normal tier",
            "填成一档的不算填了"
        );
        assert!(usable::is_tier_unset(&why) && !usable::is_tier_unset("no provider \"p\""));
        assert_eq!(
            (unset.reference(), unset.label()),
            ("@normal".into(), "@normal".into())
        );
        assert!(
            resolve(&paths, &doc, "@duo").is_err(),
            "退役的池照旧不是模型"
        );
        let plain = resolve(&paths, &doc, "p/a").expect("拼得出");
        assert_eq!((plain.reference(), plain.tier), ("p/a".into(), None));
        assert_eq!(
            (
                tier_of("@旗舰"),
                tier_of("@flagship"),
                tier_of("flagship"),
                tier_of("@duo")
            ),
            (Some("flagship"), Some("flagship"), None, None)
        );
    }

    /// 配置里写的温度照旧程序的清单读：小数、整数都收，有限、在 0 到 2 之间才算。
    #[test]
    fn the_temperature_reads_like_the_old_list() {
        assert_eq!(temperature(Some(&Value::Float(0.5))), Some(0.5));
        assert_eq!(temperature(Some(&Value::Int(1))), Some(1.0));
        assert_eq!(temperature(Some(&Value::Float(0.0))), Some(0.0));
        assert_eq!(temperature(Some(&Value::Float(2.0))), Some(2.0));
        assert_eq!(temperature(Some(&Value::Float(2.5))), None);
        assert_eq!(temperature(Some(&Value::Float(-0.5))), None);
        assert_eq!(temperature(Some(&Value::Float(f64::NAN))), None);
        assert_eq!(temperature(Some(&Value::Str("0.5".into()))), None);
        assert_eq!(temperature(None), None);
    }
}
