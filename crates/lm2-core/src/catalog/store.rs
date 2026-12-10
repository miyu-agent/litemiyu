//! 把取的那一遍抽出来的写进 `<缓存>/models/`（2026-12-01 帮手一百一十八）：清单、认出的那几家的资料、答案，最后 `meta`（写了
//! `meta` 这一代才算成了）。都是缓存，不刷盘（项目主人 2026-12-01 定：只为断电保护的刷盘没有意义）：断电留下空的、半截的文件，
//! 读的一方照头一行的代、最后的换行认出来当没有，下次用到再取。每个文件先写到旁边再改名。旧版本留下的原文、名字索引、小文件，
//! 上一代留下的、这一代没写的一家的资料都删掉。

use std::io;
use std::path::Path;

use lm2_json::{Reader, Writer};

use super::format::{self, info_text, read_info, write_info};
use super::local::{self, ANSWERS, BLOCK, Row, answer_key, block_file};
use super::matching::Hit;
use super::{Info, meta};

/// 一家要落盘的资料：编号、包名、地址、模型（名字、资料，照目录的先后）。
pub(super) struct Written<'a> {
    pub id: &'a str,
    pub npm: &'a str,
    pub api: &'a str,
    pub models: &'a [(String, Info)],
}

/// 一条答案：键（[`answer_key`] 的三样）和对上的（`None` 是目录里没有）。
pub(super) struct Answer {
    pub kind: &'static str,
    pub recognized: String,
    pub model: String,
    pub hit: Option<Hit>,
}

/// 写进 `dir`：交回这一代。
pub(super) fn write(
    dir: &Path,
    rows: &[Row],
    blocks: &[Written<'_>],
    answers: &[Answer],
    source: &str,
    etag: Option<String>,
) -> io::Result<u64> {
    crate::private::dirs(dir)?;
    upgrade(dir);
    let generation = fresh_generation(dir);
    let mut list = local::list_header(generation);
    for row in rows {
        list.push_str(&row.line());
    }
    meta::write_atomic(dir, super::PROVIDERS, list.as_bytes())?;
    let mut kept: Vec<String> = Vec::new();
    for block in blocks {
        let mut text = format::header(BLOCK, generation, Some(block.id));
        text.push_str(&format!("B\t{}\t{}\n", block.npm, block.api));
        for (name, info) in block.models {
            let normal = super::matching::normalize(name);
            text.push_str(&format!("M\t{name}\t{normal}\t{}\n", info_text(info)));
        }
        let name = block_file(block.id);
        meta::write_atomic(dir, &name, text.as_bytes())?;
        kept.push(name);
    }
    let mut text = format::header(ANSWERS, generation, None);
    for answer in answers {
        let value = answer
            .hit
            .as_ref()
            .map_or_else(|| "null".to_owned(), hit_text);
        text.push_str(&answer_key(answer.kind, &answer.recognized, &answer.model));
        text.push('\t');
        text.push_str(&value);
        text.push('\n');
    }
    meta::write_atomic(dir, super::ANSWERS_FILE, text.as_bytes())?;
    let meta = meta::Meta {
        generation,
        source: source.to_owned(),
        fetched: meta::now_text(),
        etag,
    };
    meta.write(dir)?;
    // 上一代的、这一代没写的一家的资料。
    if let Ok(entries) = std::fs::read_dir(dir) {
        for entry in entries.flatten() {
            let name = entry.file_name().to_string_lossy().into_owned();
            if name.starts_with("catalog-p-") && name.ends_with(".tsv") && !kept.contains(&name) {
                let _ = std::fs::remove_file(entry.path());
            }
        }
    }
    Ok(generation)
}

/// 新的一代：此刻的纳秒数；和 `meta` 里的一样（时钟没走、往回拨了）的往后加一。
fn fresh_generation(dir: &Path) -> u64 {
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(1, |d| u64::try_from(d.as_nanos()).unwrap_or(u64::MAX));
    match meta::Meta::read(dir) {
        Some(old) if old.generation >= now => old.generation + 1,
        _ => now,
    }
}

/// 旧版本留下的：原文、名字索引、它们的 `meta`、查过的小文件（`lm2-` 开头 `.json` 结尾）。按确切的名字、确切的认法删。
pub fn upgrade(dir: &Path) {
    for name in [
        "models-dev.json",
        "models-dev.index",
        "models-dev.meta.json",
    ] {
        let _ = std::fs::remove_file(dir.join(name));
    }
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        let name = entry.file_name();
        let name = name.to_string_lossy();
        if name.starts_with("lm2-") && name.ends_with(".json") {
            let _ = std::fs::remove_file(entry.path());
        }
    }
}

/// 一条对上的写成 JSON：哪一家、哪个模型、第几层、借不借价格、那一家的包名和地址、资料。
fn hit_text(hit: &Hit) -> String {
    let mut out = Vec::with_capacity(512);
    let mut w = Writer::new(&mut out);
    let wrote = (|| -> io::Result<()> {
        w.begin_object()?;
        w.key("provider")?;
        w.string(&hit.provider)?;
        w.key("model")?;
        w.string(&hit.model)?;
        w.key("layer")?;
        w.u64(u64::from(hit.layer))?;
        w.key("price")?;
        w.bool(hit.price)?;
        w.key("npm")?;
        w.string(&hit.npm)?;
        w.key("api")?;
        w.string(&hit.api)?;
        w.key("info")?;
        write_info(&mut w, &hit.info)?;
        w.end_object()
    })();
    // 写进内存：不会出错。
    let _ = wrote;
    String::from_utf8(out).unwrap_or_default()
}

/// 读回一条对上的（[`hit_text`] 写的）。
pub(super) fn read_hit(text: &str) -> Option<Hit> {
    let mut src = text.as_bytes();
    let mut r = Reader::new(&mut src);
    let mut hit = Hit {
        provider: String::new(),
        model: String::new(),
        layer: 0,
        price: false,
        info: Info::default(),
        npm: String::new(),
        api: String::new(),
    };
    r.object(&mut |k, r| {
        match k {
            "provider" => hit.provider = r.string()?,
            "model" => hit.model = r.string()?,
            "layer" => hit.layer = u8::try_from(r.u64()?).unwrap_or(0),
            "price" => hit.price = r.bool()?,
            "npm" => hit.npm = r.string()?,
            "api" => hit.api = r.string()?,
            "info" => hit.info = read_info(r)?,
            _ => r.skip()?,
        }
        Ok(())
    })
    .ok()?;
    r.finish().ok()?;
    Some(hit)
}
