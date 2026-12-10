//! 收件目录里的一封（同旧程序 `peers/letter.rs`）：一封一个 JSON 文件，放在收的那个会话目录的 `inbox/` 里。
//!
//! 发（[`post`]）：先在收件目录里写一个 `.` 开头的临时文件，写完再改名成 `<编号>.json`（同一个文件系统里改名是原子的，读的一方
//! 要么看不到，要么看到整封）。名字是毫秒时间在前、同一个进程里接着数的（`next_name`），照文件名排就是照到的先后。不同步到盘。改好名再敲对方的
//! 门铃（[`super::bell::ring`]）：敲不响的不算没送到，信已经在盘上了。
//!
//! 读（[`scan`]）：只看不是 `.` 开头的，照文件名排。读不懂、太大的挪进旁边的 `inbox.bad/`，不弄坏会话。

use std::fs;
use std::io::{self, Read, Write};
use std::path::{Path, PathBuf};

use lm2_json::{Reader, Writer};

/// 会话目录里的收件目录。
pub const INBOX: &str = "inbox";
/// 读不懂的挪进这一个（收件目录旁边）。
const BAD: &str = "inbox.bad";
/// 一封最多多大：一句话最多 10 万个字，JSON 里转义了也放得下。
const MAX_BYTES: u64 = 2 << 20;

/// 一封：发来的话、「空了告诉我」的登记、空了的通知、关了的通知、请放手、人从命令行说的一句。`from` 是发它的会话（请放手、
/// 人说的一句写收的这个会话自己）。
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Letter {
    /// 发来的话：`send_message` 的第 `call` 次调用。
    Message {
        from: String,
        call: String,
        text: String,
    },
    /// `from` 等这个会话空下来，从 `since`（Unix 毫秒）算起。
    Watch { from: String, since: i64 },
    /// `from` 空下来了：`since` 是那次登记的起算时刻，`status` 是它最近一轮最后一条有字的回答的第一行。
    Idle {
        from: String,
        since: i64,
        status: Option<String>,
    },
    /// `from` 没等到空下来就关了。
    Closed { from: String, since: i64 },
    /// 别的窗口要接着开这个会话（阶段 3 P5）：请拿着它的放手。`at` 是发的那一刻（Unix 毫秒）。
    Handover { from: String, at: i64 },
    /// 人从命令行对这个开着的会话说的一句（阶段 3 P4，`ask -s`）：`id` 是这一句的编号。
    Say {
        from: String,
        id: String,
        text: String,
    },
}

impl Letter {
    fn write(&self, w: &mut Writer<'_>) -> io::Result<()> {
        w.begin_object()?;
        let (kind, from) = match self {
            Letter::Message { from, .. } => ("message", from),
            Letter::Watch { from, .. } => ("watch", from),
            Letter::Idle { from, .. } => ("idle", from),
            Letter::Closed { from, .. } => ("closed", from),
            Letter::Handover { from, .. } => ("handover", from),
            Letter::Say { from, .. } => ("say", from),
        };
        w.key("kind")?;
        w.string(kind)?;
        w.key("from")?;
        w.string(from)?;
        match self {
            Letter::Message { call, text, .. } => {
                w.key("call")?;
                w.string(call)?;
                w.key("text")?;
                w.string(text)?;
            }
            Letter::Watch { since, .. } | Letter::Closed { since, .. } => {
                w.key("since")?;
                w.i64(*since)?;
            }
            Letter::Idle { since, status, .. } => {
                w.key("since")?;
                w.i64(*since)?;
                if let Some(status) = status {
                    w.key("status")?;
                    w.string(status)?;
                }
            }
            Letter::Handover { at, .. } => {
                w.key("at")?;
                w.i64(*at)?;
            }
            Letter::Say { id, text, .. } => {
                w.key("id")?;
                w.string(id)?;
                w.key("text")?;
                w.string(text)?;
            }
        }
        w.end_object()
    }

    fn parse(bytes: &[u8]) -> Option<Letter> {
        let mut src = bytes;
        let mut r = Reader::new(&mut src);
        let (mut kind, mut from, mut call, mut text, mut id) = (
            String::new(),
            String::new(),
            String::new(),
            String::new(),
            String::new(),
        );
        let (mut since, mut at, mut status) = (0i64, 0i64, None);
        r.object(&mut |k, r| match k {
            "kind" => r.string_into(&mut kind),
            "from" => r.string_into(&mut from),
            "call" => r.string_into(&mut call),
            "text" => r.string_into(&mut text),
            "id" => r.string_into(&mut id),
            "since" => r.i64().map(|v| since = v),
            "at" => r.i64().map(|v| at = v),
            "status" => r.string().map(|s| status = Some(s)),
            _ => r.skip(),
        })
        .ok()?;
        r.finish().ok()?;
        if from.is_empty() {
            return None;
        }
        Some(match kind.as_str() {
            "message" => Letter::Message { from, call, text },
            "watch" => Letter::Watch { from, since },
            "idle" => Letter::Idle {
                from,
                since,
                status,
            },
            "closed" => Letter::Closed { from, since },
            "handover" => Letter::Handover { from, at },
            "say" => Letter::Say { from, id, text },
            _ => return None,
        })
    }
}

