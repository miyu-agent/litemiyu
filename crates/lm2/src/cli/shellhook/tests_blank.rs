//! 回车钩子里判「命令行是不是全是空白」的那一句（2026-11-28 审计第 9 条）：原来是 `[[ -z ${buffer//[[:space:]]/} ]]`，先删掉
//! 所有空白再看剩下的空不空，bash、zsh 的这种替换对长度是平方的（贴了 300 kB 的日志，每按一次回车先卡三四秒）。换成只看有没有
//! 一个不是空白的字：
//!
//! - 两份脚本里用的就是换上的那一句，原来的那一句不在了；
//! - 真起机器上有的每一种 shell（bash、zsh；bash 另找 `/bin/bash` 和环境变量 `LM2_BASH32` 指的那一个，Mac 自带的是 3.2，本机
//!   没有的不跑），在 C 和 UTF-8 两种语言环境下逐个情形比：空的、全空白的、只有制表和换行的、有内容的、带通配符字符的、多字节的
//!   （中文、表情、组合字符、全角空格、不换行空格）、不是 UTF-8 的字节，换上的那一句和原来的判得一样；
//! - 300 kB 的命令行：换上的那一句、bash 回车时整个「是不是一句话」（`__litemiyu_is_talk`，多行的交给程序判，这里的程序是
//!   `false`）连起 shell 在内都在两秒以内（实测几十毫秒，原来三四秒）。

use std::ffi::{OsStr, OsString};
use std::os::unix::ffi::OsStrExt;
use std::path::Path;
use std::process::Command;
use std::time::{Duration, Instant};

use super::script;
use super::shells::Shell;

/// bash 里那一句：有不是空白的字时为真。
const BASH: &str = "[[ $buffer == *[![:space:]]* ]]";
/// zsh 里那一句：全是空白时为真。
const ZSH: &str = "[[ $buffer != *[![:space:]]* ]]";
/// 原来两份脚本里的那一句：全是空白时为真。
const OLD: &str = "[[ -z ${buffer//[[:space:]]/} ]]";

fn cases() -> Vec<OsString> {
    let text = [
        "",
        " ",
        "\t",
        "\n",
        "\r\n",
        "\u{b}\u{c}",
        "  \t \n\n\t  ",
        "a",
        "  a  ",
        "\ta\n",
        "\n\n末尾是中文",
        "*",
        "?",
        "[",
        "]",
        "[!a]",
        "*[![:space:]]*",
        "\\",
        "'\"$()",
        "中文",
        " 中 ",
        "😀",
        "e\u{301}",
        "\u{3000}",
        " \u{3000} \t",
        "\u{a0}",
        "\u{2003}\n",
    ];
    let mut all: Vec<OsString> = text.iter().map(OsString::from).collect();
    for bytes in [&b"\xff"[..], b" \xe4\xb8", b"\t\x80\n"] {
        all.push(OsStr::from_bytes(bytes).to_owned());
    }
    all
}

/// 机器上有的、版本各不一样的 bash 和 zsh：（名字、程序、是不是 zsh）。
fn shells() -> Vec<(String, String, bool)> {
    let mut found: Vec<(String, String, bool)> = Vec::new();
    let mut seen = Vec::new();
    let bash32 = std::env::var("LM2_BASH32").ok();
    let candidates = ["bash", "/bin/bash"]
        .into_iter()
        .map(|p| (p.to_owned(), false))
        .chain(bash32.map(|p| (p, false)))
        .chain([("zsh".to_owned(), true)]);
    for (program, zsh) in candidates {
        let Ok(out) = Command::new(&program).arg("--version").output() else {
            continue;
        };
        let version = String::from_utf8_lossy(&out.stdout)
            .lines()
            .next()
            .unwrap_or_default()
            .to_owned();
        if !out.status.success() || seen.contains(&version) {
            continue;
        }
        seen.push(version.clone());
        found.push((version, program, zsh));
    }
    found
}

/// 在 `program` 里对每个情形跑 `expr`，交回一串 0、1（为真是 1）。
fn judge(program: &str, zsh: bool, locale: &str, expr: &str) -> String {
    let script =
        format!("for buffer in \"$@\"; do if {expr}; then printf 1; else printf 0; fi; done");
    let mut c = Command::new(program);
    if zsh {
        c.arg("-f");
    }
    let out = c
        .args(["-c", &script, "judge"])
        .args(cases())
        .env("LC_ALL", locale)
        .output()
        .expect("起得了 shell");
    assert!(out.status.success(), "{program} {locale}：{out:?}");
    String::from_utf8(out.stdout).expect("只有 0、1")
}

