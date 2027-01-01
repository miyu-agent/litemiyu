//! 手机应用的 Linux 环境：应用装好一个发行版，AI 的命令经 PRoot 进去运行。怎么进去写在应用给的规格文件里（环境变量 `…LINUX_SPEC`），这里照着起，不认是
//! 哪个发行版。规格每条命令现读：几百个字节，应用改了，下一条命令就照新的。电脑上的程序里没有。

use std::ffi::{CStr, CString};
use std::io::Read;
use std::path::Path;

use super::shell::{Capture, cstr};
use super::{Arg::{N, S}, Ctx, fill, join};
use crate::base::opt::{index, nth};
use crate::base::split::lean;
use crate::base::{fsx, sys};
use crate::core::prompt::{self, word};

/// 规格最大多少字节。
const MOST: u64 = 64 * 1024;

/// 规格里要认的几行，`install` 可以没有。
const KEYS: &str = "id\nname\nargv\nshell\ninstall\n";
const NAME: usize = 1;
const ARGV: usize = 2;
const SHELL: usize = 3;
const INSTALL: usize = 4;

/// 告诉模型的两种，字照应用的约定。
const PHONE: &str = " This is Android: the `shell` tool runs the system `sh` (mksh), and the commands on hand are the ones the system ships (toybox), which differ between Android versions. There is no package manager, and common development tools such as bash, git and python are usually not installed; `command -v <name>` shows whether one is present.";
const INSIDE: &str = " This is Android, but the `shell` tool runs commands inside a Linux environment, %, through PRoot: the shell is %, commands run as root, and software can be installed with %. The working directory and the phone's shared storage have the same paths inside and outside; other paths such as /tmp, /root and /usr belong to the Linux environment. Android's own commands (am, pm, getprop) are not available there.";

/// 告诉过模型在里面，这一条却在外面运行的，输出前面说一声。
pub const OUT: &str = "Note: the Linux environment is switched off or gone, so this command ran in Android's own sh.\n";
/// 反过来：告诉过模型在外面，这一条却在里面运行的。
pub const IN: &str = "Note: the Linux environment is switched on now, so this command ran inside it, not in Android's own sh.\n";

/// 里面叫得动 `tool` 子命令要的：本程序是 Android 的，靠系统的装载器和库。规格里没有绑。
const NEEDS: &str = "/system\n/apex\n/linkerconfig/ld.config.txt\n";

/// 读懂了的规格：[`KEYS`] 的几行（没有的是空的），给它的环境变量。
pub struct Linux {
    rows: [String; 5],
    env: Vec<CString>,
}

