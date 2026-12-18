//! 回合进行中终端时间线、运行状态行上有、ACP 原来不报的几件事（2026-12-04 帮手四十，手机应用的约定「核心经 ACP 补报的几样」）：
//! 模型开始写一个工具调用就报「准备……」的那一步（[`Prep`]）；重试的进度（[`Retrying`]）；叫醒会话的那几条回报写成终端正文里那一行（[`cause`]）。字照终端的那一份写（`ui::timeline::spaced`、`transcript::failure`），
//! 不另写一份。
//!
//! 只有 Android 的程序（和本机的单元测试）用它；ACP 那一层（`lm2` 的 `cli/acp/live.rs`）是薄壳，把这里交回的 `session/update`
//! 发出去。

use super::usage::Words;
use super::wire::obj;
use crate::json::Value;

/// 模型开始写一个工具调用时那一行（终端 `ui/timeline/step.rs` 的 `ToolState::Preparing`）：「准备{工具的显示名}」，中文紧挨着
/// 英文的补一个空格。`shown` 是工具的显示名（「写入」「执行命令」）。
#[must_use]
pub fn preparing(words: &Words, shown: &str) -> String {
    crate::ui::timeline::spaced::spaced(&words.texts().prepare, shown)
}

/// `_meta.litemiyu` 是 `fields` 的一份。
fn meta<const N: usize>(fields: [(&str, Value); N]) -> Value {
    obj([("litemiyu", obj(fields))])
}

/// 一轮里「准备……」的那几步（终端 `core/engine/relay.rs` 的 `Event::Call` 开的那一块）。模型的调用编号在流里可能晚到、没给的到
/// 说完才补（`lm2_core` 的 `turn/request/ending.rs`），所以准备时由这里起一个编号，说完了（`Replied`）照第几次调用对上模型的编号
/// （`call_id(行, 模型的编号)`，ACP 报一步用的那种），之后这一步的每一条都用准备时的那一个。
///
/// 每个方法交回要发的 `session/update` 的 `update`（零条、一条或几条），由 ACP 那一层发。
#[derive(Default)]
pub struct Prep {
    /// 这一轮的第几次请求（编号里带它：重试以后再准备的不和扔掉的重）。
    round: u32,
    /// 这一次请求里在准备、还没说完的：第几次调用、编号。
    open: Vec<(usize, String)>,
    /// 说完了的：`call_id(行, 模型的编号)`、准备时的编号、开始跑了没有。
    named: Vec<(String, String, bool)>,
}

impl Prep {
    /// 要发一次请求了（头一次、重试的、跑完工具接着的）：上一次准备了却没成正式一步的收掉。
    pub fn request(&mut self) -> Vec<Value> {
        let gone = self.settle();
        self.round += 1;
        gone
    }

    /// 回答里开始了第 `index` 次调用、叫 `name`：报「准备……」（`tool_call`，`pending`、`preparing: true`）。`line` 是这一次
    /// 回答会记在日志的第几行，`title` 是 [`preparing`] 写好的那一句，`kind` 是规范里的种类。交回编号（报给编辑器的那一步，调的
    /// 一方记下）和那一条。
    pub fn call(
        &mut self,
        line: usize,
        (index, name): (usize, &str),
        (title, kind): (String, &str),
    ) -> (String, Value) {
        let id = format!("{line}/~{}.{index}", self.round);
        let update = obj([
            ("sessionUpdate", "tool_call".into()),
            ("toolCallId", id.as_str().into()),
            ("title", title.into()),
            ("name", name.into()),
            ("kind", kind.into()),
            ("status", "pending".into()),
            ("_meta", meta([("preparing", true.into())])),
        ]);
        self.open.push((index, id.clone()));
        (id, update)
    }

