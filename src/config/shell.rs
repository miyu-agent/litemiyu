//! shell 集成：装进启动文件、移除、看装没装。`mi shellhook install`、`uninstall`、`status` 换到这里运行，首次引导的最后一步用的也是它。
//! 装进去的只有调 `mi shellhook script` 的那一行，脚本每次开 shell 时现印，所以升级以后不用重装。属于 config 层。

use crate::base::split::lean;
use std::ffi::CString;
use std::io::Error;
use std::path::{Path, PathBuf};

use super::{NotFound, cause, say};
use crate::base::fmt::Arg::S;
use crate::base::opt as table;
use crate::base::{fmt, fsx, sys};
use crate::head::line;
use crate::head::shell::{FISH, SHELLS, quote};

/// 记号里自己的名字。
const OWN: &str = concat!(home!(), " shellhook");
/// 改名以前的，和那时 fish 的文件：也是自己的，装上、移除时一起去掉。两份都留着，后台的事有了结果会画两遍。
const WAS: &str = concat!(was!(), " shellhook");
const WAS_FISH: &str = concat!(was!(), "-shellhook.fish");
/// 别家的集成，也接管回车，不能同时在：记号里的名字、fish 那个文件的名字、给人看的名字、它调的程序。中间两种是 Miyu 0.7。
const OTHERS: [[&str; 4]; 3] = [
    ["miyu shellhook", "miyu-shellhook", "Miyu", "miyu"],
    ["miyu bash hook", "miyu", "Miyu", "miyu"],
    ["miyu zsh hook", "miyu", "Miyu", "miyu"],
];
/// 停用别家 fish 的那个文件，是改名成这样结尾：`conf.d` 里只读 `.fish` 结尾的。
const RETIRED: &str = concat!(".replaced-by-", home!());
/// bash 够不够新：脚本要用 `${PS1@P}`。
const NEW_BASH: &str = "((BASH_VERSINFO[0] * 100 + BASH_VERSINFO[1] >= 404))";

/// 一种 shell 的集成装在哪、现在是什么样。
pub struct Hook {
    /// 第几种，见 [`SHELLS`]。
    shell: usize,
    pub file: PathBuf,
    /// 文件现在的内容；fish 的是它自己的一整个文件，没有的是空的。
    text: String,
    /// fish 的，改名以前自己写的那个文件；别的 shell 写在同一个文件里，看 `text` 就知道。
    old: Option<PathBuf>,
    /// 别家的集成：哪一家，在哪个文件里。
    others: Vec<(&'static [&'static str; 4], PathBuf)>,
}

/// `name` 写的那一段的头一行。
#[lean]
fn mark(name: &str) -> String {
    ["# >>> ", name, " >>>"].concat()
}

/// `name` 写的那一段在 `text` 的哪里，连末尾的换行。开头的记号不止一个的认最后一个：前面的少了结尾，中间是人自己写的。
#[lean]
fn span(text: &str, name: &str) -> Option<(usize, usize)> {
    let (open, shut) = (mark(name), ["# <<< ", name, " <<<"].concat());
    let from = text.rmatch_indices(&open).map(|x| x.0).find(|&i| i == 0 || text.as_bytes()[i - 1] == b'\n')?;
    let to = from + text[from..].find(&shut)? + shut.len();
    Some((from, to + text[to..].starts_with('\n') as usize))
}

/// 去掉 `name` 写的那几段。
#[cold]
fn without(mut text: String, name: &str) -> String {
    while let Some((from, to)) = span(&text, name) {
        text.replace_range(from..to, "");
    }
    text
}

/// `text` 里自己以前写的几段（两种记号的）都去掉，换成一段 `block`，放在原来的地方（两种记号都有的，是新的那一处），没有的接在末尾。先去掉再放：以前的几段可能套着、交错着，
/// 后去掉的话会带走新的。放好以后认不出它来的（后面还有一个新记号的开头，没有结尾）不算数。
#[lean]
fn placed(mut text: String, block: &str) -> Option<String> {
    let mut at = None;
    for name in [OWN, WAS] {
        while let Some((from, to)) = span(&text, name) {
            text.replace_range(from..to, "");
            at = Some(at.map_or(from, |at: usize| if at <= from { at } else { at - (at.min(to) - from) }));
        }
    }
    let at = at.unwrap_or(text.len());
    let gap = if at == 0 || text[..at].ends_with('\n') { "" } else { "\n" };
    text.insert_str(at, &[gap, block].concat());
    span(&text, OWN).is_some_and(|(from, to)| text[from..to] == *block).then_some(text)
}

