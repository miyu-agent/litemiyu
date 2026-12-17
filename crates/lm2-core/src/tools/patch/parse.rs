//! 读补丁（CT-2）：照 OpenAI Codex `codex-rs/apply-patch` 的 `streaming_parser.rs`（2026-12-14 的 main，`52c27627`）逐分支写：
//!
//! - 整份去掉两头的空白；第一行、最后一行去掉两头空白后是 `*** Begin Patch`、`*** End Patch`。不是的，整份包在
//!   `<<EOF`、`<<'EOF'`、`<<"EOF"` 和以 `EOF` 结尾的一行里的，去掉这层再看（Codex 的宽松模式）。
//! - 文件头照去掉两头空白的行认：`*** Add File: `、`*** Delete File: `、`*** Update File: `；`*** Move to: ` 只能紧跟在
//!   `*** Update File:` 后面。新文件的每一行以 `+` 开头。
//! - 改文件的几块：`@@` 单独一行开始新的一块，`@@ <文字>` 的另带一行定位行；第一块可以不写 `@@`。块里一行以 ` ` 开头的是上下文，
//!   `-` 是删的，`+` 是加的，空行算一行空的上下文；`*** End of File` 标这一块落在文件末尾。
//!
//! 行尾的 `\r` 去掉（同 Codex）。几行都借着补丁原文，不另抄。

/// 补丁里的一件事。
#[derive(Debug, PartialEq, Eq)]
pub(super) enum Op<'a> {
    /// 新建（已经在了的整个盖掉，同 Codex）：路径和每一行（不带 `+`）。
    Add { path: &'a str, lines: Vec<&'a str> },
    /// 删掉。
    Delete { path: &'a str },
    /// 改：路径、改名到哪、几块。
    Update {
        path: &'a str,
        to: Option<&'a str>,
        chunks: Vec<Chunk<'a>>,
    },
}

/// 改文件的一块。
#[derive(Debug, Default, PartialEq, Eq)]
pub(super) struct Chunk<'a> {
    /// `@@ <文字>` 的定位行。
    pub(super) context: Option<&'a str>,
    /// 旧的几行（上下文和删的）。
    pub(super) old: Vec<&'a str>,
    /// 新的几行（上下文和加的）。
    pub(super) new: Vec<&'a str>,
    /// 每一行上下文在 `old`、`new` 里各是第几行（同 Codex 的 `context_line_indices`：照它拆段，上下文行原文不动）。
    pub(super) keep: Vec<(usize, usize)>,
    /// `*** End of File`：这一块落在文件末尾。
    pub(super) eof: bool,
}

/// 读不懂：哪一种、补丁的第几行（从 1 数起，没有的是 0）、那一行的原文（去掉两头空白的）。
#[derive(Debug, PartialEq, Eq)]
pub(super) struct Bad<'a> {
    pub(super) why: Why,
    pub(super) line: usize,
    pub(super) text: &'a str,
}

/// 读不懂的几种。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Why {
    /// 第一行不是 `*** Begin Patch`。
    Begin,
    /// 最后一行不是 `*** End Patch`。
    End,
    /// 该是文件头的地方不是。
    Header,
    /// 新文件里有一行不以 `+` 开头。
    AddLine,
    /// 改文件的块里有一行不以 ` `、`-`、`+` 开头。
    HunkLine,
    /// `*** Update File:` 后面一块都没有。
    UpdateEmpty,
    /// 一块里一行都没有。
    HunkEmpty,
}

const BEGIN: &str = "*** Begin Patch";
const END: &str = "*** End Patch";
const ADD: &str = "*** Add File: ";
const DELETE: &str = "*** Delete File: ";
const UPDATE: &str = "*** Update File: ";
const MOVE: &str = "*** Move to: ";
const EOF: &str = "*** End of File";
const AT: &str = "@@";
const AT_TEXT: &str = "@@ ";

/// 读整份补丁。
pub(super) fn parse(patch: &str) -> Result<Vec<Op<'_>>, Bad<'_>> {
    let all: Vec<&str> = patch.trim().lines().collect();
    let (lines, skip) = match bounded(&all) {
        Ok(()) => (&all[..], 0),
        Err(bad) => match all.as_slice() {
            [first, .., last]
                if matches!(*first, "<<EOF" | "<<'EOF'" | "<<\"EOF\"")
                    && last.ends_with("EOF")
                    && all.len() >= 4 =>
            {
                let inner = &all[1..all.len() - 1];
                bounded(inner).map_err(|b| Bad {
                    line: b.line + 1,
                    ..b
                })?;
                (inner, 1)
            }
            _ => return Err(bad),
        },
    };
    let mut ops: Vec<Op<'_>> = Vec::new();
    // 读到的 `*** Update File:` 在第几行（报「一块都没有」用）。
    let mut update_at = 0;
    for (i, raw) in lines.iter().enumerate().skip(1) {
        let number = i + 1 + skip;
        let line = raw.strip_suffix('\r').unwrap_or(raw);
        let trimmed = line.trim();
        let bad = |why| Bad {
            why,
            line: number,
            text: trimmed,
        };
        // 改文件的块里照去掉行尾空白的认文件头（同 Codex：行首的空格是上下文的记号）。
        let head = match ops.last() {
            Some(Op::Update { .. }) => line.trim_end(),
            _ => trimmed,
        };
        let header = header_of(head);
        if header.is_some() || head == END {
            finish_update(ops.last(), update_at, number, head)?;
        }
        if head == END {
            // 结尾后面只许有空行（同 Codex）。
            if let Some(extra) = lines[i + 1..].iter().position(|l| !l.trim().is_empty()) {
                return Err(Bad {
                    why: Why::End,
                    line: number + 1 + extra,
                    text: lines[i + 1 + extra].trim(),
                });
            }
            return Ok(ops);
        }
        if let Some(op) = header {
            if matches!(op, Op::Update { .. }) {
                update_at = number;
            }
            ops.push(op);
            continue;
        }
        match ops.last_mut() {
            None | Some(Op::Delete { .. }) => return Err(bad(Why::Header)),
            Some(Op::Add { lines, .. }) => match line.strip_prefix('+') {
                Some(added) => lines.push(added),
                None => return Err(bad(Why::AddLine)),
            },
            Some(Op::Update { to, chunks, .. }) => {
                update_line(line, to, chunks).map_err(bad)?;
            }
        }
    }
    Err(Bad {
        why: Why::End,
        line: 0,
        text: "",
    })
}

