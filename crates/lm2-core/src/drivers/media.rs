//! 图片（T18，照 litemiyu `lm-engine/src/session/handle/attach.rs`、`lm-kernel/src/drivers/media.rs`）：人附的图存成 blob
//! （`<数据目录>/blobs/<哈希前两位>/<哈希>`，按内容存，同一张图只存一份），剪贴板贴的另拷一份进会话目录的 `attachments/`
//! （模型看不了图时占位那一句带得上它的路径）；日志里只记哈希、媒体类型、名字、路径、宽高（[`Image`]）。
//!
//! 拼请求时边读 blob 边写 base64（[`base64`]），一次只读一小块，不把整张图读进内存再转；只数字节时照文件大小算，不读文件。
//! 模型看不了图的换成占位的那一句（[`omitted`]，同旧程序带着文件末尾的换行）；看得了的、带名字的前后各一段标签（[`tags`]）。

use std::fs::{self, File};
use std::io::{self, Read, Write};
use std::path::{Path, PathBuf};

use base64::Engine;
use lm2_json::Error;
use lm2_json::raw::{elements, fields};

use super::Media;

macro_rules! driver_text {
    ($path:literal) => {
        include_str!(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../resources/core/drivers/",
            $path
        ))
    };
}

/// 一条工具结果什么都没有时写的（同旧程序 `DriverTexts::no_output`，带着文件末尾的换行）。
pub const NO_OUTPUT: &str = driver_text!("no-output.txt");
/// 工具结果只交回了图、没有字时，这条结果里写的（同旧程序 `tool_attachments_only`）。
pub const ATTACHMENTS_ONLY: &str = driver_text!("tool-attachments-only.txt");
/// 从一串工具结果里挪出来的图前面那一句（OpenAI Chat，同旧程序 `tool_attachments`）。
pub const ATTACHMENTS: &str = driver_text!("tool-attachments.txt");

/// 日志里记的一张图（`user` 记录的 `images` 里的一项）。
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Image {
    /// 内容的 SHA-256（十六进制）。
    pub blob: String,
    /// 媒体类型，例如 `image/png`。
    pub media_type: String,
    /// 名字（人附的有）。
    pub name: Option<String>,
    /// 原来在本机的哪儿：剪贴板贴的是会话目录里那一份，本机文件是它的真实路径；应急模式里贴的没有。
    pub path: Option<String>,
    pub width: u32,
    pub height: u32,
}

impl Image {
    /// 写进记录：`{"blob","type","name","path","width","height"}`，没有的格不写。
    pub fn write(&self, w: &mut lm2_json::Writer<'_>) -> io::Result<()> {
        w.begin_object()?;
        w.key("blob")?;
        w.string(&self.blob)?;
        w.key("type")?;
        w.string(&self.media_type)?;
        if let Some(name) = &self.name {
            w.key("name")?;
            w.string(name)?;
        }
        if let Some(path) = &self.path {
            w.key("path")?;
            w.string(path)?;
        }
        w.key("width")?;
        w.u64(u64::from(self.width))?;
        w.key("height")?;
        w.u64(u64::from(self.height))?;
        w.end_object()
    }
}

/// 读记录里 `images` 那一格的原文（`[…]`）。
///
/// # Errors
///
/// 不是认得的写法。
pub fn images(raw: &[u8]) -> Result<Vec<Image>, Error> {
    let mut out = Vec::new();
    elements(raw, &mut |one| {
        let mut image = Image::default();
        fields(one, &mut |key, v| {
            match key {
                "blob" => image.blob = text(v)?,
                "type" => image.media_type = text(v)?,
                "name" => image.name = Some(text(v)?),
                "path" => image.path = Some(text(v)?),
                "width" => image.width = number(v)?,
                "height" => image.height = number(v)?,
                _ => {}
            }
            Ok(())
        })?;
        out.push(image);
        Ok(())
    })?;
    Ok(out)
}