    /// 这一次请求说完了：`calls` 是回答里每一次调用报给编辑器的编号（`call_id(行, 模型的编号)`，照先后）。准备了的照第几次调用
    /// 对上；回答里没有了的（截掉了）收掉。
    pub fn replied(&mut self, calls: &[String]) -> Vec<Value> {
        let mut gone = Vec::new();
        for (index, id) in std::mem::take(&mut self.open) {
            match calls.get(index) {
                Some(real) => self.named.push((real.clone(), id, false)),
                None => gone.push(discard(&id)),
            }
        }
        gone
    }

    /// 正式开始跑的一步（`call_id(行, 模型的编号)`）：准备过的交回准备时的编号和真（头一次），没准备过的照 [`Prep::alias`]、假
    /// （经命令调的工具的编号前半段换成外层准备时的那一个）。
    pub fn take(&mut self, id: String) -> (String, bool) {
        match self.named.iter_mut().find(|(real, ..)| *real == id) {
            Some((_, prepared, ran)) => {
                let first = !*ran;
                *ran = true;
                (prepared.clone(), first)
            }
            None => (self.alias(id), false),
        }
    }

    /// 同一步（`call_id(行, 模型的编号)`）报给编辑器时用的编号（跑完了、问人的那一头照它）。经命令调的工具（内层调用，
    /// `call_id(行, 外层的编号.i<n>)`）的外层是准备过的，前半段换成外层准备时的编号（应用看到的那张外层卡片，AD-108），后半段照旧；
    /// 别的照原样。
    #[must_use]
    pub fn alias(&self, id: String) -> String {
        if let Some((_, prepared, _)) = self.named.iter().find(|(real, ..)| *real == id) {
            return prepared.clone();
        }
        let outer = lm2_core::door::Door::outer_of(&id);
        match outer.and_then(|o| self.named.iter().find(|(real, ..)| real == o)) {
            Some((real, prepared, _)) => format!("{prepared}{}", &id[real.len()..]),
            None => id,
        }
    }

    /// 准备了却没成正式一步的（出错要重试、停下、到了步数上限）都收掉：一次请求开始、要重试、一轮结束时调。
    pub fn settle(&mut self) -> Vec<Value> {
        let open = std::mem::take(&mut self.open).into_iter().map(|o| o.1);
        let named = std::mem::take(&mut self.named)
            .into_iter()
            .filter(|n| !n.2)
            .map(|n| n.1);
        open.chain(named).map(|id| discard(&id)).collect()
    }
}

/// 正式的那一步开始跑：`tool_call_update` 上带 `preparing: false`（同一个编号先报过「准备……」的）。
pub fn prepared(update: &mut Value) {
    if let Value::Object(map) = update {
        map.insert("_meta".to_owned(), meta([("preparing", false.into())]));
    }
}

/// 准备了却没成正式一步的那一行：`failed`，`preparing: false`、`discarded: true`，应用把它从时间线上去掉。
fn discard(id: &str) -> Value {
    obj([
        ("sessionUpdate", "tool_call_update".into()),
        ("toolCallId", id.into()),
        ("status", "failed".into()),
        (
            "_meta",
            meta([("preparing", false.into()), ("discarded", true.into())]),
        ),
    ])
}

/// 一轮里重试的进度（终端运行状态行的「重试 3/8：…」，`transcript/apply.rs`：要重试时写，模型又开始出字时清掉）。每个方法交回要发的
/// `_litemiyu/session/retry` 的参数（不带 `sessionId`），没有要发的是 `None`。
#[derive(Default)]
pub struct Retrying {
    /// 报过「要重试」、模型还没再出字。
    waiting: bool,
}

impl Retrying {
    /// 要重试了：第 `attempt` 次、这一类最多 `limit` 次、`wait_ms` 毫秒以后再来；`line` 照终端运行状态行那一句写。
    pub fn retry(
        &mut self,
        words: &Words,
        (attempt, limit): (u32, u32),
        failure: &lm2_core::turn::Failure,
        wait_ms: u64,
    ) -> Value {
        self.waiting = true;
        let error = crate::core::call_error(failure);
        let line = crate::transcript::failure::retry_line(
            u64::from(attempt),
            u64::from(limit),
            &error.class,
            &error.message,
            words.texts(),
        );
        let mut params = obj([
            ("state", "waiting".into()),
            ("attempt", u64::from(attempt).into()),
            ("limit", u64::from(limit).into()),
            ("waitMs", wait_ms.into()),
            ("class", error.class.as_str().into()),
            ("line", line.into()),
        ]);
        if let (Some(status), Value::Object(map)) = (error.status, &mut params) {
            map.insert("status".to_owned(), u64::from(status).into());
        }
        params
    }

