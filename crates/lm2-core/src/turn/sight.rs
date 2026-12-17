//! 替看不了图的模型看图（帮手四十五照旧程序 `lm-kernel/src/kernel/session/sight.rs`、`lm-kernel/src/assemble/vision.rs`、
//! `lm-engine/src/session/route/sight.rs` 搬）：这一轮的模型看不了图、配置里写了 `[models] vision` 的，发请求以前把这一次请求里
//! 还没转述过的图（人附的、粘贴的）一张张交给那个模型看，它的转述记进日志（`described` 那一条：blob、模型、原文），以后每次请求
//! 照它把图换成带标签的转述（`drivers/media.rs` 的 `omitted`）。
//!
//! - 转述的请求单独一次，不接主对话：没有 system、没有工具，一条 user：指令（`core/vision/instruction.txt`），人这一轮最近说的
//!   那一句有的接 `question.txt` 和那一句的原话（不转义、不截），再是这张图（去掉名字：转述只看画面，名字主请求里另写）。
//! - 转述过哪些照日志：每一条 `described` 都算（重开会话照日志读回），撤回、压缩都不删。这一次请求里出现的图才转（撤掉的那几轮、
//!   压缩换掉的那几行里的不转）。
//! - 没配 `models.vision`、配了用不上（供应商没有、key 取不到）、出错、回答是空的：这一张没成，照占位那一句发，这一轮不再试，
//!   下一轮再试（同旧程序）。不退回会话的模型：它本来就看不了图。
//! - 用量不记（同旧程序：LiteMiyu 不照用途记用量，转述的那一次不算进会话的账）；界面上不另画一行（同旧程序）。

use std::collections::{BTreeMap, BTreeSet};
use std::io::{self, Write};
use std::sync::Arc;

use super::{Cancel, Conn, request};
use crate::drivers::media::{Described, Image, Missing};
use crate::record::read::Kind;
use crate::record::{self, Record};
use crate::store::Session;

/// 一个会话里看过、没看成的图：照日志读到第几行、哪几行有图、转述。
#[derive(Default)]
pub(crate) struct Sight {
    /// 照的是哪个会话（换了会话的从头读）。
    id: String,
    /// 日志读到了第几行。
    scanned: usize,
    /// 带图的你说的话：第几行、那几张图、那一句的字。
    pictures: Vec<(usize, Vec<Image>, String)>,
    /// 转述：blob → 原文。同一张图记了两条的用先记的。
    described: Described,
    /// 这一轮没看成的（这一轮不再试）。
    unseen: BTreeSet<String>,
    /// 转述以前发现 blob 不在了的（FL-7）：不交给 `models.vision` 看，照文件已经不在的那一句发（`drivers/media.rs` 的 `omitted`）。
    missing: Missing,
}

impl Conn {
    /// 编请求时用的转述：看得了图的、一张都没转述过的没有。
    pub(super) fn described(&self) -> Option<Described> {
        if self.sees {
            return None;
        }
        let sight = self.sight.borrow();
        (!sight.described.is_empty()).then(|| Arc::clone(&sight.described))
    }

    /// 编请求时用的转述时发现 blob 不在了的图：看得了图的、一张都没有的没有。
    pub(super) fn missing(&self) -> Option<Missing> {
        if self.sees {
            return None;
        }
        let sight = self.sight.borrow();
        (!sight.missing.is_empty()).then(|| Arc::clone(&sight.missing))
    }
}

/// 发一次请求以前（`turn.rs`）：看不了图的模型，这一次请求里还没转述过的图交给 `models.vision` 看，成了的记进日志。`fresh` 是这一轮
/// 的头一次请求（上一轮没看成的这一轮再试）。
pub(super) fn look(s: &mut Session, conn: &Conn, cancel: &Cancel, fresh: bool) {
    if conn.sees {
        return;
    }
    let known = conn.sight.borrow().described.len();
    let wanted = wanted(s, conn, fresh);
    if conn.sight.borrow().described.len() != known {
        // 日志里读回了转述（重开的会话）：记过长度的那几条照占位算的，整份重算。
        *conn.lens.borrow_mut() = Default::default();
    }
    if wanted.is_empty() {
        return;
    }
    let vision = vision(conn.paths());
    let mut seen_any = false;
    for (image, said) in wanted {
        if cancel.is_cancelled() {
            break;
        }
        // blob 不在了的（FL-7）：不发转述的请求，记下来照文件已经不在的那一句发；这一轮不再查。
        if vision.is_some() && crate::drivers::fitted::missing(&conn.media(true), &image) {
            let mut sight = conn.sight.borrow_mut();
            sight.unseen.insert(image.blob.clone());
            if Arc::make_mut(&mut sight.missing).insert(image.blob.clone()) {
                seen_any = true;
            }
            continue;
        }
        let text = vision
            .as_ref()
            .and_then(|model| describe(conn, model, &image, &said, cancel));
        let mut sight = conn.sight.borrow_mut();
        match text {
            Some((model, text)) => {
                if s.append(&described_record(&image.blob, &model, &text))
                    .is_ok()
                {
                    Arc::make_mut(&mut sight.described)
                        .entry(image.blob.clone())
                        .or_insert(text);
                    seen_any = true;
                }
            }
            None => {
                sight.unseen.insert(image.blob.clone());
            }
        }
    }
    if seen_any {
        // 记过长度的那几条照占位算的：换成转述、文件已经不在的那一句以后长度变了，长度缓存整份重算。
        *conn.lens.borrow_mut() = Default::default();
    }
}

