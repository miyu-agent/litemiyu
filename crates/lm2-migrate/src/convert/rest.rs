//! 回答以外的几种：工具结果（照调用的先后写，旧程序照到达的先后记、拼请求时照调用的先后排）、问人确认和问人、回合结束、撤回、
//! 恢复、退回排队的话、压缩、换模型和思考强度、后台命令和子代理的回报、等的会话空了的通知；附的图、策略快照里的技能列表。

use std::collections::HashMap;
use std::io;
use std::path::{Path, PathBuf};

use lm2_core::drivers::media::Image;
use lm2_core::record::{self, Compaction};
use lm2_core::tools::Said;
use lm2_core::tools::ask_user::Response;

use super::Convert;
use crate::json;
use crate::old::{Event, time};
use crate::skeleton;

/// 一步里收着的工具结果：照调用的先后（新编号）、收到的（编号、序号、时刻、记录）。
#[derive(Default)]
pub struct Results {
    order: Vec<String>,
    got: Vec<(String, u64, u64, Vec<u8>)>,
}

/// 旧程序写的「Entries 1-<序号> were compacted.」照事件的序号说，新主干的 `history` 照日志的行数说（同一份
/// `compaction/notes-retrieve.txt`，主程序填压缩那一条的 `upto`）：只把那个数换成新日志的行数，字一个不动；没有这一句的（写法
/// 不是这样的）原样留着。
fn renumber_retrieve(notes: &mut String, old: u64, lines: usize) {
    let from = format!("Entries 1-{old} were compacted.");
    if let Some(at) = notes.find(&from) {
        notes.replace_range(
            at..at + from.len(),
            &format!("Entries 1-{lines} were compacted."),
        );
    }
}

impl Results {
    pub fn expect(&mut self, order: Vec<String>) {
        self.order = order;
    }
}

/// 一个 blob 在哪（同旧程序 `store/blob.rs`、新主干 `drivers/media.rs` 的 `blob_path`）：`sha256:` 后面的十六进制。
fn blob(blobs: &Path, hash: &str) -> PathBuf {
    let hex = hash.strip_prefix("sha256:").unwrap_or(hash);
    lm2_core::drivers::media::blob_path(blobs, hex)
}

/// 策略快照里冻着的技能列表：`Some(None)` 是一个都没有，`None` 是不写这一条（无功能的会话、读不到快照的、快照里没有这一格的）。
pub fn skills(blobs: &Path, policy: &str, bare: bool) -> Option<Option<String>> {
    if bare || policy.is_empty() {
        return None;
    }
    let text = std::fs::read(blob(blobs, policy)).ok()?;
    let raw = json::get(&text, "skills")?;
    Some(json::text(raw))
}

/// 策略快照里的一个数（`peers.watch_hours` 这种）；没有的照 `fallback`。
fn policy_number(blobs: &Path, policy: &str, path: &[&str], fallback: u64) -> u64 {
    let Ok(text) = std::fs::read(blob(blobs, policy)) else {
        return fallback;
    };
    let mut raw: &[u8] = &text;
    for key in path {
        match json::get(raw, key) {
            Some(v) => raw = v,
            None => return fallback,
        }
    }
    json::u64_of(raw).unwrap_or(fallback)
}

/// 一句话附的图（`blocks` 里 `image` 那几块）。附的文件（PDF 等）新主干没有对应物，不带。
pub fn images(body: &[u8]) -> Vec<Image> {
    let mut out = Vec::new();
    if let Some(list) = json::get(body, "blocks") {
        json::array(list, &mut |b| {
            if json::get_text(b, "type").as_deref() != Some("image") {
                return;
            }
            let n = |k: &str| {
                json::get(b, k)
                    .and_then(json::u64_of)
                    .map_or(0, |v| v as u32)
            };
            let hash = json::get_text(b, "blob").unwrap_or_default();
            out.push(Image {
                blob: hash.strip_prefix("sha256:").unwrap_or(&hash).to_owned(),
                media_type: json::get_text(b, "media_type").unwrap_or_default(),
                name: json::get_text(b, "name"),
                path: json::get_text(b, "path"),
                width: n("width"),
                height: n("height"),
            });
        });
    }
    out
}

