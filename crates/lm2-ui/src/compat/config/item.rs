//! 一项的声明（旧 `lm-kernel/src/config/item.rs`、`item/kind.rs`）：键、类型、默认值、环境变量、什么时候生效、界面提示。
//! 只留配置界面用到的那几种类型（旧的还有模型、几行的字、英文、模型或几个词，界面画的项里没有，不搬）和控件。

use std::borrow::Cow;

use super::Value;
use super::key;
use super::secret::{self, Reference};

/// 一个配置项（旧 `Item`；旧的 `tighten` 只管项目配置，不搬）。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Item {
    /// 键，人起的名字那一段写成占位（`providers.<id>.base_url`）。
    pub key: &'static str,
    /// 类型。
    pub kind: Kind,
    /// 默认值；没有的不写就是没有。
    pub default: Option<Value>,
    /// 能放在哪几层（这里只有系统这一层）。
    pub layers: &'static [Layer],
    /// 这一次启动由哪个环境变量压过它。
    pub env: Option<&'static str>,
    /// 什么时候生效。
    pub applies: Applies,
    /// 界面提示。
    pub ui: Ui,
}

impl Item {
    /// 键里有没有人起的名字那一段。
    #[optimize(size)]
    pub fn is_pattern(&self) -> bool {
        key::is_pattern(self.key)
    }
}

/// 一层配置（旧 `Layer`）：界面只读系统这一层。
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Layer {
    /// `config.toml`。
    System,
}

/// 什么时候生效（旧 `Applies`）。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Applies {
    /// 当场。
    Now,
    /// 以后开的会话。
    NewSession,
    /// 下一个回合开始时。
    NextTurn,
    /// 下次启动。
    HeadStart,
}

impl Applies {
    /// 资源里的写法：`now`、`new_session`、`next_turn`、`head_start`。
    #[optimize(size)]
    pub fn as_str(self) -> &'static str {
        match self {
            Applies::Now => "now",
            Applies::NewSession => "new_session",
            Applies::NextTurn => "next_turn",
            Applies::HeadStart => "head_start",
        }
    }
}

/// 界面提示（旧 `Ui`）。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Ui {
    /// 在哪一页。
    pub page: &'static str,
    /// 哪一组。
    pub group: &'static str,
    /// 常用项排在前面。
    pub common: bool,
    /// 用什么控件。
    pub control: Control,
    /// 设置页不画。
    pub hidden: bool,
}

/// 设置页用的控件（旧 `Control`，只留登记的项用到的几种）。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Control {
    /// 下拉。
    Select,
    /// 开关。
    Toggle,
    /// 一行字。
    Text,
    /// 数。
    Number,
    /// 列表。
    List,
}

/// 一项的类型（旧 `item/kind.rs` 的 `Kind`，只留登记的项用到的几种）。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    /// 几个选项里的一个。
    Option(&'static [&'static str]),
    /// 开关。
    Bool,
    /// 密钥的引用。
    Secret,
    /// 整数，两头都算。
    Int {
        /// 最小。
        min: i64,
        /// 最大。
        max: i64,
    },
    /// 网址（`http://`、`https://`），也能是环境变量的引用。
    Url,
    /// 名字（同密钥的名字的写法）。
    Name,
    /// 引用一个模型：`供应商/模型`，或者模型分级的一档（`@flagship`）。
    Reference,
    /// 列表：每一个照里面的类型。
    List(&'static Kind),
    /// 小数，两头都算。
    Float {
        /// 最小。
        min: i64,
        /// 最大。
        max: i64,
    },
    /// 一行字：不空、不超过 `max` 个字符、没有控制字符。
    Text {
        /// 最多几个字符。
        max: usize,
    },
    /// 几行字（2026-11-28，用户身份的「具体描述」，同 Miyu `lines`）：不空、不超过 `max` 个字符，换行、制表符以外没有控制字符。
    Lines {
        /// 最多几个字符。
        max: usize,
    },
    /// 一条另配的请求头（施工 PH-1，`providers.<id>.headers`）：`名字: 值`，认法同 [`lm2_core::models::headers::line`]（不许写的头、
    /// 认不出的占位、太长的都不合）。
    Header,
    /// 时长：`30m`、`24h`、`90s`、`60`（秒），两头都算。
    Duration {
        /// 最短几秒。
        min: u64,
        /// 最长几秒。
        max: u64,
    },
}

/// 值不合类型的原因（旧 `problem.rs` 的 `Code`，只留 [`Kind::check`] 交的几种）。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Code {
    /// 类型不对。
    WrongType,
    /// 不在选项里。
    NotAnOption,
    /// 超出范围。
    OutOfRange,
    /// 写法不对。
    BadFormat,
}

impl Code {
    /// 原因的编号。
    #[optimize(size)]
    pub fn as_str(self) -> &'static str {
        match self {
            Code::WrongType => "wrong_type",
            Code::NotAnOption => "not_an_option",
            Code::OutOfRange => "out_of_range",
            Code::BadFormat => "bad_format",
        }
    }
}

