//! Android 上 `/compact`、`/clear` 的结果和压缩的进度带的标记（2026-12-04 帮手四十四，约定「核心经 ACP 补的几样（再续）」
//! 第八节）：结果的那一段带 `_meta.litemiyu.notice`，应用照它画成系统说明；`compaction_update` 带 `_meta.litemiyu` 的
//! 怎么起的（`manual`、`auto`）和压缩前后的 token 数。字不变。

use lm2_ui::json::Value;

use super::super::rpc::{obj, put};

/// `compaction_update` 的 `_meta`：`trigger`，压完了的（`done` 是压缩前后的 token 数、是不是提前压好的那一份）另带三格。
pub fn progress(trigger: &str, done: Option<(u64, u64, bool)>) -> Value {
    let mut lm = obj([("trigger", trigger.into())]);
    if let Some((before, after, prepared)) = done {
        put(&mut lm, "before", before.into());
        put(&mut lm, "after", after.into());
        put(&mut lm, "prepared", prepared.into());
    }
    obj([("litemiyu", lm)])
}

/// 斜杠命令结果那一段的 `_meta`：`command` 是 `compact`、`clear`，`result` 见约定；压完了的 `sizes` 是压缩前后的 token 数。
pub fn slash(command: &str, result: &str, sizes: Option<(u64, u64)>) -> Value {
    let mut notice = obj([("command", command.into()), ("result", result.into())]);
    if let Some((before, after)) = sizes {
        put(&mut notice, "before", before.into());
        put(&mut notice, "after", after.into());
    }
    obj([("litemiyu", obj([("notice", notice)]))])
}

/// 起一个压缩的编号（同现场 [`super::Compactions`] 起的那种，进程里不重）。
pub fn fresh_id() -> String {
    let n = super::NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed) + 1;
    format!("compaction-{}-{n}", std::process::id())
}

