//! 第一遍：从头到尾读一遍旧日志，只记写新日志要提前知道的几样（[`Skeleton`]），不留内容：
//!
//! - 会话本身：造的时刻、目录、模型、父会话和它在那里的编号、fork 的分叉点、策略快照的哈希、是不是无功能的；
//! - `meta.json` 的几格：标题、最后的工作目录、最后的模型、开过几轮、最后一次动静、第一句话；
//! - 每一轮开头注入的事实（旧程序在那一句话后面另记几条 `context.injected`，新日志接在那一句话的 `context` 里），压完补的那几块；
//! - 撤回、恢复、退回排队的话各动了哪几条（[`crate::undo`]）；重做（撤回和重发的那句话同一个命令编号）；
//! - 后台命令、子代理派出去时的标题、子会话，派它的那一轮撤掉了没有。

use std::collections::{HashMap, HashSet};
use std::hash::{DefaultHasher, Hash, Hasher};
use std::path::Path;

use crate::json;
use crate::old::{self, Event, Problem, Tail};
use crate::undo::{History, Kind, Mini};

/// 一件派出去的任务（`tool.result` 的效果 `job.started`）。
#[derive(Clone, Debug, Default)]
pub struct Job {
    pub title: String,
    /// 子代理的子会话。
    pub session: String,
    /// 派它的那一条结果的序号。
    pub from: u64,
}

/// 回合当中（这一轮已经请求过以后）压完补的那几块（回合开头压完补的接在触发的那一句的 `context` 里）。
#[derive(Clone, Debug, Default)]
pub struct Refill {
    pub text: String,
}

#[derive(Debug, Default)]
pub struct Skeleton {
    pub tail: Tail,
    pub created_at: u64,
    pub created_cwd: String,
    pub created_model: String,
    pub parent: String,
    pub depth: u32,
    /// 它在父会话里的任务编号（`session.created` 的命令编号是 `<父会话>/<编号>`）。
    pub job: String,
    /// fork 的：父会话的会话编号、接着父会话日志的第几条为止。
    pub forked: Option<(String, u64)>,
    pub policy: String,
    pub no_tools: bool,
    pub title: String,
    pub cwd: String,
    pub model: String,
    pub turns: u64,
    pub updated: u64,
    pub preview: Option<String>,
    /// 触发一轮的那一条的序号 → 这一轮开头注入的事实。
    pub contexts: HashMap<u64, String>,
    /// 压缩那一条的序号 → 压完补的。
    pub refills: HashMap<u64, Refill>,
    /// 回合当中注入的「回复被截断」「写到了输出上限」两种（序号 → 种类）。
    pub cuts: HashMap<u64, String>,
    pub history: History,
    /// 不带回合编号的人的话的命令编号：同一个编号的撤回是重做。
    pub resent: HashSet<String>,
    pub jobs: HashMap<String, Job>,
    /// 回报、子代理留言里派它的那一轮这时已经撤掉了的（序号）。
    pub hidden: HashSet<u64>,
}

fn hash(text: &str) -> u64 {
    let mut h = DefaultHasher::new();
    text.hash(&mut h);
    h.finish().max(1)
}

/// 旧日志里一条事件的几块字接起来（`blocks` 里 `text` 那几块）。
pub fn words(body: &[u8]) -> String {
    let mut out = String::new();
    if let Some(blocks) = json::get(body, "blocks") {
        json::array(blocks, &mut |b| {
            if json::get_text(b, "type").as_deref() == Some("text")
                && let Some(t) = json::get_text(b, "text")
            {
                out.push_str(&t);
            }
        });
    }
    out
}

/// 读一遍会话目录 `dir`。
pub fn scan(dir: &Path) -> Result<Skeleton, Problem> {
    let mut sk = Skeleton::default();
    // 正在开头的那一轮和它的触发；这一轮压过没有（压完再注入的另记）。
    let mut opening: Option<(u64, u64)> = None;
    let mut refilling: Option<u64> = None;
    let tail = old::read(dir, &mut |e| {
        sk.updated = e.at;
        note(&mut sk, e, &mut opening, &mut refilling);
        Ok(())
    })?;
    sk.tail = tail;
    if sk.cwd.is_empty() {
        sk.cwd.clone_from(&sk.created_cwd);
    }
    if sk.model.is_empty() {
        sk.model.clone_from(&sk.created_model);
    }
    Ok(sk)
}

