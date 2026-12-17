//! 一条 shell 命令是不是只在调 `litemiyu tool …`（CT-9a，`inner.rs`）：照命令的结构读，不照字符串找。
//!
//! 照 POSIX shell 的写法切成一条条简单命令（`;`、`&&`、`||`、`|`、换行隔开；单引号、双引号、反斜杠照 shell 的规矩；heredoc
//! 的正文整段跳过；`2>&1`、`>/dev/null`、`< 文件` 这类重定向不算参数），再逐条看：
//!
//! - 头一个词是 `$LITEMIYU_BIN`（带不带引号、花括号都认）或者叫 `litemiyu` 的程序、第二个词是 `tool`、第三个词是工具名的，算一次
//!   调用；`tool list`、`tool search`、`tool help`、带 `--help`、`-h` 的只是查，会话不记内层调用，输出只在命令的输出里，不算
//!   「只调工具」。
//! - 只打印、不改东西的几样（`echo`、`printf`、`date`、`true`、`:`、`sleep`、不带参数的 `cat`，常见于在几次调用之间打分隔线、
//!   把 heredoc 接进管道）不影响判断。
//! - 别的都算「混着别的命令」：别的程序、变量赋值、`$(…)` 和反引号、括号和花括号、`if`/`for` 这类关键字、后台的 `&`、
//!   写到 `/dev/null` 以外的文件的重定向。
//!
//! 结构只是一半：还要会话侧真的记下了这么多次内层调用（`inner.rs` 的 `look`）。

/// 读出来的结构。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Shape {
    /// 调了几次 `litemiyu tool <名>`。
    pub calls: usize,
    /// 至少调了一次，除此之外只有不改东西的那几样。
    pub only: bool,
}

/// 读一条命令的结构。
pub fn shape(command: &str) -> Shape {
    let mut scan = Scan {
        chars: command.chars().collect(),
        i: 0,
        only: true,
        calls: 0,
        words: Vec::new(),
        heredocs: Vec::new(),
    };
    scan.run();
    Shape {
        calls: scan.calls,
        only: scan.only && scan.calls > 0,
    }
}

/// 只打印、不改东西的几样（`cat` 另看：不带参数的才算）。
const QUIET: [&str; 6] = ["echo", "printf", "date", "true", ":", "sleep"];

struct Scan {
    chars: Vec<char>,
    i: usize,
    only: bool,
    calls: usize,
    /// 正在读的这一条简单命令的词。
    words: Vec<String>,
    /// 这一行里起了头、还没跳过正文的 heredoc：结束的那个词、是不是 `<<-`（正文行首的制表符不算）。
    heredocs: Vec<(String, bool)>,
}

impl Scan {
    fn at(&self, k: usize) -> Option<char> {
        self.chars.get(self.i + k).copied()
    }

    fn run(&mut self) {
        while let Some(c) = self.at(0) {
            match c {
                ' ' | '\t' | '\r' => self.i += 1,
                '\n' => {
                    self.i += 1;
                    self.end();
                    self.skip_heredocs();
                }
                ';' => {
                    self.i += 1;
                    self.end();
                }
                '|' => {
                    self.i += if matches!(self.at(1), Some('|' | '&')) {
                        2
                    } else {
                        1
                    };
                    self.end();
                }
                '&' => match self.at(1) {
                    Some('&') => {
                        self.i += 2;
                        self.end();
                    }
                    // `&>文件`、`&>>文件`：标准输出、标准错误一起写到文件。
                    Some('>') => {
                        self.i += 1;
                        self.redirect();
                    }
                    // 放到后台：命令不等它，不算只调工具。
                    _ => {
                        self.i += 1;
                        self.only = false;
                        self.end();
                    }
                },
                '<' | '>' => self.redirect(),
                '(' | ')' => {
                    self.i += 1;
                    self.only = false;
                }
                // 注释（词的开头才算）。
                '#' => {
                    while self.at(0).is_some_and(|c| c != '\n') {
                        self.i += 1;
                    }
                }
                _ => {
                    let word = self.word();
                    // 紧挨着重定向的一串数字是文件描述符（`2>&1` 的 `2`），不是参数。
                    let fd = !word.is_empty()
                        && word.bytes().all(|b| b.is_ascii_digit())
                        && matches!(self.at(0), Some('<' | '>'));
                    if !fd {
                        self.words.push(word);
                    }
                }
            }
        }
        self.end();
    }

