//! 装 shell 集成时碰到 Miyu 的集成（2026-12-01 帮手一百二十九）：在伪终端里运行 `litemiyu shellhook install --shell zsh`，
//! 先说清在哪个文件的第几行、两份同时装着会怎么样，再问 `[y/N]`；答 `y` 的停用 Miyu 那一段再装，说动了哪个文件；答 `n`、
//! 直接回车、`Ctrl+D` 的什么都不改，给出以后要换时运行的命令（一条一行）。不是终端（管道）的不问，照原来的不装。
//!
//! 家目录、`ZDOTDIR` 都在这一次的临时目录里；`PATH` 最前面放一个假的 `miyu`（空文件，不会被调用）：不碰真的 `~/.zshrc`，不调
//! 真的 `miyu`。

use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use portable_pty::{CommandBuilder, PtySize, native_pty_system};

use crate::cli::{Home, Input, until, wait_child_in_pty};

/// Miyu 那一段（`miyu shellhook install` 写的样子）。
const MIYU: &str = "# >>> miyu shellhook >>>\neval \"$(miyu shellhook script --shell zsh)\"\n# <<< miyu shellhook <<<\n";

/// 人原来的 `.zshrc`：Miyu 那一段前后有中文注释和表情，最后一行没有换行。
fn original() -> String {
    format!("# 我的配置 🐚\nalias 看看='ls -la'\n{MIYU}# 后面还有一行 😀\nexport 路径=1")
}

/// 这一次的一套：家目录下 `配置 🐚/` 是 `ZDOTDIR`，放好 [`original`]；`假的程序/` 里一个空的 `miyu`。
struct Setup {
    home: Home,
    zdot: PathBuf,
    bin: PathBuf,
}

impl Setup {
    fn new() -> Setup {
        let home = Home::new(None);
        let zdot = home.home.join("配置 🐚");
        std::fs::create_dir_all(&zdot).expect("建得了目录");
        std::fs::write(zdot.join(".zshrc"), original()).expect("写得进");
        let bin = home.home.join("假的程序");
        std::fs::create_dir_all(&bin).expect("建得了目录");
        let miyu = bin.join("miyu");
        std::fs::write(&miyu, "").expect("写得进");
        let mut permissions = std::fs::metadata(&miyu).expect("在").permissions();
        std::os::unix::fs::PermissionsExt::set_mode(&mut permissions, 0o755);
        std::fs::set_permissions(&miyu, permissions).expect("改得了权限");
        Setup { home, zdot, bin }
    }

    fn zshrc(&self) -> PathBuf {
        self.zdot.join(".zshrc")
    }

    fn path(&self) -> String {
        format!("{}:/usr/bin:/bin", self.bin.display())
    }
}

/// 在伪终端里运行 `litemiyu shellhook install --shell zsh`，等问句出现以后敲 `keys`；交回退出码和终端上印出来的。
fn install_in_terminal(setup: &Setup, lang: &str, keys: &[u8]) -> (Option<i32>, String) {
    let pty = native_pty_system()
        .openpty(PtySize {
            rows: 40,
            cols: 200,
            pixel_width: 0,
            pixel_height: 0,
        })
        .expect("开得了伪终端");
    let mut command = CommandBuilder::new(env!("CARGO_BIN_EXE_litemiyu"));
    command.args(["shellhook", "install", "--shell", "zsh"]);
    command.env_clear();
    command.cwd(&setup.home.work);
    for (key, value) in [
        // `SHELL`、`HOME` 钉住：不给的话 portable-pty 调 `getpwuid` 去查（见 `support.rs`）。
        ("SHELL", "/bin/sh"),
        ("LANG", lang),
        ("TERM", "xterm-256color"),
        ("LITEMIYU_CATALOG_UPDATE", "false"),
    ] {
        command.env(key, value);
    }
    command.env("PATH", setup.path());
    command.env("LITEMIYU_HOME", &setup.home.data);
    command.env("HOME", &setup.home.home);
    command.env("ZDOTDIR", &setup.zdot);
    let mut writer = pty.master.take_writer().expect("写得了");
    let child = pty.slave.spawn_command(command).expect("起得来");
    drop(pty.slave);
    let mut reader = pty.master.try_clone_reader().expect("读得了");
    let seen = Arc::new(Mutex::new(Vec::new()));
    let into = Arc::clone(&seen);
    let screen = std::thread::spawn(move || {
        let mut buffer = [0u8; 4096];
        while let Ok(count) = reader.read(&mut buffer) {
            if count == 0 {
                break;
            }
            into.lock()
                .expect("锁得上")
                .extend_from_slice(&buffer[..count]);
        }
    });
    let shown = || String::from_utf8_lossy(&seen.lock().expect("锁得上")).into_owned();
    until("问句出现", || shown().contains("[y/N]"));
    writer.write_all(keys).expect("敲得进");
    writer.flush().expect("敲得进");
    let code = wait_child_in_pty(child);
    drop(writer);
    drop(pty.master);
    screen.join().expect("读完了");
    (code, shown().replace("\r\n", "\n"))
}

/// 问之前那三行（中文）。
fn question(zshrc: &Path) -> String {
    format!(
        "Miyu 的 shell 集成已经装在 {} 第 3 行。\n两份集成同时装着时都会接管回车，一句话会被发送两遍。\n要停用 Miyu 的 shell 集成、改用 LiteMiyu 的吗？[y/N] ",
        zshrc.display()
    )
}

