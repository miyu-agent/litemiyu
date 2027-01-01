//! `view`：看文本文件（带行号的一页）、目录、图片。文件边读边数行，只留要交回的那一页。

use crate::base::split::lean;
use std::fs::File;
use std::io::{BufReader, Read, Seek, SeekFrom};
use std::path::Path;

use crate::base::json::{self, Raw};
use crate::base::{fmt, fsx, sys};

use super::super::opt;
use super::{Arg::*, Ctx, Done, Image, Outcome, bad_args, failed, fill, got, need_str, say};

const SNIFF: usize = 8 * 1024;

/// 一次最多给模型看多少字节。
fn room() -> usize {
    opt::VIEW_KB.get() as usize * 1024
}

/// 图给了看不了图的模型。
#[cold]
pub fn refused() -> Done {
    Done { ok: false, output: say(&["This model cannot take this kind of file."]), image: None }
}

fn ok(output: String) -> Outcome {
    Outcome::Done(Done { ok: true, output, image: None })
}

fn n(v: u64) -> String {
    let mut s = String::new();
    fmt::num(v, &mut s);
    s
}

pub fn run(args: Raw, ctx: &Ctx) -> Outcome {
    let most = opt::VIEW_LINES.get() as u64;
    let (mut offset, mut limit, mut bad, mut found) = (1u64, most, None, None);
    args.fields(&mut |k, v| {
        if matches!(k, "path" | "file_path" | "filePath") {
            found = Some(v);
        }
        if !matches!(k, "offset" | "limit") || v.is_null() {
            return;
        }
        // 负数、0 当没写。
        let val = match v.as_u64() {
            Some(x) => x,
            None if v.0.starts_with('-') && fmt::parse_u64(&v.0[1..]).is_some() => 0,
            None => {
                bad = Some((k, got(v)));
                return;
            }
        };
        if val == 0 {
            return;
        }
        if k == "offset" { offset = val } else { limit = val.min(most) }
    });
    let mut path = String::new();
    match need_str(found, "path") {
        Ok(raw) => json::unescape(raw, &mut path),
        Err(e) => return e,
    }
    if let Some((k, g)) = bad {
        return bad_args(&["`", k, "` takes an integer; got ", &g]);
    }
    let real = fsx::resolve(ctx.cwd, &path, ctx.env);
    // macOS 没有 `/proc`，连看它是什么都不行。
    if fsx::SEALS && !real.exists() && let Some(file) = fsx::held(&real) {
        return kept(&path, file, offset, limit);
    }
    let md = match std::fs::metadata(&real) {
        Ok(md) => md,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return missing(&path, &real),
        Err(e) => return read_failed(&path, &e),
    };
    if md.is_dir() {
        return list(&path, &real, offset, limit);
    }
    if !md.is_file() {
        return failed(say(&["\"", &path, "\" is not a regular file or a directory."]));
    }
    let mut file = match File::open(&real) {
        Ok(f) => f,
        Err(e) if fsx::SEALS => return fsx::held(&real).map_or_else(|| read_failed(&path, &e), |file| kept(&path, file, offset, limit)),
        Err(e) => return read_failed(&path, &e),
    };
    let mut sniff = vec![0u8; SNIFF];
    let mut got_n = 0;
    while got_n < SNIFF {
        match file.read(&mut sniff[got_n..]) {
            Ok(0) => break,
            Ok(k) => got_n += k,
            Err(e) => return read_failed(&path, &e),
        }
    }
    sniff.truncate(got_n);
    // 先看头两个字节：多半不是图，不为它载入少用的一片。
    if matches!(sniff.get(..2), Some(b"\x89P" | b"\xFF\xD8" | b"GI" | b"RI"))
        && let Some(mime) = image_type(&sniff)
    {
        if !ctx.vision {
            return Outcome::Done(refused());
        }
        return image(&path, &real, mime, md.len(), &sniff, file);
    }
    // UTF-16 的文件本单不解：它们有 NUL，照二进制报。
    if sniff.contains(&0) {
        return failed(say(&["\"", &path, "\" is a binary file."]));
    }
    match page(&sniff, &mut file, offset, limit) {
        Ok(text) => ok(text),
        Err(e) => read_failed(&path, &e),
    }
}

