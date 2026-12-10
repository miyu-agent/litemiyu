//! `history`（阶段 2 块三，T15、T29；旧程序 `lm-engine` 的 `basesystem/history`）：翻这个会话自己的日志，按关键词找、按序号读，
//! 也能按时间、谁说的筛；写了 `session` 的读别的会话的日志（只读，不拿锁）。压缩换出去的旧内容都还在日志里，模型用它取回。
//!
//! 哪些算一条：你说的话、她的回复（正文和工具调用 `→ 名字 参数`，思考不给）、工具结果、以前的摘要；撤掉的、退回的不算，她自己翻
//! 记录的那几步（`history` 的调用和结果）也不算。序号是日志的第几行（从 1 数）。
//!
//! 边读边挑（旧程序施工 V-45 的做法）：从头一行行读，读完就放；「读」只留这一页放得下的头几条，「找」只留这一页放得下的最新几条
//! 和摘出来的一段，别的数一数就扔。内存不随日志长。

mod page;

use std::collections::VecDeque;
use std::path::Path;

use lm2_json::{Reader, Token};

use super::common::{Kind as Wants, Want, serde_error, want};
use super::{Done, bad_args, failed, fill, ok, said, said_n};
use crate::record::read::{Kind, Record};
use crate::store::{self, Log, Session};

use page::{Entry, Found, PAGE};

/// 一页默认几条。
const LIMIT: usize = 20;
/// 这件工具的名字：她自己翻记录的那几步不算一条。
const NAME: &str = "history";
/// 写 `session` 时至少几个字才照编号的末尾认（同旧程序 `tool/sessions.rs` 的 `SHORTEST`）。
const SHORTEST: usize = 8;

/// 读懂了的参数。
struct Wanted {
    /// 要找的词，转成了小写；没有的是「读」。
    words: Vec<String>,
    from: u64,
    to: u64,
    /// 时刻的范围（毫秒，左闭右开）。
    since: Option<(i64, i64)>,
    until: Option<(i64, i64)>,
    by: Option<&'static str>,
    limit: usize,
    session: Option<String>,
}

/// 跑 `history`：`own` 是这一次调用的会话，`data` 是数据目录（读别的会话照它找）。
#[optimize(size)]
pub fn run(arguments: &str, own: &Session, data: &Path) -> Done {
    let offset = crate::clock::utc_offset(crate::clock::now_ms() / 1000).unwrap_or(0) * 1000;
    let wanted = match wanted(arguments, offset) {
        Ok(w) => w,
        Err(done) => return done,
    };
    let other = match wanted.session.as_deref() {
        None => None,
        Some(written) => match resolve(written, own, data) {
            Ok(other) => other,
            Err(done) => return done,
        },
    };
    let (log, parent) = match &other {
        Some((log, parent)) => (log, parent.as_str()),
        None => (&**own.log(), own.meta.parent.as_str()),
    };
    let page = match look(log, &wanted, (offset, parent)) {
        Ok(page) => page,
        Err(e) => return no_log(&e.to_string()),
    };
    if page.total == 0 {
        return ok(
            text!("history/none.txt").to_owned(),
            said("history/none", &[]),
        );
    }
    let human = if wanted.words.is_empty() {
        said(
            "history/read",
            &[
                ("from", page.first.to_string()),
                ("to", page.last.to_string()),
            ],
        )
    } else {
        said_n("history/found", "count", page.total)
    };
    ok(page.text, human)
}

fn no_log(error: &str) -> Done {
    failed(
        fill(text!("history/no-log.txt"), &[("error", error)]),
        said("history/no-log", &[("error", error.to_owned())]),
    )
}

/// 认 `session`：认成她自己的照没写（`None`）；别的会话只读地开它的日志（连同它的父会话）。找不到、对得上不止一个的各一句。
/// 别的主会话照编号认；子代理的会话只认她自己一层层往下派的（XM-1），也认任务编号（`j1`、`j1.2`）。别人派的照旧找不到。
fn resolve(written: &str, own: &Session, data: &Path) -> Result<Option<(Log, String)>, Done> {
    let suffix = written.len() >= SHORTEST
        && written
            .bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b));
    let matches = |id: &str| id == written || (suffix && id.ends_with(written));
    if matches(&own.meta.id) {
        return Ok(None);
    }
    let mut listed = store::list(data).map_err(|e| no_log(&e.to_string()))?;
    let kids = store::descendants(data, &own.meta.id);
    if let Some(kid) = kids.iter().find(|m| m.job == written) {
        return open_other(data, kid);
    }
    listed.extend(kids);
    let mut found = listed.iter().filter(|m| matches(&m.id));
    match (found.next(), found.next()) {
        (None, _) => Err(failed(
            fill(text!("history/no-session.txt"), &[("session", written)]),
            said("history/no-session", &[("session", written.to_owned())]),
        )),
        (Some(_), Some(_)) => Err(failed(
            fill(text!("history/ambiguous.txt"), &[("session", written)]),
            said("history/ambiguous", &[("session", written.to_owned())]),
        )),
        (Some(one), None) => open_other(data, one),
    }
}