/// 环境变量里写着的目录，没有写、空的是 `None`。
#[cold]
fn dir(var: &str) -> Option<PathBuf> {
    std::env::var_os(var).filter(|v| !v.is_empty()).map(PathBuf::from)
}

/// 家目录里的路径写成 `~/…`。
#[lean]
pub fn short(file: &Path) -> String {
    match dir("HOME").and_then(|home| Some(["~/", &file.strip_prefix(home).ok()?.to_string_lossy()].concat())) {
        Some(short) => short,
        None => file.to_string_lossy().into(),
    }
}

/// `PATH` 上叫 `name` 的几个文件。
#[lean]
fn on_path(name: &str) -> Vec<PathBuf> {
    std::env::split_paths(&std::env::var_os("PATH").unwrap_or_default()).map(|d| d.join(name)).filter(|p| p.is_absolute() && p.is_file()).collect()
}

/// 启动文件里写哪个 `mi`：和本程序放在一起的那一个。`PATH` 上有指着它的就写那里的：Homebrew 的真实路径带版本号，升级以后就没有了。
/// `name` 是旧的名字时，是指着同一个程序的那个链接。
#[lean]
fn program(name: &str) -> String {
    let own = std::env::current_exe().unwrap_or_default().with_file_name(own!());
    let real = |p: &Path| std::fs::canonicalize(p).ok();
    on_path(name).into_iter().find(|p| real(p) == real(&own)).unwrap_or_else(|| own.with_file_name(name)).to_string_lossy().into()
}

/// 现在用的是哪一种 shell：先看是谁运行的，看不出的照 `SHELL`。
#[lean]
fn current() -> Option<usize> {
    let mut found = None;
    // 引导是 `mi` 打开的，再往上一层。
    sys::above(&mut |name| {
        found = table::index(SHELLS, b'\n', name);
        name == own!() || name == was!()
    });
    found.or_else(|| table::index(SHELLS, b'\n', dir("SHELL")?.file_name()?.to_str()?))
}

impl Hook {
    /// 第 `shell` 种的，照现在的环境变量找它的启动文件。读不出来的交回为什么。
    #[lean]
    fn of(shell: usize) -> Result<Hook, String> {
        let home = || dir("HOME").unwrap_or("/".into());
        let file = match shell {
            0 => home().join(".bashrc"),
            FISH => dir("XDG_CONFIG_HOME").unwrap_or_else(|| home().join(".config")).join(concat!("fish/conf.d/", home!(), "-shellhook.fish")),
            _ => dir("ZDOTDIR").unwrap_or_else(home).join(".zshrc"),
        };
        Hook::read(shell, file)
    }

    #[lean]
    pub fn read(shell: usize, file: PathBuf) -> Result<Hook, String> {
        let mut hook = Hook { shell, file, text: String::new(), old: None, others: Vec::new() };
        match std::fs::read_to_string(&hook.file) {
            Ok(text) => hook.text = text,
            Err(e) if e.kind() != NotFound => return Err(hook.failed(&e)),
            _ => {}
        }
        if shell == FISH
            && let at = hook.file.with_file_name(WAS_FISH)
            && let Some(text) = std::fs::read_to_string(&at).ok().filter(#[cold] |t| t.starts_with(&mark(WAS)))
        {
            if hook.text.is_empty() {
                hook.text = text;
            }
            hook.old = Some(at);
        }
        for o in &OTHERS {
            if shell == FISH {
                let at = hook.file.with_file_name([o[1], ".fish"].concat());
                // 旧的两种是同一个文件。
                if at.exists() && hook.others.last().is_none_or(|x| x.1 != at) {
                    hook.others.push((o, at));
                }
            } else if span(&hook.text, o[0]).is_some() {
                hook.others.push((o, hook.file.clone()));
            }
        }
        Ok(hook)
    }

    /// 现在用的 shell，还没有装、装得了的：引导里才问。
    #[cold]
    pub fn missing() -> Option<Hook> {
        Hook::of(current()?).ok().filter(|h| h.own().is_none() && h.refused().is_none())
    }

    pub fn name(&self) -> &'static str {
        table::nth(SHELLS, '\n', self.shell)
    }