/// 只在内存里、照路径开不了的（[`fsx::held`]）：会话的日志、一条命令的输出。按位置读，写它的那一头还在用读写的位置。
#[lean]
fn kept(path: &str, file: File, offset: u64, limit: u64) -> Outcome {
    let (mut file, mut sniff) = (fsx::ByPlace(file, 0), Vec::new());
    let read = file.by_ref().take(SNIFF as u64).read_to_end(&mut sniff);
    if sniff.contains(&0) {
        return failed(say(&["\"", path, "\" is a binary file."]));
    }
    read.and_then(|_| page(&sniff, &mut file, offset, limit)).map_or_else(|e| read_failed(path, &e), ok)
}

#[cold]
#[inline(never)]
fn read_failed(path: &str, e: &std::io::Error) -> Outcome {
    let text = fsx::strerror(e.raw_os_error().unwrap_or(sys::EIO));
    failed(say(&["Could not read \"", path, "\": ", &text, "."]))
}

/// 一行攒到这里：最多留 `most` 个字，多的只记有没有。
struct Line {
    most: usize,
    bytes: Vec<u8>,
    chars: usize,
    cut: bool,
}

impl Line {
    fn push(&mut self, piece: &[u8]) {
        for &b in piece {
            if b & 0xC0 != 0x80 {
                if self.chars == self.most {
                    self.cut = true;
                }
                self.chars += 1;
            }
            if !self.cut {
                self.bytes.push(b);
            }
        }
    }
}

/// 一页的状态：边读边数行，只攒落在这一页里的行。
struct Pager {
    out: String,
    offset: u64,
    limit: u64,
    total: u64,
    to: u64,
    full: bool,
    pending: bool,
    line: Line,
}

impl Pager {
    fn wanted(&self, number: u64) -> bool {
        number >= self.offset && number < self.offset.saturating_add(self.limit) && !self.full
    }

    /// 一行收全了（行号是 `self.total`）。
    fn emit(&mut self) {
        if self.wanted(self.total) {
            let mut bytes = &self.line.bytes[..];
            if !self.line.cut {
                bytes = bytes.strip_suffix(b"\r").unwrap_or(bytes);
            }
            let text = String::from_utf8_lossy(bytes);
            let num = n(self.total);
            // 加上这一行就放不下的停在这里（至少给一行）。
            if !self.out.is_empty() && self.out.len() + num.len() + text.len() + 5 > room() {
                self.full = true;
            } else {
                self.out.push_str(&num);
                self.out.push('\t');
                self.out.push_str(&text);
                if self.line.cut {
                    self.out.push('…');
                }
                self.out.push('\n');
                self.to = self.total;
            }
        }
        self.line.bytes.clear();
        self.line.chars = 0;
        self.line.cut = false;
        self.pending = false;
    }

    fn feed(&mut self, mut rest: &[u8]) {
        while let Some(p) = rest.iter().position(|&b| b == b'\n') {
            self.total += 1;
            if self.wanted(self.total) {
                self.line.push(&rest[..p]);
            }
            self.emit();
            rest = &rest[p + 1..];
        }
        if !rest.is_empty() {
            self.pending = true;
            if self.wanted(self.total + 1) {
                self.line.push(rest);
            }
        }
    }
}

