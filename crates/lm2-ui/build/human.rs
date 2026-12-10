// 把 `resources/` 里给人看的字（`core/human/`、`tui/human/<包>/`）在编的时候压成 `human_generated.rs`：工具的显示名照名字排好，
// 说法的模板原文连成一片、`ends` 记每一句的键和原文到哪儿为止（同原来运行期读的那一份）。单数那一句（`X/one`）和 `X` 一字
// 不差的并进 `X` 那一句（`TWIN` 位），要 `X/one` 时照它答；和 `X` 不一样的照常存。读法和 `human/phrases.rs` 的 `lookup` 一致。
use std::collections::BTreeMap;
use std::fmt::Write as _;

const HUMAN_TWIN: u32 = 1 << 31;

enum JVal {
    Null,
    Bool,
    Num,
    Str(String),
    Arr,
    Obj(Vec<(String, JVal)>),
}

struct JParser<'a> {
    s: &'a [u8],
    i: usize,
}

impl<'a> JParser<'a> {
    fn parse(text: &'a str) -> Result<JVal, String> {
        let mut p = Self { s: text.as_bytes(), i: 0 };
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
                let _ = out;
                Ok(JVal::Arr)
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
                    && matches!(self.s[self.i], b'0'..=b'9' | b'.' | b'e' | b'E' | b'+' | b'-')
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
                                0x1_0000 + ((hi - 0xD800) << 10) + lo.checked_sub(0xDC00).ok_or("lo")?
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
    m.iter().rev().find(|(key, _)| key == k).map(|(_, v)| v)
}

struct GenFace {
    name: String,
    subject: Option<String>,
    icon: Option<String>,
    block: Option<String>,
}

fn generate_human(manifest: &Path, out: &Path) {
    let resources = manifest.join("../../resources");
    let mut code = String::from("// Generated by build.rs; do not edit.\n");
    for (lang, upper) in [("zh", "ZH"), ("en", "EN")] {
        let sources = [
            ("core", resources.join(format!("core/human/{lang}.json"))),
            ("software/basesystem", resources.join(format!("tui/human/basesystem/{lang}.json"))),
            ("software/loop", resources.join(format!("tui/human/loop/{lang}.json"))),
        ];
        let mut tools: BTreeMap<String, GenFace> = BTreeMap::new();
        let mut said: BTreeMap<String, String> = BTreeMap::new();
        for (prefix, path) in &sources {
            println!("cargo::rerun-if-changed={}", path.display());
            let raw = fs::read_to_string(path).expect("human json readable");
            let parsed = JParser::parse(&raw)
                .unwrap_or_else(|e| panic!("{}: {e}", path.display()));
            let Some(root) = j_obj(&parsed) else { continue };
            if let Some(t_obj) = j_get(root, "tools").and_then(j_obj) {
                for (name, val) in t_obj {
                    if let Some(f) = j_obj(val)
                        && let Some(disp) = j_get(f, "name").and_then(j_str)
                    {
                        let subject = j_get(f, "subject").and_then(j_str).map(str::to_owned);
                        let icon = j_get(f, "icon").and_then(j_str).map(str::to_owned);
                        let block = j_get(f, "block").and_then(j_str).map(str::to_owned);
                        tools.insert(
                            name.clone(),
                            GenFace {
                                name: disp.to_owned(),
                                subject,
                                icon,
                                block,
                            },
                        );
                    }
                }
            }
            if let Some(s_obj) = j_get(root, "said").and_then(j_obj) {
                for (k, val) in s_obj {
                    if let Some(s) = j_str(val) {
                        said.insert(format!("{prefix}/{k}"), s.to_owned());
                    }
                }
            }
        }
        let mut entries: Vec<(&str, &str, bool)> = Vec::new();
        for (key, val) in &said {
            if let Some(base) = key.strip_suffix("/one") {
                if said.get(base).map(String::as_str) == Some(val.as_str()) {
                    continue;
                }
                entries.push((key.as_str(), val.as_str(), false));
            } else {
                let one_key = format!("{key}/one");
                let twin = match said.get(&one_key) {
                    None => true,
                    Some(one_val) => one_val == val,
                };
                entries.push((key.as_str(), val.as_str(), twin));
            }
        }
        entries.sort_unstable_by(|a, b| a.0.cmp(b.0));
        let mut text = String::new();
        let mut ends: Vec<[u32; 2]> = Vec::with_capacity(entries.len());
        for (key, src, twin) in entries {
            let key_end = u32::try_from(text.len() + key.len()).expect("u32");
            let end = u32::try_from(text.len() + key.len() + src.len()).expect("u32");
            assert!(end < HUMAN_TWIN);
            text.push_str(key);
            text.push_str(src);
            ends.push([if twin { key_end | HUMAN_TWIN } else { key_end }, end]);
        }
        let _ = writeln!(code, "const {upper}_TOOLS: &[(&str, Face)] = &[");
        for (
            k,
            GenFace {
                name,
                subject,
                icon,
                block,
            },
        ) in &tools
        {
            let subj = match subject {
                Some(s) => format!("Some(std::borrow::Cow::Borrowed({s:?}))"),
                None => "None".to_owned(),
            };
            let ic = match icon {
                Some(s) => format!("Some(std::borrow::Cow::Borrowed({s:?}))"),
                None => "None".to_owned(),
            };
            let blk = match block.as_deref() {
                Some("command") => "Some(FaceBlock::Command)",
                Some("edits") => "Some(FaceBlock::Edits)",
                _ => "None",
            };
            let _ = writeln!(
                code,
                "    ({k:?}, Face {{ name: std::borrow::Cow::Borrowed({name:?}), subject: {subj}, icon: {ic}, block: {blk} }}),"
            );
        }
        code.push_str("];\n");
        let _ = writeln!(code, "const {upper}_PHRASES_TEXT: &str = {text:?};");
        let _ = writeln!(code, "const {upper}_PHRASES_ENDS: &[[u32; 2]] = &[");
        for [ke, e] in &ends {
            let _ = writeln!(code, "    [{ke}, {e}],");
        }
        code.push_str("];\n");
        let _ = writeln!(
            code,
            "static BUILTIN_{upper}: BuiltinTables = BuiltinTables {{ tools: {upper}_TOOLS, phrases_text: {upper}_PHRASES_TEXT, phrases_ends: {upper}_PHRASES_ENDS }};"
        );
    }
    fs::write(out.join("human_generated.rs"), code).expect("write human_generated.rs");
}
