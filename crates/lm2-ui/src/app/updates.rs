//! 收引擎那边的消息（蓝图 `tui.md`「连核心」「正文」）：交给正文之前，界面这一头先办的几件——确认和提问归抽屉、
//! 没发出去的撤回来、只弹提示的拒绝、视口跟不跟、被退回的排队消息放回输入框。

use super::App;
use crate::core::{Block, Compaction, Push, Update};

impl App {
    /// 收一条引擎那边的消息。排队的消息被退回了，字放回输入框（`tui.md`「输入框」第 7、8 条）。
    pub fn core(&mut self, update: Update) {
        // 文件可能变了：记着的「文件在不在」全算过期，下次排到时重问（`local/probe.rs`）。
        if touches_files(&update) {
            crate::local::changed();
        }
        let update = match update {
            // 晚到的「文件在不在」改了什么：画一帧（排好的行照新的代数重排）。
            Update::Found => {
                self.screen.draw_now = true;
                return;
            }
            // 会话线程推来的（带着会话的编号，`Update::PushOf`）：切走了的那个会话的不画（`sessions/held.rs` 的 `left_behind`）。
            Update::PushOf { session, .. } if self.left_behind(&session) => return,
            Update::PushOf { push, .. } => Update::Push(push),
            // 第一句话以后交来的被忽略的几样（`checkup.rs`）。
            Update::Ignored(ignored) => return self.ignored_found(ignored),
            // 附了图片、这时的模型看不了图（`paste.rs`）。
            Update::ImagesUnseen => return self.images_unseen(),
            // `/model`、`/effort` 的框要的（`models.rs`、`effort.rs`）。
            Update::Choices(all) => return self.models_listed(all),
            // 后台取到了模型目录：`/model` 开着的再列一次（同拉到了供应商的列表，`models.rs` 的 `poll_lists`）。
            Update::CatalogArrived => return self.catalog_arrived(),
            Update::Efforts { reference, levels } => return self.efforts_listed(reference, levels),
            Update::EffortSet(level) => return self.effort_set(level),
            Update::Upcoming { model, effort } => return self.upcoming(model, effort),
            Update::DefaultEffort { reference, effort } => {
                return self.default_effort_known(&reference, effort);
            }
            Update::DefaultWritten(written) => return self.default_written(written),
            read @ Update::ReadBack { .. } => return self.read_back(read),
            // 点开的那一步的输出从日志读回来了（`outputs.rs`）。
            out @ Update::ToolOutput { .. } => return self.output_update(out),
            said @ Update::Spoken { .. } => return self.spoken_arrived(said),
            found @ Update::Changes { .. } => return self.changes_arrived(found),
            // 打开旧会话时补发的一块：一条条办，办完回一声（读日志的那一头才接着交）。
            Update::Replayed { pushes, done } => return self.replayed(pushes, &done),
            // 切进的子会话日志里的一块（`child.rs`）：同上。
            Update::Viewed {
                session,
                pushes,
                first,
                done,
            } => return self.viewed(&session, (pushes, first), &done),
            other => other,
        };
        // `/preset` 的列表、当前会话钉着的预设（`presets.rs`）。
        let Some(update) = self.preset_update(update) else {
            return;
        };
        // 要开的旧会话补完了（钟回到现在；读坏了的也照样交这一条）、引擎起不来：不等了，当场画（`sessions.rs`）。
        let filled = matches!(update, Update::Push(Push::Clock(None)) | Update::Failed(_));
        let caught = matches!(update, Update::Push(Push::Clock(None)));
        let pieces = self.talk.transcript.pieces().len();
        self.core_inner(update);
        if filled {
            self.opening_done();
        }
        // 补完了（不是开不成）：`-c`、`-s` 起来时排着的那一句照常发（`sessions/held.rs` 的 `send_held`）。
        if caught {
            self.send_held();
        }
        // 开了新的一段（上一段收完了）：底下几屏以外的放掉（打开旧会话时十几万条推送一路放下来，只留底下几屏）。
        if self.talk.transcript.pieces().len() != pieces {
            self.keep_window();
            // 「文件修改」那一页开着：选中的文件有改动落进了刚放掉的段的，向引擎要（`files_page.rs`）。
            if self.boxes.files_page.is_some() {
                self.ask_changes();
            }
        }
        // 落了盘、画不到的工具输出放掉（`outputs.rs`）。
        self.leave_outputs();
    }

