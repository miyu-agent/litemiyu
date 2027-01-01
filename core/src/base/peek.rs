//! 测试用：从外面看一个进程怎么样了。Linux 上读 `/proc`，macOS 上问 `libproc`。

#[cfg(target_os = "macos")]
use super::mac as libc;
use std::path::{Path, PathBuf};

/// 进程 `pid` 的状态（`R`、`S`、`Z`……）；没有了的是 `None`，没有人收的还有。
#[cfg(not(target_os = "macos"))]
pub fn state(pid: u32) -> Option<char> {
    std::fs::read_to_string(format!("/proc/{pid}/stat")).ok()?.rsplit_once(") ")?.1.chars().next()
}
#[cfg(target_os = "macos")]
pub fn state(pid: u32) -> Option<char> {
    // SAFETY: 全零的是合法的；长度如实给出，没有填满的不算。1 是没有人收的也要。
    let one = unsafe {
        let mut one: libc::proc_bsdshortinfo = core::mem::zeroed();
        let len = size_of_val(&one) as i32;
        (libc::proc_pidinfo(pid as i32, libc::PROC_PIDT_SHORTBSDINFO, 1, (&raw mut one).cast(), len) == len).then_some(one)?
    };
    Some(b"IRSTZ"[one.pbsi_status.clamp(1, 5) as usize - 1] as char)
}

/// 进程 `pid` 的命令行和起来时的环境变量，一格一个；没有了、问不到的都是空的。
#[cfg(not(target_os = "macos"))]
pub fn words(pid: u32) -> [Vec<String>; 2] {
    ["cmdline", "environ"].map(|of| {
        let all = std::fs::read(format!("/proc/{pid}/{of}")).unwrap_or_default();
        all.strip_suffix(b"\0").map_or_else(Vec::new, |all| all.split(|&b| b == 0).map(|a| String::from_utf8_lossy(a).into_owned()).collect())
    })
}
#[cfg(target_os = "macos")]
pub fn words(pid: u32) -> [Vec<String>; 2] {
    // 不借 `ps`：它带着 setuid，在 `sandbox-exec` 里起不来。
    let mut all = vec![0u8; 1 << 20];
    let (mut what, mut len) = ([libc::CTL_KERN, libc::KERN_PROCARGS2, pid as i32], all.len());
    // SAFETY: 三个数、`all` 的长度都如实给出，写了多少在 `len` 里。问不到的（别的用户的）出错。
    let got = unsafe { libc::sysctl(what.as_mut_ptr(), 3, all.as_mut_ptr().cast(), &mut len, core::ptr::null_mut(), 0) };
    // 有几个参数，程序的路径，补几个零，然后参数一个挨一个，再后面是环境变量，到空的一格为止。
    let Some((count, rest)) = all[..if got == 0 { len } else { 0 }].split_first_chunk() else { return Default::default() };
    let mut rest = rest.split(|&b| b == 0).skip(1).skip_while(|a| a.is_empty()).map(|a| String::from_utf8_lossy(a).into_owned());
    let args = rest.by_ref().take(i32::from_ne_bytes(*count) as usize).collect();
    [args, rest.take_while(|a| !a.is_empty()).collect()]
}

/// 命令行里写着 `text` 的进程有几个。
#[cfg(not(target_os = "macos"))]
pub fn running(text: &str) -> usize {
    std::fs::read_dir("/proc").unwrap().filter_map(|p| std::fs::read(p.unwrap().path().join("cmdline")).ok()).filter(|c| String::from_utf8_lossy(c).contains(text)).count()
}
#[cfg(target_os = "macos")]
pub fn running(text: &str) -> usize {
    everyone().into_iter().filter(|&pid| words(pid as u32)[0].iter().any(|a| a.contains(text))).count()
}

#[cfg(target_os = "macos")]
fn everyone() -> Vec<i32> {
    let mut all = vec![0i32; 20_000];
    // SAFETY: 长度如实给出，交回有几个。
    let n = unsafe { libc::proc_listallpids(all.as_mut_ptr().cast(), size_of_val(&all[..]) as i32) };
    all.truncate(n.max(0) as usize);
    all
}

