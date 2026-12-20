//! 收会话那一侧交来的消息、一条条推送（从 `transcript/mod.rs` 拆出来，门禁每个文件不超过 500 行；做法没改）。

use super::*;
use crate::config::Texts;
use crate::core::{Push, Update};

impl Transcript {
    /// 收一条引擎那边的消息。
    pub fn update(&mut self, update: Update, texts: &Texts) {
        match update {
            Update::Ready(session) => {
                self.link = Link::Ready;
                self.session = Some(session);
            }
            // 回答被拒归抽屉（`app/asking.rs`）。
            Update::Failed(reason) => {
                self.link = Link::Down(texts.core_failed.replace("{reason}", &texts.why(&reason)));
            }
            // 认得的原因码界面只弹提示框，到不了这里；认不得的照原话写进正文（Miyu 蓝图「正文」第 6 条）。
            // 没发出去的，先画上的那句界面已经撤掉了（`app/updates.rs`）。
            Update::Refused { message, .. } | Update::Unsent { message, .. } => {
                self.note(
                    Kind::Error,
                    texts.refused.replace("{reason}", &texts.why(&message)),
                );
            }
            // 带着会话编号的（界面先认过编号、换成了 `Update::Push`，`app/updates.rs`）：同上。
            Update::Push(push) | Update::PushOf { push, .. } => self.apply(push, texts),
            // 循环、改名、子会话、后台命令的输出、会话的账归界面别处（`app/looping.rs`、`app/rename.rs`、`app/jobs.rs`、`app/meter.rs`），
            // 到不了这里。
            Update::Renamed(_)
            | Update::Found
            | Update::Saved
            | Update::RetitleFailed { .. }
            | Update::Deleted(_)
            | Update::Exported(_)
            | Update::Undone { .. }
            | Update::Said(_)
            | Update::Loops(_)
            | Update::LoopNow(_)
            | Update::Child { .. }
            | Update::Meter { .. }
            | Update::EarlierAgents { .. }
            | Update::AgentsNow { .. }
            | Update::Viewed { .. }
            | Update::Unviewable { .. }
            | Update::ViewPush { .. }
            | Update::Sessions { .. }
            | Update::Running(_)
            | Update::Opened(_)
            | Update::OpenFailed { .. }
            | Update::ReadOnly { .. }
            | Update::JobOutput { .. }
            | Update::StopRefused { .. }
            | Update::Ignored(_)
            | Update::ImagesUnseen
            | Update::ReadBack { .. }
            | Update::ToolOutput { .. }
            | Update::Spoken { .. }
            | Update::Changes { .. }
            | Update::Replayed { .. }
            | Update::Choices(_)
            | Update::CatalogArrived
            | Update::Preset(_)
            | Update::Presets(_)
            | Update::PresetAsk { .. }
            | Update::PresetSwitched { .. }
            | Update::Efforts { .. }
            | Update::EffortSet(_)
            | Update::Upcoming { .. }
            | Update::DefaultEffort { .. }
            | Update::DefaultWritten(_) => {}
        }
    }

