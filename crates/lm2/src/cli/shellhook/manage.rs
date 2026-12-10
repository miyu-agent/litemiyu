//! `shellhook install`、`uninstall`、`status`、`doctor`：给人用的那四条（旧程序 `cli/shellhook/mod.rs` 的后一半，搬的时候拆出来，
//! 每份不超过 500 行）。

use std::path::Path;
use std::process::ExitCode;

use super::ask::{self, How};
use super::install::{self, Done, Found, Retired};
use super::shells::{self, ALL, Other};
use super::{chosen, env, failed, other_line, target, written};
use crate::cli::parse::Parsed;
use crate::cli::words::Words;

/// 装的时候说的话，照先后（2026-11-30 帮手一百零五）：命令行照它印，首次引导的「shell 集成」那一步收起来画在那一步里，
/// 两边走同一条路（[`install_said`]）。
pub(super) enum Said {
    /// 标准输出上的一行。
    Line(String),
    /// 一句错，有建议的带着建议。
    Error(String, Option<String>),
    /// 一句警告，同上。
    Warn(String, Option<String>),
}

/// `shellhook install`。
pub(super) fn install(parsed: &Parsed, words: &Words) -> ExitCode {
    let (shell, path) =
        match chosen(parsed, words).and_then(|shell| Ok((shell, target(shell, words)?))) {
            Ok(found) => found,
            Err(code) => return code,
        };
    let program = match parsed.value("program") {
        Some(program) => std::path::absolute(program),
        None => install::default_program(),
    };
    let program = match program {
        Ok(program) if program.is_file() => program,
        Ok(program) => {
            let program = program.display().to_string();
            words.error(
                &words.say("shellhook.no_program", &[("program", &program)]),
                None,
            );
            return ExitCode::FAILURE;
        }
        Err(error) => return failed(words, "shellhook.unreadable", Path::new("litemiyu"), &error),
    };
    // 碰到 Miyu 的集成、又没写 `--replace` 的：在终端里直接问（`ask.rs`），不是终端的照原来的不装、说怎么办。
    let mut asking = ask::on_terminal;
    let how = match (parsed.has("replace"), ask::terminal()) {
        (true, _) => How::Replace,
        (false, true) => How::Ask(&mut asking),
        (false, false) => How::Keep,
    };
    let (done, said) = install_said(shell, &path, &program, how, words);
    for one in said {
        match one {
            Said::Line(text) => line(&text),
            Said::Error(text, hint) => ask::tell(words, &text, hint.as_deref(), false),
            Said::Warn(text, hint) => ask::tell(words, &text, hint.as_deref(), true),
        }
    }
    match done {
        true => ExitCode::SUCCESS,
        false => ExitCode::FAILURE,
    }
}

/// 把 `program` 装进 `shell` 的启动文件 `path`：装成了交回真，连同照先后要说的话（[`Said`]）。`how` 是碰到 Miyu 的集成、
/// `miyu` 又还在时怎么办（[`How`]）。
pub(super) fn install_said(
    shell: shells::Shell,
    path: &Path,
    program: &Path,
    how: How<'_>,
    words: &Words,
) -> (bool, Vec<Said>) {
    let miyu = install::has_program("miyu", std::env::var_os("PATH").as_deref());
    install_with(shell, path, program, (how, miyu), words)
}