    /// 装着的那一段。
    #[lean]
    fn own(&self) -> Option<&str> {
        [OWN, WAS].into_iter().find_map(#[cold] |name| {
            if self.shell == FISH {
                return self.text.starts_with(&mark(name)).then_some(&*self.text);
            }
            span(&self.text, name).map(#[cold] |(from, to)| &self.text[from..to])
        })
    }

    /// 装在哪个文件里：还没有换过名字的是旧的那一个。
    #[cold]
    fn at(&self) -> &Path {
        self.old.as_deref().filter(#[cold] |_| !self.file.exists()).unwrap_or(&self.file)
    }

    /// 别家的里头一个还能用的，和它在哪个文件里：换掉它要人同意。它调的程序已经没有了的不用问，留着的话每次回车都出错。
    #[cold]
    pub fn rival(&self) -> Option<(&'static str, &Path)> {
        self.others.iter().find(|(o, _)| !on_path(o[3]).is_empty()).map(|(o, at)| (o[2], &**at))
    }

    /// 调脚本的那一行在，记号却对不上了：人改过。该去掉哪几行说不准，由他自己删。
    #[cold]
    fn edited(&self) -> bool {
        self.shell != FISH && self.own().is_none() && self.others.is_empty() && self.text.contains(" shellhook script --shell ")
    }

    /// 装不了的为什么。
    #[cold]
    #[inline(never)]
    fn refused(&self) -> Option<String> {
        let mut to = String::new();
        let form = if self.edited() {
            say::HOOK_EDITED
        } else if self.shell == FISH && !self.text.is_empty() && self.own().is_none() {
            say::NOT_OURS
        } else if self.shell != FISH && self.renewed(&self.text, &self.block()).is_none() {
            say::HOOK_MARKS
        } else if let Ok(link) = std::fs::read_link(&self.file) && !self.file.exists() {
            // 写的话链接会被换成一个真的文件。
            to = short(&self.file.parent().unwrap_or(&self.file).join(link));
            say::DANGLING
        } else if self.shell == 0 {
            return Hook::old_bash();
        } else {
            return None;
        };
        let mut said = String::new();
        form.put(&[S(&short(&self.file)), S(&to)], &mut said);
        Some(said)
    }

    #[lean]
    fn old_bash() -> Option<String> {
        let bash = dir("SHELL").filter(|s| s.ends_with("bash")).or_else(|| on_path("bash").into_iter().next())?;
        let [bash, test] = [bash.as_os_str().as_encoded_bytes(), NEW_BASH.as_bytes()].map(|s| CString::new(s).unwrap_or_default());
        let mut run = sys::spawn(&bash, &[c"-c", &test], &|_| true, &[], Some((c".", [0; 3]))).ok()?;
        (!run.wait(0)?.success()).then(|| say::OLD_BASH.get().into())
    }

    /// 写进启动文件的那一段。
    #[lean]
    fn block(&self) -> String {
        let (p, name) = (quote(self.shell, &program(own!())), self.name());
        let run = [&*p, " shellhook script --shell ", name, " --program ", &p].concat();
        let head = [&*mark(OWN), "\n# ", say::HOOK_WROTE.get(), "\n"].concat();
        if self.shell == FISH {
            return [&*head, "if status is-interactive; and test -x ", &p, "\n    ", &run, " | source\nend\n"].concat();
        }
        let test = if self.shell == 0 { ["if [[ $- == *i* ]] && [ -x ", &p, " ]; then"] } else { ["if [[ -o interactive && -x ", &p, " ]]; then"] }.concat();
        [&*head, &test, " eval \"$(", &run, ")\"; fi\n# <<< ", OWN, " <<<\n"].concat()
    }

    /// 启动文件里是 `was` 时，去掉别家的，自己的换成 `block`，见 [`placed`]。
    #[lean]
    fn renewed(&self, was: &str, block: &str) -> Option<String> {
        placed(self.others.iter().fold(was.to_owned(), |text, (o, _)| without(text, o[0])), block)
    }

    /// 装上，别家的停用。交回装在了哪，或者为什么没有装成。
    #[lean]
    pub fn install(&self) -> Result<String, String> {
        if let Some(why) = self.refused() {
            return Err(why);
        }
        let (block, mut sure) = (self.block(), true);
        let mut wrote = fsx::rewrite(&self.file, &mut |was| {
            if self.shell == FISH {
                return Some(block.clone());
            }
            let new = self.renewed(was, &block);
            sure = new.is_some();
            new
        });
        if !sure && wrote.is_ok() {
            // 看过以后又被人改乱的，同 `refused`：不动文件。
            let mut said = String::new();
            say::HOOK_MARKS.put(&[S(&short(&self.file))], &mut said);
            return Err(said);
        }
        // 新的写好了才动旧的：断在中间，至少有一份是好的。
        if self.shell == FISH && wrote.is_ok() {
            wrote = self.old.iter().try_for_each(std::fs::remove_file).and(self.others.iter().try_for_each(|(_, at)| std::fs::rename(at, [&*at.to_string_lossy(), RETIRED].concat())));
        }
        wrote.map_err(|e| self.failed(&e))?;
        let mut said = String::new();
        say::HOOKED.put(&[S(&short(&self.file)), S(self.name())], &mut said);
        Ok(said)
    }

    #[lean]
    fn failed(&self, e: &Error) -> String {
        let mut said = String::new();
        say::NOT_CHANGED.put(&[S(&short(&self.file)), S(&cause(e))], &mut said);
        said
    }
}

/// 说一句：`form` 里的几个 `%` 填上 `args`。
#[lean]
fn tell(form: say::T, args: [&str; 2]) {
    let mut said = String::new();
    form.put(&args.map(S), &mut said);
    said.push('\n');
    sys::write_all(sys::STDOUT, said.as_bytes());
}

/// `mi shellhook …`，给人用的几条；没有做成的交回为什么，已经说过了的是空的。
impl Hook {
    #[lean]
    fn set_up(self, replace: bool) -> Result<(), String> {
        if !replace && let Some((other, at)) = self.rival() {
            tell(say::RIVAL, [other, &short(at)]);
            if !sys::tty(sys::STDIN) || !sys::tty(sys::STDOUT) {
                let mut how = String::new();
                say::RIVAL_HOW.put(&[S(self.name())], &mut how);
                return Err(how);
            }
            let (mut ask, mut buf) = (String::new(), [0; 64]);
            say::RIVAL_ASK.put(&[S(other)], &mut ask);
            sys::write_all(sys::STDOUT, ask.as_bytes());
            let n = sys::read(sys::STDIN, &mut buf).max(0) as usize;
            if !matches!(buf[..n].trim_ascii(), b"y" | b"Y" | b"yes") {
                tell(say::RIVAL_STAYS, [other, ""]);
                return Err(String::new());
            }
        }
        let said = match self.install() {
            Ok(said) => said,
            // 文件写不了的（归别的程序管着），把要加的几行给人自己加。
            Err(why) if self.refused().is_none() => {
                line::note(concat!(own!(), ": "), &[&why]);
                tell(say::BY_HAND, [&self.block(), ""]);
                return Err(String::new());
            }
            Err(why) => return Err(why),
        };
        for (o, at) in &self.others {
            tell(say::RETIRED, [o[2], &short(at)]);
        }
        sys::write_all(sys::STDOUT, (said + "\n").as_bytes());
        tell(say::UNHOOK, [self.name(), ""]);
        Ok(())
    }

