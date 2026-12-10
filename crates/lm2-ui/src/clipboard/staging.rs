//! 剪贴板里贴进来的图片在发出去以前放在哪（Miyu 终端 `clipboard/staging.rs`，蓝图 `tui.md`「输入框」第 12 条）：
//!
//! - 平常放缓存目录的 `tui/pasted/<进程号>/`（目录 0700、文件 0600，照内容起名，同一张不存两份），输入框里的块只记路径：
//!   界面的内存里不留图片的字节，输入历史、暂存、退回的话带着的也只是路径。界面退出时删掉自己那个目录；第一次贴图时顺手
//!   删掉已经不在跑的界面留下的（崩了留的）。发出去以后会话另存一份（blob 和会话目录的 `attachments/`），暂存的删了不碍事。
//! - 应急模式（`--rescue`，什么都不写盘）放在内存里：照内容起一个不是绝对路径的名字当块的「路径」，字节记在这张表里，
//!   留到界面退出（没发出去的、从输入历史拿回来再发的都还找得到）。
//!
//! 用到才有：没贴过图的界面不建目录、不扫残留、不占内存（`app/paste.rs` 第一次贴图时才造）。

use std::collections::hash_map::DefaultHasher;
use std::fs;
use std::hash::{Hash, Hasher};
use std::io::Write;
use std::os::unix::fs::{DirBuilderExt, OpenOptionsExt};
use std::path::{Path, PathBuf};
use std::sync::Arc;

/// 暂存图片的那一层在缓存目录下的哪儿：`tui/pasted`。
const ROOT: [&str; 2] = ["tui", "pasted"];

/// `file` 是哪个界面暂存的贴进来的图片（`<缓存目录>/tui/pasted/<进程号>/<文件>`，Miyu 的 `is_staged`）：不是人本机原来的文件，
/// 那个界面退出时会删。输入历史是几个窗口共用的，别的窗口暂存的也认。
#[optimize(size)]
pub fn is_staged(file: &Path) -> bool {
    let Some(layer) = file.parent().and_then(Path::parent) else {
        return false;
    };
    let tail: Vec<_> = layer.components().rev().take(ROOT.len()).collect();
    tail.iter()
        .rev()
        .map(|c| c.as_os_str())
        .eq(ROOT.iter().map(std::ffi::OsStr::new))
}

/// 这个界面暂存贴进来的图片的地方。
#[derive(Debug)]
pub struct Staging(Place, Keep);

/// 放下时删不删自己的目录。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Keep {
    /// 界面自己的：放下时删。
    No,
    /// 替 shell 暂存的（[`Staging::for_shell`]）：放下时留着。
    Yes,
}

#[derive(Debug)]
enum Place {
    /// 这个界面自己的目录：用到时才建，放下时删掉。
    Disk(PathBuf),
    /// 只在内存里（应急模式）：起的名字和字节。
    Memory(Vec<(PathBuf, Arc<[u8]>)>),
}

impl Staging {
    /// 放在 `cache`（缓存目录）下的 `tui/pasted/<进程号>/`，顺手清掉不在跑的界面留下的。
    #[optimize(size)]
    pub fn on_disk(cache: &Path) -> Self {
        let root = ROOT
            .iter()
            .fold(cache.to_path_buf(), |dir, part| dir.join(part));
        let me = std::process::id();
        sweep(&root, me, alive);
        if let Some(tui) = root.parent() {
            sweep_spools(tui, me, alive);
        }
        Self(Place::Disk(root.join(me.to_string())), Keep::No)
    }

    /// shell 集成的 `shellhook paste`（SP-1）：放在 `cache` 下的 `tui/pasted/<shell 的进程号>/`，放下时不删（那个 shell 里说这句话
    /// 时还要用）。shell 退出以后，下一次起来的界面、下一次贴图照进程号清掉（[`Staging::on_disk`] 那一套：进程不在了、一天没动过）。
    /// [`is_staged`] 认得它：发出去时会话另拷一份留着。
    #[optimize(size)]
    pub fn for_shell(cache: &Path, shell: u32) -> Self {
        let root = ROOT
            .iter()
            .fold(cache.to_path_buf(), |dir, part| dir.join(part));
        sweep(&root, shell, alive);
        Self(Place::Disk(root.join(shell.to_string())), Keep::Yes)
    }

