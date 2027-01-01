//! 路径、目录、原子写。

use crate::base::split::lean;
use std::ffi::{OsStr, OsString};
use std::io::{Read, Write};
use std::os::fd::AsRawFd;
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::{DirBuilderExt, FileExt, MetadataExt, OpenOptionsExt, PermissionsExt};
use std::path::{Path, PathBuf};
#[cfg(target_os = "linux")]
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering::Relaxed};

use super::split::{apart, boot};
#[cfg(target_os = "macos")]
use super::mac as libc;
/// 这个线程的错误号放在哪。
#[cfg(target_os = "android")]
pub(super) use libc::__errno as errno_at;
#[cfg(not(target_os = "android"))]
pub(super) use libc::__errno_location as errno_at;

/// 建目录（连上级），权限 0700。
pub fn mkdir_p(p: &Path) -> std::io::Result<()> {
    std::fs::DirBuilder::new().recursive(true).mode(0o700).create(p)
}

/// 一条永远不会有东西的路径：没有给目录的，当作给了它，往下找什么都没有，也建不成什么。
pub const NOWHERE: &str = "/dev/null/-";

/// 能不能在 `dir` 里写东西。
pub fn writable(dir: &Path) -> std::io::Result<()> {
    let dir = std::ffi::CString::new(dir.as_os_str().as_encoded_bytes())?;
    // SAFETY: 以 NUL 结尾的路径，只问不改。
    if unsafe { libc::access(dir.as_ptr(), libc::W_OK | libc::X_OK) } == 0 { Ok(()) } else { Err(std::io::Error::last_os_error()) }
}

/// 先写临时文件 `tmp` 再改名。不 fsync。
pub fn write_atomic(path: &Path, tmp: &Path, bytes: &[u8]) -> std::io::Result<()> {
    let mut f = std::fs::OpenOptions::new().write(true).create(true).truncate(true).mode(0o600).open(tmp)?;
    f.write_all(bytes)?;
    drop(f);
    std::fs::rename(tmp, path)
}

/// 清掉 `dir` 里写到一半就被强行结束的进程留下的临时文件。名字的末尾是 `.<进程号>`，那个进程没有了，一个小时没有动过的才算：不共用
/// 进程号的容器里、共用家目录的另一台机器上的进程，在这边看不见，而写一个临时文件要不了一个小时。
#[lean]
pub fn sweep(dir: &Path) {
    for one in std::fs::read_dir(dir).into_iter().flatten().flatten() {
        let name = one.file_name();
        let pid = name.to_str().and_then(|name| super::fmt::parse_u64(name.rsplit_once('.')?.1)).and_then(|n| i32::try_from(n).ok());
        // 0 号和负的不是哪一个进程，是一组。
        let gone = pid.is_some_and(|pid| pid > 0 && super::sys::dead(pid));
        if gone && one.metadata().is_ok_and(|m| m.is_file() && m.mtime() < super::fmt::now_ms() as i64 / 1000 - 3600) {
            let _ = std::fs::remove_file(one.path());
        }
    }
}

/// 改一个人也会改的文件（配置）：现在的内容交给 `change`，它交回新的；交回 `None` 的不写。新的先写进旁边的 `.new`
/// 再换上去：写到一半被结束、盘满了，原来的还在；同时在读的也读不到半份。不 fsync。这中间文件又被人存过的，照新的再改一遍（又叫一次
/// `change`），不盖掉它。权限照旧；是链接的，换它指着的那个；人设成只读的不换。没有的当成空的，新建的只有自己能读。
#[inline(always)]
pub fn rewrite(path: &Path, change: &mut dyn FnMut(&str) -> Option<String>) -> std::io::Result<()> {
    replace::<false>(path, change)
}

/// 同 [`rewrite`]；`KEEP` 的，交回以前确实写到了盘上，断电也还在。给退回旧的就不能用了的几个小文件用。
#[lean]
pub fn replace<const KEEP: bool>(path: &Path, change: &mut dyn FnMut(&str) -> Option<String>) -> std::io::Result<()> {
    let path = std::fs::canonicalize(path).unwrap_or_else(|_| path.into());
    let dir = path.parent().unwrap_or(Path::new("/"));
    mkdir_p(dir)?;
    // 几个程序同时改的排着队来：`.new` 只有一个名字。锁的是目录，文件自己会换掉；锁不了的照样改。
    let turn = std::fs::File::open(dir);
    if let Ok(dir) = &turn {
        // 拿着锁的程序可能停住了（Ctrl+Z、硬盘不回话）：至多等一秒，等不到的不写，说一声。
        let mut left = 100;
        while let Err(e) = lock(dir)
            && e.raw_os_error() == Some(libc::EWOULDBLOCK)
        {
            if left == 0 {
                return Err(e);
            }
            left -= 1;
            // SAFETY: 一个 fd 都不看，只睡十毫秒。
            unsafe { libc::poll(core::ptr::null_mut(), 0, 10) };
        }
    }
    let was = stat(&path).ok();
    let (mut text, mut mode) = (String::new(), 0o600);
    match std::fs::OpenOptions::new().read(true).write(true).open(&path) {
        Ok(mut f) => {
            f.read_to_string(&mut text)?;
            mode = f.metadata()?.mode();
        }
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
        Err(e) => return Err(e),
    }
    let Some(new) = change(&text) else { return Ok(()) };
    let mut tmp = path.clone().into_os_string();
    tmp.push(".new");
    let write = #[cold] || {
        let mut f = std::fs::OpenOptions::new().write(true).create(true).truncate(true).mode(0o600).open(&tmp)?;
        f.set_permissions(std::fs::Permissions::from_mode(mode))?;
        f.write_all(new.as_bytes())?;
        if KEEP {
            f.sync_all()?;
        }
        let same = stat(&path).ok() == was;
        let done = if same { std::fs::rename(&tmp, &path) } else { std::fs::remove_file(&tmp) };
        // 换名字的那一步在目录里。有的文件系统不让这样写，那时照旧。
        if let (true, Ok(dir)) = (KEEP, &turn) {
            let _ = dir.sync_all();
        }
        done.map(|_| same)
    };
    if write().inspect_err(|_| drop(std::fs::remove_file(&tmp)))? {
        return Ok(());
    }
    drop(turn);
    replace::<KEEP>(&path, change)
}

/// 别的用户都用不了 `path`，自己的照旧：只读的还是只读。
#[lean]
#[allow(dead_code)] // 同 `edit`
pub fn private(path: &Path) {
    if let Ok(m) = path.metadata() {
        let _ = std::fs::set_permissions(path, std::fs::Permissions::from_mode(m.mode() & 0o700));
    }
}

/// 别的用户读得到 `path`：它自己给别人读，上面每一级目录也都给别人进。
#[boot]
pub fn exposed(path: &Path) -> bool {
    // 目录的「能进」比文件的「能读」低两位，挪到一起才好比。
    let mode = |p: &Path| p.metadata().map_or(0, |m| m.mode());
    let mut open = (mode(path) >> 2) & 0o011;
    for up in path.ancestors().skip(1).filter(|p| !p.as_os_str().is_empty()) {
        if open == 0 {
            break;
        }
        open &= mode(up);
    }
    open != 0
}

/// `at` 是指着目录 `to` 的链接；`to` 没有就建。
#[lean]
#[allow(dead_code)] // 同 `edit`
pub fn link(to: &Path, at: &Path) -> std::io::Result<()> {
    mkdir_p(to)?;
    // 写着的可以是相对的路径。
    std::os::unix::fs::symlink(std::fs::canonicalize(to)?, at)
}

/// 删掉文件 `path`，`dir` 是删空目录；本来就没有的也算删掉了。不用标准库的：它的几个都放在平常走的代码里，多占四百多字节。
#[cold]
#[inline(never)]
#[allow(dead_code)] // 同 `edit`
pub fn unlink(path: &Path, dir: bool) -> std::io::Result<()> {
    let c = std::ffi::CString::new(path.as_os_str().as_encoded_bytes())?;
    // SAFETY: 路径以 NUL 结尾，活到调用以后。
    if unsafe { libc::unlinkat(libc::AT_FDCWD, c.as_ptr(), if dir { libc::AT_REMOVEDIR } else { 0 }) } == 0 {
        return Ok(());
    }
    let e = std::io::Error::last_os_error();
    if e.kind() == std::io::ErrorKind::NotFound { Ok(()) } else { Err(e) }
}

/// 建目录 `path`，权限 0700；已经有的也算建好了，上级没有的不建。同上，不用标准库的。
#[lean]
pub fn mkdir(path: &Path) -> std::io::Result<()> {
    let c = std::ffi::CString::new(path.as_os_str().as_encoded_bytes())?;
    // SAFETY: 路径以 NUL 结尾，活到调用以后。
    if unsafe { libc::mkdir(c.as_ptr(), 0o700) } == 0 {
        return Ok(());
    }
    let e = std::io::Error::last_os_error();
    if e.kind() == std::io::ErrorKind::AlreadyExists { Ok(()) } else { Err(e) }
}

/// 从此在目录 `path` 里工作；还没有别的线程时才能换。同上，不用标准库的。
#[cold]
pub fn enter(path: &Path) -> std::io::Result<()> {
    let c = std::ffi::CString::new(path.as_os_str().as_encoded_bytes())?;
    // SAFETY: 路径以 NUL 结尾，活到调用以后。
    if unsafe { libc::chdir(c.as_ptr()) } == 0 { Ok(()) } else { Err(std::io::Error::last_os_error()) }
}

/// 目录 `dir` 里各样东西的名字，不分先后；不是 UTF-8 的不算。
#[cold]
#[inline(never)]
pub fn names(dir: &Path) -> std::io::Result<Vec<String>> {
    let mut all = Vec::new();
    for e in std::fs::read_dir(dir)? {
        all.extend(e?.file_name().into_string());
    }
    Ok(all)
}

/// `path` 自己是不是目录；指着目录的链接不是。同上，不用标准库的。
#[cold]
#[allow(dead_code)] // 同 `edit`
pub fn is_dir(path: &Path) -> bool {
    let Ok(c) = std::ffi::CString::new(path.as_os_str().as_encoded_bytes()) else { return false };
    // SAFETY: 全零的 stat 是合法的，lstat 只写它。
    let mut st: libc::stat = unsafe { core::mem::zeroed() };
    unsafe { libc::lstat(c.as_ptr(), &mut st) == 0 && st.st_mode & libc::S_IFMT == libc::S_IFDIR }
}

/// 见 [`kind`]：是目录。
pub const DIR: u8 = 2;