    fn apply(&mut self, push: Push, texts: &Texts) {
        // 同一个会话线程后面的推送来了：前面交来的工具结果都落了盘，画不到的能放了（`output.rs`）。
        if super::output::proves_logged(&push) {
            self.outputs_logged();
        }
        match push {
            Push::TurnStarted(turn, trigger) => self.start(turn, trigger),
            // 后台任务归任务表（`app/jobs.rs`），结束的那一行由它写进正文（要任务表里记的名字）。
            Push::JobStarted(_)
            | Push::JobEnded(_)
            | Push::JobLines { .. }
            | Push::ChildEnded(_)
            | Push::AgentRunning { .. } => {}
            // 你发的话照先后落盘：配给最早那句还没有序号的。
            Push::UserMessage(seq) => self.stamped(seq),
            // 经通道办的内层调用（CT-1d）：外层那一步、`!` 命令下面写一行。
            Push::Inner {
                call,
                shell,
                id,
                name,
                args,
                cwd,
            } => self.inner((&call, shell), id, name, (args, cwd)),
            Push::InnerDone {
                call,
                shell,
                id,
                status,
                text,
                said,
            } => self.inner_done((&call, shell), &id, (status, text, said)),
            Push::Withdrawn(seqs) => self.withdraw(&seqs),
            Push::Unreverted(turns) => self.unreverted(&turns),
            Push::Reverted { turns, seq, cause } => {
                self.cache.reverted();
                self.reverted(&turns, seq, cause);
            }
            Push::Resent(cause) => self.resent(&cause),
            // 去掉标题推来的是空的：读成没有标题。
            Push::Title { title, named } => {
                self.named = named && !title.is_empty();
                self.title = (!title.is_empty()).then_some(title);
            }
            Push::Model { endpoint, model } => self.show_model(model, endpoint),
            Push::Heard(seen) => self.heard(seen),
            Push::ModelChanged {
                endpoint,
                model,
                limits,
                reference,
                effort,
            } => self.model_changed(endpoint, model, limits, reference, effort),
            Push::ModelSet {
                reference,
                replaced,
            } => self.model_set(reference, replaced, texts),
            Push::EffortSet(level) => self.own_effort_set(level),
            // 会话当中换了预设（2026-11-30，Miyu「预设已换成「名字」」）：正文记一行旁白，名字同侧边栏。
            Push::PresetSet(name) => {
                let shown = crate::app::presets::named(
                    &crate::core::Pinned {
                        name,
                        state: crate::core::PinState::Same,
                    },
                    texts,
                );
                let id = self.note(
                    Kind::Note,
                    texts.presets.switched_to.replace("{name}", &shown),
                );
                self.preset_notes.push(id);
            }
            Push::Said { seq, text } => self.said(seq, text),
            Push::Woke { seq, text, looping } => {
                // 光打 `/loop` 开的循环交进来的是出厂的那一句（LM-44）：照原文认出来。
                let auto = looping && lm2_core::schedule::autonomous() == text.trim();
                let woke = match (looping, auto) {
                    (_, true) => Woke::Auto,
                    (true, false) => Woke::Loop,
                    (false, false) => Woke::Once,
                };
                self.woke(seq, text, woke);
            }
            Push::Images { seq, files } => self.images(seq, files, &texts.image_label),
            Push::Pasted { seq, blocks } => self.pasted_back(seq, &blocks),
            Push::BlockStart { index, block } => {
                self.spoke = true;
                self.retry = None;
                self.close_open_blocks();
                let slot = self.open_block(block);
                self.blocks.insert(index, slot);
            }
            Push::Delta { index, text } => self.delta(index, &text),
            Push::BlockEnd(index) => self.block_end(index),
            Push::Calls(ids) => {
                for (id, at) in ids.into_iter().zip(std::mem::take(&mut self.unnamed)) {
                    if let Some(step) = self.step_mut(at) {
                        step.call_id = Some(id.clone());
                    }
                    if let Some(entry) = self.entries.get(at.0) {
                        self.calls.insert(id, (entry.id, at.1));
                    }
                }
            }
            push @ Push::ToolResult { .. } => self.tool_result(push),
            Push::Usage(usage) => self.used(usage),
            Push::Sent {
                seen,
                changed,
                summary,
            } => {
                self.cache.sent(seen, changed, summary);
                self.took(seen);
            }
            Push::Compaction(push) => self.compaction(push, texts),
            Push::Compacted { clear } => {
                self.cache.compacted();
                if clear {
                    self.cleared(texts);
                }
            }
            // 摘要这类辅助请求：只算进累计用量（Miyu 蓝图「回顾」第 5 条）。
            Push::AuxUsage(usage) => self.total.aux += usage.input() + usage.output,
            // 花费归会话的账（`app/meter.rs`）：正文不记。
            Push::Billed(_) => {}
            Push::Limits(limits) => self.limits = limits,
            Push::Context(used) => self.context = used,
            // 确认、提问归抽屉（`app/asking.rs`），正文里的结果由那边写；这里只记等人的那几段（`waited.rs`）。
            Push::Asking(asking) => self.person_asked(&asking),
            Push::Speed { output, ms } => self.sped(output, ms),
            Push::Cut(cuts) => self.cut(&cuts),
            Push::CallFailed(error) => self.call_failed(error),
            // 后来又成了：前面报过的错不算（蓝图「正文」第 4 条）。
            Push::CallOk => self.call_ok(),
            Push::Retry {
                attempt,
                limit,
                class,
                message,
            } => {
                self.retry = Some(failure::retry_line(attempt, limit, &class, &message, texts));
            }
            Push::TurnEnded(reason) => self.end(reason, texts),
            Push::Clock(at) => self.clock.set(at),
            // 别处来的话、「空了告诉我」那一行要来处的名字，界面那一头写（`app/peers.rs`）。
            Push::Foreign { .. } | Push::PeerIdle { .. } => {}
            Push::CommandRan => self.settle(),
            Push::ToolsChanged {
                name,
                path,
                project: _,
                added,
            } => {
                let (line, mark, tone) = match added {
                    true => (&texts.tool_added, &texts.jobs.ok_mark, MarkTone::Good),
                    false => (&texts.tool_removed, &texts.jobs.stop_mark, MarkTone::Quiet),
                };
                let text = line.replace("{name}", &name);
                // 一轮进行中发现的也单独一行（CT-4d，项目主人 12-14 定）：照后台回报记进时间线的话，收起时只数成「1 条回报」，
                // 要点开才看得到；切开这一段时间线也要让人一眼看到。闲着时发现的原来就是单独一行，不变。
                self.marked_line(mark.clone(), tone, text, path);
            }
            Push::LoopStopped => {
                self.settle();
                self.push(Kind::Note, texts.loop_stopped.clone());
            }
            Push::ShellAsked(seq) => self.shell_asked(seq),
            Push::ShellRan(ran) => self.shell_ran(ran),
            Push::ShellLive { message, text } => self.shell_live(message, text),
        }
    }
}