/// 载入旧会话时重放日志里的一条压缩、清空（2026-12-04 帮手五十四，约定「核心经 ACP 补的几样（四续）」第十三节）：交回要发的几条
/// `session/update` 的 `update`，次序、字段同现场（[`super::Compactions`] 报的进度、`session/slash.rs` 说的那一句）。`trigger` 是
/// 日志里记的（`manual`、`auto`、`overflow`、`clear`），`sizes` 是压缩前后的 token 数；`on` 是编辑器声明了能显示压缩
/// （`compaction_update` 只在这时发），`id` 起一个压缩的编号；`said` 交回结果那一句（真：压完了，填好前后的数；假：清空了）。
/// 提前压好的那一份日志里没记，`prepared` 一律是假（同终端重开会话）。
pub fn replayed(
    trigger: &str,
    (before, after): (u64, u64),
    on: bool,
    id: &mut dyn FnMut() -> String,
    said: &dyn Fn(bool) -> String,
) -> Vec<Value> {
    let progress_of = |id: &str, status: &str, kind: &str, done| {
        let mut update = obj([
            ("sessionUpdate", "compaction_update".into()),
            ("compactionId", id.into()),
            ("status", status.into()),
        ]);
        put(&mut update, "_meta", progress(kind, done));
        update
    };
    let mut out = Vec::new();
    let kind = match trigger {
        "manual" => "manual",
        "auto" | "overflow" => "auto",
        "clear" => {
            let mut update = super::super::wire::chunk("agent_message_chunk", &said(false));
            put(&mut update, "_meta", slash("clear", "cleared", None));
            out.push(update);
            return out;
        }
        _ => return out,
    };
    if on {
        let id = id();
        out.push(progress_of(&id, "in_progress", kind, None));
        out.push(progress_of(
            &id,
            "completed",
            kind,
            Some((before, after, false)),
        ));
    }
    if kind == "manual" {
        let mut update = super::super::wire::chunk("agent_message_chunk", &said(true));
        put(
            &mut update,
            "_meta",
            slash("compact", "compacted", Some((before, after))),
        );
        out.push(update);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::super::super::rpc::put;
    use super::super::super::wire::chunk;
    use super::{progress, replayed, slash};

    #[test]
    fn the_result_of_a_slash_command_says_what_it_was() {
        let mut update = chunk(
            "agent_message_chunk",
            "· 上下文已压缩：12000 → 3000 token ✂️",
        );
        put(
            &mut update,
            "_meta",
            slash("compact", "compacted", Some((12_000, 3_000))),
        );
        let notice = &update["_meta"]["litemiyu"]["notice"];
        assert_eq!(notice["command"], "compact");
        assert_eq!(notice["result"], "compacted");
        assert_eq!(
            (notice["before"].as_u64(), notice["after"].as_u64()),
            (Some(12_000), Some(3_000))
        );
        assert_eq!(
            update["content"]["text"], "· 上下文已压缩：12000 → 3000 token ✂️",
            "字不变"
        );
        let cleared = slash("clear", "cleared", None);
        assert!(
            cleared["litemiyu"]["notice"]["before"].is_null(),
            "清空的不带数"
        );
    }

    #[test]
    fn progress_carries_the_trigger_and_the_sizes_once_done() {
        let started = progress("auto", None);
        assert_eq!(started["litemiyu"]["trigger"], "auto");
        assert!(started["litemiyu"]["before"].is_null());
        let done = progress("manual", Some((98_000, 12_000, true)));
        assert_eq!(done["litemiyu"]["trigger"], "manual");
        assert_eq!(done["litemiyu"]["before"].as_u64(), Some(98_000));
        assert_eq!(done["litemiyu"]["after"].as_u64(), Some(12_000));
        assert_eq!(done["litemiyu"]["prepared"], true);
    }
    #[test]
    fn a_replayed_compaction_looks_like_the_live_one() {
        let mut id = super::fresh_id;
        let said = |compacted: bool| match compacted {
            true => "上下文已压缩：12000 → 3000。✂️".to_owned(),
            false => "上下文已清空。🧹".to_owned(),
        };
        let manual = replayed("manual", (12_000, 3_000), true, &mut id, &said);
        let kinds: Vec<_> = manual.iter().map(|u| u["sessionUpdate"].as_str()).collect();
        assert_eq!(
            kinds,
            [
                Some("compaction_update"),
                Some("compaction_update"),
                Some("agent_message_chunk")
            ]
        );
        assert_eq!(manual[0]["status"], "in_progress");
        assert_eq!(manual[0]["_meta"]["litemiyu"]["trigger"], "manual");
        assert_eq!(manual[1]["status"], "completed");
        assert_eq!(manual[0]["compactionId"], manual[1]["compactionId"]);
        let done = &manual[1]["_meta"]["litemiyu"];
        assert_eq!(
            (
                done["before"].as_u64(),
                done["after"].as_u64(),
                &done["prepared"]
            ),
            (Some(12_000), Some(3_000), &false.into())
        );
        assert_eq!(
            manual[2]["content"]["text"],
            "上下文已压缩：12000 → 3000。✂️"
        );
        let notice = &manual[2]["_meta"]["litemiyu"]["notice"];
        assert_eq!(
            (notice["command"].as_str(), notice["result"].as_str()),
            (Some("compact"), Some("compacted"))
        );
        assert_eq!(notice["before"].as_u64(), Some(12_000));
        // 没声明能显示压缩的：只有那一句（同现场）。
        let quiet = replayed("manual", (12_000, 3_000), false, &mut id, &said);
        assert_eq!(quiet.len(), 1);
        // 自动压缩（一轮里到了线、供应商说太长）：只有进度，trigger 是 auto。
        for trigger in ["auto", "overflow"] {
            let auto = replayed(trigger, (98_000, 12_000), true, &mut id, &said);
            assert_eq!(auto.len(), 2, "{auto:?}");
            assert_eq!(auto[1]["_meta"]["litemiyu"]["trigger"], "auto");
            assert_eq!(auto[1]["_meta"]["litemiyu"]["after"].as_u64(), Some(12_000));
            assert_ne!(
                auto[0]["compactionId"], manual[0]["compactionId"],
                "每一次另起编号"
            );
        }
        let cleared = replayed("clear", (0, 0), true, &mut id, &said);
        assert_eq!(cleared.len(), 1);
        assert_eq!(cleared[0]["content"]["text"], "上下文已清空。🧹");
        assert_eq!(
            cleared[0]["_meta"]["litemiyu"]["notice"]["result"],
            "cleared"
        );
        assert!(replayed("whatever", (1, 2), true, &mut id, &said).is_empty());
    }
}
