//! 子代理（阶段 3 P1，照 litemiyu `02f0b081` 的 `lm-engine/src/session/agents.rs`、`agents/spawner.rs`、`basesystem/subagent.rs`、
//! `session/report.rs`，内核 `kernel/session/report.rs`、`policy/steps.rs`、`policy/jobs.rs`）：她用 `subagent` 派一个子会话去做
//! 一件事，子会话一个一条会话线程（第四节第 1 条），做完向上回报。
//!
//! - 派（[`prepare`]）：领编号（同后台命令的一串，[`crate::jobs::Jobs::reserve`]）、建子会话（`meta.json` 记父会话、编号、第几层，
//!   [`crate::store::create_child`]）、备好连供应商要的（同一个模型；普通的系统提示末尾接 `subagent-venue.txt`、工具里去掉问人、
//!   定时、列会话这几件，到了深度上限的再去掉 `subagent`；fork 的照父会话一字不变；思考强度同一个模型的跟父会话派的那一刻
//!   在用的那一档，换了模型的照那个模型的默认，记进它的日志，CT-9i）、写好交代（父会话发来的一句话，原样不包；fork
//!   的前面接 `fork-directive.txt`，再前面是那一步每个调用的占位结果）。跑起来由会话那一头办（全屏界面的会话线程、`ask` 和 ACP
//!   的 [`runner`]），它们实现 [`Spawn`] 交进会话（[`crate::store::Session::set_agents`]）。
//! - 回报（[`Duty`]）：父会话发来的话进了日志就欠一份；闲下来、自己派的都报完了、最近那一轮不是被打断的，就把那一轮最后说的话
//!   （超过 3 万个字的留头尾）交给父会话的任务表（[`crate::jobs::Jobs::agent_reported`]）。
//! - 一轮最多请求几次：普通的 800、fork 的 500（[`SUBAGENT_STEPS`]、[`FORK_STEPS`]）。
//!
//! 和旧程序不一样的：子会话的回答不另经会话表转一道，由跑它的那一头直接交给父会话的任务表；父会话重开时不叫起还没回报的子会话
//! （它们跟着父会话停下时记了一条 `aborted`，`jobs/manage.rs` 的 `close`）。

mod duty;
pub mod runner;
pub mod wakeup;

pub use duty::Duty;

use std::path::{Path, PathBuf};
use std::sync::Arc;

use crate::jobs::Jobs;
use crate::record;
use crate::setup::{Model, Paths};
use crate::store::{self, Lineage, Log, Session};
use crate::turn::Conn;

macro_rules! job_text {
    ($path:literal) => {
        include_str!(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../resources/core/jobs/",
            $path
        ))
    };
}

/// 派生的深度上限：主会话是第 0 层，子代理第 1 层，一层层往下到第 4 层（DP-1，2026-12-06 项目主人定「五层」：连主会话一共五层；
/// 原来同旧程序 `policy/jobs.rs` 的 2，到孙代理为止）。到了上限的会话工具里没有 `subagent`（[`as_child`]）；fork 的照父会话的
/// 工具，到了上限再派照「派不出去」回（[`prepare`]）。
pub const DEPTH: u32 = 4;
/// 普通子代理一轮最多请求几次模型（同旧程序 `policy/steps.rs`）。
pub const SUBAGENT_STEPS: u32 = 800;
/// fork 子代理一轮最多请求几次模型。
pub const FORK_STEPS: u32 = 500;
/// 回报的正文最多几个字（同旧程序 `REPORT_CHARS`）：多了留头尾各一半。
pub const REPORT_CHARS: usize = 30_000;

/// 子会话的工具里去掉的几件（同发行版：列会话；fork 的照父会话不去。原来还有问人的 `ask_user`，CT-3b 删了；定时的
/// `schedule_wakeup` CT-3a 去掉过，CT-4c 又给了，2026-12-14 项目主人定）。
const NOT_FOR_CHILDREN: [&str; 1] = ["sessions"];

/// 她要派的：短标题、整段交代、是不是 fork、用模型分级的哪一档（`model`，MP-1：没写的用父会话的模型；fork 的照父会话，
/// 不看它）。
pub struct Order<'a> {
    pub description: &'a str,
    pub prompt: &'a str,
    pub fork: bool,
    pub model: Option<&'static str>,
    /// 派的那一刻父会话实际在用的思考强度（[`crate::turn::Conn::effort`]，CT-9i）：同一个模型的子代理、fork 跟它。
    pub effort: Option<&'a str>,
}