fn text(raw: &[u8]) -> Result<String, Error> {
    let mut src = raw;
    lm2_json::Reader::new(&mut src).string()
}

fn number(raw: &[u8]) -> Result<u32, Error> {
    let mut src = raw;
    let n = lm2_json::Reader::new(&mut src).u64()?;
    Ok(u32::try_from(n).unwrap_or(u32::MAX))
}

/// blob 在哪：`<blobs>/<前两位>/<哈希>`（同旧程序 `store/blob.rs`）。
pub fn blob_path(blobs: &Path, hex: &str) -> PathBuf {
    blobs.join(hex.get(..2).unwrap_or(hex)).join(hex)
}

/// `n` 个字节写成 base64（带填充）有几个字。
pub fn base64_len(n: u64) -> u64 {
    n.div_ceil(3) * 4
}

/// 一次读多少（3 的倍数，编出来不用填充）。
const CHUNK: usize = 3 * 4096;

/// 把这张图的内容写成 base64（不带引号、不带前缀）：边读 blob 边编，只用两块小缓冲；只数字节的照文件大小写同样多的字。
///
/// # Errors
///
/// blob 读不了（被删了）。
pub fn base64(media: &Media<'_>, image: &Image, out: &mut dyn Write) -> io::Result<()> {
    // 旧会话里存着的大图：以前的程序缩好过的发那一份（`drivers/fitted.rs`）；发不了的调的一方先问过 [`super::fitted::left_out`]。
    let hex = match super::fitted::fitted(media.blobs, image) {
        super::fitted::Sent::Same => image.blob.clone(),
        super::fitted::Sent::Blob(hex) => hex,
        super::fitted::Sent::Left => return Err(io::Error::other(Unreadable(image.blob.clone()))),
    };
    let path = blob_path(media.blobs, &hex);
    // 应急模式（阶段 3 的 P14）的 blob 在内存里（[`crate::rescue::held`]）。
    let held = crate::rescue::held(&path);
    if media.counting {
        let size = match &held {
            Some(bytes) => bytes.len() as u64,
            None => check(&path, &hex)?,
        };
        let mut left = base64_len(size);
        let filler = [b'A'; 1024];
        while left > 0 {
            let n = left.min(filler.len() as u64) as usize;
            out.write_all(&filler[..n])?;
            left -= n as u64;
        }
        return Ok(());
    }
    let mut file: Box<dyn Read> = match held {
        Some(bytes) => Box::new(io::Cursor::new(bytes)),
        None => {
            // 长度照记着的数过的那一遍不一定核对过（OpenAI Chat 照每条记着的长度先报）：写以前再核对一遍，没变过的不再读。数过以后
            // 才没了的记下来（`drivers/gone.rs`），这一次请求照旧报错，再数一遍时换成说明（`turn/request.rs` 照它重来一次）。
            check(&path, &hex).inspect_err(|e| super::gone::remember_if_unreadable(&path, e))?;
            Box::new(File::open(&path)?)
        }
    };
    let mut raw = vec![0u8; CHUNK];
    let mut encoded = vec![0u8; CHUNK / 3 * 4];
    loop {
        let mut filled = 0;
        while filled < CHUNK {
            match file.read(&mut raw[filled..])? {
                0 => break,
                n => filled += n,
            }
        }
        if filled == 0 {
            return Ok(());
        }
        let n = base64::engine::general_purpose::STANDARD
            .encode_slice(&raw[..filled], &mut encoded)
            .map_err(io::Error::other)?;
        out.write_all(&encoded[..n])?;
        if filled < CHUNK {
            return Ok(());
        }
    }
}

thread_local! {
    /// 这一次编请求时这个会话里图的转述（`turn/sight.rs`，[`with_described`]）：看不了图的模型照它把图换成转述。
    static DESCRIBED: std::cell::RefCell<Option<Described>> = const { std::cell::RefCell::new(None) };
    /// 这一次编请求时转述的路上发现 blob 不在了的图（`turn/sight.rs`，[`with_described`]）：看不了图的模型照它说文件已经不在。
    static MISSING: std::cell::RefCell<Option<Missing>> = const { std::cell::RefCell::new(None) };
}