/// 工作目录在 `dir` 里的进程。
pub fn inside(dir: &Path) -> Vec<u32> {
    let Ok(dir) = dir.canonicalize() else { return Vec::new() };
    #[cfg(not(target_os = "macos"))]
    let all = std::fs::read_dir("/proc").unwrap().flatten().filter_map(|e| Some((e.file_name().to_str()?.parse().ok()?, std::fs::read_link(e.path().join("cwd")).ok()?)));
    #[cfg(target_os = "macos")]
    let all = everyone().into_iter().filter_map(|pid| {
        // `struct proc_vnodepathinfo`：工作目录、根目录各一份，一份是 152 个字节的别的，再是路径。
        let mut b = [0u8; 2352];
        // SAFETY: 长度如实给出，没有填满的不算。
        let n = unsafe { libc::proc_pidinfo(pid, 9, 0, b.as_mut_ptr().cast(), 2352) };
        let at = &b[152..1176];
        (n == 2352).then(|| (pid as u32, PathBuf::from(String::from_utf8_lossy(&at[..at.iter().position(|&b| b == 0).unwrap_or(0)]).into_owned())))
    });
    all.filter(|(_, at): &(u32, PathBuf)| at.starts_with(&dir)).map(|(pid, _)| pid).collect()
}

/// 还在跑，不是只剩一个没有人收的号。
pub fn alive(pid: u32) -> bool {
    state(pid).is_some_and(|s| s != 'Z')
}

/// 结束 `pid` 那一组。号是从文件里读来的，先核对：还在跑，工作目录还在 `dir` 里；不是了的（早就退出，号给了别人）不碰。
pub fn end(pid: u32, dir: &Path) {
    if pid > 1 && inside(dir).contains(&pid) {
        super::sys::kill_group(pid);
    }
}

/// `group` 那一组里还有没有在跑的。
#[cfg(not(target_os = "macos"))]
pub fn busy(group: u32) -> bool {
    // 第三格是哪一组。没了、还没收走的不算。
    let of = |s: String| s.rsplit_once(") ").is_some_and(|(_, s)| !s.starts_with('Z') && s.split(' ').nth(2) == Some(&group.to_string()));
    std::fs::read_dir("/proc").unwrap().flatten().filter_map(|p| std::fs::read_to_string(p.path().join("stat")).ok()).any(of)
}
#[cfg(target_os = "macos")]
pub fn busy(group: u32) -> bool {
    const PROC_PGRP_ONLY: u32 = 2;
    let mut all = [0i32; 1000];
    // SAFETY: 长度如实给出，交回填了几个字节。
    let n = unsafe { libc::proc_listpids(PROC_PGRP_ONLY, group, all.as_mut_ptr().cast(), size_of_val(&all) as i32) };
    all[..n.max(0) as usize / 4].iter().any(|&p| alive(p as u32))
}

/// 本进程开着的描述符，各指着哪里（管道、套接字的是它们的编号，同一个的一样）。
#[cfg(not(target_os = "macos"))]
pub fn opened() -> Vec<(i32, PathBuf)> {
    let all = std::fs::read_dir("/proc/self/fd").unwrap().flatten();
    all.filter_map(|e| Some((e.file_name().to_str()?.parse().ok()?, std::fs::read_link(e.path()).ok()?))).collect()
}
#[cfg(target_os = "macos")]
pub fn opened() -> Vec<(i32, PathBuf)> {
    let all = std::fs::read_dir("/dev/fd").unwrap().flatten().filter_map(|e| e.file_name().to_str()?.parse().ok());
    all.filter_map(|fd: i32| {
        // SAFETY: 系统至多写 `path` 那么长，`st`、`at` 由系统填好；长度如实给出。
        unsafe {
            let mut st: libc::stat = core::mem::zeroed();
            if libc::fstat(fd, &mut st) != 0 {
                return None;
            }
            let mut path = [0u8; 1024];
            let to = match st.st_mode & libc::S_IFMT {
                libc::S_IFSOCK => {
                    let (mut at, mut len): (libc::sockaddr_in, _) = (core::mem::zeroed(), size_of::<libc::sockaddr_in>() as u32);
                    libc::getsockname(fd, (&raw mut at).cast(), &mut len);
                    format!("socket:[{}]", u16::from_be(at.sin_port))
                }
                libc::S_IFIFO => format!("pipe:[{}]", st.st_ino),
                _ if libc::fcntl(fd, libc::F_GETPATH, path.as_mut_ptr()) == 0 => String::from_utf8_lossy(&path[..path.iter().position(|&b| b == 0)?]).into_owned(),
                _ => format!("#{}", st.st_ino),
            };
            Some((fd, to.into()))
        }
    })
    .collect()
}

