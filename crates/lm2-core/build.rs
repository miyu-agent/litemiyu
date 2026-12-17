// 把 `assets/tools-0b.json`、`assets/old-tools.json` 里每件工具的 `parameters` 在编的时候压成 `tool_schemas.rs`：只留 `json::repair` 用到的 `type`、
// `properties`、`items`，按工具名排好（同名的照头一件，同原来 `schema_of` 的 `find`）。读法和 `tools/json.rs` 的 `Schema` 一致。
use std::fmt::Write as _;
use std::fs;
use std::path::Path;

enum JVal {
    Null,
    Bool,
    Num,
    Str(String),
    Arr(Vec<JVal>),
    Obj(Vec<(String, JVal)>),
}

struct JParser<'a> {
    s: &'a [u8],
    i: usize,
}

impl<'a> JParser<'a> {
    fn parse(text: &'a str) -> Result<JVal, String> {
        let mut p = Self {
            s: text.as_bytes(),
            i: 0,
        };
        let v = p.val()?;
        p.ws();
        if p.i != p.s.len() {
            return Err(format!("trailing bytes at {}", p.i));
        }
        Ok(v)
    }
    fn ws(&mut self) {
        while self.i < self.s.len() && matches!(self.s[self.i], b' ' | b'\t' | b'\n' | b'\r') {
            self.i += 1;
        }
    }
    fn val(&mut self) -> Result<JVal, String> {
        self.ws();
        let b = *self.s.get(self.i).ok_or("eof")?;
        match b {
            b'{' => {
                self.i += 1;
                let mut out = Vec::new();
                self.ws();
                if self.s.get(self.i) == Some(&b'}') {
                    self.i += 1;
                } else {
                    loop {
                        self.ws();
                        let k = self.str()?;
                        self.ws();
                        if self.s.get(self.i) != Some(&b':') {
                            return Err("expected ':'".into());
                        }
                        self.i += 1;
                        let v = self.val()?;
                        out.push((k, v));
                        self.ws();
                        match self.s.get(self.i) {
                            Some(&b',') => self.i += 1,
                            Some(&b'}') => {
                                self.i += 1;
                                break;
                            }
                            _ => return Err("expected ',' or '}'".into()),
                        }
                    }
                }
                Ok(JVal::Obj(out))
            }
            b'[' => {
                self.i += 1;
                let mut out = Vec::new();
                self.ws();
                if self.s.get(self.i) == Some(&b']') {
                    self.i += 1;
                } else {
                    loop {
                        out.push(self.val()?);
                        self.ws();
                        match self.s.get(self.i) {
                            Some(&b',') => self.i += 1,
                            Some(&b']') => {
                                self.i += 1;
                                break;
                            }
                            _ => return Err("expected ',' or ']'".into()),
                        }
                    }
                }
                Ok(JVal::Arr(out))
            }
            b'"' => Ok(JVal::Str(self.str()?)),
            b't' => self.lit(b"true", JVal::Bool),
            b'f' => self.lit(b"false", JVal::Bool),
            b'n' => self.lit(b"null", JVal::Null),
            _ => {
                let start = self.i;
                if self.s.get(self.i) == Some(&b'-') {
                    self.i += 1;
                }
                while self.i < self.s.len()
                    && matches!(
                        self.s[self.i],
                        b'0'..=b'9' | b'.' | b'e' | b'E' | b'+' | b'-'
                    )
                {
                    self.i += 1;
                }
                if self.i == start {
                    return Err("bad number".into());
                }
                Ok(JVal::Num)
            }
        }
    }
    fn lit(&mut self, w: &[u8], v: JVal) -> Result<JVal, String> {
        if self.s.get(self.i..self.i + w.len()) != Some(w) {
            return Err("bad literal".into());
        }
        self.i += w.len();
        Ok(v)
    }
    fn hex4(&mut self) -> Result<u32, String> {
        let h = std::str::from_utf8(self.s.get(self.i..self.i + 4).ok_or("eof hex")?)
            .map_err(|_| "bad utf8")?;
        self.i += 4;
        u32::from_str_radix(h, 16).map_err(|_| "bad hex".into())
    }
    fn str(&mut self) -> Result<String, String> {
        if self.s.get(self.i) != Some(&b'"') {
            return Err("expected quote".into());
        }
        self.i += 1;
        let mut out = Vec::new();
        loop {
            let b = *self.s.get(self.i).ok_or("unterminated str")?;
            self.i += 1;
            match b {
                b'"' => return String::from_utf8(out).map_err(|_| "utf8".into()),
                b'\\' => {
                    let e = *self.s.get(self.i).ok_or("eof esc")?;
                    self.i += 1;
                    let c = match e {
                        b'"' => '"',
                        b'\\' => '\\',
                        b'/' => '/',
                        b'b' => '\u{8}',
                        b'f' => '\u{c}',
                        b'n' => '\n',
                        b'r' => '\r',
                        b't' => '\t',
                        b'u' => {
                            let hi = self.hex4()?;
                            let code = if (0xD800..=0xDBFF).contains(&hi) {
                                if self.s.get(self.i..self.i + 2) != Some(b"\\u") {
                                    return Err("bad surrogate".into());
                                }
                                self.i += 2;
                                let lo = self.hex4()?;
                                0x1_0000
                                    + ((hi - 0xD800) << 10)
                                    + lo.checked_sub(0xDC00).ok_or("lo")?
                            } else {
                                hi
                            };
                            char::from_u32(code).ok_or("bad scalar")?
                        }
                        _ => return Err("bad escape".into()),
                    };
                    let mut buf = [0u8; 4];
                    out.extend_from_slice(c.encode_utf8(&mut buf).as_bytes());
                }
                b => out.push(b),
            }
        }
    }
}

