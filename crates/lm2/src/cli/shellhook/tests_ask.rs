//! 装的时候碰到 Miyu 的 shell 集成（2026-12-01 帮手一百二十九，`ask.rs`）：在终端里问、答「是」的停用它再装、答别的什么都不改；
//! 不是终端的不问，照原来的不装；`--replace`、`miyu` 不在了的照旧不问就停用。每一条都核对启动文件的内容真的变了或者一个字节没变。
//!
//! `miyu` 在不在照参数给（`install_with`），不改测试进程的 `PATH`，也不调任何叫 `miyu` 的程序。启动文件在测试自己的临时目录里。

use std::fs;
use std::path::{Path, PathBuf};

use super::ask::{How, prompt, yes};
use super::manage::{Said, install_with};
use super::shells::Shell;
use crate::cli::words::Words;

/// 一个测试一个空目录，用完删掉。
struct Dir(PathBuf);

impl Dir {
    fn new(name: &str) -> Dir {
        let dir = std::env::temp_dir().join(format!(
            "litemiyu-shellhook-ask-{name}-{}",
            std::process::id()
        ));
        drop(fs::remove_dir_all(&dir));
        fs::create_dir_all(&dir).unwrap();
        Dir(dir)
    }
}

impl Drop for Dir {
    fn drop(&mut self) {
        drop(fs::remove_dir_all(&self.0));
    }
}

/// Miyu 那一段（`miyu shellhook install` 写的样子）。
const MIYU: &str = "# >>> miyu shellhook >>>\neval \"$(miyu shellhook script --shell zsh)\"\n# <<< miyu shellhook <<<\n";

/// 人原来的 `.zshrc`：Miyu 那一段前后有中文注释和表情，最后一行没有换行。
fn original() -> String {
    format!("# 我的配置 🐚\nalias 看看='ls -la'\n{MIYU}# 后面还有一行 😀\nexport 路径=1")
}

/// 照原样留下的几行。
fn kept_lines() -> [&'static str; 4] {
    [
        "# 我的配置 🐚\n",
        "alias 看看='ls -la'\n",
        "# 后面还有一行 😀\n",
        "export 路径=1",
    ]
}

/// 在 `dir` 里放好 [`original`] 那份 `.zshrc`，交回它的路径。
fn zshrc(dir: &Dir) -> PathBuf {
    let path = dir.0.join("配置 🐚").join(".zshrc");
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(&path, original()).unwrap();
    path
}

/// 装一次：`how` 照给的，`miyu` 是 `PATH` 上有没有 `miyu`。
fn install(path: &Path, how: How<'_>, miyu: bool) -> (bool, Vec<Said>) {
    let words = Words::load("zh");
    install_with(
        Shell::Zsh,
        path,
        Path::new("/opt/lite 程序/litemiyu"),
        (how, miyu),
        &words,
    )
}

/// 说的话写成几行字，看得见是哪一种。
fn shown(said: &[Said]) -> String {
    said.iter()
        .map(|one| match one {
            Said::Line(text) => format!("行：{text}"),
            Said::Error(text, hint) => {
                format!("错：{text}\n提示：{}", hint.as_deref().unwrap_or(""))
            }
            Said::Warn(text, hint) => {
                format!("警告：{text}\n提示：{}", hint.as_deref().unwrap_or(""))
            }
        })
        .collect::<Vec<_>>()
        .join("\n")
}

/// 答了「是」以后的 `.zshrc`：Miyu 那一段没了、自己那一段在，原来的几行一个字不差。
fn assert_replaced(path: &Path) {
    let text = fs::read_to_string(path).unwrap();
    assert!(!text.contains("# >>> miyu shellhook >>>"), "{text}");
    assert!(!text.contains("miyu shellhook script"), "{text}");
    assert!(text.contains("# >>> litemiyu shellhook >>>"), "{text}");
    assert!(text.contains("shellhook script --shell zsh"), "{text}");
    for kept in kept_lines() {
        assert!(text.contains(kept), "{kept:?} 留着：{text}");
    }
    assert!(
        text.starts_with("# 我的配置 🐚\nalias 看看='ls -la'\n# 后面还有一行 😀\nexport 路径=1\n"),
        "Miyu 那一段删掉、前后接上，自己那一段加在最后：{text}"
    );
}

