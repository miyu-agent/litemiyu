//! 后台命令最多跑多久（配置里的 `jobs.max_running`）。从 `jobs.rs` 挪出来：那一份超了 500 行。

use std::time::Duration;

use super::{Jobs, LONGEST, LONGEST_RANGE, render};

impl Jobs {
    /// 后台命令最多跑多久：配置里的 `jobs.max_running`（`30m`、`2h`、秒数），写得不对、超出范围的照出厂的。
    pub fn longest(&self) -> Duration {
        let Some(file) = &self.config else {
            return LONGEST;
        };
        let text = std::fs::read_to_string(file).unwrap_or_default();
        let doc = crate::toml::parse(text.trim_start_matches('\u{feff}')).ok();
        let written = doc.as_ref().and_then(|d| d.get(&["jobs", "max_running"]));
        let seconds = match written {
            Some(crate::toml::Value::Str(s)) => render::seconds(s),
            Some(crate::toml::Value::Int(n)) => u64::try_from(*n).ok(),
            _ => None,
        };
        match seconds {
            Some(s) if (LONGEST_RANGE.0..=LONGEST_RANGE.1).contains(&s) => Duration::from_secs(s),
            _ => LONGEST,
        }
    }
}
