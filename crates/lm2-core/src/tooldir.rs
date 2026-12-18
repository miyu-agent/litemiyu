//! tools 目录（CT-4，2026-12-14）：放一个可执行文件就是装上一件工具，删掉就是卸载。模型在 shell 里用
//! `"$LITEMIYU_BIN" tool <名> 参数…` 调它，参数原样交给那个程序执行（`lm2/src/cli/tool/dir.rs`）；它是普通程序，不经会话的通道，
//! 不归预设管。
//!
//! - 两级（[`Dirs`]）：项目级是会话工作目录往上第一层有 `.git` 的那一层（没有的就是工作目录本身，同以前找 `AGENTS.md` 的找法）
//!   下面的 [`PROJECT`]；全局级是配置目录下的 `tools/`。同名的项目级优先。
//! - 环境变量 [`PATH_VAR`]（CT-27）：会话进程环境里冒号隔开的几个目录，插在项目级和全局级之间，照书写的先后（[`path_dirs`]）。
//!   只认绝对路径，空项、相对路径跳过（不当成当前目录，这一点有意不照 `PATH`）；不存在、读不了的安静跳过。同一个目录出现两次、
//!   和固定的某一级是同一个目录的只扫一次，照先出现的那一级算（[`scan_all`]）。由会话这一头读（[`Dirs::with_env`]），命令那一头经
//!   `Op::Dirs` 要，不读自己的环境。
//! - 随程序装的（CT-10，第三级，[`bundled_dir`]）：联网的 `web` 不编进程序，原文在仓库的 `assets/tools/web`，随发行包和各种包
//!   放在程序文件旁边的 `tools/`。只读，优先级最低：两级目录里有同名的以那一件为准，`tool list` 里写明这一件被盖住了。它归开关管：
//!   全局的 `features.<名字>` 和预设里同名的一项都开着才有（[`bundled_on`]），关掉的不列、调了答「没有这件命令」。
//! - 认哪些（[`scan`]）：普通文件（符号链接照它指的文件算），有执行位，名字是 UTF-8、不以 `.`、`-` 开头、没有空白。
//! - Android 上没有执行位、开头是 `#!` 的普通文件也算（AD-110，`tooldir/launch.rs` 的 `counts`）：共享存储（FUSE，挂载带
//!   `noexec`）上的文件权限固定、`chmod +x` 设不上，执行照 AD-103 交给解释器读，用不着执行位。
//! - 和自带的命令、MCP 的命令同名的，自带的优先（[`reserved`] 和会话交的工具说明），`tool list` 里写明被盖住了。
//! - 说明（[`help`]）：`<程序> --help` 的输出，`list` 取第一行、`search` 查全文；按文件的修改时间、大小、inode 缓存在缓存目录的
//!   `tool-help/` 下，变了才重跑。跑 `--help` 就是执行这个程序。
//! - 界面：每一步结束、回合开始时扫一遍，和上一次比（[`Seen`]），多了、少了的交给界面提一句（`turn.rs` 的 `Event::ToolsChanged`）。

use std::path::{Path, PathBuf};

pub mod help;
#[cfg(any(test, target_os = "android"))]
pub mod launch;

/// 执行 tools 目录里的一件 `tool` 的命令（`tool <名>` 和取说明的 `--help` 都照它起）：电脑上直接执行这个文件。Android 上应用
/// 进程执行不了自己数据目录里的文件，照 `tooldir/launch.rs` 把脚本交给解释器读（AD-103）。
#[cfg(not(target_os = "android"))]
pub fn command(tool: &Path) -> std::process::Command {
    std::process::Command::new(tool)
}

/// 同上（Android）。
#[cfg(target_os = "android")]
pub fn command(tool: &Path) -> std::process::Command {
    launch::command(tool, Path::new(crate::tools::shell::program::SYSTEM_SH))
}

/// 项目级的 tools 目录，相对项目根。
pub const PROJECT: &str = ".litemiyu/tools";

/// 另加 tools 目录的环境变量（CT-27）。
pub const PATH_VAR: &str = "LITEMIYU_TOOL_PATH";

