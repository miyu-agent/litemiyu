//! 长时间开着的入口起来时让系统的分配器省着用内存（MC-4，2026-12-08 帮手一百六十三）。
//!
//! **为什么。** macOS 的分配器为了多线程快，给每个 CPU 核各留一份小块的缓存（magazine），放掉的块先留在各自的缓存里、整页不还。
//! 核多的机器上一个进程手里空着的脏页就多：Mac Studio（M4 Max）上全屏界面说完一句，程序真正活着的分配只有约 290 kB（`heap`），
//! 分配器那一块却有 1.7 MB 脏页，`phys_footprint` 3024 kB。系统的分配器认两个环境变量（`man malloc`）：`MallocMaxMagazines=1`
//! 只留一份缓存，`MallocSpaceEfficient=1` 照省空间的路数放块、空了就还。两个一起设，同一处是 1904～1920 kB（3 遍）；`ask` 回一段
//! 120 kB 的回答，用时、CPU 和不设的在浮动以内（15 遍中位数）。
//!
//! **怎么设。** 分配器在进程里头一次分配以前读环境变量，程序自己起来以后再设没用。所以在 `main` 最前面（别的线程起来以前），
//! 没设过的换上设好的环境、带同样的参数 `exec` 自己一次；`exec` 进来的那一份看到记号 [`THRIFTY`]，把这三个变量从自己的环境里删掉，
//! 往下照常走：之后起的命令、子进程（工具跑的 shell、MCP 服务、编辑器）拿到的环境和原来一样，不受影响。人自己设了这两个变量的
//! 任何一个，照人的，不动。`exec` 不成的照原样跑。进程号不变（`exec` 不换进程）。
//!
//! **不让分配器在终端上说话。** 设了 `MallocMaxMagazines` 的进程，分配器起来时往标准错误上印一行
//! `litemiyu(<进程号>,0x…) malloc: Maximum magazines set to 1`（标准错误是终端时才印；`MallocSpaceEfficient` 不印）：全屏界面、
//! shell 集成的 `/tui` 起来时这一行留在人的终端上（CI-1，2026-12-10，GitHub 的 macOS 上和借来的 Mac 上都看到）。所以 `exec` 以前
//! 把标准错误另存到一个描述符上、标准错误换成 `/dev/null`，记号的值写那个描述符（`stderr:<号>`）；`exec` 进来的那一份在 `main`
//! 最前面把标准错误换回来、关掉另存的那个（分配器在 `main` 以前起来，那一行进了 `/dev/null`）。`exec` 不成的当场换回来。
//!
//! 只给长时间开着的入口（全屏界面、配置界面、ACP、shell 集成的后台进程）：一次 `exec` 多花约 1～2 ms，`ask`、`--version` 这种
//! 一下就完的不值得。

use std::ffi::{CString, OsStr, OsString};
use std::os::unix::ffi::OsStringExt;

/// `exec` 进来的那一份认的记号（环境变量的名字）。值是 [`SAVED`] 加上 `exec` 以前另存标准错误的那个描述符的号。
pub const THRIFTY: &str = "LITEMIYU_THRIFTY_MALLOC";

/// 记号的值的开头。
const SAVED: &str = "stderr:";

/// 设给分配器的两个环境变量。
const SETTINGS: [(&str, &str); 2] = [("MallocSpaceEfficient", "1"), ("MallocMaxMagazines", "1")];

