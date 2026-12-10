//! 子代理状态行的树（TR-1，2026-12-06 项目主人：「当我切换到一个有子代理的子代理会话，应该以 tree 形式显示子代理的子代理」
//! 「这种 tree 是可以无限嵌套的」）：主会话派的一层在最上面，每个子代理下面接着它自己派的，一层层往下，不假定最多几层。
//!
//! 列哪些：在跑的；正在看的那个和它往上的各辈（报完了也留着）；下面还有列着的孩子的。别的（报完了、歇下了、被停掉的，又不在
//! 这条路上）不列。照开始的先后，深度优先压平成一列：画的、焦点、点哪一行都照这一列。
//!
//! 收放（TR-2，2026-12-06 项目主人：「是切到有（+N）的那个会话才会显示树啊」）：主会话派的那一层总列着；往下只展开从主会话
//! 到正在看的那个这一路——路上的各辈、正在看的那个，它们的孩子列在底下；不在这一路上的收着，不列孩子，只在名字后面写「（+N）」
//! （[`Branch::folded`]）。停在主会话时就只有一层。收着的孩子不占行，焦点、点击都到不了，要进去先切进它的父亲。

use super::{Job, Jobs};

/// 树里的一行。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Branch<'a> {
    pub job: &'a Job,
    /// 第几层：主会话派的是 1。
    pub depth: usize,
    /// 从第 2 层到它父亲那一层，每一层的那个祖先下面还有没有弟弟（有的那一列往下画 `│`）。
    pub guides: Vec<bool>,
    /// 它是父亲列着的孩子里最后一个（连线画 `└`，不是的画 `├`）。
    pub last: bool,
    /// 收着的（TR-2）：它直接派的、还在跑的有几个（名字后面写「（+N）」）；展开的、没有的是 0。数法同 Miyu
    /// `Talk::nested_agents`：只数它直接派的、在跑的子代理，不算后台命令、不往下数孙辈；报完了又被叫醒的照在跑数
    /// （[`Jobs::running`]）。它直接派的报完了、自己下面还有在跑的（实际出不来：报完之前要等自己派的都报完）也数上，不然
    /// 这一行看不出下面还有东西。
    pub folded: usize,
}

/// 防着日志里出了环（孩子的会话又是祖先的）一直往下走：再深的不列。
const DEEPEST: usize = 64;

impl Jobs {
    /// 照树压平的一列（[`Branch`]）。`viewing` 是正在看的会话。
    pub fn tree(&self, viewing: Option<&str>) -> Vec<Branch<'_>> {
        let every: Vec<&Job> = self
            .all
            .iter()
            .filter(|job| job.agent)
            .chain(self.nested.iter())
            .collect();
        // 正在看的那个和它往上的各辈。
        let mut path: Vec<&str> = Vec::new();
        let mut at = viewing.and_then(|v| every.iter().find(|j| j.session.as_deref() == Some(v)));
        while let Some(job) = at {
            if path.len() > DEEPEST || path.contains(&job.id.as_str()) {
                break;
            }
            path.push(job.id.as_str());
            at = job
                .parent
                .as_deref()
                .and_then(|p| every.iter().find(|j| j.session.as_deref() == Some(p)));
        }
        let mut out = Vec::new();
        let mut guides = Vec::new();
        grow(&every, &path, None, 1, &mut guides, &mut out);
        out
    }
}

/// `parent`（会话；主会话是 `None`）的孩子里列着的，接着各自的孩子，一个个排进 `out`。
fn grow<'a>(
    every: &[&'a Job],
    path: &[&str],
    parent: Option<&str>,
    depth: usize,
    guides: &mut Vec<bool>,
    out: &mut Vec<Branch<'a>>,
) {
    if depth > DEEPEST {
        return;
    }
    let kids: Vec<&Job> = every
        .iter()
        .copied()
        .filter(|job| job.parent.as_deref() == parent && kept(every, path, job, depth))
        .collect();
    for (i, job) in kids.iter().enumerate() {
        let last = i + 1 == kids.len();
        let open = path.contains(&job.id.as_str());
        let folded = match (open, job.session.as_deref()) {
            (false, Some(session)) => every
                .iter()
                .filter(|kid| {
                    kid.parent.as_deref() == Some(session) && kept(every, &[], kid, depth + 1)
                })
                .count(),
            _ => 0,
        };
        out.push(Branch {
            job,
            depth,
            guides: guides.clone(),
            last,
            folded,
        });
        // 收着的不往下列（TR-2）。
        if !open {
            continue;
        }
        if let Some(session) = job.session.as_deref() {
            // 第 1 层前面没有线：它的孩子从第 2 层起才记要不要往下画 `│`。
            if depth > 1 {
                guides.push(!last);
            }
            grow(every, path, Some(session), depth + 1, guides, out);
            if depth > 1 {
                guides.pop();
            }
        }
    }
}

/// 列不列：在跑的、在正在看的那条路上的、下面有列着的孩子的。
fn kept(every: &[&Job], path: &[&str], job: &Job, depth: usize) -> bool {
    if job.ended.is_none() || path.contains(&job.id.as_str()) {
        return true;
    }
    if depth > DEEPEST {
        return false;
    }
    let Some(session) = job.session.as_deref() else {
        return false;
    };
    every
        .iter()
        .filter(|kid| kid.parent.as_deref() == Some(session))
        .any(|kid| kept(every, path, kid, depth + 1))
}

#[cfg(test)]
mod tests;