/// 把 `letter` 放进会话目录 `dir`（收的那个会话的）的收件目录，放好了敲它的门铃。收件目录没有的建（只建这一层：会话目录不在了的
/// 交回 `NotFound`）。交回信的文件名。
pub fn post(dir: &Path, letter: &Letter) -> io::Result<String> {
    let inbox = dir.join(INBOX);
    match crate::private::dir(&inbox) {
        Err(e) if e.kind() != io::ErrorKind::AlreadyExists => return Err(e),
        _ => {}
    }
    let mut body = Vec::new();
    letter.write(&mut Writer::new(&mut body))?;
    let name = format!("{}.json", next_name());
    let tmp = inbox.join(format!(".{name}.tmp"));
    let written = crate::private::create(&tmp).and_then(|mut f| f.write_all(&body));
    if let Err(e) = written.and_then(|()| fs::rename(&tmp, inbox.join(&name))) {
        let _ = fs::remove_file(&tmp);
        return Err(e);
    }
    super::bell::ring(dir);
    Ok(name)
}

/// 一封的文件名：毫秒时刻在前，同一个进程里同一毫秒照先后（同旧程序的 UUIDv7 那一段的用意），后面接进程号免得撞。
fn next_name() -> String {
    use std::sync::atomic::{AtomicU64, Ordering};
    static SEQ: AtomicU64 = AtomicU64::new(0);
    let n = SEQ.fetch_add(1, Ordering::SeqCst);
    format!(
        "{:016x}-{n:08x}-{}",
        crate::store::now_ms(),
        std::process::id()
    )
}

/// 收件目录里还没读的，照文件名排：文件名和它的路径。没有收件目录的是空的。
pub fn scan(dir: &Path) -> Vec<(String, PathBuf)> {
    let Ok(entries) = fs::read_dir(dir.join(INBOX)) else {
        return Vec::new();
    };
    let mut found: Vec<(String, PathBuf)> = entries
        .flatten()
        .filter_map(|e| {
            let name = e.file_name().to_string_lossy().into_owned();
            (!name.starts_with('.') && name.ends_with(".json")).then(|| (name, e.path()))
        })
        .collect();
    found.sort();
    found
}

/// 临时文件多久没动算发的一方写到一半被杀留下的（同旧程序 `STALE_TEMP`）：写一封只要几毫秒，10 分钟没改名的不会再改名了。
const STALE_TEMP: std::time::Duration = std::time::Duration::from_secs(600);

/// 删掉收件目录里修改时刻在 10 分钟以前的 `.` 开头的临时文件（同旧程序 `letter::sweep`，C-205）：发的一方写到一半被杀留下的。
/// 新的不动（可能有人正在写）；不是普通文件的、读不出修改时刻的、删不掉的跳过。会话打开、头一遍扫收件目录时调。
pub fn sweep(dir: &Path) {
    let Ok(entries) = fs::read_dir(dir.join(INBOX)) else {
        return;
    };
    let Some(before) = std::time::SystemTime::now().checked_sub(STALE_TEMP) else {
        return;
    };
    for entry in entries.flatten() {
        let stale = entry.file_name().as_encoded_bytes().starts_with(b".")
            && entry
                .metadata()
                .is_ok_and(|m| m.is_file() && m.modified().is_ok_and(|at| at < before));
        if stale {
            let _ = fs::remove_file(entry.path());
        }
    }
}

/// 读一封：读不懂、太大的挪进 `inbox.bad/`，交回 `None`；一时读不了的（被删了）也是 `None`。
pub fn read(dir: &Path, path: &Path) -> Option<Letter> {
    let mut bytes = Vec::new();
    let file = fs::File::open(path).ok()?;
    file.take(MAX_BYTES + 1).read_to_end(&mut bytes).ok()?;
    let letter = (bytes.len() as u64 <= MAX_BYTES)
        .then(|| Letter::parse(&bytes))
        .flatten();
    if letter.is_none() {
        let bad = dir.join(BAD);
        let _ = crate::private::dirs(&bad);
        if let Some(name) = path.file_name() {
            let _ = fs::rename(path, bad.join(name));
        }
    }
    letter
}