#[test]
fn both_scripts_use_the_linear_check() {
    let bash = script::render(Shell::Bash, Path::new("/x/litemiyu"));
    let zsh = script::render(Shell::Zsh, Path::new("/x/litemiyu"));
    assert!(bash.contains(&format!("{BASH} || return 1")), "bash 的钩子");
    assert!(zsh.contains(&format!("if {ZSH}; then")), "zsh 的钩子");
    for text in [&bash, &zsh] {
        assert!(
            !text.contains("${buffer//[[:space:]]/}"),
            "原来那一句不在了"
        );
    }
}

#[test]
fn the_linear_check_agrees_with_the_old_one_in_every_shell_here() {
    let shells = shells();
    assert!(!shells.is_empty(), "机器上一种 bash、zsh 都没有");
    let count = cases().len();
    for (version, program, zsh) in &shells {
        for locale in ["C", "C.UTF-8", "en_US.UTF-8"] {
            let old = judge(program, *zsh, locale, OLD);
            assert_eq!(old.len(), count, "{version} {locale}");
            let new = if *zsh {
                judge(program, true, locale, ZSH)
            } else {
                // bash 那一句为真是「有内容」：和「全是空白」反着。
                judge(program, false, locale, BASH)
                    .chars()
                    .map(|c| if c == '1' { '0' } else { '1' })
                    .collect()
            };
            assert_eq!(new, old, "{version}（{program}）在 {locale} 下判得不一样");
            // 头几个是全空白的、后面有内容的：两种都认得（不是两边一起错）。
            assert!(old.starts_with("1111111"), "{version} {locale}：{old}");
            assert_eq!(&old[7..8], "0", "{version} {locale}：{old}");
        }
    }
}

/// 一次判最多多久：连起 shell 在内。本机实测几十毫秒；原来的写法 300 kB 要三四秒。机器很忙时也留出余量。
const LIMIT: Duration = Duration::from_secs(2);

/// 300 kB 的命令行（四千多行日志，同审计报告的量法）。
fn pasted() -> String {
    (1..=6000)
        .map(|i| format!("line {i} of the pasted error log: 出错了 something failed\n"))
        .collect()
}

#[test]
fn a_long_command_line_is_judged_in_linear_time() {
    let buffer = pasted();
    assert!(buffer.len() > 300_000);
    // 一个参数最多 128 KiB（Linux 的 MAX_ARG_STRLEN）：命令行的字放在文件里，shell 自己读进来。
    let file = std::path::PathBuf::from(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../target/lm2-test"
    ))
    .join(format!("blank-{}.txt", std::process::id()));
    std::fs::create_dir_all(file.parent().unwrap()).unwrap();
    std::fs::write(&file, &buffer).unwrap();
    let bash = script::render(Shell::Bash, Path::new("false"));
    for (version, program, zsh) in shells() {
        let expr = if zsh { ZSH } else { BASH };
        let mut c = Command::new(&program);
        if zsh {
            c.arg("-f");
        }
        let script = format!("buffer=$(<\"$1\"); {expr}; exit 0");
        let started = Instant::now();
        let status = c
            .args(["-c", &script, "judge"])
            .arg(&file)
            .env("LC_ALL", "C.UTF-8")
            .status()
            .expect("起得了 shell");
        let took = started.elapsed();
        assert!(status.success());
        assert!(took < LIMIT, "{version}：{took:?}");
        if zsh {
            continue;
        }
        // bash 回车时整个「是不是一句话」：钩子照原样装进一个不交互的 bash（`bind` 的警告不管），多行的交给程序判。
        let whole =
            "eval \"$1\" 2>/dev/null; b=$(<\"$2\"); __litemiyu_is_talk \"$b\"; printf '%s' $?";
        let started = Instant::now();
        let out = Command::new(&program)
            .args(["-c", whole, "judge", &bash])
            .arg(&file)
            .env("LC_ALL", "C.UTF-8")
            .output()
            .expect("起得了 shell");
        let took = started.elapsed();
        assert_eq!(out.stdout, b"0", "{version}：交给程序判，程序说是话");
        assert!(took < LIMIT, "{version} 整个判一遍：{took:?}");
    }
    let _ = std::fs::remove_file(&file);
}