fn note(
    sk: &mut Skeleton,
    e: &Event<'_>,
    opening: &mut Option<(u64, u64)>,
    refilling: &mut Option<u64>,
) {
    let b = e.body;
    let mut mini = Mini {
        turn: e.turn,
        person: e.by.person(),
        cause: e.cause.as_deref().map_or(0, hash),
        ..Mini::default()
    };
    match e.kind.as_str() {
        "session.created" => created(sk, e),
        "message.user" => {
            mini.kind = Kind::User;
            if e.turn.is_none()
                && e.by.person()
                && let Some(c) = &e.cause
            {
                sk.resent.insert(c.clone());
            }
            if sk.preview.is_none() && e.by.person() {
                let said = words(b);
                if !said.trim().is_empty() {
                    sk.preview = Some(lm2_core::store::preview(&said));
                }
            }
            if e.by.kind == "session" {
                hide_if_undone(sk, e);
            }
        }
        "turn.started" => {
            mini.kind = Kind::Started;
            mini.trigger = json::get(b, "trigger").and_then(json::u64_of);
            sk.turns += 1;
            if let Some(cwd) = json::get_text(b, "cwd") {
                sk.cwd = cwd;
            }
            *opening = e.turn.zip(mini.trigger);
            *refilling = None;
        }
        "context.injected" => injected(sk, e, *opening, *refilling),
        "context.compacted" => {
            *refilling = Some(e.seq);
        }
        "message.assistant" => {
            mini.kind = Kind::Reply;
            mini.seen = json::get(b, "seen").and_then(json::u64_of);
            *opening = None;
            *refilling = None;
        }
        "model.called" => {
            mini.kind = Kind::Called;
            let paused = json::get(b, "error")
                .and_then(|er| json::get_text(er, "class"))
                .is_some_and(|c| c == "compaction_paused");
            mini.seen = (!paused)
                .then(|| json::get(b, "seen").and_then(json::u64_of))
                .flatten();
            // 摘要、起标题、回顾这些辅助请求不算这一轮请求过（旧程序 `render.rs`）。
            let aside = json::get(b, "purpose").is_some() || json::get(b, "compaction").is_some();
            if !aside && e.turn.is_some() {
                *opening = None;
                *refilling = None;
            }
        }
        "turn.ended" => {
            mini.kind = Kind::Ended;
            *opening = None;
            *refilling = None;
        }
        "turn.reverted" => {
            let turns = numbers(b, "turns");
            sk.history.revert(e.seq, &turns);
        }
        "turn.unreverted" => sk.history.unrevert(e.seq),
        "message.withdrawn" => {
            let messages = numbers(b, "messages");
            sk.history.withdraw(e.seq, &messages);
        }
        "tool.result" => dispatched(sk, e),
        "job.reported" | "job.lines" | "child.reported" | "peer.idle" => {
            mini.kind = Kind::Report;
            hide_if_undone(sk, e);
        }
        "session.meta_changed" => {
            if let Some(t) = json::get_text(b, "title") {
                sk.title = t;
            }
        }
        "session.workspace_changed" => {
            if let Some(cwd) = json::get_text(b, "cwd") {
                sk.cwd = cwd;
            }
        }
        "session.policy_changed" => {
            if let Some(m) = json::get_text(b, "model") {
                sk.model = m;
            }
        }
        _ => {}
    }
    sk.history.note(e.seq, mini);
}

fn created(sk: &mut Skeleton, e: &Event<'_>) {
    let b = e.body;
    sk.created_at = e.at;
    sk.created_cwd = json::get_text(b, "cwd").unwrap_or_else(|| "~".to_owned());
    sk.created_model = json::get_text(b, "model").unwrap_or_default();
    sk.parent = json::get_text(b, "parent").unwrap_or_default();
    sk.depth = json::get(b, "depth")
        .and_then(json::u64_of)
        .map_or(0, |d| d as u32);
    sk.policy = json::get_text(b, "policy").unwrap_or_default();
    sk.no_tools = json::get(b, "no_tools").is_some_and(json::yes);
    if !sk.parent.is_empty()
        && let Some(cause) = &e.cause
        && let Some(rest) = cause.strip_prefix(&format!("{}/", sk.parent))
    {
        sk.job = rest.split('/').next().unwrap_or_default().to_owned();
    }
    if let Some(f) = json::get(b, "forked") {
        let from = json::get_text(f, "from").unwrap_or_default();
        let upto = json::get(f, "upto").and_then(json::u64_of).unwrap_or(0);
        sk.forked = Some((from, upto));
    }
}

fn injected(sk: &mut Skeleton, e: &Event<'_>, opening: Option<(u64, u64)>, refilling: Option<u64>) {
    let kind = json::get_text(e.body, "kind").unwrap_or_default();
    let Some(text) = json::get_text(e.body, "text") else {
        return;
    };
    if kind == "reply_cut" || kind == "output_limit" {
        sk.cuts.insert(e.seq, kind);
        return;
    }
    let trigger = opening.filter(|(t, _)| e.turn == Some(*t)).map(|(_, s)| s);
    // 这一轮还没回答过（回合开头压的）：压完再注入的照旧程序也和触发的那一句放在一起，照注入的先后接在它的 `context` 里。
    if let Some(trigger) = trigger {
        sk.contexts.entry(trigger).or_default().push_str(&text);
        return;
    }
    if let Some(at) = refilling {
        sk.refills.entry(at).or_default().text.push_str(&text);
    }
}

/// 派出去的任务：`tool.result` 的效果里的 `job.started`。
fn dispatched(sk: &mut Skeleton, e: &Event<'_>) {
    let Some(effects) = json::get(e.body, "effects") else {
        return;
    };
    json::array(effects, &mut |fx| {
        if json::get_text(fx, "kind").as_deref() != Some("job.started") {
            return;
        }
        let Some(id) = json::get_text(fx, "job") else {
            return;
        };
        sk.jobs.insert(
            id,
            Job {
                title: json::get_text(fx, "title").unwrap_or_default(),
                session: json::get_text(fx, "session").unwrap_or_default(),
                from: e.seq,
            },
        );
    });
}

/// 回报、子代理的留言：派它的那一条结果这时不在有效历史里了的，记成不进请求的。
fn hide_if_undone(sk: &mut Skeleton, e: &Event<'_>) {
    let job = json::get_text(e.body, "job").or_else(|| {
        // 子代理的留言：`by` 是它的子会话。
        let session = &e.by.id;
        sk.jobs
            .iter()
            .find(|(_, j)| !session.is_empty() && &j.session == session)
            .map(|(id, _)| id.clone())
    });
    if let Some(job) = job.and_then(|id| sk.jobs.get(&id))
        && !sk.history.present(job.from)
    {
        sk.hidden.insert(e.seq);
    }
}

fn numbers(body: &[u8], key: &str) -> Vec<u64> {
    let mut out = Vec::new();
    if let Some(list) = json::get(body, key) {
        json::array(list, &mut |v| out.extend(json::u64_of(v)));
    }
    out
}