/// 给人看的那一句的编号换成新主干的写法：内置工具的去掉 `software/basesystem/`，单数的写法（编号接 `/one`）换成 `one`（界面照
/// `shell/background`、`agent/started` 这几个编号认出派出去的后台任务）。别的（`core/…`、别的软件包的）原样。
fn said_key(key: &str) -> (&str, bool) {
    let Some(rest) = key.strip_prefix("software/basesystem/") else {
        return (key, false);
    };
    match rest.strip_suffix("/one") {
        Some(base) if base.contains('/') => (base, true),
        _ => (rest, false),
    }
}

/// 一串行号连成的几段 `[从, 到)`。
fn runs(mut lines: Vec<usize>) -> Vec<(usize, usize)> {
    lines.sort_unstable();
    lines.dedup();
    let mut out: Vec<(usize, usize)> = Vec::new();
    for l in lines {
        match out.last_mut() {
            Some((_, to)) if *to == l => *to = l + 1,
            _ => out.push((l, l + 1)),
        }
    }
    out
}

impl Convert<'_> {
    pub(super) fn tool_result(&mut self, e: &Event<'_>) -> io::Result<()> {
        let b = e.body;
        let old = json::get_text(b, "call_id").unwrap_or_default();
        let (id, name) = self
            .calls
            .get(&old)
            .cloned()
            .unwrap_or((old, String::new()));
        let status = json::get_text(b, "status").unwrap_or_default();
        let output = skeleton::words(b);
        let mut said = None;
        if let Some(h) = json::get(b, "human") {
            let key = json::get_text(h, "key").unwrap_or_default();
            let mut fields: Vec<(&'static str, String)> = Vec::new();
            let mut raw_fields = Vec::new();
            if let Some(f) = json::get(h, "fields") {
                json::object(f, &mut |k, v| {
                    raw_fields.push((k.to_owned(), json::text(v).unwrap_or_default()))
                });
            }
            for (k, v) in raw_fields {
                fields.push((self.intern(&k), v));
            }
            // 派子代理的那一句：新主干另记子会话、是不是 fork（界面照它点进去），旧程序记在效果里。
            if let Some(fx) = json::get(b, "effects") {
                json::array(fx, &mut |f| {
                    if json::get_text(f, "kind").as_deref() != Some("job.started") {
                        return;
                    }
                    if let Some(s) = json::get_text(f, "session") {
                        fields.push(("session", s));
                    }
                    if json::get(f, "fork").is_some_and(json::yes) {
                        fields.push(("fork", "true".to_owned()));
                    }
                });
            }
            // fork 的子会话一开头替父会话那一步的调用记的占位结果：新主干不记给人看的那一句。
            if key != "core/tool-results/forked" {
                let (key, one) = said_key(&key);
                said = Some(Said {
                    key: self.intern(key),
                    fields,
                    one,
                });
            }
        }
        // 交回的图、读写过的文件（2026-11-27 帮手四十一：新主干的工具结果有了这两格）：图照你说的话的那一格转；`file.read` 记读的
        // 时候的哈希，`file.changed` 记改后的（[`lm2_core::tools::seen`]），哈希去掉 `sha256:`。`file.trashed` 新主干没有对应的工具，
        // 不转。
        let images = images(b);
        let mut files = Vec::new();
        if let Some(fx) = json::get(b, "effects") {
            json::array(fx, &mut |f| {
                let hash = match json::get_text(f, "kind").as_deref() {
                    Some("file.read") => json::get_text(f, "hash"),
                    Some("file.changed") => json::get_text(f, "after"),
                    _ => None,
                };
                if let (Some(path), Some(hash)) = (json::get_text(f, "path"), hash) {
                    let hex = hash.strip_prefix("sha256:").unwrap_or(&hash).to_owned();
                    files.push((PathBuf::from(path), hex));
                }
            });
        }
        let rec = record::tool_with(
            &id,
            &name,
            status == "ok",
            &output,
            said.as_ref(),
            status == "cancelled",
            &images,
            &files,
        );
        self.tools.got.push((id, e.seq, e.at, rec));
        let all = !self.tools.order.is_empty()
            && self
                .tools
                .order
                .iter()
                .all(|want| self.tools.got.iter().any(|(id, ..)| id == want));
        if all { self.flush_tools(false) } else { Ok(()) }
    }

    /// 收着的工具结果照调用的先后写（没在这一步里调的排在后面，照收到的先后）。
    pub(super) fn flush_tools(&mut self, _force: bool) -> io::Result<()> {
        let mut got = std::mem::take(&mut self.tools.got);
        let order = std::mem::take(&mut self.tools.order);
        got.sort_by_key(|(id, seq, ..)| {
            (
                order.iter().position(|o| o == id).unwrap_or(usize::MAX),
                *seq,
            )
        });
        for (_, seq, at, rec) in got {
            self.emit(seq, rec, at)?;
        }
        Ok(())
    }

    pub(super) fn asking(&mut self, e: &Event<'_>) -> io::Result<()> {
        let b = e.body;
        let old = json::get_text(b, "call_id").unwrap_or_default();
        let id = self
            .calls
            .get(&old)
            .map_or(old.clone(), |(id, _)| id.clone());
        let rec = match e.kind.as_str() {
            "tool.approval_requested" => {
                let hazard = json::get(b, "detail").and_then(|d| json::get_text(d, "hazard"));
                let expires = json::get_text(b, "expires_at").and_then(|t| time::parse_ms(&t));
                record::ask(&id, hazard.as_deref(), expires)
            }
            "tool.approval_decided" => {
                let decision = json::get_text(b, "decision").unwrap_or_default();
                let reason = json::get_text(b, "reason");
                // 到点没人确认、内核替人拒的（`by` 是内核）是 `expired`；本会话、这个工作区都允许的新主干没有，照允许这一次。
                let decision = match decision.as_str() {
                    "deny" if e.by.kind == "kernel" => "expired",
                    "deny" => "deny",
                    _ => "once",
                };
                record::answer(
                    &id,
                    decision,
                    reason.as_deref().filter(|_| decision == "deny"),
                    None,
                )
            }
            "question.asked" => record::ask(&id, None, None),
            _ => {
                let mut answers = Vec::new();
                if let Some(list) = json::get(b, "answers") {
                    json::array(list, &mut |a| {
                        let mut picked = Vec::new();
                        if let Some(p) = json::get(a, "picked") {
                            json::array(p, &mut |v| picked.extend(json::text(v)));
                        }
                        answers.push(Response {
                            picked,
                            text: json::get_text(a, "text"),
                            notes: json::get_text(a, "notes"),
                            ..Response::default()
                        });
                    });
                }
                record::answer(&id, "answered", None, Some(&answers))
            }
        };
        self.emit(e.seq, rec, e.at)
    }

    pub(super) fn ended(&mut self, e: &Event<'_>) -> io::Result<()> {
        // 没等到结果的 `!` 命令（旧程序崩了、载入时补的）：照没跑完写。
        let mut left: Vec<(u64, String)> = self.shells.drain().collect();
        left.sort();
        for (message, command) in left {
            let ran = lm2_core::bang::Ran {
                reason: Some("aborted"),
                ..lm2_core::bang::Ran::default()
            };
            let block = lm2_core::bang::block(&command, &ran);
            let rec = record::shell(&block, self.context(message), &command, &ran);
            self.emit(message, rec, e.at)?;
        }
        let reason = json::get_text(e.body, "reason").unwrap_or_else(|| "completed".to_owned());
        // fork 的子会话接过来的那一轮（旧程序记 `forked`）：新主干不记这一条（同新主干自己派的 fork）。
        if reason == "forked" {
            self.failure = None;
            return Ok(());
        }
        let failure = self.failure.take().filter(|_| reason == "error");
        let rec = record::end(
            &reason,
            failure.as_ref().map(|(c, m)| (c.as_str(), m.as_str())),
        );
        self.calls.clear();
        self.emit(e.seq, rec, e.at)
    }

    pub(super) fn reverted(&mut self, e: &Event<'_>) -> io::Result<()> {
        let Some(taken) = self.sk.history.reverted.get(&e.seq) else {
            return Ok(());
        };
        let skips = runs(taken.iter().filter_map(|&s| self.line_of(s)).collect());
        let Some(&(from, _)) = skips.first() else {
            return Ok(());
        };
        let turn = from as u64 + 1;
        let cause = e
            .cause
            .as_deref()
            .filter(|c| self.sk.resent.contains(*c))
            .map(|c| {
                let new = format!("redo-{turn}-{}", e.at);
                self.redo.insert(c.to_owned(), new.clone());
                new
            });
        self.undone.insert(e.seq, (turn, skips.clone()));
        self.emit(
            e.seq,
            record::revert_by(turn, &skips, cause.as_deref()),
            e.at,
        )
    }

    pub(super) fn unreverted(&mut self, e: &Event<'_>) -> io::Result<()> {
        let Some(from) = self.sk.history.restored.get(&e.seq) else {
            return Ok(());
        };
        let Some((turn, skips)) = self.undone.get(from).cloned() else {
            return Ok(());
        };
        self.emit(e.seq, record::unrevert(turn, &skips), e.at)
    }

    pub(super) fn withdrawn(&mut self, e: &Event<'_>) -> io::Result<()> {
        let Some(gone) = self.sk.history.withdrawn.get(&e.seq) else {
            return Ok(());
        };
        let skips = runs(gone.iter().filter_map(|&s| self.line_of(s)).collect());
        if skips.is_empty() {
            return Ok(());
        }
        self.emit(e.seq, record::withdraw(&skips), e.at)
    }

    pub(super) fn compacted(&mut self, e: &Event<'_>) -> io::Result<()> {
        let b = e.body;
        let upto = json::get(b, "upto").and_then(json::u64_of).unwrap_or(0);
        let mut notes = json::get_text(b, "notes").unwrap_or_default();
        if let Some(list) = json::get(b, "restored") {
            json::array(list, &mut |f| {
                let path = json::get_text(f, "path").unwrap_or_default();
                let hash = json::get_text(f, "blob").unwrap_or_default();
                // 取不到原文的那一份整块不写（同旧程序）。
                if let Ok(text) = std::fs::read_to_string(blob(&self.blobs, &hash)) {
                    notes.push_str(&lm2_core::migrate::restored_block(&path, &text));
                }
            });
        }
        let lines = self.lines_before(upto + 1);
        renumber_retrieve(&mut notes, upto, lines);
        let c = Compaction {
            upto: lines,
            trigger: json::get_text(b, "trigger").unwrap_or_else(|| "auto".to_owned()),
            summary: json::get_text(b, "summary").unwrap_or_default(),
            instructions: json::get_text(b, "instructions"),
            notes,
            // 旧程序不记压之前、压完估的用量：照那一次摘要请求的输入、输出写（清空的是 0）。
            before: self.summary.map_or(0, |s| s.0),
            after: self.summary.take().map_or(0, |s| s.1),
        };
        self.emit(e.seq, record::compact(&c), e.at)?;
        if let Some(refill) = self.sk.refills.get(&e.seq) {
            self.emit(
                e.seq,
                lm2_core::prompt::refreshed_record(&refill.text, None),
                e.at,
            )?;
        }
        Ok(())
    }

    /// 回合当中注入的「回复被截断」「写到了输出上限」：新主干记一条 `cut`。别的注入在第一遍里接进了那一句话的 `context`。
    pub(super) fn cut(&mut self, e: &Event<'_>) -> io::Result<()> {
        let rec = match self.sk.cuts.get(&e.seq).map(String::as_str) {
            Some("reply_cut") => lm2_core::migrate::reply_cut(),
            Some("output_limit") => lm2_core::migrate::output_limit(),
            _ => return Ok(()),
        };
        self.emit(e.seq, rec.to_vec(), e.at)
    }

    pub(super) fn policy(&mut self, e: &Event<'_>) -> io::Result<()> {
        let b = e.body;
        if let Some(m) = json::get_text(b, "model") {
            self.emit(e.seq, record::model(&m), e.at)?;
        }
        // 只跟着某一个模型的思考强度（`effort.model` 写了的）不是会话的，新主干照配置走，不记。
        if let Some(effort) = json::get(b, "effort")
            && json::get(effort, "model").is_none()
        {
            let level = json::get_text(effort, "level");
            self.emit(e.seq, record::effort(level.as_deref()), e.at)?;
        }
        Ok(())
    }

    pub(super) fn report(&mut self, e: &Event<'_>) -> io::Result<()> {
        let b = e.body;
        let job = json::get_text(b, "job").unwrap_or_default();
        let title = self
            .sk
            .jobs
            .get(&job)
            .map(|j| j.title.clone())
            .unwrap_or_default();
        let hidden = self.sk.hidden.contains(&e.seq);
        let n = |k: &str| json::get(b, k).and_then(json::u64_of);
        let i = |k: &str| json::get(b, k).and_then(json::i64_of).map(|v| v as i32);
        let rec = match e.kind.as_str() {
            "job.reported" => {
                let reason = json::get_text(b, "reason").unwrap_or_default();
                let stored = json::get(b, "output").is_some();
                let ended = lm2_core::migrate::JobEnded {
                    reason: &reason,
                    by_model: json::get(b, "by_model").is_some_and(json::yes),
                    exit: i("exit_code"),
                    signal: i("signal"),
                    ms: n("duration_ms").unwrap_or(0),
                    chars: n("chars").filter(|_| stored),
                    tail: json::get_text(b, "tail").filter(|_| stored),
                };
                lm2_core::migrate::job_report(&job, &title, &ended, hidden)
            }
            // 派它的那一轮撤掉了的一批行，旧程序不出字，新主干也没有不进请求的写法：不写。
            "job.lines" if hidden => None,
            "job.lines" => Some(lm2_core::migrate::job_lines(
                &job,
                &title,
                &json::get_text(b, "text").unwrap_or_default(),
                n("lines").unwrap_or(0),
                n("omitted").unwrap_or(0),
            )),
            _ => {
                let session = json::get_text(b, "session").unwrap_or_default();
                let yes = |k: &str| json::get(b, k).is_some_and(json::yes);
                lm2_core::migrate::agent_report(
                    (&job, &title, &session),
                    (
                        &json::get_text(b, "reason").unwrap_or_default(),
                        &json::get_text(b, "text").unwrap_or_default(),
                    ),
                    (yes("truncated"), yes("person"), yes("by_model")),
                    hidden,
                )
            }
        };
        match rec {
            Some(rec) => self.emit(e.seq, rec, e.at),
            None => Ok(()),
        }
    }

    pub(super) fn idle(&mut self, e: &Event<'_>) -> io::Result<()> {
        let b = e.body;
        let session = json::get_text(b, "session").unwrap_or_default();
        let reason = json::get_text(b, "reason").unwrap_or_default();
        let status = json::get_text(b, "status");
        let hours = policy_number(&self.blobs, &self.sk.policy, &["peers", "watch_hours"], 12);
        let text = lm2_core::peers::render::idle(&session, &reason, status.as_deref(), hours);
        self.emit(
            e.seq,
            record::peer_idle(&text, &session, &reason, status.as_deref()),
            e.at,
        )
    }
}

/// 撤回记下的那一轮和跳过的几段（恢复时照它写）。
pub type Undone = HashMap<u64, (u64, Vec<(usize, usize)>)>;
