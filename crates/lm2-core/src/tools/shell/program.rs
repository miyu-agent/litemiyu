//! 用哪个 shell、怎么起（帮手四十五照旧程序 `lm-engine/src/basesystem/shell/program.rs` 搬）：bash，先找 `PATH` 里的，再看
//! `/bin/bash`；都找不到的（BSD 默认不装 bash、嵌入式设备上只有 busybox 的 `sh`）退回 POSIX 的 `sh`（`PATH` 里的，再是
//! `/bin/sh`），报错里跟着写 `sh`。工具说明不写是哪一种（CT-7c，`prompt.rs` 的 `tools`）。起来以后头一次用时找一次，之后不变。
//!
//! 不读用户的启动文件：bash 带 `--noprofile --norc` 起，`sh -c` 本来就不读（`ENV` 只给交互的读）。命令不写进命令行：放在环境变量
//! [`COMMAND`] 里，`-c` 后面是一句固定的 [`RUN`]（命令行里有命令原文时，命令里的 `pkill -f <词>` 会连自己所在的 shell 一起杀掉）。
//! 模型调的 `shell`（前台、后台）、人用 `!` 打的命令都照它起；shell 集成里的也是同一套。

use std::ffi::OsStr;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::OnceLock;

/// 这台机器上用的 shell：程序在哪、是不是 bash。
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Program {
    path: PathBuf,
    bash: bool,
}

/// 放命令原文的环境变量。
pub(super) const COMMAND: &str = "LITEMIYU_COMMAND";

/// `-c` 后面那一句：先展开出命令原文，再去掉 [`COMMAND`]，命令和它起的子进程都看不到这个变量；`eval` 的退出码就是命令的。
pub(super) const RUN: &str = r#"eval "unset LITEMIYU_COMMAND; $LITEMIYU_COMMAND""#;

/// 系统的 POSIX `sh` 在哪：Android 上是 `/system/bin/sh`（根目录下的 `/bin` 是 Android 10 起才有的、指向 `/system/bin` 的
/// 链接，7～9 上没有），别的系统 `/bin/sh`。`PATH` 里找不到 `sh` 时用它，看门的（`jobs/sink.rs` 的 `watcher`）也用它。
pub(crate) const SYSTEM_SH: &str = if cfg!(target_os = "android") {
    "/system/bin/sh"
} else {
    "/bin/sh"
};

/// 这个进程用的 shell（头一次调时照 `PATH` 找）。
pub(crate) fn this() -> &'static Program {
    static FOUND: OnceLock<Program> = OnceLock::new();
    FOUND.get_or_init(|| {
        Program::find_at(
            std::env::var_os("PATH").as_deref(),
            Path::new("/bin/bash"),
            Path::new(SYSTEM_SH),
        )
    })
}

impl Program {
    /// bash 在 `PATH` 里、在 `bash` 那一处的用 bash；都没有的用 sh，`PATH` 里没有的照 `sh` 那一处（不在也照它，起的时候报起不来）。
    pub(crate) fn find_at(path: Option<&OsStr>, bash: &Path, sh: &Path) -> Program {
        if let Some(found) =
            which(path, "bash").or_else(|| bash.is_file().then(|| bash.to_path_buf()))
        {
            return Program {
                path: found,
                bash: true,
            };
        }
        Program {
            path: which(path, "sh").unwrap_or_else(|| sh.to_path_buf()),
            bash: false,
        }
    }

    /// 写进报错里的名字。
    pub(crate) fn name(&self) -> &'static str {
        match self.bash {
            true => "bash",
            false => "sh",
        }
    }

    /// 执行 `script` 的命令（环境、工作目录由调的一方另设）。
    pub(crate) fn command(&self, script: &str) -> Command {
        let mut command = Command::new(&self.path);
        if self.bash {
            command.args(["--noprofile", "--norc"]);
        }
        command.args(["-c", RUN]).env(COMMAND, script);
        command
    }
}

/// 在 `path` 列的目录里找叫 `name` 的程序。相对路径的那几项不看：照它找到的跟着进程的工作目录变。
fn which(path: Option<&OsStr>, name: &str) -> Option<PathBuf> {
    std::env::split_paths(path?)
        .filter(|dir| dir.is_absolute())
        .map(|dir| dir.join(name))
        .find(|candidate| candidate.is_file())
}

#[cfg(test)]
mod tests {
    use super::{Program, RUN};
    use std::path::{Path, PathBuf};