    #[cold]
    fn remove(&self) -> std::io::Result<()> {
        if self.shell != FISH {
            return fsx::rewrite(&self.file, &mut |was| Some(without(without(was.into(), OWN), WAS)));
        }
        let gone = #[cold] |at: &PathBuf| std::fs::remove_file(at).or_else(#[cold] |e| if e.kind() == NotFound { Ok(()) } else { Err(e) });
        gone(&self.file).and(self.old.iter().try_for_each(gone))
    }

    #[lean]
    fn take_down(self) -> Result<(), String> {
        if self.edited() {
            return Err(self.refused().unwrap_or_default());
        }
        if self.own().is_none() {
            tell(say::HOOK_OFF, [self.name(), ""]);
            return Ok(());
        }
        let at = short(self.at());
        self.remove().map_err(|e| self.failed(&e))?;
        tell(say::UNHOOKED, [&at, ""]);
        Ok(())
    }

    /// 一种 shell 一行：装没装、装在哪，和别家的。
    #[lean]
    fn status(self) {
        let (name, file) = (self.name(), short(self.at()));
        match self.own() {
            None if self.edited() => tell(say::HOOK_EDITED, [&file, ""]),
            None => tell(say::HOOK_OFF, [name, ""]),
            // 改名以前装的，里面写的是旧的命令，它还指着这个程序。
            Some(own) => tell(if [own!(), was!()].iter().any(|name| own.contains(&quote(self.shell, &program(name)))) { say::HOOK_ON } else { say::HOOK_STRAY }, [name, &file]),
        }
        for (o, at) in &self.others {
            tell(say::RIVAL, [o[2], &short(at)]);
        }
    }
}

/// `list` 是 `mi shellhook` 后面的几个词。交回退出码。
#[cold]
#[inline(never)]
pub fn run(list: &[String]) -> i32 {
    let (what, mut rest) = (list.first().map_or("", |s| s), list.iter().skip(1));
    let (mut shell, mut replace) = (None, false);
    let good = matches!(what, "install" | "uninstall" | "remove" | "status" | "doctor") && loop {
        match rest.next().map(|arg| &**arg) {
            None => break true,
            Some("--replace") if what == "install" => replace = true,
            Some("--shell") if let Some(k) = rest.next().and_then(|s| table::index(SHELLS, b'\n', s)) => shell = Some(k),
            _ => break false,
        }
    };
    if !good {
        let (help, mut out) = (matches!(what, "--help" | "-h"), String::new());
        for i in 0..say::HOOK_USAGE.len() {
            fmt::put(&mut out, &[say::HOOK_USAGE.at(i).get(), "\n"]);
        }
        sys::write_all(if help { sys::STDOUT } else { sys::STDERR }, out.as_bytes());
        return if help { 0 } else { 2 };
    }
    let done = if matches!(what, "status" | "doctor") {
        (0..3).filter(|&k| shell.is_none_or(|s| s == k)).try_for_each(|k| Hook::of(k).map(Hook::status))
    } else if let Some(k) = shell.or_else(current) {
        Hook::of(k).and_then(|h| if what == "install" { h.set_up(replace) } else { h.take_down() })
    } else {
        Err(say::WHICH_SHELL.get().into())
    };
    done.map_or_else(|why| if why.is_empty() { 1 } else { line::leave(1, &[&why]) }, |_| 0)
}

#[cfg(test)]
mod tests {
    use super::*;