/// 只读地开会话 `one` 的日志，连同它的父会话。
fn open_other(data: &Path, one: &store::Meta) -> Result<Option<(Log, String)>, Done> {
    store::peek(data, &one.id)
        .map(|log| Some((log, one.parent.clone())))
        .map_err(|e| no_log(&e.to_string()))
}

/// 读懂参数：别的参数不认，也不报错。
fn wanted(arguments: &str, offset: i64) -> Result<Wanted, Done> {
    // 先照旧程序 `basesystem/history.rs` 的 `Args` 读一遍（serde，C-8）：几格的种类不对照它报，给模型看的是 serde 的英文原话、带
    // 位置，不是 `lm2-json` 自己的说法。`from`、`to`、`limit` 是整数（也认写成字的）。
    const WANTS: [Want; 8] = [
        want("query", Wants::Str, false),
        want("from", Wants::Integer, false),
        want("to", Wants::Integer, false),
        want("since", Wants::Str, false),
        want("until", Wants::Str, false),
        want("by", Wants::Str, false),
        want("limit", Wants::Integer, false),
        want("session", Wants::Str, false),
    ];
    if let Some(why) = serde_error(NAME, arguments, &WANTS) {
        return Err(bad_args(&why));
    }
    let mut strs: Vec<(String, String)> = Vec::new();
    let mut ints: Vec<(String, i64)> = Vec::new();
    let mut bad = None;
    let mut src = arguments.as_bytes();
    let mut r = Reader::new(&mut src);
    let parsed = r.object(&mut |k, r| {
        let k = k.to_owned();
        match (k.as_str(), r.peek()?) {
            ("from" | "to" | "limit", Some(Token::Number)) => r.i64().map(|n| ints.push((k, n))),
            ("from" | "to" | "limit", Some(Token::Str)) => {
                let text = r.string()?;
                match text.trim().parse() {
                    Ok(n) => ints.push((k, n)),
                    Err(_) => {
                        bad = Some(format!(
                            "{k}: invalid value: string {text:?}, expected an integer"
                        ))
                    }
                }
                Ok(())
            }
            (_, Some(Token::Str)) => r.string().map(|v| strs.push((k, v))),
            ("from" | "to" | "limit", Some(Token::Null)) | (_, _) => r.skip(),
        }
    });
    if let Err(e) = parsed.and_then(|()| r.finish()) {
        return Err(bad_args(&e.to_string()));
    }
    if let Some(e) = bad {
        return Err(bad_args(&e));
    }
    let str_of = |k: &str| {
        strs.iter()
            .find(|(n, _)| n == k)
            .map(|(_, v)| v.trim().to_owned())
            // `"undefined"`、`"null"` 也当没写（同旧程序 `common.rs` 的 `given`，C-1：模型有时这样传可有可无的参数）。
            .filter(|v| !matches!(v.as_str(), "" | "undefined" | "null"))
    };
    let int_of = |k: &str| ints.iter().find(|(n, _)| n == k).map(|&(_, v)| v);
    let limit = int_of("limit").unwrap_or(LIMIT as i64);
    let limit = usize::try_from(limit)
        .ok()
        .filter(|&l| l > 0)
        .ok_or_else(|| bad_args(&format!("limit must be a positive integer, got {limit}")))?;
    let by = match str_of("by") {
        None => None,
        Some(by) => Some(
            ["user", "assistant", "tool"]
                .into_iter()
                .find(|w| *w == by)
                .ok_or_else(|| {
                    bad_args(&format!("by must be user, assistant or tool, got {by}"))
                })?,
        ),
    };
    let when = |key: &str| -> Result<Option<(i64, i64)>, Done> {
        match str_of(key) {
            None => Ok(None),
            Some(value) => page::span(&value, offset).map(Some).ok_or_else(|| {
                failed(
                    fill(text!("history/bad-time.txt"), &[("value", &value)]),
                    said("common/bad-args", &[("error", value.clone())]),
                )
            }),
        }
    };
    let seq = |v: Option<i64>, default: u64| v.map_or(default, |n| u64::try_from(n).unwrap_or(0));
    Ok(Wanted {
        words: str_of("query")
            .map(|q| q.split_whitespace().map(str::to_lowercase).collect())
            .unwrap_or_default(),
        from: seq(int_of("from"), 1),
        to: seq(int_of("to"), u64::MAX),
        since: when("since")?,
        until: when("until")?,
        by,
        limit,
        session: str_of("session"),
    })
}