/// 派不出去。
#[derive(Debug)]
pub enum NotSpawned {
    /// 建不了会话、到了深度上限、会话在停下、点名的那一档的模型用不上。
    Failed,
    /// 点名的那一档没填模型（`agent/no-tier-model.txt`）：哪一档、这时填了模型的几档（CT-5d，报错里列出来）。
    Unset(&'static str, Vec<&'static str>),
}

/// 派出去了：任务编号、子会话。
pub struct Spawned {
    pub job: String,
    pub session: String,
}

/// 派子代理的那一头：会话那一头（全屏界面、`ask`、ACP）照这个会话备好，交进会话（[`Session::set_agents`]）。
pub trait Spawn: Send + Sync {
    /// 照第 `call` 次调用派一个：交回任务编号、子会话。
    ///
    /// # Errors
    ///
    /// 派不出去的：[`NotSpawned`]。
    fn spawn(&self, order: &Order<'_>, call: &str) -> Result<Spawned, NotSpawned>;

    /// 这个会话是 fork 出来的：再 fork 的照 `agent/no-fork.txt` 拒。
    fn forked(&self) -> bool;
}

/// 派子代理要的父会话的几样：会话那一头开会话时照它备好（[`Parent::of`]）。
#[derive(Clone)]
pub struct Parent {
    pub paths: Paths,
    pub model: Model,
    /// 父会话的编号、日志、任务表、第几层、是不是 fork 出来的。
    pub session: String,
    pub log: Arc<Log>,
    pub jobs: Arc<Jobs>,
    pub depth: u32,
    pub forked: bool,
    /// 这一轮的工作目录（子会话在它里面干活）。
    pub cwd: PathBuf,
    /// 父会话的预设（阶段 3 P7）：子会话照它（同旧程序「子会话照主会话记下的那一份」）。
    pub preset: crate::presets::Chosen,
}

impl Parent {
    /// 照开好的会话 `s`（任务表已经交进去了）备一份。
    pub fn of(s: &Session, paths: &Paths, model: &Model, cwd: &Path) -> Option<Parent> {
        Some(Parent {
            paths: paths.clone(),
            model: model.clone(),
            session: s.meta.id.clone(),
            log: Arc::clone(s.log()),
            jobs: Arc::clone(s.jobs()?),
            depth: s.meta.depth,
            forked: s.meta.fork.is_some(),
            cwd: cwd.to_path_buf(),
            preset: s.meta.preset.clone(),
        })
    }
}

/// 派好了、还没跑起来的子会话。
pub struct Prepared {
    pub session: Session,
    pub conn: Conn,
    pub job: String,
    pub fork: bool,
    /// 交代那一句落在日志的第几行（从 1 数）、交代的字（全屏界面照它画「从主会话收到消息」）。
    pub first: u64,
    pub text: String,
    /// 它一轮最多请求几次。
    pub steps: u32,
    pub cwd: PathBuf,
    /// 它用的模型：照点名的那一档取的（MP-1），没点名的、fork 的同父会话。
    pub model: Model,
}

/// 照父会话 `parent` 派一个：领编号、建子会话、写好交代。跑起来、登记进父会话的任务表由调的一方办
/// （[`crate::jobs::Jobs::add_agent`]）。
///
/// # Errors
///
/// 到了深度上限、父会话在停下、建不了会话、写不进去、点名的那一档的模型用不上：[`NotSpawned::Failed`]；点名的那一档没填模型：
/// [`NotSpawned::Unset`]。
pub fn prepare(parent: &Parent, order: &Order<'_>, call: &str) -> Result<Prepared, NotSpawned> {
    if parent.depth + 1 > DEPTH {
        return Err(NotSpawned::Failed);
    }
    let model = match order.model.filter(|_| !order.fork) {
        Some(tier) => tiered(&parent.paths, tier)?,
        None => parent.model.clone(),
    };
    let job = parent.jobs.reserve().ok_or(NotSpawned::Failed)?;
    let id = store::session_id();
    let mut conn = Conn::new(&parent.paths, &model).map_err(|_| NotSpawned::Failed)?;
    // 思考强度（CT-9i，2026-12-14 项目主人定）：同一个模型的（没点名另一档的、fork 的、点名的那一档就是这个模型的）跟父会话派的
    // 那一刻实际在用的那一档；换了模型的照那个模型在配置里的默认，没有的不带。定下的那一档当作它自己定的，记进它的日志（下面），
    // 重开、歇下再叫起来照它，父会话后来再换也不跟着变。
    let effort = match model.reference() == parent.model.reference() {
        true => order.effort.map(str::to_owned),
        false => conn.effort().map(str::to_owned),
    };
    if effort.is_some() {
        conn.set_effort(effort.clone());
    }
    let base = match order.fork {
        true => Some(
            fork_point(&parent.log, crate::door::Door::outer_of(call)).ok_or(NotSpawned::Failed)?,
        ),
        false => None,
    };
    let lineage = Lineage {
        parent: parent.session.clone(),
        job: job.clone(),
        depth: parent.depth + 1,
        fork: base.as_ref().map(|(lines, _)| *lines as u64),
    };
    let mut session = store::create_child(
        &parent.paths.data,
        (&id, &parent.cwd, &conn.reference),
        lineage,
    )
    .map_err(|_| NotSpawned::Failed)?;
    if parent.preset != crate::presets::Chosen::Full {
        conn.set_preset(parent.preset.clone());
        session.meta.preset = parent.preset.clone();
        session.save_meta().map_err(|_| NotSpawned::Failed)?;
    }
    match order.fork {
        false => as_child(&mut conn, parent.depth + 1),
        true => as_fork(&mut conn),
    }
    // fork：那一步每个调用先写一条占位的结果（同旧程序 `open/fork.rs`），交代前面接外壳。
    if let Some((_, calls)) = &base {
        let placeholder = include_str!("../../../resources/core/tool-results/forked.txt");
        for (id, name) in calls {
            let line = record::tool_said(id, name, true, placeholder, None, false);
            session.append(&line).map_err(|_| NotSpawned::Failed)?;
        }
    }
    // 它用的那一档记一条（同 `/effort` 换了的那一行，界面、ACP 照它写、重开照它还原）；不带的不记。
    if let Some(level) = effort.as_deref() {
        session
            .append(&record::effort(Some(level)))
            .map_err(|_| NotSpawned::Failed)?;
    }
    let text = match order.fork {
        true => format!(
            "{}\n\n{}",
            job_text!("fork-directive.txt").trim_end(),
            order.prompt
        ),
        false => order.prompt.to_owned(),
    };
    let context = crate::prompt::facts(
        session.log(),
        &crate::prompt::Identity {
            cwd: &parent.cwd,
            session: &id,
            provider: &conn.provider_shown,
            model: &model.name,
            effort: conn.effort(),
            paths: &parent.paths,
            model_after: false,
            preset: conn.preset(),
            venue: conn.venue(),
            mcp: None,
        },
    );
    let line = record::user_from(&text, context.as_deref(), &parent.session, None);
    session.append(&line).map_err(|_| NotSpawned::Failed)?;
    let first = session.len() as u64;
    Ok(Prepared {
        session,
        conn,
        job,
        fork: order.fork,
        first,
        text,
        steps: if order.fork {
            FORK_STEPS
        } else {
            SUBAGENT_STEPS
        },
        cwd: parent.cwd.clone(),
        model,
    })
}

/// 这时配置里填了模型的几档（照 [`crate::setup::TIERS`] 的先后），和每档填的模型名（`供应商/模型` 的后一段；CT-5d：`tool agent
/// --help` 的 `model` 参数、没填的那一档的报错照它现场写）。读不了配置的当一档都没填。
pub fn tiers(paths: &Paths) -> Vec<(&'static str, String)> {
    let Ok(Some(doc)) = crate::setup::config(paths) else {
        return Vec::new();
    };
    crate::setup::TIERS
        .iter()
        .filter_map(|&tier| {
            let filled = crate::setup::tier_model(&doc, tier)?;
            let name = filled.split_once('/').map_or(filled, |(_, n)| n);
            Some((tier, name.to_owned()))
        })
        .collect()
}

fn filled_tiers(paths: &Paths) -> Vec<&'static str> {
    tiers(paths).into_iter().map(|(t, _)| t).collect()
}