/// [`PATH_VAR`] 的值 `value`（没设的是 `None`）拆成目录：冒号隔开，照书写的先后；只留绝对路径（空项、相对路径跳过），写不成一行
/// 的（不是 UTF-8、带换行，`Op::Dirs` 一行一项交不过去）也跳过，会话、命令两头认的一样。重复的留着，扫的时候只扫一次。
pub fn path_dirs(value: Option<&std::ffi::OsStr>) -> Vec<PathBuf> {
    let Some(value) = value else {
        return Vec::new();
    };
    std::env::split_paths(value)
        .filter(|p| p.is_absolute() && p.to_str().is_some_and(|s| !s.contains('\n')))
        .collect()
}

/// 两级目录，加上随程序装的那一级（CT-10）。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Dirs {
    pub project: PathBuf,
    pub global: PathBuf,
    /// [`PATH_VAR`] 里的目录（CT-27，[`path_dirs`]），排在 `project` 和 `global` 之间。
    pub extra: Vec<PathBuf>,
    /// 随程序装的目录（[`bundled_dir`]）；没装的、不归它算的（界面的增删提示）是 `None`。
    pub bundled: Option<PathBuf>,
    /// 随程序装的里面开着的几件的名字（[`bundled_on`]）；不在里面的不认。
    pub on: Vec<String>,
}

impl Dirs {
    /// 照会话的工作目录 `cwd` 和配置目录 `config` 定两处。
    pub fn of(cwd: &Path, config: &Path) -> Dirs {
        let root = cwd
            .ancestors()
            .find(|dir| dir.join(".git").exists())
            .unwrap_or(cwd);
        Dirs {
            project: root.join(PROJECT),
            global: config.join("tools"),
            extra: Vec::new(),
            bundled: None,
            on: Vec::new(),
        }
    }

    /// 同一个 `Dirs`，`extra` 换成这个进程（会话那一头）环境里 [`PATH_VAR`] 的目录。
    pub fn with_env(mut self) -> Dirs {
        self.extra = path_dirs(std::env::var_os(PATH_VAR).as_deref());
        self
    }

    /// 要扫的几级，照先后：项目级、`extra`、全局级（真的是项目级）。同一个目录（解开符号链接以后相同；解不开的照写法比）只留
    /// 头一次出现的；交回的第二项是留下的几级的真实位置，随程序装的那一级照它判是不是已经扫过。
    fn levels(&self) -> (Vec<(&Path, bool)>, Vec<PathBuf>) {
        let all = std::iter::once((self.project.as_path(), true))
            .chain(self.extra.iter().map(|d| (d.as_path(), false)))
            .chain(std::iter::once((self.global.as_path(), false)));
        let mut kept = Vec::new();
        let mut seen = Vec::new();
        for (dir, project) in all {
            let real = real(dir);
            if !seen.contains(&real) {
                seen.push(real);
                kept.push((dir, project));
            }
        }
        (kept, seen)
    }
}

/// 目录的真实位置：解开符号链接；没有的、解不开的照写法。
fn real(dir: &Path) -> PathBuf {
    std::fs::canonicalize(dir).unwrap_or_else(|_| dir.to_path_buf())
}

/// Android 上随程序装的那一级在哪（AD-107）：应用起核心时经这个环境变量给一个目录（应用把随应用带的工具放在那里，例如 `web`）。
/// 核心在 `nativeLibraryDir` 里，旁边放不进文件，所以不照电脑上的找法。没设的、不是绝对路径的、不是目录的，这一级是空的。
/// 只有 Android 的 [`bundled_dir`] 读这个变量；它和 [`bundled_from`] 不带平台的条件，是为了 `lm2-ui` 的设置扩展（只在 Android
/// 和测试里编）在电脑上的单元测试里也用得到，电脑上的程序没有调用的，链接时去掉。
pub const BUNDLED_ENV: &str = "LITEMIYU_BUNDLED_TOOLS";

/// 照 [`BUNDLED_ENV`] 的值 `value` 定随程序装的目录（Android）。
pub fn bundled_from(value: Option<std::ffi::OsString>) -> Option<PathBuf> {
    let dir = PathBuf::from(value?);
    (dir.is_absolute() && dir.is_dir()).then_some(dir)
}

/// 随程序装的工具放在哪（Android，AD-107）：[`BUNDLED_ENV`] 指的目录。
#[cfg(target_os = "android")]
pub fn bundled_dir() -> Option<PathBuf> {
    bundled_from(std::env::var_os(BUNDLED_ENV))
}