    /// 只放在内存里（应急模式）。
    #[optimize(size)]
    pub fn in_memory() -> Self {
        Self(Place::Memory(Vec::new()), Keep::No)
    }

    /// 存一张图，交回块记的路径。名字照内容起、扩展名是 `ext`：同一张贴两次是同一个。
    ///
    /// # Errors
    ///
    /// 建不了目录、写不进（磁盘满了、缓存目录只读）。内存里的不会错。
    #[optimize(size)]
    pub fn put(&mut self, bytes: Vec<u8>, ext: &str) -> std::io::Result<PathBuf> {
        let mut hasher = DefaultHasher::new();
        bytes.hash(&mut hasher);
        let name = format!("{:016x}.{ext}", hasher.finish());
        match &mut self.0 {
            Place::Disk(dir) => {
                let file = dir.join(name);
                if !file.is_file() {
                    fs::DirBuilder::new()
                        .recursive(true)
                        .mode(0o700)
                        .create(dir)?;
                    let mut options = fs::OpenOptions::new();
                    options.write(true).create_new(true).mode(0o600);
                    options.open(&file)?.write_all(&bytes)?;
                }
                Ok(file)
            }
            Place::Memory(held) => {
                let name = PathBuf::from(name);
                if !held.iter().any(|(path, _)| *path == name) {
                    held.push((name.clone(), bytes.into()));
                }
                Ok(name)
            }
        }
    }

    /// 剪贴板里的图直接写进去的文件（CF-2，`clipboard/grab.rs`）：暂存的目录旁边（`<缓存>/tui/.clip-<进程号>-<号>`）一个新的名字，
    /// 收下的时候才改名进暂存的目录（[`Staging::adopt`]）：收不下的（超了上限、不是图、读不成、被取消）删掉这一个文件就干净了，
    /// 暂存的目录一直不建（同改前：收不下的不暂存）。只在内存里的（应急模式）是 `None`。
    #[optimize(size)]
    pub fn spool(&mut self) -> Option<PathBuf> {
        let Place::Disk(dir) = &self.0 else {
            return None;
        };
        let tui = dir.parent().and_then(Path::parent)?;
        // 写进去的那个文件放在暂存目录旁边（不在暂存目录里）：贴不成的删掉这一个文件就干净，暂存目录只在收下时才建。
        fs::DirBuilder::new()
            .recursive(true)
            .mode(0o700)
            .create(tui)
            .ok()?;
        static NEXT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
        let n = NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let file = tui.join(format!(".clip-{}-{n}", std::process::id()));
        drop(fs::remove_file(&file));
        Some(file)
    }

    /// 收下 [`Staging::spool`] 写好的那个文件：名字照内容起（同 [`Staging::put`] 的算法，同一张贴两次是同一个）、扩展名是 `ext`，
    /// 改名过去；同名的已经在的删掉它。
    ///
    /// # Errors
    ///
    /// 读不了、改不了名。
    #[optimize(size)]
    pub fn adopt(&mut self, from: &Path, ext: &str) -> std::io::Result<PathBuf> {
        use std::io::Read;
        let Place::Disk(dir) = &self.0 else {
            return Err(std::io::Error::other("not on disk"));
        };
        fs::DirBuilder::new()
            .recursive(true)
            .mode(0o700)
            .create(dir)?;
        let mut file = fs::File::open(from)?;
        let len = file.metadata()?.len();
        // 同 `put`：`[u8]` 照长度、再照内容喂。
        let mut hasher = DefaultHasher::new();
        hasher.write_usize(usize::try_from(len).map_err(std::io::Error::other)?);
        let mut chunk = vec![0u8; 64 * 1024];
        loop {
            let n = file.read(&mut chunk)?;
            if n == 0 {
                break;
            }
            hasher.write(&chunk[..n]);
        }
        let target = dir.join(format!("{:016x}.{ext}", hasher.finish()));
        if target.is_file() {
            fs::remove_file(from)?;
        } else {
            fs::rename(from, &target)?;
        }
        Ok(target)
    }

    /// 内存里的那一张的字节；放在盘上的、没有这一张的是 `None`。
    #[optimize(size)]
    pub fn held(&self, path: &Path) -> Option<Arc<[u8]>> {
        match &self.0 {
            Place::Disk(_) => None,
            Place::Memory(held) => held
                .iter()
                .find(|(name, _)| name == path)
                .map(|(_, bytes)| Arc::clone(bytes)),
        }
    }
}

