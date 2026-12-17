//! 回合交出的事（`lm2_core::turn::Event`）当场变成界面要画的推送（T11 第一批）。次序照旧程序（`core/push.rs`、
//! `core/push/transient.rs`、`core/push/usage.rs` 读旧内核的事件的先后）：
//!
//! - 一次请求：发出去时「带上了第几条为止」（`Sent`）；回答里每开一块先交「听到了第几条为止」（`Heard`，排着的话照它挪进正文）
//!   再交「一块开始」，字一段段交（`Delta`）；说完了每一块「收全了」，再是这一次是哪个模型说的（`Model`）、调了哪几件工具
//!   （`Calls`）、用量（`Usage`）、出字的速度（`Speed`）、「成了」（`CallOk`）。
//! - 出了能再来的错：「出错了」（`CallFailed`）、「等一会再来」（`Retry`）。
//! - 一步跑完：结果（`ToolResult`）。
//! - 一轮结束（[`Relay::end`]）：出错的先交那一次的错，再交「一轮结束了」。
//!
//! 一次请求里的块照出现的先后编号（思考、回答、每一次调用各一块）。OpenAI Chat 的流不报一块什么时候完，同旧程序的驱动，整个
//! 回答收完才一起报「收全了」；界面开新的一块时自己收起前面的。

use std::sync::Arc;

use lm2_core::tools;
use lm2_core::turn::{Cancel, Event, Failure, Outcome};

use super::live::Ctx;
use super::push;
use crate::compat::event::Said;
use crate::core::{Block, CallError, Compaction, EndReason, Push, ToolStatus, Usage};

/// 这一次请求里开着的一块是什么。
#[derive(Clone, Copy, PartialEq, Eq)]
enum Kind {
    Reasoning,
    Text,
    /// 第几次调用（`tool_calls` 的 `index`）。
    Call(usize),
}

/// 一轮里跟着回合交出的事。
pub(super) struct Relay {
    ctx: Arc<Ctx>,
    cancel: Cancel,
    /// 这一次请求带上了日志的前几行。
    seen: u64,
    /// 这一次请求里开过的块，下标就是块的编号。
    blocks: Vec<Kind>,
    /// 正在跑的那一步给人看的名字（MCP 服务给的 `title`，阶段 3）：结果里记下，界面照它写。
    title: Option<String>,
    /// 正在跑的那一步参数里的 `description`（派出去的后台任务的标题，阶段 3 P2）。
    described: String,
    /// 这一次请求里回答的字开过的几块：块的编号、从流着交来的字的第几个字节起；一共交来了多少字节（回答后面编的下一轮截掉时照它
    /// 截短那几块，`lm2_core` 的 `turn/forged.rs`）。
    texts: Vec<(u64, usize)>,
    streamed: usize,
    /// 开这一轮的那一句的序号：它和它以前的不算中途带上的（`Shared::sent`，WD-1）。
    opener: u64,
}

impl Relay {
    pub fn new(ctx: Arc<Ctx>, cancel: Cancel) -> Relay {
        Relay {
            ctx,
            cancel,
            seen: 0,
            blocks: Vec::new(),
            title: None,
            described: String::new(),
            texts: Vec::new(),
            streamed: 0,
            opener: 0,
        }
    }

    /// 这一轮由第 `trigger` 条开（WD-1：它和它以前的那几句被带上以后照旧不能退回）。
    pub fn opened_by(mut self, trigger: u64) -> Relay {
        self.opener = trigger;
        self
    }

    /// 同 [`Relay::event`]，一步开始时照这个会话的 MCP 服务查它给人看的名字（服务给了 `title` 的）。
    pub fn event_in(&mut self, e: Event<'_>, conn: &lm2_core::turn::Conn) {
        if let Event::Step { name, .. } = &e {
            self.title = conn.mcp_servers().and_then(|servers| servers.title(name));
        }
        self.event(e);
    }

    fn push(&self, one: Push) {
        push(&self.ctx.deliver, one);
    }

    /// 开一块：先交「听到了第几条为止」，再交「一块开始」。交回块的编号。
    fn open(&mut self, kind: Kind, block: Block) -> u64 {
        let index = self.blocks.len() as u64;
        // 这一次请求回了头一段：带上的话退不回了（WD-1）。
        if index == 0 {
            self.ctx.shared().sent.clear();
        }
        self.blocks.push(kind);
        self.push(Push::Heard(self.seen));
        self.push(Push::BlockStart { index, block });
        index
    }

