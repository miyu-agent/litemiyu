//! 看过的、人贴的图片存一份，文件后来改了、删了，历史里还是原来那张，请求前面的部分也不变。
//!
//! 存在数据目录的 `blobs/<前两位>/<SHA-256>`，所有会话共用，名字就是内容，所以存过的不会变；存法和日志里的写法和旧版的一样。
//! SHA-256 自己写：依赖里的那一份和 https 的代码单独放在一段里（tools/apart.py），这里也用它的话，那一份就要留在平常走的代码里。

use std::fs::File;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU32, Ordering::Relaxed};
use std::sync::{Arc, Mutex, PoisonError};

use super::{Core, SessionId};
use super::acp::Picture;
use super::api::{Api, HAS_IMG};
use super::log::{self, Log};
use super::tools::{Arg::{N, S}, Image, fill, view};
use super::{opt, prompt};
use crate::base::{disk, fmt, fsx, json};
use crate::base::split::{lean, section};

/// 放叫 `blob` 的那一份的目录；`root` 是数据目录。
#[cold]
#[inline(never)]
pub fn dir(root: &Path, blob: &str) -> PathBuf {
    root.join("blobs").join(blob.get(..2).unwrap_or(""))
}

/// 在写盘线程里把 `from` 存一份，存好了把名字和存下来的有多长写进去，叫一声事件循环。线程放掉了它的那一个 `Arc`，就是做完了；存不成的，
/// `blob` 还是空的。另一个 `Arc` 先放掉了（打断、退出），就不接着存。
#[cold]
#[inline(never)]
pub fn keep(image: Image, from: File, root: PathBuf) -> Arc<Mutex<Image>> {
    let kept = Arc::new(Mutex::new(image));
    let mine = kept.clone();
    disk::task(Box::new(#[cold] move || {
        if let Some(got) = store(&from, None, &root, &|| Arc::strong_count(&mine) > 1) {
            let mut image = mine.lock().unwrap_or_else(PoisonError::into_inner);
            (image.blob, image.size) = got;
        }
    }));
    kept
}

/// 人贴的一张图：`from` 是打开的，`path` 是它在哪；`mine` 是它自己就是 `blobs` 里的一个临时文件，直接改名，不再抄。存好了的交回日志里那一项
/// 名字后面的原文。`most` 是至多多少 MB、边长至多多少像素。不是图的、只送来一截的（见 [`whole`]）交回 [`Picture::Unknown`]。
#[cold]
#[inline(never)]
fn take(from: &mut File, path: &Path, mine: bool, most: (u32, u32), root: &Path, on: &dyn Fn() -> bool) -> Picture {
    let Some((mime, w @ 1.., h @ 1..)) = measure(from) else { return Picture::Unknown };
    let size = fsx::fstat(from).map_or(0, |s| s.size);
    if size > (most.0 as u64) << 20 || w.max(h) > most.1 {
        return Picture::Big(most.0, most.1);
    }
    if mine && mime == "image/png" && !whole(from, size) {
        return Picture::Unknown;
    }
    let Some((blob, size)) = store(from, mine.then_some(path), root, on) else { return Picture::Lost };
    let at = dir(root, &blob).join(&blob);
    let path = (if mine { &*at } else { path }).to_string_lossy();
    Picture::Kept(fill(",\"path\":\"@\",\"blob\":\"%\",\"type\":\"%\",\"width\":%,\"height\":%,\"size\":%}", &[S(&path), S(&blob), S(mime), N(w as u64), N(h as u64), N(size)]))
}

/// 把人附的图收进来的：不借着 [`Core`]，拿得到别的线程里用，见 [`Core::keeper`]。
pub struct Keeper {
    root: PathBuf,
    /// 一张至多多少 MB、边长至多多少像素。
    most: (u32, u32),
    /// 会话里带着图的几行，和等着送的几张。
    log: Option<Log>,
    held: String,
}

impl Keeper {
    /// 起一个临时文件的名字，和收下的图在一起：写在这里的，留下时只改个名。
    #[cold]
    pub fn temp(&self) -> PathBuf {
        temp(&self.root)
    }

