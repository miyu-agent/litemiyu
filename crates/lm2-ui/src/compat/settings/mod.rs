//! 配置服务（替旧 `lm-engine/src/settings.rs`）：配置界面直接调的那一层。
//!
//! - [`Settings::read`]：读一次 `config.toml`、`secrets.toml` 的名字（不读密钥的值），交回 [`Snapshot`]：配置里写了的、每一项的
//!   最终值和来源、密钥的名字、写坏了的在哪。
//! - [`Settings::preview`]：改几项以后会是什么样，只在内存里算（同 [`Settings::set`] 的查法、改法：在配置的字上改），界面先照它
//!   画，真的写盘在写线程里做。
//! - [`Settings::set`]、[`Settings::store_secret`]：写回配置、存密钥（阶段 2 块五接上）：在原来的字上只动那几项，注释、先后、
//!   别的行一个字节不动（`lm2_core::toml::edit`）；写到旁边再改名，替换前有人手改的在新的字上重来（`lm2_core::conf`）；密钥文件
//!   一律 0600（`lm2_core::secrets`）。
//!
//! 只做界面用的那一层（系统配置 `config.toml`）：旧的项目配置、日志里记一条 `config.changed` 都不搬。

pub mod catalog;
pub mod declared;
pub mod presets;
pub mod schema;

use std::collections::{BTreeMap, BTreeSet};
use std::fmt;

use lm2_core::setup::Paths;

use lm2_core::conf::{self, Failed, Mode};
use lm2_core::toml::edit::{self, Change};

use super::config::key::{Start, fit_start, item_of, split};
use super::config::read::{self, Written};
use super::config::secret::{self, Secret};
use super::config::{ITEMS, Item, Resolved, Value};

/// 取环境变量的办法。
type Lookup = Box<dyn Fn(&str) -> Option<String> + Send + Sync>;

/// 配置服务：数据放哪、怎么取环境变量。
pub struct Settings {
    paths: Paths,
    env: Lookup,
}

impl fmt::Debug for Settings {
    #[optimize(size)]
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Settings")
            .field("paths", &self.paths)
            .finish_non_exhaustive()
    }
}

/// 读到的一份（旧 `Snapshot`）。
#[derive(Debug, Clone)]
pub struct Snapshot {
    /// 有没有 `config.toml`。
    pub exists: bool,
    /// 配置里写着、算数的：真的键到值。
    pub written: BTreeMap<String, Value>,
    /// 每一项的最终值和来源。
    pub resolved: Resolved,
    /// 密钥文件里的名字（不带值）。
    pub secrets: BTreeSet<String>,
    /// 整份读不懂（TOML 写法不对）：第几行第几列；这时只能看、不能存。
    pub broken: Option<(usize, usize)>,
    /// `config.toml` 的字（没有的是空的）。
    pub text: String,
}

/// 改一项：改成什么，或者删掉（恢复默认）。
#[derive(Debug, Clone, PartialEq)]
pub enum Edit {
    /// 键改成这个值。
    Set(String, Value),
    /// 删掉这个键。
    Unset(String),
    /// 删掉这一张表（一家供应商 `providers.<id>`、一个模型 `providers.<id>.models.<model>`）下面写着的全部：清单里没有的键、
    /// 值写错了的也删，免得核心照留下的那几行还当它在。
    Drop(String),
    /// 把前一张表（一家供应商 `providers.<id>`）下面写着的全部搬到后一张表下面（改编号）：清单里没有的键、值写错了的也搬，
    /// 都是写的人自己写的；后一张表下面已经写着东西的不收（不并进去）。
    Move(String, String),
}

impl Edit {
    /// 改的是哪个键。
    #[optimize(size)]
    pub fn key(&self) -> &str {
        match self {
            Edit::Set(key, _) | Edit::Unset(key) | Edit::Drop(key) | Edit::Move(key, _) => key,
        }
    }
}

/// 改不成。什么都没写。
#[derive(Debug)]
pub enum SetError {
    /// 清单里没有这个键。
    UnknownKey(String),
    /// 值不合这一项的类型：键和原因的编号。
    Invalid(String, &'static str),
    /// 文件读不懂：哪一份。
    Broken(String),
    /// 改的时候一直有人在手改。
    Conflict,
    /// 读不了、写不进：系统的原话。
    Io(String),
}

impl fmt::Display for SetError {
    #[optimize(size)]
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            SetError::UnknownKey(key) => write!(f, "unknown config key {key}"),
            SetError::Invalid(key, code) => write!(f, "{key}: {code}"),
            SetError::Broken(key) => write!(f, "config.toml cannot be edited at {key}"),
            SetError::Conflict => write!(f, "config.toml kept changing while saving"),
            SetError::Io(error) => write!(f, "{error}"),
        }
    }
}

