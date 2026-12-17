//! 拼请求的开头、结尾要的几件小事（从 `conn.rs` 挪出来）：OpenAI Chat 的思考强度、请求头。

use crate::models;

/// OpenAI Chat 的思考强度（同旧程序 `openai_chat/effort.rs`）：档位写 `"reasoning_effort":"<档位>"`；`on`、`off` 有档案的开关的
/// 写开关（`"thinking":{"type":"enabled"}`，[`models::Toggle`]），没有的 `off` 写 `"none"`、`on` 什么都不加。
pub(crate) fn chat_effort(
    out: &mut Vec<u8>,
    effort: Option<&str>,
    toggle: Option<&models::Toggle>,
) {
    let (field, value) = match (effort, toggle) {
        (None, _) => return,
        (Some("off"), Some(t)) => (t.field.as_str(), t.off.clone()),
        (Some("on"), Some(t)) => (t.field.as_str(), t.on.clone()),
        (Some("on"), None) => return,
        (Some("off"), None) => ("reasoning_effort", "\"none\"".to_owned()),
        (Some(level), _) => {
            let mut quoted = Vec::new();
            // 写进 Vec 不会出错。
            let _ = lm2_json::Writer::new(&mut quoted).string(level);
            (
                "reasoning_effort",
                String::from_utf8_lossy(&quoted).into_owned(),
            )
        }
    };
    out.push(b',');
    // 写进 Vec 不会出错。
    let _ = lm2_json::Writer::new(out).string(field);
    out.push(b':');
    out.extend_from_slice(value.as_bytes());
}

/// 请求头（[`super::Conn::headers`]）：内容的种类、要流，再是这种接口带 key 的那几个，最后是另配的（档案的、配置里手写的，照种子
/// `seed`、这一次请求 `sent` 换好模板，同名的盖掉前面的，同旧程序 `http/send.rs`「另配的头换掉同名的，不是再加一个」；这一次
/// 有一格没有值的那一条不发，[`models::headers::apply`]）。`User-Agent` 是 `litemiyu/<版本>`，另配的写了的盖掉它。
pub(super) fn headers(
    auth: Vec<(&'static str, String)>,
    extra: &[(String, models::headers::Template)],
    seed: &str,
    sent: Option<&models::headers::Sent<'_>>,
) -> Vec<(String, String)> {
    let mut headers: Vec<(String, String)> = vec![
        ("Content-Type".to_owned(), "application/json".to_owned()),
        ("Accept".to_owned(), "text/event-stream".to_owned()),
        (
            "User-Agent".to_owned(),
            crate::drivers::USER_AGENT.to_owned(),
        ),
    ];
    headers.extend(auth.into_iter().map(|(k, v)| (k.to_owned(), v)));
    models::headers::apply(&mut headers, extra, seed, sent);
    headers
}

impl super::Conn {
    /// 这一次模型请求的实际值（施工 PH-3，同 Miyu `exchange.rs` 照真发的那一份调用填）：模型名是请求体里 `model` 写的那个；窗口
    /// 是这时照的（[`super::Conn::window_now`]：配置里写的、用出来的、模型目录的）；最大输出是请求里写了的输出上限
    /// （[`super::Conn::output_limit`]），没写的照模型资料。
    pub(in crate::turn) fn sent(&self) -> models::headers::Sent<'_> {
        models::headers::Sent {
            model: &self.model,
            context_window: self.window_now(),
            max_output: self.output_limit().or(self.max_output),
        }
    }

    /// 这一次主请求（形状是 `shape`，`body.rs` 的 `Body::shape`）的前缀和上一次比变了（同旧程序 `first_difference`：系统提示、工具
    /// 说明变了，或者以前的哪一条变了、少了；只是往后接着加的不算）。头一次不算。
    pub(in crate::turn) fn changed(&self, shape: Vec<u64>) -> bool {
        use std::hash::{Hash, Hasher};
        let ends = self.ends();
        let mut h = std::hash::DefaultHasher::new();
        (&ends.system, &*ends.tools).hash(&mut h);
        let face = h.finish();
        let before = self.shape.replace(Some((face, shape)));
        let now = self.shape.borrow();
        match (before, now.as_ref()) {
            (Some((was, old)), Some((_, new))) => {
                was != face || old.len() > new.len() || old.iter().zip(new).any(|(a, b)| a != b)
            }
            _ => false,
        }
    }
}

