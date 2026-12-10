//! 拼请求的开头、结尾要的几件小事（从 `conn.rs` 挪出来）：OpenAI Chat 的思考强度、普通子代理的系统提示、请求头。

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

/// 普通子代理的系统提示：`venue` 接在说本机的那几行前面（同旧程序 `with_venue` 以后才接机器那一块）。
pub(super) fn with_venue(base: &str, venue: &str) -> String {
    let rule = include_str!("../../../../../resources/core/local-paths-rule.txt").trim_end();
    let at = base.rfind(rule).unwrap_or(base.len());
    let (head, tail) = base.split_at(at);
    let head = head.trim_end();
    match tail.is_empty() {
        true => format!("{head}\n\n{venue}"),
        false => format!("{head}\n\n{venue}\n\n{tail}"),
    }
}

/// 请求头（[`super::Conn::headers`]）：内容的种类、要流，再是这种接口带 key 的那几个，最后是档案另配的（照种子 `seed` 换好模板，
/// 同名的盖掉前面的，同旧程序 `http/send.rs`「另配的头换掉同名的，不是再加一个」）。`User-Agent` 是 `litemiyu/<版本>`，
/// 档案里写了的盖掉它。
pub(super) fn headers(
    auth: Vec<(&'static str, String)>,
    profile: &[(String, String)],
    seed: &str,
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
    for (name, template) in profile {
        headers.retain(|(k, _)| !k.eq_ignore_ascii_case(name));
        headers.push((name.clone(), models::headers::fill(template, seed)));
    }
    headers
}

impl super::Conn {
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
        let got = headers(
            vec![("Authorization", "Bearer k".to_owned())],
            &profile,
            "provider.test",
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
        let plain = headers(Vec::new(), &[], "s");
        assert_eq!(
            plain[2],
            (
                "User-Agent".to_owned(),
                crate::drivers::USER_AGENT.to_owned()
            )
        );
    }
}