    /// 模型又开始出字了（思考、回答、工具调用的头一块）：报过「要重试」的报 `resumed`。
    pub fn spoke(&mut self) -> Option<Value> {
        std::mem::take(&mut self.waiting).then(|| obj([("state", "resumed".into())]))
    }

    /// 一轮结束：报过「要重试」、之后再没出字的（还是出错、被停下）报 `gave_up`。
    pub fn end(&mut self) -> Option<Value> {
        std::mem::take(&mut self.waiting).then(|| obj([("state", "gave_up".into())]))
    }
}

/// 一轮里共用的：「准备……」的那几步、重试的进度、调用真跑的起止。
#[derive(Default)]
pub struct Live {
    pub prep: Prep,
    pub retrying: Retrying,
    /// 下一个开始跑的调用从哪一刻算（毫秒时刻）：回答收完的那一刻，之后是同一次回答里上一条调用做完的那一刻；发下一次请求时清掉。
    /// 同重放从日志里取的那两刻（`lm2` 的 `cli/acp/wire.rs`，2026-12-16 帮手一百五十八）。
    pub ran: Option<u64>,
    /// 刚做完的那一条原生调用真跑的起止（开始跑的时刻没有的是 `None`），报它做完的那一条时取走；内层的（经命令调的）不记。
    pub ended: Option<(Option<u64>, u64)>,
}

/// 叫醒的那一轮的一条回报（`_litemiyu/session/woke` 的 `causes` 里的一项）：后台命令结束了、子代理交回报告、子代理留言、监视的命令
/// 出了一批行。`line` 是终端正文末尾那一行的字（`app/jobs.rs`、`app/peers.rs`，不带开头的记号）。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Cause {
    /// 日志的第几行（从 1 数）。
    pub seq: u64,
    pub kind: &'static str,
    pub job: String,
    pub title: String,
    pub line: String,
    /// 别的会话来的（`kind` 是 `session`、`idle`，AD-54）：那个会话的完整编号。别的是 `None`。
    pub session: Option<String>,
}

impl Cause {
    /// 写成约定里的样子：`{"kind", "job", "title", "line"}`。
    #[must_use]
    pub fn json(&self) -> Value {
        let mut out = obj([
            ("kind", self.kind.into()),
            ("job", self.job.as_str().into()),
            ("title", self.title.as_str().into()),
            ("line", self.line.as_str().into()),
        ]);
        if let (Some(session), Some(map)) = (&self.session, out.as_object_mut()) {
            map.insert("session".to_owned(), session.as_str().into());
        }
        out
    }
}

/// 日志第 `seq` 行落了的那一条回报写成 [`Cause`]：`job` 是任务编号，`what` 是落了盘的是什么，`listed` 是后台任务表里这一个的标题
/// （派它时的 `description`）、跑了多久（毫秒；表里没有的是 `None`）。终端写命令本身当标题，ACP 拿不到命令，写派它时的标题，没有标题
/// 的写任务编号。
#[must_use]
pub fn cause(
    words: &Words,
    (seq, job, what): (u64, &str, &lm2_core::jobs::What),
    listed: Option<(&str, u64)>,
) -> Cause {
    use lm2_core::jobs::What;
    let report = match what {
        What::Ended {
            reason,
            exit,
            signal,
            ms,
        } => Report::Ended {
            reason,
            exit: exit.map(i64::from),
            signal: signal.map(i64::from),
            ms: *ms,
        },
        What::Agent { reason, .. } => Report::Agent { reason },
        // 报完了的子代理又在跑、又歇着了（主线 SA-1a）：不落盘、不叫醒她，不会是叫醒的原因；照子代理那一类写，不另起一种。
        What::Running { .. } => Report::Agent { reason: "done" },
        What::Message { .. } => Report::Message,
        What::Lines { lines, .. } => Report::Lines(*lines),
    };
    written(words, (seq, job), report, listed)
}

