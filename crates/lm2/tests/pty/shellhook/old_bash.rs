//! 太旧的 bash（macOS 自带的 3.2）上装 shell 集成（2026-11-30 帮手一百零五，已知没修的第一条）：钩子在 4.4 以下的 bash 上
//! 跑不了，`shellhook install` 以前照样写进 `.bashrc`、以 0 退出、什么也不说。现在认出来就不写，说和 `doctor` 同一句话，
//! 以非零退出。Linux 上没有旧的 bash：放一个假的 `bash`（问版本时答 `3 2 57`），`SHELL` 指着它。

use std::path::PathBuf;

use crate::cli::{Home, Input, Out};

/// 在 `home` 的家目录下放一个假的 bash，问它 `BASH_VERSINFO` 时答 `answer`；交回它的路径。
fn fake_bash(home: &Home, answer: &str) -> PathBuf {
    let dir = home.home.join("旧的 bash 🐚");
    std::fs::create_dir_all(&dir).expect("建得了目录");
    let bash = dir.join("bash");
    std::fs::write(&bash, format!("#!/bin/sh\necho '{answer}'\n")).expect("写得进");
    let mut permissions = std::fs::metadata(&bash).expect("在").permissions();
    std::os::unix::fs::PermissionsExt::set_mode(&mut permissions, 0o755);
    std::fs::set_permissions(&bash, permissions).expect("改得了权限");
    bash
}

fn install(home: &Home, bash: &PathBuf, lang: &str) -> Out {
    let mut command = home.command(&["shellhook", "install", "--shell", "bash"]);
    command.env("SHELL", bash).env("LANG", lang);
    crate::cli::run(&mut command, Input::Null)
}

#[test]
fn installing_into_a_too_old_bash_refuses_and_says_why() {
    let home = Home::new(None);
    // 人原来的 `.bashrc`：中文、表情结尾，没有换行。拒装以后一个字节都不变。
    let bashrc = home.home.join(".bashrc");
    let original = "alias 看看='ls -la' # 原来的一行 🐚";
    std::fs::write(&bashrc, original).expect("写得进");
    let bash = fake_bash(&home, "3 2 57");

    let out = install(&home, &bash, "zh_CN.UTF-8");
    assert_eq!(out.code, Some(1), "{out:?}");
    assert!(
        out.stderr
            .contains("这个版本的 bash（3.2.57）用不了 shell 集成，要 4.4 以上"),
        "{out:?}"
    );
    assert!(!out.stdout.contains("已安装"), "{out:?}");
    assert_eq!(
        std::fs::read_to_string(&bashrc).expect("在"),
        original,
        "拒装时不动 .bashrc"
    );

    // 英文同一句（`doctor` 的那一句）。
    let out = install(&home, &bash, "C.UTF-8");
    assert_eq!(out.code, Some(1), "{out:?}");
    assert!(
        out.stderr.contains(
            "This version of bash (3.2.57) cannot use shell integration; it requires 4.4 or later"
        ),
        "{out:?}"
    );
    assert_eq!(std::fs::read_to_string(&bashrc).expect("在"), original);

    // 没有 `.bashrc` 的也不建。
    let home = Home::new(None);
    let bash = fake_bash(&home, "4 3 30");
    let out = install(&home, &bash, "zh_CN.UTF-8");
    assert_eq!(out.code, Some(1), "{out:?}");
    assert!(
        out.stderr
            .contains("这个版本的 bash（4.3.30）用不了 shell 集成，要 4.4 以上"),
        "{out:?}"
    );
    assert!(!home.home.join(".bashrc").exists(), "拒装时不建 .bashrc");
}

#[test]
fn installing_into_a_new_enough_bash_still_works() {
    // 4.4 正好够：照常装。
    let home = Home::new(None);
    let bash = fake_bash(&home, "4 4 0");
    let out = install(&home, &bash, "zh_CN.UTF-8");
    assert_eq!(out.code, Some(0), "{out:?}");
    // 命令行自己印的那一句照旧写绝对路径（同旧版）。
    let full = home.home.join(".bashrc").display().to_string();
    assert!(
        out.stdout.contains(&format!("shell 集成已安装到 {full}，")),
        "{out:?}"
    );
    let written = std::fs::read_to_string(home.home.join(".bashrc")).expect("写了");
    assert!(
        written.contains("# >>> litemiyu shellhook >>>"),
        "{written}"
    );
    // 装 zsh 不问 bash 的版本。
    let bash = fake_bash(&home, "3 2 57");
    let mut command = home.command(&["shellhook", "install", "--shell", "zsh"]);
    command.env("SHELL", &bash);
    let out = crate::cli::run(&mut command, Input::Null);
    assert_eq!(out.code, Some(0), "{out:?}");
}

/// `shellhook doctor` 遇到太旧的 bash（2026-11-30 帮手一百零五续）：只说版本太旧，不再先劝人运行 `shellhook install`。
#[test]
fn doctor_with_a_too_old_bash_only_says_it_is_too_old() {
    let runtime = super::stay::Runtime::new("old-doctor");
    let home = Home::new(None);
    let bash = fake_bash(&home, "3 2 57");
    for (lang, old, install, missing) in [
        (
            "zh_CN.UTF-8",
            "这个版本的 bash（3.2.57）用不了 shell 集成，要 4.4 以上",
            "shellhook install",
            "没有安装 shell 集成",
        ),
        (
            "C.UTF-8",
            "This version of bash (3.2.57) cannot use shell integration; it requires 4.4 or later",
            "shellhook install",
            "is not installed in bash",
        ),
    ] {
        let mut command = home.command(&["shellhook", "doctor", "--shell", "bash"]);
        command
            .env("SHELL", &bash)
            .env("LANG", lang)
            .env("XDG_RUNTIME_DIR", &runtime.0);
        let out = crate::cli::run(&mut command, Input::Null);
        assert_eq!(out.code, Some(1), "{out:?}");
        assert!(out.stderr.contains(old), "{out:?}");
        assert!(!out.stderr.contains(install), "不再劝人去装：{out:?}");
        assert!(!out.stderr.contains(missing), "{out:?}");
    }
    // 够新的 bash、没装：照旧劝人去装。
    let bash = fake_bash(&home, "5 2 37");
    let mut command = home.command(&["shellhook", "doctor", "--shell", "bash"]);
    command
        .env("SHELL", &bash)
        .env("XDG_RUNTIME_DIR", &runtime.0);
    let out = crate::cli::run(&mut command, Input::Null);
    assert!(
        out.stderr
            .contains("litemiyu shellhook install --shell bash"),
        "{out:?}"
    );
    assert!(!out.stderr.contains("4.4 以上"), "{out:?}");
}