impl Drop for Staging {
    #[optimize(size)]
    fn drop(&mut self) {
        // 删不掉（已经没了、没权限）就留着：下次贴图时清。
        if let (Place::Disk(dir), Keep::No) = (&self.0, self.1) {
            fs::remove_dir_all(dir).unwrap_or_default();
        }
    }
}

/// 进程不在了的暂存目录多久没动过才删：一天。「进程不在了」只在同一个进程号的命名空间里认得准（2026-11-30 帮手一百零四）：家目录
/// 挂进不共用进程号的容器、两台机器共用网络家目录时，另一边开着的界面在这边看不见；它贴进来、还没发的图不能删。
const QUIET: std::time::Duration = std::time::Duration::from_secs(24 * 60 * 60);

/// 清掉 `root` 下的残留：名字是进程号、那个进程已经不在跑、一天没动过的目录。自己的、还在跑的、名字不是进程号的、新近动过的
/// 不碰。
#[optimize(size)]
fn sweep(root: &Path, me: u32, alive: impl Fn(u32) -> bool) {
    let Ok(entries) = fs::read_dir(root) else {
        return;
    };
    let now = std::time::SystemTime::now();
    for entry in entries.flatten() {
        let pid = entry
            .file_name()
            .to_str()
            .and_then(|n| n.parse::<u32>().ok());
        let quiet = || {
            entry
                .metadata()
                .and_then(|m| m.modified())
                .ok()
                .and_then(|at| now.duration_since(at).ok())
                .is_some_and(|age| age >= QUIET)
        };
        if pid.is_some_and(|pid| pid != me && !alive(pid)) && entry.path().is_dir() && quiet() {
            fs::remove_dir_all(entry.path()).unwrap_or_default();
        }
    }
}

/// 清掉不在跑的界面留下的剪贴板图文件（[`Staging::spool`] 的 `.clip-<进程号>-<号>`：写到一半程序被杀了的）。
#[optimize(size)]
fn sweep_spools(tui: &Path, me: u32, alive: impl Fn(u32) -> bool) {
    let Ok(entries) = fs::read_dir(tui) else {
        return;
    };
    for entry in entries.flatten() {
        let name = entry.file_name();
        let pid = name
            .to_str()
            .and_then(|n| n.strip_prefix(".clip-"))
            .and_then(|rest| rest.split('-').next())
            .and_then(|p| p.parse::<u32>().ok());
        if pid.is_some_and(|pid| pid != me && !alive(pid)) {
            fs::remove_file(entry.path()).unwrap_or_default();
        }
    }
}

/// 这个进程还在不在：发一个空信号试试，没权限的也算在。
#[optimize(size)]
fn alive(pid: u32) -> bool {
    use rustix::process::{Pid, test_kill_process};
    let Some(pid) = i32::try_from(pid).ok().and_then(Pid::from_raw) else {
        return false;
    };
    match test_kill_process(pid) {
        Ok(()) => true,
        Err(error) => error == rustix::io::Errno::PERM,
    }
}

#[cfg(test)]
mod tests {
    use std::os::unix::fs::PermissionsExt;

    use super::{Staging, sweep, sweep_spools};

    fn scratch(name: &str) -> std::path::PathBuf {
        let dir = std::env::temp_dir().join(format!("litemiyu-{name}-{}", std::process::id()));
        std::fs::remove_dir_all(&dir).unwrap_or_default();
        dir
    }

    /// 把目录的修改时刻往前拨两天（比 [`super::QUIET`] 长）。
    fn age(dir: &std::path::Path) {
        let ago = std::time::Duration::from_secs(2 * 24 * 60 * 60);
        std::fs::File::open(dir)
            .unwrap()
            .set_modified(std::time::SystemTime::now() - ago)
            .unwrap();
    }

    #[test]
    fn leftovers_of_gone_views_are_swept_and_others_are_left_alone() {
        let root = scratch("staging-sweep");
        for dir in ["100", "200", "我的", "300"] {
            std::fs::create_dir_all(root.join(dir)).unwrap();
            std::fs::write(root.join(dir).join("a.png"), b"x").unwrap();
            // 都是两天没动过的（多久没动的那一条另有一条测试）。
            age(&root.join(dir));
        }
        // 100 不在跑了，200 还在，300 是自己。
        sweep(&root, 300, |pid| pid == 200);
        let left = |name: &str| root.join(name).exists();
        assert!(!left("100"), "不在跑的清掉");
        assert!(
            left("200") && left("300") && left("我的"),
            "在跑的、自己的、不认得的不碰"
        );
        std::fs::remove_dir_all(&root).unwrap_or_default();
    }

