//! tools 目录里一件工具的说明（CT-4）：`<程序> --help` 的输出。
//!
//! - 跑法：同 `tool <名>`（[`super::command`]，Android 上脚本交给解释器读）；标准输入是空的，标准输出接管道，标准错误丢掉；工作目录、环境照调它的命令（`litemiyu tool` 在会话的 shell 里，所以
//!   就是 shell 的）；自成一组，限时 [`LIMIT`]，到时整组杀掉；最多读 [`MOST`] 字节，读满了不再等、整组杀掉，读到的照常用。
//! - 只列名字的（交回 `None`）：退出码不是 0（读满了以后杀掉的不算）、超时、没有输出、输出不是 UTF-8 或带 NUL。
//! - 缓存：缓存目录的 `tool-help/<路径的 FNV-1a>`，头一行是路径，第二行是修改时间、大小、inode 和有没有说明，后面是全文。
//!   这几样都对得上才用，不然重跑、重写（先写临时文件再改名，几个命令同时写也不会读到半份）。
//! - 几件一起要的（[`all`]）一起起，在一条线程里轮着读。

use std::io::Read;
use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};
use std::process::{Child, Stdio};
use std::time::{Duration, Instant};

/// `--help` 最多跑多久。
pub const LIMIT: Duration = Duration::from_secs(3);
/// 最多读多少字节。
pub const MOST: usize = 64 * 1024;
/// 列出来的第一行最多几个字（按字符数）。
pub const LINE_CHARS: usize = 200;
/// 同时跑几件。
const AT_ONCE: usize = 8;

/// 说明全文的第一行（去掉两头空白，第一个有字的行，最多 [`LINE_CHARS`] 个字）。
pub fn first_line(text: &str) -> &str {
    let line = text
        .lines()
        .map(str::trim)
        .find(|l| !l.is_empty())
        .unwrap_or_default();
    match line.char_indices().nth(LINE_CHARS) {
        Some((at, _)) => &line[..at],
        None => line,
    }
}

/// 缓存文件在哪。
fn cache_file(cache: &Path, tool: &Path) -> PathBuf {
    let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
    for b in tool.as_os_str().as_encoded_bytes() {
        hash ^= u64::from(*b);
        hash = hash.wrapping_mul(0x0100_0000_01b3);
    }
    cache.join("tool-help").join(format!("{hash:016x}"))
}

/// 文件的样子：修改时间（秒、纳秒）、大小、inode。
fn stamp(tool: &Path) -> Option<String> {
    let m = std::fs::metadata(tool).ok()?;
    Some(format!(
        "{}.{:09} {} {}",
        m.mtime(),
        m.mtime_nsec(),
        m.size(),
        m.ino()
    ))
}

/// 缓存里有、对得上的：`Some(说明)`（`说明` 是 `None` 的是只列名字）。
fn cached(cache: &Path, tool: &Path, stamp: &str) -> Option<Option<String>> {
    let text = std::fs::read_to_string(cache_file(cache, tool)).ok()?;
    let (path, rest) = text.split_once('\n')?;
    let (head, body) = rest.split_once('\n')?;
    let (st, has) = head.rsplit_once(' ')?;
    (path == tool.to_str()? && st == stamp).then(|| (has == "1").then(|| body.to_owned()))
}

fn store(cache: &Path, tool: &Path, stamp: &str, help: Option<&str>) {
    let Some(path) = tool.to_str() else { return };
    let file = cache_file(cache, tool);
    let Some(dir) = file.parent() else { return };
    if std::fs::create_dir_all(dir).is_err() {
        return;
    }
    let text = format!(
        "{path}\n{stamp} {}\n{}",
        u8::from(help.is_some()),
        help.unwrap_or_default()
    );
    let Some(name) = file.file_name().and_then(|n| n.to_str()) else {
        return;
    };
    let tmp = dir.join(format!(".{name}.{}", std::process::id()));
    if std::fs::write(&tmp, text).is_ok() && std::fs::rename(&tmp, &file).is_err() {
        let _ = std::fs::remove_file(&tmp);
    }
}

/// 一件跑着的。
struct Running {
    child: Child,
    out: Vec<u8>,
    full: bool,
}

