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
//! 只给长时间开着的入口（全屏界面、配置界面、ACP、shell 集成的后台进程）：一次 `exec` 多花约 1～2 ms，`ask`、`--version` 这种
//! 一下就完的不值得。

use std::ffi::{CString, OsStr, OsString};
use std::os::unix::ffi::OsStringExt;

/// `exec` 进来的那一份认的记号（环境变量的名字）。
pub const THRIFTY: &str = "LITEMIYU_THRIFTY_MALLOC";

/// 设给分配器的两个环境变量。
const SETTINGS: [(&str, &str); 2] = [("MallocSpaceEfficient", "1"), ("MallocMaxMagazines", "1")];

/// 在 `main` 最前面调（别的线程起来以前）：还没设的换上设好的环境 `exec` 自己（成了就不回来）；`exec` 进来的那一份把记号和两个
/// 变量从环境里删掉；人自己设过的、`exec` 不成的什么都不做。交回这一份是不是照省着的设法起来的。
pub fn thrifty() -> bool {
    if std::env::var_os(THRIFTY).is_some() {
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
    for (name, value) in SETTINGS.iter().chain(&[(THRIFTY, "1")]) {
        environment.push(CString::new(format!("{name}={value}")).expect("常量里没有零字节"));
    }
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
    // SAFETY: 三个都是以零结尾的字符串（数组以空指针收尾），在这一调用期间都活着；`execve` 成了不回来，不成的交回 -1，什么都没改。
    #[allow(unsafe_code, reason = "见上面的 SAFETY")]
    let _failed = unsafe { libc::execve(program.as_ptr(), args.as_ptr(), environment.as_ptr()) };
    false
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
