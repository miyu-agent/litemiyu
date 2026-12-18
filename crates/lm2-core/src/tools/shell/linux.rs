//! 手机上的「Linux 环境」（2026-12-04 帮手六十五，AD-53；应用仓库 `docs/03-Linux环境.md`、约定「六续」第十六节）：应用装好发行版、
//! 开着开关时，AI 的命令经 PRoot 进那个发行版里跑。怎么进去由应用写进一份规格文件（路径在环境变量 [`SPEC_VAR`] 里），核心不认
//! 发行版、不拼 PRoot 的参数，只照规格起：`argv… -w <工作目录> <shell> [--noprofile --norc] -c <固定的一句>`，命令原文照旧放在
//! 环境变量里（[`super::program`]）。每起一条命令先看一眼规格（[`mode`]：`stat` 一下，大小、修改时刻、inode 没变的照上次读的），
//! 应用换了发行版、关了开关，下一条命令就照新的。
//!
//! 规格没有、第一行是 `off`：照旧在 Android 的 sh 里跑。第一行是 `on` 但读不懂、PRoot 不在：照旧在 Android 的 sh 里跑，命令的
//! 输出前面另说一句（[`note`]），不悄悄失败。规格里的东西只当一个个参数交给 `execve`，不经 shell 拼。
//!
//! 只在 Android 的程序（和本机的测试）里编：电脑上的程序里没有这一段。

use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::{Arc, Mutex, PoisonError};

#[cfg(test)]
mod tests;

/// 应用给的规格文件的路径。
pub(crate) const SPEC_VAR: &str = "LITEMIYU_LINUX_SPEC";
/// 应用给的 `run.sh` 的路径：命令在 Android 的 sh 里跑时原样交给命令。
pub(crate) const RUN_VAR: &str = "LITEMIYU_LINUX_RUN";
/// 命令在 Linux 环境里跑时交给它的：发行版的编号。
pub(crate) const INSIDE_VAR: &str = "LITEMIYU_LINUX";
/// 规格文件最大多少字节。
const MAX_BYTES: u64 = 64 * 1024;
/// 给模型看的名字、装软件的命令最长几个字。
const MAX_CHARS: usize = 64;

/// 读懂了的规格（`on` 的）。
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Spec {
    pub(crate) id: String,
    /// 给模型看的名字（清理过：一行、没有控制字符、反引号和花括号，最多 [`MAX_CHARS`] 个字）。
    pub(crate) name: String,
    /// PRoot 和它的参数，头一格是 PRoot 程序的绝对路径。
    pub(crate) argv: Vec<String>,
    /// 给 PRoot 进程的环境变量，照先后。
    pub(crate) env: Vec<(String, String)>,
    /// 进去以后用的 shell（根文件系统里的绝对路径）。
    pub(crate) shell: String,
    /// 装软件的命令开头（清理同 `name`）。
    pub(crate) install: Option<String>,
}

/// 这时命令在哪跑。
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Mode {
    /// Android 的 sh（没给规格、没装、关着）。
    Android,
    /// 规格里那个发行版。
    Linux(Arc<Spec>),
    /// 开着但用不了：照旧在 Android 的 sh 里跑，这是原因（英文，给模型、也给人看）。
    Broken(String),
}

#[cfg(test)]
thread_local! {
    /// 测试的口子：这条线程上 [`mode`] 照它交（不读环境变量）。
    pub(crate) static FORCED: std::cell::RefCell<Option<Mode>> = const { std::cell::RefCell::new(None) };
}

/// 文件的身份：设备、inode、大小、修改时刻（秒、纳秒）。
type Key = (u64, u64, u64, i64, i64);

/// 上次读的：哪个文件、它的身份、读出来的。
struct Cached {
    path: PathBuf,
    key: Key,
    read: Result<Option<Arc<Spec>>, String>,
}

static CACHE: Mutex<Option<Cached>> = Mutex::new(None);

/// 这时命令在哪跑：照环境变量 [`SPEC_VAR`] 指的规格文件看。
pub(crate) fn mode() -> Mode {
    #[cfg(test)]
    if let Some(forced) = FORCED.with(|f| f.borrow().clone()) {
        return forced;
    }
    match std::env::var_os(SPEC_VAR) {
        Some(path) if !path.is_empty() => read_at(Path::new(&path)),
        _ => Mode::Android,
    }
}

