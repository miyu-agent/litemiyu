//! `shellhook worker`：后台的那个进程，`say` 起的，不是给人敲的（旧程序 `cli/shellhook/worker.rs`）。它拿着会话：认出这个终端的
//! 会话（没有的新开）、交给 `lm2_ui::shellhook::run` 去说那一句、跟到这一轮了结，办完记下这个终端的会话、把提前敲的字写给
//! 脚本。它的标准输入、标准输出就是终端这个设备（原始模式是前台进的），另有一条控制线（起来时在标准错误的位置上）。

use std::io::Write;
use std::os::unix::net::UnixStream;
use std::process::ExitCode;

use lm2_core::setup::Paths;
use lm2_ui::shellhook::{self, Ask, Linger, Session, Terminal, Texts, ToFront, ToWorker};

use super::ready::{Lacking, NO_MODEL, model_for_shell};
use super::why;
use crate::cli::misuse;
use crate::cli::parse::Parsed;
use crate::cli::words::Words;

/// 办 `shellhook worker`。
pub fn run(parsed: &Parsed) -> ExitCode {
    // 控制线在标准错误的位置上：另存一份，再把标准错误接到标准输出（终端）上，之后报错的字照常印得出来。
    let Some(mut control) = shellhook::control_from_stderr() else {
        return ExitCode::from(misuse::USAGE);
    };
    // 头一格是那句话；不是的（有人手敲了这条命令）不办。
    let Ok(Some(ToWorker::Message(text))) = ToWorker::read(&mut control) else {
        return ExitCode::from(misuse::USAGE);
    };
    // 要连网：macOS 上先在后台读钥匙串（KC-1，`lm2-core/src/setup/tls/keychain.rs`）。
    lm2_core::setup::keychain_prefetch();
    let words = Words::current();
    let first = Ask {
        text,
        report: false,
        redo: parsed.has("redo"),
        leftover: parsed.value("leftover").map(str::to_string),
        control,
        group: None,
        pasted: None,
    };
    said(parsed, first, &words);
    ExitCode::SUCCESS
}

/// 让前台走：说办完了、交退出码（开这一份状态以前就办不下去的那几样用；办下去了的由 `lm2_ui::shellhook::run` 交）。
fn dismiss(control: &mut UnixStream, code: u8) {
    drop(std::io::stdout().flush());
    drop(ToFront::Done.write(control));
    drop(ToFront::Exit(code).write(control));
}

/// 移除 shell 集成的那条命令（写进没配供应商时问的那几行里）。
const UNINSTALL: &str = "litemiyu shellhook uninstall";

/// 一家供应商都没有：问一句要不要现在配（项目主人 2026-11-23 定，那几行字是他写的）。脚本分不出「一句话」和「打错的命令」，
/// 所以不直接进配置引导：按了 `Enter` 才请前台去起（[`ToFront::Setup`]），前台等引导走完再把这句话交一次；按别的键就回提示符。
///
/// 引导走过一趟还是没有的（前台带着 `--asked` 再交来的）不再问、也不再说，人是自己退出引导的。没有终端可问的（标准
/// 输入不是终端）照老样子说一句没有模型。
fn unconfigured(parsed: &Parsed, control: &mut UnixStream, words: &Words) {
    if parsed.has("asked") {
        return dismiss(control, NO_MODEL);
    }
    let remove = words.say("shellhook.setup.remove", &[("command", UNINSTALL)]);
    let lines = [
        words.get("shellhook.setup.wrong"),
        words.get("shellhook.setup.ask"),
        words.get("shellhook.setup.keys"),
        &remove,
    ];
    let asked = shellhook::ask_setup(&lines);
    // 问以前就敲好了的字（打错的命令后面接着敲的下一条）：写给脚本放回命令行（2026-11-28 帮手八十二，原来整个扔掉）。
    if let (Some((_, ahead)), Some(path)) = (&asked, parsed.value("leftover"))
        && !ahead.is_empty()
    {
        drop(std::fs::write(path, ahead));
    }
    match asked.map(|(enter, _)| enter) {
        None => {
            words.error(words.get("no_model"), Some(words.get("no_model.hint")));
            dismiss(control, NO_MODEL);
        }
        Some(true) => {
            drop(ToFront::Setup.write(control));
            dismiss(control, 0);
        }
        Some(false) => dismiss(control, NO_MODEL),
    }
}