    const NAMES: [&str; 3] = [".bashrc", ".zshrc", "conf.d/mi-agent-shellhook.fish"];

    /// 一个空目录里第 `shell` 种的启动文件，写着 `text`；空的是还没有这个文件。
    fn file(name: &str, shell: usize, text: &str) -> PathBuf {
        let at = fsx::test_dir(&["hook-", name, "-", NAMES[shell].rsplit('/').next().unwrap()].concat()).join(NAMES[shell]);
        fsx::mkdir_p(at.parent().unwrap()).unwrap();
        if !text.is_empty() {
            std::fs::write(&at, text).unwrap();
        }
        at
    }

    fn read(at: &Path) -> String {
        std::fs::read_to_string(at).unwrap_or_default()
    }

    fn hook(shell: usize, at: &Path) -> Hook {
        Hook::read(shell, at.into()).unwrap()
    }

    /// 前 `n` 种里这台机器装得了的：macOS 自带的 bash 版本过低，不装，文件不动。几个测试同时来问，只看一次（用的是同一个目录）。
    fn here(n: usize) -> impl Iterator<Item = usize> {
        static OLD: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
        let old = *OLD.get_or_init(|| {
            let old = if cfg!(target_os = "macos") { Hook::old_bash() } else { None };
            if let Some(why) = &old {
                let at = file("old", 0, "export A=1\n");
                assert_eq!((hook(0, &at).install().as_ref(), &*read(&at)), (Err(why), "export A=1\n"));
            }
            old.is_some()
        });
        old as usize..n
    }

