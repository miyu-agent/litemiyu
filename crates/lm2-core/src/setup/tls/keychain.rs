//! macOS 上读钥匙串挪到子进程里（KC-1，2026-12-07）：读钥匙串（Security.framework 的信任设置；原来经 `rustls-native-certs`，
//! MC-4 起经 `lm2-macmem` 的 `trusted_roots`，用到时才 `dlopen` 那两个框架，对话进程不再装它们）以后，
//! 分配器的小块区里留下 3.9 MB 还不回去的脏页（一半是 Security 自己留着的对象，一半是读完放掉、散在还有活块的页里的小块；
//! `malloc_zone_pressure_relief` 交回 0 字节）。对话进程不再调它，改起一个短命的子进程（这个程序自己，头一个参数是 [`SUB`]）读，
//! 把证书（DER）一张张经标准输出交回，读完就退，那几 MB 跟着子进程还给系统。
//!
//! 交回的格式：头一行 [`MAGIC`] 加版本号加换行（版本对不上的当失败：程序文件升级换掉了），接着每张证书四个字节的长度（大端）
//! 再跟证书本身，最后是长度 0。张数至多 [`MAX_CERTS`]、每张至多 [`MAX_CERT`] 字节、一共至多 [`MAX_TOTAL`] 字节，超了当失败。
//!
//! 什么时候起：不设 `SSL_CERT_FILE`、`SSL_CERT_DIR` 的 macOS 上，会连网的几个入口（全屏界面、`ask`、ACP、shell 集成的后台进程）
//! 起来时就在后台起它（[`prefetch`]），第一次建连接时多半已经读完；没读完的等它（子进程自己有 [`TIMEOUT`]）。别的入口（设置页
//! 测试连接、拉模型列表）要用时当场起。起不来、子进程失败、到点没读完、交回的不对，都退回在这个进程里读（改前的做法，那几 MB
//! 回来了），原因记一行在状态目录的 [`FALLBACK_LOG`]。单元测试的程序没有子进程的入口，直接在进程里读，不记。
//!
//! 子进程不跟着对话进程停、也不会一直留着（KL-1，2026-12-10 帮手一百八十二）：它自成一组（[`run`]），对话进程那一组收到的停止信号
//! （全屏界面 `Ctrl+Z` 整组发的 `SIGTSTP`，在后台读写终端时整组收到的 `SIGTTIN`、`SIGTTOU`）停不住它。原来它和对话进程同组，
//! 刚起来就碰上这种信号的话跟着停住；对话进程这时被杀掉、又没有人给那一组发 `SIGCONT`，它就一直停在那里（测试收尾时看到过）。
//! 另外它起来满 [`LIFETIME`] 还没退的自己退（[`entry`]）：起的一方早就不等了（[`TIMEOUT`]），交回的没人要。
//!
//! 只在 macOS 上编进程序；格式和起子进程、读回来的那几段在别的系统上只给单元测试编（换成假的子进程演各种坏情况）。

// 别的系统上只给单元测试编：起子进程、提前起的那几段只有 macOS 的程序走。
#![cfg_attr(
    not(target_os = "macos"),
    allow(dead_code, reason = "别的系统上只给单元测试编")
)]