    /// 一张图至多多少字节。
    #[cold]
    pub fn limit(&self) -> u64 {
        (self.most.0 as u64) << 20
    }

    /// `path` 这个文件（`from` 是打开的）是图的话收下，见 [`take`]。`mine` 是 [`Keeper::temp`] 起的名字，留下的直接改名。`on` 说不用了的就停下。
    #[cold]
    pub fn keep(&self, from: &mut File, path: &Path, mine: bool, on: &dyn Fn() -> bool) -> Picture {
        take(from, path, mine, self.most, &self.root, on)
    }

    /// 图编到了第几号：会话里的，连同 `more` 里的（`Said::images`）。
    #[cold]
    pub fn last(&self, more: &str) -> u64 {
        last(self.log.as_ref(), &[&*self.held, more].map(#[cold] |l| ["[", l, "]"].concat()))
    }

    /// 收到了内容的一张图，同 [`take`]：先写成 `blobs` 里的一个临时文件。
    #[cold]
    #[inline(never)]
    fn receive(&self, bytes: &[u8]) -> Picture {
        let tmp = self.temp();
        // 太大的不用写。
        if bytes.len() as u64 > self.limit() {
            return Picture::Big(self.most.0, self.most.1);
        }
        let wrote = fsx::mkdir_p(&self.root.join("blobs")).is_ok() && fsx::create_new(&tmp).is_ok_and(#[cold] |mut f| f.write_all(bytes).is_ok());
        let got = match File::open(&tmp) {
            Ok(mut from) if wrote => self.keep(&mut from, &tmp, true, &|| true),
            _ => Picture::Lost,
        };
        // 留下的已经改了名。
        let _ = std::fs::remove_file(&tmp);
        got
    }
}

impl Core {
    /// 收图的，给会话 `s` 里说的话用；没有的是会话还没有打开。
    #[cold]
    #[inline(never)]
    pub fn keeper(&self, s: Option<SessionId>) -> Keeper {
        let (log, held) = s.map(#[cold] |s| self.imaged(s)).unzip();
        Keeper { root: self.conf.data.clone(), most: (opt::IMAGE_MAX_MB.get(), opt::IMAGE_MAX_SIDE.get()), log, held: held.unwrap_or_default() }
    }

    /// 人说的话里带着的一张图，内容是 `bytes`：存一份。
    #[cold]
    pub fn attach(&self, bytes: &[u8]) -> Picture {
        self.keeper(None).receive(bytes)
    }

    /// 会话里的图编到了第几号，新的接着编。
    #[cold]
    pub fn pictures(&self, s: SessionId) -> u64 {
        self.keeper(Some(s)).last("")
    }

    /// 人附的一张图至多多少字节、边长至多多少像素。
    #[cold]
    pub fn picture_limits() -> (u64, u64) {
        ((opt::IMAGE_MAX_MB.get() as u64) << 20, opt::IMAGE_MAX_SIDE.get() as u64)
    }
}

/// 一张图是什么格式、多宽、多高；不是图的、量不出的是 `None`。
#[cold]
#[inline(never)]
fn measure(from: &mut File) -> Option<(&'static str, u32, u32)> {
    let mut head = [0; 64];
    let n = fsx::read_some(from, &mut head, 0, true, false).ok()?;
    let mime = view::image_type(&head[..n])?;
    view::dimensions(mime, &head[..n], from).map(|(w, h)| (mime, w, h))
}

/// 这张 PNG 有结尾那一段（`IEND`），后面还跟着别的也算。头写进临时文件的那一份（[`Keeper::temp`]）可能只有前一截：给内容的程序中途没了，头看不出来。
/// 半张图发出去，服务不收的话，这个会话往后每一句都带着它。截图多半是 PNG，别的格式不看。
#[cold]
fn whole(file: &File, size: u64) -> bool {
    let (mut at, mut b) = (8, [0; 8]);
    while at + 12 <= size && fsx::read_at(file, &mut b, at).is_ok() {
        let [a, z, c, d, kind @ ..] = b;
        if kind == *b"IEND" {
            return true;
        }
        at += 12 + u32::from_be_bytes([a, z, c, d]) as u64;
    }
    false
}

/// `list`（日志里 `images` 那一格）里的几张图，逐张：叫什么，整个一项。
#[cold]
pub fn each(list: &str, f: &mut impl FnMut(&str, json::Raw)) {
    if let Some(all) = json::root(list) {
        all.each(&mut #[cold] |im| {
            f(&word(im, "name"), im);
        });
    }
}

/// 一张图的一格，没有的是空的。
#[cold]
fn word(im: json::Raw, key: &str) -> String {
    let mut s = String::new();
    if let Some(v) = im.child(key) {
        v.unescape_into(&mut s);
    }
    s
}

/// 日志里图片的一项是哪一张（内容的 SHA-256，没有存一份的是它的路径），叫什么（AI 自己看的是它的路径）。
#[cold]
pub fn who(im: json::Raw) -> (String, String) {
    let or = #[cold] |key: &str| Some(word(im, key)).filter(|w| !w.is_empty()).unwrap_or_else(|| word(im, "path"));
    (or("blob"), or("name"))
}

/// 写成了文字的一张（[`log::DESCRIBED`]）：第几行，图和名字同 [`who`]。
pub type Told = (usize, String, String);

/// 日志从第 `from` 行起、第 `to` 行以前写成了文字的几张；撤掉了的也在内。
#[cold]
#[inline(never)]
pub fn told(log: &Log, from: usize, to: usize, io: &mut [u8]) -> Vec<Told> {
    let mut all = Vec::new();
    for row in (from..to).filter(#[cold] |&row| log.entries()[row].described()) {
        let [blob, name] = ["blob", "name"].map(#[cold] |key| {
            let mut raw = Vec::new();
            log.value(row, key, io, &mut raw);
            json::into_string(raw).unwrap_or_default()
        });
        all.push((row, blob, name));
    }
    all
}

/// `told` 写的就是叫 `name` 的图 `blob`。旧版写的没有名字，算同一张。
#[cold]
pub fn same(told: &Told, blob: &str, name: &str) -> bool {
    told.1 == blob && (told.2.is_empty() || told.2 == name)
}

/// 日志里记着的一张图在哪：存着一份的是那一份，没有的是原来的文件。不留在硬盘上的会话不知道数据目录，记着的路径就是那一份的。
#[cold]
pub fn place(log: &Log, im: json::Raw) -> PathBuf {
    let blob = word(im, "blob");
    log.data().filter(|_| !blob.is_empty()).map_or_else(|| PathBuf::from(word(im, "path")), |root| dir(root, &blob).join(&blob))
}

/// 请求里发这张图用哪个文件、它多长；发不了的交回换成的那一句（JSON 字符串的内容）。
///
/// 一次请求里的图多了，有的服务不收大的，整个请求都会失败（见 docs/会话.md「图片」）。现在收的都不超过 `tool.image_max_side`，超过的是以前存的，
/// 换成一句。记着宽高的（平常的都是）不读图；旧版更早的记录没有记，量一遍。文件没了，或者大小和记着的不一样（旧版不记，
/// 算一样），也换成一句：坏了的图服务不收，这个会话往后每一句都会被拒。
#[cold]
#[inline(never)]
pub fn sent(log: &Log, im: json::Raw) -> Result<(PathBuf, u64), String> {
    let found = |path: &Path| std::fs::metadata(path).ok().filter(|md| md.is_file());
    let [w, h, mut size] = ["width", "height", "size"].map(|key| im.child(key).and_then(|v| v.as_u64()).unwrap_or(0));
    let (mut path, most, mut side) = (place(log, im), opt::IMAGE_MAX_SIDE.get() as u64, w.max(h));
    if w.min(h) == 0 && found(&path).is_some() {
        side = File::open(&path).ok().and_then(|mut f| measure(&mut f)).map_or(0, |(_, w, h)| w.max(h) as u64);
    }
    if side > most {
        let small = log.data().and_then(|root| shrunk(root, &word(im, "blob")));
        let Some(small) = small else { return Err(fill(prompt::IMAGE_LEFT_OUT_RAW, &[N(most)])) };
        (path, size) = (small, 0);
    }
    let md = found(&path).filter(|md| size == 0 || md.len() == size).ok_or(prompt::IMAGE_GONE_RAW)?;
    Ok((path, md.len()))
}

/// 日志从第 `from` 行起带着图的几行，图在请求里各算多少字节的文字（四个字节一个 token）：索引里的长度只有图旁边的那几个字。发不了、换成了一句话的不算。
/// 一行读一次盘，记着宽高的不读图。没有给 `api` 的，是请求体里真的有多少字节。
#[lean]
pub fn weigh(log: &Log, from: usize, api: Option<Api>) -> Vec<(u32, u64)> {
    let (mut all, mut io) = (Vec::new(), [0; 4096]);
    for row in (from..log.len()).filter(#[cold] |&row| shows(&log.entries()[row])) {
        let (mut raw, mut n) = (Vec::new(), 0);
        log.value(row, "images", &mut io, &mut raw);
        each(&String::from_utf8_lossy(&raw), &mut #[cold] |_, im| {
            if let Ok((_, size)) = sent(log, im) {
                let [w, h] = ["width", "height"].map(#[cold] |key| im.child(key).and_then(|v| v.as_u64()).unwrap_or(0));
                n += api.map_or(super::body::b64_len(size), #[cold] |api| tokens(w, h, api) * 4);
            }
        });
        all.push((row as u32, n));
    }
    all
}

/// 一张图算多少 token，照两家官方文档（2026-12-29 取的），这里不缩小、不写 `detail`：
///
/// - Anthropic（<https://platform.claude.com/docs/en/build-with-claude/vision>）：「An image, therefore, costs `⌈width / 28⌉ × ⌈height / 28⌉` visual
///   tokens.」太大的它自己缩小，新的几个模型至多 4,784，旧的 1,568，照多的算。
/// - OpenAI 的两种接口（<https://developers.openai.com/api/docs/guides/images-vision>）：边长 32 的一块算一个，再乘模型的倍数，多数是 1.2；不写 `detail` 是
///   `auto`，新的几个模型不缩小，至多 30,000 块。别家用这种接口的模型没有共同的说法，照它算：报过一次用量就以报的为准。
///
/// 旧版更早的记录没有写宽高，还有边长超过上限、发的是缩小过的那一份的：照 Anthropic 一张至多的算。
#[cold]
fn tokens(w: u64, h: u64, api: Api) -> u64 {
    if w.min(h) == 0 || w.max(h) > opt::IMAGE_MAX_SIDE.get() as u64 {
        return MOST;
    }
    match api {
        Api::Anthropic => (w.div_ceil(28) * h.div_ceil(28)).min(MOST),
        _ => (w.div_ceil(32) * h.div_ceil(32)).min(30_000) * 6 / 5,
    }
}

const MOST: u64 = 4784;

/// 旧版早先替叫 `blob` 的大图缩小过一份的，在哪：原图旁边的 `<名字>.fit` 里写着 `ok <那一份的名字>`。那个会话以前发的就是它，AI 看过。
#[cold]
#[inline(never)]
fn shrunk(root: &Path, blob: &str) -> Option<PathBuf> {
    let at = |name: &str| dir(root, name).join(name);
    let note = std::fs::read_to_string(at(&[blob, ".fit"].concat())).ok()?;
    note.trim_end().strip_prefix("ok ").map(at).filter(|path| path.is_file())
}

/// 图编到了第几号：`log`（没有的不看）的话里的，和 `said` 那几段（见 [`each`]）里的。别的程序起的名字没有编号，一张算一个。同一张可能两边都有：`/edit` 的时候
/// 它在日志里，也在输入框里。
#[cold]
#[inline(never)]
fn last(log: Option<&Log>, said: &[String]) -> u64 {
    let (mut odd, mut last) = (0, 0);
    let mut see = #[cold] |name: &str, _: json::Raw| {
        let digits = name.bytes().rev().take_while(u8::is_ascii_digit).count();
        match fmt::parse_u64(&name[name.len() - digits..]) {
            Some(n) => last = n.max(last),
            None => odd += 1,
        }
    };
    said.iter().for_each(#[cold] |list| each(list, &mut see));
    if let Some(log) = log {
        (0..log.len()).for_each(#[cold] |row| each(&log.images(row), &mut see));
    }
    last.max(odd)
}

/// 日志的这一行是 `kind`，带着图。
pub fn pictured(e: &log::Entry, kind: u8) -> bool {
    e.kind == kind && if kind == log::USER { log::pasted(e.flags, e.n) & log::PICTURED != 0 } else { e.flags & HAS_IMG != 0 }
}

/// 日志的这一行带着图：人贴的，或者 AI 自己看的。
pub fn shows(e: &log::Entry) -> bool {
    pictured(e, log::TOOL) || pictured(e, log::USER)
}

impl Log {
    /// 第 `row` 行那句话带着的图，见 [`each`]；没有的不读盘，交回空的。
    #[cold]
    #[inline(never)]
    pub fn images(&self, row: usize) -> String {
        let mut raw = Vec::new();
        if self.entries().get(row).is_some_and(|e| pictured(e, log::USER)) {
            self.value(row, "images", &mut [0; 4096], &mut raw);
        }
        String::from_utf8(raw).unwrap_or_default()
    }

    /// 第 `row` 行那句话里叫 `name` 的图在哪；没有这一张的是 `None`。
    #[cold]
    #[inline(never)]
    pub fn image(&self, row: usize, name: &str) -> Option<String> {
        let mut found = None;
        each(&self.images(row), &mut #[cold] |its, im| {
            if its == name {
                found = place(self, im).into_os_string().into_string().ok();
            }
        });
        found
    }
}

/// 起一个临时文件的名字，在 `blobs` 里。末尾是进程的编号：被强行结束的进程留下的，照它认得出来。同一毫秒里起的也不重名。
#[cold]
#[inline(never)]
fn temp(root: &Path) -> PathBuf {
    static LAST: AtomicU32 = AtomicU32::new(0);
    let mut name = String::from("blobs/");
    for n in [fmt::mono_ms(), LAST.fetch_add(1, Relaxed) as u64, std::process::id() as u64] {
        name.push('.');
        fmt::num(n, &mut name);
    }
    root.join(name)
}

/// 先算名字：已经有这一份的不再写。交回名字和长度。`mine` 不空的是 `from` 在哪，改个名就行。`on` 说不用了的，不接着走，也不留下抄了一半的。
#[cold]
#[inline(never)]
fn store(from: &File, mine: Option<&Path>, root: &Path, on: &dyn Fn() -> bool) -> Option<(String, u64)> {
    let (name, size) = pass(from, None, on)?;
    let dir = dir(root, &name);
    let to = dir.join(&name);
    // 断电会留下空的。
    if fsx::stat(&to).is_ok_and(|s| s.size == size) {
        return Some((name, size));
    }
    fsx::mkdir_p(&dir).ok()?;
    // [`temp`] 起的名字。
    fsx::sweep(&root.join("blobs"));
    let tmp = if let Some(at) = mine { at.to_path_buf() } else { temp(root) };
    // 两遍之间文件改了的，不要。
    let whole = mine.is_some() || matches!(pass(from, Some(fsx::create_new(&tmp).ok()?), on), Some(again) if again.0 == name);
    if whole && std::fs::rename(&tmp, &to).is_ok() {
        return Some((name, size));
    }
    let _ = std::fs::remove_file(&tmp);
    None
}

/// 从头读一遍，交回内容的 SHA-256 和长度；`to` 是抄到哪里。一块一块地走：图多大都只用这一块内存，`on` 说不用了也马上停得下。
#[cold]
#[inline(never)]
fn pass(from: &File, mut to: Option<File>, on: &dyn Fn() -> bool) -> Option<(String, u64)> {
    // 多留的一块放收尾的那几个字节。
    let (mut sum, mut buf, mut size, mut n) = (START, vec![0; (16 << 10) + 64], 0, 0);
    loop {
        if !on() {
            return None;
        }
        let got = fsx::read_some(from, &mut buf[n..16 << 10], size, true, false).ok()?;
        size += got as u64;
        n += got;
        if got > 0 && n < 16 << 10 {
            continue;
        }
        if let Some(to) = &mut to {
            to.write_all(&buf[..n]).ok()?;
        }
        let end = got == 0;
        if end {
            // 收尾：一个 0x80，补 0，最后八个字节是总共多少位。
            buf[n] = 0x80;
            let len = (n + 9).next_multiple_of(64);
            buf[n + 1..len - 8].fill(0);
            buf[len - 8..len].copy_from_slice(&(size * 8).to_be_bytes());
            n = len;
        }
        buf[..n].chunks_exact(64).for_each(|b| mix(&mut sum, b));
        n = 0;
        if end {
            break;
        }
    }
    let mut name = String::new();
    for d in (0..64).map(|i| sum[i / 8] >> (28 - i % 8 * 4) & 15) {
        name.push(char::from(b"0123456789abcdef"[d as usize]));
    }
    Some((name, size))
}

/// SHA-256 从这几个数算起：头 8 个质数平方根的小数部分。
const START: [u32; 8] = [0x6a09e667, 0xbb67ae85, 0x3c6ef372, 0xa54ff53a, 0x510e527f, 0x9b05688c, 0x1f83d9ab, 0x5be0cd19];

/// 头 64 个质数立方根的小数部分。
#[section(".rodata.cold")]
static ROUNDS: [u32; 64] = [
    0x428a2f98, 0x71374491, 0xb5c0fbcf, 0xe9b5dba5, 0x3956c25b, 0x59f111f1, 0x923f82a4, 0xab1c5ed5,
    0xd807aa98, 0x12835b01, 0x243185be, 0x550c7dc3, 0x72be5d74, 0x80deb1fe, 0x9bdc06a7, 0xc19bf174,
    0xe49b69c1, 0xefbe4786, 0x0fc19dc6, 0x240ca1cc, 0x2de92c6f, 0x4a7484aa, 0x5cb0a9dc, 0x76f988da,
    0x983e5152, 0xa831c66d, 0xb00327c8, 0xbf597fc7, 0xc6e00bf3, 0xd5a79147, 0x06ca6351, 0x14292967,
    0x27b70a85, 0x2e1b2138, 0x4d2c6dfc, 0x53380d13, 0x650a7354, 0x766a0abb, 0x81c2c92e, 0x92722c85,
    0xa2bfe8a1, 0xa81a664b, 0xc24b8b70, 0xc76c51a3, 0xd192e819, 0xd6990624, 0xf40e3585, 0x106aa070,
    0x19a4c116, 0x1e376c08, 0x2748774c, 0x34b0bcb5, 0x391c0cb3, 0x4ed8aa4a, 0x5b9cca4f, 0x682e6ff3,
    0x748f82ee, 0x78a5636f, 0x84c87814, 0x8cc70208, 0x90befffa, 0xa4506ceb, 0xbef9a3f7, 0xc67178f2,
];

/// 把 64 个字节搅进去。
#[cold]
#[inline(never)]
fn mix(sum: &mut [u32; 8], block: &[u8]) {
    let turn = |x: u32, [a, b, c]: [u32; 3]| x.rotate_right(a) ^ x.rotate_right(b) ^ x.rotate_right(c);
    let mut w = [0u32; 64];
    let mut v = *sum;
    for i in 0..64 {
        w[i] = if i < 16 {
            u32::from_be_bytes([block[i * 4], block[i * 4 + 1], block[i * 4 + 2], block[i * 4 + 3]])
        } else {
            let (x, y) = (w[i - 15], w[i - 2]);
            let (x, y) = (x.rotate_right(7) ^ x.rotate_right(18) ^ x >> 3, y.rotate_right(17) ^ y.rotate_right(19) ^ y >> 10);
            w[i - 16].wrapping_add(x).wrapping_add(w[i - 7]).wrapping_add(y)
        };
        let [a, b, c, d, e, f, g, h] = v;
        let s = h.wrapping_add(turn(e, [6, 11, 25])).wrapping_add(e & f ^ !e & g).wrapping_add(ROUNDS[i]).wrapping_add(w[i]);
        let t = turn(a, [2, 13, 22]).wrapping_add(a & b ^ a & c ^ b & c);
        v = [s.wrapping_add(t), a, b, c, d.wrapping_add(s), e, f, g];
    }
    for (s, v) in sum.iter_mut().zip(v) {
        *s = s.wrapping_add(v);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testkit::png;

    /// 名字和 `sha256sum` 算的一样，抄出来的和原来的一样：空的，收尾那几个字节放得下、放不下的，几整块的。
    #[test]
    fn the_name_is_the_sha256_of_the_content() {
        let dir = fsx::test_dir("pics-sum");
        for size in [0usize, 1, 55, 56, 63, 64, 119, 120, 16 * 1024 - 9, 16 * 1024 - 8, 16 * 1024 - 1, 16 * 1024, 16 * 1024 + 1, 100_000] {
            let bytes: Vec<u8> = (0..size).map(|i| (i * 31 % 251) as u8).collect();
            let (path, copy) = (dir.join("图😀.png"), dir.join(size.to_string()));
            std::fs::write(&path, &bytes).unwrap();
            let got = pass(&File::open(&path).unwrap(), Some(File::create(&copy).unwrap()), &|| true).unwrap();
            let want = std::process::Command::new("sha256sum").arg(&path).output().unwrap().stdout;
            assert_eq!(got, (String::from_utf8(want[..64].to_vec()).unwrap(), size as u64), "{size}");
            assert!(std::fs::read(&copy).unwrap() == bytes, "{size}");
        }
    }

    /// 两遍里不论停在哪一块，都不留下东西；记下的是存进去的有多长，不是看的时候的。
    #[test]
    fn nothing_is_left_when_nobody_waits_any_more() {
        let dir = fsx::test_dir("pics-stop");
        let path = dir.join("图.png");
        std::fs::write(&path, "结尾是表情😀".repeat(3000)).unwrap();
        let from = File::open(&path).unwrap();
        let left = |sub: &str| std::fs::read_dir(dir.join("blobs").join(sub)).map_or(0, |d| d.count());
        let mut stopped = 0;
        let (name, size) = loop {
            let asked = core::cell::Cell::new(0);
            let on = || asked.replace(asked.get() + 1) < stopped;
            let Some(got) = store(&from, None, &dir, &on) else {
                // 目录可以留下，里面是空的；临时文件直接放在 `blobs` 里。
                let all: Vec<_> = std::fs::read_dir(dir.join("blobs")).into_iter().flatten().map(|e| e.unwrap()).collect();
                assert!(all.iter().all(|e| e.path().is_dir() && left(e.file_name().to_str().unwrap()) == 0), "{stopped}");
                stopped += 1;
                continue;
            };
            break got;
        };
        // 57,000 个字节是四块，加上读到末尾的那一次，一共两遍。
        assert_eq!((stopped, size, left(&name[..2]), left("")), (10, 57_000, 1, 1));

        let image = || Image { blob: String::new(), path: String::new(), mime: "image/png", size: 1, width: 1, height: 1 };
        let kept = keep(image(), from.try_clone().unwrap(), dir.clone());
        disk::wait();
        assert_eq!({ let k = kept.lock().unwrap(); (k.blob.clone(), k.size) }, (name.clone(), size));
        std::fs::remove_dir_all(dir.join("blobs")).unwrap();
        let stuck = disk::tests::stall();
        drop(keep(image(), from, dir.clone()));
        drop(stuck);
        disk::wait();
        assert!(!dir.join("blobs").exists());
    }

    /// `blobs` 下面的文件，从小到大。临时文件直接放在它里面。
    fn kept(data: &Path) -> Vec<String> {
        let mut all = Vec::new();
        for at in std::fs::read_dir(data.join("blobs")).into_iter().flatten().map(|e| e.unwrap().path()) {
            match std::fs::read_dir(&at) {
                Ok(sub) => all.extend(sub.map(|e| e.unwrap().file_name().into_string().unwrap())),
                Err(_) => all.push(format!("临时 {}", at.display())),
            }
        }
        all.sort();
        all
    }

    /// 一张 PNG 截在哪个字节上都认得出没有送完；后面还跟着别的内容的（有的手机这样存截图）是完整的。复制的文件不会只有一截，照收。
    #[test]
    fn half_a_picture_is_not_a_picture() {
        let dir = fsx::test_dir("pics-half");
        let at = dir.join("图");
        std::fs::create_dir_all(dir.join("blobs")).unwrap();
        // 以前被强行结束的进程写了一半的，存下一张的时候清掉。
        fsx::tests::orphan(&dir.join("blobs"), ".1.0");
        let all = [png(3, 2, 99), "😀IEND 后面的".into()].concat();
        for n in 0..=all.len() {
            for mine in [true, false] {
                std::fs::write(&at, &all[..n]).unwrap();
                let got = take(&mut File::open(&at).unwrap(), &at, mine, (5, 2000), &dir, &|| true);
                let want = n >= if mine { 99 } else { 24 };
                assert_eq!(matches!(got, Picture::Kept(_)), want, "{n} {mine}");
                assert!(want || matches!(got, Picture::Unknown), "{n} {mine}");
            }
        }
        // 写着的长度比文件还长、一段接一段都是空的，都走得完。
        for rest in [&b"\xff\xff\xff\xffIDAT"[..], &[0; 1200]] {
            std::fs::write(&at, [&all[..33], rest].concat()).unwrap();
            assert!(matches!(take(&mut File::open(&at).unwrap(), &at, true, (5, 2000), &dir, &|| true), Picture::Unknown));
        }
        assert!(!kept(&dir).iter().any(|name| name.starts_with("临时")), "{:?}", kept(&dir));
    }

    /// 编号接在会话里的、还没有说出去的后面。别的程序起的名字没有编号，一张算一个；没有图的不读日志。
    #[test]
    fn a_new_image_is_numbered_after_every_other() {
        let dir = fsx::test_dir("pics-last");
        let path = dir.join("log.jsonl");
        let said = |names: &[&str]| format!("[{}]", names.iter().map(|n| format!(r#"{{"name":"{n}","path":"/甲"}}"#)).collect::<Vec<_>>().join(","));
        let user = |names: &[&str], text: &str| format!(r#"{{"k":"user","text":"{text}","images":{}}}"#, said(names));
        let tool = r#"{"k":"tool","id":"a","name":"view","ok":true,"output":"","images":[{"name":"图片 99","path":"/甲"}]}"#.to_owned();
        let long = "很长的一句😀".repeat(3000);
        let plain = r#"{"k":"user","text":"没有图的"}"#.to_owned();
        for (rows, held, want) in [
            (vec![], vec![], 0),
            (vec![plain.clone(), tool.clone()], vec![], 0),
            (vec![user(&["图片 1", "图片 2"], &long), plain.clone(), user(&["图片 7"], "甲"), user(&["图片 3"], "乙"), tool.clone()], vec![], 7),
            (vec![user(&["图片 1"], "甲"), user(&["图片 2"], "乙")], vec!["图片 12", "图片 4"], 12),
            (vec![user(&["截图", "照片"], "甲"), plain], vec!["image 1"], 2),
            // 正在编辑的那一句，日志里、框里各有一份。
            (vec![user(&["图片 1"], "甲"), user(&["图片 2"], "乙")], vec!["图片 2"], 2),
            (vec!["坏了的".into(), user(&["图片 2"], &long)], vec!["图片 999999999999999999999"], 2),
        ] {
            std::fs::write(&path, rows.iter().map(|r| r.clone() + "\n").collect::<String>()).unwrap();
            let log = Log::open(&path, &mut super::super::Enc::meter(false)).unwrap();
            let some = log.only(|e| pictured(e, log::USER));
            assert_eq!(last(Some(&some), &["[]".into(), said(&held)]), want, "{rows:?}");
            assert_eq!(some.len(), 2 * rows.iter().filter(|r| r.contains(r#""user""#) && r.contains("images")).count());
        }
    }
}
