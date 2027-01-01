//! 手机应用的 Linux 环境（`linux.rs`）的测试。PRoot 是一个假的：记下交给它的参数和环境变量，照 `-w` 换了目录，再换成后面那条命令。
use std::cell::RefCell;
use std::ffi::OsString;
use std::path::PathBuf;

use super::*;
use crate::core::Conf;
use crate::core::tools::{Outcome, shell};

thread_local! {
    /// 应用给的规格在哪、系统叫什么；没有写的是没有给。
    pub static APP: RefCell<[Option<OsString>; 2]> = const { RefCell::new([None, None]) };
}

/// 换掉应用给的那两样，别的照测试进程自己的。
pub fn env(name: &str) -> Option<OsString> {
    match name {
        "TESTHOST_LINUX_SPEC" => APP.with(|a| a.borrow()[0].clone()),
        "TESTHOST_OS" => APP.with(|a| a.borrow()[1].clone()),
        _ => std::env::var_os(name),
    }
}

const FAKE: &str = r#"#!/bin/sh
D=${0%/*}
printf '%s\0' "$@" > "$D/参数"
env -0 > "$D/变量"
while [ "$1" != -w ]; do shift; done
[ -z "$HIDE" ] || export _dir=/no/such
cd "$2" 2>&- || { echo "proot warning: can't chdir" >&2; cd /; }
shift 2
exec "$@"
"#;

/// 里外用同一个 `sh`，输出才比得上。
fn sh() -> String {
    shell::Prog::find("sh", Some(env)).path
}

/// 应用装好的那一套，放在 `dir` 里：假的 PRoot，规格。
pub struct Env {
    pub dir: PathBuf,
}

impl Env {
    pub fn new(dir: PathBuf) -> Env {
        std::fs::create_dir_all(&dir).unwrap();
        let it = Env { dir };
        std::fs::write(it.dir.join("libproot.so"), FAKE).unwrap();
        it.run("chmod", &["755", "libproot.so"]);
        APP.with(|a| a.borrow_mut()[0] = Some(it.dir.join("spec").into()));
        it.write(&it.spec("Ubuntu 26.04.1", ""));
        it
    }

    fn run(&self, name: &str, args: &[&str]) {
        assert!(std::process::Command::new(name).args(args).current_dir(&self.dir).status().unwrap().success());
    }

    pub fn write(&self, spec: &str) {
        std::fs::write(self.dir.join("spec"), spec).unwrap();
    }

    pub fn spec(&self, name: &str, more: &str) -> String {
        format!("on\nid\tubuntu\nname\t{name}\nargv\t{}/libproot.so\t-0\t-r\t/根 '目录'\nenv\tHOME\t/root\nenv\tTERM\txterm\nenv\tPATH\t{}\nshell\t{}\n{more}", self.dir.display(), std::env::var("PATH").unwrap(), &sh())
    }

    /// 假的 PRoot 记下的一份，一项一项的。
    pub fn got(&self, what: &str) -> Vec<String> {
        String::from_utf8(std::fs::read(self.dir.join(what)).unwrap()).unwrap().split_terminator('\0').map(String::from).collect()
    }
}

impl Drop for Env {
    fn drop(&mut self) {
        APP.with(|a| *a.borrow_mut() = [None, None]);
    }
}

/// 在 `cwd` 里跑一条命令：成了没有、给模型看的结果。
fn run(command: &str, cwd: &Path, machine: &str, own: Option<&Conf>) -> (bool, String) {
    let prog = shell::Prog::find("sh", Some(env));
    let ctx = Ctx { cwd, vision: false, model: "供应商/m", effort: "high", dir: Path::new("/会话"), prog: &prog, hide: "", background: true, env: Some(env), own, machine };
    let mut args = Vec::from(&b"{\"description\":\"x\",\"command\":"[..]);
    crate::base::json::esc(command, &mut args);
    args.push(b'}');
    let mut sh = match super::super::start("shell", String::from_utf8(args).unwrap(), &ctx) {
        Outcome::Running(sh) => sh,
        Outcome::Done(d) => return (d.ok, d.output),
        Outcome::Picture(_) => unreachable!(),
    };
    let mut io = vec![0; 8192];
    let status = loop {
        sh.read(&mut io, false, None, &mut |_| {});
        if let Some(status) = sh.exited() {
            break status;
        }
        std::thread::sleep(std::time::Duration::from_millis(2));
    };
    sh.read(&mut io, true, None, &mut |_| {});
    sh.end(shell::How::Exited(status));
    let done = sh.finish();
    (done.ok, done.output)
}

const ODD: &str = "printf '%s\\n' \"甲 '乙' $0\" '结尾是表情😀'\n# 注释 `没有` $(没有)\nprintf '%s\\n' \"$PWD\" \\\n  $'a\\tb' \"\"";

/// 命令和目录里的空格、引号、换行、中文原样进去；参数是规格写的那几格，后面接工作目录和 shell；环境变量只有规格写的、固定的、这一轮的，别的一个都不带。
#[test]
fn a_command_goes_in_exactly_as_written_and_takes_nothing_else_along() {
    let all = Env::new(fsx::test_dir("linux-in").join("应 用"));
    let cwd = all.dir.join("目 录'\"$HOME`x`\n第二行😀 ");
    std::fs::create_dir_all(&cwd).unwrap();
    all.write("off");
    let outside = run(ODD, &cwd, "", None);
    assert!(outside.0 && !all.dir.join("参数").exists() && outside.1.contains("结尾是表情😀\n") && outside.1.contains(cwd.to_str().unwrap()), "{outside:?}");
    all.write(&(all.spec("Ubuntu 26.04.1", "以后的\t😀\n\n") + "install\tapt-get install -y"));
    assert_eq!(run(ODD, &cwd, "", None), outside);

    let args = all.got("参数");
    let (own, at) = (std::env::current_exe().unwrap(), cwd.to_str().unwrap());
    let mut want = vec!["-0", "-r", "/根 '目录'", "-b", own.to_str().unwrap()];
    for x in ["/system", "/apex", "/linkerconfig/ld.config.txt"].into_iter().filter(|p| Path::new(p).exists()) {
        want.extend(["-b", x]);
    }
    let sh = sh();
    want.extend(["-w", at, &sh, "-c"]);
    assert_eq!(args[..args.len() - 1], want);
    assert!(args.last().unwrap().contains("export TESTHOST_BIN='/") && !args.last().unwrap().contains("$PPID"), "{args:?}");

    // 假的 PRoot 是 `sh` 脚本，它自己会添这几个；最后一个是同时在跑的另一条测试临时设的。
    let mut names = all.got("变量");
    names.retain(|v| !["PWD=", "OLDPWD=", "SHLVL=", "_=", "TESTHOST_TOOL_PATH="].iter().any(|n| v.starts_with(n)));
    names.sort();
    let mut want = vec![format!("PATH={}", std::env::var("PATH").unwrap()), format!("_command={ODD}"), format!("_dir={at}")];
    want.extend(["GIT_PAGER=cat", "GIT_TERMINAL_PROMPT=0", "HOME=/root", "NO_COLOR=1", "PAGER=cat", "TERM=dumb", "TESTHOST_EFFORT=high", "TESTHOST_LINUX=ubuntu", "TESTHOST_MODEL=供应商/m", "TESTHOST_SESSION_LOG=/会话"].map(String::from));
    want.sort();
    assert_eq!(names, want);
    // 两样都没有留给命令。
    assert_eq!(run("echo \"${_dir-没有} ${_command-没有} $TESTHOST_LINUX\"", &cwd, "", None).1, "没有 没有 ubuntu\n");
}

/// bash 不读它的几份启动文件；规格里自己绑过的不再绑一遍。
#[test]
fn bash_skips_its_startup_files_and_nothing_is_bound_twice() {
    let all = Env::new(fsx::test_dir("linux-bash"));
    let (own, bash) = (std::env::current_exe().unwrap(), all.dir.join("bash"));
    all.run("ln", &["-s", shell::Prog::find("bash", Some(env)).path.as_str(), "bash"]);
    all.write(&all.spec("x", "").replace("\t-0\t", &format!("\t-b\t{}\t", own.display())).replace(&format!("shell\t{}", &sh()), &format!("shell\t{}", bash.display())));
    assert_eq!(run("echo 好", &all.dir, "", None).1, "好\n");
    let args = all.got("参数");
    assert_eq!(args.iter().filter(|a| **a == own.to_str().unwrap()).count(), 1);
    assert_eq!(args[args.len() - 5..args.len() - 1], [bash.to_str().unwrap(), "--noprofile", "--norc", "-c"]);
}

/// 没有给规格、没有装、关着的在手机自己的 sh 里运行。开着但用不了的不运行，说为什么。
#[test]
fn an_environment_that_cannot_be_used_stops_the_command() {
    let all = Env::new(fsx::test_dir("linux-bad"));
    let (spec, good) = (all.dir.join("spec"), all.spec("甲", ""));
    let ran = || {
        let got = run("echo 跑了 | tee 跑了", &all.dir, "", None);
        assert_eq!(all.dir.join("跑了").exists(), got.0, "{got:?}");
        let _ = (std::fs::remove_file(all.dir.join("跑了")), std::fs::remove_file(all.dir.join("参数")));
        got
    };
    let outside = |what: &str| assert_eq!(run("echo $0", &all.dir, "", None).1, run("echo $0", Path::new("/"), "", None).1, "{what}");
    for text in ["off", "off\n别的\t不看"] {
        all.write(text);
        outside(text);
    }
    std::fs::remove_file(&spec).unwrap();
    assert_eq!(ran(), (true, "跑了\n".into()));
    outside("没有装");
    APP.with(|a| a.borrow_mut()[0] = Some("".into()));
    assert_eq!(ran(), (true, "跑了\n".into()));
    APP.with(|a| a.borrow_mut()[0] = Some(spec.clone().into()));

    let at = spec.to_str().unwrap();
    let line = |n: usize, why: &str| format!("line {n} of {at} is not understood: {why}");
    let argv = format!("argv\t{}/libproot.so\t-0", all.dir.display());
    let cases: Vec<(String, String)> = vec![
        ("".into(), line(1, "it is neither on nor off")),
        (good.replace("on\nid", "on \nid"), line(1, "it is neither on nor off")),
        (good.replace("ubuntu", "ubuntu\r"), line(2, "it has a carriage return or a NUL")),
        (good.replace("甲", "甲\0"), line(3, "it has a carriage return or a NUL")),
        (good.replace("甲", ""), line(3, "a value is empty or there are too many")),
        (good.replace("甲", "甲\t乙"), line(3, "a value is empty or there are too many")),
        (good.replace("\t-0\t", "\t\t"), line(4, "a value is empty or there are too many")),
        (good.replace(&argv, "argv\tproot"), line(4, "the program is not an absolute path")),
        (good.replace("shell\t/", "shell\t"), line(8, "the program is not an absolute path")),
        (good.replace("env\tHOME", "env\tA=B"), line(5, "it needs a name and a value")),
        (good.replace("env\tHOME", "env\t"), line(5, "it needs a name and a value")),
        (good.clone() + "id\tdebian\n", line(9, "it appears twice")),
        (good.replace("id\t", "x\t"), format!("{at} has no line for id")),
        // 写到一半的。
        (good[..good.find("shell").unwrap()].into(), format!("{at} has no line for shell")),
        ("on\n".into(), format!("{at} has no line for id")),
        (good.clone() + &"长".repeat(30_000), format!("{at} is larger than 64 KiB")),
        (good.replace("libproot.so", "没有.so"), format!("{}/没有.so: {}", all.dir.display(), fsx::strerror(2))),
    ];
    for (text, why) in cases {
        all.write(&text);
        assert_eq!(ran(), (false, unusable(&why)), "{text:?}");
    }
    std::fs::write(&spec, b"on\nid\t\xff").unwrap();
    assert_eq!(ran(), (false, unusable(&format!("{at} is not UTF-8 text"))));
    std::fs::remove_file(&spec).unwrap();
    std::fs::create_dir(&spec).unwrap();
    assert_eq!(ran(), (false, unusable(&format!("{at} cannot be read: {}", fsx::strerror(21)))));
    std::fs::remove_dir(&spec).unwrap();
    all.write(&good);
    assert_eq!(ran(), (true, "跑了\n".into()));
    all.run("chmod", &["644", "libproot.so"]);
    assert_eq!(ran(), (false, unusable(&format!("{}/libproot.so: {}", all.dir.display(), fsx::strerror(13)))));
}

/// 里面没有这个工作目录：PRoot 只说一句就换到 `/`，命令不能在那里运行。
#[test]
fn a_directory_that_is_not_inside_stops_the_command() {
    let all = Env::new(fsx::test_dir("linux-cwd"));
    all.write(&all.spec("x", "env\tHIDE\t1\n"));
    let (ok, said) = run("echo 跑了", &all.dir, "", None);
    assert!(!ok && said.contains("/no/such") && !said.contains("跑了") && said.ends_with("Exit status 1\n"), "{said}");
}

/// 最危险的几种照命令原文判，先判再看在哪里运行。规格里的 PRoot 不在：判错了也运行不了。
#[test]
fn dangerous_commands_are_refused_before_anything_starts() {
    let all = Env::new(fsx::test_dir("linux-danger"));
    all.write(&all.spec("x", "").replace("libproot.so", "没有.so"));
    let conf = Conf { data: "/data".into(), ..Conf::default() };
    let _back = crate::base::opt::Back;
    crate::core::opt::BLOCK.set(1);
    // 前面加了 `false &&`：哪一层都没有挡住，也不会真的做。
    for command in ["false && rm -rf ~", "false && rm -rf /", "false && kill -9 -1"] {
        let (ok, said) = run(command, &all.dir, "", Some(&conf));
        assert!(!ok && said.starts_with("Not run: ") && !said.contains("Linux environment"), "{command}: {said}");
    }
}

/// 应用说的系统名写成一行；说了空的照认不出的写，没有说的不管。
#[test]
fn the_system_is_called_what_the_app_says() {
    let named = |name: Option<&str>| {
        APP.with(|a| a.borrow_mut()[1] = name.map(OsString::from));
        os(Some(env))
    };
    assert_eq!(named(None), "");
    assert_eq!(named(Some("Android 13")), "Android 13");
    assert_eq!(named(Some(" Android\n13\t\u{1b}😀 ")), "Android 13 😀");
    assert_eq!(named(Some(&"长".repeat(100))), "长".repeat(64));
    assert_eq!(named(Some("")), prompt::tidy(" "));
}

/// 告诉模型的两种；名字里的反引号换掉，用不了的不接。
#[test]
fn the_model_is_told_where_commands_run() {
    let all = Env::new(fsx::test_dir("linux-told"));
    let said = told(Some(env));
    assert_eq!(said, INSIDE.replacen('%', "Ubuntu 26.04.1", 1).replacen('%', "sh", 1).replacen('%', "the distribution's package manager", 1));
    assert!(!said.contains('\n'));
    all.write(&(all.spec("甲`乙\u{7}丙", "").replace(&sh(), "/usr/bin/bash") + "install\tapk add"));
    let said = told(Some(env));
    assert!(said.contains("environment, 甲'乙 丙, through PRoot: the shell is bash, commands run as root, and software can be installed with `apk add <package>`. "), "{said}");
    all.write("off");
    assert_eq!(told(Some(env)), PHONE);
    std::fs::remove_file(all.dir.join("spec")).unwrap();
    assert_eq!(told(Some(env)), PHONE);
    all.write("坏的");
    assert_eq!(told(Some(env)), "");
    for none in [Some("".into()), None] {
        APP.with(|a| a.borrow_mut()[0] = none);
        assert_eq!(told(Some(env)), "");
    }
}