/// 读日志、筛、找或者读。`parent` 是这份日志的会话的父会话（主会话的是空的）：它和自己派的子代理发来的话照 `user` 写，别的会话
/// 发来的写它的短编号（同旧程序 `History::is_peer`，C-3）。
fn look(log: &Log, wanted: &Wanted, (offset, parent): (i64, &str)) -> std::io::Result<page::Page> {
    // 这个会话派过的子代理的会话（工具结果里 `agent/started` 记着的）。
    let mut kids: Vec<String> = Vec::new();
    let mut buf = Vec::new();
    // 她自己翻记录的调用编号（结果照它认）。
    let mut lookups: Vec<String> = Vec::new();
    let mut read: Vec<Entry> = Vec::new();
    let (mut full, mut more, mut chars) = (false, false, 0usize);
    let mut hits: VecDeque<Found> = VecDeque::new();
    let (mut total, mut hit_chars) = (0usize, 0usize);
    let found = !wanted.words.is_empty();
    for i in 0..log.len() {
        let seq = i as u64 + 1;
        if log.skipped(i) {
            continue;
        }
        log.read(i, &mut buf)?;
        let Ok(rec) = Record::parse(&buf, false) else {
            continue;
        };
        let who = match rec.kind {
            Kind::User => "user",
            Kind::Assistant | Kind::Compact => "assistant",
            Kind::Tool => "tool",
            _ => continue,
        };
        if rec.kind == Kind::Compact && rec.summary.is_empty() {
            continue;
        }
        lookups.extend(
            rec.calls
                .iter()
                .filter(|c| c.name == NAME)
                .map(|c| c.id.clone()),
        );
        if rec.kind == Kind::Tool && lookups.contains(&rec.id) {
            continue;
        }
        if let Some(started) = rec.said.as_ref().filter(|s| s.key == "agent/started") {
            kids.extend(
                started
                    .fields
                    .iter()
                    .filter(|(k, _)| k == "session")
                    .map(|(_, v)| v.clone()),
            );
        }
        let at = rec.at.map_or(0, |a| a as i64);
        let picked = (wanted.from..=wanted.to).contains(&seq)
            && wanted.since.is_none_or(|(start, _)| at >= start)
            && wanted.until.is_none_or(|(_, end)| at < end)
            && wanted.by.is_none_or(|by| by == who);
        if !picked || (!found && full) {
            if picked {
                more = true;
            }
            continue;
        }
        let text = text_of(&rec);
        if text.is_empty() {
            continue;
        }
        let who = match rec.from.as_deref() {
            Some(from)
                if rec.kind == Kind::User
                    && from != parent
                    && !kids.iter().any(|k| k.as_str() == from) =>
            {
                fill(
                    text!("history/session.txt"),
                    &[("id", crate::peers::short(from))],
                )
            }
            _ => who.to_owned(),
        };
        let entry = Entry {
            seq,
            at: page::minute(at, offset),
            who,
            text,
        };
        if found {
            let Some(hit) = page::hit(&entry.text, &wanted.words) else {
                continue;
            };
            total += 1;
            let snippet = page::snippet(&hit.text, hit.at, hit.len);
            let floor = entry.at.len() + snippet.chars().count() + 8;
            hit_chars += floor;
            hits.push_back(Found {
                entry: Entry {
                    text: String::new(),
                    ..entry
                },
                snippet,
            });
            // 新的进来，一页放不下的老的扔掉（至多 `limit` 条、字数的下限不超过一页）。
            while hits.len() > wanted.limit || (hits.len() > 1 && hit_chars > PAGE * 2) {
                if let Some(old) = hits.pop_front() {
                    hit_chars -= old.entry.at.len() + old.snippet.chars().count() + 8;
                }
            }
        } else {
            chars += entry.text.chars().count() + entry.at.len();
            read.push(entry);
            full = read.len() >= wanted.limit || chars > PAGE;
        }
    }
    Ok(if found {
        page::found(hits.make_contiguous(), total, wanted.limit)
    } else {
        let total = read.len() + usize::from(more);
        page::read(&read, total, wanted.limit)
    })
}

/// 一条的原文，末尾的空白去掉：正文照原样；工具调用写成 `→ <工具名> <参数原文>`（`history` 自己的不写）；附的图一张一行
/// `[image]`（`history/image.txt`，同旧程序，C-2：只贴了图的那一句也算一条）；思考不给。
fn text_of(rec: &Record) -> String {
    let mut text = match rec.kind {
        Kind::User | Kind::Tool => {
            let said = if rec.kind == Kind::User {
                &rec.text
            } else {
                &rec.output
            };
            let mut parts: Vec<&str> = Vec::new();
            if !said.is_empty() {
                parts.push(said);
            }
            parts.extend(rec.images.iter().map(|_| text!("history/image.txt")));
            parts.join("\n")
        }
        Kind::Compact => rec.summary.clone(),
        _ => {
            let mut parts: Vec<String> = Vec::new();
            if !rec.text.is_empty() {
                parts.push(rec.text.clone());
            }
            for call in rec.calls.iter().filter(|c| c.name != NAME) {
                parts.push(format!("→ {} {}", call.name, call.args));
            }
            parts.join("\n")
        }
    };
    text.truncate(text.trim_end().len());
    text
}

#[cfg(test)]
mod tests;