fn start(tool: &Path) -> Option<Running> {
    use std::os::unix::process::CommandExt;
    let spawn = || {
        super::command(tool)
            .arg("--help")
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .process_group(0)
            .spawn()
    };
    // 刚写好的文件可能还有别的进程开着写（ETXTBSY，比如同一个程序里别的线程正好在起子进程）：稍等再试几次。
    let mut tries = 0;
    let mut child = loop {
        match spawn() {
            Err(e)
                if e.raw_os_error() == Some(rustix::io::Errno::TXTBSY.raw_os_error())
                    && tries < 10 =>
            {
                tries += 1;
                std::thread::sleep(Duration::from_millis(20));
            }
            other => break other.ok()?,
        }
    };
    let fd = child.stdout.as_ref()?;
    let flags = rustix::fs::fcntl_getfl(fd).ok()?;
    if rustix::fs::fcntl_setfl(fd, flags | rustix::fs::OFlags::NONBLOCK).is_err() {
        kill(&mut child);
        return None;
    }
    Some(Running {
        child,
        out: Vec::new(),
        full: false,
    })
}

fn kill(child: &mut Child) {
    crate::tools::shell::alone::kill_group(child);
    let _ = child.wait();
}

/// 读一圈：读到头（对方关了）、读满了的交回真。
fn pump(r: &mut Running) -> bool {
    let Some(out) = r.child.stdout.as_mut() else {
        return true;
    };
    let mut buf = [0u8; 8192];
    loop {
        match out.read(&mut buf) {
            Ok(0) => return true,
            Ok(n) => {
                let room = MOST - r.out.len();
                r.out.extend_from_slice(&buf[..n.min(room)]);
                if r.out.len() >= MOST {
                    r.full = true;
                    return true;
                }
            }
            Err(e) if e.kind() == std::io::ErrorKind::Interrupted => {}
            Err(_) => return false,
        }
    }
}

/// 跑完的一件读成说明：`by` 是限时到的时刻（读到头了、程序还没退的等到那时，过了就杀掉，算超时）。
fn finish(mut r: Running, by: Instant) -> Option<String> {
    let status = loop {
        if r.full {
            kill(&mut r.child);
            break None;
        }
        match r.child.try_wait() {
            Ok(Some(status)) => break Some(status),
            Ok(None) if Instant::now() < by => std::thread::sleep(Duration::from_millis(5)),
            _ => {
                kill(&mut r.child);
                return None;
            }
        }
    };
    if !(r.full || status.is_some_and(|s| s.success())) || r.out.contains(&0) {
        return None;
    }
    let mut out = r.out;
    if r.full {
        // 读满了的截在字的边界上。
        let cut = match std::str::from_utf8(&out) {
            Ok(_) => out.len(),
            Err(e) if e.error_len().is_none() => e.valid_up_to(),
            Err(_) => return None,
        };
        out.truncate(cut);
    }
    let text = String::from_utf8(out).ok()?;
    (!first_line(&text).is_empty()).then_some(text)
}

/// 几件的说明（同 `tools` 的先后）：缓存里对得上的照缓存，别的一起跑。
pub fn all(tools: &[&Path], cache: &Path) -> Vec<Option<String>> {
    let mut out: Vec<Option<String>> = vec![None; tools.len()];
    let mut todo: Vec<(usize, String)> = Vec::new();
    for (at, tool) in tools.iter().enumerate() {
        let Some(st) = stamp(tool) else { continue };
        match cached(cache, tool, &st) {
            Some(help) => out[at] = help,
            None => todo.push((at, st)),
        }
    }
    for batch in todo.chunks(AT_ONCE) {
        let since = Instant::now();
        let mut running: Vec<(usize, &str, Option<Running>)> = batch
            .iter()
            .map(|(at, st)| (*at, st.as_str(), start(tools[*at])))
            .collect();
        loop {
            let by = since + LIMIT;
            let late = Instant::now() >= by;
            let mut left = 0;
            for (at, st, slot) in &mut running {
                let Some(r) = slot.as_mut() else { continue };
                let over = pump(r);
                if over || late {
                    let mut r = slot.take().expect("上面看过");
                    let help = match over {
                        true => finish(r, by),
                        false => {
                            kill(&mut r.child);
                            None
                        }
                    };
                    // 超时的也记下：文件没变，下次跑还是一样，不回回多等几秒。
                    store(cache, tools[*at], st, help.as_deref());
                    out[*at] = help;
                } else {
                    left += 1;
                }
            }
            if left == 0 {
                break;
            }
            std::thread::sleep(Duration::from_millis(5));
        }
    }
    out
}

#[cfg(test)]
#[path = "help_tests.rs"]
mod tests;