/// OpenAI Chat 的输出上限写在哪一格（CT-9l）：OpenAI 官方（`api.openai.com`）的新模型只认 `max_completion_tokens`（会思考的
/// 模型收到 `max_tokens` 报错），别家兼容接口（DeepSeek、OpenRouter、本机的服务这些）认的是 `max_tokens`。
pub(crate) fn limit_field(base: &lm2_net::Url) -> &'static str {
    match base.host.as_str() {
        "api.openai.com" => "max_completion_tokens",
        _ => "max_tokens",
    }
}

#[cfg(test)]
mod tests {
    use super::headers;

    #[test]
    fn profile_headers_are_filled_and_replace_the_same_name() {
        let profile = vec![
            ("User-Agent".to_owned(), "opencode/2.0.21".to_owned()),
            ("accept".to_owned(), "x".to_owned()),
            (
                "x-opencode-session".to_owned(),
                "ses_{session_digest}".to_owned(),
            ),
        ];
        let profile = crate::models::headers::with_written(&profile, &[]);
        let got = headers(
            vec![("Authorization", "Bearer k".to_owned())],
            &profile,
            "provider.test",
            None,
        );
        let names: Vec<&str> = got.iter().map(|(k, _)| k.as_str()).collect();
        assert_eq!(
            names,
            [
                "Content-Type",
                "Authorization",
                "User-Agent",
                "accept",
                "x-opencode-session"
            ],
            "自带的 User-Agent、Accept 被档案里同名的（不分大小写）盖掉"
        );
        assert_eq!(got[4].1, "ses_4892557fffff3dae4165d21094");
        assert_eq!(got[2].1, "opencode/2.0.21");
        let plain = headers(Vec::new(), &[], "s", None);
        assert_eq!(
            plain[2],
            (
                "User-Agent".to_owned(),
                crate::drivers::USER_AGENT.to_owned()
            )
        );
    }

    /// 施工 PH-1、PH-3：手写的头接在档案的后面、同名的盖掉它；用到这一次请求的几格的照 `sent` 填，有一格没有值的那一条不发；
    /// 档案的会话头一个字节不变。
    #[test]
    fn written_headers_are_filled_from_the_request() {
        use crate::models::headers::{Sent, resolve, with_written};
        let profile = vec![(
            "x-opencode-session".to_owned(),
            "ses_{session_digest}".to_owned(),
        )];
        let mine = |t: &str| resolve(t, &|_| Some("tok-1".to_owned())).expect("取得到");
        let extra = with_written(
            &profile,
            &[
                ("X-Model".to_owned(), mine("{model}")),
                ("X-Window".to_owned(), mine("{context_window}")),
                ("X-Out".to_owned(), mine("{max_output}")),
                ("X-Token".to_owned(), mine("Bearer {secret:relay}")),
            ],
        );
        let sent = Sent {
            model: "m1",
            context_window: None,
            max_output: Some(4096),
        };
        let got = headers(Vec::new(), &extra, "provider.test", Some(&sent));
        let tail: Vec<(&str, &str)> = got[3..]
            .iter()
            .map(|(k, v)| (k.as_str(), v.as_str()))
            .collect();
        assert_eq!(
            tail,
            [
                ("x-opencode-session", "ses_4892557fffff3dae4165d21094"),
                ("X-Model", "m1"),
                ("X-Out", "4096"),
                ("X-Token", "Bearer tok-1"),
            ],
            "窗口不知道：X-Window 整条不发"
        );
    }
}