#[test]
fn on_a_terminal_it_asks_and_yes_replaces_miyus_integration() {
    for answer in ["y\n", "Y\n", "yes\n", "YES\n", "  y  \n", "y"] {
        let dir = Dir::new("yes");
        let path = zshrc(&dir);
        let mut asked = Vec::new();
        let mut ask = |question: &str| {
            asked.push(question.to_string());
            Some(answer.to_string())
        };
        let (done, said) = install(&path, How::Ask(&mut ask), true);
        assert_eq!(asked.len(), 1, "问了一次：{answer:?}");
        let question = &asked[0];
        let file = path.display().to_string();
        assert_eq!(
            question,
            &format!(
                "Miyu 的 shell 集成已经装在 {file} 第 3 行。\n两份集成同时装着时都会接管回车，一句话会被发送两遍。\n要停用 Miyu 的 shell 集成、改用 LiteMiyu 的吗？[y/N] "
            ),
            "先说在哪个文件的第几行、两份同时装会怎么样，最后是问句"
        );
        assert!(done, "{answer:?}：{}", shown(&said));
        let text = shown(&said);
        assert!(
            text.contains(&format!("行：已从 {file} 移除 Miyu 的终端集成")),
            "说了动了哪个文件：{text}"
        );
        assert!(
            text.contains(&format!("行：shell 集成已安装到 {file}，")),
            "{text}"
        );
        assert_replaced(&path);
    }
}

#[test]
fn no_enter_or_end_of_input_changes_nothing_and_gives_the_commands() {
    for answer in [
        Some("n\n"),
        Some("N\n"),
        Some("no\n"),
        Some("\n"),
        Some("yy\n"),
        Some("是\n"),
        None,
    ] {
        let dir = Dir::new("no");
        let path = zshrc(&dir);
        let before = fs::read(&path).unwrap();
        let mut times = 0;
        let mut ask = |_: &str| {
            times += 1;
            answer.map(str::to_string)
        };
        let (done, said) = install(&path, How::Ask(&mut ask), true);
        assert_eq!(times, 1, "{answer:?}");
        assert!(!done, "{answer:?}：没装，退出码非零");
        assert_eq!(
            fs::read(&path).unwrap(),
            before,
            "{answer:?}：一个字节都不变"
        );
        let [Said::Error(kept, Some(later))] = said.as_slice() else {
            panic!("{answer:?}：只说一句错，带着以后怎么换：{}", shown(&said));
        };
        assert_eq!(kept, "没有安装，Miyu 的 shell 集成保持原样");
        let lines: Vec<&str> = later.lines().collect();
        assert_eq!(
            lines,
            [
                "两份集成不能同时装着，因为它们都会接管回车，一句话会被发送两遍。以后要改用 LiteMiyu 的，运行下面这条命令，它会先停用 Miyu 的集成再安装：",
                "  litemiyu shellhook install --shell zsh --replace",
                "也可以先用 Miyu 自己的命令移除它的集成，再安装 LiteMiyu 的：",
                "  miyu shellhook uninstall --shell zsh",
                "  litemiyu shellhook install --shell zsh",
            ],
            "命令各占一行、能整行复制"
        );
    }
}

#[test]
fn not_on_a_terminal_it_does_not_ask_and_refuses_as_before() {
    let dir = Dir::new("keep");
    let path = zshrc(&dir);
    let before = fs::read(&path).unwrap();
    let (done, said) = install(&path, How::Keep, true);
    assert!(!done);
    assert_eq!(fs::read(&path).unwrap(), before, "一个字节都不变");
    let file = path.display().to_string();
    let [Said::Error(text, Some(fix))] = said.as_slice() else {
        panic!("{}", shown(&said));
    };
    assert_eq!(text, &format!("Miyu 的 shell 集成也装在 {file} 第 3 行"));
    let lines: Vec<&str> = fix.lines().collect();
    assert_eq!(
        lines,
        [
            "两份集成会同时接管回车，一句话会被发送两遍，所以没有安装。要改用 LiteMiyu 的，运行下面这条命令，它会先停用 Miyu 的集成再安装：",
            "  litemiyu shellhook install --shell zsh --replace",
            "也可以先用 Miyu 自己的命令移除它的集成，再安装 LiteMiyu 的：",
            "  miyu shellhook uninstall --shell zsh",
            "  litemiyu shellhook install --shell zsh",
        ]
    );
}

#[test]
fn replace_and_a_missing_miyu_do_not_ask() {
    // `--replace`：不问，停用再装。
    let dir = Dir::new("replace");
    let path = zshrc(&dir);
    let (done, said) = install(&path, How::Replace, true);
    assert!(done, "{}", shown(&said));
    assert_replaced(&path);
    // `miyu` 不在 `PATH` 上：在终端里也不问，自己停用（同原来）。
    let dir = Dir::new("gone");
    let path = zshrc(&dir);
    let mut ask = |_: &str| -> Option<String> { panic!("miyu 不在了不问") };
    let (done, said) = install(&path, How::Ask(&mut ask), false);
    assert!(done, "{}", shown(&said));
    assert_replaced(&path);
    // 没有别家的集成：在终端里也不问，照常装。
    let dir = Dir::new("plain");
    let path = dir.0.join(".zshrc");
    fs::write(&path, "alias 看看='ls -la' 🐚").unwrap();
    let mut ask = |_: &str| -> Option<String> { panic!("没有别家的不问") };
    let (done, _) = install(&path, How::Ask(&mut ask), true);
    assert!(done);
    let text = fs::read_to_string(&path).unwrap();
    assert!(text.starts_with("alias 看看='ls -la' 🐚\n# >>> litemiyu shellhook >>>"));
    // 认不准的一行：不问，装完提醒（同原来）。
    let dir = Dir::new("maybe");
    let path = dir.0.join(".zshrc");
    fs::write(&path, "eval \"$(miyu --shell-init zsh)\"\n").unwrap();
    let mut ask = |_: &str| -> Option<String> { panic!("认不准的不问") };
    let (done, said) = install(&path, How::Ask(&mut ask), true);
    assert!(done);
    assert!(
        matches!(said.last(), Some(Said::Warn(..))),
        "{}",
        shown(&said)
    );
}

