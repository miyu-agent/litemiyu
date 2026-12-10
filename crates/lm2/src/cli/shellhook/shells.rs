//! 认得的 shell：叫什么、装在哪、调程序的那一行怎么加引号。帮助、报错、文档里写的三种 shell 都照 [`ALL`] 这一张表
//! （施工线 shellhook 的坑 A8）。

use std::path::{Path, PathBuf};

/// 认得的 shell。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Shell {
    Fish,
    Bash,
    Zsh,
}

/// 都在这：`status` 照这个顺序一行一种。
pub const ALL: [Shell; 3] = [Shell::Fish, Shell::Bash, Shell::Zsh];

/// [`ALL`] 的名字，照同样的先后（报错里列能写哪几种：参数解析要一张写死的表，`tests.rs` 核对它和 [`ALL`] 一致）。
pub const NAMES: [&str; 3] = ["fish", "bash", "zsh"];

impl Shell {
    /// 照名字认：`fish`、`bash`、`zsh`，也认带路径的（`/usr/bin/fish`）和登录 shell 的 `-fish`。
    pub fn named(name: &str) -> Option<Shell> {
        let base = Path::new(name).file_name()?.to_str()?;
        ALL.into_iter()
            .find(|shell| shell.name() == base.trim_start_matches('-'))
    }

    /// 名字。
    pub fn name(self) -> &'static str {
        match self {
            Shell::Fish => "fish",
            Shell::Bash => "bash",
            Shell::Zsh => "zsh",
        }
    }

    /// 配置目录（`XDG_CONFIG_HOME`，没设的是 `~/.config`）下 fish 的 `conf.d`。
    fn fish_conf(env: &impl Fn(&str) -> Option<String>) -> Option<PathBuf> {
        let config = env("XDG_CONFIG_HOME")
            .filter(|dir| !dir.is_empty())
            .map(PathBuf::from)
            .or_else(|| home(env).map(|home| home.join(".config")))?;
        Some(config.join("fish/conf.d"))
    }

    /// 装在哪：fish 是 `conf.d` 下自己的一个文件；bash、zsh 是启动文件里的一段。`env` 读环境变量（测试里换掉）。
    pub fn target(self, env: &impl Fn(&str) -> Option<String>) -> Option<PathBuf> {
        match self {
            Shell::Fish => Some(Shell::fish_conf(env)?.join("litemiyu-shellhook.fish")),
            Shell::Bash => Some(home(env)?.join(".bashrc")),
            Shell::Zsh => {
                let dir = env("ZDOTDIR")
                    .filter(|dir| !dir.is_empty())
                    .map(PathBuf::from)
                    .or_else(|| home(env))?;
                Some(dir.join(".zshrc"))
            }
        }
    }

    /// 别家的集成整个文件是它自己的那几份（只有 fish 有）：Miyu 的、旧版 Miyu 0.7.x 的。
    pub fn other_files(self, env: &impl Fn(&str) -> Option<String>) -> Vec<(PathBuf, Other)> {
        match (self, Shell::fish_conf(env)) {
            (Shell::Fish, Some(dir)) => vec![
                (dir.join("miyu-shellhook.fish"), Other::Miyu),
                (dir.join("miyu.fish"), Other::OldMiyu),
            ],
            _ => Vec::new(),
        }
    }

    /// 把一个路径写成这种 shell 里的一个词：单引号包起来。
    pub fn quote(self, path: &Path) -> String {
        let text = path.to_string_lossy();
        match self {
            // fish 的单引号里只有 \' 和 \\ 是转义。
            Shell::Fish => format!("'{}'", text.replace('\\', "\\\\").replace('\'', "\\'")),
            // POSIX 的单引号里什么都不转义：引号先关上，转义的引号，再打开。
            Shell::Bash | Shell::Zsh => format!("'{}'", text.replace('\'', "'\\''")),
        }
    }
}

/// 别家的集成（都接管回车：两份都在，一句话会被发送两遍，坑 A7）。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Other {
    /// Miyu 的 shell 集成（`miyu shellhook install` 写的）。
    Miyu,
    /// 旧版 Miyu 0.7.x 的终端集成。
    OldMiyu,
    /// 启动文件里看起来像 Miyu 集成的一行：认不准，只提醒。
    Maybe,
}

fn home(env: &impl Fn(&str) -> Option<String>) -> Option<PathBuf> {
    env("HOME")
        .filter(|home| !home.is_empty())
        .map(PathBuf::from)
}

/// 照上一层进程认是哪种 shell（`litemiyu shellhook install` 是在 shell 里敲的），认不出的照 `SHELL`。
pub fn detect() -> Option<Shell> {
    parent_name().as_deref().and_then(Shell::named).or_else(|| {
        std::env::var("SHELL")
            .ok()
            .as_deref()
            .and_then(Shell::named)
    })
}

/// 上一层进程叫什么：Linux、Android 上读 `/proc`，别的系统不认（照 `SHELL`）。
fn parent_name() -> Option<String> {
    #[cfg(any(target_os = "linux", target_os = "android"))]
    {
        let parent = std::os::unix::process::parent_id();
        let name = std::fs::read_to_string(format!("/proc/{parent}/comm")).ok()?;
        Some(name.trim().to_string())
    }
    #[cfg(not(any(target_os = "linux", target_os = "android")))]
    {
        None
    }
}

/// 钩子要的 bash 最低版本：`bind -x` 里的 `READLINE_LINE`（4.0 起）、`${PS1@P}`（4.4 起）。
pub const BASH_AT_LEAST: (u32, u32) = (4, 4);

/// 当前用的 bash 太旧、用不了钩子的，交回它的版本（`3.2.57` 这样）。照 `SHELL` 指的那个（它是 bash 的话），不是的照 `PATH`
/// 里的 `bash`；问不出版本的、够新的是 `None`。macOS 自带的 `/bin/bash` 是 3.2。
pub fn old_bash(env: &impl Fn(&str) -> Option<String>) -> Option<String> {
    let bash = env("SHELL")
        .filter(|path| {
            Path::new(path)
                .file_name()
                .is_some_and(|name| name == "bash")
        })
        .unwrap_or_else(|| "bash".to_string());
    let out = std::process::Command::new(bash)
        .args([
            "-c",
            "echo \"${BASH_VERSINFO[0]} ${BASH_VERSINFO[1]} ${BASH_VERSINFO[2]}\"",
        ])
        .stdin(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .output()
        .ok()?;
    let text = String::from_utf8_lossy(&out.stdout);
    let parts: Vec<u32> = text
        .split_whitespace()
        .filter_map(|part| part.parse().ok())
        .collect();
    let (&major, &minor) = (parts.first()?, parts.get(1)?);
    ((major, minor) < BASH_AT_LEAST).then(|| {
        parts
            .iter()
            .map(u32::to_string)
            .collect::<Vec<_>>()
            .join(".")
    })
}
