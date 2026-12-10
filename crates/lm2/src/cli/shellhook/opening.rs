//! 首次引导里「shell 集成」那一步要的两件（2026-11-30 帮手一百零五，项目主人定：最后一步，选择预设后面、完成前面）：现在用的
//! shell 能不能装、装到哪个文件；装。全屏界面（`lm2-ui` 的 `settings/opening/shell.rs`）不认得命令行这一边，起全屏时把这两个
//! 函数交过去（[`STEP`]）。装走 `shellhook install` 同一条路（`manage.rs` 的 `install_said`），说的话也是那几句。
//!
//! 这一步不出现的：认不出用的是哪种 shell 的、启动文件读不了的、已经装过的（重走引导不会重复装）、别人的 fish 文件占着那个名字的、
//! bash 低于 4.4 的。shell 集成请来的配置引导不交这两个函数（`main.rs`），这一步也不出现。

use std::path::Path;

use super::ask::How;
use super::env;
use super::install::{self, Found};
use super::manage::{Said, install_said};
use super::shells::{self, Other, Shell};
use crate::cli::words::Words;

/// 交给全屏界面的那一份。
pub const STEP: lm2_ui::ShellStep = lm2_ui::ShellStep { offer, install };

/// 现在用的 shell（同 `shellhook install` 的认法：上一层进程，认不出的照 `SHELL`）能装、还没装的：它的名字和要改的文件。
fn offer() -> Option<lm2_ui::ShellOffer> {
    let shell = shells::detect()?;
    let path = shell.target(&env)?;
    if !matches!(install::found(shell, &path), Ok(Found::Missing)) {
        return None;
    }
    if shell == Shell::Bash && shells::old_bash(&env).is_some() {
        return None;
    }
    let home = env("HOME");
    // 认得准的别家集成在、`miyu` 又还在（2026-12-01 帮手一百二十九）：那一项改成「停用 Miyu 的集成，安装到 …」，下面说为什么。
    // `miyu` 不在的照旧：装的时候自己停用它（同 `shellhook install`）。认不准的不算。
    let miyu = install::has_program("miyu", std::env::var_os("PATH").as_deref());
    let other = install::elsewhere(shell, &path, &env)
        .unwrap_or_default()
        .into_iter()
        .find(|other| miyu && other.kind != Other::Maybe)
        .map(|other| tilde(&other.path, home.as_deref()));
    Some(lm2_ui::ShellOffer {
        shell: shell.name().to_string(),
        file: tilde(&path, home.as_deref()),
        other,
    })
}

/// 装进 `name` 那一种 shell，调这个程序自己（同 `shellhook install` 不写 `--program`；`replace` 是选了「停用 Miyu 的集成，
/// 安装到 …」那一项，同 `--replace`）。成了交回说的话，没成交回原因；一句一行，建议接在那一句下面。
fn install(name: &str, replace: bool) -> Result<String, String> {
    let words = Words::current();
    let Some(shell) = Shell::named(name) else {
        return Err(words.get("shellhook.unknown_shell").to_string());
    };
    let Some(path) = shell.target(&env) else {
        return Err(words.get("shellhook.no_home").to_string());
    };
    let program = match install::default_program() {
        Ok(program) => program,
        Err(error) => {
            let reason = super::why(&words, &error.to_string());
            let fields = [("file", "litemiyu"), ("reason", reason.as_str())];
            return Err(words.say("shellhook.unreadable", &fields));
        }
    };
    let how = match replace {
        true => How::Replace,
        false => How::Keep,
    };
    let (done, said) = install_said(shell, &path, &program, how, &words);
    let lines: Vec<String> = said
        .into_iter()
        .map(|one| match one {
            Said::Line(text) | Said::Error(text, None) => text,
            Said::Warn(text, hint) => {
                let warned = format!("{}{text}", words.get("warning"));
                hint.map_or_else(|| warned.clone(), |hint| format!("{warned}\n{hint}"))
            }
            Said::Error(text, Some(hint)) => format!("{text}\n{hint}"),
        })
        .collect();
    // 说的话里的启动文件照这一步的说明写，家目录写成 `~`（2026-11-30 帮手一百零五再续：原来是绝对路径，长了在中间断行）。
    // 命令行 `shellhook install` 自己印的照旧写绝对路径（同旧版）。
    let full = path.display().to_string();
    let short = tilde(&path, env("HOME").as_deref());
    let text = lines.join("\n").replace(&full, &short);
    match done {
        true => Ok(text),
        false => Err(text),
    }
}

/// 家目录（`home`）下面的路径写成 `~/…`；不在家目录下的照原样。
fn tilde(path: &Path, home: Option<&str>) -> String {
    let shown = path.display().to_string();
    match home.filter(|home| !home.is_empty()).map(Path::new) {
        Some(home) => match path.strip_prefix(home) {
            Ok(rest) => format!("~/{}", rest.display()),
            Err(_) => shown,
        },
        None => shown,
    }
}

#[cfg(test)]
mod tests {
    use super::tilde;
    use std::path::Path;

    #[test]
    fn paths_under_home_are_written_with_a_tilde() {
        assert_eq!(
            tilde(Path::new("/home/用户🐚/.zshrc"), Some("/home/用户🐚")),
            "~/.zshrc"
        );
        assert_eq!(
            tilde(Path::new("/elsewhere/.zshrc"), Some("/home/a")),
            "/elsewhere/.zshrc"
        );
        assert_eq!(tilde(Path::new("/home/a/.bashrc"), None), "/home/a/.bashrc");
    }
}
