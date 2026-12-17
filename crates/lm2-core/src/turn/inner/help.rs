//! `tool agent --help` 的 `model` 参数照这时的配置现场写（CT-5d，项目主人 12-14）：只列填了模型的几档，每档后面写它的模型，
//! 原来有形容词的接在模型后面（CT-7a2：`flagship (gpt-5, most capable)`、`normal (deepseek-v4.1-flash)`、`lite (x, fastest,
//! cheapest)`）；一档都没填的不出现这个参数。命令的说明是调用时向会话要的（[`super::listed`]），不在请求
//! 开头，怎么变都不断缓存。编进程序的那一份（`assets/tools-0b.json`）只给原生的 `subagent` 读参数用，原文不动。

use super::Conn;

/// 编进程序的 `subagent` 说明里 `model` 那一项的原文（连前面的逗号；测试守着它在）。
pub(super) const MODEL: &str = r#","model":{"type":"string","enum":["flagship","normal","lite"],"description":"Model for the subagent: flagship (most capable), normal, lite (fastest, cheapest). Default: your model."}"#;

/// `subagent` 那一项（说明数组里的原文）照这时的配置换掉 `model`；没有那一段原文的原样交回。
pub(super) fn subagent(conn: &Conn, raw: &str) -> String {
    if !raw.contains(MODEL) {
        return raw.to_owned();
    }
    let tiers = crate::agents::tiers(conn.paths());
    raw.replacen(MODEL, &model(&tiers, &conn.model), 1)
}

/// 一档原来写着的形容词（[`MODEL`] 里的原文，CT-7a2，项目主人 12-14：模型名和形容词都留）；`normal` 原来没有，不加。
fn adjective(tier: &str) -> Option<&'static str> {
    match tier {
        "flagship" => Some("most capable"),
        "lite" => Some("fastest, cheapest"),
        _ => None,
    }
}

/// 换上的那一段：一档都没填的是空的（不出现这个参数）。
fn model(tiers: &[(&str, String)], mine: &str) -> String {
    if tiers.is_empty() {
        return String::new();
    }
    let names: Vec<String> = tiers.iter().map(|(t, _)| format!("\"{t}\"")).collect();
    let said: Vec<String> = tiers
        .iter()
        .map(|(t, m)| match adjective(t) {
            Some(a) => format!("{t} ({m}, {a})"),
            None => format!("{t} ({m})"),
        })
        .collect();
    let description = format!(
        "Model for the subagent: {}. Default: your model ({mine}).",
        said.join(", ")
    );
    let mut quoted = vec![b'"'];
    // 写进 Vec 不会出错。
    let _ = lm2_json::escape(&mut quoted, &description);
    quoted.push(b'"');
    let quoted = String::from_utf8(quoted).unwrap_or_default();
    format!(
        r#","model":{{"type":"string","enum":[{}],"description":{quoted}}}"#,
        names.join(",")
    )
}

#[cfg(test)]
mod tests;