/// 在 `main` 最前面调（别的线程起来以前）：还没设的换上设好的环境 `exec` 自己（成了就不回来）；`exec` 进来的那一份把记号和两个
/// 变量从环境里删掉；人自己设过的、`exec` 不成的什么都不做。交回这一份是不是照省着的设法起来的。
pub fn thrifty() -> bool {
    if let Some(marker) = std::env::var_os(THRIFTY) {
        if let Some(saved) = marker
            .to_str()
            .and_then(|m| m.strip_prefix(SAVED))
            .and_then(|n| n.parse::<libc::c_int>().ok())
        {
            restore_stderr(saved);
        }
        for name in [THRIFTY, SETTINGS[0].0, SETTINGS[1].0] {
            // SAFETY: 在 `main` 最前面、别的线程起来以前调（见上），这时没有别的线程同时读写环境。
            #[allow(unsafe_code, reason = "见上面的 SAFETY")]
            unsafe {
                std::env::remove_var(name);
            }
        }
        return true;
    }
    if SETTINGS
        .iter()
        .any(|(name, _)| std::env::var_os(name).is_some())
    {
        return false;
    }
    let Ok(program) = std::env::current_exe() else {
        return false;
    };
    let Some(program) = c_string(program.as_os_str()) else {
        return false;
    };
    let Some(args) = std::env::args_os()
        .map(|a| c_string(&a))
        .collect::<Option<Vec<_>>>()
    else {
        return false;
    };
    let mut environment: Vec<CString> = Vec::new();
    for (name, value) in std::env::vars_os() {
        let mut pair = name;
        pair.push("=");
        pair.push(value);
        let Some(pair) = c_string(&pair) else {
            return false;
        };
        environment.push(pair);
    }
    let Some(saved) = save_stderr() else {
        return false;
    };
    for (name, value) in SETTINGS {
        environment.push(CString::new(format!("{name}={value}")).expect("常量里没有零字节"));
    }
    environment.push(CString::new(format!("{THRIFTY}={SAVED}{saved}")).expect("常量里没有零字节"));
    let args: Vec<*const libc::c_char> = args
        .iter()
        .map(|a| a.as_ptr())
        .chain([std::ptr::null()])
        .collect();
    let environment: Vec<*const libc::c_char> = environment
        .iter()
        .map(|e| e.as_ptr())
        .chain([std::ptr::null()])
        .collect();
    quiet_stderr();
    // SAFETY: 三个都是以零结尾的字符串（数组以空指针收尾），在这一调用期间都活着；`execve` 成了不回来，不成的交回 -1，什么都没改。
    #[allow(unsafe_code, reason = "见上面的 SAFETY")]
    let _failed = unsafe { libc::execve(program.as_ptr(), args.as_ptr(), environment.as_ptr()) };
    restore_stderr(saved);
    false
}

/// 把标准错误另存一份（号不小于 3，不带 `FD_CLOEXEC`：`exec` 以后还在）；标准错误没开着的交回 `None`。
fn save_stderr() -> Option<libc::c_int> {
    // SAFETY: `fcntl(F_DUPFD)` 只复制描述符 2（没开着的交回 -1），不碰内存。
    #[allow(unsafe_code, reason = "见上面的 SAFETY")]
    let saved = unsafe { libc::fcntl(libc::STDERR_FILENO, libc::F_DUPFD, 3) };
    (saved >= 3).then_some(saved)
}

/// 标准错误换成 `/dev/null`（换成的描述符 2 不带 `FD_CLOEXEC`，`exec` 进来的那一份接着用）。打不开的照旧。
fn quiet_stderr() {
    use std::os::fd::AsRawFd;
    let Ok(null) = std::fs::OpenOptions::new().write(true).open("/dev/null") else {
        return;
    };
    // SAFETY: 两个都是开着的描述符（`null` 在这一调用期间活着）；`dup2` 只让 2 指向 `/dev/null`，不碰内存。
    #[allow(unsafe_code, reason = "见上面的 SAFETY")]
    let _ = unsafe { libc::dup2(null.as_raw_fd(), libc::STDERR_FILENO) };
}

/// 把另存的 `saved` 换回标准错误、关掉它。不是 3 以上的号不动；换不回去的（不是开着的描述符）也不关。
fn restore_stderr(saved: libc::c_int) {
    if saved < 3 {
        return;
    }
    // SAFETY: `dup2`、`close` 只动描述符表、不碰内存；`saved` 是 `exec` 以前另存标准错误的那一个（记号里写的号），换回去以后
    // 再关；这时在 `main` 最前面、别的线程起来以前，没有别人同时用这个号。
    #[allow(unsafe_code, reason = "见上面的 SAFETY")]
    unsafe {
        if libc::dup2(saved, libc::STDERR_FILENO) == libc::STDERR_FILENO {
            libc::close(saved);
        }
    }
}

/// 带零字节的（系统本来就不会给）交回 `None`。
fn c_string(text: &OsStr) -> Option<CString> {
    CString::new(OsString::from(text).into_vec()).ok()
}

#[cfg(test)]
mod tests {
    use std::ffi::OsStr;
    use std::os::unix::ffi::OsStrExt;

    use super::c_string;

    #[test]
    fn strings_with_a_zero_byte_are_refused() {
        assert_eq!(
            c_string(OsStr::new("a=1")).expect("没有零字节").as_bytes(),
            b"a=1"
        );
        assert!(c_string(OsStr::from_bytes(b"a\0b")).is_none());
    }
}