/// 随程序装的工具放在哪（CT-10，原来是随程序带的技能 WS-2b 的找法）：程序文件的真实位置（解开符号链接）旁边的 `tools/`（发行包
/// 解开的样子，安装脚本装的 `<库>/releases/<版本>/`），没有的再看上一层的 `share/litemiyu/tools/`（系统包的 `/usr/bin` 对
/// `/usr/share`，Homebrew 的 `Cellar/litemiyu/<版本>/bin` 对 `…/share`，npm 主包的 `bin` 对 `share`）。都没有的是 `None`。
/// Android 上见上一个（AD-107）。
#[cfg(not(target_os = "android"))]
pub fn bundled_dir() -> Option<PathBuf> {
    let exe = std::env::current_exe().ok()?;
    let exe = std::fs::canonicalize(&exe).unwrap_or(exe);
    let dir = exe.parent()?;
    let beside = dir.join("tools");
    let share = dir.parent().map(|up| up.join("share/litemiyu/tools"));
    std::iter::once(beside)
        .chain(share)
        .find(|place| place.is_dir())
}

/// 随程序装的目录 `dir` 里有哪几件（照名字排）：认法同两级目录。
pub fn bundled_names(dir: &Path) -> Vec<String> {
    one_dir(dir, false).into_iter().map(|t| t.name).collect()
}

/// 随程序装的一件开不开：全局开关 `features.<名字>`（没写的读改名以前的 `features.skill-<名字>`：`web` 原来是技能，CT-10）和
/// 预设 `allows` 都开着才开；应急模式不带（同以前的技能）。
pub fn bundled_on(doc: &crate::toml::Doc, name: &str, allows: &dyn Fn(&str) -> bool) -> bool {
    use crate::toml::Value;
    let at = |key: &str| match doc.get(&["features", key]) {
        Some(Value::Bool(on)) => Some(*on),
        _ => None,
    };
    let global = at(name)
        .or_else(|| at(&format!("skill-{name}")))
        .or_else(|| at("*"))
        .unwrap_or(true);
    global && allows(name) && !crate::rescue::on()
}

/// 找到的一件。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Tool {
    pub name: String,
    pub path: PathBuf,
    /// 在项目级目录里（假的是全局级或者随程序装的）。
    pub project: bool,
    /// 随程序装的（CT-10）。
    pub bundled: bool,
}

/// 名字能不能当命令：UTF-8、不以 `.`、`-` 开头、没有空白和控制字符。
fn usable(name: &str) -> bool {
    !name.is_empty()
        && !name.starts_with(['.', '-'])
        && !name.chars().any(|c| c.is_whitespace() || c.is_control())
}

/// 一个目录里能用的几件（照名字排）；目录没有、读不了的是空的。
fn one_dir(dir: &Path, project: bool) -> Vec<Tool> {
    one_level(dir, project, false)
}

/// 同 [`one_dir`]，`bundled` 记在每一件上。
fn one_level(dir: &Path, project: bool, bundled: bool) -> Vec<Tool> {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return Vec::new();
    };
    let mut out: Vec<Tool> = entries
        .flatten()
        .filter_map(|e| {
            let name = e.file_name().into_string().ok()?;
            let path = e.path();
            // 符号链接照它指的文件算；断了的不认。
            let meta = std::fs::metadata(&path).ok()?;
            // 有执行位的算；Android 上另算开头是 `#!` 的（AD-110，[`runnable`]）。
            (usable(&name) && meta.is_file() && runnable(&path, &meta)).then_some(Tool {
                name,
                path,
                project,
                bundled,
            })
        })
        .collect();
    out.sort_by(|a, b| a.name.cmp(&b.name));
    out
}

/// 各级里能用的几件，同名的照 [`Dirs::levels`] 的先后（项目级、[`PATH_VAR`] 里的、全局级）、随程序装的最后，照名字排。
pub fn scan(dirs: &Dirs) -> Vec<Tool> {
    scan_all(dirs).0
}

