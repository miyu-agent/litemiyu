//! 没照常跑完的一步交给模型、给人看的那几句（打断、跳过、没人回答，阶段 3），连同照给人看的那一句认「被拒」「跳过」
//! （[`unrun`]）。
//!
//! 以前这里还认高危命令（删根、删家目录、删系统目录、删 LiteMiyu 的数据、删远端的仓库），认出来的直接拒；2026-12-07 项目主人
//! 定整个拿掉（HZ-3），模型要跑的命令不再因为「高危」被拒。旧日志里被拒的那一条（`shell/hazard-…`）照旧认成被拒。

use super::{Done, said};

/// 替工具写的那几句（`resources/core/tool-results/<名字>.txt`）：给人看的那一句是 `core/tool-results/<名字>`（同旧内核的
/// `kernel/tool/texts.rs`，界面、`ask` 照 `resources/core/human/` 查）。交给模型的字同旧内核：文件原样，结尾的换行留着
/// （`policy/shipped.rs`）；只有到点替人拒的那一句是执行器交的，去掉了结尾的换行（`session/actor/back.rs`），`trim` 写真。
macro_rules! result {
    ($name:literal, $ok:expr, $fields:expr) => {
        result!($name, $ok, $fields, false)
    };
    ($name:literal, $ok:expr, $fields:expr, $trim:expr) => {{
        let template = include_str!(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../resources/core/tool-results/",
            $name,
            ".txt"
        ));
        let fields: &[(&'static str, String)] = $fields;
        let pairs: Vec<(&str, &str)> = fields.iter().map(|(k, v)| (*k, v.as_str())).collect();
        Done {
            ok: $ok,
            output: super::fill(
                if $trim {
                    template.trim_end_matches(['\n', '\r'])
                } else {
                    template
                },
                &pairs,
            ),
            said: Some(said(concat!("core/tool-results/", $name), fields)),
            ..Done::default()
        }
    }};
}

/// 这一步还没跑就打断了这一轮。
pub fn cancelled_before() -> Done {
    result!("cancelled-before", false, &[])
}

/// 跑着的时候人打断了这一轮（命令整组杀掉）：同旧内核，不交已经有的输出。
pub fn cancelled_running() -> Done {
    result!("cancelled-running", false, &[])
}

/// 有计划地停下、交给别的窗口接着做（阶段 3 P5）：还没跑完的调用照旧程序「重启了」那一句。
pub fn restarted() -> Done {
    result!("restarted", false, &[])
}

/// `restart` 的换成 [`restarted`]，别的照原样。
pub fn restarted_if(restart: bool, done: Done) -> Done {
    if restart { restarted() } else { done }
}

/// 人还没答就打断了这一轮（模型问人时）。
pub fn question_interrupted() -> Done {
    result!("question-interrupted", false, &[])
}

/// 模型问人的时候人又说了一句：这一问作废。
pub fn question_voided() -> Done {
    result!("question-voided", false, &[])
}

/// 模型问人，这里没人能答（`ask` 不写 `--yes`）。
pub fn question_unattended() -> Done {
    result!("question-unattended", false, &[])
}

/// 没做成的一步是哪一种（同旧内核 `tool.result` 的 `status`），照它给人看的那一句（[`super::Said::key`]）认。`denied`、
/// `unattended`、`approval-timed-out`、`skipped` 这几句现在不再出（要人确认的那一套 2026-12-05 去掉了，RM-1），旧日志里的照旧认。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Unrun {
    /// 被拒：人拒了、没人确认、到点了、高危的命令（这几种都只在旧日志里有）；文件工具碰了自己的数据目录。
    Denied,
    /// 跳过：人又说了一句、没人能答。
    Skipped,
}

/// `said` 是被拒、跳过的那几句的哪一种；别的（出错、打断）没有。
pub fn unrun(said: &str) -> Option<Unrun> {
    const DENIED: [&str; 4] = [
        "denied",
        "denied-with-reason",
        "unattended",
        "approval-timed-out",
    ];
    const SKIPPED: [&str; 3] = ["skipped", "question-voided", "question-unattended"];
    match said.strip_prefix("core/tool-results/") {
        Some(name) if DENIED.contains(&name) => Some(Unrun::Denied),
        Some(name) if SKIPPED.contains(&name) => Some(Unrun::Skipped),
        // 旧日志里被拦下的高危命令（HZ-3 起不再拦，只有旧记录还带着它；给人看的那几句也只留给它们用，见 `lm2-ui` 的
        // `human.rs`）。
        _ if said.starts_with("shell/hazard-") => Some(Unrun::Denied),
        // 文件工具碰了自己的数据目录、路径说不清在哪（`tools/files.rs`）：同旧程序权限策略的 `Verdict::Deny`。
        _ if matches!(
            said,
            "core/permissions/forbidden"
                | "core/permissions/environ"
                | "core/permissions/unresolvable"
        ) =>
        {
            Some(Unrun::Denied)
        }
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    /// 同一份参数真跑一遍（只用两条 `echo`）：跑的是后一条（帮手六十八 H68-1，说明后果）。
    #[test]
    fn a_repeated_command_runs_the_last_one() {
        let here = std::env::current_dir().expect("有工作目录");
        let args = r#"{"command":"echo 头一个","command":"echo 后一个","description":"看跑哪条","timeout":"5000"}"#;
        let done = super::super::run("shell", args, &here, &|| false);
        assert!(done.output.contains("后一个"), "{}", done.output);
        assert!(!done.output.contains("头一个"), "{}", done.output);
    }

    /// 被拒、跳过的那几句照给人看的那一句（`core/tool-results/…`）认；要人确认的那几句（`denied`、`unattended`）现在不再出
    /// （RM-1），旧日志里的照旧认成被拒。
    #[test]
    fn answered_results_read_like_the_old_kernel() {
        use super::{Unrun, question_voided, unrun};
        let key = |d: super::Done| d.said.map(|s| s.key).unwrap_or_default();
        assert_eq!(unrun("core/tool-results/unattended"), Some(Unrun::Denied));
        assert_eq!(
            unrun("core/tool-results/denied-with-reason"),
            Some(Unrun::Denied)
        );
        assert_eq!(unrun(key(question_voided())), Some(Unrun::Skipped));
        assert_eq!(unrun("shell/hazard-delete_root"), Some(Unrun::Denied));
        assert_eq!(unrun("core/tool-results/cancelled-before"), None);
    }
}