    /// 读一个词：到空白或者运算符为止，引号里的照原样，反斜杠转义下一个字（接换行的是续行）。
    fn word(&mut self) -> String {
        let mut out = String::new();
        while let Some(c) = self.at(0) {
            match c {
                ' ' | '\t' | '\r' | '\n' | ';' | '&' | '|' | '<' | '>' | '(' | ')' => break,
                '\'' => {
                    self.i += 1;
                    while let Some(c) = self.at(0) {
                        self.i += 1;
                        if c == '\'' {
                            break;
                        }
                        out.push(c);
                    }
                }
                '"' => {
                    self.i += 1;
                    while let Some(c) = self.at(0) {
                        self.i += 1;
                        match c {
                            '"' => break,
                            '\\' => {
                                if let Some(next) = self.at(0) {
                                    self.i += 1;
                                    if next != '\n' {
                                        out.push(next);
                                    }
                                }
                            }
                            '`' => self.only = false,
                            '$' if self.at(0) == Some('(') => self.only = false,
                            _ => out.push(c),
                        }
                    }
                }
                '\\' => {
                    self.i += 1;
                    if let Some(next) = self.at(0) {
                        self.i += 1;
                        if next != '\n' {
                            out.push(next);
                        }
                    }
                }
                '`' => {
                    self.i += 1;
                    self.only = false;
                }
                '$' if self.at(1) == Some('(') => {
                    self.i += 1;
                    self.only = false;
                }
                _ => {
                    self.i += 1;
                    out.push(c);
                }
            }
        }
        out
    }

    /// 跳过空格、制表符，读下一个词。
    fn next_word(&mut self) -> String {
        while matches!(self.at(0), Some(' ' | '\t')) {
            self.i += 1;
        }
        self.word()
    }

    /// 从 `<` 或者 `>` 起的一个重定向：heredoc 记下结束的词；写到 `/dev/null` 以外的文件的不算只调工具；读文件、复制描述符照常。
    fn redirect(&mut self) {
        let first = self.at(0);
        self.i += 1;
        match (first, self.at(0)) {
            (Some('<'), Some('<')) => {
                self.i += 1;
                // `<<<`：here-string，下一个词是喂进去的字。
                if self.at(0) == Some('<') {
                    self.i += 1;
                    self.next_word();
                    return;
                }
                let dash = self.at(0) == Some('-');
                if dash {
                    self.i += 1;
                }
                let end = self.next_word();
                self.heredocs.push((end, dash));
            }
            // `<&3`、`<&-`；`<>文件` 能写，不算。
            (Some('<'), Some('&')) => {
                self.i += 1;
                self.next_word();
            }
            (Some('<'), Some('>')) => {
                self.i += 1;
                self.next_word();
                self.only = false;
            }
            (Some('<'), _) => {
                self.next_word();
            }
            // `>&2`、`>&-`：复制、关掉描述符；`>&文件` 是写文件。
            (_, Some('&')) => {
                self.i += 1;
                let to = self.next_word();
                if !(to == "-" || (!to.is_empty() && to.bytes().all(|b| b.is_ascii_digit()))) {
                    self.only = false;
                }
            }
            _ => {
                if matches!(self.at(0), Some('>' | '|')) {
                    self.i += 1;
                }
                if self.next_word() != "/dev/null" {
                    self.only = false;
                }
            }
        }
    }

    /// 换行以后：跳过这一行起了头的 heredoc 的正文，到只有结束的那个词的一行为止。
    fn skip_heredocs(&mut self) {
        for (end, dash) in std::mem::take(&mut self.heredocs) {
            loop {
                let Some(rest) = self.chars.get(self.i..).filter(|r| !r.is_empty()) else {
                    return;
                };
                let len = rest.iter().position(|&c| c == '\n');
                let line: String = rest[..len.unwrap_or(rest.len())].iter().collect();
                self.i += len.map_or(rest.len(), |n| n + 1);
                let line = line.strip_suffix('\r').unwrap_or(&line);
                let line = if dash {
                    line.trim_start_matches('\t')
                } else {
                    line
                };
                if line == end {
                    break;
                }
            }
        }
    }

    /// 一条简单命令读完了：看它是调用、不改东西的那几样，还是别的。
    fn end(&mut self) {
        let words = std::mem::take(&mut self.words);
        let Some(first) = words.first() else {
            return;
        };
        if is_bin(first) && words.get(1).is_some_and(|w| w == "tool") {
            let name = words.get(2).map(String::as_str).unwrap_or_default();
            let query = name.is_empty()
                || name.starts_with('-')
                || matches!(name, "list" | "search" | "help")
                || words.iter().skip(3).any(|w| w == "--help" || w == "-h");
            if query {
                self.only = false;
            } else {
                self.calls += 1;
            }
            return;
        }
        let quiet = QUIET.contains(&first.as_str()) || (first == "cat" && words.len() == 1);
        if !quiet {
            self.only = false;
        }
    }
}

/// 这个词是不是 LiteMiyu 自己：`$LITEMIYU_BIN`、`${LITEMIYU_BIN}`，或者叫 `litemiyu` 的程序。
fn is_bin(word: &str) -> bool {
    let var = format!("${}", lm2_core::door::BIN);
    let braced = format!("${{{}}}", lm2_core::door::BIN);
    word == var || word == braced || word.rsplit('/').next() == Some("litemiyu")
}

#[cfg(test)]
mod tests;
