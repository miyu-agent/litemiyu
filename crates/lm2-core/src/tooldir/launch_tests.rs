//! Android 上执行 tools 目录里的一件（AD-103）：脚本交给解释器读，参数、标准输入输出、退出码、环境变量和直接执行一样。
//! 文件都不带执行位（`0o644`）：应用进程执行不了自己数据目录里的文件，这里用没有执行位来模拟「直接执行会被拒」。电脑上的
//! `sh` 在 `/bin/sh`，测试把它当系统的 `sh` 交进去。

use std::io::Write;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use super::super::tests::scratch;
use super::*;

const SH: &str = "/bin/sh";

fn file(path: &Path, bytes: &[u8], mode: u32) -> PathBuf {
    std::fs::create_dir_all(path.parent().expect("有上级")).expect("建得了");
    std::fs::write(path, bytes).expect("写得进");
    std::fs::set_permissions(path, std::fs::Permissions::from_mode(mode)).expect("改得了");
    path.to_path_buf()
}

/// 跑起来，标准输入写 `input`：退出码、标准输出、标准错误。起不来的交回起不来的错。
fn run(mut c: Command, input: &str) -> std::io::Result<(i32, String, String)> {
    let mut child = c
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()?;
    child
        .stdin
        .take()
        .expect("接了管道")
        .write_all(input.as_bytes())
        .expect("写得进");
    let out = child.wait_with_output().expect("等得到");
    Ok((
        out.status.code().expect("退出了"),
        String::from_utf8(out.stdout).expect("UTF-8"),
        String::from_utf8(out.stderr).expect("UTF-8"),
    ))
}

/// `sh` 的几种写法（Android 的 `/system/bin/sh`、`/bin/sh`、`/usr/bin/env sh`）和没有 `#!` 的文本都交给系统的 `sh`：`$0` 是
/// 文件路径，参数（中文、表情、空格）、标准输入、标准输出、标准错误、环境变量、退出码都照原样。
#[test]
fn sh_scripts_run_through_the_system_sh_like_a_direct_exec() {
    let root = scratch("launch-sh");
    let body = r#"printf '0=%s\n' "$0"
for a in "$@"; do printf '[%s]\n' "$a"; done
read line; printf '读到：%s\n' "$line"
printf '变量：%s\n' "$H152_VAR"
echo 错误😀 >&2
exit 7"#;
    for (name, head) in [
        ("android", "#!/system/bin/sh\n"),
        ("bin", "#!/bin/sh\n"),
        ("env", "#!/usr/bin/env sh\n"),
        ("spaced", "#!  /system/bin/sh  \r\n"),
        ("bare", ""),
    ] {
        let tool = file(
            &root.join(format!("工具{name}")),
            format!("{head}{body}\n").as_bytes(),
            0o644,
        );
        let mut c = command(&tool, Path::new(SH));
        c.args(["你好", "带 空格", "表情😀"])
            .env("H152_VAR", "值🌸");
        let got = run(c, "一行输入🎉\n").unwrap_or_else(|e| panic!("{name} 起不来：{e}"));
        assert_eq!(
            got,
            (
                7,
                format!(
                    "0={}\n[你好]\n[带 空格]\n[表情😀]\n读到：一行输入🎉\n变量：值🌸\n",
                    tool.display()
                ),
                "错误😀\n".to_owned()
            ),
            "{name}"
        );
    }
    let _ = std::fs::remove_dir_all(&root);
}

/// `#!` 行里解释器后面的那一段照内核的做法当一个参数，放在文件路径前面：`#!/bin/sh -e` 带上 `-e`。
#[test]
fn the_argument_on_the_hash_bang_line_goes_before_the_file() {
    let root = scratch("launch-arg");
    let tool = file(
        &root.join("严格"),
        b"#!/system/bin/sh -e\nfalse\necho \xe6\x9c\xaa\xe5\x81\x9c\n",
        0o644,
    );
    let got = run(command(&tool, Path::new(SH)), "").expect("起得来");
    assert_eq!(got, (1, String::new(), String::new()));
    let _ = std::fs::remove_dir_all(&root);
}

/// 别的解释器照 `PATH` 找（`#!` 行里写的位置不看，`/usr/bin/env 名字` 也一样）：找到了用它读这个文件，`#!` 行里的参数、
/// 文件路径、调用的参数依次交给它。找不到的起不来，报错写明是哪一个解释器。
#[test]
fn other_interpreters_are_looked_up_in_path() {
    let root = scratch("launch-interp");
    let bin = root.join("bin");
    file(
        &bin.join("myinterp"),
        b"#!/bin/sh\nfor a in \"$@\"; do printf '<%s>' \"$a\"; done; echo\nexit 3\n",
        0o755,
    );
    let path = format!("/nowhere:{}", bin.display());
    for (name, head, pre) in [
        ("abs", "#!/opt/nowhere/myinterp -x\n", "<-x>"),
        ("env", "#!/usr/bin/env myinterp\n", ""),
        ("envs", "#!/usr/bin/env -S myinterp -u\n", "<-u>"),
    ] {
        let tool = file(
            &root.join(format!("脚本{name}")),
            format!("{head}print('不会跑到')\n").as_bytes(),
            0o644,
        );
        let mut c = command(&tool, Path::new(SH));
        c.args(["你好😀"]).env("PATH", &path);
        let got = run(c, "").unwrap_or_else(|e| panic!("{name} 起不来：{e}"));
        assert_eq!(
            got,
            (
                3,
                format!("{pre}<{}><你好😀>\n", tool.display()),
                String::new()
            ),
            "{name}"
        );
    }
    let tool = file(&root.join("缺"), b"#!/usr/bin/python-nowhere\n", 0o644);
    let mut c = command(&tool, Path::new(SH));
    c.env("PATH", &path);
    let err = run(c, "").expect_err("没有这个解释器");
    let text = failed(&tool, &command(&tool, Path::new(SH)), &err);
    assert!(
        text.starts_with(&format!(
            "litemiyu tool: cannot run {}: its interpreter python-nowhere could not be started: ",
            tool.display()
        )),
        "{text}"
    );
    let _ = std::fs::remove_dir_all(&root);
}

