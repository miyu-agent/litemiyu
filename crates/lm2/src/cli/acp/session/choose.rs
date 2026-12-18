//! 会话的配置项（`configOptions`）：「模型」「思考程度」两项怎么报、怎么换（从 `session.rs` 挪出来）。思考程度一项照全屏
//! `/effort`（`lm2-ui` 的 `session/switch.rs` 的 `set_effort`）：换了记一条 `effort`、下一次请求起照它写，重开会话照最后一条还原。

use lm2_core::record;
use lm2_core::setup::Model;
use lm2_core::turn::Conn;
use lm2_ui::json::Value;

use super::super::options::{self, Choice, EFFORT_DEFAULT, Effort};
use super::super::rpc::{self, obj};
use super::Owner;

impl Owner {
    /// 会话的配置项：模型、思考程度（这个模型有档位的）。
    pub(super) fn config_options(&self) -> Value {
        self.options_with(&options::choices(&self.paths))
    }

    /// 同 [`Owner::config_options`]，能选的模型已经排好了。
    fn options_with(&self, choices: &[Choice]) -> Value {
        let words = self.words();
        let effort = Effort {
            levels: &self.conn.levels,
            chosen: self.conn.session_effort(),
            name: words.get("acp.effort"),
            default: words.get("acp.effort_default"),
        };
        let names = (words.get("acp.model"), words.get("acp.model_unset"));
        options::config_options(choices, &self.model, names, &effort)
    }

    /// 回参数不对（`message` 是给人看的那一句）。
    fn bad_option(&self, request: &Value, message: &str) {
        self.rpc()
            .error(request, rpc::INVALID_PARAMS, message, None);
    }

    /// 换模型：值得是列出来、能选的；和现在一样的当场回；不一样的照配置备好连它要的，日志记一条、`meta.json` 跟着改，回整份
    /// 配置项。备不好的照参数不对回。
    pub(super) fn set_model(&mut self, request: &Value, reference: &str) {
        let choices = options::choices(&self.paths);
        if !options::offers(&choices, reference) {
            return self.bad_option(request, self.words().get("acp.bad_option"));
        }
        if reference != self.model {
            let model = lm2_core::setup::config(&self.paths).and_then(|doc| {
                let doc = doc.ok_or("no config.toml")?;
                lm2_core::setup::resolve(&self.paths, &doc, reference)
            });
            let conn = model.and_then(|m: Model| Conn::new(&self.paths, &m).map(|c| (c, m)));
            match conn {
                // 换了模型，预设、工具面、思考强度照旧，MCP 服务照旧连着（编辑器带来的不丢）；之后派的子代理照新的模型。
                Ok((mut conn, m)) => {
                    conn.succeed(&mut self.conn);
                    self.conn = conn;
                    super::super::children::follow(
                        &mut self.session,
                        &self.ctx,
                        (&self.paths, &m, &self.cwd),
                    );
                    #[cfg(target_os = "android")]
                    self.chose(&m);
                }
                Err(message) => {
                    let said = crate::cli::why::remote(self.words(), &message);
                    return self.bad_option(request, &said);
                }
            }
            let _ = self.session.append(&record::model(reference));
            self.session.meta.model = reference.to_owned();
            let _ = self.session.save_meta();
            reference.clone_into(&mut self.model);
            #[cfg(target_os = "android")]
            self.repriced();
        }
        let options = self.options_with(&choices);
        self.rpc()
            .result(request, obj([("configOptions", options)]));
    }

    /// 换思考程度：值得是「默认」或者这个模型的一档；和现在一样的当场回；不一样的换上、日志记一条（同全屏 `/effort`），
    /// 回整份配置项。
    pub(super) fn set_effort(&mut self, request: &Value, value: &str) {
        let level = match value {
            // 一档都没有的模型不列这一项（[`options::effort_option`]）：「默认」也不认。
            _ if self.conn.levels.is_empty() => {
                return self.bad_option(request, self.words().get("acp.bad_option"));
            }
            EFFORT_DEFAULT => None,
            level if self.conn.levels.iter().any(|l| l == level) => Some(level.to_owned()),
            _ => return self.bad_option(request, self.words().get("acp.bad_option")),
        };
        let now = self
            .conn
            .session_effort()
            .filter(|e| self.conn.levels.iter().any(|l| l == e));
        if now != level.as_deref() {
            let _ = self.session.append(&record::effort(level.as_deref()));
            self.conn.set_effort(level);
        }
        let options = self.config_options();
        self.rpc()
            .result(request, obj([("configOptions", options)]));
    }
}

/// 开会话、载入会话的回答里的预设（2026-12-04 帮手七十二从 `session.rs` 挪过来，给循环腾行数）。
#[cfg(target_os = "android")]
impl Owner {
    /// 开会话、载入会话的回答带上用的是哪个预设（`_meta.litemiyu.preset`，[`lm2_ui::remote::preset`]，只在 Android 上）。接在
    /// 已有的 `_meta.litemiyu` 里（分段重放的 `history` 照留，2026-12-10 帮手一百三十八）。
    pub(super) fn preset_shown(&self, result: &mut Value) {
        let words = self.ctx.usage.as_deref();
        let shown =
            words.and_then(|w| lm2_ui::remote::preset::shown(w, &self.paths, self.conn.preset()));
        if let Some(shown) = shown {
            if !result["_meta"]["litemiyu"].is_object() {
                rpc::put(result, "_meta", obj([("litemiyu", obj([]))]));
            }
            rpc::put(&mut result["_meta"]["litemiyu"], "preset", shown);
        }
    }
}