/// 配置里 `[models] vision` 点名的模型（配置里有这一家的）。
fn vision(paths: &crate::setup::Paths) -> Option<crate::setup::Model> {
    crate::setup::config(paths)
        .ok()
        .flatten()
        .and_then(|doc| doc.str(&["models", "vision"]).map(str::to_owned))
        .and_then(|reference| crate::setup::model(paths, Some(&reference)).ok())
}

/// 配了用得上的转述模型（[`vision`]，`setup/usable.rs` 说用得上的）：`view` 的说明照它算不算能看图（CT-7c，`prompt/view.rs`）。
pub(super) fn ready(paths: &crate::setup::Paths) -> bool {
    vision(paths).is_some_and(|model| model.unusable.is_none())
}

/// 这一次请求里还没转述过、这一轮也没看成过的图（同一张只算一次），各带人这一轮最近说的那一句。读到日志的末尾。
fn wanted(s: &Session, conn: &Conn, fresh: bool) -> Vec<(Image, String)> {
    let mut sight = conn.sight.borrow_mut();
    if sight.id != s.meta.id {
        *sight = Sight {
            id: s.meta.id.clone(),
            ..Sight::default()
        };
    }
    if fresh {
        sight.unseen.clear();
    }
    let mut buf = Vec::new();
    while sight.scanned < s.len() {
        let line = sight.scanned;
        sight.scanned += 1;
        if s.read(line, &mut buf).is_err() {
            continue;
        }
        if buf.starts_with(br#"{"k":"described""#) {
            if let Some((blob, text)) = read_described(&buf) {
                Arc::make_mut(&mut sight.described)
                    .entry(blob)
                    .or_insert(text);
            }
            continue;
        }
        // 你说的话附的图；工具结果交回的图（`read` 读图、MCP 服务交回的，记在 `tool` 那一条的 `images` 里）同一个办法。
        if !record::is_user(&buf) && !record::is_tool(&buf) {
            continue;
        }
        if let Ok(rec) = Record::parse(&buf, true)
            && matches!(rec.kind, Kind::User | Kind::Tool)
            && !rec.images.is_empty()
        {
            sight
                .pictures
                .push((line, rec.images, rec.text.trim().to_owned()));
        }
    }
    let skips = s.log().skips();
    let from = s.log().checkpoint(s.len()).map_or(0, |c| c.upto);
    let live = |line: usize| line >= from && !skips.iter().any(|&(a, b)| (a..b).contains(&line));
    // 人这一轮最近说的那一句：有效历史里最后一条字不空的你说的话（带图的那几条里找；没有图的话说的是最后一句的时候也算）。
    // 有要转述的图才去读（2026-12-01 帮手一百一十七：原来每次请求都从日志读回、整条解析、拷一份，一大段粘贴是几百 kB）。
    let mut said: Option<String> = None;
    let mut out: Vec<(Image, String)> = Vec::new();
    let mut taken: BTreeSet<&str> = BTreeSet::new();
    for (line, images, _) in &sight.pictures {
        if !live(*line) {
            continue;
        }
        for image in images {
            if sight.described.contains_key(&image.blob)
                || sight.unseen.contains(&image.blob)
                || !taken.insert(&image.blob)
            {
                continue;
            }
            let said = said.get_or_insert_with(|| last_words(s).unwrap_or_default());
            out.push((image.clone(), said.clone()));
        }
    }
    out
}

/// 日志里最后一条字不空的你说的话（从后往前，最多看 64 行）。
fn last_words(s: &Session) -> Option<String> {
    let mut buf = Vec::new();
    for line in (s.len().saturating_sub(64)..s.len()).rev() {
        if s.read(line, &mut buf).is_err() || !record::is_user(&buf) {
            continue;
        }
        let rec = Record::parse(&buf, true).ok()?;
        let text = rec.text.trim();
        if !text.is_empty() {
            return Some(text.to_owned());
        }
    }
    None
}

