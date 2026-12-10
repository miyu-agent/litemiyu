//! 窗口之间的门铃（同旧程序 `peers/bell.rs`，LM-4）：开着的窗口绑一个 Unix 数据报套接字，发的一方把信改名进它的收件目录以后往
//! 这里敲一个字节，叫醒它去扫收件目录。信照旧只走文件，门铃只是叫醒：敲不响的（对方没开着、套接字被删了）信也落了盘，收的一方
//! 下次打开先读（绑上门铃的不定时扫，2026-12-03 PL-1；绑不上的每 5 秒扫，见 `listen.rs`）。只用标准库的 `UnixDatagram`。
//!
//! 放在哪：`$XDG_RUNTIME_DIR/litemiyu-<名字>.sock`（这个目录要是自己的、别人没有任何权限）；不合用的放临时目录下自己的目录
//! `litemiyu-<uid>/<名字>.sock`（建、核对同 shell 集成，[`super::spot::folder`]：0700、不跟链接地打开、属主是自己、别人没有权限）；
//! 两处都不合用（连地址太长，[`super::spot::MAX_PATH`]）的不绑，这个窗口只靠每 5 秒扫一次收件目录，信照样收得到，只是慢一点，
//! 不提示。名字是会话目录规整以后的路径算的 16 位十六进制（[`super::spot::hex`]；和旧程序一样两边算出一样的；旧程序用 SHA-256，
//! 这里用 FNV-1a，只要收发两边是同一个程序）。
//!
//! 绑（[`bind`]，开会话拿到锁以后）：地址上已经有文件的是上次崩溃留下的：连得上的是有人在听（不动它、这一处不用），连不上的删掉
//! 重绑；绑好改成 0600。放（[`Bound`] 放下时）删掉套接字文件（核对还是自己绑的那一个）。
//!
//! 别的窗口被杀掉留下的（同旧程序 LM-14，2026-11-28 帮手九十二补，C-202）：绑门铃时顺手看两处目录里别的门铃，名字严格照门铃的写法、
//! 是套接字、属主是自己、连上去被拒（没人在听）的删掉，一次最多看 [`SWEEP`] 个；删会话时（[`forget`]）删掉它没人听的门铃。

use std::fs;
use std::os::unix::fs::{FileTypeExt, MetadataExt, PermissionsExt};
use std::os::unix::net::UnixDatagram;
use std::path::{Path, PathBuf};

use super::spot::{self, euid, runtime};

/// 绑门铃时顺手清旧门铃，一次最多看几个（同旧程序 `SWEEP`）。
const SWEEP: usize = 64;

/// 绑上了的门铃：套接字、绑在哪、那个文件的设备号和 inode（放下时核对）。
pub struct Bound {
    pub socket: UnixDatagram,
    path: PathBuf,
    dev: u64,
    ino: u64,
}

impl Bound {
    /// 连在这个门铃上的一头（不阻塞）：连的是套接字本身，门铃的文件后来被删了也敲得响。连不上的是 `None`。
    pub fn knocker(&self) -> Option<UnixDatagram> {
        let socket = UnixDatagram::unbound().ok()?;
        socket.connect(&self.path).ok()?;
        socket.set_nonblocking(true).ok()?;
        Some(socket)
    }
}

impl Drop for Bound {
    fn drop(&mut self) {
        if let Ok(meta) = fs::symlink_metadata(&self.path)
            && meta.dev() == self.dev
            && meta.ino() == self.ino
        {
            let _ = fs::remove_file(&self.path);
        }
    }
}

/// 会话目录 `dir` 的门铃名字：规整以后的整条路径的 16 位十六进制（[`spot::hex`]）。
fn name(dir: &Path) -> String {
    let path = fs::canonicalize(dir).unwrap_or_else(|_| dir.to_path_buf());
    spot::hex(path.as_os_str().as_encoded_bytes())
}

/// 临时目录下自己的那一处目录。
fn own(uid: u32) -> PathBuf {
    std::env::temp_dir().join(format!("litemiyu-{uid}"))
}

/// 门铃可以放的两处（照先后）。
pub(super) fn spots(dir: &Path) -> Vec<PathBuf> {
    let uid = euid();
    let name = name(dir);
    let mut out = Vec::new();
    if let Some(run) = runtime(uid) {
        out.push(run.join(format!("litemiyu-{name}.sock")));
    }
    out.push(own(uid).join(format!("{name}.sock")));
    out.retain(|p| spot::fits(p));
    out
}

