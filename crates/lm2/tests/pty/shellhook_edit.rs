//! shell 集成的 `/edit`（2026-11-28 帮手八十二）：放回命令行的那一行回车以后交给 AI（替换上一轮重来），不再先判「是不是命令」。
//! 原来钩子先判首词是不是命令、是的交给 shell 执行，之后才看是不是在编辑：在全屏里说过的话首词是命令名很平常（「rm -rf
//! node_modules 之后报错了」），`/tui` 打开这个终端的会话说过、回到 shell `/edit` 放回来，回车就被执行了。
//!
//! 起真的 bash、zsh、fish（没装的跳过），不读人的启动文件，家目录、数据目录、临时目录都在测试的临时目录里；话是无害的
//! `touch`：判对了的什么文件都不建，假模型收到这一句。模拟「全屏里说过」：在 shell 里直接调钩子的说话那一步（首词是 `printf`，
//! 是命令，照常执行），这一句就是这个终端的会话里人说的最后一句。

use std::path::Path;

use crate::foreground::hookable;
use crate::replies::says;
use crate::support::{Options, Session, contains, served};

/// 那句话：首词是 `touch`，执行了会在工作目录里建出 [`MADE`] 那两个文件。带中文、表情。
const SAID: &str = "touch 编辑过-🙂 之后报错了";

/// 那句话被执行了会建出来的文件。
const MADE: [&str; 2] = ["编辑过-🙂", "之后报错了"];

/// 怎么起这种 shell（不读启动文件），换成好认的提示符，再装上钩子；`say` 是在 shell 里直接调钩子说一句的写法（`{}` 换成那句话）。
struct Shell {
    name: &'static str,
    start: &'static str,
    setup: &'static [&'static str],
    say: &'static str,
}

const SHELLS: [Shell; 3] = [
    Shell {
        name: "bash",
        start: r#"LM="$0" exec bash --norc --noprofile -i"#,
        setup: &[
            r#"PS1='SH$ '; mkdir -p "$HOME/t"; export TMPDIR="$HOME/t""#,
            r#"eval "$("$LM" shellhook script --shell bash --program "$LM")""#,
        ],
        say: "printf '%s' '{}' | __litemiyu_shellhook say --shell bash --shell-pid $$ --terminal $__litemiyu_terminal",
    },
    Shell {
        name: "zsh",
        start: r#"LM="$0" ZDOTDIR="$HOME" exec zsh -f -i"#,
        setup: &[
            r#"PS1='SH$ '; mkdir -p "$HOME/t"; export TMPDIR="$HOME/t""#,
            r#"eval "$("$LM" shellhook script --shell zsh --program "$LM")""#,
        ],
        say: "printf '%s' '{}' | __litemiyu_shellhook say --shell zsh --shell-pid $$ --terminal $__litemiyu_terminal",
    },
    Shell {
        name: "fish",
        start: r#"LM="$0" exec fish --no-config -i"#,
        setup: &[
            r#"function fish_prompt; printf 'SH$ '; end; set -g fish_greeting; mkdir -p "$HOME/t"; set -gx TMPDIR "$HOME/t""#,
            r#""$LM" shellhook script --shell fish --program "$LM" | source"#,
        ],
        say: "printf '%s' '{}' | __litemiyu_shellhook say --shell fish --shell-pid $fish_pid --terminal $__litemiyu_terminal",
    },
];

/// 敲一行、回车，等它跑完：行尾另印一个记号（`准备好-<n>`，敲的字里是「准备好 <n>」，回显不算），等到记号印出来。提示符不能当
/// 记号：fish 边敲边重画提示符，机器忙的时候前一行还没跑完就看到了（2026-11-28 整套门禁里红过一次）。
fn line(session: &Session, text: &str, n: usize, what: &str) {
    let mark = session.raw().len();
    session.type_text(&format!("{text}; printf '%s-%s\\n' 准备好 {n}"));
    session.press_enter();
    let done = format!("准备好-{n}");
    session.wait_until(what, |s| contains(&s.raw()[mark..], done.as_bytes()));
}

fn made(work: &Path) -> Vec<&'static str> {
    MADE.into_iter()
        .filter(|name| work.join(name).exists())
        .collect()
}

#[test]
fn a_sentence_put_back_by_edit_goes_to_the_ai_even_when_it_starts_with_a_command() {
    for shell in SHELLS.iter().filter(|shell| hookable(shell.name)) {
        let server = served(vec![says(&["第一次的回答"]), says(&["改过以后的回答"])]);
        let options = Options {
            stdin: Some(shell.start),
            da1: true,
            ..Options::default()
        };
        let session = Session::start_with(&server.base_url, &[], &options);
        let name = shell.name;
        for (n, setup) in shell.setup.iter().enumerate() {
            line(&session, setup, n, &format!("{name}：第 {n} 行准备好了"));
        }
        // 全屏里说过的话（见模块的说明）：这一行首词是命令，照常执行。
        let mark = session.raw().len();
        session.type_text(&shell.say.replace("{}", SAID));
        session.press_enter();
        session.wait_until(&format!("{name}：第一次答了"), |s| {
            contains(&s.raw()[mark..], "第一次的回答".as_bytes())
        });
        session.wait_until(&format!("{name}：回到提示符"), |s| {
            let raw = s.raw();
            let at = raw[mark..]
                .windows("第一次的回答".len())
                .position(|w| w == "第一次的回答".as_bytes())
                .map_or(raw.len(), |at| mark + at);
            contains(&raw[at..], b"SH$ ")
        });
        let work = session.work();
        assert!(made(&work).is_empty(), "{name}：说话那一步没建文件");
        // `/edit`：那句话放回命令行。
        let mark = session.raw().len();
        session.type_text("/edit");
        session.press_enter();
        session.wait_until(&format!("{name}：放回了命令行"), |s| {
            contains(&s.raw()[mark..], "之后报错了".as_bytes())
        });
        // 回车：交给 AI（替换上一轮重来），不当成命令执行。
        let mark = session.raw().len();
        session.press_enter();
        session.wait_until(
            &format!("{name}：交给了 AI，或者被执行了"),
            |s| contains(&s.raw()[mark..], "改过以后的回答".as_bytes()) || !made(&work).is_empty(),
        );
        assert!(
            made(&work).is_empty(),
            "{name}：放回来的话被当成命令执行了，建出了 {:?}",
            made(&work)
        );
        let asked: Vec<String> = server
            .received()
            .iter()
            .map(|body| String::from_utf8_lossy(body).into_owned())
            .filter(|body| body.contains("之后报错了"))
            .collect();
        assert_eq!(asked.len(), 2, "{name}：假模型收到了两次这句话");
        assert!(
            !asked[1].contains("第一次的回答"),
            "{name}：第二次是替换上一轮重来（不带上一轮的回答）：{}",
            asked[1]
        );
    }
}