use std::io::{self, Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::{Condvar, Mutex, PoisonError};
use std::time::{Duration, Instant};

use rustls_pki_types::CertificateDer;

/// 子进程认的第一个参数。
pub const SUB: &str = "__litemiyu_keychain";
/// 交回的头一行的开头（后面跟版本号和换行）。
const MAGIC: &str = "litemiyu-keychain 1 ";
/// 至多几张。
const MAX_CERTS: usize = 4096;
/// 一张至多多少字节。
const MAX_CERT: usize = 64 * 1024;
/// 一共至多多少字节（头一行另算）。
const MAX_TOTAL: usize = 8 * 1024 * 1024;
/// 起的一方最多等多久（读一次钥匙串 84～91 ms，机器忙、`trustd` 慢时留足余量）。
const TIMEOUT: Duration = Duration::from_secs(5);
/// 子进程起来以后最多活多久：比起的一方等的 [`TIMEOUT`] 长一倍，到点还没退的（卡在读钥匙串里、写不出去）自己退。
const LIFETIME: Duration = Duration::from_secs(10);
/// 退回在这个进程里读时记原因的文件（状态目录里）。
pub const FALLBACK_LOG: &str = "keychain-fallback.log";
/// 测试的口子：起这个程序当读钥匙串的子进程（演起不来、子进程出错、交回的不对）。
const TEST_PROGRAM: &str = "LITEMIYU_TEST_KEYCHAIN_PROGRAM";

/// 读到的证书。
pub type Certs = Vec<CertificateDer<'static>>;

/// 这个程序有子进程的入口（`main.rs` 调过 [`entry`]）。
#[cfg(target_os = "macos")]
static ENTRY: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// 提前起的那一份：还没起、在读、读完了（结果等第一次建连接时取走）。
enum Ahead {
    Idle,
    Running,
    Done(Result<Certs, String>),
}

static AHEAD: Mutex<Ahead> = Mutex::new(Ahead::Idle);
static AHEAD_DONE: Condvar = Condvar::new();

/// 子进程的入口（`crates/lm2/src/main.rs` 头几件事里调）：命令行是 `<程序> __litemiyu_keychain` 的，读钥匙串、照格式写到标准
/// 输出、交回退出码；别的命令行交回 `None`，照常往下走（顺带记下这个程序有子进程的入口）。
#[cfg(target_os = "macos")]
#[optimize(size)]
pub fn entry() -> Option<std::process::ExitCode> {
    use std::ffi::OsStr;
    use std::process::ExitCode;
    if std::env::args_os().nth(1).as_deref() != Some(OsStr::new(SUB)) {
        ENTRY.store(true, std::sync::atomic::Ordering::Relaxed);
        return None;
    }
    // 活够 [`LIFETIME`] 还没退的自己退（`SIGKILL` 给自己：卡在哪儿都停得下，也不跑退出时的收尾）。起的一方还在的话早就到点、
    // 杀过它了；起的一方被杀掉的，没人再收它。看门的线程起不来的照样读。
    drop(std::thread::Builder::new().stack_size(16 * 1024).spawn(|| {
        std::thread::sleep(LIFETIME);
        let _ =
            rustix::process::kill_process(rustix::process::getpid(), rustix::process::Signal::KILL);
    }));
    // 两个框架打不开的当失败（起的一方退回在进程里读，那一路同样打不开就退回系统的证书库）。
    let Some(found) = lm2_macmem::trusted_roots() else {
        return Some(ExitCode::from(2));
    };
    let ders: Vec<&[u8]> = found.iter().map(Vec::as_slice).collect();
    let Some(out) = encode(&ders) else {
        return Some(ExitCode::from(2));
    };
    let mut stdout = io::stdout().lock();
    match stdout.write_all(&out).and_then(|()| stdout.flush()) {
        Ok(()) => Some(ExitCode::SUCCESS),
        Err(_) => Some(ExitCode::from(2)),
    }
}

/// 照格式写：张数、大小超了上限的交回 `None`（不交一份会被对方当成不对的）。
pub(super) fn encode(ders: &[&[u8]]) -> Option<Vec<u8>> {
    let total: usize = ders.iter().map(|d| d.len() + 4).sum();
    if ders.len() > MAX_CERTS || total + 4 > MAX_TOTAL || ders.iter().any(|d| d.len() > MAX_CERT) {
        return None;
    }
    let mut out = Vec::with_capacity(MAGIC.len() + 16 + total + 4);
    out.extend_from_slice(MAGIC.as_bytes());
    out.extend_from_slice(env!("CARGO_PKG_VERSION").as_bytes());
    out.push(b'\n');
    for der in ders.iter().filter(|d| !d.is_empty()) {
        out.extend_from_slice(&u32::try_from(der.len()).ok()?.to_be_bytes());
        out.extend_from_slice(der);
    }
    out.extend_from_slice(&0u32.to_be_bytes());
    Some(out)
}

/// 读回来的不信：头一行要对上（连版本号），每张的长度在上限里，以长度 0 收尾、后面不许再有字节。
pub(super) fn decode(bytes: &[u8]) -> Result<Certs, String> {
    let head = format!("{MAGIC}{}\n", env!("CARGO_PKG_VERSION"));
    let mut rest = bytes
        .strip_prefix(head.as_bytes())
        .ok_or("the keychain process answered with an unknown header")?;
    let mut certs = Vec::new();
    loop {
        let (len, after) = rest
            .split_first_chunk::<4>()
            .ok_or("the keychain process answer ended early")?;
        let len = usize::try_from(u32::from_be_bytes(*len)).map_err(|e| e.to_string())?;
        if len == 0 {
            if !after.is_empty() {
                return Err("the keychain process answer has bytes after its end".into());
            }
            return Ok(certs);
        }
        if len > MAX_CERT || certs.len() >= MAX_CERTS {
            return Err("the keychain process answer is over its limits".into());
        }
        let der = after
            .get(..len)
            .ok_or("the keychain process answer ended inside a certificate")?;
        certs.push(CertificateDer::from(der.to_vec()));
        rest = &after[len..];
    }
}

/// 不设 `SSL_CERT_FILE`、`SSL_CERT_DIR` 的（同旧程序用的 `rustls-native-certs` 的认法：设了、哪怕是空的，就只读那里，不读钥匙串）。
pub(super) fn keychain_wanted() -> bool {
    std::env::var_os("SSL_CERT_FILE").is_none() && std::env::var_os("SSL_CERT_DIR").is_none()
}

/// 会连网的入口起来时调：要读钥匙串的，在后台先起子进程读（结果留给第一次建连接，[`certs`]）。已经起过的、不读钥匙串的、
/// 没有子进程入口的（单元测试）什么都不做。
pub fn prefetch() {
    if !has_entry() || !keychain_wanted() {
        return;
    }
    let mut ahead = AHEAD.lock().unwrap_or_else(PoisonError::into_inner);
    if !matches!(*ahead, Ahead::Idle) {
        return;
    }
    let started = std::thread::Builder::new()
        .name("keychain".into())
        .stack_size(64 * 1024)
        .spawn(|| {
            let got = run(&own());
            *AHEAD.lock().unwrap_or_else(PoisonError::into_inner) = Ahead::Done(got);
            AHEAD_DONE.notify_all();
        });
    if started.is_ok() {
        *ahead = Ahead::Running;
    }
}

/// 这个程序有子进程的入口。
fn has_entry() -> bool {
    #[cfg(target_os = "macos")]
    {
        ENTRY.load(std::sync::atomic::Ordering::Relaxed)
    }
    #[cfg(not(target_os = "macos"))]
    false
}

/// 钥匙串里的证书：有子进程入口的经子进程（提前起了的等它读完、取走它的结果，没起的当场起）；`Err` 是子进程那一路不成（起不来、
/// 失败、到点、交回的不对），调的一方退回在这个进程里读、记一行（[`note_fallback`]）。没有子进程入口的（单元测试）交回 `None`：
/// 直接在进程里读，不记。
pub(super) fn certs() -> Option<Result<Certs, String>> {
    if !has_entry() {
        return None;
    }
    let mut ahead = AHEAD.lock().unwrap_or_else(PoisonError::into_inner);
    while matches!(*ahead, Ahead::Running) {
        ahead = AHEAD_DONE
            .wait(ahead)
            .unwrap_or_else(PoisonError::into_inner);
    }
    if let Ahead::Done(got) = std::mem::replace(&mut *ahead, Ahead::Idle) {
        return Some(got);
    }
    drop(ahead);
    Some(run(&own()))
}

/// 这一个程序文件（测试换成假的）。
fn own() -> PathBuf {
    match std::env::var_os(TEST_PROGRAM) {
        Some(program) => PathBuf::from(program),
        None => std::env::current_exe().unwrap_or_else(|_| PathBuf::from("litemiyu")),
    }
}

/// 起 `program`（头一个参数 [`SUB`]）读、核对交回的：起不来、退出码不是 0、到点、读多了、格式不对的交回原因。子进程自成一组
/// （见模块的说明）：给这个进程所在的组发的停止信号停不住它，终端上按的 `Ctrl+C` 也到不了它（它不碰终端；这边没了，它写不出去就退）。
pub(super) fn run(program: &Path) -> Result<Certs, String> {
    use std::os::unix::process::CommandExt;
    let mut child = Command::new(program)
        .arg(SUB)
        .process_group(0)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .map_err(|e| format!("could not start the keychain process: {e}"))?;
    let until = Instant::now() + TIMEOUT;
    let got = child.stdout.take().map(|out| read_until(out, until));
    let got = match got {
        Some(Ok(bytes)) => Ok(bytes),
        Some(Err(why)) => {
            drop(child.kill());
            Err(why)
        }
        None => Err("the keychain process has no output".to_owned()),
    };
    let status = child.wait().map_err(|e| e.to_string())?;
    let bytes = got?;
    if !status.success() {
        return Err(format!("the keychain process failed ({status})"));
    }
    decode(&bytes)
}

/// 读到头（至多 [`MAX_TOTAL`] 加头一行）；到点、读多了、读不了的交回原因。等的时候睡在 `poll` 上，不轮询。
fn read_until(mut out: std::process::ChildStdout, until: Instant) -> Result<Vec<u8>, String> {
    use rustix::event::{PollFd, PollFlags, Timespec, poll};
    let limit = MAX_TOTAL + 256;
    let mut bytes = Vec::new();
    let mut chunk = vec![0u8; 16 * 1024];
    loop {
        let left = until.saturating_duration_since(Instant::now());
        if left.is_zero() {
            return Err("the keychain process took too long".into());
        }
        let timeout = Timespec::try_from(left).map_err(|e| e.to_string())?;
        let mut fds = [PollFd::new(&out, PollFlags::IN)];
        match poll(&mut fds, Some(&timeout)) {
            Ok(0) => return Err("the keychain process took too long".into()),
            Ok(_) => {}
            Err(rustix::io::Errno::INTR) => continue,
            Err(e) => return Err(e.to_string()),
        }
        match out.read(&mut chunk) {
            Ok(0) => return Ok(bytes),
            Ok(n) => {
                bytes.extend_from_slice(&chunk[..n]);
                if bytes.len() > limit {
                    return Err("the keychain process wrote too much".into());
                }
            }
            Err(e) if e.kind() == io::ErrorKind::Interrupted => {}
            Err(e) => return Err(e.to_string()),
        }
    }
}

/// 退回在这个进程里读时记一行（时刻、版本、原因）到状态目录的 [`FALLBACK_LOG`]。应急模式不写盘；写不进的不管。
pub(super) fn note_fallback(why: &str) {
    if crate::rescue::on() {
        return;
    }
    if let Ok(paths) = crate::setup::Paths::from_env() {
        note_in(&paths.state, why);
    }
}

/// [`note_fallback`] 写进 `state` 这个目录（测试指到自己的目录）。
pub(super) fn note_in(state: &Path, why: &str) {
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_secs());
    let line = format!(
        "{now} {} read the keychain in this process instead of the keychain process: {why}\n",
        env!("CARGO_PKG_VERSION")
    );
    if crate::private::dirs(state).is_ok()
        && let Ok(mut file) = crate::private::options()
            .create(true)
            .append(true)
            .open(state.join(FALLBACK_LOG))
        && file.write_all(line.as_bytes()).is_err()
    {}
}

#[cfg(test)]
mod tests;