/// 一个会话里图的转述：blob → 转述原文（替看不了图的模型看过的，`turn/sight.rs`）。
pub type Described = std::sync::Arc<std::collections::BTreeMap<String, String>>;

/// 一个会话里转述时发现 blob 不在了的图（`turn/sight.rs`）。
pub type Missing = std::sync::Arc<std::collections::BTreeSet<String>>;

/// 编请求的这一段（`turn/body.rs` 的先数长度、写出去）照 `described` 换图：有转述的图写成带标签的转述，`missing` 里的写成文件
/// 已经不在的那一句（[`omitted`]）。
pub(crate) fn with_described<T>(
    described: Option<Described>,
    missing: Option<Missing>,
    f: impl FnOnce() -> T,
) -> T {
    let before = DESCRIBED.with(|d| d.replace(described));
    let gone_before = MISSING.with(|d| d.replace(missing));
    let out = f();
    DESCRIBED.with(|d| d.replace(before));
    MISSING.with(|d| d.replace(gone_before));
    out
}

/// 核对过的 blob（2026-11-27 帮手四十一，同旧程序 `store/blob.rs` 的 `checked`）：路径、核对时的长短和修改时刻。同一个进程里再发，
/// 文件没变过的不再整份算一遍。
static CHECKED: std::sync::Mutex<Vec<(PathBuf, u64, std::time::SystemTime)>> =
    std::sync::Mutex::new(Vec::new());

/// 编码要用的一个 blob 取不出来（没有了、内容和名字对不上）：请求照旧程序报「其他」那一类、不重试（`turn/request.rs`）。
#[derive(Debug)]
pub struct Unreadable(pub String);

impl std::fmt::Display for Unreadable {
    /// 同旧程序 `session/route/exchange.rs` 的 `missing`（哈希照旧程序的写法带 `sha256:`）。
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "编码要用的 blob sha256:{} 取不出来", self.0)
    }
}

impl std::error::Error for Unreadable {}

impl Unreadable {
    /// 报的错（`turn/request.rs` 的 `Failure` 里的那一句）是它。
    pub fn said(detail: &str) -> bool {
        detail.starts_with("编码要用的 blob sha256:") && detail.ends_with(" 取不出来")
    }
}

/// 发之前核对一个 blob（同旧程序 `Blobs::check`）：打开它（跟着链接，同旧程序 `File::open`），读出来的内容的哈希要和名字 `hex`
/// 对得上；核对过、长短和修改时刻都没变的不再读。交回多少个字节。没有的、对不上的不改、不删，报 [`Unreadable`]。先报长度（只数
/// 字节）的那一遍调它，请求发出去以前就知道。
///
/// # Errors
///
/// 没有、读不了、对不上。
pub fn check(path: &Path, hex: &str) -> io::Result<u64> {
    let mut file = match File::open(path) {
        Ok(file) => file,
        Err(e) if e.kind() == io::ErrorKind::NotFound => {
            return Err(io::Error::other(Unreadable(hex.to_owned())));
        }
        Err(e) => return Err(e),
    };
    let meta = file.metadata()?;
    let stamp = (meta.len(), meta.modified().ok());
    let checked = |list: &Vec<(PathBuf, u64, std::time::SystemTime)>| {
        list.iter()
            .any(|(p, len, at)| p == path && (*len, Some(*at)) == stamp)
    };
    let list = CHECKED
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    if checked(&list) {
        return Ok(meta.len());
    }
    drop(list);
    let mut h = Hasher::new();
    let mut chunk = vec![0u8; 64 * 1024];
    let mut total = 0u64;
    loop {
        match file.read(&mut chunk)? {
            0 => break,
            n => {
                h.update(&chunk[..n]);
                total += n as u64;
            }
        }
    }
    if h.finish() != hex {
        return Err(io::Error::other(Unreadable(hex.to_owned())));
    }
    if let Some(at) = stamp.1 {
        let mut list = CHECKED
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        list.retain(|(p, ..)| p != path);
        // 只留最近的一些：一个会话里的图不会多过这么多。
        if list.len() >= 256 {
            list.remove(0);
        }
        list.push((path.to_path_buf(), stamp.0, at));
    }
    Ok(total)
}