/// 点名的那一档（`model` 参数，MP-1）这时填的模型：没填的是 [`NotSpawned::Unset`]；填了却用不上的（那一家没了、推不出地址、
/// key 取不到）当场照派不出去报，不起一个发不了请求的子会话。
fn tiered(paths: &Paths, tier: &'static str) -> Result<Model, NotSpawned> {
    let model =
        crate::setup::model(paths, Some(&format!("@{tier}"))).map_err(|_| NotSpawned::Failed)?;
    if model.provider.is_empty() {
        return Err(NotSpawned::Unset(tier, filled_tiers(paths)));
    }
    match model.unusable {
        Some(_) => Err(NotSpawned::Failed),
        None => Ok(model),
    }
}

/// fork 的子代理的连供应商要的：照父会话一字不变（照编号重开时也这样备）。CT-3a 去掉过定时，CT-4c（2026-12-14 项目主人改主意）
/// 又给了：子代理包括 fork 都有 `schedule_wakeup`，fork 的请求的工具和父会话又一样、缓存共用。
pub fn as_fork(_conn: &mut Conn) {}

/// 照编号重开的子会话（`meta.json` 记着父会话的）照它是普通的还是 fork 的备好（[`as_child`]、[`as_fork`]）；主会话什么都不做。
pub fn as_kid(conn: &mut Conn, meta: &crate::store::Meta) {
    match (meta.parent.is_empty(), meta.fork.is_none()) {
        (true, _) => {}
        (false, true) => as_child(conn, meta.depth),
        (false, false) => as_fork(conn),
    }
}