    /// 打开旧会话时补发的一块（`Update::Replayed`）：一条条办，办完回一声，读日志的那一头才接着交下一块。那一头不在了的
    /// （读完了）不管。
    fn replayed(&mut self, pushes: Vec<Push>, done: &lm2_core::mpsc::Sender<()>) {
        for push in pushes {
            self.core(Update::Push(push));
        }
        if done.send(()).is_err() {}
    }

    /// [`App::core`] 办一条：界面那一头写进正文的（日志里没有，或者要界面的表才写得出来）钉住那一段，读回时不会丢。
    fn core_inner(&mut self, update: Update) {
        let mark = self.written();
        // 会话的账（`meter.rs`）：看着主会话、子会话都收。
        if self.meter_update(&update) {
            return;
        }
        // 切进去看着的子会话交来的（`child.rs`）；看着子会话时主会话来的照停放着的那一份办。
        if self.child_view_update(&update) {
            return;
        }
        let Some(update) = self.main_while_child(update) else {
            return;
        };
        // Ctrl+C、两下 Esc 打断、要退回还没开口的那一轮：这一轮结束了撤掉它，撤掉了放回输入框（`takeback.rs`）。
        self.takeback_on(&update);
        // 会话开好了：给人看的字照界面语言读一次（`human.rs`）。
        if matches!(update, Update::Ready(_)) {
            self.link.human = crate::human::Human::load(self.config.language.code());
        }
        // 会话的进出（`sessions.rs`）：列表、开了旧会话、开不了。
        if self.sessions_update(&update) {
            return self.pin_written(mark);
        }
        // 别处来的话、「空了告诉我」那一行（`peers.rs`）。
        if self.peers_update(&update) {
            return self.pin_written(mark);
        }
        // 后台任务、子会话推来的（`jobs.rs`）。
        if self.jobs_update(&update) {
            return self.pin_written(mark);
        }
        // 撤销成了（`undo.rs`）。
        if self.undone(&update) {
            return;
        }
        // 改名的回执（`rename.rs`）、导出的结果（`export.rs`）。
        if self.rename_update(&update) || self.export_update(&update) {
            return;
        }
        // 循环的回执、样子（`looping.rs`）。
        if self.loop_update(&update) {
            return self.pin_written(mark);
        }
        // 确认、提问归抽屉：交回 `true` 的不再往下走（`asking.rs`）。
        if self.asking_update(&update) {
            return self.pin_written(mark);
        }
        // 没发出去：先撤掉先画上的那句、字放回输入框，接着照一般的拒绝办。
        let update = match update {
            Update::Unsent { reason, message } => {
                self.take_back_unsent();
                Update::Refused { reason, message }
            }
            update => update,
        };
        // 这几种拒绝只弹提示框，不写进正文（`tui.md`「正文」第 9 条）：认得的写自己的短话。
        if let Update::Refused {
            reason: Some(reason),
            ..
        } = &update
            && let Some(hint) = self.config.text().refusal_hints.get(reason).cloned()
        {
            self.hint(hint, false);
            return;
        }
        // 限制了进行中那一段的高度就不放开视口（`tui.md`「正文」第 1 条、「时间线」第 20 条）。
        // 限制着的，一轮结束运行状态行收起时也按住不往下落。
        let release = crate::ui::release_on_fold(&self.config.timeline);
        if matches!(update, Update::Push(Push::TurnEnded(_))) {
            if release {
                self.screen.view.settle();
            } else {
                self.screen.view.hold();
            }
        }
        // 她开始下一步：长正文替人停着的，回到最底下接着跟（`tui.md`「正文」第 1 条）。
        if let Update::Push(Push::BlockStart { block, .. }) = &update
            && *block != Block::Text
        {
            self.screen.view.resume();
        }
        // 提前在后台压的：正文不写，弹「已触发上下文压缩」（「正文」第 9 条）。
        self.background_compaction(&update);
        // 清空了：像 Ctrl+L 一样清屏，「上下文已清空」在新的一屏顶上（「正文」第 9 条）。
        if matches!(update, Update::Push(Push::Compacted { clear: true })) {
            self.screen.view.clear();
        }
        // 撤销藏起了几轮：放开一次「只往下走」，上面的内容落下来补满，撤销那一行贴着底部（Miyu 2026-10-02 项目主人定）。
        let reverted = matches!(update, Update::Push(Push::Reverted { .. }));
        if reverted {
            self.screen.view.settle();
        }
        // 只在内存里的旁白（认不得的拒绝、没发出去的原因）日志里没有。
        let aside = matches!(update, Update::Refused { .. });
        let folds = self.talk.transcript.folds();
        // 开轮以前按过两下 `Esc`：正文收了这一轮的开头再打断（`takeback.rs`）。
        let stop = super::takeback::stops_on_start(self.talk.transcript.starting, &update);
        self.talk.transcript.update(update, self.config.text());
        if reverted {
            self.after_reverted();
        }
        if stop {
            self.stop_started_turn();
        }
        // 一段刚收起（她开口、一轮结束）：放开一次视口，收起留下的空白由上面的行补满（`tui.md`「正文」第 1 条）。
        if release && self.talk.transcript.folds() > folds {
            self.screen.view.settle();
        }
        // 被退回的排队消息连同粘贴块放回输入框（`takeback.rs`）。开旧会话、收补发时日志里的退回是以前的事：那时已经放回过输入框
        // （多半已经又发出去了），不再放（SH-8，2026-12-07 项目主人报：shell 里打断以后回车发出去，命令行里又出现一份；全屏
        // `-c`、`/sessions` 重开同样会把以前退回过的话塞进输入框）。
        let returned = self.talk.transcript.take_returned();
        if self.talk.opening == super::Opening::None {
            self.put_returned(returned);
        }
        if aside {
            self.pin_written(mark);
        }
    }