/// 文件的权限，写成平常的三个数字。
pub fn mode(path: &Path) -> String {
    format!("{:o}", std::os::unix::fs::PermissionsExt::mode(&std::fs::metadata(path).unwrap().permissions()) & 0o7777)
}

/// 这个描述符的读写不等，换程序时关上。
pub fn set_up(fd: i32) -> bool {
    // SAFETY: 只问它的标记。
    unsafe { libc::fcntl(fd, libc::F_GETFL) & libc::O_NONBLOCK != 0 && libc::fcntl(fd, libc::F_GETFD) & libc::FD_CLOEXEC != 0 }
}

/// 数不数得出 [`eaten`]。
pub const COUNTS: bool = cfg!(not(target_os = "macos"));

/// 这个线程到现在从文件里读了多少字节、读了几次。macOS 说不出来，一直是 0：查读得多不多的那几处，只有 Linux 上查得出。
pub fn eaten() -> (u64, u64) {
    #[cfg(target_os = "macos")]
    return (0, 0);
    #[cfg(not(target_os = "macos"))]
    {
        let io = std::fs::read_to_string("/proc/thread-self/io").unwrap();
        let of = |name: &str| io.lines().find_map(|l| l.strip_prefix(name)).unwrap().parse().unwrap();
        (of("rchar: "), of("syscr: "))
    }
}

/// 这条线程用掉了多少毫秒的处理器：机器再忙也不跟着变长。
pub fn cpu_ms() -> u64 {
    // SAFETY: 全零的是合法的，只往里写。
    unsafe {
        let mut t: libc::timespec = core::mem::zeroed();
        assert_eq!(libc::clock_gettime(libc::CLOCK_THREAD_CPUTIME_ID, &mut t), 0);
        t.tv_sec as u64 * 1000 + t.tv_nsec as u64 / 1_000_000
    }
}

/// 进程 `pid` 到现在醒过几次。
#[cfg(not(target_os = "macos"))]
pub fn wakes(pid: u32) -> u64 {
    let tasks = std::fs::read_dir(format!("/proc/{pid}/task")).unwrap();
    tasks.map(|t| std::fs::read_to_string(t.unwrap().path().join("status")).unwrap()).map(|s| s.split_once("\nvoluntary_ctxt_switches:").unwrap().1.trim().split('\n').next().unwrap().parse::<u64>().unwrap()).sum()
}
#[cfg(target_os = "macos")]
pub fn wakes(pid: u32) -> u64 {
    // SAFETY: 全零的是合法的；长度如实给出。
    unsafe {
        let mut one: libc::proc_taskinfo = core::mem::zeroed();
        let len = size_of_val(&one) as i32;
        assert_eq!(libc::proc_pidinfo(pid as i32, libc::PROC_PIDTASKINFO, 0, (&raw mut one).cast(), len), len);
        one.pti_csw as u64
    }
}

/// 进程 `pid` 的内存，占得最多的时候是多少 kB。
#[cfg(not(target_os = "macos"))]
pub fn most(pid: u32) -> u64 {
    let status = std::fs::read_to_string(format!("/proc/{pid}/status")).unwrap();
    status.split_once("VmHWM:").unwrap().1.trim().split(' ').next().unwrap().parse().unwrap()
}
#[cfg(target_os = "macos")]
pub fn most(pid: u32) -> u64 {
    // SAFETY: 全零的是合法的，由系统填好。
    unsafe {
        let mut one: libc::rusage_info_v4 = core::mem::zeroed();
        assert_eq!(libc::proc_pid_rusage(pid as i32, libc::RUSAGE_INFO_V4, (&raw mut one).cast()), 0);
        one.ri_lifetime_max_phys_footprint >> 10
    }
}
