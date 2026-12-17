//! 给人看的补丁（CT-5）：全屏界面、shell 集成、`ask`、ACP 照补丁原文画「改了哪些文件、每个文件改了什么」，不读文件。读法和
//! [`super::apply`] 是同一个（[`super::parse`]），所以读得懂的、认作哪个文件，和真改的一样。

use super::parse::{self, Op};

/// 补丁动了的一个文件。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Touched<'a> {
    /// 补丁里写的路径（改名的是原来的路径）。
    pub path: &'a str,
    /// 怎么动的。
    pub what: Touch<'a>,
}

/// 一个文件怎么动的。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Touch<'a> {
    /// 新建：每一行（不带 `+`）。
    Added(Vec<&'a str>),
    /// 删掉（补丁里没有原来的内容）。
    Deleted,
    /// 改：改名到哪（没改名的是 `None`）、几块，每一块一行行照先后（不变的、删掉的、加上的）。
    Updated {
        to: Option<&'a str>,
        hunks: Vec<Vec<(Mark, &'a str)>>,
    },
}

/// 一块里的一行是什么。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Mark {
    /// 上下文，不变。
    Keep,
    /// 删掉的。
    Removed,
    /// 加上的。
    Added,
}

/// 读补丁原文；读不懂的是 `None`（同 [`super::apply`] 报错的那几种）。
pub fn touched(patch: &str) -> Option<Vec<Touched<'_>>> {
    let ops = parse::parse(patch).ok()?;
    Some(
        ops.into_iter()
            .map(|op| match op {
                Op::Add { path, lines } => Touched {
                    path,
                    what: Touch::Added(lines),
                },
                Op::Delete { path } => Touched {
                    path,
                    what: Touch::Deleted,
                },
                Op::Update { path, to, chunks } => Touched {
                    path,
                    what: Touch::Updated {
                        to,
                        hunks: chunks.iter().map(lines_of).collect(),
                    },
                },
            })
            .collect(),
    )
}

/// 一块照上下文行排回先后：两行上下文之间先是删掉的、再是加上的。
fn lines_of<'a>(chunk: &parse::Chunk<'a>) -> Vec<(Mark, &'a str)> {
    let mut out = Vec::with_capacity(chunk.old.len() + chunk.new.len());
    let (mut old, mut new) = (0, 0);
    let ends = chunk
        .keep
        .iter()
        .map(|&k| Some(k))
        .chain(std::iter::once(None));
    for end in ends {
        let (o, n) = end.unwrap_or((chunk.old.len(), chunk.new.len()));
        let removed = chunk.old.get(old..o).unwrap_or_default();
        let added = chunk.new.get(new..n).unwrap_or_default();
        out.extend(removed.iter().map(|l| (Mark::Removed, *l)));
        out.extend(added.iter().map(|l| (Mark::Added, *l)));
        if end.is_some() {
            if let Some(l) = chunk.old.get(o) {
                out.push((Mark::Keep, *l));
            }
            (old, new) = (o + 1, n + 1);
        }
    }
    out
}

#[cfg(test)]
mod tests;