impl std::error::Error for SetError {}

impl Settings {
    /// 数据在 `paths` 那一处，环境变量照 `env` 取。不碰磁盘。
    #[optimize(size)]
    pub fn new(paths: Paths, env: impl Fn(&str) -> Option<String> + Send + Sync + 'static) -> Self {
        Self {
            paths,
            env: Box::new(env),
        }
    }

    /// 登记的全部配置项。
    #[optimize(size)]
    pub fn items(&self) -> &'static [Item] {
        ITEMS
    }

    /// 数据放哪。
    #[optimize(size)]
    pub fn paths(&self) -> &Paths {
        &self.paths
    }

    /// 读一次配置和密钥的名字。没有的文件照空的办；写错的那几项照没写。
    ///
    /// # Errors
    ///
    /// 哪一份读不了、不是 UTF-8，密钥文件的 TOML 写法不对。
    #[optimize(size)]
    pub fn read(&self) -> Result<Snapshot, SetError> {
        let file =
            conf::read(&self.paths.config_file()).map_err(|e| SetError::Io(e.to_string()))?;
        let exists = file.is_some();
        let text = file.map(|file| file.text).unwrap_or_default();
        let secrets = self.secret_names()?;
        Ok(self.snapshot_of(text, exists, secrets))
    }

    /// 照配置的字 `text` 算一份（不碰磁盘）。
    #[optimize(size)]
    fn snapshot_of(&self, text: String, exists: bool, secrets: BTreeSet<String>) -> Snapshot {
        let (written, broken) = match read::parse(ITEMS, &text) {
            Ok(written) => (written, None),
            Err(at) => (Written::new(), Some(at)),
        };
        let resolved = Resolved::merge(ITEMS, &written, &|name| (self.env)(name));
        Snapshot {
            exists,
            written,
            resolved,
            secrets,
            broken,
            text,
        }
    }

    /// 改几项以后会是什么样（同 [`Settings::set`] 的查法、改法），只在内存里算，不读不写磁盘。`names` 是这一下会新存进密钥
    /// 文件的名字。
    ///
    /// # Errors
    ///
    /// 键不认得、值不对、文件读不懂。
    #[optimize(size)]
    pub fn preview(
        &self,
        now: &Snapshot,
        edits: &[Edit],
        names: &[String],
    ) -> Result<Snapshot, SetError> {
        self.check(edits)?;
        if now.broken.is_some() {
            return Err(SetError::Broken("config.toml".to_string()));
        }
        let (text, changed) = edit_text(&now.text, edits)?;
        let mut secrets = now.secrets.clone();
        secrets.extend(names.iter().cloned());
        Ok(self.snapshot_of(text, now.exists || !changed.is_empty(), secrets))
    }

    /// 每一项认得、值合这一项的类型。
    #[optimize(size)]
    fn check(&self, edits: &[Edit]) -> Result<(), SetError> {
        // 删的、搬的得是清单里某几项所在的那一张表（照占位认人起的名字）。
        let table = |key: &String| {
            let table = split(key).filter(|segments| {
                ITEMS
                    .iter()
                    .any(|item| fit_start(item.key, segments) == Start::Yes)
            });
            table
                .map(drop)
                .ok_or_else(|| SetError::UnknownKey(key.clone()))
        };
        for one in edits {
            match one {
                Edit::Drop(key) => table(key)?,
                Edit::Move(from, to) => table(from).and_then(|()| table(to))?,
                Edit::Set(..) | Edit::Unset(_) => {
                    let item = item_of(ITEMS, one.key())
                        .ok_or_else(|| SetError::UnknownKey(one.key().to_string()))?;
                    if let Edit::Set(key, value) = one {
                        item.kind
                            .check(value)
                            .map_err(|code| SetError::Invalid(key.clone(), code.as_str()))?;
                    }
                }
            }
        }
        Ok(())
    }

    /// 密钥文件里写对了的名字（只看名字）。
    #[optimize(size)]
    fn secret_names(&self) -> Result<BTreeSet<String>, SetError> {
        match lm2_core::secrets::read(&self.paths) {
            Ok(stored) => Ok(stored.names()),
            Err(lm2_core::secrets::Error::Io(error)) => Err(SetError::Io(error)),
            Err(_) => Err(SetError::Broken("secrets.toml".to_string())),
        }
    }

    /// 改几项（[`Edit`]）：一起查、一起写，有一项不对整条不收。和文件里一样的不动；全都一样的不写盘。交回真的改了的键。
    ///
    /// # Errors
    ///
    /// 见 [`SetError`]。
    #[optimize(size)]
    pub fn set(&self, edits: &[Edit]) -> Result<Vec<String>, SetError> {
        self.check(edits)?;
        let mut changed = Vec::new();
        let written = conf::update(&self.paths.config_file(), Mode::Keep, &mut |text| {
            let (edited, keys) = edit_text(text, edits)?;
            changed = keys;
            Ok((!changed.is_empty()).then_some(edited))
        });
        match written {
            Ok(_) => Ok(changed),
            Err(Failed::Edit(error)) => Err(error),
            Err(Failed::Read(error)) => Err(SetError::Io(error.to_string())),
            Err(Failed::Write(error)) => Err(SetError::Io(error.to_string())),
            Err(Failed::Conflict) => Err(SetError::Conflict),
        }
    }

    /// 存一个密钥：名字照 `wanted`，已经有这个名字的接 `-2`、`-3`……错开，文件一律 0600。交回存成的名字。明文不进报错。
    ///
    /// # Errors
    ///
    /// 名字不合写法；密钥文件读不了、读不懂、写不进；一直有人在手改。
    #[optimize(size)]
    pub fn store_secret(&self, wanted: &str, value: &Secret) -> Result<String, SetError> {
        use lm2_core::secrets::Error;
        if !secret::valid_name(wanted) {
            return Err(SetError::Invalid(wanted.to_string(), "bad_format"));
        }
        lm2_core::secrets::store(&self.paths, wanted, value.expose()).map_err(|error| match error {
            Error::BadName => SetError::Invalid(wanted.to_string(), "bad_format"),
            Error::Broken(_) => SetError::Broken("secrets.toml".to_string()),
            Error::Io(error) => SetError::Io(error),
            Error::Conflict => SetError::Conflict,
        })
    }
}