/// 照会话目录 `dir` 绑门铃：两处里第一处合用的；都不合用的是 `None`。绑完顺手清别的窗口崩溃留下的（[`sweep`]）。
pub fn bind(dir: &Path) -> Option<Bound> {
    let bound = take(dir);
    sweep(bound.as_ref().map(|b| b.path.as_path()));
    bound
}

fn take(dir: &Path) -> Option<Bound> {
    let uid = euid();
    for path in spots(dir) {
        let Some(parent) = path.parent() else {
            continue;
        };
        // 临时目录下的那一处：建、核对照 [`spot::folder`]（0700、不跟链接、属主是自己、别人没有权限）；运行时目录 [`runtime`] 查过。
        if parent == own(uid) && spot::folder(&std::env::temp_dir(), uid, true).is_err() {
            continue;
        }
        if fs::symlink_metadata(&path).is_ok() {
            if UnixDatagram::unbound()
                .and_then(|s| s.connect(&path))
                .is_ok()
            {
                continue;
            }
            let _ = fs::remove_file(&path);
        }
        let Ok(socket) = UnixDatagram::bind(&path) else {
            continue;
        };
        let _ = fs::set_permissions(&path, fs::Permissions::from_mode(0o600));
        let Ok(meta) = fs::symlink_metadata(&path) else {
            continue;
        };
        return Some(Bound {
            socket,
            path,
            dev: meta.dev(),
            ino: meta.ino(),
        });
    }
    None
}

/// 清两处目录里别的窗口崩溃留下的门铃（`mine` 是自己刚绑的，不看）：运行时目录里的 `litemiyu-<16 位十六进制>.sock`、`/tmp` 下
/// 自己的目录（已经有的、核对过的才看）里的 `<16 位十六进制>.sock`，两处合起来最多看 [`SWEEP`] 个。
fn sweep(mine: Option<&Path>) {
    let uid = euid();
    let mut budget = SWEEP;
    if let Some(run) = runtime(uid) {
        clear(&run, "litemiyu-", mine, &mut budget);
    }
    if let Ok(own) = spot::folder(&std::env::temp_dir(), uid, false) {
        clear(&own, "", mine, &mut budget);
    }
}

/// 在 `dir` 里看名字是 `<prefix><16 位小写十六进制>.sock` 的，每看一个 `budget` 减一，到 0 停：没人在听的删掉（[`stale`]）。删以前
/// 再核对一次还是看过的那个文件（设备号、inode）：看和删之间那个会话重开、换上了新的门铃的，不删新的。
fn clear(dir: &Path, prefix: &str, mine: Option<&Path>, budget: &mut usize) {
    let Ok(entries) = fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        if *budget == 0 {
            return;
        }
        let file = entry.file_name();
        let hex = file
            .to_str()
            .and_then(|f| f.strip_prefix(prefix))
            .and_then(|rest| rest.strip_suffix(".sock"));
        if !hex.is_some_and(|h| {
            h.len() == 16
                && h.bytes()
                    .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
        }) {
            continue;
        }
        let path = entry.path();
        if mine == Some(path.as_path()) {
            continue;
        }
        *budget -= 1;
        let Ok(meta) = fs::symlink_metadata(&path) else {
            continue;
        };
        if stale(&path)
            && fs::symlink_metadata(&path)
                .is_ok_and(|now| now.dev() == meta.dev() && now.ino() == meta.ino())
        {
            let _ = fs::remove_file(&path);
        }
    }
}

/// 是崩溃留下的门铃：是套接字（链接不算）、属主是自己、连上去被拒（没人在听）。连得上的、连不上又不是被拒的（判不了）都不算。
fn stale(path: &Path) -> bool {
    fs::symlink_metadata(path).is_ok_and(|m| m.file_type().is_socket() && m.uid() == euid())
        && UnixDatagram::unbound().is_ok_and(|probe| {
            probe
                .connect(path)
                .is_err_and(|e| e.kind() == std::io::ErrorKind::ConnectionRefused)
        })
}

/// 删会话目录 `dir`（还在的时候调，要照它算名字）以前：它没人听的门铃删掉（同旧程序 `forget`，C-202）。
pub fn forget(dir: &Path) {
    for path in spots(dir) {
        if stale(&path) {
            let _ = fs::remove_file(&path);
        }
    }
}

/// 敲会话目录 `dir` 的门铃：两处都非阻塞地敲一下，出什么错都不管（没开着是常态）。
pub fn ring(dir: &Path) {
    let Ok(socket) = UnixDatagram::unbound() else {
        return;
    };
    let _ = socket.set_nonblocking(true);
    for path in spots(dir) {
        let _ = socket.send_to(&[1], &path);
    }
}