    /// 装几遍都只有一段，移除以后和原来一样；末尾没有换行的，留下补上的那一个。
    #[test]
    fn what_was_written_comes_out_again_and_nothing_else_changes() {
        for (k, text) in ["", "export A=1\n", "alias 列='ls'\n\n# 结尾是表情😀\n", "没有换行的结尾😀"].into_iter().enumerate() {
            for shell in here(3) {
                let at = file(&["same", ["0", "1", "2", "3"][k]].concat(), shell, if shell == FISH { "" } else { text });
                for _ in 0..2 {
                    hook(shell, &at).install().unwrap();
                    let now = read(&at);
                    assert_eq!((now.matches(">>> mi-agent shellhook >>>").count(), now.matches("shellhook script").count()), (1, 1), "{now}");
                    assert!(shell == FISH || now.starts_with(text), "{now}");
                }
                let hook = hook(shell, &at);
                assert!(hook.own().is_some_and(|own| own.contains(&quote(shell, &program(own!())))));
                hook.remove().unwrap();
                assert!(shell != FISH || !at.exists());
                assert_eq!(read(&at), if shell == FISH || text.is_empty() || text.ends_with('\n') { if shell == FISH { "" } else { text }.to_owned() } else { [text, "\n"].concat() });
            }
        }
    }

    /// 装过的留在原来的地方：人后来在下面写的几行还在下面。
    #[test]
    fn a_new_version_takes_the_place_of_the_old_one() {
        let old = "export A=1\n# >>> mi-agent shellhook >>>\n旧的一行\n# <<< mi-agent shellhook <<<\nexport B=后面的😀\n";
        // 改名以前装的是另一种记号；两种都在的（手工抄过的），留下新的那一处，旧的几段都去掉。
        let named = old.replace("mi-agent", "litemiyu");
        let both = [old, &named, &named].concat();
        for shell in here(2) {
            for (k, text) in [old, &named, &both].into_iter().enumerate() {
                let at = file(["place", "named", "both"][k], shell, text);
                assert!(hook(shell, &at).own().is_some_and(|own| own.contains("旧的一行")));
                hook(shell, &at).install().unwrap();
                let now = read(&at);
                assert!(now.starts_with("export A=1\n# >>> mi-agent shellhook >>>\n") && now.contains("# <<< mi-agent shellhook <<<\nexport B=后面的😀\n") && !now.contains("旧的一行") && !now.contains("litemiyu shellhook >>>"), "{now}");
                assert_eq!(now.matches("shellhook script").count(), 1, "{now}");
                // 没有换过记号的，移除时也去得掉。
                std::fs::write(&at, text).unwrap();
                hook(shell, &at).remove().unwrap();
                assert_eq!(read(&at), ["export A=1\nexport B=后面的😀\n", "export A=1\nexport B=后面的😀\n", &"export A=1\nexport B=后面的😀\n".repeat(3)][k]);
            }
        }
    }

