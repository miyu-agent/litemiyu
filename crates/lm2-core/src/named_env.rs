//! 配置里引用到的环境变量的名字（2026-11-28 帮手八十四，审计清单丙 2）：`key = { env = "DEEPSEEK" }`、MCP 服务
//! 的 `env` 里的 `{ env = "…" }`、模型目录的 `url = { env = "…" }`、供应商手写的头里的 `{env:…}`（施工 PH-1）。名字里不一定有 KEY、TOKEN 这类词，给模型跑的命令照名字认不
//! 出来，所以照配置记下：读配置（[`crate::setup::config`]）时记，给模型跑的命令（`tools/shell/env.rs`）去掉它们。只增不减：配置
//! 里后来不引用了的，这个进程里照旧去掉（多去掉一个不碍事）。`PATH` 不记（改了它标准库就不用 `posix_spawn`，`env.rs` 的文档）。
//!
//! MCP 服务照旧拿到它们：服务自己可能正要用那个变量（例如照它取 key），这几个由配置起，不是模型起的。

use std::sync::Mutex;

use crate::toml::{Doc, Value};

static NAMES: Mutex<Vec<String>> = Mutex::new(Vec::new());

/// 记下 `doc` 里引用到的（最后一段是 `env`、值是字的每一格的值），交回 `doc`。
pub(crate) fn noted(doc: Doc) -> Doc {
    let mut names = NAMES
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    let mut note = |name: &str| {
        if !name.is_empty() && name != "PATH" && !names.iter().any(|n| n == name) {
            names.push(name.to_owned());
        }
    };
    for (path, value) in &doc.entries {
        match (path.as_slice(), value) {
            ([.., last], Value::Str(name)) if last == "env" => note(name),
            ([top, _, headers], Value::Array(items))
                if top == "providers" && headers == "headers" =>
            {
                for item in items {
                    let Value::Str(template) = item else { continue };
                    for found in crate::models::headers::references(template) {
                        if let crate::models::headers::Ref::Env(name) = found {
                            note(&name);
                        }
                    }
                }
            }
            _ => {}
        }
    }
    drop(names);
    doc
}

/// 名字 `name` 是不是记下的那几个之一。
pub(crate) fn referenced(name: &str) -> bool {
    NAMES
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .iter()
        .any(|n| n == name)
}

#[cfg(test)]
mod tests {
    /// 施工 PH-1：供应商手写的头里引用的环境变量（`{env:…}`）也记下，给模型跑的命令里去掉；`{secret:…}` 不是环境变量。
    #[test]
    fn header_env_references_are_noted() {
        let doc = crate::toml::parse(
            "[providers.relay]\nheaders = [\"X-Trace: {env:LM2_NAMED_HEADER_TRACE}\", \"X-Token: {secret:lm2-named-header}\"]\n",
        )
        .expect("写法对");
        assert!(!super::referenced("LM2_NAMED_HEADER_TRACE"));
        let _ = super::noted(doc);
        assert!(super::referenced("LM2_NAMED_HEADER_TRACE"));
        assert!(!super::referenced("lm2-named-header"));
    }
}