#[test]
fn the_old_version_is_named_as_the_old_version() {
    let dir = Dir::new("old");
    let path = dir.0.join(".zshrc");
    let text = "# 前面 🐚\n# >>> miyu zsh hook >>>\nsource '/h/.local/share/miyu/hook.zsh'\n# <<< miyu zsh hook <<<\n";
    fs::write(&path, text).unwrap();
    let mut asked = String::new();
    let mut ask = |question: &str| {
        asked = question.to_string();
        Some("\n".to_string())
    };
    let (done, said) = install(&path, How::Ask(&mut ask), true);
    assert!(!done);
    assert_eq!(fs::read_to_string(&path).unwrap(), text);
    assert!(
        asked.starts_with(&format!(
            "旧版 Miyu 的终端集成已经装在 {} 第 2 行。\n",
            path.display()
        )),
        "{asked}"
    );
    assert!(
        asked.ends_with("要停用旧版 Miyu 的终端集成、改用 LiteMiyu 的吗？[y/N] "),
        "{asked}"
    );
    let [Said::Error(kept, Some(later))] = said.as_slice() else {
        panic!("{}", shown(&said));
    };
    assert_eq!(kept, "没有安装，旧版 Miyu 的终端集成保持原样");
    assert_eq!(
        later.lines().nth(1),
        Some("  litemiyu shellhook install --shell zsh --replace")
    );
}

#[test]
fn the_prompt_writes_the_question_and_reads_one_line() {
    let mut out = Vec::new();
    let answer = prompt("要吗？[y/N] ", &mut &b"y\nnext\n"[..], &mut out);
    assert_eq!(answer.as_deref(), Some("y\n"));
    assert_eq!(String::from_utf8(out).unwrap(), "要吗？[y/N] ");
    // 读到文件结尾：另起一行，交回没答。
    let mut out = Vec::new();
    assert_eq!(prompt("要吗？[y/N] ", &mut &b""[..], &mut out), None);
    assert_eq!(String::from_utf8(out).unwrap(), "要吗？[y/N] \n");
    assert!(yes(Some("y\n")) && yes(Some("yes")) && yes(Some(" Y ")));
    assert!(!yes(None) && !yes(Some("")) && !yes(Some("n")) && !yes(Some("yeah")));
}

#[test]
fn every_command_in_these_hints_has_a_line_of_its_own() {
    // 项目主人 2026-12-01：让人运行的命令单独占一行、能整行复制，行里不夹句号和括号；一条提示先用一句话说清情况。
    let keys = [
        "shellhook.other.miyu.fix",
        "shellhook.other.old.fix",
        "shellhook.ask.later",
        "shellhook.ask.later_old",
        "shellhook.doctor.install",
        "shellhook.doctor.no_colors",
    ];
    for code in ["zh", "en"] {
        let words = Words::load(code);
        for key in keys {
            let text = words.say(key, &[("shell", "zsh")]);
            let lines: Vec<&str> = text.lines().collect();
            assert!(lines.len() >= 2, "{code} {key}：命令另起一行：{text}");
            assert!(
                !lines[0].starts_with("  "),
                "{code} {key}：先说情况：{text}"
            );
            let commands: Vec<&str> = lines
                .iter()
                .filter_map(|line| line.strip_prefix("  "))
                .collect();
            assert!(!commands.is_empty(), "{code} {key}：{text}");
            for command in commands {
                assert!(
                    command.starts_with("litemiyu") || command.starts_with("miyu "),
                    "{code} {key}：{command}"
                );
                for bad in ['。', '，', '.', ',', '(', ')', '（', '）', '\'', '`'] {
                    assert!(!command.contains(bad), "{code} {key}：{command}");
                }
            }
            // 说明的那几行不夹命令。
            for line in lines.iter().filter(|line| !line.starts_with("  ")) {
                assert!(
                    !line.contains("shellhook install --shell")
                        && !line.contains("shellhook uninstall --shell"),
                    "{code} {key}：命令夹在句子里：{line}"
                );
            }
        }
    }
}