/// 普通子代理（第 `depth` 层）的连供应商要的：系统提示接上 `subagent-venue.txt`，工具里去掉列会话，到了深度上限的
/// 再去掉 `subagent`（照编号重开子会话时也这样备，`-s`）。fork 的不调它（[`as_fork`]）。
pub fn as_child(conn: &mut Conn, depth: u32) {
    let mut dropped: Vec<&str> = NOT_FOR_CHILDREN.to_vec();
    if depth >= DEPTH {
        dropped.push("subagent");
    }
    conn.as_child(job_text!("subagent-venue.txt").trim_end(), &dropped);
}

/// 照编号重开的子会话一轮最多请求几次（`meta.json` 记着是不是 fork）；主会话不限。
pub fn steps_of(meta: &crate::store::Meta) -> Option<u32> {
    match (meta.parent.is_empty(), meta.fork) {
        (true, _) => None,
        (false, Some(_)) => Some(FORK_STEPS),
        (false, None) => Some(SUBAGENT_STEPS),
    }
}

/// 子会话里人直接说的话交给模型的那一块（同旧程序 `assemble/jobs.rs` 的 `message`，施工 PM-1）：包一层 `<user-message>`，原话
/// 原样不转义，只中和提前写出的收尾。
pub fn person_said(text: &str) -> String {
    let close = job_text!("user-message-close.txt");
    let mut out = job_text!("user-message-open.txt").to_owned();
    out.push_str(&crate::bang::defuse(text, close));
    if !out.ends_with('\n') {
        out.push('\n');
    }
    out.push_str(close);
    out
}

/// fork 的分叉点（同旧程序：派它的那次调用所在的回答）：那条回答之后的那一行，和那条回答里每一次调用的编号、名字。原生派的是
/// 日志里最后一条回答；经命令 `litemiyu tool agent` 派的（CT-3，`outer` 是外层 `shell` 调用的编号）是调了那次 `shell` 的回答：
/// 命令放在后台跑的，会话这时可能已经往下说了几句，那几句不算分叉以前的对话。日志里找不到那一次调用的照最后一条回答。
fn fork_point(log: &Log, outer: Option<&str>) -> Option<(usize, Vec<(String, String)>)> {
    let mut buf = Vec::new();
    let mut last = None;
    for i in (0..log.len()).rev() {
        log.read(i, &mut buf).ok()?;
        if buf.starts_with(br#"{"k":"assistant""#) {
            let rec = record::Record::parse(&buf, true).ok()?;
            let here = outer.is_none_or(|o| rec.calls.iter().any(|c| c.id == o));
            let calls: Vec<_> = rec.calls.into_iter().map(|c| (c.id, c.name)).collect();
            if here {
                return Some((i + 1, calls));
            }
            last.get_or_insert((i + 1, calls));
        }
    }
    last
}

/// 工具说明（OpenAI Chat 的数组）里去掉名字在 `names` 里的几件，别的原样。
pub(crate) fn without(tools: &str, names: &[&str]) -> String {
    let mut kept: Vec<&str> = Vec::new();
    let read = lm2_json::raw::elements(tools.as_bytes(), &mut |raw| {
        let text = std::str::from_utf8(raw).unwrap_or_default();
        let named = names
            .iter()
            .any(|n| text.contains(&format!("\"name\":\"{n}\"")));
        if !named {
            kept.push(text);
        }
        Ok(())
    });
    if read.is_err() {
        return tools.to_owned();
    }
    format!("[{}]", kept.join(","))
}

/// 截回报的正文（同旧程序 `Reports::cut`）：超过 [`REPORT_CHARS`] 个字的留头尾各一半，中间接一行省了多少个字。
pub fn cut(text: &str) -> (String, bool) {
    crate::jobs::cut_report(text, REPORT_CHARS)
}

/// 子会话往哪儿报：父会话的任务表、它在那里的编号。
#[derive(Clone)]
pub struct Upstream {
    pub jobs: Arc<Jobs>,
    pub job: String,
}

#[cfg(test)]
mod tests;
