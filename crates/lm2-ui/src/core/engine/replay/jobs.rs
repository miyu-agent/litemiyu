//! 日志里后台任务那几样读回成推送（阶段 3 P2）：放到后台的那一步的结果后面「派出去了」，后台任务表写下的回报、一批监视的行
//! 照看着到的时候推（`live/jobs.rs`、`relay.rs`）。

use lm2_core::record::read::{JobNote, Record};

use crate::core::{JobEnd, JobStart, Push};

/// 回答里调 `shell` 的那几步记下 `description`（结果读到了派出去的，照它写标题）。
pub(super) fn describe(rec: &Record, described: &mut Vec<(String, String)>) {
    for call in rec.calls.iter().filter(|c| c.name == "shell") {
        described.push((call.id.clone(), lm2_core::tools::description(&call.args)));
    }
}

/// 一步的结果派出去了一个后台任务：推「派出去了」。`before` 是上一条记录的时刻：这一条没记时刻的派出去的那一刻照它。
pub(super) fn started(
    rec: &Record,
    (described, before): (&mut Vec<(String, String)>, Option<u64>),
    out: &mut Vec<Push>,
) {
    let at = described.iter().position(|(id, _)| *id == rec.id);
    let title = at.map(|at| described.remove(at).1).unwrap_or_default();
    let Some(said) = &rec.said else {
        return;
    };
    let field = |name: &str| {
        said.fields
            .iter()
            .find(|(k, _)| k == name)
            .map(|(_, v)| v.clone())
    };
    // 派出去了一个子代理（阶段 3 P1）：标题、子会话、是不是 fork 记在给人看的那一句里。
    if said.key == "agent/started"
        && let Some(job) = field("job")
    {
        out.push(Push::JobStarted(JobStart {
            call_id: rec.id.clone(),
            job,
            agent: true,
            title: field("title").unwrap_or(title),
            session: field("session"),
            fork: field("fork").is_some(),
            at: rec.at.or(before),
        }));
        return;
    }
    if !matches!(said.key.as_str(), "shell/background" | "shell/moved") {
        return;
    }
    let Some((_, job)) = said.fields.iter().find(|(k, _)| k == "job") else {
        return;
    };
    out.push(Push::JobStarted(JobStart {
        call_id: rec.id.clone(),
        job: job.clone(),
        agent: false,
        title,
        session: None,
        fork: false,
        at: rec.at.or(before),
    }));
}

/// 一条回报、一批行：推给界面，交回它会不会叫醒她。`at` 是这一条记下的时刻。
pub(super) fn report(note: &JobNote, at: Option<u64>, out: &mut Vec<Push>) -> bool {
    if note.agent {
        out.push(Push::ChildEnded(crate::core::ChildEnd {
            job: note.job.clone(),
            session: note.session.clone(),
            reason: note.report.clone(),
            text: note.out.clone(),
            at,
        }));
    } else if note.report == "lines" {
        out.push(Push::JobLines {
            job: note.job.clone(),
            text: note.out.clone(),
            lines: note.lines,
        });
    } else {
        out.push(Push::JobEnded(JobEnd {
            job: note.job.clone(),
            reason: note.report.clone(),
            exit_code: note.exit.and_then(|n| i32::try_from(n).ok()),
            signal: note.signal.and_then(|n| u32::try_from(n).ok()),
            duration_ms: note.ms,
        }));
    }
    !note.quiet
}