/// 文本文件的一页：`行号\t原文\n`，没读到末尾的接一句「下一页从哪起」。
/// 不许内联：8 kB 的缓冲会算进每次调用工具都走的那个函数，跑一条命令也要多占这么多栈。
#[inline(never)]
fn page(first: &[u8], file: &mut impl Read, offset: u64, limit: u64) -> std::io::Result<String> {
    let mut p = Pager { out: String::new(), offset, limit, total: 0, to: 0, full: false, pending: false, line: Line { most: opt::VIEW_LINE_CHARS.get() as usize, bytes: Vec::new(), chars: 0, cut: false } };
    p.feed(first.strip_prefix(b"\xEF\xBB\xBF").unwrap_or(first));
    if first.len() == SNIFF {
        let mut buf = [0u8; 8192];
        loop {
            let got = file.read(&mut buf)?;
            if got == 0 {
                break;
            }
            p.feed(&buf[..got]);
        }
    }
    if p.pending {
        p.total += 1;
        p.emit();
    }
    let (total, to) = (p.total, p.to);
    let mut out = p.out;
    if total == 0 {
        return Ok(say(&["(It is empty.)"]));
    }
    if offset > total {
        return Ok(say(&["(offset ", &n(offset), " is past the file's ", &n(total), " lines.)"]));
    }
    if to < total {
        out.push_str(&say(&["(Lines ", &n(offset), "-", &n(to), " of ", &n(total), ". Next: offset=", &n(to + 1), ".)"]));
    }
    Ok(out)
}

/// 看的是目录。AI 多半用 `ls`。
#[lean]
fn list(path: &str, real: &Path, offset: u64, limit: u64) -> Outcome {
    let rd = match std::fs::read_dir(real) {
        Ok(rd) => rd,
        Err(e) => return read_failed(path, &e),
    };
    // 只留排在要交回的那一页末尾之前的名字（一个大顶堆，多了就丢掉最大的）：目录再大，存的也就是这么多。
    let keep = (offset - 1).saturating_add(limit) as usize;
    let mut names = std::collections::BinaryHeap::new();
    let mut total = 0u64;
    for entry in rd.flatten() {
        let mut name = entry.file_name().to_string_lossy().into_owned();
        if entry.file_type().is_ok_and(|t| t.is_dir()) {
            name.push('/');
        }
        total += 1;
        names.push(name);
        if names.len() > keep {
            names.pop();
        }
    }
    let names = names.into_sorted_vec();
    if total == 0 {
        return ok(say(&["(It is empty.)"]));
    }
    if offset > total {
        return ok(say(&["(offset ", &n(offset), " is past the directory's ", &n(total), " entries.)"]));
    }
    let mut out = String::new();
    let mut to = offset - 1;
    for name in names.iter().skip(offset as usize - 1).take(limit as usize) {
        if !out.is_empty() && out.len() + name.len() + 1 > room() {
            break;
        }
        out.push_str(name);
        out.push('\n');
        to += 1;
    }
    if to < total {
        out.push_str(&say(&["(Entries ", &n(offset), "-", &n(to), " of ", &n(total), ". Next: offset=", &n(to + 1), ".)"]));
    }
    ok(out)
}

fn missing(path: &str, real: &Path) -> Outcome {
    let mut out = say(&["There is no file or directory at \"", path, "\"."]);
    let name = real.file_name().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default();
    let len = name.chars().count();
    if (4..=128).contains(&len) {
        if let Some(rd) = real.parent().and_then(|p| std::fs::read_dir(p).ok()) {
            let mut close: Vec<(usize, String)> = Vec::new();
            for entry in rd.flatten() {
                let other = entry.file_name().to_string_lossy().into_owned();
                let d = fmt::near(&name, &other);
                if d <= 2 {
                    // 只要最近的三个：按位置插进去，不为它带进来一套排序，也不把一个大目录里像的全留着。
                    let one = (d, other);
                    close.insert(close.partition_point(|c| *c < one), one);
                    close.truncate(3);
                }
            }
            // 提示里的路径照模型给的写法，只换最后一段。
            let stem = &path[..path.len() - path.rsplit('/').next().map_or(0, str::len)];
            for (_, other) in &close {
                out.push_str(&say(&["Did you mean \"", stem, other, "\"?"]));
            }
        }
    }
    failed(out)
}

