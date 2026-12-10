//! 数据目录（`LITEMIYU_HOME=<根>`）里各处的路径，照新格式直接拼。
//!
//! 测试原来调旧引擎的 `lm_engine::store::paths::Paths::under(<根>)`；新程序给了 `LITEMIYU_HOME` 的布局和旧的一样
//! （`crates/lm2/src/setup.rs`：下面分 `config/`、`data/`、`cache/`、`state/`），所以这里照同样的名字拼，测试只换路径前缀。
//! 状态目录（`state/`）新程序还没有用到，照旧程序的位置拼。

use std::path::{Path, PathBuf};

/// 数据根下面的四处。
pub struct Paths {
    /// `<根>/config`。
    pub config: PathBuf,
    /// `<根>/data`。
    pub data: PathBuf,
    /// `<根>/cache`。
    pub cache: PathBuf,
    /// `<根>/state`。
    pub state: PathBuf,
}

impl Paths {
    /// 数据根 `root` 下面的。
    pub fn under(root: &Path) -> Paths {
        Paths {
            config: root.join("config"),
            data: root.join("data"),
            cache: root.join("cache"),
            state: root.join("state"),
        }
    }

    /// 配置文件：`<根>/config/config.toml`。
    pub fn config_file(&self) -> PathBuf {
        self.config.join("config.toml")
    }

    /// 密钥文件：`<根>/config/secrets.toml`（同旧的 `Paths::secrets_file`）。
    pub fn secrets_file(&self) -> PathBuf {
        self.config.join("secrets.toml")
    }

    /// 放会话的：`<根>/data/sessions`，每个会话一个目录（`log.jsonl`、`meta.json`、`lock`）。
    pub fn sessions(&self) -> PathBuf {
        self.data.join("sessions")
    }

    /// 模型目录的缓存：`<根>/cache/models`（`models-dev.json`、`providers/<供应商>.json`）。
    pub fn model_cache(&self) -> PathBuf {
        self.cache.join("models")
    }

    /// 技能：`<根>/config/skills`。
    pub fn skills(&self) -> PathBuf {
        self.config.join("skills")
    }
}
