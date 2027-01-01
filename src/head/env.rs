//! 环境变量里的几样，和由它们定的几个目录。库不看环境变量：这里读好，每次读配置时交给它（见 [`host`]）。

use std::ffi::{OsString, c_char};
use std::path::PathBuf;

use crate::base::{fmt, fsx};
use crate::base::split::{apart, boot, lean};
use crate::core::{Conf, Extra, name, written};

/// 联网的开关，配置里的键，见 `tui/opt.rs`。
#[cfg_attr(any(target_os = "android", test, phone), allow(dead_code))]
const WEB: &str = "features.web";
/// 临时的密钥。
const KEY: &str = apart!("boot", own!("KEY"));

/// 平常也用到：头一次运行命令时找 shell 在哪里。
pub fn var_os(name: &str) -> Option<OsString> {
    std::env::var_os(name)
}

#[boot]
#[inline(never)]
pub fn var(name: &str) -> String {
    fmt::utf8(var_os(name))
}

/// 一条绝对路径。
#[boot]
fn path(name: &str) -> Option<PathBuf> {
    var_os(name).map(PathBuf::from).filter(|p| p.is_absolute())
}

unsafe extern "C" {
    static mut environ: *mut *mut c_char;
}

/// 照旧名字写的环境变量也认：人的启动脚本、别的程序里还写着。放在 `main` 的最前面，还只有一条线程、没有读过环境变量的时候，在原处改成现在的名字：
/// 在它以后读的、交给命令时挡的，就都只有现在的名字。只比 `split::seldom` 晚：那一段切开以前走到 [`rename`]，多载入 130 kB。
///
/// 终端给的令牌（[`token`]）也在这里取走，不论这一次要不要报：在它以后起的程序一个都看不到。
///
/// 旧名字的只改字，不动表：提示符后面的对话把整块环境（`/proc/self/environ`）交给后台的那个进程，从表里去掉的在那里还看得到。
#[boot]
pub fn renamed() {
    let was = apart!("boot", was!("")).as_bytes();
    const { assert!(own!("").len() == was!("").len(), "在原处改，两个开头要一样长") };
    let mine = apart!("boot", "OSC7577_TOKEN=");
    // SAFETY: environ 是以空指针收尾的表，各项以 NUL 结尾，启动时系统放在栈上，写得了；只有这一条线程，没有人拿着里面的字。
    unsafe {
        let mut at = environ;
        while let Some(&var) = at.as_ref().filter(|v| !v.is_null()) {
            if mine.bytes().enumerate().all(|(i, b)| *var.add(i) as u8 == b) {
                hide(at);
                continue;
            }
            if was.iter().enumerate().all(|(i, &b)| *var.add(i) as u8 == b) {
                rename(var);
            }
            at = at.add(1);
        }
    }
}

/// 见 [`token`]。
static mut TOKEN: String = String::new();

/// 终端给的令牌：拿着它的程序能让终端在重新打开以后运行任何命令（OSC 7577，见 `tui/app/tell.rs`），所以不留在环境里，也不写到别处。没有、不合规范的是空的。
#[allow(dead_code)] // 只有界面用
pub fn token() -> &'static str {
    // SAFETY: 只有 [`hide`] 写它，那时只有一条线程，也还没有人来读。
    unsafe { &*(&raw const TOKEN) }
}

/// 表里 `at` 指着的那一项是令牌：记下来，原处清成零（`/proc/self/environ`、交给后台进程的那一块里也没有了），从表里去掉。
#[cold]
#[inline(never)]
unsafe fn hide(mut at: *mut *mut c_char) {
    // SAFETY: 同 [`renamed`]；清掉的正好是这一项，后面的往前挪一格，收尾的空指针也挪。
    unsafe {
        let all = std::slice::from_raw_parts_mut((*at).cast::<u8>(), std::ffi::CStr::from_ptr(*at).count_bytes());
        let said = all.get("OSC7577_TOKEN=".len()..).unwrap_or_default();
        if (22..=64).contains(&said.len()) && said.iter().all(#[cold] |b| b.is_ascii_alphanumeric() || b"_-".contains(b)) {
            TOKEN = String::from_utf8_lossy(said).into_owned();
        }
        all.fill(0);
        while !(*at).is_null() {
            *at = *at.add(1);
            at = at.add(1);
        }
    }
}