/// `dir` 里叫 `name` 的：没有的是 0，目录是 [`DIR`]，别的是 1。是链接的，`follow` 的看它指着的。同上，不用标准库的。
#[boot("turn")]
#[inline(never)]
pub fn kind(dir: &Path, name: &str, follow: bool) -> u8 {
    let Ok(c) = std::ffi::CString::new(dir.join(name).into_os_string().into_encoded_bytes()) else { return 0 };
    // SAFETY: 全零的 stat 是合法的；路径以 NUL 结尾，fstatat 只写 `st`。
    unsafe {
        let mut st: libc::stat = core::mem::zeroed();
        match libc::fstatat(libc::AT_FDCWD, c.as_ptr(), &mut st, if follow { 0 } else { libc::AT_SYMLINK_NOFOLLOW }) {
            0 if st.st_mode & libc::S_IFMT == libc::S_IFDIR => DIR,
            0 => 1,
            _ => 0,
        }
    }
}

/// 一个文件夹的路径解开链接以后的样子，解不开的照原样。打开了问系统它在哪：标准库的那个一级一级地问，又在少用的那一段代码里；没有权限打开的、不是
/// 文件夹的（管道一打开就等着）才用它。
#[boot("turn")]
#[inline(never)]
pub fn real(path: PathBuf) -> PathBuf {
    let open = std::fs::OpenOptions::new().read(true).custom_flags(libc::O_DIRECTORY).open(&path);
    let mut buf = [0; libc::PATH_MAX as usize];
    #[cfg(target_os = "macos")]
    let n = open.map_or(-1, |f| {
        // SAFETY: 系统至多写 `buf` 那么长，以 NUL 结尾。
        let rc = unsafe { libc::fcntl(f.as_raw_fd(), libc::F_GETPATH, buf.as_mut_ptr()) };
        if rc < 0 { -1 } else { buf.iter().position(|&b| b == 0).map_or(-1, |n| n as isize) }
    });
    #[cfg(not(target_os = "macos"))]
    let n = open.map_or(-1, |f| {
        let link = std::ffi::CString::new(super::fmt::fill("/proc/self/fd/%", &[super::fmt::Arg::N(f.as_raw_fd() as u64)]).into_bytes()).unwrap_or_default();
        // SAFETY: 至多写 `buf` 那么长。不用 `readlink`：少用的代码也叫它，两边都叫的小函数留在平常的一段里。
        unsafe { libc::readlinkat(libc::AT_FDCWD, link.as_ptr(), buf.as_mut_ptr().cast(), buf.len()) }
    });
    match buf.get(..n.max(0) as usize) {
        Some(to) if to.first() == Some(&b'/') && to.len() < buf.len() => PathBuf::from(OsStr::from_bytes(to)),
        // 打不开的，没有 `/proc` 的。
        _ => (#[cold] || std::fs::canonicalize(&path).unwrap_or(path.clone()))(),
    }
}

/// 普通文件 `path` 开头至多 `most` 个字节。没有的、读不了的、不是普通文件的（管道会一直等，`/dev/zero` 读不完）都是空的。
#[boot("turn")]
#[inline(never)]
pub fn start(path: &Path, most: u64) -> Vec<u8> {
    let mut buf = Vec::new();
    let Ok(mut f) = std::fs::OpenOptions::new().read(true).custom_flags(libc::O_NONBLOCK).open(path) else { return buf };
    let len = f.metadata().ok().filter(|m| m.is_file()).map_or(0, |m| m.len().min(most));
    buf.resize(len as usize, 0);
    let mut n = 0;
    while let Ok(more @ 1..) = f.read(&mut buf[n..]) {
        n += more;
    }
    buf.truncate(n);
    buf
}

/// 几个程序共用的文件放在哪：用户的（不知道家目录在哪的没有），发行版的。写成不是绝对路径的当没有写，不能变成当前目录里的。
#[boot]
pub fn shared_dirs() -> [Option<PathBuf>; 2] {
    let whole = |v: Option<OsString>| v.map(PathBuf::from).filter(|p| p.is_absolute());
    let home = whole(std::env::var_os("XDG_CONFIG_HOME")).or_else(|| Some(whole(std::env::var_os("HOME"))?.join(".config")));
    [home.map(|p| p.join("yujian")), Some("/etc/yujian".into())]
}

pub const ODD: i32 = libc::EINVAL;

/// 有没有人放过这个文件：链接指着的没有了的、看不到的也算有。
#[cfg(any(feature = "agent", not(any(target_os = "android", phone))))]
#[boot]
pub fn placed(path: &Path) -> bool {
    let Ok(c) = std::ffi::CString::new(path.as_os_str().as_encoded_bytes()) else { return false };
    // SAFETY: 全零的 stat 是合法的，lstat 只写它。
    let mut st: libc::stat = unsafe { core::mem::zeroed() };
    unsafe { libc::lstat(c.as_ptr(), &mut st) == 0 || !matches!(errno(), libc::ENOENT | libc::ENOTDIR) }
}

/// 一个文件整个的字，没有的是空的；读不出来的交回错误号：不是普通文件的（管道会一直等）是 [`ODD`]，大过 64 KB 的是 `EFBIG`，不是字的是 0。
#[cfg(any(feature = "agent", not(any(target_os = "android", phone))))]
#[lean]
pub fn text(path: &Path) -> Result<String, i32> {
    const MOST: u64 = 64 << 10;
    let no = |e: std::io::Error| e.raw_os_error().unwrap_or(0);
    let f = match std::fs::OpenOptions::new().read(true).custom_flags(libc::O_NONBLOCK).open(path) {
        // 链接指着的没有了，和从来没有这个文件不一样：人写过。
        Err(e) if matches!(e.raw_os_error(), Some(libc::ENOENT | libc::ENOTDIR)) && path.symlink_metadata().is_err() => return Ok(String::new()),
        f => f.map_err(no)?,
    };
    let about = f.metadata().map_err(no)?;
    if !about.is_file() {
        return Err(ODD);
    }
    // 照大小留好，一次就读完。
    let mut all = Vec::with_capacity(about.len().min(MOST) as usize + 1);
    // 读的时候还在变长的，也到这里为止。先看大小：在一个字中间截断的，不是字写错了。
    f.take(MOST + 1).read_to_end(&mut all).map_err(no)?;
    if all.len() as u64 > MOST {
        return Err(libc::EFBIG);
    }
    String::from_utf8(all).ok().filter(|t| !t.contains('\0')).ok_or(0)
}

/// `path` 是一个有执行权限的文件；是链接的，看它指着的。
#[cold]
#[allow(dead_code)] // 同 `edit`
pub fn program(path: &Path) -> bool {
    path.metadata().is_ok_and(#[cold] |m| m.is_file() && m.permissions().mode() & 0o111 != 0)
}

/// 打开一个只追加、也能读的文件，没有就建（权限 0600）。读它不改它的访问时间：btrfs 上改那一下要等硬盘，说好不等的读也会停住。
pub fn open_append(path: &Path) -> std::io::Result<std::fs::File> {
    let file = std::fs::OpenOptions::new().read(true).append(true).create(true).mode(0o600).open(path)?;
    // 打开时就写上的，不是自己的文件会打不开；后设的设不上就照旧。
    // SAFETY: 只改这个文件怎么读写。
    #[cfg(not(target_os = "macos"))]
    unsafe {
        libc::fcntl(file.as_raw_fd(), libc::F_SETFL, libc::O_APPEND | libc::O_NOATIME)
    };
    Ok(file)
}

/// 给打开的文件加一把排他的建议锁，不等：别的进程拿着这把锁时交回 `WouldBlock`。这个句柄和它的副本都关了，
/// 锁才没有（进程没了也一样）。
pub fn lock(f: &std::fs::File) -> std::io::Result<()> {
    // SAFETY: flock 只动这个 fd 上的锁。
    match unsafe { libc::flock(f.as_raw_fd(), libc::LOCK_EX | libc::LOCK_NB) } {
        0 => Ok(()),
        _ => Err(std::io::Error::last_os_error()),
    }
}

/// 打开 `path`，好给它加锁（[`lock`]）：网络上的目录（NFS），只读打开的加不了排他的锁。不让写的（只读的盘、没有权限）照样只读地打开。
#[cold]
#[inline(never)]
pub fn open_to_lock(path: &Path) -> std::io::Result<std::fs::File> {
    std::fs::File::options().read(true).write(true).open(path).or_else(#[cold] |_| std::fs::File::open(path))
}

/// 这个进程里没有别的句柄开着 `f`、锁却还没放的，等到放了为止。测试是几条线一起跑的：别的线正起子进程的那一瞬间，子进程手里有这边
/// 每个文件的一份副本，换上要跑的程序才关。程序自己起子进程、开日志的都是主线程，没有这回事。
#[cfg(any(test, feature = "testing"))]
pub fn let_go(f: &std::fs::File) {
    #[cfg(not(target_os = "macos"))]
    let only = {
        let to = |n: std::path::PathBuf| std::fs::read_link(n).ok();
        let me = to(format!("/proc/self/fd/{}", f.as_raw_fd()).into());
        std::fs::read_dir("/proc/self/fd").unwrap().filter(|e| to(e.as_ref().unwrap().path()) == me).count() == 1
    };
    // 照编号问：看 `/dev/fd/3` 得到的不是那个文件自己的号。
    #[cfg(target_os = "macos")]
    let only = {
        // SAFETY: 只问一问，不关它；问的时候别的线程关了的，说没有。
        let of = |fd| unsafe { core::mem::ManuallyDrop::new(<std::fs::File as std::os::fd::FromRawFd>::from_raw_fd(fd)).metadata() }.map(|md| (md.dev(), md.ino())).ok();
        let me = of(f.as_raw_fd());
        std::fs::read_dir("/dev/fd").unwrap().filter(|e| e.as_ref().unwrap().file_name().to_str().and_then(|n| n.parse().ok()).is_some_and(|n| of(n) == me)).count() == 1
    };
    if only {
        // 会话的测试轮着跑，一条停住后面的全停：等不到的说出是哪个文件。
        let end = std::time::Instant::now() + std::time::Duration::from_secs(60);
        while lock(f).is_err() {
            assert!(std::time::Instant::now() < end, "等了一分钟，锁还没有放：{:?}", f);
            std::thread::sleep(std::time::Duration::from_millis(1));
        }
    }
}

/// 一个空的、写不进去的文件：还没建的文件先拿它占着。
pub fn nothing() -> std::io::Result<std::fs::File> {
    std::fs::File::open("/dev/null")
}

/// 标准输入是不超过 `most` 字节的普通文件（`< 文件`）：一定读得完，不用等谁写。
#[cold]
#[inline(never)]
pub fn whole_input(most: u64) -> bool {
    std::fs::metadata("/dev/stdin").is_ok_and(|m| m.is_file() && m.len() <= most)
}

/// 在目录 `dir` 里开一个没有名字的文件，只追加、也能读：句柄都关了就没有了，进程被强制结束也一样，不用收拾。`dir` 是空的、那里的文件系统
/// 不支持的，只放在内存里（占的是真内存）。
///
/// macOS 不能不写名字就开一个：开好马上删掉。只在内存里的也没有，用系统的临时目录。
#[cfg(target_os = "macos")]
#[lean]
pub fn nameless(dir: &Path) -> std::io::Result<std::fs::File> {
    let tmp = std::env::temp_dir();
    let open = |dir: &Path| {
        let mut name = dir.join("yujian.XXXXXX").into_os_string().into_encoded_bytes();
        name.push(0);
        // SAFETY: 名字以 NUL 结尾，系统在原地换掉末尾六个字；开出来的编号只有这一个 `File` 拿着。
        unsafe {
            let fd = libc::mkostemp(name.as_mut_ptr().cast(), libc::O_APPEND | libc::O_CLOEXEC);
            if fd < 0 {
                return Err(std::io::Error::last_os_error());
            }
            libc::unlink(name.as_ptr().cast());
            Ok(std::os::fd::FromRawFd::from_raw_fd(fd))
        }
    };
    if dir.as_os_str().is_empty() { open(&tmp) } else { open(dir).or_else(|_| open(&tmp)) }
}

/// 在目录 `dir` 里开一个没有名字的文件，只追加、也能读：句柄都关了就没有了，进程被强制结束也一样，不用收拾。`dir` 是空的、那里的文件系统
/// 不支持的，只放在内存里（占的是真内存）。
#[cfg(not(target_os = "macos"))]
#[lean]
pub fn nameless(dir: &Path) -> std::io::Result<std::fs::File> {
    let open = std::fs::OpenOptions::new().read(true).append(true).mode(0o600).custom_flags(libc::O_TMPFILE).open(dir);
    // SAFETY: 名字以 NUL 结尾；开出来的编号只有这一个 `File` 拿着。
    open.or_else(|_| unsafe {
        let fd = libc::syscall(libc::SYS_memfd_create, c"yujian".as_ptr(), libc::MFD_CLOEXEC) as libc::c_int;
        if fd < 0 {
            return Err(std::io::Error::last_os_error());
        }
        // Android 的应用里不许这样写在内存里的文件，一写就报错：照着写到的位置接下去，截短的地方自己挪（[`super::disk::Out::cut`]）。
        #[cfg(not(target_os = "android"))]
        libc::fcntl(fd, libc::F_SETFL, libc::O_APPEND);
        Ok(std::os::fd::FromRawFd::from_raw_fd(fd))
    })
}

/// 打开的文件的编号。
#[cold]
pub fn number(f: &std::fs::File) -> u32 {
    f.as_raw_fd() as u32
}

/// 编号是 `fd` 的那个打开的文件，在别的进程里照这条路径打开。它关了以后，这条路径就没有了，或者是别的文件。
#[cold]
#[inline(never)]
pub fn in_proc(fd: u32) -> String {
    let mut path = String::from(apart!("cold", "/proc/"));
    super::fmt::num(std::process::id() as u64, &mut path);
    path.push_str(apart!("cold", "/fd/"));
    super::fmt::num(fd as u64, &mut path);
    path
}

/// 照 [`in_proc`] 的路径找到本进程里开着的那个文件；路径开得了的系统上不用（[`SEALS`]）。读写的位置是共用的，写它的一头要用：只能按位置读。
#[cfg(not(any(target_os = "android", target_os = "macos")))]
#[inline(always)]
pub fn held(_: &Path) -> Option<std::fs::File> {
    None
}
#[cfg(any(target_os = "android", target_os = "macos"))]
#[lean]
pub fn held(path: &Path) -> Option<std::fs::File> {
    let fd = path.to_str()?.strip_prefix(&*["/proc/", &std::process::id().to_string(), "/fd/"].concat())?.parse().ok()?;
    // SAFETY: 没有这个编号的，出错；交回的是新的一个。
    unsafe {
        let new = libc::fcntl(fd, libc::F_DUPFD_CLOEXEC, 3);
        (new >= 0).then(|| std::os::fd::FromRawFd::from_raw_fd(new))
    }
}

/// [`in_proc`] 的路径可能开不了：Android 的应用里不许再打开只在内存里的文件，macOS 没有 `/proc`。手里的那一份还能读，见 [`held`]。
pub const SEALS: bool = cfg!(any(target_os = "android", target_os = "macos"));

/// `path` 是 [`in_proc`] 的，而且照它开不了：只有本进程自己读得到。
#[inline(always)]
pub fn sealed(path: &str) -> bool {
    SEALS && path.starts_with("/proc/") && std::fs::File::open(path).is_err()
}

/// 新建一个只追加、也能读的文件（权限 0600）；已经有了就报错。
pub fn create_new(path: &Path) -> std::io::Result<std::fs::File> {
    std::fs::OpenOptions::new().read(true).append(true).create_new(true).mode(0o600).open(path)
}

/// 从 `off` 起读满 `buf`，不动文件的读写位置。
pub fn read_at(f: &std::fs::File, buf: &mut [u8], off: u64) -> std::io::Result<()> {
    f.read_exact_at(buf, off)
}

/// 不等硬盘的读（[`read_some`]）往前叫系统读的一段：叫好了、还没读到的至多两段。
#[cfg(target_os = "linux")]
const AHEAD: u64 = 256 << 10;

/// 从 `off` 起读一截，交回读到了多少（到头了的是 0）。`wait` 是 false 的不等硬盘：头一个字节还不在内存里就叫系统去读，交回
/// `WouldBlock`，过一会儿再来。接着还要往下读的，`ahead` 是 true：后面的一起叫。不会这样读的系统照常等。
pub fn read_some(f: &std::fs::File, buf: &mut [u8], off: u64, wait: bool, ahead: bool) -> std::io::Result<usize> {
    #[cfg(not(target_os = "linux"))]
    let _ = (wait, ahead);
    #[cfg(target_os = "linux")]
    if !wait {
        // SAFETY: 只告诉系统怎么预读。
        let advise = |from: u64, len: u64, how| unsafe { libc::posix_fadvise(f.as_raw_fd(), from as libc::off_t, len as libc::off_t, how) };
        let iov = libc::iovec { iov_base: buf.as_mut_ptr().cast(), iov_len: buf.len() };
        // 系统自己会一次往前读几 MB。盘慢、内存上限又只有几 MB 的时候，还没读到的页收不回来，程序会因此被杀掉：这一次不要它预读。
        advise(0, 0, libc::POSIX_FADV_RANDOM);
        // SAFETY: iov 指的是 buf，长度如实给出。
        let mut n = unsafe { libc::preadv2(f.as_raw_fd(), &iov, 1, off as libc::off_t, libc::RWF_NOWAIT) };
        let (why, mut asked) = (errno(), false);
        let waited = &WAITS[f.as_raw_fd() as usize % WAITS.len()];
        if n < 0 && why == libc::EAGAIN {
            let waits = waited.load(Relaxed) + 1;
            waited.store(waits, Relaxed);
            // 平常的盘再等就有了。等了几次还没有的，才问一问是不是 [`partly`] 说的那种。在这里问，不放进去：平常的盘也会等这么久，不该载入少用的代码。
            if !SMALL.load(Relaxed) && waits >= 4 && waits.is_power_of_two() {
                asked = true;
                SMALL.store(block(f) < super::split::page(), Relaxed);
            }
            if SMALL.load(Relaxed) {
                n = partly(f, &iov, off, waits >= 3);
            }
        }
        advise(0, 0, libc::POSIX_FADV_NORMAL);
        let next = (off / AHEAD + 1) * AHEAD;
        if n >= 0 {
            waited.store(0, Relaxed);
            // 走进下一段的时候叫再下一段，盘不闲下来。
            if ahead && off + n as u64 >= next {
                advise(next + AHEAD, AHEAD, libc::POSIX_FADV_WILLNEED);
            }
            return Ok(n as usize);
        }
        if why == libc::EAGAIN {
            // 早就叫过了的，拿叫它的那一次换问的那一次：平常的盘不多一次系统调用。
            if !asked || SMALL.load(Relaxed) {
                advise(off, if ahead { next + AHEAD - off } else { buf.len() as u64 }, libc::POSIX_FADV_WILLNEED);
            }
            return Err(std::io::ErrorKind::WouldBlock.into());
        }
    }
    f.read_at(buf, off)
}

/// 不等硬盘的读，挨着几次没有读到。照文件各数各的（描述符，隔 32 个共用一格）：合在一起数的话，别的会话一直读得到，读不到的这一个就总也数不上去。
#[cfg(target_os = "linux")]
static WAITS: [AtomicU32; 32] = [const { AtomicU32::new(0) }; 32];
/// 碰到过块比一页小的文件系统。
#[cfg(target_os = "linux")]
static SMALL: AtomicBool = AtomicBool::new(false);

/// `f` 所在的文件系统一块多大，问不到的当作很大。不看 `st_blksize`：btrfs、xfs 在那里写的是一页。
#[cfg(target_os = "linux")]
#[inline(always)]
fn block(f: &std::fs::File) -> usize {
    let mut st = core::mem::MaybeUninit::<libc::statfs>::uninit();
    // SAFETY: 成了才读，那时系统填好了。
    unsafe { if libc::fstatfs(f.as_raw_fd(), st.as_mut_ptr()) == 0 { st.assume_init().f_bsize as usize } else { usize::MAX } }
}

/// 文件系统的一块比内存的一页小的时候（1 kB 一块的 ext4；龙芯的页是 16 kB，多半都是）：刚写过的一页，没有写到的几块不算在内存里，连着它们
/// 一起读就一直是 `EAGAIN`，往前叫系统读也不补。交回读到了多少，还没有的是 -1。
///
/// 只读到文件末尾为止，再试一次：刚写的末尾这样就读得到。前面的几块没有的，要丢掉（`again`）才会重新读进来。丢的是整个文件：新的内核把好几页
/// 合成一块来记，只丢其中一页它不理。没有写回硬盘的不会丢，只是开始写，不等写完，下一次再丢；正在读进来的也不丢。
#[cfg(target_os = "linux")]
#[cold]
#[inline(never)]
fn partly(f: &std::fs::File, iov: &libc::iovec, off: u64, again: bool) -> isize {
    let left = fstat(f).map_or(u64::MAX, |st| st.size.saturating_sub(off)).min(iov.iov_len as u64) as usize;
    // SAFETY: 和 [`read_some`] 里的是同一块，只会更短。
    let n = unsafe { libc::preadv2(f.as_raw_fd(), &libc::iovec { iov_len: left, ..*iov }, 1, off as libc::off_t, libc::RWF_NOWAIT) };
    if n < 0 && again {
        // SAFETY: 只告诉系统这些可以不留。
        unsafe { libc::posix_fadvise(f.as_raw_fd(), 0, 0, libc::POSIX_FADV_DONTNEED) };
    }
    n
}

/// 一个文件此刻的大小、修改时间、文件编号。两次不一样，就是中间被改过或者换成了别的文件。
#[derive(Clone, Copy, PartialEq, Eq)]
pub struct Stamp {
    pub size: u64,
    ino: u64,
    mtime: (i64, i64),
}

impl Stamp {
    /// 修改时间，Unix 毫秒。
    pub fn ms(&self) -> u64 {
        (self.mtime.0 * 1000 + self.mtime.1 / 1_000_000) as u64
    }

    /// 混成一个数，拿来比几个文件合起来变没变。
    #[boot]
    pub fn mix(&self) -> u64 {
        self.ino ^ self.size.rotate_left(40) ^ (self.mtime.0 as u64).rotate_left(20) ^ (self.mtime.1 as u64).rotate_left(32)
    }

    /// 两次看到的是不是同一个文件（内容可以不一样）。
    pub fn same_file(&self, other: &Stamp) -> bool {
        self.ino == other.ino
    }
}

/// 从第几个字节起按位置往后读，不动文件的读写位置。
pub struct ByPlace(pub std::fs::File, pub u64);

impl std::io::Read for ByPlace {
    #[inline]
    fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
        let got = self.0.read_at(buf, self.1)?;
        self.1 += got as u64;
        Ok(got)
    }
}

fn stamp(md: std::fs::Metadata) -> Stamp {
    Stamp { size: md.len(), ino: md.ino(), mtime: (md.mtime(), md.mtime_nsec()) }
}

/// 这条路径上现在的文件。
pub fn stat(path: &Path) -> std::io::Result<Stamp> {
    std::fs::metadata(path).map(stamp)
}

/// 目录 `dir` 里有没有子目录。只问一次它的样子，不去读它：数子目录的文件系统里，没有的是 2；不数的（btrfs）总是 1，空目录的大小是 0。
#[boot]
pub fn inhabited(dir: &Path) -> bool {
    std::fs::metadata(dir).is_ok_and(|m| m.nlink() > 2 || m.nlink() < 2 && m.len() > 0)
}

/// 这个已经打开的文件。
pub fn fstat(f: &std::fs::File) -> std::io::Result<Stamp> {
    f.metadata().map(stamp)
}

/// 系统错误号的说法。
#[cold]
pub fn strerror(e: i32) -> String {
    // SAFETY: strerror 交回一个以 NUL 结尾的静态字符串。
    unsafe { core::ffi::CStr::from_ptr(libc::strerror(e)) }.to_string_lossy().into_owned()
}

/// 去不了的地址（广播的、组播的），系统是怎么说的：各家 C 库不一样，测试里不写死。
#[cfg(test)]
pub fn unreachable() -> String {
    // 放在只许连本机的 `sandbox-exec` 里的，还没轮到网络就说不许。
    #[cfg(target_os = "macos")]
    if std::net::TcpStream::connect("255.255.255.255:9").unwrap_err().raw_os_error() == Some(libc::EPERM) {
        return strerror(libc::EPERM);
    }
    strerror(if cfg!(target_os = "macos") { libc::EAFNOSUPPORT } else { libc::ENETUNREACH })
}

/// 界面上另有说法的几种错误号，先后同 `tx::OS`。
const NAMED: [i32; 16] = [
    libc::ENOENT, libc::EACCES, libc::EPERM, libc::EISDIR, libc::ENOTDIR, libc::EROFS, libc::ENOSPC, libc::EDQUOT, libc::ENOMEM, libc::ECONNREFUSED,
    libc::ECONNRESET, libc::EPIPE, libc::ENETUNREACH, libc::EHOSTUNREACH, libc::ETIMEDOUT, libc::EFBIG,
];

/// `said` 是不是其中一种的说法，是第几种。错误号报出来时已经写成了字；各家 libc 的说法不同，所以问它自己。
#[cold]
pub fn named(said: &str) -> Option<usize> {
    NAMED.iter().position(#[cold] |&e| strerror(e) == said)
}

/// 上一次系统调用的错误号。
pub fn errno() -> i32 {
    std::io::Error::last_os_error().raw_os_error().unwrap_or(0)
}

/// 照系统调用出错的样子交回：记下错误号，返回 -1。
pub fn fail(errno: i32) -> isize {
    // SAFETY: 错误号是这个线程自己的。
    unsafe { *errno_at() = errno };
    -1
}

/// 取一个环境变量，由用这个库的程序交来。
pub type Var = fn(&str) -> Option<OsString>;

/// 一条路径落到哪：`~` 换成家目录（没有的照原样），相对的接在 `cwd` 后面。
#[inline(never)]
pub fn resolve(cwd: &Path, given: &str, env: Option<Var>) -> PathBuf {
    if (given == "~" || given.starts_with("~/")) && let Some(h) = env.and_then(|env| env("HOME")) {
        return Path::new(&h).join(given[1..].trim_start_matches('/'));
    }
    cwd.join(given)
}

/// 各系统放根证书的地方，冒号隔开，用头一处有的。整份的依次是 Debian、Arch 一类，Fedora 一类的两处，openSUSE，OpenELEC，Alpine 一类，
/// FreeBSD 的两处，NetBSD；一张一个文件的目录依次是 OpenWrt 一类，Android（14 起另放一处，跟着系统更新），NetBSD。
const BUNDLES: &str = "/etc/ssl/certs/ca-certificates.crt:/etc/pki/tls/certs/ca-bundle.crt:/etc/pki/ca-trust/extracted/pem/tls-ca-bundle.pem:/etc/ssl/ca-bundle.pem:/etc/pki/tls/cacert.pem:/etc/ssl/cert.pem:/usr/local/etc/ssl/cert.pem:/usr/local/share/certs/ca-root-nss.crt:/etc/openssl/certs/ca-certificates.crt";
const LOOSE: &str = "/etc/ssl/certs:/apex/com.android.conscrypt/cacerts:/system/etc/security/cacerts:/etc/openssl/certs";
/// 一个目录里至多看几个文件：设错了的大目录不至于读很久。
const MOST_CERTS: usize = 4096;

/// 信任的根证书，一张一张交给 `f`（DER）。写了 `SSL_CERT_FILE`、`SSL_CERT_DIR`（几个目录，冒号隔开）的只看那里，没有写的看系统的。
/// 一张都没有的交回假。
#[cfg_attr(not(feature = "tls"), allow(dead_code))]
#[cold]
pub fn certificates(f: &mut dyn FnMut(&[u8])) -> bool {
    let own = ["SSL_CERT_FILE", "SSL_CERT_DIR"].map(|name| std::env::var_os(name).unwrap_or_default());
    roots(own.each_ref().map(|v| v.as_ref()), [BUNDLES, LOOSE].map(OsStr::new), f)
}

/// 人另外指定了证书的（见 [`certificates`]）：系统的用不上，不用问。
#[cfg(target_os = "macos")]
#[cfg_attr(test, allow(dead_code))]
#[cold]
pub fn chosen() -> bool {
    let own = ["SSL_CERT_FILE", "SSL_CERT_DIR"].map(|name| std::env::var_os(name).unwrap_or_default());
    settled(own.each_ref().map(|v| v.as_ref()))
}

/// `own` 是那两个环境变量：照 [`roots`]，写了它们以后还看不看系统的，不看的是真。
#[cfg(any(target_os = "macos", test))]
#[lean]
fn settled([file, dirs]: [&OsStr; 2]) -> bool {
    !file.is_empty() || std::env::split_paths(dirs).any(|d| !d.as_os_str().is_empty() && std::fs::read_dir(d).is_ok())
}

/// 见 [`certificates`]：`own` 是两个环境变量，`system` 是系统的两种地方。写了的目录一个都不在的，当没有写。
#[cold]
fn roots(own: [&OsStr; 2], system: [&OsStr; 2], f: &mut dyn FnMut(&[u8])) -> bool {
    let file = (!own[0].is_empty()).then(|| bundle(Path::new(own[0]), f) == Some(true));
    // 写错了的要说：只信另外写的目录，连不上时人找不到原因。
    if file == Some(false) {
        return false;
    }
    let dirs = std::env::split_paths(own[1]).filter(|d| !d.as_os_str().is_empty()).filter_map(|d| loose(&d, f)).reduce(|a, b| a | b);
    if file.or(dirs).is_some() {
        return file.or(dirs) == Some(true);
    }
    everyones(system, f)
}

/// 系统的两种地方里的。macOS 的不读：那份文件里有人自己说了不信任的，要问系统（[`super::roots`]），握手以前问好。
#[inline(always)]
fn everyones(system: [&OsStr; 2], f: &mut dyn FnMut(&[u8])) -> bool {
    #[cfg(target_os = "macos")]
    if system[0] == BUNDLES {
        return false;
    }
    let any = std::env::split_paths(system[0]).find_map(|p| bundle(&p, f)).unwrap_or_else(|| std::env::split_paths(system[1]).any(|d| loose(&d, f) == Some(true)));
    #[cfg(target_os = "android")]
    let any = termux(Path::new(&std::env::var_os("PREFIX").unwrap_or_default()), f) | any;
    any
}

/// 在 Termux 里运行的，系统的以外再信它自己的：它的 OpenSSL、curl 读的那两处，人用 `add-trusted-certificate` 加的也在里面。`prefix` 是它的 `$PREFIX`。
#[cfg(any(target_os = "android", test))]
#[cold]
fn termux(prefix: &Path, f: &mut dyn FnMut(&[u8])) -> bool {
    let tls = prefix.join("etc/tls");
    prefix.is_absolute() && (bundle(&tls.join("cert.pem"), f) == Some(true)) | (loose(&tls.join("certs"), f) == Some(true))
}

/// 一个文件里的证书；交回有没有这个文件，有的，里面有没有证书。
#[cold]
fn bundle(p: &Path, f: &mut dyn FnMut(&[u8])) -> Option<bool> {
    std::fs::File::open(p).ok().map(|mut file| pem(&mut file, f))
}

/// 一个目录里每个文件的证书，交回的同 [`bundle`]。不是文件的（管道）不去读：会一直等。
#[lean]
fn loose(dir: &Path, f: &mut dyn FnMut(&[u8])) -> Option<bool> {
    let all = std::fs::read_dir(dir).ok()?.flatten().take(MOST_CERTS).map(|e| e.path()).filter(|p| p.is_file());
    Some(all.fold(false, |any, p| bundle(&p, f) == Some(true) || any))
}

/// PEM 里的一段一段（BEGIN 和 END 两行中间的 base64）交给 `f`；一段都没有的交回假。别的行随便写什么，最后一行可以没有换行。
#[cfg_attr(not(feature = "tls"), allow(dead_code))]
#[lean]
fn pem(file: &mut dyn std::io::Read, f: &mut dyn FnMut(&[u8])) -> bool {
    let (mut buf, mut der, mut any) = ([0; 4096], Vec::new(), false);
    // `head` 是这一行的头几个字节；`acc` 里攒着 `bits` 位还不够一个字节的。
    let (mut head, mut at, mut inside, mut acc, mut bits) = ([0; 6], 0, false, 0u32, 0);
    loop {
        let n = file.read(&mut buf).unwrap_or(0);
        for &c in if n == 0 { b"\n" } else { &buf[..n] } {
            if c == b'\n' {
                if head.starts_with(b"-----") {
                    if inside && head[5] == b'E' {
                        f(&der);
                        any = true;
                    }
                    der.clear();
                    (inside, acc, bits) = (head[5] == b'B', 0, 0);
                }
                (head, at) = ([0; 6], 0);
                continue;
            }
            if at < head.len() {
                head[at] = c;
                at += 1;
            }
            if !inside || head[0] == b'-' {
                continue;
            }
            let v = match c {
                b'A'..=b'Z' => c - b'A',
                b'a'..=b'z' => c - b'a' + 26,
                b'0'..=b'9' => c - b'0' + 52,
                b'+' => 62,
                b'/' => 63,
                _ => continue,
            };
            (acc, bits) = (acc << 6 | v as u32, bits + 6);
            if bits >= 8 {
                bits -= 8;
                der.push((acc >> bits) as u8);
            }
        }
        if n == 0 {
            return any;
        }
    }
}

/// 名字这样结尾的，系统的打开程序可能会运行它：有的靠装了 wine、java，`.app` 是 macOS 的程序（一个文件夹）。
#[cfg(not(target_os = "macos"))]
const RUNS: &str = "desktop exe msi msp bat cmd lnk url reg hta vbs vbe jar jnlp appimage app";
/// 这里多几种：终端会照着运行命令的，访达会照着里面写的地址去打开别的东西的，自动操作、脚本编辑器会运行的，会安装软件、改系统设置的。
#[cfg(target_os = "macos")]
const RUNS: &str = "desktop exe msi msp bat cmd lnk url reg hta vbs vbe jar jnlp appimage app terminal command inetloc fileloc tool workflow action scpt applescript pkg mobileconfig webloc";
/// 名字看不出来，系统照内容也认得出、会交给 wine、java 一类去运行的。照 freedesktop 的那张表（shared-mime-info 2.5.1），不分大小写。先是这样
/// 开头的（Windows 的程序和快捷方式，Linux 的程序连同 AppImage，批处理，网址文件，注册表文件），空一格以后是开头不远处写着的（hta、jnlp、desktop、jar，UTF-16 的注册表文件：前面有两个字节的记号）。
const SIGNS: &str = "MZ|L\0\0\0|\x7fELF|@echo off|@ echo off|@rem|@set |[InternetShortcut]|[DEFAULT]\r\nBASEURL=|REGEDIT|Windows Registry Editor||<hta:application|<jnlp|[Desktop Entry]|META-INF/MANIFEST.MF|W\0i\0n\0d\0o\0w\0s\0 \0R\0e\0g\0i\0s\0t\0r\0y\0 \0E\0d\0i\0t\0o\0r";

/// 内容看上去是能运行的，不管叫什么名字。读不了的不算，系统也打不开它。
#[cold]
#[inline(never)]
fn runs(to: &str) -> bool {
    let Ok(f) = std::fs::File::open(to) else { return false };
    // 那张表最远看到第 256 个字节，再加上写着的那一句。
    let (mut head, mut kind, mut far) = ([0; 276], [0; 3], 0);
    let n = f.read_at(&mut head, 0).unwrap_or(0);
    // Windows 的安装包、补丁和旧的 Office 文件是同一种容器，根目录上写着是哪一种（[MS-CFB]：第 30 字节是扇区多大，第 48 字节是目录在第几个）。
    if head.starts_with(b"\xd0\xcf\x11\xe0") {
        let dir = u32::from_le_bytes([head[48], head[49], head[50], head[51]]) as u64 + 1;
        let _ = f.read_at(&mut kind, (dir << (head[30] & 15)) + 80);
    }
    matches!(kind, [0x84 | 0x86, 0x10, 0x0c])
        || SIGNS.split('|').any(|sign| {
            far += 256 * sign.is_empty() as usize;
            !sign.is_empty() && crate::base::fmt::find(&head[..n.min(far + sign.len())], sign.as_bytes()).is_some()
        })
}

/// 在界面里点了 `path` 该打开什么：文件、文件夹的真名（一路的符号链接都解开），不在的是 `None`。能运行的不打开它本身，只打开它所在的
/// 文件夹：路径是 AI 写的，点一下不该运行程序。
#[cold]
#[inline(never)]
pub fn to_open(path: &Path) -> Option<String> {
    let path = path.canonicalize().ok()?;
    let m = path.metadata().ok()?;
    let mut to = path.into_os_string().into_string().ok()?;
    // 设备、管道一类的打开了可能有别的作用。
    if !m.is_file() && !m.is_dir() {
        return None;
    }
    let named = to.rsplit_once('.').is_some_and(|(_, end)| RUNS.split(' ').any(|x| end.eq_ignore_ascii_case(x)));
    // 长度是 0 的不读：空的，或者是 `/proc` 里的，那里有的读一下就少一截、有的一直等。
    if named || m.is_file() && (m.permissions().mode() & 0o111 != 0 || m.len() > 0 && runs(&to)) {
        to.truncate(to.rfind('/').unwrap_or(0).max(1));
    }
    Some(to)
}

#[cfg(any(test, feature = "testing"))]
pub fn test_dir(name: &str) -> PathBuf {
    let base = std::env::var_os("YUJIAN_TEST_TMP").map(PathBuf::from).unwrap_or_else(|| {
        Path::new(env!("CARGO_MANIFEST_DIR")).parent().unwrap().join("target/test-tmp")
    });
    let mut id = String::from(name);
    id.push('-');
    crate::base::fmt::num(std::process::id() as u64, &mut id);
    let p = base.join(id);
    let _ = std::fs::remove_dir_all(&p);
    mkdir_p(&p).unwrap();
    p
}

/// 把这个文件从系统的缓存里赶出去，下一次读要等硬盘（内存盘上的赶不走）。
#[cfg(test)]
pub fn cool(path: &Path) {
    let f = std::fs::File::open(path).unwrap();
    f.sync_all().unwrap();
    // SAFETY: 只丢掉写过了盘的缓存。
    #[cfg(not(target_os = "macos"))]
    unsafe { libc::posix_fadvise(f.as_raw_fd(), 0, 0, libc::POSIX_FADV_DONTNEED) };
    // SAFETY: 映射一段只读的文件，丢掉缓存就解开。
    #[cfg(target_os = "macos")]
    unsafe {
        let len = f.metadata().unwrap().len() as usize;
        let at = libc::mmap(core::ptr::null_mut(), len, libc::PROT_READ, libc::MAP_SHARED, f.as_raw_fd(), 0);
        libc::msync(at, len, libc::MS_INVALIDATE);
        libc::munmap(at, len);
    }
}

/// 赶出去，再只把头一页读回来。交回在内存里的有多少字节（内存盘上的赶不走，是整个文件）。
#[cfg(all(test, target_os = "linux"))]
pub fn cool_but_head(path: &Path) -> usize {
    cool(path);
    let f = std::fs::File::open(path).unwrap();
    // SAFETY: 只改这个打开的文件怎么预读。
    unsafe { libc::posix_fadvise(f.as_raw_fd(), 0, 0, libc::POSIX_FADV_RANDOM) };
    read_at(&f, &mut [0], 0).unwrap();
    tests::in_memory(&f, 0).min(f.metadata().unwrap().len() as usize)
}

#[cfg(any(test, feature = "testing"))]
#[cfg_attr(not(test), allow(dead_code, unused_imports))] // 里面的测试没有编进来
pub mod tests {
    use super::*;

    /// `dir` 里放一个临时文件，名字 `name` 后面接着一个没有了的进程的编号，一个多小时没有动过。交回它的编号。
    pub fn orphan(dir: &Path, name: &str) -> u32 {
        let mut dead = std::process::Command::new("true").spawn().unwrap();
        dead.wait().unwrap();
        let f = std::fs::File::create(dir.join(format!("{name}.{}", dead.id()))).unwrap();
        f.set_modified(std::time::SystemTime::now() - std::time::Duration::from_secs(3700)).unwrap();
        dead.id()
    }

    /// [`let_go`]：锁只剩在子进程手里的，等到它没了；这个进程里还有别的句柄开着的，不等。
    /// 读日志不改访问时间，照旧接在末尾写。
    #[cfg(target_os = "linux")]
    #[test]
    fn a_log_is_read_without_touching_its_access_time() {
        let path = test_dir("fsx-atime").join("log.jsonl");
        let file = open_append(&path).unwrap();
        // SAFETY: 只是问。
        let how = unsafe { libc::fcntl(file.as_raw_fd(), libc::F_GETFL) };
        assert_eq!(how & (libc::O_NOATIME | libc::O_APPEND | libc::O_ACCMODE), libc::O_NOATIME | libc::O_APPEND | libc::O_RDWR);
    }

    /// 开来加锁的：能写的开成能写的（网络上的目录只读打开的加不了锁），不让写的照样打得开、锁得上。
    #[test]
    fn a_file_that_cannot_be_written_can_still_be_locked() {
        use std::os::unix::fs::PermissionsExt;
        let path = test_dir("fsx-lock").join("log.jsonl");
        std::fs::write(&path, "一行😀").unwrap();
        for mode in [0o644, 0o444] {
            std::fs::set_permissions(&path, std::fs::Permissions::from_mode(mode)).unwrap();
            let file = open_to_lock(&path).unwrap();
            lock(&file).unwrap();
            assert_eq!(std::io::Write::write(&mut &file, "一".as_bytes()).is_ok(), mode == 0o644, "{mode:o}");
            assert!(lock(&open_to_lock(&path).unwrap()).is_err());
        }
        assert!(open_to_lock(&path.with_file_name("没有")).is_err());
    }

    #[test]
    fn a_lock_left_with_a_child_is_waited_for() {
        let at = test_dir("let-go").join("锁😀");
        let first = std::fs::File::create(&at).unwrap();
        lock(&first).unwrap();
        let mine = std::fs::File::open(&at).unwrap();
        let_go(&mine);
        assert_eq!(lock(&mine).unwrap_err().kind(), std::io::ErrorKind::WouldBlock);
        let mut child = std::process::Command::new("sleep").arg("2").stdin(first).spawn().unwrap();
        assert_eq!(lock(&mine).unwrap_err().kind(), std::io::ErrorKind::WouldBlock);
        let_go(&mine);
        lock(&mine).unwrap();
        child.wait().unwrap();
    }

    /// 链接解开了是哪里；解不开的、空的照原样。路径长得几乎占满一块的也对。
    #[test]
    fn a_path_is_resolved_by_asking_where_it_is() {
        let s = test_dir("real").canonicalize().unwrap();
        let to = s.join("真的 目录😀");
        std::fs::create_dir(&to).unwrap();
        link(&to, &s.join("链接")).unwrap();
        assert_eq!(real(s.join("链接")), to);
        #[cfg(not(target_os = "macos"))]
        assert_eq!(real("/proc/self".into()), Path::new("/proc/self").canonicalize().unwrap());
        assert_eq!([real("/不存在的/目录".into()), real(PathBuf::new())], [PathBuf::from("/不存在的/目录"), PathBuf::new()]);
        // 进得去、列不出来的目录：打不开，照样问得到。
        let allow = |mode| std::fs::set_permissions(&to, std::fs::Permissions::from_mode(mode)).unwrap();
        allow(0o300);
        assert_eq!(real(s.join("链接")), to);
        allow(0o700);
        // 没有人写的管道：打开它会一直等。
        assert!(std::process::Command::new("mkfifo").arg(s.join("管道")).status().unwrap().success());
        std::os::unix::fs::symlink(s.join("管道"), s.join("指着管道")).unwrap();
        assert_eq!(real(s.join("指着管道")), s.join("管道"));
        // 几乎占满的路径。
        let mut deep = s;
        while deep.as_os_str().len() < libc::PATH_MAX as usize * 6 / 7 {
            deep.push("很深很深很深很深很深很深很深很深很深很深😀");
            std::fs::create_dir(&deep).unwrap();
        }
        assert_eq!(real(deep.clone()), deep);
    }

    /// 管道、设备、目录都不去读：不卡住，也不占很多内存。
    #[test]
    fn only_a_plain_file_is_read_from_the_start() {
        let s = test_dir("start");
        let link = |to: &str, at: &str| std::os::unix::fs::symlink(to, s.join(at)).unwrap();
        let read = |name: &str| start(&s.join(name), 100);
        std::fs::write(s.join("好的"), "- 一条😀").unwrap();
        std::fs::write(s.join("长的"), "好".repeat(40)).unwrap();
        link("好的", "链接");
        assert_eq!([read("好的"), read("链接"), read("长的")], ["- 一条😀".as_bytes(), "- 一条😀".as_bytes(), &"好".repeat(40).as_bytes()[..100]]);
        let pipe = std::ffi::CString::new(s.join("管道").as_os_str().as_bytes()).unwrap();
        // SAFETY: 路径以 NUL 结尾。
        assert_eq!(unsafe { libc::mkfifo(pipe.as_ptr(), 0o600) }, 0);
        link("/dev/zero", "零");
        link("没有的", "断的");
        std::fs::create_dir(s.join("目录")).unwrap();
        link("目录", "目录的链接");
        assert!(["没有", "管道", "零", "目录", "断的"].iter().all(|n| read(n).is_empty()));
        let kinds = |follow| ["目录", "目录的链接", "好的", "断的", "没有", "带\0的"].map(|n| kind(&s, n, follow));
        assert_eq!([kinds(true), kinds(false)], [[DIR, DIR, 1, 0, 0, 0], [DIR, 1, 1, 1, 0, 0]]);
    }

    /// 清的只有没了的进程写到一半的：还在的、刚写的、名字不是那样的、目录和链接，一个都不动。
    #[test]
    fn only_what_a_dead_process_left_is_swept() {
        let d = test_dir("sweep");
        // 收走了的一个进程，号不会马上又给别人。
        let (dead, me) = (orphan(&d, "关系😀"), std::process::id());
        let old = std::time::SystemTime::now() - std::time::Duration::from_secs(3700);
        let put = |name: &str, at| {
            let f = std::fs::File::create(d.join(name)).unwrap();
            f.set_modified(at).unwrap();
        };
        let kept = ["关系.tsv".to_string(), format!("自己.{me}"), "内核.1".into(), format!("没有点{dead}"), format!("a.{dead}.tsv"), "a.".into(), "a.0".into(), "a.99999999999".into(), format!("a.-{dead}")];
        kept.iter().for_each(|name| put(name, old));
        put(&format!("刚写的😀.{dead}"), std::time::SystemTime::now());
        for name in [".", "a.1"] {
            put(&format!("{name}.{dead}"), old);
        }
        std::fs::create_dir(d.join(format!("目录.{dead}"))).unwrap();
        std::os::unix::fs::symlink("关系.tsv", d.join(format!("链接.{dead}"))).unwrap();
        assert!(std::process::Command::new("touch").args(["-h", "-t", "200109090146"]).arg(d.join(format!("链接.{dead}"))).status().unwrap().success());
        sweep(&d);
        let mut left: Vec<String> = std::fs::read_dir(&d).unwrap().map(|e| e.unwrap().file_name().into_string().unwrap()).collect();
        let mut want = [&kept[..], &[format!("刚写的😀.{dead}"), format!("目录.{dead}"), format!("链接.{dead}")]].concat();
        left.sort();
        want.sort();
        assert_eq!(left, want);
        sweep(&d.join("没有这个目录"));
    }

    #[test]
    fn a_file_is_exposed_when_every_directory_above_it_lets_others_in() {
        let mode = |p: &Path, m: u32| std::fs::set_permissions(p, std::fs::Permissions::from_mode(m)).unwrap();
        let dir = test_dir("exposed-目录😀");
        let (up, file) = (dir.join("上"), dir.join("上/密钥"));
        mkdir_p(&up).unwrap();
        std::fs::write(&file, "k").unwrap();
        // 上面几级里有别人进不来的，这里怎么放都读不到。
        let above = |bit: u32| dir.ancestors().all(|p| p.metadata().unwrap().mode() & bit != 0);
        mode(&dir, 0o755);
        for (f, d, group, all) in [(0o600, 0o755, false, false), (0o644, 0o700, false, false), (0o644, 0o755, true, true), (0o640, 0o710, true, false), (0o604, 0o701, false, true), (0o640, 0o701, false, false), (0o622, 0o777, false, false)] {
            mode(&file, f);
            mode(&up, d);
            assert_eq!(exposed(&file), group && above(0o010) || all && above(0o001), "{f:o} {d:o}");
        }
        assert!(!exposed(&up.join("没有")));
    }

    #[test]
    fn atomic_write_and_resolve() {
        let d = test_dir("fsx");
        let p = d.join("中文😀.json");
        let tmp = d.join("中文😀.json.tmp");
        write_atomic(&p, &tmp, "一".as_bytes()).unwrap();
        write_atomic(&p, &tmp, "二😀".as_bytes()).unwrap();
        assert_eq!(std::fs::read(&p).unwrap(), "二😀".as_bytes());
        assert!(!tmp.exists());
        assert_eq!(resolve(Path::new("/w"), "a/b", None), Path::new("/w/a/b"));
        assert_eq!(resolve(Path::new("/w"), "/abs", None), Path::new("/abs"));
    }

    /// 几个程序同时改一份配置：一个的都不丢，也不留下 `.new`。
    #[test]
    fn changes_made_at_the_same_time_are_all_kept() {
        let p = test_dir("fsx-together").join("配置😀.toml");
        std::fs::write(&p, "").unwrap();
        std::fs::set_permissions(&p, std::fs::Permissions::from_mode(0o644)).unwrap();
        std::thread::scope(|s| {
            for who in 0..4 {
                let p = &p;
                s.spawn(move || {
                    for n in 0..25 {
                        let line = format!("{who}-{n} = \"中文😀\"\n");
                        // 盘慢的时候，刚放开锁的那一条又先拿到，别的等满一秒，交回来说没有写：照人的做法再存一次。
                        let busy = |r: &std::io::Result<()>| r.as_ref().is_err_and(|e| e.kind() == std::io::ErrorKind::WouldBlock);
                        (0..60).map(|_| rewrite(p, &mut |was| Some([was, &line].concat()))).find(|r| !busy(r)).unwrap().unwrap();
                    }
                });
            }
        });
        let text = std::fs::read_to_string(&p).unwrap();
        let mut got: Vec<_> = text.lines().collect();
        got.sort_unstable();
        got.dedup();
        assert_eq!((got.len(), text.lines().count()), (100, 100));
        assert_eq!(p.metadata().unwrap().mode() & 0o777, 0o644);
        assert_eq!(std::fs::read_dir(p.parent().unwrap()).unwrap().count(), 1);
    }

    /// 拿着锁的一直不放：等一会儿就交回错误，不写；放开以后照样能改。
    #[test]
    fn a_program_that_holds_the_directory_does_not_hold_the_others_for_ever() {
        let p = test_dir("fsx-held").join("配置😀.toml");
        std::fs::write(&p, "旧的😀").unwrap();
        let held = std::fs::File::open(p.parent().unwrap()).unwrap();
        lock(&held).unwrap();
        let (t0, mut asked) = (std::time::Instant::now(), 0);
        let e = rewrite(&p, &mut |_| {
            asked += 1;
            Some("新的".into())
        });
        assert_eq!((e.unwrap_err().raw_os_error(), asked), (Some(libc::EAGAIN), 0));
        assert!((900..20_000).contains(&t0.elapsed().as_millis()), "{:?}", t0.elapsed());
        assert_eq!(std::fs::read_to_string(&p).unwrap(), "旧的😀");
        drop(held);
        rewrite(&p, &mut |was| Some([was, "新的"].concat())).unwrap();
        assert_eq!(std::fs::read_to_string(&p).unwrap(), "旧的😀新的");
    }

    /// 人自己攒的证书文件：末尾没有换行、混着别的字和一行一行的减号、折行不折行，都一张不少。
    #[test]
    fn every_certificate_in_a_file_is_found() {
        const A: &str = "-----BEGIN CERTIFICATE-----\n5LiA\n5byg\n-----END CERTIFICATE-----"; // 「一张」
        const B: &str = "-----BEGIN CERTIFICATE-----\n8J+YgA==\n-----END CERTIFICATE-----"; // 😀
        for (file, want) in [
            (format!("{A}\n{B}\n"), "一张|😀|"),
            (format!("{A}\n{B}"), "一张|😀|"),
            (format!("{A}\n{B}").replace('\n', "\r\n"), "一张|😀|"),
            (format!("CONNECTED(00000003)\n---\nCertificate chain\n 0 s:CN = 中文😀\n{A}\n---\nServer certificate\n---\n{B}\n---"), "一张|😀|"),
            (format!("根证书\n------\n{A}\n-\n{B}"), "一张|😀|"),
            (format!("{}\n{B}", &A[..40]), "😀|"),
            (A[..40].to_owned(), ""),
            (String::new(), ""),
        ] {
            let mut got = String::new();
            let any = pem(&mut file.as_bytes(), &mut |der| got.push_str(&format!("{}|", String::from_utf8_lossy(der))));
            assert_eq!((got.as_str(), any), (want, !want.is_empty()), "{file}");
        }
    }

    #[test]
    fn a_rewritten_file_keeps_its_mode_and_its_link_and_a_failed_one_is_untouched() {
        let d = test_dir("fsx-rewrite");
        let (p, link) = (d.join("还没有的目录/config.toml"), d.join("链接.toml"));
        let mode = |p: &Path| std::fs::metadata(p).unwrap().mode() & 0o777;
        let set = |p: &Path, to: &str| rewrite(p, &mut |was| (was != to).then(|| to.into()));
        // 没有的连目录一起建，只有自己能读。
        set(&p, "一😀").unwrap();
        assert_eq!((std::fs::read_to_string(&p).unwrap().as_str(), mode(&p), mode(p.parent().unwrap())), ("一😀", 0o600, 0o700));
        // 权限照旧，旁边不留下东西；经过链接改的是它指着的那个。
        std::fs::set_permissions(&p, std::fs::Permissions::from_mode(0o644)).unwrap();
        std::os::unix::fs::symlink(&p, &link).unwrap();
        set(&link, "二中文").unwrap();
        assert_eq!((std::fs::read_to_string(&p).unwrap().as_str(), mode(&p), std::fs::read_link(&link).unwrap()), ("二中文", 0o644, p.clone()));
        assert_eq!(std::fs::read_dir(p.parent().unwrap()).unwrap().count(), 1);
        // 一样的不写：还是原来那个文件。
        let was = stat(&p).unwrap();
        set(&p, "二中文").unwrap();
        assert!(stat(&p).unwrap() == was);
        // 换上去以前人又存过一次：照他存的再改，不盖掉。
        let mut n = 0;
        rewrite(&p, &mut |was| {
            n += 1;
            (n == 1).then(|| std::fs::write(&p, "人存的😀\n").unwrap());
            Some([was, "加一行"].concat())
        })
        .unwrap();
        let left = || (std::fs::read_to_string(&p).unwrap(), std::fs::read_dir(p.parent().unwrap()).unwrap().count());
        assert_eq!((left(), n), (("人存的😀\n加一行".into(), 1), 2));
        // 他存的正好就是要改成的：不写了，写了一半的也不留下。
        rewrite(&p, &mut |was| {
            n += 1;
            (n == 3).then(|| std::fs::write(&p, "一样的😀").unwrap());
            Some("一样的😀".into()).filter(|new| new != was)
        })
        .unwrap();
        assert_eq!((left(), n), (("一样的😀".into(), 1), 4));
        // 不是 UTF-8 的不碰。
        std::fs::write(&p, b"\xff\xfe").unwrap();
        assert_eq!(set(&p, "三").unwrap_err().kind(), std::io::ErrorKind::InvalidData);
        assert_eq!(std::fs::read(&p).unwrap(), b"\xff\xfe");
        // 换不上去的（旁边那个名字被一个目录占着）：原来的还在。
        std::fs::write(&p, "四").unwrap();
        std::fs::create_dir(p.with_file_name("config.toml.new")).unwrap();
        assert!(set(&p, "五").is_err());
        assert_eq!(std::fs::read_to_string(&p).unwrap(), "四");
    }

    /// 没有名字的文件：两种建法都不在目录里留东西，上一次没来得及删的也收走了；写进去读得回来。
    #[test]
    fn a_nameless_file_leaves_nothing_behind() {
        let d = test_dir("nameless");
        // 第三个：`/proc` 开不了没有名字的文件，和不支持的文件系统一样。
        for at in [&*d, Path::new(""), Path::new("/proc")] {
            let mut f = nameless(at).unwrap();
            f.write_all("第一段😀".as_bytes()).unwrap();
            f.write_all("，第二段".as_bytes()).unwrap();
            let mut b = [0; 25];
            read_at(&f, &mut b, 0).unwrap();
            assert_eq!((&b[..], std::fs::read_dir(&d).unwrap().count()), ("第一段😀，第二段".as_bytes(), 0));
        }
    }

    /// 文件、文件夹打开它自己；能运行的打开所在的文件夹，换个名字的符号链接绕不过；不在的、设备、管道都不认。
    #[test]
    fn what_can_run_opens_its_folder_instead() {
        let dir = test_dir("to-open").canonicalize().unwrap();
        let at = |name: &str| dir.join(name);
        for name in ["字😀.md", "脚本.sh", "没有执行权限.sh", "a.py", "a.desktop", "b.EXE", "c.msi", "d.Bat", "e.cmd", "f.lnk", "g.jar", "h.url", "desktop", "app"] {
            std::fs::write(at(name), "x").unwrap();
        }
        for name in ["程序😀.app", "平常的文件夹", "a.app.d"] {
            std::fs::create_dir(at(name)).unwrap();
        }
        std::fs::set_permissions(at("脚本.sh"), std::fs::Permissions::from_mode(0o755)).unwrap();
        std::os::unix::fs::symlink(at("a.desktop"), at("看着没事.txt")).unwrap();
        std::os::unix::net::UnixListener::bind(at("s")).unwrap();
        let pipe = std::ffi::CString::new(at("管道").into_os_string().into_encoded_bytes()).unwrap();
        // SAFETY: 路径以零结尾。
        assert_eq!(unsafe { libc::mkfifo(pipe.as_ptr(), 0o600) }, 0);
        for (name, want) in [
            ("字😀.md", Some(at("字😀.md"))),
            ("desktop", Some(at("desktop"))),
            (".", Some(dir.clone())),
            ("脚本.sh", Some(dir.clone())),
            ("a.desktop", Some(dir.clone())),
            ("b.EXE", Some(dir.clone())),
            ("c.msi", Some(dir.clone())),
            ("d.Bat", Some(dir.clone())),
            ("e.cmd", Some(dir.clone())),
            ("f.lnk", Some(dir.clone())),
            ("g.jar", Some(dir.clone())),
            ("h.url", Some(dir.clone())),
            ("程序😀.app", Some(dir.clone())),
            // 脚本没有执行权限的，系统的打开程序拿来编辑，不运行（交给它）。
            ("没有执行权限.sh", Some(at("没有执行权限.sh"))),
            ("a.py", Some(at("a.py"))),
            ("app", Some(at("app"))),
            ("平常的文件夹", Some(at("平常的文件夹"))),
            ("a.app.d", Some(at("a.app.d"))),
            ("看着没事.txt", Some(dir.clone())),
            ("没有.md", None),
            ("s", None),
            ("管道", None),
            ("/dev/null", None),
        ] {
            assert_eq!(to_open(&at(name)).as_deref(), want.as_ref().and_then(|w| w.to_str()), "{name}");
        }
        for end in ["msp", "reg", "HTA", "vbs", "vbe", "jnlp", "AppImage"] {
            let name = at(&format!("结尾是中文😀.{end}"));
            std::fs::write(&name, "x").unwrap();
            assert_eq!(to_open(&name).as_deref(), dir.to_str(), "{end}");
        }
        // 只有 macOS 会照着运行的：别的系统上是普通的文件。
        for end in "command terminal tool workflow action scpt AppleScript pkg mobileconfig inetloc fileloc webloc".split(' ') {
            let name = at(&format!("结尾是中文😀.{end}"));
            std::fs::write(&name, "x").unwrap();
            assert_eq!(to_open(&name).as_deref(), if cfg!(target_os = "macos") { &dir } else { &name }.to_str(), "{end}");
        }
    }

    /// 名字看不出来，系统照内容也会拿去运行的：真的 `gio open` 会把这样的文件交给登记成「运行 Windows 程序」的那个。长得像、不是的照常打开。
    #[test]
    fn what_its_contents_say_can_run_is_not_opened_whatever_its_name() {
        let dir = test_dir("to-open-inside").canonicalize().unwrap();
        // 一个装着东西的容器：扇区 `1 << shift` 字节，目录在第 `sector` 个，根目录是 `kind` 的。
        let ole = |kind: &[u8], shift: u8, sector: u32| {
            let from = (sector as usize + 1) << shift;
            let mut b = vec![0u8; from + 128];
            b[..8].copy_from_slice(b"\xd0\xcf\x11\xe0\xa1\xb1\x1a\xe1");
            b[30] = shift;
            b[48..52].copy_from_slice(&sector.to_le_bytes());
            b[from + 80..from + 80 + kind.len()].copy_from_slice(kind);
            b
        };
        let zip = |first: &str| [&b"PK\x03\x04"[..], &[0; 26], first.as_bytes(), "结尾是中文😀".as_bytes()].concat();
        let far = |text: &str| [&[b' '; 256][..], text.as_bytes()].concat();
        let utf16 = |text: &str| -> Vec<u8> { "\u{feff}".encode_utf16().chain(text.encode_utf16()).flat_map(u16::to_le_bytes).collect() };
        let (msi, msp, doc) = (b"\x84\x10\x0c\0\0\0", b"\x86\x10\x0c\0\0\0", b"\x06\x09\x02\0\0\0");
        for (k, (text, runs)) in [
            ("MZ\x7f\0结尾是中文".into(), true),
            ("MZ".into(), true),
            ("说的是 MZ、@echo off 开头的😀".into(), false),
            ("M".into(), false),
            ("L\0\0\0\x01".into(), true),
            ("L".into(), false),
            ("Logo".into(), false),
            ("\x7fELF\x02\x01\x01\0AI\x02".into(), true),
            ("@Echo Off\r\n".into(), true),
            ("@ECHO".into(), false),
            ("@REM 一句".into(), true),
            ("@import url(a.css);".into(), false),
            ("[InternetShortcut]\r\nURL=file:///c:/x.exe".into(), true),
            ("[default]\r\nBaseURL=http://a/".into(), true),
            ("[Interface]\nAddress = 1".into(), false),
            ("REGEDIT4\r\n\r\n[HKEY_CURRENT_USER\\甲]".into(), true),
            ("Windows Registry Editor Version 5.00\r\n".into(), true),
            (utf16("Windows Registry Editor Version 5.00\r\n结尾是中文😀"), true),
            (utf16("Windows 的说明，结尾是中文😀"), false),
            ("<html><HTA:Application id=x>".into(), true),
            (far("<hta:application"), true),
            ("<?xml version='1.0'?>\n<jnlp spec='1.0'>".into(), true),
            ("# 说明\n[Desktop Entry]\nExec=x".into(), true),
            (zip("META-INF/MANIFEST.MF"), true),
            (zip("META-INF/\0PK\x03\x04 META-INF/MANIFEST.MF"), true),
            (zip("mimetype META-INF/manifest.xml"), false),
            (zip("[Content_Types].xml"), false),
            (ole(msi, 9, 0), true),
            (ole(msi, 12, 3), true),
            (ole(msp, 9, 5), true),
            (ole(doc, 9, 0), false),
            (ole(msi, 9, 0)[..594].into(), false),
            (ole(msi, 9, 0)[..52].into(), false),
            (Vec::new(), false),
            ("#!/bin/sh\necho 结尾是中文😀".into(), false),
            ("# 标题😀".into(), false),
        ]
        .into_iter()
        .enumerate()
        {
            for name in ["说明😀", "a.txt", "v2.v2"] {
                let at = dir.join(name);
                std::fs::write(&at, &text).unwrap();
                assert_eq!(to_open(&at).as_deref(), if runs { &dir } else { &at }.to_str(), "第 {k} 个，{name}");
            }
        }
    }

    /// `/proc` 里的（长度写着 0）不读：有的读一下就少一截，有的一直等。
    #[cfg(target_os = "linux")]
    #[test]
    fn what_says_it_is_empty_is_not_read() {
        let comm = Path::new("/proc/thread-self/comm").canonicalize().unwrap();
        std::fs::write(&comm, "MZ").unwrap();
        assert_eq!(std::fs::read(&comm).unwrap(), b"MZ\n");
        assert_eq!(to_open(&comm).as_deref(), comm.to_str());
    }

    /// 从 `off` 往后有多少字节已经在内存里，按整页算。
    #[cfg(target_os = "linux")]
    pub fn in_memory(f: &std::fs::File, off: usize) -> usize {
        let page = crate::base::split::page();
        let from = off & !(page - 1);
        let len = f.metadata().unwrap().len() as usize - from;
        let mut pages = vec![0u8; len.div_ceil(page)];
        // SAFETY: 映射一段只读的文件，问完就解开；`pages` 一页一个字节。
        unsafe {
            let at = libc::mmap(core::ptr::null_mut(), len, libc::PROT_READ, libc::MAP_SHARED, f.as_raw_fd(), from as libc::off_t);
            assert!(at != libc::MAP_FAILED && libc::mincore(at, len, pages.as_mut_ptr().cast()) == 0);
            libc::munmap(at, len);
        }
        pages.iter().filter(|p| **p & 1 == 1).count() * page
    }

    /// 写了环境变量的只看那里，两个都看；没有写的（目录一个都不在的也算）看系统的头一份整份文件，一份都没有才看目录。
    #[test]
    fn the_roots_come_from_one_file_or_from_a_folder_of_them() {
        let dir = test_dir("fsx-roots");
        let put = |name: &str, all: &str| {
            let p = dir.join(name);
            std::fs::create_dir_all(p.parent().unwrap()).unwrap();
            let each = |c: char| format!("# 证书 {c}😀\n-----BEGIN CERTIFICATE-----\n{}\n-----END CERTIFICATE-----\n", ["YQ==", "Yg==", "Yw==", "ZA=="][c as usize - 'a' as usize]);
            std::fs::write(&p, all.chars().map(each).collect::<String>()).unwrap();
        };
        [("own.pem", "ab"), ("empty.pem", ""), ("dir/1.0", "c"), ("dir/没有证书", ""), ("dir/2.crt", "d"), ("sub/deep/3", "a"), ("none/x", ""), ("sys.pem", "b")].iter().for_each(|(name, all)| put(name, all));
        let to = |list: &str| list.split(' ').filter(|w| !w.is_empty()).map(|w| dir.join(w).to_str().unwrap().to_owned()).collect::<Vec<_>>().join(":");
        for (file, dirs, bundles, loose, want) in [
            ("own.pem", "", "sys.pem", "dir", Some("ab")),
            ("own.pem", "dir", "sys.pem", "", Some("abcd")),
            ("", "dir", "sys.pem", "", Some("cd")),
            ("", "不在 dir", "sys.pem", "", Some("cd")),
            ("", "不在", "不在 sys.pem own.pem", "dir", Some("b")),
            ("", "", "不在", "none dir", Some("cd")),
            // 写错了的不去看系统的：信任的比人说的多，他不会知道。
            ("不在", "", "sys.pem", "dir", None),
            ("empty.pem", "", "sys.pem", "dir", None),
            ("不在", "dir", "sys.pem", "", None),
            ("empty.pem", "dir", "sys.pem", "", None),
            ("own.pem", "none", "sys.pem", "", Some("ab")),
            ("", "none", "sys.pem", "dir", None),
            // 目录里的目录不看。
            ("", "sub", "sys.pem", "", None),
            ("", "", "不在", "不在 none", None),
            ("", "", "", "", None),
        ] {
            let all = [file, dirs, bundles, loose].map(&to);
            let [a, b, c, d] = all.each_ref().map(OsStr::new);
            let mut got = String::new();
            let any = roots([a, b], [c, d], &mut |der| got.push_str(core::str::from_utf8(der).unwrap()));
            let mut got: Vec<_> = got.chars().collect();
            got.sort_unstable();
            assert_eq!((any, got.iter().collect::<String>().as_str()), (want.is_some(), want.unwrap_or("")), "{file} {dirs} {bundles} {loose}");
            // 指定了的不看系统的：和「该不该去问系统」说的是同一回事。
            assert_eq!(settled([a, b]), !file.is_empty() || !matches!(dirs, "" | "不在"), "{file} {dirs}");
        }
        // macOS 的不读系统那份文件：要问的时候没有问到，就是没有。
        #[cfg(target_os = "macos")]
        assert!(!roots([OsStr::new(""); 2], [BUNDLES, LOOSE].map(OsStr::new), &mut |_| ()));
    }

    /// Termux 的两处都读；没有那个变量的、里面是空的、不是绝对路径的（不去翻当前目录），就当没有。
    #[test]
    fn termux_keeps_its_own_roots_in_two_places() {
        let dir = test_dir("fsx-termux");
        for (name, all) in [("都有😀/etc/tls/cert.pem", "YQ=="), ("都有😀/etc/tls/certs/1.0", "Yg=="), ("只有散的/etc/tls/certs/1.0", "Yw=="), ("空的/etc/tls/cert.pem", "")] {
            let p = dir.join(name);
            std::fs::create_dir_all(p.parent().unwrap()).unwrap();
            std::fs::write(p, if all.is_empty() { String::new() } else { format!("-----BEGIN CERTIFICATE-----\n{all}\n-----END CERTIFICATE-----\n") }).unwrap();
        }
        for (prefix, want) in [(dir.join("都有😀"), "ab"), (dir.join("只有散的"), "c"), (dir.join("空的"), ""), (dir.join("没有"), ""), (PathBuf::new(), ""), (PathBuf::from("usr"), "")] {
            let mut got = String::new();
            let any = termux(&prefix, &mut |der| got.push_str(core::str::from_utf8(der).unwrap()));
            assert_eq!((any, got.as_str()), (!want.is_empty(), want), "{}", prefix.display());
        }
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn a_read_that_does_not_wait_never_has_more_than_a_little_on_its_way() {
        let path = test_dir("fsx-ahead").join("大文件");
        const LEN: usize = 12 << 20;
        std::fs::write(&path, vec![b'x'; LEN]).unwrap();
        cool(&path);
        let f = std::fs::File::open(&path).unwrap();
        let ready = |off: u64| in_memory(&f, off as usize);
        if ready(0) == LEN {
            return; // 内存盘：赶不出去。
        }
        let (mut off, mut most, mut buf) = (0, 0, vec![0; 64 << 10]);
        while off < LEN as u64 {
            match read_some(&f, &mut buf, off, false, true) {
                Ok(n) => off += n as u64,
                Err(e) => assert_eq!(e.kind(), std::io::ErrorKind::WouldBlock),
            }
            // 叫了的都到了才数。
            std::thread::sleep(std::time::Duration::from_millis(2));
            most = most.max(if off < LEN as u64 { ready(off) } else { 0 });
        }
        assert!(most > 0 && most as u64 <= 2 * AHEAD + 65536, "{most}");
    }

    #[test]
    fn a_directory_with_something_in_it_is_told_from_an_empty_one() {
        let dir = test_dir("fsx-inhabited");
        assert!(!inhabited(&dir.join("没有")) && !inhabited(&dir));
        let one = dir.join("一个");
        std::fs::create_dir(&one).unwrap();
        assert!(inhabited(&dir));
        std::fs::remove_dir(&one).unwrap();
        assert!(!inhabited(&dir));
    }

    /// 刚写过的末尾、赶出内存以后又接着写的，不等硬盘也读得完：一页比文件系统的一块大的机器上，那一页只有一部分是新的。
    /// 全在内存里的，平常的盘一次也不等。
    #[cfg(target_os = "linux")]
    #[test]
    fn what_was_just_written_is_read_without_waiting_forever() {
        use std::io::Write;
        let path = test_dir("fsx-fresh").join("log.jsonl");
        let near = path.with_file_name("别的");
        std::fs::write(&near, "别的").unwrap();
        let near = std::fs::File::open(&near).unwrap();
        for (cold, len) in [0, 6000, 70_000, 10_300, 116_231, 266_191].into_iter().flat_map(|cold| [1, 100, 4096, 5000, 20_000, 300_000].map(|len| (cold, len))) {
            let _ = std::fs::remove_file(&path);
            std::fs::write(&path, vec![b'a'; cold]).unwrap();
            cool(&path);
            std::fs::OpenOptions::new().append(true).open(&path).unwrap().write_all(&vec![b'b'; len]).unwrap();
            let (f, mut buf, mut got, mut waits) = (std::fs::File::open(&path).unwrap(), vec![0; 64 << 10], Vec::new(), 0);
            while got.len() < cold + len {
                // 旁边一直有别的文件读得到。
                assert_eq!(read_some(&near, &mut [0; 6], 0, false, false).unwrap(), 6);
                match read_some(&f, &mut buf, got.len() as u64, false, true) {
                    Ok(n) => got.extend_from_slice(&buf[..n]),
                    Err(e) => {
                        assert!(e.kind() == std::io::ErrorKind::WouldBlock && waits < 2000, "{cold}+{len}：等了 {waits} 次，{e}");
                        waits += 1;
                        std::thread::sleep(std::time::Duration::from_millis(5));
                    }
                }
            }
            assert!(cold > 0 || waits == 0 || SMALL.load(Relaxed), "{len}：全在内存里，等了 {waits} 次");
            assert!(got[..cold].iter().all(|&b| b == b'a') && got[cold..].iter().all(|&b| b == b'b') && got.len() == cold + len, "{cold}+{len}");
        }
    }
}