    /// 一段思考、回答的字：接在最近那一块后面，最近那一块不是这一种的另开一块。
    fn words(&mut self, kind: Kind, text: &str) {
        let index = match self.blocks.last() {
            Some(&last) if last == kind => self.blocks.len() as u64 - 1,
            _ => {
                let block = if kind == Kind::Text {
                    Block::Text
                } else {
                    Block::Reasoning
                };
                let index = self.open(kind, block);
                if kind == Kind::Text {
                    self.texts.push((index, self.streamed));
                }
                index
            }
        };
        if kind == Kind::Text {
            self.streamed += text.len();
        }
        self.push(Push::Delta {
            index,
            text: text.to_owned(),
        });
    }

    pub fn event(&mut self, e: Event<'_>) {
        match e {
            Event::Request { seen, changed } => {
                self.seen = seen;
                self.blocks.clear();
                self.texts.clear();
                self.streamed = 0;
                // 带上了的就不算排着了。这一次一个字还没回的时候，一轮中途带上的还退得回（`sent`，WD-1），回了字以后不能再退回
                // （`already_heard`）。回报同样算听到了（阶段 3 P2），不能退回。
                //
                // 这一轮已经被打断了的不带（AF-4，2026-12-07 帮手一百四十六）：撤掉重发的那一次在打断以前过了「没被打断」那一道、
                // 打断以后才走到这里，请求发不出去（连接一接就因为取消了交回错），话却被记成带上了；这一轮收尾时 `sent` 清掉，
                // `unheard` 里又没有它，不再开下一轮，那一句话没人回应。看取消和打断在同一把锁里（`live/brake.rs` 拿着它打断），
                // 要么先看到打断（不带，收尾以后照它开下一轮），要么先带上（打断照带上了的办）。
                let mut shared = self.ctx.shared();
                if !self.cancel.is_cancelled() {
                    let opener = self.opener;
                    let taken: Vec<u64> = (shared.unheard.iter())
                        .copied()
                        .filter(|&s| s <= seen && s > opener)
                        .collect();
                    shared.sent.extend(taken);
                    shared.unheard.retain(|&s| s > seen);
                    shared.wakers.retain(|&s| s > seen);
                }
                drop(shared);
                self.push(Push::Sent {
                    seen,
                    changed,
                    summary: false,
                });
            }
            Event::Reasoning(t) => self.words(Kind::Reasoning, t),
            Event::Text(t) => self.words(Kind::Text, t),
            Event::Call { index, name } => {
                self.open(Kind::Call(index), Block::ToolCall(name.to_owned()));
            }
            Event::CallArgs { index, text } => {
                if let Some(at) = self.blocks.iter().position(|&k| k == Kind::Call(index)) {
                    self.push(Push::Delta {
                        index: at as u64,
                        text: text.to_owned(),
                    });
                }
            }
            Event::Replied {
                reply,
                first_ms,
                ms,
                cut,
            } => {
                for index in 0..self.blocks.len() as u64 {
                    self.push(Push::BlockEnd(index));
                }
                // 回答后面编的下一轮截掉了（同旧程序 `model.called` 的 `cut`，先于用量交）：屏上那几块截短。
                if let Some(at) = cut {
                    let cuts = self.cuts(at);
                    if !cuts.is_empty() {
                        self.push(Push::Cut(cuts));
                    }
                }
                let now = self.ctx.now();
                self.push(Push::Model {
                    endpoint: now.provider,
                    model: now.model,
                });
                self.push(Push::Calls(
                    reply.calls.iter().map(|c| c.id.clone()).collect(),
                ));
                let u = &reply.usage;
                self.charge(u);
                if u.output > 0 {
                    self.push(Push::Speed {
                        output: u.output,
                        ms: ms.saturating_sub(first_ms.unwrap_or(0)),
                    });
                }
                self.push(Push::CallOk);
            }
            Event::Retry {
                attempt,
                limit,
                failure,
                spent,
            } => {
                // 断掉的那一次报了的用量照样算进账（同旧程序每一次请求的 `model.called` 都交用量）。
                if *spent != lm2_core::record::Usage::default() {
                    self.charge(spent);
                }
                self.push(Push::CallFailed(call_error(failure)));
                self.push(Push::Retry {
                    attempt: u64::from(attempt),
                    limit: u64::from(limit),
                    class: failure.class.to_owned(),
                    message: failure.detail.clone(),
                });
            }
            Event::Step { args, .. } => self.described = tools::description(args),
            // 经通道来的内层调用（CT-1）：外层那一步下面照原生工具的样子画一步（CT-5）。
            e @ (Event::Inner { .. } | Event::InnerDone { .. }) => {
                if let Some(push) = inner_event(&e, None, self.cancel.is_cancelled()) {
                    self.push(push);
                }
            }
            // 压缩（阶段 2 块三）：进度一行原地刷新，压好了换成结果；摘要请求的用量算进累计。
            Event::Compacting {
                written,
                expected,
                manual,
            } => self.push(Push::Compaction(Compaction::Progress {
                written,
                expected: Some(expected),
                manual: Some(manual),
            })),
            Event::Compacted {
                before,
                after,
                usage,
                prepared,
            } => {
                self.aside(usage);
                self.push(Push::Compaction(Compaction::Done {
                    before,
                    after,
                    prepared,
                }));
                self.push(Push::Compacted { clear: false });
                self.ctx.report_meter();
            }
            // 提前在后台压（阶段 3）：开始了弹一句提示；没换上就扔掉了的那一次照辅助请求算进账。
            Event::Prepare(lm2_core::turn::Prepare::Started) => {
                self.push(Push::Compaction(Compaction::Started));
            }
            Event::Prepare(lm2_core::turn::Prepare::Spent(usage)) => {
                self.aside(usage);
                self.ctx.report_meter();
            }
            Event::CompactFailed { failure, .. } => {
                self.push(Push::Compaction(Compaction::Failed(call_error(failure))));
            }
            // 自动压缩连着没成、压完很快又到线（帮手一百零四），暂停了（帮手九十二，A-2）：写一行为什么（同旧程序
            // `context.compaction_paused`；压完很快又到线的不报是哪一条最大，照「自动压缩已暂停」那一句写）。
            Event::CompactPaused { failures } => {
                self.push(Push::Compaction(Compaction::Paused {
                    reason: if failures.is_some() {
                        "failures"
                    } else {
                        "too_large"
                    }
                    .to_owned(),
                    failures: failures.map(u64::from),
                    entry: None,
                }));
            }
            // 给人看的一句提示（MCP 服务的工具过了上限没收全，审计 L-6）：弹提示框，不写进正文（同 `/loop` 的回执）。
            Event::ToolsChanged {
                name,
                path,
                project,
                added,
            } => self.push(Push::ToolsChanged {
                name: name.to_owned(),
                path: path.display().to_string(),
                project,
                added,
            }),
            Event::Notice(said) => {
                let _ = (self.ctx.deliver)(crate::core::Update::Said(human(said)));
            }
            Event::StepDone {
                id,
                ok,
                output,
                said,
            } => {
                let status = status(ok, self.cancel.is_cancelled(), said.map(|s| s.key));
                let title = self.title.take();
                self.push(Push::ToolResult {
                    call_id: id.to_owned(),
                    status,
                    // 引擎交来的就是整份（不再拷一份，帮手五十八）。
                    text: output,
                    said: said.map(human),
                    // 服务给的 `title` 不分语言：记在 `en` 下，别的语言没写的照它（同旧程序）。
                    display: title
                        .map(|title| ("en".to_owned(), title))
                        .into_iter()
                        .collect(),
                    detail: None,
                });
                // 派出去了一个后台任务（阶段 3 P2）：跟在那一步的结果后面（同旧程序 `job.started` 的效果）。
                if let Some(job) = said.and_then(tools::started_job) {
                    let title = std::mem::take(&mut self.described);
                    self.push(Push::JobStarted(crate::core::JobStart {
                        call_id: id.to_owned(),
                        job: job.to_owned(),
                        agent: false,
                        title,
                        session: None,
                        fork: false,
                        at: None,
                    }));
                }
            }
        }
    }