    /// 记号少了一半、套着、交错着的：装成了的，里面正好有一段新的、旧的一段都没有，人写的几行还在；装不成的说一声，文件一个字节不变。
    #[test]
    fn marks_in_disorder_never_lose_the_new_block() {
        let new = "# >>> mi-agent shellhook >>>\nlitemiyu shellhook script --shell x\n# <<< mi-agent shellhook <<<\n";
        let old = new.replace("mi-agent", "litemiyu");
        let open = "# >>> litemiyu shellhook >>>\n";
        let shut = "# <<< litemiyu shellhook <<<\n";
        for shell in here(2) {
            for (k, (text, place)) in [
                // 新的一段夹在旧的开头、结尾中间，反过来，交错着。
                (["头=1\n", open, new, shut, "尾=😀\n"].concat(), Some("头=1\n|尾=😀\n")),
                (["头=1\n# >>> mi-agent shellhook >>>\n", &old, "# <<< mi-agent shellhook <<<\n尾=😀\n"].concat(), Some("头=1\n|尾=😀\n")),
                (["头=1\n", open, "# >>> mi-agent shellhook >>>\nY\n", shut, "# <<< mi-agent shellhook <<<\n尾=😀\n"].concat(), Some("头=1\n# >>> litemiyu shellhook >>>\n|尾=😀\n")),
                // 旧的少了一半，旁边有好的。
                ([open, "我的=1\n", new, "尾=😀\n"].concat(), Some("# >>> litemiyu shellhook >>>\n我的=1\n|尾=😀\n")),
                ([open, "我的=1\n", new, "中=1\n", &old].concat(), Some("# >>> litemiyu shellhook >>>\n我的=1\n|中=1\n")),
                ([&*old, "中=1\n", new, "尾=😀\n"].concat(), Some("中=1\n|尾=😀\n")),
                (["我的=1\n", shut, "尾=😀\n"].concat(), Some("我的=1\n# <<< litemiyu shellhook <<<\n尾=😀\n|")),
                // 后面还有一个没有结尾的开头，认不出哪一段是自己的：前一种看着像改过，后一种说清多着的是哪一行。
                ([&*old, "我的=1\n", open, "尾=😀\n"].concat(), None),
                ([&*old, "我的=1\n# >>> mi-agent shellhook >>>\n尾=😀\n"].concat(), None),
            ].into_iter().enumerate() {
                let at = file(&["disorder", ["0", "1", "2", "3", "4", "5", "6", "7", "8"][k]].concat(), shell, &text);
                let h = hook(shell, &at);
                let got = h.install();
                let now = read(&at);
                match place {
                    Some(place) => {
                        assert!(got.is_ok() && now == place.replace('|', &h.block()), "{k}：{got:?}\n{now}");
                        assert!(hook(shell, &at).own().is_some_and(|own| own == h.block()), "{k}\n{now}");
                    }
                    None => {
                        let why = got.unwrap_err();
                        assert!(why.contains(&short(&at)) && now == text && h.refused().as_ref() == Some(&why), "{k}：{why}\n{now}");
                        assert_eq!(why.contains("“# >>> mi-agent shellhook >>>”"), k == 8, "{why}");
                    }
                }
            }
        }
    }

    /// fish 的整个文件是自己的：先写新的，再去掉改名以前的；那个文件不是自己写的，不去碰。
    #[test]
    fn the_old_file_for_fish_goes_away() {
        let old = "# >>> litemiyu shellhook >>>\n旧的😀\n";
        let at = file("renamed", FISH, "");
        let was = at.with_file_name(WAS_FISH);
        for new in [false, true] {
            std::fs::write(&was, old).unwrap();
            if new {
                hook(FISH, &at).install().unwrap();
                std::fs::write(&was, old).unwrap();
            }
            let h = hook(FISH, &at);
            assert_eq!((h.own().is_some(), h.at() == at), (true, new), "装着，说的是在用的那个文件");
            h.install().unwrap();
            assert!(read(&at).starts_with("# >>> mi-agent shellhook >>>\n") && !was.exists());
            std::fs::write(&was, old).unwrap();
            hook(FISH, &at).remove().unwrap();
            assert!(!at.exists() && !was.exists());
        }
        std::fs::write(&was, old).unwrap();
        hook(FISH, &at).remove().unwrap();
        assert!(!was.exists());
        std::fs::write(&was, "echo 人自己的😀\n").unwrap();
        assert!(hook(FISH, &at).own().is_none());
        hook(FISH, &at).install().unwrap();
        hook(FISH, &at).remove().unwrap();
        assert_eq!(read(&was), "echo 人自己的😀\n");
    }