/// 照文件开头认是哪一种图；不认得的是 `None`。
#[cold]
#[inline(never)]
pub fn image_type(head: &[u8]) -> Option<&'static str> {
    if head.starts_with(b"\x89PNG\r\n\x1a\n") {
        Some("image/png")
    } else if head.starts_with(b"\xFF\xD8\xFF") {
        Some("image/jpeg")
    } else if head.starts_with(b"GIF87a") || head.starts_with(b"GIF89a") {
        Some("image/gif")
    } else if head.len() >= 12 && &head[..4] == b"RIFF" && &head[8..12] == b"WEBP" {
        Some("image/webp")
    } else {
        None
    }
}

fn be(b: &[u8]) -> u32 {
    b.iter().fold(0, |n, &x| n << 8 | x as u32)
}

fn le(b: &[u8]) -> u32 {
    b.iter().rev().fold(0, |n, &x| n << 8 | x as u32)
}

/// 从文件头量宽高；量不出是 `None`。JPEG 要往后找 SOF 段，头里没有的接着读文件。
#[cold]
#[inline(never)]
pub fn dimensions(mime: &str, head: &[u8], file: &mut File) -> Option<(u32, u32)> {
    match mime {
        "image/png" => (head.len() >= 24).then(|| (be(&head[16..20]), be(&head[20..24]))),
        "image/gif" => (head.len() >= 10).then(|| (le(&head[6..8]), le(&head[8..10]))),
        "image/webp" => {
            let h = head.get(12..30)?;
            match &h[..4] {
                b"VP8X" => Some((le(&h[12..15]) + 1, le(&h[15..18]) + 1)),
                b"VP8L" => {
                    let bits = le(&h[9..13]);
                    Some(((bits & 0x3FFF) + 1, (bits >> 14 & 0x3FFF) + 1))
                }
                b"VP8 " => Some((le(&h[14..16]) & 0x3FFF, le(&h[16..18]) & 0x3FFF)),
                _ => None,
            }
        }
        _ => {
            // JPEG：一段段跳，最多看前 1 MiB。每一段只看开头的 9 个字节，中间的内容（EXIF、色彩配置可以有几百 kB）跳过去；
            // 一次读一块，故意写满一两个字节一段的也不会一段读一次盘。
            file.seek(SeekFrom::Start(2)).ok()?;
            let (mut file, mut at, mut seg) = (BufReader::with_capacity(4096, file), 2, [0u8; 9]);
            while at < 1024 * 1024 {
                file.read_exact(&mut seg).ok()?;
                let n = match seg[1] {
                    _ if seg[0] != 0xFF => return None,
                    0xFF => 1,
                    0xD0..=0xD9 | 0x01 => 2,
                    0xC0..=0xC3 | 0xC5..=0xC7 | 0xC9..=0xCB | 0xCD..=0xCF => return Some((be(&seg[7..9]), be(&seg[5..7]))),
                    _ => 2 + be(&seg[2..4]) as i64,
                };
                file.seek_relative(n - 9).ok()?;
                at += n;
            }
            None
        }
    }
}

#[cold]
#[inline(never)]
fn image(path: &str, real: &Path, mime: &'static str, size: u64, head: &[u8], mut file: File) -> Outcome {
    let (mb, side) = (opt::IMAGE_MAX_MB.get() as u64, opt::IMAGE_MAX_SIDE.get());
    if size > mb << 20 {
        // 一位小数的 MiB。
        let tenths = (size * 10 + 512 * 1024) / (1024 * 1024);
        return failed(fill("\"%\" is %.% MiB, over the % MiB image limit.\n", &[S(path), N(tenths / 10), N(tenths % 10), N(mb)]));
    }
    let Some((w, h)) = dimensions(mime, head, &mut file) else {
        return failed(say(&["\"", path, "\" is a binary file."]));
    };
    if w.max(h) > side {
        return failed(fill("\"%\" is %×% pixels, over the %-pixel image side limit.\n", &[S(path), N(w as u64), N(h as u64), N(side as u64)]));
    }
    let abs = std::fs::canonicalize(real).unwrap_or_else(|_| real.to_path_buf());
    Outcome::Picture(Box::new((Image { blob: String::new(), path: abs.to_string_lossy().into_owned(), mime, size, width: w, height: h }, file)))
}