    /// 一次请求的用量算进账、交给界面。
    fn charge(&self, u: &lm2_core::record::Usage) {
        self.ctx.shared().tally.add(u);
        self.ctx.report_meter();
        self.push(Push::Usage(Usage {
            uncached: u.input.saturating_sub(u.cache_read + u.cache_write),
            cache_read: u.cache_read,
            cache_write: u.cache_write,
            output: u.output,
            aux: 0,
        }));
        self.bill(u);
    }

    /// 一次辅助请求（压缩的摘要请求、扔掉的提前压缩）的用量算进账、交给界面。
    fn aside(&self, u: &lm2_core::record::Usage) {
        self.ctx.shared().tally.add_aside(u);
        if *u != lm2_core::record::Usage::default() {
            self.push(aux_usage(u));
        }
        self.bill(u);
    }

    /// 子代理的会话（阶段 3 P1）：这一次花了多少另交一笔，界面算进主会话的账（SU-1 起辅助请求也交，同 `session_usage` 读的日志）。
    fn bill(&self, u: &lm2_core::record::Usage) {
        if self.ctx.role.is_some() && *u != lm2_core::record::Usage::default() {
            let cost = self.ctx.shared().tally.cost_of(u);
            self.push(Push::Billed(cost.map(|(currency, amount)| {
                (currency, crate::compat::event::Real::new(amount))
            })));
        }
    }