/// 二进制（ELF 开头，或者开头一段里有 NUL）照旧直接执行这个文件；被系统拒绝时那一句写明 Android 不让应用执行自己数据目录里的
/// 程序文件。
#[test]
fn binaries_are_executed_directly_and_a_refusal_says_why() {
    let root = scratch("launch-bin");
    let elf = file(&root.join("程序"), b"\x7fELF\x02\x01\x01\0rest", 0o644);
    let nul = file(&root.join("数据"), b"abc\0def\n", 0o644);
    for tool in [&elf, &nul] {
        let c = command(tool, Path::new(SH));
        assert_eq!(c.get_program(), tool.as_os_str());
        assert_eq!(c.get_args().count(), 0);
    }
    let c = command(&elf, Path::new(SH));
    let err = run(command(&elf, Path::new(SH)), "").expect_err("没有执行位");
    assert_eq!(err.kind(), std::io::ErrorKind::PermissionDenied);
    assert_eq!(
        failed(&elf, &c, &err),
        format!(
            "litemiyu tool: cannot run {}: {err}; Android does not let an app execute program files stored in its own data directory\n",
            elf.display()
        )
    );
    // 真的二进制、有执行位的照常跑。
    let real = root.join("true");
    std::fs::copy("/bin/true", &real).expect("拷得了");
    std::fs::set_permissions(&real, std::fs::Permissions::from_mode(0o755)).expect("改得了");
    assert_eq!(run(command(&real, Path::new(SH)), "").expect("起得来").0, 0);
    let _ = std::fs::remove_dir_all(&root);
}

/// 读不了开头的（没有这个文件）照旧交给系统去执行，报错照原样。
#[test]
fn an_unreadable_file_is_left_to_the_system() {
    let root = scratch("launch-gone");
    let gone = root.join("没有");
    let c = command(&gone, Path::new(SH));
    assert_eq!(c.get_program(), gone.as_os_str());
    let _ = std::fs::remove_dir_all(&root);
}

/// AD-110：没有执行位、开头是 `#!` 的普通文件算一件（共享存储上设不上执行位，权限是 `0o660`）；有执行位的照旧算；两样都没有的
/// 不算：中文和表情开头、`#!` 不在最开头（空格、BOM 在前面）、空文件、只有一个 `#`、没有执行位的二进制。
#[test]
fn a_hash_bang_file_counts_without_the_exec_bit() {
    let dir = scratch("counts");
    let counted = |p: &Path| counts(p, &std::fs::metadata(p).expect("有这个文件"));
    let yes = [
        file(
            &dir.join("行数📏"),
            "#!/system/bin/sh\necho 数行数📏\n".as_bytes(),
            0o660,
        ),
        file(&dir.join("env"), b"#!/usr/bin/env python3\n", 0o644),
        file(&dir.join("bare"), b"#!", 0o600),
        file(&dir.join("exec"), "echo 有执行位😀\n".as_bytes(), 0o755),
        file(&dir.join("elf"), b"\x7fELF\x02\x01\x01", 0o700),
    ];
    for p in &yes {
        assert!(counted(p), "应当算：{}", p.display());
    }
    let no = [
        file(
            &dir.join("中文"),
            "你好😀\n#!/system/bin/sh\n".as_bytes(),
            0o660,
        ),
        file(&dir.join("space"), b" #!/bin/sh\n", 0o644),
        file(&dir.join("bom"), "\u{feff}#!/bin/sh\n".as_bytes(), 0o644),
        file(&dir.join("empty"), b"", 0o660),
        file(&dir.join("one"), b"#", 0o644),
        file(&dir.join("elf-noexec"), b"\x7fELF\x02\x01\x01", 0o644),
    ];
    for p in &no {
        assert!(!counted(p), "不应当算：{}", p.display());
    }
    let _ = std::fs::remove_dir_all(&dir);
}

/// AD-110：算上的那种（`0o660`、`#!/system/bin/sh` 的写法，同真机上模型写的）照 [`command`] 跑得起来：`--help` 的第一行是说明，
/// 参数照传、退出码照旧（中文和表情）。
#[test]
fn a_counted_hash_bang_file_runs_and_tells_its_help() {
    let dir = scratch("counted-run");
    let tool = file(
        &dir.join("lines"),
        "#!/system/bin/sh\nif [ \"$1\" = --help ]; then echo \"数行数📏：数一个文件有几行\"; echo 第二行; exit 0; fi\nwc -l < \"$1\" | tr -d ' '\nexit 3\n"
            .as_bytes(),
        0o660,
    );
    let text = file(&dir.join("文本😀.txt"), "一\n二🙂\n三\n".as_bytes(), 0o660);
    assert!(counts(&tool, &std::fs::metadata(&tool).expect("有")));
    let mut help = command(&tool, Path::new(SH));
    help.arg("--help");
    let (rc, out, _) = run(help, "").expect("起得来");
    assert_eq!(rc, 0);
    assert_eq!(
        super::super::help::first_line(&out),
        "数行数📏：数一个文件有几行"
    );
    let mut c = command(&tool, Path::new(SH));
    c.arg(&text);
    let (rc, out, _) = run(c, "").expect("起得来");
    assert_eq!((rc, out.as_str()), (3, "3\n"));
    let _ = std::fs::remove_dir_all(&dir);
}