    /// 别家的几种记号都停用，人自己写的留着；fish 的改了名，还找得回来。
    #[test]
    fn the_hooks_of_others_are_retired() {
        let text = "头\n# >>> miyu shellhook >>>\na\n# <<< miyu shellhook <<<\n中间😀\n# >>> miyu bash hook >>>\nb\n# <<< miyu bash hook <<<\n尾\n";
        for shell in here(2) {
            let at = file("others", shell, text);
            assert_eq!(hook(shell, &at).others.iter().map(|o| o.0[2]).collect::<Vec<_>>(), ["Miyu", "Miyu"]);
            hook(shell, &at).install().unwrap();
            assert!(read(&at).starts_with("头\n中间😀\n尾\n# >>> mi-agent shellhook >>>\n") && hook(shell, &at).others.is_empty(), "{}", read(&at));
        }
        let at = file("others", FISH, "");
        for name in ["miyu", "miyu-shellhook"] {
            std::fs::write(at.with_file_name([name, ".fish"].concat()), name).unwrap();
        }
        assert_eq!(hook(FISH, &at).others.len(), 2);
        hook(FISH, &at).install().unwrap();
        assert!(hook(FISH, &at).others.is_empty());
        assert_eq!(read(&at.with_file_name("miyu.fish.replaced-by-mi-agent")), "miyu");
    }

    /// 开头的记号没有结尾：后面是人自己写的，不去掉。
    #[test]
    fn a_mark_that_was_never_closed_is_left_alone() {
        let text = "# >>> mi-agent shellhook >>>\n人自己写的😀\n# >>> litemiyu shellhook >>>\n也是人写的\n";
        let at = file("open", 1, text);
        assert!(hook(1, &at).own().is_none());
        hook(1, &at).install().unwrap();
        hook(1, &at).remove().unwrap();
        assert_eq!(read(&at), text);
    }

    /// 缩进过、删了结尾的记号：还在运行，不说没有装，也不再装一段。
    #[test]
    fn a_block_that_was_edited_is_not_called_absent() {
        for shell in here(2) {
            let at = file("edited", shell, "头😀\n");
            hook(shell, &at).install().unwrap();
            let own = read(&at);
            for text in [own.replace("\n#", "\n  #"), own.replace("# <<<", "")] {
                std::fs::write(&at, &text).unwrap();
                let h = hook(shell, &at);
                assert!(h.edited() && h.install().unwrap_err() == h.refused().unwrap() && h.take_down().is_err());
                assert_eq!(read(&at), text);
            }
        }
    }

    /// 链接指着的文件还没有：不把链接换成真的文件，也不替人建。
    #[test]
    fn a_link_to_nothing_is_not_replaced() {
        for shell in 0..3 {
            let (at, to) = (file("dangling", shell, ""), fsx::test_dir("hook-dotfiles").join("还没有😀"));
            fsx::link(&to, &at).unwrap();
            std::fs::remove_dir(&to).unwrap();
            let why = hook(shell, &at).install().unwrap_err();
            assert!(why.contains(&short(&at)) && why.contains(&short(&to)) && at.is_symlink() && !to.exists(), "{why}");
        }
    }

    /// 改不了的说明是哪个文件、为什么，内容不变；fish 的文件不是自己写的不去碰。
    #[test]
    fn what_cannot_be_changed_stays_as_it_was() {
        let at = file("locked", 1, "export A=只读😀\n");
        let mut locked = at.metadata().unwrap().permissions();
        locked.set_readonly(true);
        std::fs::set_permissions(&at, locked).unwrap();
        let why = hook(1, &at).install().unwrap_err();
        assert!(why.starts_with(&["无法修改 ", &short(&at), "："].concat()), "{why}");
        assert_eq!(read(&at), "export A=只读😀\n");
        let at = file("foreign", FISH, "echo 人自己的😀\n");
        let why = hook(FISH, &at).install().unwrap_err();
        assert!(why.contains(&short(&at)) && !why.contains("无法修改"), "{why}");
        assert_eq!(read(&at), "echo 人自己的😀\n");
    }
}