/// 把 `image` 交给 `model` 看：成了的交回模型（`供应商/模型`）和转述原文（去掉两头的空白）；用不上、出错、空的是 `None`。
fn describe(
    conn: &Conn,
    model: &crate::setup::Model,
    image: &Image,
    said: &str,
    cancel: &Cancel,
) -> Option<(String, String)> {
    let mut eye = Conn::new(conn.paths(), model).ok()?;
    eye.plain();
    // 两份文件里的换行照原样拼（同旧程序：拼的时候不加字、不去字）。
    let mut text = include_str!("../../../../resources/core/vision/instruction.txt").to_owned();
    if !said.is_empty() {
        text.push_str(include_str!(
            "../../../../resources/core/vision/question.txt"
        ));
        text.push_str(said);
    }
    let picture = Image {
        name: None,
        ..image.clone()
    };
    let line = record::user_with(&text, None, None, std::slice::from_ref(&picture));
    let got = match eye.driver {
        crate::drivers::Driver::Chat => {
            let mut body = Vision {
                eye: &eye,
                line: &line,
            };
            request::send(&eye, &VISION, &mut body, cancel, &mut |_| {})
        }
        _ => {
            let memory =
                crate::store::create_memory("vision", std::path::Path::new("/"), &eye.label);
            memory.append(&line).ok()?;
            let mut body = super::body::Body::new(&eye, &memory, memory.len());
            request::send(&eye, &VISION, &mut body, cancel, &mut |_| {})
        }
    };
    let reply = got.ok()?.reply;
    let said = reply.text.trim();
    (!said.is_empty() && reply.finish.strip_prefix("error: ").is_none())
        .then(|| (model.label(), said.to_owned()))
}

/// 转述的请求照的种子（档案另配的头照它换，同旧程序的 `vision`）。
const VISION: request::To<'static> = request::To {
    seed: "vision",
    url: None,
};

/// OpenAI Chat 的转述请求：开头是模型名，一条 user（不带 system），结尾照这个模型的（`stream` 这些，没有工具）。
struct Vision<'a> {
    eye: &'a Conn,
    line: &'a [u8],
}

impl Vision<'_> {
    fn write(&self, counting: bool, out: &mut dyn Write) -> io::Result<()> {
        out.write_all(br#"{"model":"#)?;
        let mut w = lm2_json::Writer::new(&mut *out);
        w.string(&self.eye.model)?;
        out.write_all(br#","messages":["#)?;
        record::openai_chat_around(self.line, None, None, &self.eye.media(counting), out)?;
        out.write_all(&self.eye.ends().tail)
    }
}

impl lm2_net::Body for Vision<'_> {
    fn len(&mut self) -> io::Result<u64> {
        let mut c = super::body::Counter(0);
        self.write(true, &mut c)?;
        Ok(c.0)
    }
    fn write_to(&mut self, out: &mut dyn Write) -> io::Result<()> {
        self.write(false, out)
    }
}

/// 日志里记的一张图的转述：`{"k":"described","blob":…,"model":…,"text":…}`。
pub(crate) fn described_record(blob: &str, model: &str, text: &str) -> Vec<u8> {
    let mut out = Vec::new();
    let mut w = lm2_json::Writer::new(&mut out);
    // 写进 Vec 不会出错。
    let _ = (|| -> io::Result<()> {
        w.begin_object()?;
        w.key("k")?;
        w.string("described")?;
        w.key("blob")?;
        w.string(blob)?;
        w.key("model")?;
        w.string(model)?;
        w.key("text")?;
        w.string(text)?;
        w.end_object()
    })();
    out
}

/// 读回一条转述：blob、原文。
fn read_described(line: &[u8]) -> Option<(String, String)> {
    let mut found: BTreeMap<String, String> = BTreeMap::new();
    lm2_json::raw::fields(line, &mut |key, raw| {
        if matches!(key, "blob" | "text") {
            let mut src = raw;
            if let Ok(v) = lm2_json::Reader::new(&mut src).string() {
                found.insert(key.to_owned(), v);
            }
        }
        Ok(())
    })
    .ok()?;
    Some((found.remove("blob")?, found.remove("text")?))
}

#[cfg(test)]
mod tests {
    use super::{described_record, read_described};

    #[test]
    fn a_description_is_written_and_read_back() {
        let line = described_record("ab12", "fake/eye", "a \"red\" dot\n");
        assert_eq!(
            String::from_utf8_lossy(&line),
            r#"{"k":"described","blob":"ab12","model":"fake/eye","text":"a \"red\" dot\n"}"#
        );
        assert_eq!(
            read_described(&line),
            Some(("ab12".to_owned(), "a \"red\" dot\n".to_owned()))
        );
    }
}
