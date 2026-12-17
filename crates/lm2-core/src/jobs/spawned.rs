//! 只派了一个子代理的后台命令（CT-9j，2026-12-15）：模型在后台跑 `"$LITEMIYU_BIN" tool agent …`，CT-9f2 起这条命令派出去就
//! 返回，它结束本身又叫醒会话开一轮，这一轮除了「命令结束了」没有新东西，白花一次请求；子代理的报告到了另会叫醒。这样的命令结束
//! 照常记进日志（带 `quiet`），只是不叫醒。
//!
//! 判定从严：自己退出、退出码 0，全部输出（标准输出、标准错误合在一起的，一个字都没截掉）正好是这个表里某一个子代理派出去时
//! 交回的那一句（`agent/started.txt` 填上它的编号、标题，末尾一个换行）。多印了一个字、派了两个、退出码不是 0 的都照常叫醒。

use super::Entry;
use super::render::Why;
use super::run::Ended;

/// 这条后台命令（结束的样子 `how`）的全部输出只是派出表里（`entries`）一个子代理的那一句。
pub(super) fn only_spawned(entries: &[Entry], how: &Ended) -> bool {
    if how.why != Why::Exited || how.exit != Some(0) {
        return false;
    }
    let (Some(tail), Some(chars)) = (how.tail.as_deref(), how.chars) else {
        return false;
    };
    if tail.chars().count() as u64 != chars {
        return false;
    }
    entries
        .iter()
        .filter(|e| e.agent.is_some())
        .any(|e| tail == crate::tools::started(&e.id, &e.title))
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;
    use std::time::{Duration, Instant};

    use super::*;

    fn entry(id: &str, title: &str, agent: bool) -> Entry {
        Entry {
            id: id.into(),
            title: title.into(),
            call: "call_1".into(),
            started: Instant::now(),
            ended: None,
            control: None,
            batches: Vec::new(),
            chatty: false,
            line: None,
            hidden: false,
            agent: agent.then(|| {
                Arc::new(super::super::AgentLink {
                    session: "k1".into(),
                    log: Box::new(|| None),
                    stop: Box::new(|| {}),
                    tell: Box::new(|_| true),
                    pulse: Arc::default(),
                })
            }),
            was_agent: None,
        }
    }

    fn ended(out: &str, exit: i32) -> Ended {
        Ended {
            why: Why::Exited,
            exit: Some(exit),
            signal: None,
            took: Duration::from_millis(5),
            chars: Some(out.chars().count() as u64),
            tail: Some(out.into()),
            shown: None,
        }
    }

    /// 标题带中文、表情、引号（派出去的那一句里转义过）。
    const TITLE: &str = "看一眼 \"仓库\" 😀";

    #[test]
    fn only_the_exact_started_line_of_a_listed_subagent_counts() {
        let entries = [entry("j1", "sleep 1", false), entry("j2", TITLE, true)];
        let line = crate::tools::started("j2", TITLE);
        assert!(line.ends_with("\n") && line.starts_with("Started subagent j2"));
        assert!(only_spawned(&entries, &ended(&line, 0)));
        // 别的都照常叫醒：多一个字、换行是 CRLF、退出码不是 0、编号不是子代理的、表里没有的、输出截过的、被停的。
        assert!(!only_spawned(&entries, &ended(&format!("{line}more\n"), 0)));
        assert!(!only_spawned(
            &entries,
            &ended(&line.replace('\n', "\r\n"), 0)
        ));
        assert!(!only_spawned(&entries, &ended(&line, 1)));
        let plain = crate::tools::started("j1", "sleep 1");
        assert!(!only_spawned(&entries, &ended(&plain, 0)));
        let missing = crate::tools::started("j3", TITLE);
        assert!(!only_spawned(&entries, &ended(&missing, 0)));
        let mut cut = ended(&line, 0);
        cut.chars = cut.chars.map(|n| n + 10);
        assert!(!only_spawned(&entries, &cut));
        let mut stopped = ended(&line, 0);
        stopped.why = Why::Stopped { by_model: false };
        assert!(!only_spawned(&entries, &stopped));
        assert!(!only_spawned(&entries, &ended("", 0)));
    }
}