/// 照 `path` 这份规格看（文件没变的照上次读的）。
pub(crate) fn read_at(path: &Path) -> Mode {
    use std::os::unix::fs::MetadataExt;
    let meta = match std::fs::metadata(path) {
        Ok(meta) => meta,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Mode::Android,
        Err(e) => return Mode::Broken(unreadable(path, &e)),
    };
    let key = (
        meta.dev(),
        meta.ino(),
        meta.len(),
        meta.mtime(),
        meta.mtime_nsec(),
    );
    let read = {
        let mut cache = CACHE.lock().unwrap_or_else(PoisonError::into_inner);
        match cache.as_ref().filter(|c| c.path == path && c.key == key) {
            Some(c) => c.read.clone(),
            None => {
                let read = load(path, meta.len());
                *cache = Some(Cached {
                    path: path.to_path_buf(),
                    key,
                    read: read.clone(),
                });
                read
            }
        }
    };
    match read {
        Err(why) => Mode::Broken(why),
        Ok(None) => Mode::Android,
        Ok(Some(spec)) if Path::new(&spec.argv[0]).is_file() => Mode::Linux(spec),
        Ok(Some(spec)) => Mode::Broken(format!("PRoot is not at {}", spec.argv[0])),
    }
}

fn unreadable(path: &Path, e: &std::io::Error) -> String {
    format!("the file {} cannot be read: {e}", path.display())
}

/// 读出来、读懂：`off` 的、读的那一下文件刚被删掉的是 `None`。
fn load(path: &Path, len: u64) -> Result<Option<Arc<Spec>>, String> {
    let shown = path.display().to_string();
    if len > MAX_BYTES {
        return Err(format!("{shown} is larger than 64 KiB"));
    }
    let bytes = match std::fs::read(path) {
        Ok(bytes) => bytes,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(unreadable(path, &e)),
    };
    parse(&bytes, &shown).map(|spec| spec.map(Arc::new))
}

/// 读懂规格的原文（`file` 是写进原因里的文件名）：`off` 的是 `None`；读不懂的交回原因（英文）。
pub(crate) fn parse(bytes: &[u8], file: &str) -> Result<Option<Spec>, String> {
    if bytes.len() as u64 > MAX_BYTES {
        return Err(format!("{file} is larger than 64 KiB"));
    }
    let text = std::str::from_utf8(bytes).map_err(|_| format!("{file} is not UTF-8 text"))?;
    let bad = |n: usize, why: &str| format!("line {n} of {file} is not understood ({why})");
    let mut lines = text.split('\n');
    match lines.next().unwrap_or_default() {
        "off" => return Ok(None),
        "on" => {}
        _ => return Err(bad(1, "the first line must be on or off")),
    }
    let (mut id, mut name, mut shell, mut install) = (None, None, None, None);
    let mut argv: Option<Vec<String>> = None;
    let mut env = Vec::new();
    for (i, line) in lines.enumerate() {
        let n = i + 2;
        if line.is_empty() {
            continue;
        }
        if line.contains(['\r', '\0']) {
            return Err(bad(n, "it has a carriage return or a NUL"));
        }
        let mut cells = line.split('\t');
        let key = cells.next().unwrap_or_default();
        let rest: Vec<&str> = cells.collect();
        match key {
            "id" | "name" | "shell" | "install" => {
                let [value] = rest.as_slice() else {
                    return Err(bad(n, "it needs exactly one value"));
                };
                if value.is_empty() {
                    return Err(bad(n, "the value is empty"));
                }
                let slot = match key {
                    "id" => &mut id,
                    "name" => &mut name,
                    "shell" => &mut shell,
                    _ => &mut install,
                };
                if slot.is_some() {
                    return Err(bad(n, "it appears twice"));
                }
                *slot = Some((*value).to_owned());
            }
            "argv" => {
                if argv.is_some() {
                    return Err(bad(n, "it appears twice"));
                }
                if rest.is_empty() || rest.iter().any(|a| a.is_empty()) {
                    return Err(bad(n, "an argument is empty"));
                }
                if !rest[0].starts_with('/') {
                    return Err(bad(n, "the program is not an absolute path"));
                }
                argv = Some(rest.iter().map(|a| (*a).to_owned()).collect());
            }
            "env" => {
                let [var, value] = rest.as_slice() else {
                    return Err(bad(n, "it needs a name and a value"));
                };
                if var.is_empty() || var.contains('=') {
                    return Err(bad(n, "the name is empty or has ="));
                }
                env.push(((*var).to_owned(), (*value).to_owned()));
            }
            // 认不得的行留给以后加的。
            _ => {}
        }
    }
    let need = |v: Option<String>, key: &str| v.ok_or_else(|| format!("{file} has no {key} line"));
    let shell = need(shell, "shell")?;
    if !shell.starts_with('/') {
        return Err(format!("the shell in {file} is not an absolute path"));
    }
    Ok(Some(Spec {
        id: need(id, "id")?,
        name: clean(&need(name, "name")?),
        argv: argv.ok_or_else(|| format!("{file} has no argv line"))?,
        env,
        shell,
        install: install.map(|i| clean(&i)),
    }))
}