/// 一条回报是什么（[`cause`] 照落了盘的 `What`，重放时照日志里那一条，`replayed.rs`）：后台命令结束了（原因、退出码、信号、
/// 用时）、子代理交回报告（原因）、子代理留言、监视的命令出了一批行（几行）。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Report<'a> {
    Ended {
        reason: &'a str,
        exit: Option<i64>,
        signal: Option<i64>,
        ms: Option<u64>,
    },
    Agent {
        reason: &'a str,
    },
    Message,
    Lines(u64),
}

/// 日志第 `seq` 行任务 `job` 的那一条回报写成 [`Cause`]（现场、重放共用）：`listed` 是派它时的标题、跑了多久（毫秒；没有的是
/// `None`），后台命令回报里记了用时的照回报里的。
#[must_use]
pub fn written(
    words: &Words,
    (seq, job): (u64, &str),
    report: Report<'_>,
    listed: Option<(&str, u64)>,
) -> Cause {
    let texts = &words.texts().jobs;
    let title = listed.map_or("", |l| l.0).trim();
    let headline = match title.is_empty() {
        true => job.to_owned(),
        false => headline(title),
    };
    let took = |ms: Option<u64>| {
        let ms = ms.or_else(|| listed.map(|l| l.1)).unwrap_or(0);
        crate::meter::clock(ms / 1000)
    };
    let (kind, line) = match report {
        Report::Ended {
            reason,
            exit,
            signal,
            ms,
        } => {
            let line = match (reason, exit, signal) {
                ("exited", Some(0), _) => texts.done_note.replace("{elapsed}", &took(ms)),
                ("exited", _, Some(signal)) => {
                    texts.killed_note.replace("{signal}", &signal.to_string())
                }
                ("exited", code, None) => texts
                    .failed_note
                    .replace("{code}", &code.map_or_else(String::new, |c| c.to_string())),
                (reason, ..) => texts.stopped_note.replace("{why}", why(texts, reason)),
            };
            ("command", line)
        }
        Report::Agent { reason } => {
            let line = match reason {
                "done" => texts.agent_note.replace("{elapsed}", &took(None)),
                reason => texts
                    .agent_stopped_note
                    .replace("{why}", why(texts, reason)),
            };
            ("agent", line)
        }
        Report::Message => ("message", texts.from_agent.replace("{job}", job)),
        Report::Lines(lines) => (
            "lines",
            texts.lines_note.replace("{lines}", &lines.to_string()),
        ),
    };
    Cause {
        seq,
        kind,
        job: job.to_owned(),
        title: title.to_owned(),
        line: line.replace("{title}", &headline),
        session: None,
    }
}

/// 别的会话 `session`（这一刻的名字 `title`）发来的话（`idle` 是 `None`），或者它空了的通知（`idle` 是它最后一句的第一行）写成
/// [`Cause`]（AD-54）：`line` 同终端正文那一行（`app/peers.rs` 的 `sender_label`、`peer_note`，照同一份终端的字）。
#[must_use]
pub fn from_session(
    words: &Words,
    seq: u64,
    session: &str,
    title: Option<&str>,
    idle: Option<&str>,
) -> Cause {
    let texts = &words.texts().jobs;
    let short = crate::session_id::short(session);
    let title = title.map(untrusted).filter(|t| !t.is_empty());
    let (kind, line) = match idle {
        None => {
            let line = match &title {
                Some(title) => texts
                    .from_session
                    .replace("{id}", &short)
                    .replace("{title}", title),
                None => texts.from_session_untitled.replace("{id}", &short),
            };
            ("session", line)
        }
        Some(status) => {
            let who = match &title {
                Some(title) => texts
                    .peer_who
                    .replace("{id}", &short)
                    .replace("{title}", title),
                None => texts.peer_who_untitled.replace("{id}", &short),
            };
            let mut line = texts.peer_idle.replace("{who}", &who);
            if !status.trim().is_empty() {
                line.push_str(&crate::sheet::sep());
                line.push_str(&untrusted(status));
            }
            ("idle", line)
        }
    };
    Cause {
        seq,
        kind,
        job: String::new(),
        title: title.unwrap_or_default(),
        line,
        session: Some(session.to_owned()),
    }
}