/// 办那一件，办完（连同留下来以后接着办的几件）才回来。
fn said(parsed: &Parsed, mut first: Ask, words: &Words) {
    let paths = match Paths::from_env() {
        Ok(paths) => paths,
        Err(error) => {
            words.error(&why(words, &error), None);
            return dismiss(&mut first.control, 1);
        }
    };
    shellhook::sweep(&paths);
    let token = parsed.value("terminal");
    let terminal = token.and_then(|token| Terminal::of(&paths, token));
    let session = terminal
        .as_ref()
        .and_then(|terminal| terminal.session(&paths));
    // 这个终端里 `Ctrl+V` 贴进命令行的块记在哪（SP-1）：说这句话时换回原文、带上附件。
    first.pasted = terminal.as_ref().map(Terminal::pasted);
    // `/config`、`/tui`：请前台在这个进程退出以后起全屏界面（这个进程不开会话，全屏界面打开它时不会撞上）。
    if let Some(args) = shellhook::fullscreen(&first.text, session.as_deref()) {
        drop(ToFront::Fullscreen(args).write(&mut first.control));
        return dismiss(&mut first.control, 0);
    }
    // 说话要先有能用的模型；斜杠命令不用（`/help`、`/status` 没配模型也看得了）。一家供应商都没有的问一句要不要现在配。
    if !first.text.trim_start().starts_with('/')
        && let Err((code, lacking)) = model_for_shell(words, words.get("shellhook.no_chat.hint"))
    {
        return match lacking {
            Some(Lacking::Providers) => unconfigured(parsed, &mut first.control, words),
            _ => dismiss(&mut first.control, code),
        };
    }
    // 有终端的记号、放得下套接字的才留得下来（等同一个终端的下一句话）。三处都放不下的明白说一句（每个终端一次，SK-1）。
    let linger = token
        .and_then(
            |token| match shellhook::socket_or_why(&paths, token, true) {
                Ok(socket) => socket,
                Err(missed) => {
                    if terminal.as_ref().is_some_and(Terminal::first_unkept) {
                        unkept(words, &missed);
                    }
                    None
                }
            },
        )
        .map(|socket| Linger {
            socket,
            shell: parsed.value("shell-pid").and_then(|pid| pid.parse().ok()),
            // 脚本带了 `--reports` 才给 shell 发信号（它接了 `SIGUSR1`）。
            notify: terminal
                .as_ref()
                .filter(|_| parsed.has("reports"))
                .map(Terminal::pending),
        });
    let mut kept = |session: &Session| {
        let saved = match (&terminal, session) {
            (Some(terminal), Session::Is(id)) => terminal.remember(id),
            (Some(terminal), Session::None) => terminal.forget(),
            _ => Ok(()),
        };
        if let Err(error) = saved {
            let reason = why(words, &error.to_string());
            words.warn(
                &words.say("shellhook.not_remembered", &[("reason", &reason)]),
                None,
            );
        }
    };
    let say = |key: &str, fields: &[(&str, &str)]| words.say(key, fields);
    let texts = Texts { say: &say };
    // 配置读不懂的：这一件办不了。控制线已经交给了 `run`，它没交退出码就回来，前台照后台的进程没了办。
    let ran = shellhook::run(first, session, linger, &texts, &mut kept);
    // 后台命令跟着这个进程走（同全屏界面退出）：会话有计划地停下时已经停过了，没停下来的（收尾超时）这里整组停掉，最多等收尾
    // 的总期限（2026-11-27 帮手四十七：原来最多 10 秒）；还没停完的挂在看门的进程上，进程一没跟着没。
    lm2_core::mcp::stop_all();
    lm2_core::jobs::stop_all_by(std::time::Instant::now() + lm2_ui::signals::quit_by());
    if let Err(reason) = ran {
        let reason = why(words, &reason);
        words.error(
            &words.say("config_unreadable", &[("reason", &reason)]),
            None,
        );
    }
}

/// 三处都放不下套接字、这个终端留不下进程：说为什么、后果、怎么办（SK-1）。`/tmp` 那一处是因为不安全没用的照它说，别的是路径太长。
fn unkept(words: &Words, missed: &shellhook::Missed) {
    use lm2_core::peers::spot::Refused;
    match &missed.tmp {
        Some((folder, refused)) => {
            let reason = match refused {
                Refused::Link => "shellhook.unkept.link",
                Refused::Owner => "shellhook.unkept.owner",
                Refused::Open => "shellhook.unkept.open",
                Refused::NotDir => "shellhook.unkept.not_dir",
                Refused::Missing => "shellhook.unkept.missing",
            };
            let path = folder.display().to_string();
            let fields = [("path", path.as_str()), ("reason", words.get(reason))];
            words.warn(
                &words.say("shellhook.unkept.tmp", &fields),
                Some(&words.say("shellhook.unkept.tmp.hint", &fields)),
            );
        }
        None => words.warn(
            words.get("shellhook.unkept"),
            Some(words.get("shellhook.unkept.hint")),
        ),
    }
}
