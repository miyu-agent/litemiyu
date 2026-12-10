//! 旧的名字索引（2026-12-01 以前 `catalog/index.rs` 的 `build`、`scan` 原样搬来，只给对拍用）。

use std::cell::Cell;
use std::fs::File;
use std::io::{self, BufRead, BufReader, Write};
use std::path::Path;

use lm2_json::{Error, Reader, Token};

use super::super::entry::{clean, controlled, model, text, texts};
use super::matching::{address, normalize, squeezed};

fn open(index: &Path) -> io::Result<Box<dyn BufRead>> {
    Ok(Box::new(BufReader::with_capacity(
        8 * 1024,
        File::open(index)?,
    )))
}

/// 从 `r` 读一整份目录，索引的身子写进 `out`（头一行由调的一方写）。交回认下了几家供应商。写 `out` 出的错放进 `failed`
/// （交回的是一个读法的错，调的一方先看 `failed`）。最外层不是对象、不是合法的 JSON 的交回错。
pub(super) fn build(
    r: &mut Reader<'_>,
    out: &mut dyn Write,
    failed: &mut Option<io::Error>,
) -> Result<usize, Error> {
    if r.peek()? != Some(Token::BeginObject) {
        return Err(Error::Type {
            at: r.offset(),
            wanted: "一张「编号 → 供应商」的表",
        });
    }
    let mut providers = 0;
    let mut lines: Vec<u8> = Vec::new();
    r.object(&mut |id, r| {
        if controlled(id) || r.peek()? != Some(Token::BeginObject) {
            return r.skip();
        }
        let bad = Cell::new(false);
        let (mut name, mut npm, mut api, mut env) = (None, None, None, None);
        lines.clear();
        r.object(&mut |k, r| {
            match k {
                "name" => name = text(r, &bad)?.and_then(clean),
                "npm" => npm = text(r, &bad)?.and_then(clean),
                "api" => api = text(r, &bad)?.and_then(clean),
                "doc" => drop(text(r, &bad)?),
                "env" | "models" if r.peek()? == Some(Token::Null) => {
                    bad.set(true);
                    r.skip()?;
                }
                "env" => env = texts(r, &bad)?,
                "models" if r.peek()? != Some(Token::BeginObject) => {
                    bad.set(true);
                    r.skip()?;
                }
                "models" => r.object(&mut |name, r| {
                    if controlled(name) {
                        return r.skip();
                    }
                    let start = r.offset();
                    let Some(info) = model(r, true)? else {
                        return Ok(());
                    };
                    let len = r.offset() - start;
                    let family = info.family.as_deref().unwrap_or("");
                    let normal = normalize(name);
                    // 写进内存里的一块：不会出错。
                    let _ = writeln!(lines, "M\t{name}\t{normal}\t{family}\t{start}\t{len}");
                    Ok(())
                })?,
                _ => r.skip()?,
            }
            Ok(())
        })?;
        if bad.get() {
            return Ok(());
        }
        let at = api.as_deref().map(address).unwrap_or_default();
        let env: Vec<String> = env
            .unwrap_or_default()
            .into_iter()
            .filter(|name| !name.is_empty() && !controlled(name) && !name.contains(','))
            .collect();
        let wrote = writeln!(
            out,
            "P\t{id}\t{}\t{at}\t{}\t{}\t{}\t{}",
            squeezed(id),
            npm.as_deref().unwrap_or(""),
            api.as_deref().unwrap_or(""),
            name.as_deref().unwrap_or(""),
            env.join(",")
        )
        .and_then(|()| out.write_all(&lines));
        if let Err(e) = wrote {
            *failed = Some(e);
            return Err(Error::Io(io::Error::other("索引写不进")));
        }
        providers += 1;
        Ok(())
    })?;
    r.finish()?;
    Ok(providers)
}

/// 索引里的一家供应商。没写的格是空的。
pub(super) struct Provider<'l> {
    pub id: &'l str,
    pub squeezed: &'l str,
    pub address: &'l str,
    pub npm: &'l str,
    pub api: &'l str,
    /// 显示名。
    pub name: &'l str,
    /// 放 key 的环境变量，逗号隔开。
    pub env: &'l str,
}

/// 索引里的一个模型，连同它是哪一家的。
pub(super) struct Model<'l> {
    pub provider: &'l str,
    pub name: &'l str,
    pub normalized: &'l str,
    pub family: &'l str,
    pub start: u64,
    pub len: u64,
}

/// 从头到尾过一遍索引：一家调一次 `each_provider`，一个模型调一次 `each_model`。一次只拿着一行。
pub(super) fn scan(
    index: &Path,
    each_provider: &mut dyn FnMut(&Provider<'_>),
    each_model: &mut dyn FnMut(&Model<'_>),
) -> io::Result<()> {
    let mut src = open(index)?;
    let mut line = String::new();
    let mut current = String::new();
    loop {
        line.clear();
        if src.read_line(&mut line)? == 0 {
            return Ok(());
        }
        let mut f = line.trim_end_matches('\n').split('\t');
        match f.next() {
            Some("P") => {
                let mut next = || f.next().unwrap_or("");
                let p = Provider {
                    id: next(),
                    squeezed: next(),
                    address: next(),
                    npm: next(),
                    api: next(),
                    name: next(),
                    env: next(),
                };
                current.clear();
                current.push_str(p.id);
                each_provider(&p);
            }
            Some("M") => {
                let mut next = || f.next().unwrap_or("");
                let (name, normalized, family) = (next(), next(), next());
                let (Ok(start), Ok(len)) = (next().parse(), next().parse()) else {
                    continue;
                };
                each_model(&Model {
                    provider: &current,
                    name,
                    normalized,
                    family,
                    start,
                    len,
                });
            }
            _ => {}
        }
    }
}