/// 同 [`scan`]，另交回随程序装的、开着的、被两级目录里同名的盖住的几件（`tool list` 写明）。
pub fn scan_all(dirs: &Dirs) -> (Vec<Tool>, Vec<Tool>) {
    let (levels, seen) = dirs.levels();
    let mut all: Vec<Tool> = Vec::new();
    for (dir, project) in levels {
        for tool in one_dir(dir, project) {
            if !all.iter().any(|t| t.name == tool.name) {
                all.push(tool);
            }
        }
    }
    let mut covered = Vec::new();
    // 随程序装的目录也写进了前面几级的（[`PATH_VAR`] 里写了它）：照先出现的那一级算，已经扫过，这一级不再扫。
    let bundled = dirs
        .bundled
        .as_deref()
        .filter(|d| !seen.contains(&real(d)))
        .map(|d| one_level(d, false, true));
    for tool in bundled.unwrap_or_default() {
        if !dirs.on.contains(&tool.name) {
            continue;
        }
        match all.iter().any(|t| t.name == tool.name) {
            true => covered.push(tool),
            false => all.push(tool),
        }
    }
    all.sort_by(|a, b| a.name.cmp(&b.name));
    (all, covered)
}

/// 自带的命令占着的名字（预设关掉的也算：tools 目录里同名的照旧被盖住，硬调照旧答「没有这件命令」）：工具说明里的每一件、
/// 只做成命令的 `apply_patch`、命令里的 `agent`、删掉的四件和 `tool` 自己的几个词。
pub fn reserved(name: &str) -> bool {
    const MORE: [&str; 10] = [
        "agent",
        crate::presets::PATCH,
        "read",
        "write",
        "edit",
        "ask_user",
        "list",
        "search",
        "help",
        "subagent",
    ];
    if MORE.contains(&name) {
        return true;
    }
    let mut found = false;
    let _ = lm2_json::raw::elements(crate::prompt::TOOLS.as_bytes(), &mut |raw| {
        let text = std::str::from_utf8(raw).unwrap_or_default();
        found |= crate::presets::name_of(text) == Some(name);
        Ok(())
    });
    found
}

/// 上一次扫到的（名字、在不在项目级、位置），界面提「新增了」「已移除」照名字和位置比（CT-27 起有 [`PATH_VAR`] 里的几级，
/// 换了一级的照位置认出来）。
#[derive(Debug, Default)]
pub struct Seen(Option<Vec<(String, bool, PathBuf)>>);

/// 一次变化：名字、在不在项目级、是加了（真）还是没了、文件的位置。
pub type Change = (String, bool, bool, PathBuf);

impl Seen {
    /// 再扫一遍，和上一次比：头一次只记下、不算变化。
    pub fn again(&mut self, dirs: &Dirs) -> Vec<Change> {
        let now: Vec<(String, bool, PathBuf)> = scan(dirs)
            .into_iter()
            .filter(|t| !reserved(&t.name) && !t.bundled)
            .map(|t| (t.name, t.project, t.path))
            .collect();
        let Some(was) = self.0.replace(now.clone()) else {
            return Vec::new();
        };
        let mut out: Vec<Change> = Vec::new();
        for (name, project, path) in &was {
            if !now.iter().any(|(n, _, p)| n == name && p == path) {
                out.push((name.clone(), *project, false, path.clone()));
            }
        }
        for (name, project, path) in now {
            if !was.iter().any(|(n, _, p)| *n == name && *p == path) {
                out.push((name, project, true, path));
            }
        }
        out
    }
}

/// 会话那一头（回合开始、每一步跑完，`turn.rs`）：再扫一遍，多了、少了的交给界面提一句。没有 `shell` 的会话用不了，不扫。
pub(crate) fn tell(
    conn: &crate::turn::Conn,
    cwd: &Path,
    on: &mut dyn FnMut(crate::turn::Event<'_>),
) {
    if !conn.offered("shell") {
        return;
    }
    let dirs = Dirs::of(cwd, &conn.paths().config).with_env();
    let changes = conn.tools_seen.borrow_mut().again(&dirs);
    for (name, project, added, path) in changes {
        on(crate::turn::Event::ToolsChanged {
            name: &name,
            path: &path,
            project,
            added,
        });
    }
}

/// 普通文件 `path`（`meta` 是它指的文件的）算不算一件：有执行位的算。
#[cfg(not(target_os = "android"))]
fn runnable(_path: &Path, meta: &std::fs::Metadata) -> bool {
    use std::os::unix::fs::PermissionsExt;
    meta.permissions().mode() & 0o111 != 0
}

/// 同上（Android，AD-110）：另算开头是 `#!` 的，照 `launch::counts`。
#[cfg(target_os = "android")]
fn runnable(path: &Path, meta: &std::fs::Metadata) -> bool {
    launch::counts(path, meta)
}

#[cfg(test)]
mod tests;

#[cfg(test)]
mod path_tests;
