//! 斜杠命令 `/compact`、`/clear`（从 `session.rs` 挪出来，2026-12-04 帮手四十给叫醒的一轮腾行数）：不开一轮说话，交给会话办，办完
//! 说一句结果再回 `end_turn`。Android 上结果的那一段带 `_meta.litemiyu.notice`（哪个命令、什么结果、压缩前后的 token 数），
//! 压缩的进度报成 `manual`（2026-12-04 帮手四十四）。

use std::sync::Arc;

use lm2_core::record;
use lm2_core::turn::{self, compact};
use lm2_ui::json::Value;

use super::super::compaction::Compactions;
use super::super::rpc::obj;
use super::super::said::Slash;
use super::super::wire::chunk;
use super::Owner;

impl Owner {
    /// 斜杠命令：不开一轮说话，交给会话办，办完说一句结果再回 `end_turn`；会话拒了的（没有可压缩的这一类）说原因，也照常结束。
    pub(super) fn slash(&mut self, request: &Value, slash: Slash, asked: Option<&str>) {
        let cancel = self.cancel();
        // 结果是哪一种（约定第八节的 `result`）、压缩前后的 token 数。
        #[cfg(target_os = "android")]
        let mut outcome: (&str, Option<(u64, u64)>) = ("failed", None);
        let said = match slash {
            // `/loop`（`looping.rs`，只在 Android 上）。
            #[cfg(target_os = "android")]
            Slash::Loop => return self.loop_slash(request, asked),
            Slash::Clear if compact::context_empty(&self.session) => {
                #[cfg(target_os = "android")]
                {
                    outcome.0 = "nothing_to_clear";
                }
                self.refused("nothing_to_clear")
            }
            Slash::Clear => {
                let mark = record::compact(&record::Compaction {
                    upto: self.session.len(),
                    trigger: "clear".to_owned(),
                    ..record::Compaction::default()
                });
                match self.session.append(&mark) {
                    Ok(()) => {
                        #[cfg(target_os = "android")]
                        if let Some(book) = &self.book {
                            book.borrow_mut().cleared();
                        }
                        let _ = self.session.append(&record::end("completed", None));
                        let _ = self.session.save_meta();
                        #[cfg(target_os = "android")]
                        {
                            outcome.0 = "cleared";
                        }
                        self.words().get("acp.cleared").to_owned()
                    }
                    Err(e) => self.compact_failed(&e.to_string()),
                }
            }
            Slash::Compact if !compact::compactable(&self.session, &self.conn) => {
                #[cfg(target_os = "android")]
                {
                    outcome.0 = "nothing_to_compact";
                }
                self.refused("nothing_to_compact")
            }
            Slash::Compact => {
                let ctx = Arc::clone(&self.ctx);
                let id = self.id.clone();
                #[cfg(not(target_os = "android"))]
                let mut shown = Compactions::new(&ctx.rpc, &id, &ctx.words, &ctx.compaction);
                #[cfg(target_os = "android")]
                let mut shown =
                    Compactions::new(&ctx.rpc, &id, &ctx.words, &ctx.compaction).manual();
                self.session.mark_busy(true);
                #[cfg(target_os = "android")]
                let metered = (self.book.as_ref(), self.model.as_str());
                let done =
                    turn::compact_now(&mut self.session, &self.conn, &cancel, asked, &mut |e| {
                        #[cfg(target_os = "android")]
                        super::super::usage::event(&ctx.rpc, &id, metered, &e);
                        shown.event(&e)
                    });
                self.session.mark_busy(false);
                let why = done
                    .as_ref()
                    .err()
                    .map(|f| crate::cli::why::remote(&ctx.words, &f.detail));
                shown.finish(cancel.is_cancelled(), why.as_deref());
                let reason = if cancel.is_cancelled() {
                    "interrupted"
                } else {
                    "completed"
                };
                let _ = self.session.append(&record::end(reason, None));
                let _ = self.session.save_meta();
                match done {
                    // 压缩的结果没等到就打断了的：照常结束、不说话（同旧程序）。
                    _ if cancel.is_cancelled() => {
                        let stopped = obj([("stopReason", "cancelled".into())]);
                        return self.finish(request, Ok(stopped));
                    }
                    Ok(c) => {
                        #[cfg(target_os = "android")]
                        {
                            outcome = ("compacted", Some((c.before, c.after)));
                        }
                        let (before, after) = (c.before.to_string(), c.after.to_string());
                        self.words()
                            .say("acp.compacted", &[("before", &before), ("after", &after)])
                    }
                    Err(f) => self.compact_failed(&f.detail),
                }
            }
        };
        let update = chunk("agent_message_chunk", &said);
        #[cfg(target_os = "android")]
        let update = {
            let mut update = update;
            let command = match slash {
                Slash::Compact => "compact",
                Slash::Clear => "clear",
                Slash::Loop => "loop",
            };
            let meta = super::super::compaction::notice::slash(command, outcome.0, outcome.1);
            super::super::rpc::put(&mut update, "_meta", meta);
            update
        };
        self.rpc().update(&self.id, update);
        self.finish(request, Ok(obj([("stopReason", "end_turn".into())])));
        self.usage();
        #[cfg(target_os = "android")]
        self.loop_settled();
    }

    /// `available_commands_update` 报的几条（Android 上能开循环的会话另报 `/loop`，`looping.rs`）。
    #[cfg(not(target_os = "android"))]
    pub(super) fn commands(&self, list: Vec<Value>) -> Vec<Value> {
        list
    }
}

impl Owner {
    /// 告诉编辑器认哪几条斜杠命令（`available_commands_update`）：开好了报一次；Android 上再载入一次（`Owner::again`）也报；会话里换了预设也报（帮手一百一十四从 `session.rs` 挪来腾行数）。
    pub(super) fn commands_shown(&self) {
        let words = self.words();
        let compact = obj([
            ("name", "compact".into()),
            ("description", words.get("acp.cmd.compact").into()),
            (
                "input",
                obj([("hint", words.get("acp.cmd.compact_hint").into())]),
            ),
        ]);
        let clear = obj([
            ("name", "clear".into()),
            ("description", words.get("acp.cmd.clear").into()),
        ]);
        let update = obj([
            ("sessionUpdate", "available_commands_update".into()),
            (
                "availableCommands",
                self.commands(vec![compact, clear]).into(),
            ),
        ]);
        self.rpc().update(&self.id, update);
    }
}