/// 应用给的环境变量，`what` 不带本程序的那个开头。
#[cold]
fn told_by_app(env: Option<fsx::Var>, what: &str) -> Option<String> {
    env?(&join(&[prompt::word(word::MODEL).strip_suffix("MODEL=")?, what])).map(#[cold] |v| v.to_string_lossy().into_owned())
}

/// 应用说的系统名，没有说的是空的。
#[cold]
pub fn os(env: Option<fsx::Var>) -> String {
    told_by_app(env, "OS").map(#[cold] |v| prompt::tidy(&v)).unwrap_or_default()
}

/// 这时命令在哪里运行：在里面的是它的规格，没有装、关着的是 `None`；开着但是用不了的交回为什么。
#[lean]
pub fn place(env: Option<fsx::Var>) -> Result<Option<Linux>, String> {
    let Some(at) = told_by_app(env, "LINUX_SPEC").filter(#[cold] |at| !at.is_empty()) else { return Ok(None) };
    let mut text = Vec::new();
    match std::fs::File::open(&at).and_then(#[cold] |f| f.take(MOST + 1).read_to_end(&mut text)) {
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(fill("% cannot be read: %", &[S(&at), S(&fsx::strerror(e.raw_os_error().unwrap_or(0)))])),
        Ok(_) if text.len() as u64 > MOST => return Err(at + " is larger than 64 KiB"),
        Ok(_) => {}
    }
    match core::str::from_utf8(&text) {
        Ok(text) => parse(text).map_err(#[cold] |(n, why)| if n > 0 { fill("line % of % is not understood: %", &[N(n as u64), S(&at), S(why)]) } else { fill("% has no line for %", &[S(&at), S(why)]) }),
        Err(_) => Err(at + " is not UTF-8 text"),
    }
}

/// 读规格的原文；读不懂的交回第几行、为什么，第几行是 0 的是缺了哪一行。
#[lean]
fn parse(text: &str) -> Result<Option<Linux>, (usize, &str)> {
    let mut it = Linux { rows: Default::default(), env: Vec::new() };
    for (i, line) in text.split('\n').enumerate() {
        let (key, rest) = line.split_once('\t').unwrap_or((line, ""));
        let slot = index(KEYS, b'\n', key);
        let why = if i == 0 {
            match line {
                "off" => return Ok(None),
                "on" => continue,
                _ => "it is neither on nor off",
            }
        } else if line.contains(['\r', '\0']) {
            "it has a carriage return or a NUL"
        } else if key == "env" {
            match rest.split_once('\t') {
                Some((name, value)) if !name.is_empty() && !name.contains('=') && !value.contains('\t') => {
                    it.env.push(cstr(&join(&[name, "="]), value.as_bytes()));
                    continue;
                }
                _ => "it needs a name and a value",
            }
        } else if let Some(k) = slot {
            if !it.rows[k].is_empty() {
                "it appears twice"
            } else if rest.split('\t').any(str::is_empty) || k != ARGV && rest.contains('\t') {
                "a value is empty or there are too many"
            } else if (k == ARGV || k == SHELL) && !rest.starts_with('/') {
                "the program is not an absolute path"
            } else {
                it.rows[k].push_str(rest);
                continue;
            }
        } else {
            // 认不得的留给以后加的。
            continue;
        };
        return Err((i + 1, why));
    }
    match it.rows[..INSTALL].iter().position(String::is_empty) {
        Some(k) => Err((0, nth(KEYS, '\n', k))),
        None => Ok(Some(it)),
    }
}

/// 接在「本机」那一句后面的：命令在哪里运行。没有给规格的、开着但用不了的不接，用不了的运行命令时会说。
#[lean]
pub fn told(env: Option<fsx::Var>) -> String {
    match place(env) {
        Ok(Some(it)) => {
            // 说明里拿反引号括命令，名字里有的换掉。
            let tidy = #[cold] |k: usize| prompt::tidy(&it.rows[k].replace('`', "'"));
            let by = if it.rows[INSTALL].is_empty() { "the distribution's package manager".into() } else { fill("`% <package>`", &[S(&tidy(INSTALL))]) };
            fill(INSIDE, &[S(&tidy(NAME)), S(if it.bash() { "bash" } else { "sh" }), S(&by)])
        }
        Ok(None) if told_by_app(env, "LINUX_SPEC").is_some_and(#[cold] |at| !at.is_empty()) => PHONE.into(),
        _ => String::new(),
    }
}

/// 刚起来的一条的输出，`inside` 是它在里面运行。和告诉过模型的（`machine` 是本机那一句，[`told`] 接在后面）不一样的，前面说一声；没有告诉过本机那一句的不说。
#[cold]
pub fn noted(machine: &str, inside: bool) -> Capture {
    let mut cap = Capture::new();
    if !machine.is_empty() && machine.contains(" through PRoot: ") != inside {
        cap.push(if inside { IN } else { OUT }.as_bytes(), &mut None);
    }
    cap
}

/// 开着但是用不了的那一句：命令没有运行。
#[cold]
pub fn unusable(why: &str) -> String {
    fill("Not run: the Linux environment is switched on but cannot be used (%). The user can repair it or switch it off in the app's settings.\n", &[S(why)])
}

impl Linux {
    #[cold]
    fn bash(&self) -> bool {
        self.rows[SHELL].ends_with("/bash")
    }

    /// 在里面运行。`set` 是给命令的环境变量，头一条是命令原文；本程序的环境里只带两个工具目录，`tool` 子命令照它们找。每一格都直接交给系统，不经 shell 拼。
    #[lean]
    pub fn start(self, set: &[&CStr], ctx: &Ctx) -> Result<(sys::Child, sys::Pipe), String> {
        let own = sys::own_path();
        let own = own.as_ref().and_then(#[cold] |p| p.to_str().ok());
        let mut words: Vec<&str> = self.rows[ARGV].split('\t').collect();
        for at in own.into_iter().chain(NEEDS.split_terminator('\n')) {
            // 没有的绑了，PRoot 往命令的输出里写一句警告；规格里写过的也是。
            if !words.contains(&at) && fsx::stat(Path::new(at)).is_ok() {
                words.extend(["-b", at]);
            }
        }
        // 目录进不去的，PRoot 只警告一句，改在 `/` 里运行：自己再进一次，不成就停。目录、命令都放在环境变量里。
        let run = join(&["cd \"$_dir\" || exit 1; unset _dir; ", &sys::by_path(prompt::word(word::RUN), own)]);
        let cwd = cstr("", ctx.cwd.as_os_str().as_encoded_bytes());
        let mut args: Vec<CString> = words.iter().map(#[cold] |w| cstr(w, b"")).collect();
        args.extend([c"-w".into(), cwd.clone(), cstr(&self.rows[SHELL], b"")]);
        if self.bash() {
            args.extend([c"--noprofile".into(), c"--norc".into()]);
        }
        args.extend([c"-c".into(), cstr(&run, b"")]);
        let id = cstr(prompt::word(word::MODEL).strip_suffix("MODEL=").unwrap_or_default(), &[b"LINUX=", self.rows[0].as_bytes()].concat());
        let dir = cstr("_dir=", cwd.as_bytes());
        let vars: Vec<&CStr> = self.env.iter().map(#[cold] |v| &**v).chain(set.iter().copied()).chain([&*id, &dir]).collect();
        let args: Vec<&CStr> = args.iter().map(#[cold] |a| &**a).collect();
        let keep = #[cold] |name: &[u8]| core::str::from_utf8(name).is_ok_and(super::shell::shared);
        sys::spawn_piped(args[0], &args[1..], &keep, &vars, &cwd).map_err(#[cold] |e| unusable(&fill("%: %", &[S(words[0]), S(&fsx::strerror(e))])))
    }
}

#[cfg(test)]
#[path = "linux_tests.rs"]
pub mod tests;