    /// 正文末尾现在是哪一条、一共几条：办一条前后比，变了就是写了东西。
    fn written(&self) -> (usize, Option<u64>) {
        let entries = &self.talk.transcript.entries;
        (entries.len(), entries.last().map(|e| e.id))
    }

    /// 办的那一条往正文里写了东西：新写的那几条记成旁白，放掉这一段时留下、读回时放回原处（帮手六十五：原来钉住整段，
    /// 不放）。没多出条目、末尾那一条却换了的（少见）照旧钉住最后一段。
    fn pin_written(&mut self, mark: (usize, Option<u64>)) {
        let now = self.written();
        if now == mark {
            return;
        }
        if now.0 > mark.0 {
            self.talk.transcript.aside_from(mark.0);
        } else {
            self.talk.transcript.pin_last();
        }
    }

    /// 没发出去（会话拒了）：撤掉先画上的那句，重做先藏掉的那一轮显示回来；输入框空着的话字放回去，编辑上一句的接着编辑
    /// （Miyu 终端 `app/redo.rs` 的 `take_back_unsent`）。
    fn take_back_unsent(&mut self) {
        self.talk.transcript.drop_unsent();
        let Some(unsent) = self.talk.unsent.take() else {
            return;
        };
        if let Some(turn) = unsent.turn {
            self.talk.transcript.show_turn(turn);
        }
        let Some(draft) = unsent.draft.filter(|_| self.typing.input.editor.is_empty()) else {
            return;
        };
        if let Some(original) = unsent.original {
            self.typing.input.start_edit(original);
        }
        self.typing.input.editor.set_draft(draft);
        // 没发出去的是跑命令的（`!` 打头）：回到跑命令的模式（「人自己跑命令 `!`」第 6 条）。
        self.typing.input.absorb_bang();
    }

    /// 提前在后台压：开始的那一刻弹「已触发上下文压缩」；没停下来等就换上了的那一刻弹（「正文」第 9 条，
    /// 2026-10-10 项目主人：「异步压缩的时候是不需要有任何提示的，可以给一个通知说：已触发上下文压缩，但是文中不要有」）。
    fn background_compaction(&mut self, update: &Update) {
        let Update::Push(Push::Compaction(push)) = update else {
            return;
        };
        let say = match push {
            Compaction::Started => {
                self.talk.compaction_announced = true;
                true
            }
            Compaction::Done { prepared: true, .. } if !self.talk.transcript.compacting_shown() => {
                !std::mem::take(&mut self.talk.compaction_announced)
            }
            Compaction::Done { .. } | Compaction::Failed(_) => {
                self.talk.compaction_announced = false;
                false
            }
            _ => false,
        };
        if say {
            let text = self.config.text().compaction.triggered.clone();
            self.hint(text, true);
        }
    }
}

/// 这一条做完以后文件可能变了：工具做完、人跑的命令做完、后台命令结束、开了新的一轮（子代理的也算）。
fn touches_files(update: &Update) -> bool {
    let push = match update {
        Update::Push(push) | Update::PushOf { push, .. } | Update::Child { push, .. } => push,
        _ => return false,
    };
    matches!(
        push,
        Push::ToolResult { .. } | Push::ShellRan(_) | Push::JobEnded(_) | Push::TurnStarted(..)
    )
}