/// blob 不在了的图换成的一句（FL-7）：带名字、路径的写上它们（同 [`omitted`] 的写法）。
pub(crate) fn missing_note(image: &Image) -> String {
    match (&image.name, &image.path) {
        (Some(name), Some(path)) => driver_text!("image-missing-path.txt")
            .replace("{name}", name)
            .replace("{path}", path),
        (Some(name), None) => driver_text!("image-missing-named.txt").replace("{name}", name),
        _ => driver_text!("image-missing.txt").to_owned(),
    }
}

/// 模型看不了图时这张图换成的一句（同旧程序 `DriverTexts::image_omitted`）：带名字、路径的写上它们。有转述的（`models.vision`
/// 替它看过，[`with_described`]）换成带标签的转述（同旧程序 `Media::unseen`、`DriverTexts::image_described`）：开头（带名字的
/// 用带名字的那一份）、转述原文（末尾没有换行的补一个）、收尾。没有转述、转述时发现 blob 不在了的（FL-7）换成文件已经不在的
/// 那一句（`missing_note`）。
pub fn omitted(image: &Image) -> String {
    let described = DESCRIBED.with(|d| {
        d.borrow()
            .as_ref()
            .and_then(|all| all.get(&image.blob).cloned())
    });
    let missing = MISSING.with(|d| {
        d.borrow()
            .as_ref()
            .is_some_and(|all| all.contains(&image.blob))
    });
    if described.is_none() && missing {
        return missing_note(image);
    }
    if let Some(text) = described {
        let mut out = match &image.name {
            Some(name) => driver_text!("image-description-open-named.txt").replace("{name}", name),
            None => driver_text!("image-description-open.txt").to_owned(),
        };
        out.push_str(&text);
        if !text.ends_with('\n') {
            out.push('\n');
        }
        out.push_str(driver_text!("image-description-close.txt"));
        return out;
    }
    match (&image.name, &image.path) {
        (Some(name), Some(path)) => driver_text!("image-omitted-path.txt")
            .replace("{name}", name)
            .replace("{path}", path),
        (Some(name), None) => driver_text!("image-omitted-named.txt").replace("{name}", name),
        _ => driver_text!("image-omitted.txt").to_owned(),
    }
}

/// 模型看得了图时，带名字的图前后的两段标签（同旧程序 `DriverTexts::image_tags`），有路径的开头带上路径；没名字的没有。
pub fn tags(image: &Image) -> Option<(String, String)> {
    let name = image.name.as_deref()?;
    let open = match &image.path {
        Some(path) => driver_text!("image-open-path.txt")
            .replace("{name}", name)
            .replace("{path}", path),
        None => driver_text!("image-open.txt").replace("{name}", name),
    };
    Some((open, driver_text!("image-close.txt").to_owned()))
}

/// 边读边算的 SHA-256：用 rustls 自带的那一份（ring），不多一个依赖。
pub struct Hasher(Box<dyn rustls::crypto::hash::Context>);

impl Hasher {
    pub fn new() -> Hasher {
        let hash = rustls::crypto::ring::cipher_suite::TLS13_AES_128_GCM_SHA256
            .tls13()
            .map(|suite| suite.common.hash_provider)
            .expect("TLS 1.3 的套件有哈希");
        Hasher(hash.start())
    }

    pub fn update(&mut self, bytes: &[u8]) {
        self.0.update(bytes);
    }

    /// 十六进制。
    pub fn finish(self) -> String {
        self.0
            .finish()
            .as_ref()
            .iter()
            .map(|b| format!("{b:02x}"))
            .collect()
    }
}

