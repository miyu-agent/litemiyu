//! 装的时候碰到 Miyu 的 shell 集成，在终端里直接问要不要换（2026-12-01 帮手一百二十九，项目主人定的「那就改进」）：认得准的
//! 别家集成在、`miyu` 还在 `PATH` 上、没写 `--replace`，标准输入和标准错误又都是终端时，先说清在哪个文件的第几行、两份同时装着
//! 会怎么样，再问一句 `[y/N]`。答 `y` 的照 `--replace` 的路走；答别的、直接回车、读到文件结尾的什么都不改，说清以后要换时运行
//! 哪几条命令。不是终端的（脚本里调、管道）不问，照原来的不装、说怎么办。
//!
//! 让人运行的命令一条一行、能整行复制（项目主人 2026-12-01 另外提的）：提示里的命令照 `\n` 分行，[`tell`] 一行一行印。

use std::io::{BufRead, IsTerminal, Write};

use super::install::Elsewhere;
use super::other_line_with;
use super::shells::{Other, Shell};
use crate::cli::words::{Words, clean};

/// 装的时候碰到认得准的别家集成、`miyu` 又还在时怎么办。
pub(in crate::cli::shellhook) enum How<'a> {
    /// 不装，说怎么办（没写 `--replace`、不是终端；首次引导里选的是不停用的那一项）。
    Keep,
    /// 停用它再装（`--replace`；首次引导里选的是「停用 Miyu 的集成，安装到 …」）。
    Replace,
    /// 问：交给它情况和问句（最后一行是问句，不带换行），交回人答的那一行；读到文件结尾、读不了的是 `None`。
    Ask(&'a mut dyn FnMut(&str) -> Option<String>),
}

/// 标准输入、标准错误都是终端：可以问。
pub(super) fn terminal() -> bool {
    std::io::stdin().is_terminal() && std::io::stderr().is_terminal()
}

/// 在终端上问（[`How::Ask`] 用的那一个）：问句写到标准错误，读标准输入的一行。
pub(super) fn on_terminal(question: &str) -> Option<String> {
    prompt(
        question,
        &mut std::io::stdin().lock(),
        &mut std::io::stderr().lock(),
    )
}

/// 把 `question` 写到 `output`，从 `input` 读一行。读到文件结尾、读不了的另起一行（后面的话不接在问句后面），交回 `None`。
pub(super) fn prompt(
    question: &str,
    input: &mut impl BufRead,
    output: &mut impl Write,
) -> Option<String> {
    // 写不进的没处可报：照样去读。
    let _ = output
        .write_all(question.as_bytes())
        .and_then(|()| output.flush());
    let mut line = String::new();
    match input.read_line(&mut line) {
        Ok(0) | Err(_) => {
            let _ = output.write_all(b"\n").and_then(|()| output.flush());
            None
        }
        Ok(_) => Some(line),
    }
}

/// 答的是「是」：`y`、`Y`、`yes`、`YES`（同仓库根 `install.sh` 的 `confirm`），前后的空白不算。别的、空的、没答的都是「否」。
pub(super) fn yes(answer: Option<&str>) -> bool {
    matches!(answer.map(str::trim), Some("y" | "Y" | "yes" | "YES"))
}

/// 碰到的里面有没有新版 Miyu 的（问句、拒装的话照它挑说法；只有旧版的说「旧版 Miyu 的终端集成」）。
fn has_new(found: &[&Elsewhere]) -> bool {
    found.iter().any(|other| other.kind == Other::Miyu)
}

/// 问之前说的情况和问句：一份一行「在哪」，一行「两份同时装着会怎么样」，最后是问句（不换行）。
pub(super) fn question(words: &Words, found: &[&Elsewhere]) -> String {
    let mut lines: Vec<String> = found
        .iter()
        .map(|other| {
            let key = match other.kind {
                Other::Miyu => "shellhook.ask.found",
                _ => "shellhook.ask.found_old",
            };
            let place = other_line_with(words, other, key);
            clean(&place)
        })
        .collect();
    lines.push(words.get("shellhook.ask.why").to_string());
    let key = match has_new(found) {
        true => "shellhook.ask.question",
        false => "shellhook.ask.question_old",
    };
    lines.push(words.get(key).to_string());
    lines.join("\n")
}

/// 答了「否」：没装、别家的照原样，连同以后要换时运行的命令（一条一行）。
pub(super) fn declined(words: &Words, shell: Shell, found: &[&Elsewhere]) -> (String, String) {
    let (kept, later) = match has_new(found) {
        true => ("shellhook.ask.kept", "shellhook.ask.later"),
        false => ("shellhook.ask.kept_old", "shellhook.ask.later_old"),
    };
    (
        words.get(kept).to_string(),
        words.say(later, &[("shell", shell.name())]),
    )
}

/// 标准错误上报一句错或警告（`warn`），建议可以有几行：第一行接在「提示：」后面，后面的一行一行照印（让人运行的命令单独占一行）。
pub(super) fn tell(words: &Words, text: &str, hint: Option<&str>, warn: bool) {
    let mut lines = hint.into_iter().flat_map(|hint| hint.split('\n'));
    let first = lines.next();
    match warn {
        true => words.warn(text, first),
        false => words.error(text, first),
    }
    let rest: String = lines.map(|line| format!("{}\n", clean(line))).collect();
    if !rest.is_empty() {
        // 标准错误写不进的没处可报。
        let _ = std::io::stderr().lock().write_all(rest.as_bytes());
    }
}