impl Kind {
    /// 值合不合这种类型（旧 `Kind::check`）。
    ///
    /// # Errors
    ///
    /// 不合的原因。
    #[optimize(size)]
    pub fn check(&self, value: &Value) -> Result<(), Code> {
        match (self, value) {
            (Kind::Option(options), Value::Text(text)) => match options.contains(&text.as_ref()) {
                true => Ok(()),
                false => Err(Code::NotAnOption),
            },
            (Kind::Bool, Value::Bool(_)) | (Kind::Secret, Value::Secret(_)) => Ok(()),
            (Kind::Int { min, max }, Value::Int(number)) => match (*min..=*max).contains(number) {
                true => Ok(()),
                false => Err(Code::OutOfRange),
            },
            (Kind::Url, Value::Text(text)) => format_ok(url(text)),
            (Kind::Url, Value::Secret(Reference::Env(_))) => Ok(()),
            (Kind::Name, Value::Text(text)) => format_ok(secret::valid_name(text)),
            // 也收模型分级的一档（`@flagship`，MP-1：`/model` 里在那一档上回车记成默认的）。
            (Kind::Reference, Value::Text(text)) => format_ok(
                provider_of(text).is_some()
                    || lm2_core::setup::TIERS
                        .iter()
                        .any(|tier| text.strip_prefix('@') == Some(*tier)),
            ),
            (Kind::List(inner), Value::List(values)) if !matches!(inner, Kind::List(_)) => {
                values.iter().try_for_each(|value| inner.check(value))
            }
            (Kind::Float { min, max }, Value::Float(number)) => {
                let number = number.get();
                match number.is_finite() && (*min as f64..=*max as f64).contains(&number) {
                    true => Ok(()),
                    false => Err(Code::OutOfRange),
                }
            }
            (Kind::Text { max }, Value::Text(text)) => format_ok(
                !text.is_empty()
                    && text.chars().count() <= *max
                    && !text.chars().any(char::is_control),
            ),
            (Kind::Lines { max }, Value::Text(text)) => format_ok(
                !text.is_empty()
                    && text.chars().count() <= *max
                    && !text
                        .chars()
                        .any(|c| c.is_control() && c != '\n' && c != '\t'),
            ),
            (Kind::Header, Value::Text(text)) => {
                format_ok(lm2_core::models::headers::line(text).is_ok())
            }
            (Kind::Duration { min, max }, Value::Text(text)) => match duration(text) {
                Some(length) if (*min..=*max).contains(&length.as_secs()) => Ok(()),
                Some(_) => Err(Code::OutOfRange),
                None => Err(Code::BadFormat),
            },
            _ => Err(Code::WrongType),
        }
    }

    /// 环境变量里写的（旧 `Kind::from_env`）：只认选项、开关。
    #[optimize(size)]
    pub fn env_value(&self, text: &str) -> Option<Value> {
        let text = text.trim();
        match self {
            Kind::Option(options) => options
                .iter()
                .find(|option| option.eq_ignore_ascii_case(text))
                .map(|option| Value::Text(Cow::Borrowed(option))),
            Kind::Bool => match text.to_ascii_lowercase().as_str() {
                "true" => Some(Value::Bool(true)),
                "false" => Some(Value::Bool(false)),
                _ => None,
            },
            _ => None,
        }
    }
}

#[optimize(size)]
fn format_ok(good: bool) -> Result<(), Code> {
    match good {
        true => Ok(()),
        false => Err(Code::BadFormat),
    }
}

/// 网址：`http://`、`https://` 开头，有主机，没有空白和控制字符（旧 `kind.rs` 的 `url`）。
#[optimize(size)]
fn url(text: &str) -> bool {
    let lower = text.to_ascii_lowercase();
    let Some(rest) = lower
        .strip_prefix("https://")
        .or_else(|| lower.strip_prefix("http://"))
    else {
        return false;
    };
    let host = rest.split(['/', '?', '#']).next().unwrap_or_default();
    !host.is_empty() && !text.chars().any(|c| c.is_whitespace() || c.is_control())
}

/// 时长（旧 `kind.rs` 的 `duration`）：`s`、`m`、`h` 结尾或者光是秒数，不能是零。
#[optimize(size)]
fn duration(text: &str) -> Option<std::time::Duration> {
    let (number, scale) = match text.as_bytes().last()? {
        b's' => (&text[..text.len() - 1], 1),
        b'm' => (&text[..text.len() - 1], 60),
        b'h' => (&text[..text.len() - 1], 3600),
        _ => (text, 1),
    };
    if number.is_empty() || !number.bytes().all(|byte| byte.is_ascii_digit()) {
        return None;
    }
    let seconds = number.parse::<u64>().ok()?.checked_mul(scale)?;
    (seconds > 0).then(|| std::time::Duration::from_secs(seconds))
}

/// 引用 `供应商/模型` 里的供应商（旧 `kind.rs` 的 `provider_of`）。
#[optimize(size)]
pub fn provider_of(text: &str) -> Option<&str> {
    match text.split_once('/') {
        Some((provider, model))
            if key::valid_provider(provider) && key::valid(key::MODEL, model) =>
        {
            Some(provider)
        }
        _ => None,
    }
}
