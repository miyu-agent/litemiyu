//! 服务交来的一次调用的结果，换成给模型看的字：写法照旧版，只有图片不同：它直接交给模型，这里的命令只印得出字，存成文件，由模型用 `view` 看。
//! 这是外来的数据，控制字符去掉，太长的截掉。
use std::io::Write;
use std::path::Path;

use super::book::text;
use super::clean;
use crate::base::fmt::{self, Arg::{N, S}, fill};
use crate::base::json::Raw;
use crate::base::split::lean;
use crate::base::fsx;
use crate::core::image_type;

/// 文字至多留多少个字。
const MOST: usize = 100_000;

/// 不给看的一段：是什么、多少个字节，`data` 是 base64。
#[cold]
fn hidden(mime: &str, data: &str) -> String {
    let mime = if mime.is_empty() { "application/octet-stream" } else { mime };
    fill("[%, % bytes, not shown]", &[S(mime), N((data.trim_end_matches('=').len() * 3 / 4) as u64)])
}

/// 图片 `bytes` 存成会话的目录 `dir` 里 `attachments/<server>-<时刻>` 的一个文件：删会话时一起删。交回在哪里，存不成的是为什么。
#[lean]
fn save(dir: &Path, server: &str, kind: &str, bytes: &[u8]) -> Result<String, String> {
    let said = #[cold] |e: std::io::Error| fsx::strerror(e.raw_os_error().unwrap_or(0));
    let at = dir.join("attachments");
    // 会话已经删了的，不替它把目录建回来。
    fsx::stat(dir).and_then(#[cold] |_| fsx::mkdir_p(&at)).map_err(said)?;
    let mut n = fmt::now_ms();
    loop {
        let path = at.join(fill("%-%.%", &[S(server), N(n), S(kind)]));
        match fsx::create_new(&path) {
            Ok(mut f) => {
                if let Err(e) = f.write_all(bytes) {
                    let _ = std::fs::remove_file(&path);
                    return Err(said(e));
                }
                return Ok(path.to_string_lossy().into_owned());
            }
            // 同一毫秒里的另一张。
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => n += 1,
            Err(e) => return Err(said(e)),
        }
    }
}

/// `result` 写成的字，和它算不算出错；里面的图片存进会话的目录 `dir`。
#[lean]
pub fn show(result: Raw, dir: &Path, server: &str) -> (String, bool) {
    let (mut out, mut worded, mut seen) = (String::new(), false, Vec::new());
    // 照内容认是不是图片，不看它自己说的：`view` 也是照内容认的。
    let mut blob = #[cold] |mime: &str, data: &str| {
        let Some((bytes, kind)) = fmt::unbase64(data).and_then(#[cold] |b| image_type(&b).map(#[cold] |k| (b, k))) else { return hidden(mime, data) };
        let line = match save(dir, server, &kind[6..], &bytes) {
            Ok(path) => fill("[%, % bytes, saved to %. Use view to see it]", &[S(kind), N(bytes.len() as u64), S(&path)]),
            Err(why) => return fill("[%, % bytes, could not be saved: %]", &[S(kind), N(bytes.len() as u64), S(&why)]),
        };
        seen.push(clean(&line));
        line
    };
    let mut add = #[cold] |piece: &str| {
        if !piece.is_empty() {
            let sep = if out.is_empty() || out.ends_with('\n') { "" } else { "\n" };
            fmt::put(&mut out, &[sep, piece]);
        }
    };
    result.child("content").unwrap_or(Raw("[]")).each(&mut #[cold] |one| {
        let of = #[cold] |v: Raw, key: &str| text(v.child(key));
        let piece = match &*of(one, "type") {
            "text" => {
                worded = true;
                of(one, "text")
            }
            "image" | "audio" => blob(&of(one, "mimeType"), &of(one, "data")),
            "resource_link" => match of(one, "name") {
                name if name.is_empty() => of(one, "uri"),
                name => fill("[%](%)", &[S(&name), S(&of(one, "uri"))]),
            },
            "resource" => {
                let r = one.child("resource").unwrap_or(Raw("{}"));
                worded |= r.child("text").is_some();
                match (r.child("text"), r.child("blob")) {
                    (Some(_), _) => of(r, "text"),
                    (_, Some(_)) => blob(&of(r, "mimeType"), &of(r, "blob")),
                    _ => of(r, "uri"),
                }
            }
            _ => one.0.into(),
        };
        add(&piece);
    });
    if let Some(v) = result.child("structuredContent").filter(#[cold] |v| !worded && v.0 != "null") {
        add(v.0);
    }
    let mut out = clean(&out);
    if let Some((at, _)) = out.char_indices().nth(MOST) {
        let cut = out[at..].chars().count();
        out.truncate(at);
        out += &fill("\n[% more characters were cut]", &[N(cut as u64)]);
        // 图片在哪里不能一起省略了。
        for line in seen.iter().filter(#[cold] |l| !out.contains(&***l)).map(#[cold] |l| l.as_str()).collect::<Vec<_>>() {
            out += &["\n", line].concat();
        }
    }
    if out.is_empty() {
        out.push_str("(no output)");
    }
    (out, result.child("isError").is_some_and(#[cold] |v| v.0 == "true"))
}
