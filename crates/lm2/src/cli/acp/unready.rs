//! 开不成会话时回编辑器的那一句（从 `mod.rs` 挪出来：那一份到了 500 行）；找默认模型、认工作目录（2026-12-03 帮手十九同样挪过来）。

use std::path::{Path, PathBuf};

use lm2_core::setup::{self, Model, Paths, Unready};
use lm2_ui::json::Value;

use super::{Server, Unopened};

impl Server {
    /// 没有能用的模型：没配的说怎么配（同 `ask`）；配置读不了的在标准错误上说为什么、回编辑器的照没配（同旧程序 `model_or_why`）；
    /// 别的照原因。
    pub(super) fn unready(&self, why: &Unready) -> Unopened {
        let words = self.words();
        let fields = [
            ("message", words.get("no_model")),
            ("hint", words.get("no_model.hint")),
        ];
        Unopened::Other(match why {
            Unready::NoModel => words.say("acp.no_model", &fields),
            Unready::Config(r) => {
                words.error(
                    &words.say("config_unreadable", &[("reason", &self.why(r))]),
                    None,
                );
                words.say("acp.no_model", &fields)
            }
            Unready::Unknown(reason) => self.why(reason),
        })
    }

    /// 配置里的主对话模型（旧程序 `model_or_why`；从 `mod.rs` 挪来）。有配置、只是没有能用的默认模型的（没写，删一家时连带清掉了）
    /// 照样开会话、读会话（DP-1b：手机上没有默认模型时连旧会话都打不开、换不了模型），用的是用不上的那一个，发话时才报「没有
    /// 可用的模型」，换了模型照常说（[`setup::usable::default_or_unset`]）。
    pub(super) fn default_model(&self, paths: &Paths) -> Result<Model, Unopened> {
        setup::usable::default_or_unset(paths).map_err(|u| self.unready(&u))
    }

    /// 原话换成给人看的句子。
    pub(super) fn why(&self, raw: &str) -> String {
        crate::cli::why::remote(self.words(), raw)
    }

    /// `session/new`、`session/load` 写的工作目录：得是绝对路径、在。交回解开链接的写法。
    pub(super) fn workspace(&self, params: &Value) -> Result<PathBuf, String> {
        let written = params["cwd"].as_str().unwrap_or("");
        let path = Path::new(written);
        if !path.is_absolute() {
            return Err(self.words().get("acp.relative_cwd").to_owned());
        }
        path.canonicalize().map_err(|error| {
            let reason = self.why(&error.to_string());
            self.words().say("acp.bad_cwd", &[("reason", &reason)])
        })
    }
}