    /// 从流着交来的字的第 `at` 个字节起截掉：每一块回答的字截到哪（块的编号、这一块里的第几个字节），没截到的块不算。
    fn cuts(&self, at: usize) -> Vec<(u64, usize)> {
        let ends = self
            .texts
            .iter()
            .skip(1)
            .map(|t| t.1)
            .chain([self.streamed]);
        self.texts
            .iter()
            .zip(ends)
            .filter(|&(_, end)| at < end)
            .map(|(&(index, start), _)| (index, at.saturating_sub(start)))
            .collect()
    }

    /// 一轮结束：`outcome` 是回合怎么停的；没跑到模型那一步（`!` 命令被打断）的是 `None`。
    pub fn end(&self, outcome: Option<&Outcome>) {
        use lm2_core::turn::End;
        let reason = match outcome.map(|o| (o.end, o.failure.as_ref())) {
            Some((End::Completed, _)) => EndReason::Completed,
            // 到线自动压缩没成的（`breaker.rs`）：压缩失败那一行说过了，不另写一行出错（同旧程序：摘要请求的错不算这一轮的错）。
            Some((End::Failed, Some(f))) if f.class == lm2_core::turn::breaker::CLASS => {
                EndReason::Error
            }
            Some((End::Failed, failure)) => {
                let failure = failure.map_or_else(
                    || CallError {
                        class: "other".to_owned(),
                        message: String::new(),
                        status: None,
                        retry_after_ms: None,
                    },
                    call_error,
                );
                self.push(Push::CallFailed(failure));
                EndReason::Error
            }
            _ => EndReason::Interrupted,
        };
        self.push(Push::TurnEnded(reason));
        self.ctx.report_meter();
        // macOS 上一轮里拼请求、读回答放掉的，分配器留着不还、照旧算在 `phys_footprint` 里：一轮结束时让它还（同旧版 LM-46 在
        // 一阵推送安静下来以后还；这里不起定时器，闲着时什么都不做）。别的系统上分配器自己会还。
        #[cfg(target_os = "macos")]
        let _released = lm2_macmem::trim();
    }
}

/// 一步的结果是哪一种（同旧内核的 `tool.result` 的 `status`）：没做成的照给人看的那一句分（被拒、跳过，
/// [`tools::guard::unrun`]）；别的打断了的是「打断」，不然是「出错」。
pub(super) fn status(ok: bool, cancelled: bool, said: Option<&str>) -> ToolStatus {
    use tools::guard::{Unrun, unrun};
    match said.and_then(unrun) {
        _ if ok => ToolStatus::Ok,
        Some(Unrun::Denied) => ToolStatus::Denied,
        Some(Unrun::Skipped) => ToolStatus::Skipped,
        None if cancelled => ToolStatus::Cancelled,
        None => ToolStatus::Error,
    }
}

/// 回合的错写成界面的样子：原话以 `HTTP 状态码:` 打头的取出状态码。
pub(super) fn call_error(failure: &Failure) -> CallError {
    let status = failure
        .detail
        .strip_prefix("HTTP ")
        .and_then(|rest| rest.split(':').next())
        .and_then(|code| code.parse().ok());
    CallError {
        class: failure.class.to_owned(),
        message: failure.detail.clone(),
        status,
        // 供应商说要等多久（`Retry-After` 这些，帮手四十三）：那一句照它说「约 N 分钟后恢复」。
        retry_after_ms: failure.wait_ms,
    }
}

/// 工具给人看的那一句写成界面的说法：编号前面接 `software/basesystem/`，管着的数是 1 的再接 `/one`（`human.rs` 照它查）。
fn human(said: &tools::Said) -> Said {
    let mut key = said_key(said.key);
    if said.one {
        key.push_str("/one");
    }
    Said {
        key,
        fields: said
            .fields
            .iter()
            .map(|(k, v)| ((*k).to_owned(), v.clone()))
            .collect(),
    }
}

/// 编号写成界面查的那一格：自带的工具的接 `software/basesystem/`；替工具写的几句（MCP 服务起不来、超时这些，阶段 3）本来就是
/// `core/tool-results/…`，照原样。
pub(super) fn said_key(key: &str) -> String {
    match key.starts_with("core/") || key.starts_with("software/") {
        true => key.to_owned(),
        false => format!("software/basesystem/{key}"),
    }
}

/// 辅助请求（摘要，旧程序 `model.called` 带 `purpose`）的用量：界面算进累计，不算上下文、缓存、速度（阶段 2 块四）。
pub(super) fn aux_usage(u: &lm2_core::record::Usage) -> Push {
    Push::AuxUsage(Usage {
        uncached: u.input.saturating_sub(u.cache_read + u.cache_write),
        cache_read: u.cache_read,
        cache_write: u.cache_write,
        output: u.output,
        aux: 0,
    })
}

mod inner;
pub(super) use inner::{inner_event, inner_push};

#[cfg(test)]
mod tests;