/// 进系统提示的字：一行、控制字符换成空格、反引号换成单引号、花括号去掉（模板里的格子是花括号），最多 [`MAX_CHARS`] 个字。
fn clean(text: &str) -> String {
    let spaced: String = text
        .chars()
        .filter(|c| !matches!(c, '{' | '}'))
        .map(|c| match c {
            '`' => '\'',
            c if c.is_control() => ' ',
            c => c,
        })
        .collect();
    spaced
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .chars()
        .take(MAX_CHARS)
        .collect()
}

/// 进去以后的 shell 是不是 bash（带 `--noprofile --norc`，工具说明写 bash）。
fn bash(shell: &str) -> bool {
    Path::new(shell).file_name().is_some_and(|n| n == "bash")
}

/// 工具说明、报错里写的 shell 名字：Linux 环境里照规格，别的照这台机器的（Android 上是 `sh`）。
pub(crate) fn shell_name(mode: &Mode) -> &'static str {
    match mode {
        Mode::Linux(spec) if bash(&spec.shell) => "bash",
        Mode::Linux(_) => "sh",
        _ => super::program::this().name(),
    }
}

/// 在规格的发行版里、`cwd` 下跑 `script` 的命令（新的会话里自成一组，[`super::alone`]）。环境：去掉核心自己的每一个，只设规格的
/// `env`，再设同 Android 的 sh 里那几个（[`super::env`]）、这一轮的 `told`、[`INSIDE_VAR`]，最后是放命令原文的那一个。
pub(crate) fn command(
    spec: &Spec,
    script: &str,
    cwd: &Path,
    told: &[(&'static str, String)],
) -> Command {
    let mut logical = Command::new(&spec.argv[0]);
    logical
        .args(&spec.argv[1..])
        .arg("-w")
        .arg(cwd)
        .arg(&spec.shell);
    if bash(&spec.shell) {
        logical.args(["--noprofile", "--norc"]);
    }
    logical.args(["-c", super::program::RUN]);
    // 不用 `env_clear`：跳板（`alone::command`）只抄得到一个个设上、去掉的。
    for (name, _) in std::env::vars_os() {
        logical.env_remove(name);
    }
    logical.envs(spec.env.iter().map(|(k, v)| (k, v)));
    logical.envs(super::env::SET.iter().copied());
    logical.envs(told.iter().map(|(k, v)| (k, v)));
    logical.env(INSIDE_VAR, &spec.id);
    logical.env(super::program::COMMAND, script);
    let mut c = super::alone::command(logical);
    c.current_dir(cwd).stdin(Stdio::null());
    c
}

/// 命令在 Android 的 sh 里跑时：应用给了 `run.sh` 的路径的，原样交给命令（环境里 `LITEMIYU_*` 先前都去掉了）。
pub(crate) fn pass_run(c: &mut Command) {
    if let Some(run) = std::env::var_os(RUN_VAR).filter(|r| !r.is_empty()) {
        c.env(RUN_VAR, run);
    }
}

/// 开着但用不了的那一句（放在命令的输出最前面）；别的是 `None`。
pub(crate) fn note(mode: &Mode) -> Option<String> {
    let Mode::Broken(why) = mode else {
        return None;
    };
    Some(crate::jobs::render::fill(
        include_str!(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../resources/software/basesystem/shell/linux-fallback.txt"
        )),
        &[("why", why)],
    ))
}

/// 先看这时用不用得了（[`note`]），再跑 `start`（放到后台），起来了的输出前面接上那一句。
pub(crate) fn noting(start: impl FnOnce() -> super::Done) -> super::Done {
    let note = note(&mode());
    noted(start(), note.as_deref())
}

/// 照 [`note`] 在起来了的这一步（后台命令已开始、到时挪到了后台）的输出前面接上那一句；没起来的不接。
pub(crate) fn noted(mut done: super::Done, note: Option<&str>) -> super::Done {
    if let Some(note) = note.filter(|_| done.ok) {
        done.output.insert_str(0, note);
    }
    done
}

/// 前台的命令跑到时挪到了后台（`shell/moved`，输出是「已挪到后台」那一句）：照 [`noted`] 接上那一句。
pub(crate) fn moved(output: String, job: String, note: Option<&str>) -> super::Done {
    let said = crate::tools::said("shell/moved", &[("job", job)]);
    noted(crate::tools::ok(output, said), note)
}

/// 前台跑完了的命令的输出前面接上 [`note`] 那一句（没有的不接）。
pub(crate) fn prefix(output: &mut String, note: Option<&str>) {
    if let Some(note) = note {
        output.insert_str(0, note);
    }
}
