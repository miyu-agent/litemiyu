//! 网址的服务要的请求头（照旧程序 `mcp/http/headers.rs`、`mcp/http/params.rs`，规范 2026-07-28「Standard Request Headers」
//! 「Value Encoding」「Custom Headers from Tool Parameters」）：
//!
//! - 每个请求带 `Mcp-Method`；`tools/call`、`prompts/get` 另带 `Mcp-Name: <params.name>`，`resources/read` 带 `<params.uri>`。
//! - 工具参数镜像成请求头：服务在工具的 `inputSchema` 里给某个参数标 `x-mcp-header: "<名>"`，调这件工具时把那个参数的值放进
//!   `Mcp-Param-<名>`。列工具时照规范查每件工具的标记，有一处不合的整件工具不收（规范要求从列表里剔掉）。
//! - 值全是可见 ASCII、空格、制表符，首尾没有空白，又不像 `=?base64?…?=` 记号的照原样；别的照 UTF-8 编成 base64，包上
//!   `=?base64?`、`?=`。

use base64::Engine as _;

use super::json::J;

/// 标记的键名。
const MARK: &str = "x-mcp-header";

/// 格式里写实例数据的几格：里面的键不是格式，不查标记。
const DATA: [&str; 4] = ["const", "default", "enum", "examples"];

/// 一个镜像成请求头的参数：头名里 `Mcp-Param-` 后面那段，和参数在 `arguments` 里的路径。
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Param {
    pub name: String,
    pub path: Vec<String>,
}

/// 照规范镜像进请求头的：`Mcp-Method`，有名字的带 `Mcp-Name`。回服务的回应（没有方法）什么都不带。
#[optimize(size)]
pub(crate) fn standard(method: &str, params: &J) -> Vec<(String, String)> {
    if method.is_empty() {
        return Vec::new();
    }
    let mut headers = vec![("Mcp-Method".to_owned(), header_value(method))];
    let named = match method {
        "tools/call" | "prompts/get" => params.text("name"),
        "resources/read" => params.text("uri"),
        _ => None,
    };
    if let Some(name) = named {
        headers.push(("Mcp-Name".to_owned(), header_value(name)));
    }
    headers
}

/// 一个值写进请求头（规范「Value Encoding」）。
#[optimize(size)]
pub(crate) fn header_value(text: &str) -> String {
    let safe = text.chars().all(|c| c == '\t' || (' '..='~').contains(&c));
    let padded = text.starts_with([' ', '\t']) || text.ends_with([' ', '\t']);
    let looks_encoded = text.starts_with("=?base64?") && text.ends_with("?=");
    if safe && !padded && !looks_encoded {
        return text.to_owned();
    }
    format!(
        "=?base64?{}?=",
        base64::engine::general_purpose::STANDARD.encode(text.as_bytes())
    )
}

/// 查参数格式 `schema` 里的标记：合规矩的交回镜像哪几个参数（没标的是空的），不合的交回为什么（英文）。
#[optimize(size)]
pub(crate) fn of(schema: &J) -> Result<Vec<Param>, String> {
    let mut found = Vec::new();
    walk(schema, Some(&mut Vec::new()), &mut found)?;
    let mut seen: Vec<String> = Vec::new();
    for param in &found {
        let lower = param.name.to_ascii_lowercase();
        if seen.contains(&lower) {
            return Err(format!("{MARK} {:?} is used twice", param.name));
        }
        seen.push(lower);
    }
    Ok(found)
}

/// 走一遍格式的一个节点：`path` 是从根上只经 `properties` 到这里的路径，经过别的关键字的是 `None`。
#[optimize(size)]
fn walk(node: &J, path: Option<&mut Vec<String>>, found: &mut Vec<Param>) -> Result<(), String> {
    match node {
        J::Obj(map) => {
            let mut path = path;
            if let Some(mark) = node.get(MARK) {
                found.push(marked(node, mark, path.as_deref())?);
            }
            for (key, child) in map {
                if key == MARK || DATA.contains(&key.as_str()) {
                    continue;
                }
                match (key.as_str(), child) {
                    ("properties", J::Obj(properties)) => {
                        for (name, sub) in properties {
                            match path.as_deref_mut() {
                                Some(path) => {
                                    path.push(name.clone());
                                    let walked = walk(sub, Some(path), found);
                                    path.pop();
                                    walked?;
                                }
                                None => walk(sub, None, found)?,
                            }
                        }
                    }
                    _ => walk(child, None, found)?,
                }
            }
            Ok(())
        }
        J::Arr(items) => items.iter().try_for_each(|item| walk(item, None, found)),
        _ => Ok(()),
    }
}

/// 节点 `node` 上的标记 `mark`：照规范查名字、种类、位置。
#[optimize(size)]
fn marked(node: &J, mark: &J, path: Option<&Vec<String>>) -> Result<Param, String> {
    let name = mark
        .as_str()
        .ok_or_else(|| format!("{MARK} is not a string"))?;
    if name.is_empty() || !name.bytes().all(tchar) {
        return Err(format!("{MARK} {name:?} is not a header name"));
    }
    let path = path.filter(|path| !path.is_empty()).ok_or_else(|| {
        format!("{MARK} {name:?} is not on a property reached through properties alone")
    })?;
    let primitive = node
        .text("type")
        .is_some_and(|kind| matches!(kind, "string" | "integer" | "boolean"));
    if !primitive {
        return Err(format!(
            "{MARK} {name:?} is not on a string, integer or boolean"
        ));
    }
    Ok(Param {
        name: name.to_owned(),
        path: path.clone(),
    })
}