    /// 测试用的目录（这个 crate 的规矩：放在 `target/lm2-test/` 下），里面放几个假的程序。
    fn bin(name: &str, programs: &[&str]) -> PathBuf {
        let dir = PathBuf::from(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../target/lm2-test/shell-bin"
        ))
        .join(name);
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).expect("建得了目录");
        for p in programs {
            std::fs::write(dir.join(p), b"").expect("写得进");
        }
        dir
    }

    fn path_of(dir: &Path) -> std::ffi::OsString {
        std::env::join_paths([Path::new("/nowhere"), dir]).expect("拼得起来")
    }

    fn args(c: &std::process::Command) -> Vec<String> {
        c.get_args()
            .map(|a| a.to_string_lossy().into_owned())
            .collect()
    }

    #[test]
    fn bash_is_found_in_path_or_at_its_usual_place() {
        let dir = bin("bash-in-path", &["bash"]);
        let found = Program::find_at(
            Some(&path_of(&dir)),
            Path::new("/nowhere/bash"),
            Path::new("/bin/sh"),
        );
        assert_eq!(
            found,
            Program {
                path: dir.join("bash"),
                bash: true
            },
            "照 PATH 找到的"
        );
        let usual = bin("bash-usual", &["bash", "sh"]);
        let found = Program::find_at(None, &usual.join("bash"), &usual.join("sh"));
        assert_eq!(found.path, usual.join("bash"), "PATH 里没有的看那一处");
        assert_eq!(found.name(), "bash");
        assert_eq!(
            args(&found.command("echo hi")),
            ["--noprofile", "--norc", "-c", RUN]
        );
    }

    /// BSD、busybox 的系统没有 bash：都找不到的用 sh，先 `PATH` 里的，再是 `/bin/sh` 那一处；说明里写 `sh`，不带 bash 的选项。
    #[test]
    fn without_bash_it_falls_back_to_sh() {
        let only_sh = bin("only-sh", &["sh"]);
        let nowhere = only_sh.join("no-such-bash");
        let found = Program::find_at(Some(&path_of(&only_sh)), &nowhere, Path::new("/bin/sh"));
        assert_eq!(
            found,
            Program {
                path: only_sh.join("sh"),
                bash: false
            },
            "PATH 里的 sh"
        );
        assert_eq!(found.name(), "sh");
        let empty = bin("empty", &[]);
        let found = Program::find_at(Some(&path_of(&empty)), &nowhere, Path::new("/bin/sh"));
        assert_eq!(
            found.path,
            PathBuf::from("/bin/sh"),
            "PATH 里也没有的照 /bin/sh"
        );
        assert_eq!(
            args(&found.command("echo hi")),
            ["-c", RUN],
            "POSIX 的 sh 不认 bash 的选项"
        );
    }

    /// `PATH` 里的相对路径不算：照它找到的程序跟着进程的工作目录变，不该从那里找 shell。
    #[test]
    fn relative_entries_in_path_are_skipped() {
        let found = Program::find_at(
            Some(std::ffi::OsStr::new(".:bin")),
            Path::new("/nowhere/bash"),
            Path::new("/bin/sh"),
        );
        assert_eq!(found.path, PathBuf::from("/bin/sh"));
    }

    /// 工具说明不写是哪一种 shell（CT-7c）：哪台机器上都是同一份。
    #[test]
    fn the_tool_description_names_no_shell() {
        for name in ["bash", "with sh", "mksh", "zsh"] {
            assert!(!crate::prompt::TOOLS.contains(name), "{name}");
        }
        assert_eq!(crate::prompt::tools(), crate::prompt::TOOLS.trim_end());
    }

    /// 命令原文不在命令行上、命令里看不到放它的那个变量；退出码照命令的。
    #[test]
    fn the_command_runs_through_the_variable_and_cannot_see_it() {
        for program in [
            Program::find_at(None, Path::new("/bin/bash"), Path::new("/bin/sh")),
            Program::find_at(None, Path::new("/nowhere/bash"), Path::new("/bin/sh")),
        ] {
            let out = program
                .command("echo \"[${LITEMIYU_COMMAND:-unset}]\"; exit 7")
                .output()
                .expect("起得来");
            assert_eq!(
                String::from_utf8_lossy(&out.stdout),
                "[unset]\n",
                "{program:?}"
            );
            assert_eq!(out.status.code(), Some(7), "{program:?}");
        }
    }
}