/// 第一行、最后一行去掉两头空白后是开头、结尾（Codex 的 `check_patch_boundaries_strict`）。
fn bounded<'a>(lines: &[&'a str]) -> Result<(), Bad<'a>> {
    let first = lines.first().map(|l| l.trim());
    let last = lines.last().map(|l| l.trim());
    match (first, last) {
        (Some(BEGIN), Some(END)) if lines.len() >= 2 => Ok(()),
        (Some(first), _) if first != BEGIN => Err(Bad {
            why: Why::Begin,
            line: 1,
            text: first,
        }),
        (None, _) => Err(Bad {
            why: Why::Begin,
            line: 1,
            text: "",
        }),
        _ => Err(Bad {
            why: Why::End,
            line: lines.len(),
            text: last.unwrap_or_default(),
        }),
    }
}

/// 文件头：去掉两头空白的一行是 `*** Add File:` 这几种的，交回新的一件事。
fn header_of(trimmed: &str) -> Option<Op<'_>> {
    if let Some(path) = trimmed.strip_prefix(ADD) {
        return Some(Op::Add {
            path,
            lines: Vec::new(),
        });
    }
    if let Some(path) = trimmed.strip_prefix(DELETE) {
        return Some(Op::Delete { path });
    }
    trimmed.strip_prefix(UPDATE).map(|path| Op::Update {
        path,
        to: None,
        chunks: Vec::new(),
    })
}

/// 下一个文件头、结尾以前，上一件改文件的要有块、最后一块要有行（Codex 的 `ensure_update_hunk_is_not_empty`）。
fn finish_update<'a>(
    last: Option<&Op<'_>>,
    update_at: usize,
    number: usize,
    trimmed: &'a str,
) -> Result<(), Bad<'a>> {
    let Some(Op::Update { chunks, .. }) = last else {
        return Ok(());
    };
    let (why, line) = match chunks.last() {
        None => (Why::UpdateEmpty, update_at),
        Some(c) if c.old.is_empty() && c.new.is_empty() => match trimmed == END {
            true => (Why::HunkEmpty, number),
            false => (Why::HunkLine, number),
        },
        Some(_) => return Ok(()),
    };
    Err(Bad {
        why,
        line,
        text: trimmed,
    })
}

/// 改文件的块里的一行（Codex `process_line` 的 `UpdateFile` 那一支）。
fn update_line<'a>(
    line: &'a str,
    to: &mut Option<&'a str>,
    chunks: &mut Vec<Chunk<'a>>,
) -> Result<(), Why> {
    let head = line.trim_end();
    let empty = |c: &Chunk<'_>| c.old.is_empty() && c.new.is_empty();
    if chunks.last().is_some_and(|c| c.eof) {
        if head.is_empty() {
            return Ok(());
        }
        if head != AT && !head.starts_with(AT_TEXT) {
            return Err(Why::HunkLine);
        }
    }
    if chunks.is_empty()
        && to.is_none()
        && let Some(dest) = head.strip_prefix(MOVE)
    {
        *to = Some(dest);
        return Ok(());
    }
    if head == AT || head.starts_with(AT_TEXT) {
        if chunks.last().is_some_and(empty) {
            return Err(Why::HunkLine);
        }
        chunks.push(Chunk {
            context: head.strip_prefix(AT_TEXT),
            ..Chunk::default()
        });
        return Ok(());
    }
    if head == EOF {
        match chunks.last_mut() {
            Some(c) if !empty(c) => c.eof = true,
            _ => return Err(Why::HunkEmpty),
        }
        return Ok(());
    }
    let (kind, rest) = match line.chars().next() {
        None => (' ', ""),
        Some(c @ (' ' | '+' | '-')) => (c, &line[1..]),
        Some(_) => return Err(Why::HunkLine),
    };
    if chunks.is_empty() {
        chunks.push(Chunk::default());
    }
    let Some(chunk) = chunks.last_mut() else {
        return Err(Why::HunkLine);
    };
    match kind {
        ' ' => {
            chunk.keep.push((chunk.old.len(), chunk.new.len()));
            chunk.old.push(rest);
            chunk.new.push(rest);
        }
        '+' => chunk.new.push(rest),
        _ => chunk.old.push(rest),
    }
    Ok(())
}

#[cfg(test)]
#[path = "parse_tests.rs"]
mod tests;
