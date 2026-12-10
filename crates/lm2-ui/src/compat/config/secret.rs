//! 密钥（旧 `lm-kernel/src/config/secret.rs`）：名字的写法、配置里引用密钥的写法（`{ secret = "<名字>" }`、
//! `{ env = "<变量>" }`）、人贴进来的密钥 [`Secret`]。读写密钥文件在 `lm2_core::secrets`。

use std::fmt;

/// 收的密钥最长几个字节。
pub const VALUE_BYTES: usize = 16 * 1024;

/// 名字合不合写法：小写字母开头，只有小写字母、数字、`-`、`_`，最长 64 个字符（`lm2_core::secrets`）。
pub use lm2_core::secrets::valid_name;

/// 环境变量名合不合常规的写法：只有 ASCII 字母、数字、`_`，不以数字开头，最长 255 个字节（2026-11-28 帮手八十三，清单丙 3）。
/// 配置界面里认证选「环境变量」时照它查：贴进来的 key（`sk-…`）不合，不存，免得明文写进 `config.toml`。读配置不照它查
/// （[`Reference::of`]）：已经写着的照旧认。
#[optimize(size)]
pub fn valid_env(name: &str) -> bool {
    let bytes = name.as_bytes();
    !bytes.is_empty()
        && bytes.len() <= 255
        && !bytes[0].is_ascii_digit()
        && bytes
            .iter()
            .all(|b| b.is_ascii_alphanumeric() || *b == b'_')
}

/// 配置里引用一个密钥的写法。
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub enum Reference {
    /// `{ secret = "<名字>" }`：照名字到密钥文件里取。
    Secret(String),
    /// `{ env = "<变量>" }`：照环境取。
    Env(String),
}

impl Reference {
    /// 写成 TOML 的行内表：`{ secret = "deepseek" }`。
    #[optimize(size)]
    pub fn toml(&self) -> String {
        let (key, name) = self.parts();
        format!("{{ {key} = {} }}", super::quoted(name))
    }

    /// 哪一种（`secret`、`env`）、名字。
    #[optimize(size)]
    pub fn parts(&self) -> (&'static str, &str) {
        match self {
            Reference::Secret(name) => ("secret", name),
            Reference::Env(name) => ("env", name),
        }
    }

    /// 照一种、一个名字造（旧 `Reference::of`）：`secret` 的名字要合写法；`env` 的名字不能是空的、不能有 `=` 和 NUL。
    #[optimize(size)]
    pub fn of(kind: &str, name: &str) -> Option<Reference> {
        match kind {
            "secret" if valid_name(name) => Some(Reference::Secret(name.to_string())),
            "env" if !name.is_empty() && !name.contains(['=', '\0']) => {
                Some(Reference::Env(name.to_string()))
            }
            _ => None,
        }
    }
}

/// 一个密钥的值：`Debug` 只印 `Secret(…)`，没有 `Display`。只在存进密钥文件、连供应商时取值（[`Secret::expose`]）。
#[derive(Clone, PartialEq, Eq)]
pub struct Secret(String);

impl fmt::Debug for Secret {
    #[optimize(size)]
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("Secret(…)")
    }
}

/// 不收的密钥。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Refused {
    /// 去掉前后空白是空的。
    Empty,
    /// 有控制字符。
    Control,
    /// 超过 16 KiB。
    TooBig,
}

impl Secret {
    /// 人贴进来的：去掉前后空白，不能是空的、不能有控制字符、不超过 16 KiB。
    ///
    /// # Errors
    ///
    /// 不收的几种。
    #[optimize(size)]
    pub fn new(value: &str) -> Result<Secret, Refused> {
        let value = value.trim();
        if value.is_empty() {
            Err(Refused::Empty)
        } else if value.chars().any(char::is_control) {
            Err(Refused::Control)
        } else if value.len() > VALUE_BYTES {
            Err(Refused::TooBig)
        } else {
            Ok(Secret(value.to_string()))
        }
    }

    /// 密钥本身。只在真要用它的地方拿（存进密钥文件、连供应商）。
    #[optimize(size)]
    pub fn expose(&self) -> &str {
        &self.0
    }
}