impl Default for Hasher {
    fn default() -> Hasher {
        Hasher::new()
    }
}

/// 一段内容的 SHA-256（十六进制）。
pub fn sha256(bytes: &[u8]) -> String {
    let mut h = Hasher::new();
    h.update(bytes);
    h.finish()
}

/// 一个文件的 SHA-256：一块块读。
fn file_hash(path: &Path) -> io::Result<String> {
    let mut file = File::open(path)?;
    let mut h = Hasher::new();
    let mut chunk = vec![0u8; 64 * 1024];
    loop {
        match file.read(&mut chunk)? {
            0 => return Ok(h.finish()),
            n => h.update(&chunk[..n]),
        }
    }
}

/// 把一张图存成 blob（已经在的不再写），交回哈希。先写到旁边再改名。
///
/// # Errors
///
/// 建不了目录、写不进。
pub fn put_blob(blobs: &Path, bytes: &[u8]) -> io::Result<String> {
    let hex = sha256(bytes);
    let path = blob_path(blobs, &hex);
    // 应急模式（阶段 3 的 P14）什么都不写盘：放进内存里的那张表，读的照同一个路径找。
    if crate::rescue::on() {
        crate::rescue::hold(&path, bytes.to_vec());
        return Ok(hex);
    }
    if path.is_file() {
        return Ok(hex);
    }
    let dir = path.parent().unwrap_or(blobs);
    crate::private::dirs(dir)?;
    let tmp = dir.join(format!(".{hex}.{}.tmp", std::process::id()));
    let mut file = crate::private::create(&tmp)?;
    file.write_all(bytes)?;
    file.sync_all()?;
    drop(file);
    fs::rename(&tmp, &path)?;
    super::gone::forget(&path);
    Ok(hex)
}

/// 剪贴板贴的图另拷一份进会话目录的 `attachments/`（同旧程序 `store/attachments.rs::keep`，名字只去掉路径分隔、控制字符）：
/// 内容是 `source`（blob，哈希是 `hex`）；同名的内容一样就用它，不一样的接 ` (2)`、` (3)`。拷文件，不读进内存。交回真实路径。
///
/// # Errors
///
/// 建不了目录、写不进；一连 1000 个名字都被占了。
pub fn keep(dir: &Path, name: &str, source: &Path, hex: &str) -> io::Result<PathBuf> {
    crate::private::dirs(dir)?;
    let cleaned: String = name
        .chars()
        .map(|c| {
            if c.is_control() || matches!(c, '/' | '\\' | ':' | '*' | '?' | '"' | '<' | '>' | '|') {
                '_'
            } else {
                c
            }
        })
        .collect();
    let cleaned = cleaned.trim_matches([' ', '.']);
    let name = if cleaned.is_empty() {
        "attachment"
    } else {
        cleaned
    };
    let (stem, extension) = match name.rfind('.') {
        Some(at) if at > 0 => (&name[..at], &name[at..]),
        _ => (name, ""),
    };
    for n in 1..=1000u32 {
        let candidate = match n {
            1 => name.to_owned(),
            n => format!("{stem} ({n}){extension}"),
        };
        let path = dir.join(&candidate);
        match file_hash(&path) {
            Ok(existing) if existing == hex => return fs::canonicalize(&path),
            Ok(_) => continue,
            Err(e) if e.kind() == io::ErrorKind::NotFound => {}
            Err(e) => return Err(e),
        }
        let tmp = dir.join(format!(".{candidate}.{}.tmp", std::process::id()));
        fs::copy(source, &tmp)?;
        File::open(&tmp)?.sync_all()?;
        fs::rename(&tmp, &path)?;
        return fs::canonicalize(&path);
    }
    Err(io::Error::new(
        io::ErrorKind::AlreadyExists,
        format!("1000 names in a row are taken in {}", dir.display()),
    ))
}

#[cfg(test)]
#[path = "media_tests.rs"]
mod tests;