    /// CF-2b：写到一半程序被杀了，剪贴板图文件 `.clip-<进程号>-<号>` 留在 `tui/` 里：那个界面不在跑了的清掉，在跑的、自己的、
    /// 不认得的不碰。
    #[test]
    fn spooled_pictures_of_gone_views_are_swept() {
        let tui = scratch("staging-spools");
        std::fs::create_dir_all(&tui).unwrap();
        for name in [
            ".clip-100-0",
            ".clip-100-7",
            ".clip-200-0",
            ".clip-300-1",
            ".clip-图🙂",
            "a.png",
        ] {
            std::fs::write(tui.join(name), b"x").unwrap();
        }
        sweep_spools(&tui, 300, |pid| pid == 200);
        let mut left: Vec<String> = std::fs::read_dir(&tui)
            .unwrap()
            .map(|e| e.unwrap().file_name().into_string().unwrap())
            .collect();
        left.sort();
        assert_eq!(left, [".clip-200-0", ".clip-300-1", ".clip-图🙂", "a.png"]);
        std::fs::remove_dir_all(&tui).unwrap_or_default();
    }

    /// 进程号看不见的（别的命名空间里还开着的界面）：一天以内动过的目录不删（2026-11-30 帮手一百零四）。
    #[test]
    fn a_recently_touched_folder_of_an_unseen_view_is_left_alone() {
        let root = std::path::PathBuf::from(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../target/lm2-ui-tests/staging-quiet"
        ))
        .join(std::process::id().to_string());
        std::fs::remove_dir_all(&root).unwrap_or_default();
        for dir in ["100", "101"] {
            std::fs::create_dir_all(root.join(dir)).unwrap();
            std::fs::write(root.join(dir).join("图🙂.png"), b"x").unwrap();
        }
        age(&root.join("101"));
        sweep(&root, 300, |_| false);
        assert!(root.join("100").exists(), "刚动过的留着");
        assert!(!root.join("101").exists(), "两天没动的清掉");
        std::fs::remove_dir_all(&root).unwrap_or_default();
    }

    #[test]
    fn a_picture_on_disk_is_private_named_by_content_and_gone_on_drop() {
        let cache = scratch("staging-disk");
        let mut staging = Staging::on_disk(&cache);
        assert!(!cache.exists(), "没贴过图的不建目录");
        let first = staging.put(b"\x89PNG one".to_vec(), "png").unwrap();
        let again = staging.put(b"\x89PNG one".to_vec(), "png").unwrap();
        let other = staging.put(b"\x89PNG two".to_vec(), "png").unwrap();
        assert_eq!(first, again, "同一张不存两份");
        assert_ne!(first, other);
        let dir = cache
            .join("tui")
            .join("pasted")
            .join(std::process::id().to_string());
        assert_eq!(first.parent(), Some(dir.as_path()));
        assert_eq!(std::fs::read(&first).unwrap(), b"\x89PNG one");
        let mode = |path: &std::path::Path| path.metadata().unwrap().permissions().mode() & 0o777;
        assert_eq!((mode(&dir), mode(&first)), (0o700, 0o600), "只给自己看");
        assert!(super::is_staged(&first) && !super::is_staged(&cache.join("a.png")));
        assert!(!super::is_staged(std::path::Path::new(
            "/home/me/tui/a.png"
        )));
        assert_eq!(staging.held(&first), None, "盘上的不留在内存里");
        drop(staging);
        assert!(!dir.exists(), "放下时删掉自己的");
        std::fs::remove_dir_all(&cache).unwrap_or_default();
    }

    #[test]
    fn rescue_mode_keeps_pictures_in_memory_and_writes_nothing() {
        let mut staging = Staging::in_memory();
        let name = staging.put(b"\x89PNG one".to_vec(), "png").unwrap();
        assert!(!name.is_absolute(), "不是能打开的路径");
        assert_eq!(staging.put(b"\x89PNG one".to_vec(), "png").unwrap(), name);
        assert_eq!(staging.held(&name).as_deref(), Some(&b"\x89PNG one"[..]));
        assert!(!name.exists());
    }
}