/// `var` 是一项 `名字=值`，名字的开头是旧的，换成现在的。两个名字都设了的照现在的。不算数的那一个，开头后面的第一个字换成 `-`：没有人读它，交给命令时
/// 照开头挡住。
///
/// 旧版也给它的命令设几个，在那里起的本程序不能当成是自己的会话给的：
/// - `SESSION_LOG` 是旧版那个会话的目录，不算数；`GIVEN` 旧版没有，改名以前的开发版跟着它一起给，也不算。
/// - `MODEL` 是那个会话的模型，总是和 `EFFORT` 一起给，两个都换：不当成人写的，见 [`filled`]。
/// - `BIN` 不动：旧版的命令里只有这个名字；自己的命令里两个都有，照旧名字写的工具还要用它。
#[cold]
#[inline(never)]
unsafe fn rename(var: *mut c_char) {
    // SAFETY: 同 [`renamed`]；两个开头一样长，`rest` 不是空的，写不到外面。
    unsafe {
        let name = std::ffi::CStr::from_ptr(var).to_bytes().split(#[cold] |&b| b == b'=').next().and_then(#[cold] |n| core::str::from_utf8(n).ok());
        let Some(rest) = name.and_then(#[cold] |n| n.strip_prefix(was!(""))).filter(#[cold] |r| !r.is_empty() && *r != "BIN") else { return };
        let now = entry(&[own!(""), rest, "="].concat());
        let off = match now {
            // 自己的命令里，现在的那个是会话给的，旧的才是命令自己写的。
            Some(_) if rest == "MODEL" && entry(concat!(own!("BIN"), "=")).is_some() => now,
            None if !matches!(rest, "SESSION_LOG" | "GIVEN") => None,
            _ => Some(var),
        };
        core::ptr::copy_nonoverlapping(own!("").as_ptr(), var.cast(), own!("").len());
        if let Some(off) = off {
            *off.add(own!("").len()) = b'-' as c_char;
        }
    }
}

/// 环境里开头是 `name`（带着等号）的那一项。
#[cold]
unsafe fn entry(name: &str) -> Option<*mut c_char> {
    // SAFETY: 同 [`renamed`]。
    unsafe {
        let mut at = environ;
        while !(*at).is_null() {
            if std::ffi::CStr::from_ptr(*at).to_bytes().starts_with(name.as_bytes()) {
                return Some(*at);
            }
            at = at.add(1);
        }
        None
    }
}

/// 指定的数据目录，空的当没有设。
#[boot]
fn own() -> Option<PathBuf> {
    var_os(own!("HOME")).filter(|v| !v.is_empty()).map(PathBuf::from)
}

/// 所有的文件都在一个目录里：`$MI_AGENT_HOME`，没有设就是 `~/.mi-agent`。交回它里面的 `sub`。
#[boot]
fn place(sub: &str) -> Option<PathBuf> {
    Some(own().or_else(|| Some(path("HOME")?.join(concat!(".", home!()))))?.join(sub))
}

/// 配置目录。
#[boot]
pub fn conf_dir() -> Option<PathBuf> {
    place("config")
}

/// `tool` 命令看的配置目录里的 `name`：会话起的命令看不到 `MI_AGENT_HOME`，从会话的目录（`data/sessions/<编号>`）往上数。
#[lean]
pub fn beside(name: &str) -> Option<PathBuf> {
    let dir = session().and_then(#[cold] |d| Some(d.ancestors().nth(3)?.join("config"))).or_else(conf_dir)?;
    Some(dir.join(name))
}

/// 配置里没有关掉联网。每条命令现读，改了马上算数。
#[cold]
pub fn web() -> bool {
    let text = beside("config.toml").and_then(#[cold] |f| std::fs::read_to_string(f).ok()).unwrap_or_default();
    #[cfg(any(target_os = "android", test, phone))]
    let on = lit(&text, "web");
    #[cfg(not(any(target_os = "android", test, phone)))]
    let on = written(&text, WEB).as_deref() != Some("false");
    on
}

/// 配置 `text` 里没有关掉工具 `name`。没有写的看以前的键，随应用带的工具有的从前是技能。
#[allow(dead_code)] // 电脑上只有 config 层用
#[cold]
pub fn lit(text: &str, name: &str) -> bool {
    // 键名里有别的字的，配置程序写的时候加引号。
    let mark = if name.bytes().all(#[cold] |b| b.is_ascii_alphanumeric() || b"-_".contains(&b)) { "" } else if name.contains(['"', '\\']) { "'" } else { "\"" };
    let on = ["", "skill-"].into_iter().find_map(#[cold] |old| written(text, &["features.", mark, old, name, mark].concat()));
    on.as_deref() != Some("false")
}

/// 和本程序放在一起的程序 `name`。
#[cold]
pub fn sibling(name: &str) -> PathBuf {
    #[cfg(test)]
    if let Some(at) = var_os("YUJIAN_TEST_BESIDE") {
        return PathBuf::from(at).join(name);
    }
    std::env::current_exe().ok().and_then(|f| next_to(f, name)).unwrap_or_default()
}

/// 和程序文件 `exe` 放在一起的 `name`。macOS 给的是启动时写的路径，可能是一个链接（`~/.local/bin/mi`）：那里的同名程序也许是别人的，
/// 照真的文件找。别的系统给的已经是真的。
#[inline]
fn next_to(exe: PathBuf, name: &str) -> Option<PathBuf> {
    let exe = if cfg!(any(target_os = "macos", test)) { exe.canonicalize().unwrap_or(exe) } else { exe };
    Some(exe.parent()?.join(name))
}

#[cold]
pub fn aide() -> PathBuf {
    sibling(concat!(own!(), "-mcp"))
}

/// 状态目录：输入历史。
pub fn state_dir() -> Option<PathBuf> {
    place("state")
}

/// 缓存目录：模型的资料。删了会再取。
#[boot]
pub fn cache_dir() -> Option<PathBuf> {
    place("cache")
}

/// 等在后台的进程的套接字放在哪：退出登录就没有了的那个目录（它不归程序管，照系统说的），没有的（macOS、Android）放数据目录。
#[cold]
pub fn runtime_dir() -> Option<PathBuf> {
    path("XDG_RUNTIME_DIR").or_else(|| place("data"))
}

/// 旧版照 XDG 放配置的目录，里面还有 `config.toml` 的：升级以后没有搬过。设了 `MI_AGENT_HOME` 的本来就不在那里。
#[boot]
pub fn left_behind() -> Option<PathBuf> {
    if own().is_some() {
        return None;
    }
    let old = path("XDG_CONFIG_HOME").or_else(|| Some(path("HOME")?.join(".config")))?.join(was!());
    fsx::stat(&old.join("config.toml")).is_ok().then_some(old)
}

/// 起自己的那个会话的目录；不是会话里的命令起的没有。
#[cold]
pub fn session() -> Option<PathBuf> {
    var_os(own!("SESSION_LOG")).map(PathBuf::from)
}

/// 编译时拼好的一段字，末尾写着 `\0`，交给系统的。
pub const fn c(s: &str) -> &core::ffi::CStr {
    match core::ffi::CStr::from_bytes_with_nul(s.as_bytes()) {
        Ok(s) => s,
        Err(_) => panic!(),
    }
}

/// 会话带着编辑器给的 MCP 服务时，它的命令里有这个环境变量；内容要向会话要。
pub const GIVEN: &core::ffi::CStr = c(concat!(own!("GIVEN"), "=1\0"));

/// 起这个进程的会话带着编辑器给的服务。
#[cold]
pub fn given() -> bool {
    !var(own!("GIVEN")).is_empty()
}

/// 看门的那一份本程序的参数，不给人用。
pub const GUARD: &core::ffi::CStr = c"--guard";
/// 在后台打开一个会话的那一份的头一个参数，后面是会话的编号；不给人用。见 [`super::tool`] 的 `open`。
pub const WAKE: &core::ffi::CStr = c"--wake";

/// 改名以前放数据的几个目录，见 [`Conf::former`]：还没有搬过来的，那里是人唯一的一份；搬过来以后，`~/.litemiyu` 也可能是指着现在这一个的链接，照它删，
/// 删的就是现在用着的。设了 `XDG_…` 的，平常的那两处也算：在别的终端里可能没有设。
#[cold]
fn former() -> Vec<PathBuf> {
    let home = path("HOME");
    let under = #[cold] |at: &str| home.as_ref().map(#[cold] |h| h.join(at));
    let own = under(concat!(".", was!()));
    let [data, config] = ["data", "config"].map(#[cold] |x| own.as_ref().map(#[cold] |d| d.join(x)));
    let rest = [under(".config"), under(".local/share"), path("XDG_CONFIG_HOME"), path("XDG_DATA_HOME")].map(#[cold] |d| d.map(#[cold] |d| d.join(was!())));
    [data, config].into_iter().chain(rest).flatten().collect()
}

/// 交给核心的几样，见 [`Host`](crate::core::conf::Host)。
#[boot]
#[inline(never)]
pub fn host() -> (Conf, Extra) {
    filled(whole)
}

/// 开会话的才有的两样。以前的几个目录只有要运行 AI 的命令的才问。几个程序共用的配置：设了数据目录的，所有的文件都在那里，不看别处的；手机上没有
/// 别的程序和它共用。
#[boot]
fn whole(c: &mut Conf) {
    c.former = Some(former);
    if cfg!(not(any(target_os = "android", phone))) && own().is_none() {
        c.shared = Some((fsx::shared_dirs, Conf::join));
    }
}

/// 同上，没有 [`whole`] 的两样：只用工具、MCP 服务那几项的，用不着。
#[cold]
pub fn alone() -> (Conf, Extra) {
    filled(|_| {})
}

#[boot]
#[inline(never)]
fn filled(more: fn(&mut Conf)) -> (Conf, Extra) {
    name(apart!("usual", super::own::WORDS));
    let (url, told, mut model) = (var(own!("URL")), var(own!("MODEL")), var(own!("PIN")));
    let pinned = !model.is_empty();
    // AI 运行的命令里再起的 `mi`：`MI_AGENT_MODEL` 说的是外面那个会话的模型（见 `tools/shell.rs`），不是人要用它。会话总是连着
    // `MI_AGENT_EFFORT` 一起给，旧版也是（它不留在硬盘上的会话不给会话目录）。命令里自己写了地址的，两样一起算数：默认的模型不在那个地址上。
    if !pinned && (!url.is_empty() || var_os(own!("EFFORT")).is_none()) {
        model.push_str(&told);
    }
    let extra = Extra { update: var(own!("CATALOG_UPDATE")), model, pinned, key: if var(KEY).is_empty() { "" } else { KEY } };
    let mut c = Conf {
        dir: conf_dir(),
        cache: cache_dir().unwrap_or_default(),
        data: place("data").unwrap_or_default(),
        url,
        told,
        env: Some(var_os),
        watch: Some(super::tool::watch),
        guard: Some(GUARD),
        aide: Some(aide),
        memory: Some(concat!(".", home!(), " .", was!())),
        skills: conf_dir().map(|d| d.join("skills")).unwrap_or_default(),
        shipped: apart!("boot.turn", super::own::SKILL),
        // 测试的口子：伪终端里跑真程序时用它换掉一秒，到点不用真等（同旧版的 `LITEMIYU_TEST_WAKEUP_SECOND_MS`）。
        second_ms: fmt::parse_u64(&var(own!("TEST_SECOND_MS"))).unwrap_or(0),
        ..Conf::default()
    };
    more(&mut c);
    (c, extra)
}

#[cfg(test)]
#[path = "env_tests.rs"]
mod tests;