/// 同 [`install_said`]，`miyu` 是 `PATH` 上找没找到 `miyu`（测试里直接给，不改测试进程的 `PATH`）。
pub(super) fn install_with(
    shell: shells::Shell,
    path: &Path,
    program: &Path,
    (how, miyu): (How<'_>, bool),
    words: &Words,
) -> (bool, Vec<Said>) {
    let mut said = Vec::new();
    let failure = |key: &str, path: &Path, error: &std::io::Error| {
        let file = path.display().to_string();
        let reason = super::why(words, &error.to_string());
        Said::Error(
            words.say(key, &[("file", &file), ("reason", &reason)]),
            None,
        )
    };
    // 太旧的 bash（macOS 自带的 3.2）：钩子在上面跑不了，写进 `.bashrc` 也不起作用。不写，说和 `doctor` 同一句话（以前照样
    // 写进去、以 0 退出、什么也不说）。
    if shell == shells::Shell::Bash
        && let Some(version) = shells::old_bash(&env)
    {
        let text = words.say("shellhook.doctor.old_bash", &[("version", &version)]);
        return (false, vec![Said::Error(text, None)]);
    }
    // 别家的集成也在（坑 A7）：两份都接管回车，一句话会被发送两遍。认得准的：写了 `--replace` 的、它调的 `miyu` 已经不在
    // 了的（项目主人 2026-11-23 问的：旧版 Miyu 被卸掉以后它的集成还留着，终端一按回车就出错）停用它再装；`miyu` 还在、又
    // 没写 `--replace` 的：在终端里的先问（2026-12-01），答「是」的同 `--replace`；不问的、答「否」的不装，说清在哪、怎么办。
    // 认不准的装完提醒。
    let others = match install::elsewhere(shell, path, &env) {
        Ok(others) => others,
        Err(error) => return (false, vec![failure("shellhook.unreadable", path, &error)]),
    };
    let mut take_over = matches!(how, How::Replace) || !miyu;
    let found: Vec<&install::Elsewhere> = others
        .iter()
        .filter(|other| other.kind != Other::Maybe)
        .collect();
    if !take_over
        && !found.is_empty()
        && let How::Ask(ask) = how
    {
        match ask::yes(ask(&ask::question(words, &found)).as_deref()) {
            true => take_over = true,
            false => {
                let (kept, later) = ask::declined(words, shell, &found);
                return (false, vec![Said::Error(kept, Some(later))]);
            }
        }
    }
    let mut refused = false;
    // 从后往前：同一个启动文件里删掉后面的一段，前面那一段的行号不变。
    for other in others
        .iter()
        .rev()
        .filter(|other| other.kind != Other::Maybe)
    {
        if take_over {
            let from = other.path.display().to_string();
            match install::retire(other) {
                Ok(Retired::Moved(to)) => {
                    let to = to.display().to_string();
                    let fields = [("from", from.as_str()), ("to", to.as_str())];
                    said.push(Said::Line(words.say("shellhook.other.moved", &fields)));
                }
                Ok(Retired::Cut) => {
                    said.push(Said::Line(
                        words.say("shellhook.other.cut", &[("path", &from)]),
                    ));
                }
                Err(error) => {
                    said.push(failure("write_failed", &other.path, &error));
                    return (false, said);
                }
            }
            continue;
        }
        let fix = match other.kind {
            Other::Miyu => words.say("shellhook.other.miyu.fix", &[("shell", shell.name())]),
            _ => words.say("shellhook.other.old.fix", &[("shell", shell.name())]),
        };
        said.push(Said::Error(other_line(words, other), Some(fix)));
        refused = true;
    }
    if refused {
        return (false, said);
    }
    let shown = path.display().to_string();
    let fields = [("path", shown.as_str()), ("shell", shell.name())];
    match install::install_at(shell, path, program) {
        Ok(Done::Installed) => said.push(Said::Line(words.say("shellhook.installed", &fields))),
        Ok(Done::Updated) => said.push(Said::Line(words.say("shellhook.updated", &fields))),
        Ok(Done::Foreign) => {
            said.push(Said::Error(words.say("shellhook.foreign", &fields), None));
            return (false, said);
        }
        Err(error) => {
            said.push(failure("write_failed", path, &error));
            return (false, said);
        }
    }
    for other in others.iter().filter(|other| other.kind == Other::Maybe) {
        said.push(Said::Warn(
            other_line(words, other),
            Some(words.get("shellhook.other.twice").to_string()),
        ));
    }
    (true, said)
}

/// `shellhook uninstall`。
pub(super) fn uninstall(parsed: &Parsed, words: &Words) -> ExitCode {
    let (shell, path) =
        match chosen(parsed, words).and_then(|shell| Ok((shell, target(shell, words)?))) {
            Ok(found) => found,
            Err(code) => return code,
        };
    let shown = path.display().to_string();
    let fields = [("path", shown.as_str()), ("shell", shell.name())];
    match install::uninstall_at(shell, &path) {
        Ok(true) => line(&words.say("shellhook.removed", &fields)),
        Ok(false) => line(&words.say("shellhook.not_installed", &fields)),
        Err(error) => return failed(words, "write_failed", &path, &error),
    }
    ExitCode::SUCCESS
}

/// `shellhook status`：三种 shell 各一行；别家的集成也在的说明。
pub(super) fn status(words: &Words) -> ExitCode {
    match listed(words) {
        true => ExitCode::SUCCESS,
        false => ExitCode::FAILURE,
    }
}

/// 三种 shell 各印一行（`status`、`doctor` 都用）；没有 `HOME`、启动文件读不了的说一声，交回 `false`。
fn listed(words: &Words) -> bool {
    for shell in ALL {
        let Some(path) = shell.target(&env) else {
            words.error(words.get("shellhook.no_home"), None);
            return false;
        };
        let shown = path.display().to_string();
        let mut fields = vec![("path", shown.as_str()), ("shell", shell.name())];
        let found = match install::found(shell, &path) {
            Ok(found) => found,
            Err(error) => {
                let _code = failed(words, "shellhook.unreadable", &path, &error);
                return false;
            }
        };
        let gone;
        let line = match &found {
            Found::Missing => words.say("shellhook.status.missing", &fields),
            Found::Foreign => words.say("shellhook.status.foreign", &fields),
            Found::Ours(Some(program)) if !program.is_file() => {
                gone = program.display().to_string();
                fields.push(("program", &gone));
                words.say("shellhook.status.gone", &fields)
            }
            Found::Ours(_) => words.say("shellhook.status.installed", &fields),
        };
        self::line(&line);
        let others = install::elsewhere(shell, &path, &env).unwrap_or_default();
        for other in &others {
            words.warn(
                &other_line(words, other),
                Some(words.get("shellhook.other.twice")),
            );
        }
    }
    true
}

/// `shellhook doctor`：逐条检查说话要用到的几样，有不对的说怎么办，退出码 1；都对的 0。
///
/// 查的：三种 shell 装没装（同 `status`）、当前这种 shell 装没装、当前用的 bash 够不够新（4.4 起）、有没有能用的模型、留下来的进程放不放得下套接字（放不下的
/// 没有后台回报）、有没有记下终端的颜色（没有的照 16 色画）。
pub(super) fn doctor(parsed: &Parsed, words: &Words) -> ExitCode {
    if !listed(words) {
        return ExitCode::FAILURE;
    }
    let mut wrong = false;
    // 当前用的 bash 太旧（macOS 自带的 3.2）：钩子在上面跑不了，装了也没用。这时只说版本太旧，不再劝人去装（2026-11-30 帮手
    // 一百零五：原来先说「没有安装，运行 shellhook install」，接着又说用不了，两句打架）。
    let current = written(parsed).or_else(shells::detect);
    let old = match current {
        Some(shells::Shell::Bash) => shells::old_bash(&env),
        _ => None,
    };
    // 当前这种 shell：认不出的不查（`status` 已经三种都列了）。
    if old.is_none()
        && let Some(shell) = current
        && let Some(path) = shell.target(&env)
        && matches!(install::found(shell, &path), Ok(Found::Missing))
    {
        let hint = words.say("shellhook.doctor.install", &[("shell", shell.name())]);
        ask::tell(
            words,
            &words.say("shellhook.doctor.not_here", &[("shell", shell.name())]),
            Some(&hint),
            false,
        );
        wrong = true;
    }
    if let Some(version) = old {
        words.error(
            &words.say("shellhook.doctor.old_bash", &[("version", &version)]),
            None,
        );
        wrong = true;
    }
    // 没有能用的模型：`model_ready` 自己说了原因和怎么办。
    match super::ready::model_ready(words) {
        Ok(()) => line(words.get("shellhook.doctor.model")),
        Err(_) => wrong = true,
    }
    let paths = lm2_core::setup::Paths::from_env().ok();
    match paths
        .as_ref()
        .and_then(|paths| lm2_ui::shellhook::socket(paths, "0-0", true))
    {
        Some(_) => line(words.get("shellhook.doctor.reports")),
        None => words.warn(
            words.get("shellhook.doctor.no_reports"),
            Some(words.get("shellhook.doctor.no_reports.hint")),
        ),
    }
    match lm2_ui::shellhook::colors_recorded() {
        true => line(words.get("shellhook.doctor.colors")),
        false => line(words.get("shellhook.doctor.no_colors")),
    }
    match wrong {
        true => ExitCode::FAILURE,
        false => ExitCode::SUCCESS,
    }
}

/// 标准输出上印一行。那头关了的（`shellhook doctor | head -c 1`）不崩：写不进的没处可报（原来的 `println!` 遇到管道断了 panic，
/// 发行版以 134 中止，审计 LM-19，2026-11-28 帮手八十二）。
fn line(text: &str) {
    use std::io::Write;
    let mut out = std::io::stdout().lock();
    if out
        .write_all(text.as_bytes())
        .and_then(|()| out.write_all(b"\n"))
        .and_then(|()| out.flush())
        .is_err()
    {}
}