fn j_obj(v: &JVal) -> Option<&[(String, JVal)]> {
    match v {
        JVal::Obj(m) => Some(m),
        _ => None,
    }
}
fn j_str(v: &JVal) -> Option<&str> {
    match v {
        JVal::Str(s) => Some(s),
        _ => None,
    }
}
fn j_get<'a>(m: &'a [(String, JVal)], k: &str) -> Option<&'a JVal> {
    m.iter().find(|(key, _)| key == k).map(|(_, v)| v)
}

fn emit_schema(v: &JVal, out: &mut String) {
    let Some(obj) = j_obj(v) else {
        out.push_str("json::Schema::Scalar(\"\")");
        return;
    };
    let kind = j_get(obj, "type").and_then(j_str).unwrap_or("");
    if kind == "object"
        && let Some(props) = j_get(obj, "properties").and_then(j_obj)
    {
        out.push_str("json::Schema::Object(&[");
        for (k, val) in props {
            let _ = write!(out, "({k:?}, &");
            emit_schema(val, out);
            out.push_str("),");
        }
        out.push_str("])");
    } else if kind == "array"
        && let Some(items) = j_get(obj, "items")
    {
        out.push_str("json::Schema::Array(&");
        emit_schema(items, out);
        out.push(')');
    } else {
        let _ = write!(out, "json::Schema::Scalar({kind:?})");
    }
}

fn main() {
    let manifest = std::env::var("CARGO_MANIFEST_DIR").expect("CARGO_MANIFEST_DIR");
    let out = std::env::var("OUT_DIR").expect("OUT_DIR");
    let mut entries: Vec<(String, String)> = Vec::new();
    // 交给模型的工具说明；`old-tools.json` 是 CT-3b 删掉的几件（`read`、`write`、`edit`、`ask_user`）的参数格式，只为照旧规整旧日志里
    // 它们的调用参数（`tools::canonical`），不交给模型。
    for file in ["assets/tools-0b.json", "assets/old-tools.json"] {
        let path = Path::new(&manifest).join(file);
        println!("cargo::rerun-if-changed={}", path.display());
        let raw = fs::read_to_string(&path).expect("tool list readable");
        let parsed = JParser::parse(&raw).expect("tool list is valid json");
        let JVal::Arr(items) = parsed else {
            panic!("tool list must be an array");
        };
        for tool in &items {
            let Some(obj) = j_obj(tool) else { continue };
            let Some(func) = j_get(obj, "function").and_then(j_obj) else {
                continue;
            };
            let Some(name) = j_get(func, "name").and_then(j_str) else {
                continue;
            };
            let Some(params) = j_get(func, "parameters") else {
                continue;
            };
            if entries.iter().any(|(n, _)| n == name) {
                continue;
            }
            let mut expr = String::new();
            emit_schema(params, &mut expr);
            entries.push((name.to_owned(), expr));
        }
    }
    entries.sort_by(|a, b| a.0.cmp(&b.0));
    let mut code = String::from("const TOOL_SCHEMAS: &[(&str, &json::Schema)] = &[\n");
    for (name, expr) in entries {
        let _ = writeln!(code, "    ({name:?}, &{expr}),");
    }
    code.push_str("];\n");
    fs::write(Path::new(&out).join("tool_schemas.rs"), code).expect("write tool_schemas.rs");
}