/// 在配置的字 `text` 上照 `edits` 改：和文件里一样的不动。交回改好的字、真的改了的键。
#[optimize(size)]
fn edit_text(text: &str, edits: &[Edit]) -> Result<(String, Vec<String>), SetError> {
    read::parse(ITEMS, text).map_err(|_| SetError::Broken("config.toml".to_string()))?;
    let mut edited = text.to_string();
    let mut changed = Vec::new();
    for one in edits {
        let key = one.key();
        let path = split(key).ok_or_else(|| SetError::UnknownKey(key.to_string()))?;
        let value;
        let to;
        let change = match one {
            Edit::Set(_, set) => {
                value = set.toml();
                Change::Set(&path, &value)
            }
            Edit::Unset(_) => Change::Unset(&path),
            Edit::Drop(_) => Change::Drop(&path),
            Edit::Move(_, new) => {
                to = split(new).ok_or_else(|| SetError::UnknownKey(new.clone()))?;
                Change::Move(&path, &to)
            }
        };
        let now = read::parse(ITEMS, &edited).unwrap_or_default();
        if let Edit::Set(_, wanted) = one
            && now.get(key) == Some(wanted)
        {
            continue;
        }
        let next = edit::apply(&edited, change).map_err(|_| SetError::Broken(key.to_string()))?;
        if next != edited {
            changed.push(key.to_string());
            edited = next;
        }
    }
    Ok((edited, changed))
}

/// 不撞 `taken` 的名字：`wanted`，撞了接 `-2`、`-3`……接上以后不合写法（太长）的没有（旧 `free_name`）。
pub use lm2_core::secrets::free_name;

#[cfg(test)]
mod headers_tests {
    use super::{Edit, ITEMS, Value, edit_text, read};

    /// 施工 PH-1：手写的 `providers.<id>.headers` 设置页不画，设置页改这一家别的项时，那一行一个字节不变、照旧算数。
    #[test]
    fn saving_from_the_settings_page_keeps_written_headers() {
        let headers =
            "headers = [\"X-Model: {model}\", \"X-Token: Bearer {secret:relay}\"]  # 中转要的\n";
        let text = format!(
            "[providers.relay]\nname = \"中转\"\nbase_url = \"http://127.0.0.1:9/v1\"\n{headers}\n[models]\nchat = \"relay/m1\"\n"
        );
        let (edited, changed) = edit_text(
            &text,
            &[
                Edit::Set("providers.relay.name".into(), Value::Text("中转二".into())),
                Edit::Set(
                    "providers.relay.base_url".into(),
                    Value::Text("http://127.0.0.1:10/v1".into()),
                ),
                Edit::Set("providers.relay.local".into(), Value::Bool(true)),
            ],
        )
        .expect("改得了");
        assert_eq!(changed.len(), 3, "{edited}");
        assert!(edited.contains(headers), "{edited}");
        let written = read::parse(ITEMS, &edited).expect("读得懂");
        assert!(
            written.contains_key("providers.relay.headers"),
            "{written:?}"
        );
    }
}