/// HTTP 头名许的字（RFC 9110 的 `tchar`）。
#[optimize(size)]
fn tchar(byte: u8) -> bool {
    byte.is_ascii_alphanumeric() || b"!#$%&'*+-.^_`|~".contains(&byte)
}

/// 照 `params` 从调用参数 `arguments` 里取值，交回要带的请求头。没有值的、是 `null` 的不带。
#[optimize(size)]
pub(crate) fn headers(params: &[Param], arguments: &J) -> Vec<(String, String)> {
    params
        .iter()
        .filter_map(|param| {
            let value = param
                .path
                .iter()
                .try_fold(arguments, |at, key| at.get(key))?;
            let text = match value {
                J::Str(text) => text.clone(),
                J::Bool(yes) => yes.to_string(),
                J::Num(number) => integer(number)?,
                _ => return None,
            };
            Some((format!("Mcp-Param-{}", param.name), header_value(&text)))
        })
        .collect()
}

/// 整数写成十进制：模型交来 `42.0` 这样的也算整数；有小数的不算。
#[optimize(size)]
fn integer(number: &str) -> Option<String> {
    if let Ok(whole) = number.parse::<i64>() {
        return Some(whole.to_string());
    }
    if let Ok(whole) = number.parse::<u64>() {
        return Some(whole.to_string());
    }
    let float: f64 = number.parse().ok()?;
    const SAFE: f64 = 9_007_199_254_740_991.0;
    (float.fract() == 0.0 && float.abs() <= SAFE).then(|| format!("{float:.0}"))
}

/// 列工具的一个结果 `result`：照规范查每件工具的标记，不合的剔掉（交回剔掉的说法，记进日志），合的记进 `known`。
#[optimize(size)]
pub(crate) fn screen(
    result: &mut J,
    known: &mut std::collections::HashMap<String, Vec<Param>>,
) -> Vec<String> {
    let mut dropped = Vec::new();
    let Some(J::Arr(tools)) = result.get("tools").cloned() else {
        return dropped;
    };
    let kept: Vec<J> = tools
        .into_iter()
        .filter(|tool| {
            let name = tool.text("name").unwrap_or_default().to_owned();
            let schema = tool.get("inputSchema").cloned().unwrap_or(J::Null);
            match of(&schema) {
                Ok(marked) => {
                    if marked.is_empty() {
                        known.remove(&name);
                    } else {
                        known.insert(name, marked);
                    }
                    true
                }
                Err(why) => {
                    dropped.push(format!("WARN tool {name} left out: {why}"));
                    false
                }
            }
        })
        .collect();
    if !dropped.is_empty() {
        result.set("tools", J::Arr(kept));
    }
    dropped
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn header_values_follow_the_spec_encoding() {
        assert_eq!(header_value("tools/call"), "tools/call");
        assert_eq!(header_value("名字"), "=?base64?5ZCN5a2X?=");
        assert_eq!(header_value(" x"), "=?base64?IHg=?=");
        assert_eq!(header_value("=?base64?x?="), "=?base64?PT9iYXNlNjQ/eD89?=");
    }

    #[test]
    fn standard_headers_name_the_method_and_what_it_acts_on() {
        let call = J::obj().with("name", J::str_of("echo"));
        assert_eq!(
            standard("tools/call", &call),
            [
                ("Mcp-Method".to_owned(), "tools/call".to_owned()),
                ("Mcp-Name".to_owned(), "echo".to_owned())
            ]
        );
        assert_eq!(standard("tools/list", &J::obj()).len(), 1);
    }

    #[test]
    fn marked_parameters_go_into_headers_and_broken_marks_drop_the_tool() {
        let good = J::parse(br#"{"type":"object","properties":{"region":{"type":"string","x-mcp-header":"Region"},"n":{"type":"integer","x-mcp-header":"N"},"deep":{"type":"object","properties":{"on":{"type":"boolean","x-mcp-header":"On"}}}}}"#).unwrap();
        let params = of(&good).unwrap();
        assert_eq!(params.len(), 3);
        let args = J::parse(br#"{"region":"eu","n":42.0,"deep":{"on":true}}"#).unwrap();
        let got = headers(&params, &args);
        assert_eq!(
            got,
            [
                ("Mcp-Param-Region".to_owned(), "eu".to_owned()),
                ("Mcp-Param-N".to_owned(), "42".to_owned()),
                ("Mcp-Param-On".to_owned(), "true".to_owned()),
            ]
        );
        for broken in [
            r#"{"properties":{"a":{"type":"object","x-mcp-header":"A"}}}"#,
            r#"{"properties":{"a":{"type":"string","x-mcp-header":"A"},"b":{"type":"string","x-mcp-header":"a"}}}"#,
            r#"{"properties":{"a":{"type":"array","items":{"type":"string","x-mcp-header":"A"}}}}"#,
            r#"{"properties":{"a":{"type":"string","x-mcp-header":"bad name"}}}"#,
        ] {
            assert!(
                of(&J::parse(broken.as_bytes()).unwrap()).is_err(),
                "{broken}"
            );
        }
        let ok = J::parse(
            br#"{"properties":{"x-mcp-header":{"type":"string"}},"default":{"x-mcp-header":1}}"#,
        )
        .unwrap();
        assert_eq!(of(&ok), Ok(Vec::new()), "参数名、默认值里的键不当标记");
        let mut listed = J::parse(br#"{"tools":[{"name":"a","inputSchema":{"properties":{"q":{"type":"object","x-mcp-header":"Q"}}}},{"name":"b","inputSchema":{}}]}"#).unwrap();
        let mut known = std::collections::HashMap::new();
        let dropped = screen(&mut listed, &mut known);
        assert_eq!(dropped.len(), 1);
        assert_eq!(listed.get("tools").unwrap().as_array().unwrap().len(), 1);
    }
}
