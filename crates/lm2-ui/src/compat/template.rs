//! 照 `{名字}` 换字段的模板（旧 `lm-kernel/src/kernel/template.rs` 的 `Template`）：界面只拿它把给人看的说法换成字
//! （`human.rs`），所以只留读（[`Template::parse`]）和带清理的换（[`Template::fill`]）；给模型看的 `render`、`escape`
//! 不搬。认的写法、报错的字同旧的。

use std::collections::BTreeMap;
use std::fmt;

/// 一个读好的模板：照先后排的原文和字段。
///
/// 模板用 `{名字}` 标出要换进去的字段；要写 `{`、`}` 本身，就写两遍：`{{`、`}}`。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Template {
    parts: Vec<Part>,
}

/// 模板的一段。
#[derive(Debug, Clone, PartialEq, Eq)]
enum Part {
    /// 原样照抄的字。
    Text(String),
    /// 要换进来的字段的名字。
    Field(String),
}

impl Template {
    /// 读一个模板。
    ///
    /// # Errors
    ///
    /// `{` 没配上 `}`、单独一个 `}`、字段的名字不合写法（小写字母开头，只用小写字母、数字、`_`），都返回
    /// [`TemplateError`]，写明哪里坏了。
    #[optimize(size)]
    pub fn parse(source: &str) -> Result<Template, TemplateError> {
        let mut parts = Vec::new();
        let mut text = String::new();
        let mut rest = source;
        while let Some(at) = rest.find(['{', '}']) {
            text.push_str(&rest[..at]);
            let brace = &rest[at..at + 1];
            let after = &rest[at + 1..];
            if let Some(next) = after.strip_prefix(brace) {
                // `{{`、`}}`：那个字本身。
                text.push_str(brace);
                rest = next;
            } else if brace == "}" {
                return Err(TemplateError::new(
                    "a lone }: write } itself as }}".to_string(),
                ));
            } else {
                let Some(end) = after.find('}') else {
                    return Err(TemplateError::new(format!(
                        "{{{after} has no closing }}: write a field as {{name}}, and {{ itself as {{{{"
                    )));
                };
                let name = &after[..end];
                if !is_field_name(name) {
                    return Err(TemplateError::new(format!(
                        "{{{name}}} is not a field: a name starts with a lowercase letter and has only lowercase letters, digits and _"
                    )));
                }
                if !text.is_empty() {
                    parts.push(Part::Text(std::mem::take(&mut text)));
                }
                parts.push(Part::Field(name.to_string()));
                rest = &after[end + 1..];
            }
        }
        text.push_str(rest);
        if !text.is_empty() {
            parts.push(Part::Text(text));
        }
        Ok(Template { parts })
    }

    /// 照字段换出原文，每个字段先过一遍 `clean`。
    ///
    /// # Errors
    ///
    /// 模板要的字段在 `fields` 里没有，返回 [`TemplateError`]，写明是哪一个。
    #[optimize(size)]
    pub fn fill(
        &self,
        fields: &BTreeMap<&str, &str>,
        clean: impl Fn(&str) -> String,
    ) -> Result<String, TemplateError> {
        let mut out = String::new();
        for part in &self.parts {
            match part {
                Part::Text(text) => out.push_str(text),
                Part::Field(name) => {
                    let value = fields
                        .get(name.as_str())
                        .ok_or_else(|| TemplateError::new(format!("missing field {name}")))?;
                    out.push_str(&clean(value));
                }
            }
        }
        Ok(out)
    }

    /// 模板要的每个字段的名字，照出现的先后，重复的只算一次（测试核对说法用）。
    #[cfg(test)]
    #[optimize(size)]
    pub fn fields(&self) -> Vec<&str> {
        let mut names: Vec<&str> = Vec::new();
        for part in &self.parts {
            if let Part::Field(name) = part
                && !names.contains(&name.as_str())
            {
                names.push(name);
            }
        }
        names
    }
}

/// 字段的名字：小写字母开头，只用小写字母、数字、`_`。
#[optimize(size)]
fn is_field_name(name: &str) -> bool {
    let mut chars = name.chars();
    chars.next().is_some_and(|c| c.is_ascii_lowercase())
        && chars.all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '_')
}

/// 模板用不了：写法坏了，或者少了要换的字段。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TemplateError {
    /// 哪里坏了。
    pub why: String,
}

impl TemplateError {
    #[optimize(size)]
    fn new(why: String) -> TemplateError {
        TemplateError { why }
    }
}

impl fmt::Display for TemplateError {
    #[optimize(size)]
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "bad template: {}", self.why)
    }
}

impl std::error::Error for TemplateError {}