/// 日志里「空了告诉我」的那一条（`peer` 是对方，`reason`、`status` 同记录）写成 [`Cause`]（重放用，2026-12-05 帮手八十六）：空了的同
/// 现场叫醒那一轮的起因（[`from_session`]）；作废、没了、没开着的这几种现场不叫醒（落盘，下一轮带上），`kind` 同样是 `idle`，
/// `line` 是终端正文那一行（`app/peers.rs` 的 `peer_note`）。
#[must_use]
pub fn peer_note(
    words: &Words,
    (seq, session): (u64, &str),
    title: Option<&str>,
    (reason, status): (&str, Option<&str>),
) -> Cause {
    if reason == "idle" {
        return from_session(words, seq, session, title, Some(status.unwrap_or_default()));
    }
    let texts = &words.texts().jobs;
    let short = crate::session_id::short(session);
    let title = title.map(untrusted).filter(|t| !t.is_empty());
    let who = match &title {
        Some(title) => texts
            .peer_who
            .replace("{id}", &short)
            .replace("{title}", title),
        None => texts.peer_who_untitled.replace("{id}", &short),
    };
    let line = match reason {
        "expired" => texts.peer_expired.replace("{who}", &who),
        "gone" => texts.peer_gone.replace("{who}", &who),
        "closed" => texts.peer_closed.replace("{who}", &who),
        other => (texts.peer_other.replace("{who}", &who)).replace("{reason}", &untrusted(other)),
    };
    Cause {
        seq,
        kind: "idle",
        job: String::new(),
        title: title.unwrap_or_default(),
        line,
        session: Some(session.to_owned()),
    }
}

/// 别的会话写的字（名字、最后一句）：去掉控制字符、换行换成空格，最多 64 列（同终端 `app/peers.rs` 的 `untrusted`）。
fn untrusted(text: &str) -> String {
    let clean: String = text
        .chars()
        .map(|c| {
            if matches!(c, '\n' | '\r' | '\t') {
                ' '
            } else {
                c
            }
        })
        .filter(|c| !c.is_control())
        .collect();
    crate::cells::clip(&clean, 64)
}

/// 标题只取第一行，有第二行的接省略号（同终端 `jobs::Job::headline`）。
fn headline(title: &str) -> String {
    let mut lines = title.lines();
    let first = lines.next().unwrap_or_default().trim_end();
    match lines.next() {
        Some(_) => format!("{first} {}", crate::sheet::ellipsis()),
        None => first.to_owned(),
    }
}

/// 停下的原因接在「后台命令已停止 · 标题」后面的那一截（同终端 `app/jobs.rs` 的 `why`）。
fn why<'a>(texts: &'a crate::config::JobTexts, reason: &str) -> &'a str {
    match reason {
        "undone" => &texts.why_undone,
        "restarted" | "aborted" => &texts.why_restarted,
        "timed_out" => &texts.why_timed_out,
        "too_large" => &texts.why_too_large,
        "too_chatty" => &texts.why_too_chatty,
        _ => "",
    }
}

/// 核心给人看的一句提示（`turn::Event::Notice`，例如 MCP 服务的工具超过上限）照 `language` 写成字：同终端弹的提示框那一句
/// （2026-12-05 帮手七十二）。字表里没有的是 `None`。
#[must_use]
pub fn notice(language: &str, said: &lm2_core::tools::Said) -> Option<String> {
    crate::human::Human::load(language).say(&crate::core::said_of(said))
}

#[cfg(test)]
mod tests;