#[test]
fn answering_yes_in_a_terminal_replaces_miyus_integration() {
    let setup = Setup::new();
    let zshrc = setup.zshrc();
    let (code, shown) = install_in_terminal(&setup, "zh_CN.UTF-8", b"y\r");
    assert_eq!(code, Some(0), "{shown}");
    assert!(shown.contains(&question(&zshrc)), "先说清情况再问：{shown}");
    let file = zshrc.display().to_string();
    assert!(
        shown.contains(&format!("已从 {file} 移除 Miyu 的终端集成")),
        "说了动了哪个文件：{shown}"
    );
    assert!(
        shown.contains(&format!("shell 集成已安装到 {file}，在新打开的 zsh 中生效")),
        "{shown}"
    );
    let text = std::fs::read_to_string(&zshrc).expect("在");
    assert!(
        !text.contains("# >>> miyu shellhook >>>"),
        "Miyu 那一段没了：{text}"
    );
    assert!(!text.contains("miyu shellhook script"), "{text}");
    assert!(text.contains("# >>> litemiyu shellhook >>>"), "{text}");
    assert!(
        text.starts_with("# 我的配置 🐚\nalias 看看='ls -la'\n# 后面还有一行 😀\nexport 路径=1\n# >>> litemiyu shellhook >>>"),
        "前后的中文注释原样留着：{text}"
    );
}

#[test]
fn answering_no_enter_or_ctrl_d_in_a_terminal_changes_nothing() {
    for (keys, what) in [
        (&b"n\r"[..], "答 n"),
        (b"\r", "直接回车"),
        (b"\x04", "Ctrl+D"),
    ] {
        let setup = Setup::new();
        let zshrc = setup.zshrc();
        let before = std::fs::read(&zshrc).expect("在");
        let (code, shown) = install_in_terminal(&setup, "zh_CN.UTF-8", keys);
        assert_eq!(code, Some(1), "{what}：{shown}");
        assert_eq!(
            std::fs::read(&zshrc).expect("在"),
            before,
            "{what}：一个字节都不变"
        );
        assert!(shown.contains(&question(&zshrc)), "{what}：{shown}");
        let lines: Vec<&str> = shown.lines().collect();
        for want in [
            "litemiyu: 没有安装，Miyu 的 shell 集成保持原样",
            "  litemiyu shellhook install --shell zsh --replace",
            "  miyu shellhook uninstall --shell zsh",
            "  litemiyu shellhook install --shell zsh",
        ] {
            assert!(lines.contains(&want), "{what}：单独一行「{want}」：{shown}");
        }
        assert!(
            shown
                .contains("提示：两份集成不能同时装着，因为它们都会接管回车，一句话会被发送两遍。"),
            "{what}：说明为什么不能两边都留着：{shown}"
        );
        assert!(!shown.contains("已安装"), "{what}：{shown}");
    }
}

#[test]
fn the_question_is_in_english_too() {
    let setup = Setup::new();
    let zshrc = setup.zshrc();
    let (code, shown) = install_in_terminal(&setup, "C.UTF-8", b"\r");
    assert_eq!(code, Some(1), "{shown}");
    assert!(
        shown.contains(&format!(
            "Miyu's shell integration is already installed at {} line 3.\n",
            zshrc.display()
        )),
        "{shown}"
    );
    assert!(
        shown.contains("Disable Miyu's shell integration and use LiteMiyu's instead? [y/N] "),
        "{shown}"
    );
    assert!(
        shown
            .lines()
            .any(|line| line == "  litemiyu shellhook install --shell zsh --replace"),
        "{shown}"
    );
    assert_eq!(std::fs::read_to_string(&zshrc).expect("在"), original());
}

#[test]
fn not_in_a_terminal_it_does_not_ask_and_refuses_as_before() {
    let setup = Setup::new();
    let zshrc = setup.zshrc();
    let mut command = setup
        .home
        .command(&["shellhook", "install", "--shell", "zsh"]);
    command
        .env("PATH", setup.path())
        .env("ZDOTDIR", &setup.zdot);
    // 标准输入是管道、里面有一个 `y`：不读它。
    let out = crate::cli::run(&mut command, Input::Bytes(b"y\n".to_vec()));
    assert_eq!(out.code, Some(1), "{out:?}");
    assert!(!out.stderr.contains("[y/N]"), "不问：{out:?}");
    assert_eq!(
        std::fs::read_to_string(&zshrc).expect("在"),
        original(),
        "一个字节都不变"
    );
    let file = zshrc.display().to_string();
    let lines: Vec<&str> = out.stderr.lines().collect();
    assert_eq!(
        lines,
        [
            format!("litemiyu: Miyu 的 shell 集成也装在 {file} 第 3 行").as_str(),
            "提示：两份集成会同时接管回车，一句话会被发送两遍，所以没有安装。要改用 LiteMiyu 的，运行下面这条命令，它会先停用 Miyu 的集成再安装：",
            "  litemiyu shellhook install --shell zsh --replace",
            "也可以先用 Miyu 自己的命令移除它的集成，再安装 LiteMiyu 的：",
            "  miyu shellhook uninstall --shell zsh",
            "  litemiyu shellhook install --shell zsh",
        ],
        "命令各占一行：{out:?}"
    );
    // `--replace`：照旧不问就停用再装。
    let mut command = setup
        .home
        .command(&["shellhook", "install", "--shell", "zsh", "--replace"]);
    command
        .env("PATH", setup.path())
        .env("ZDOTDIR", &setup.zdot);
    let out = crate::cli::run(&mut command, Input::Null);
    assert_eq!(out.code, Some(0), "{out:?}");
    assert!(
        out.stdout
            .contains(&format!("已从 {file} 移除 Miyu 的终端集成")),
        "{out:?}"
    );
    let text = std::fs::read_to_string(&zshrc).expect("在");
    assert!(!text.contains("# >>> miyu shellhook >>>"), "{text}");
    assert!(text.contains("# >>> litemiyu shellhook >>>"), "{text}");
}
