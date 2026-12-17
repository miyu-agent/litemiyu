//! `sessions`、`send_message`（阶段 3 P1、P3，照 litemiyu `02f0b081` 的 `basesystem/sessions.rs`、`send_message.rs`）：列出你别的
//! 主会话；给自己派的子代理（`to` 写任务编号）、父会话（`to: parent`）、别的会话（`to` 写会话编号，同 `history` 的认法）留言，
//! 写了 `notify_when_idle` 的另订「空了告诉我」。会话之间的话写进对方的收件目录（[`crate::peers`]），父子之间的经父会话的任务表。

use super::common::{Kind, Want, arg_missing, lenient, serde_error, serde_read, want};
use super::{Args, Done, bad_args, failed, fill, line, ok, said, said_n};
use crate::peers::desk::Desk;
use crate::peers::outbox::NotSent;
use crate::store;

/// 一句话最多几个字（同旧程序 `MESSAGE_CHARS`）。
const MESSAGE_CHARS: usize = 100_000;
/// `sessions` 一页默认几个。
const LIMIT: u64 = 20;
/// 会话编号的后缀最短几位才认（同 `history`、旧程序 `tool/sessions.rs` 的 `SHORTEST`；C-5：原来写成了 4）。
const SHORTEST: usize = 8;

/// 收的一方。
enum To {
    Parent,
    Child(String),
    Session(String),
}

/// `to` 是任务编号的写法（`j2`、`j2.1`；同旧程序 `JobId::parse`：每一段从 1 数起、不带前导的 0，`j0`、`j01` 不是）。
fn is_job(to: &str) -> bool {
    to.strip_prefix('j').is_some_and(|rest| {
        !rest.is_empty()
            && rest.split('.').all(|part| {
                !part.is_empty()
                    && !part.starts_with('0')
                    && part.bytes().all(|b| b.is_ascii_digit())
            })
    })
}

fn say(key: &'static str, to: &str) -> (String, super::Said) {
    let template = match key {
        "sent" => text!("send_message/sent.txt"),
        "no-parent" => text!("send_message/no-parent.txt"),
        "not-yours" => text!("send_message/not-yours.txt"),
        "stopped" => text!("send_message/stopped.txt"),
        "not-sent" => text!("send_message/not-sent.txt"),
        "too-many" => text!("send_message/too-many.txt"),
        "duplicate" => text!("send_message/duplicate.txt"),
        "inbox-full" => text!("send_message/inbox-full.txt"),
        "no-session" => text!("send_message/no-session.txt"),
        "ambiguous" => text!("send_message/ambiguous.txt"),
        "self" => text!("send_message/self.txt"),
        "not-here" => text!("send_message/not-here.txt"),
        "watching" => text!("send_message/watching.txt"),
        "sent-busy" => text!("send_message/sent-busy.txt"),
        "sent-woke" => text!("send_message/sent-woke.txt"),
        "watch-subagent" => text!("send_message/watch-subagent.txt"),
        _ => text!("send_message/watch-peers-only.txt"),
    };
    let human: &'static str = match key {
        "sent" => "send_message/sent",
        "no-parent" => "send_message/no-parent",
        "not-yours" => "send_message/not-yours",
        "stopped" => "send_message/stopped",
        "not-sent" => "send_message/not-sent",
        "too-many" => "send_message/too-many",
        "duplicate" => "send_message/duplicate",
        "inbox-full" => "send_message/inbox-full",
        "no-session" => "send_message/no-session",
        "ambiguous" => "send_message/ambiguous",
        "self" => "send_message/self",
        "not-here" => "send_message/not-here",
        "watching" => "send_message/watching",
        // 给子代理的两句（XM-1）：给人看的同「送到了」。
        "sent-busy" | "sent-woke" => "send_message/sent",
        "watch-subagent" => "send_message/watch-subagent",
        _ => "send_message/watch-peers-only",
    };
    let fields: &[(&'static str, String)] = &[("to", to.to_owned())];
    let fields = if matches!(
        key,
        "not-here" | "watch-peers-only" | "no-parent" | "watch-subagent"
    ) {
        &[][..]
    } else {
        fields
    };
    (line(fill(template, &[("to", to)])), said(human, fields))
}

fn refused(key: &'static str, to: &str) -> Done {
    let (text, human) = say(key, to);
    // 一模一样的那一句不算出错：那句话已经在那边了（同旧程序）。
    match key {
        "duplicate" => ok(text, human),
        _ => failed(text, human),
    }
}

/// `send_message`。
pub(super) fn send(
    args: &Args,
    desk: Option<&Desk>,
    jobs: Option<&std::sync::Arc<crate::jobs::Jobs>>,
    call: &str,
) -> Result<Done, Done> {
    // 照旧程序 `basesystem/send_message.rs` 的 `Args` 读（serde：`to` 是字、必须写，`message` 是字，`notify_when_idle` 是布尔）：读不过的
    // 那一句带位置（C-8，同 `jobs`）。
    const WANTS: [Want; 3] = [
        want("to", Kind::Str, true),
        want("message", Kind::Str, false),
        want("notify_when_idle", Kind::Bool, false),
    ];
    if let Some(why) = serde_error("send_message", &args.raw, &WANTS) {
        return Err(bad_args(&why));
    }
    let watch = args.flag("notify_when_idle");
    let message = args.str("message");
    if message.is_none() && !watch {
        return Err(bad_args(&arg_missing("message")));
    }
    let to = args.need("to")?;
    let Some(desk) = desk else {
        return Err(refused("not-here", to));
    };
    let recipient = match to {
        "parent" => To::Parent,
        _ if is_job(to) => To::Child(to.to_owned()),
        _ => To::Session(find(desk, to)?),
    };
    let watched = match (&recipient, watch) {
        (To::Session(id), true) => Some(id.clone()),
        // 子代理报完了自己会叫醒她（XM-1）：不另订，照旧说只订得了别的会话、接一句它的回报会叫醒她；有话的照样送。
        (To::Child(_), true) => {
            let (mut line, _) = say("watch-peers-only", to);
            let (more, human) = say("watch-subagent", to);
            line.push_str(&more);
            return Ok(match message {
                Some(text) => {
                    let mut done = deliver(desk, jobs, &recipient, (to, call), text)?;
                    done.output.push_str(&line);
                    done
                }
                None => return Err(failed(line, human)),
            });
        }
        (_, true) => return Err(refused("watch-peers-only", to)),
        (_, false) => None,
    };
    let sent = match message {
        Some(text) => Some(deliver(desk, jobs, &recipient, (to, call), text)?),
        None => None,
    };
    match (sent, watched) {
        (sent, Some(session)) => {
            desk.watch(&session);
            let (line, human) = say("watching", to);
            Ok(match sent {
                Some(mut done) => {
                    done.output.push_str(&line);
                    done
                }
                None => ok(line, human),
            })
        }
        (Some(done), None) => Ok(done),
        (None, None) => Err(bad_args(&arg_missing("message"))),
    }
}

/// 认会话编号 `written`（同 `history`）：她自己、找不到、对得上不止一个的各一句；子会话照 `not-here`。
fn find(desk: &Desk, written: &str) -> Result<String, Done> {
    if !desk.main {
        return Err(refused("not-here", written));
    }
    let suffix = written.len() >= SHORTEST
        && written
            .bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b));
    let matches = |id: &str| id == written || (suffix && id.ends_with(written));
    if matches(&desk.me) {
        return Err(refused("self", written));
    }
    let listed = store::list(&desk.data).map_err(|_| refused("not-sent", written))?;
    let mut found = listed.iter().filter(|m| matches(&m.id));
    match (found.next(), found.next()) {
        (None, _) => Err(refused("no-session", written)),
        (Some(_), Some(_)) => Err(refused("ambiguous", written)),
        (Some(one), None) => Ok(one.id.clone()),
    }
}

/// 发话：长度上限，照收的一方送。
fn deliver(
    desk: &Desk,
    jobs: Option<&std::sync::Arc<crate::jobs::Jobs>>,
    recipient: &To,
    (to, call): (&str, &str),
    text: &str,
) -> Result<Done, Done> {
    let chars = text.chars().count();
    if chars > MESSAGE_CHARS {
        let (chars, limit) = (chars.to_string(), MESSAGE_CHARS.to_string());
        return Err(failed(
            line(fill(
                text!("send_message/too-long.txt"),
                &[("chars", &chars), ("limit", &limit)],
            )),
            said(
                "send_message/too-long",
                &[("chars", chars.clone()), ("limit", limit.clone())],
            ),
        ));
    }
    let sent = || {
        let (text, human) = say("sent", to);
        ok(text, human)
    };
    match recipient {
        To::Parent => match &desk.upstream {
            Some((parent, job)) => {
                parent.agent_message(job, text);
                Ok(sent())
            }
            None => Err(refused("no-parent", to)),
        },
        To::Child(job) => {
            let jobs = jobs.ok_or_else(|| refused("not-yours", to))?;
            let link = jobs
                .agent_link(job)
                .ok_or_else(|| refused("not-yours", to))?;
            if jobs.agent_stopped(job) {
                return Err(refused("stopped", to));
            }
            // 它这时在干活（还没报）的，留言跟着它下一次请求；报完了歇着的，这一句叫醒了它（XM-1）。
            let busy = jobs.known(job) == Some(true);
            match (link.tell)(text) {
                true => {
                    // 它留言等的回复到了（CT-3）：这一轮结束时不再照「等回复」报。
                    jobs.agent_answered(job);
                    jobs.agent_resumed(job);
                    let (text, human) = say(if busy { "sent-busy" } else { "sent-woke" }, to);
                    Ok(ok(text, human))
                }
                false => Err(refused("not-sent", to)),
            }
        }
        To::Session(id) => match desk
            .outbox
            .send((&desk.me, call), (id, desk.dir_of(id)), text)
        {
            Ok(()) => Ok(sent()),
            Err(NotSent::Duplicate) => Ok(refused("duplicate", to)),
            Err(NotSent::TooMany) => Err(refused("too-many", to)),
            Err(NotSent::InboxFull) => Err(refused("inbox-full", to)),
            Err(NotSent::Undelivered) => Err(refused("not-sent", to)),
        },
    }
}

/// `sessions`：第一行是她自己，接着从第 `offset` 个起最多 `limit` 个别的主会话，最近有动静的在前。
pub(super) fn sessions(args: &Args, desk: Option<&Desk>) -> Result<Done, Done> {
    // 照旧程序 `basesystem/sessions.rs` 的 `Args`、`page` 读（C-4）：两格都是整数（也认写成字的），读不过的照 serde 报；`limit` 要是
    // 正数，`offset` 不能是负数。
    const WANTS: [Want; 2] = [
        want("limit", Kind::Integer, false),
        want("offset", Kind::Integer, false),
    ];
    let got = serde_read("sessions", &args.raw, &WANTS).map_err(|why| bad_args(&why))?;
    let limit = match lenient(got[0].as_ref()) {
        None => LIMIT,
        Some(n) => u64::try_from(n)
            .ok()
            .filter(|&l| l > 0)
            .ok_or_else(|| bad_args(&format!("limit must be a positive integer, got {n}")))?,
    };
    let offset = lenient(got[1].as_ref()).unwrap_or(0);
    let offset = usize::try_from(offset)
        .map_err(|_| bad_args(&format!("offset must not be negative, got {offset}")))?;
    let Some(desk) = desk else {
        return Ok(ok(
            line(text!("sessions/none.txt")),
            said("sessions/none", &[]),
        ));
    };
    let listed = match store::list(&desk.data) {
        Ok(l) => l,
        Err(e) => {
            let error = e.to_string();
            return Err(failed(
                line(fill(text!("sessions/failed.txt"), &[("error", &error)])),
                said("sessions/failed", &[("error", error)]),
            ));
        }
    };
    let others: Vec<&store::Meta> = listed.iter().filter(|m| m.id != desk.me).collect();
    let ids: Vec<&str> = std::iter::once(desk.me.as_str())
        .chain(others.iter().map(|m| m.id.as_str()))
        .collect();
    let mut text = line(fill(
        text!("sessions/you.txt"),
        &[("id", &shown(&desk.me, &ids))],
    ));
    let total = others.len();
    if total == 0 {
        text.push_str(&line(text!("sessions/none.txt")));
        return Ok(ok(text, said("sessions/none", &[])));
    }
    if offset >= total {
        let (t, o) = (total.to_string(), offset.to_string());
        text.push_str(&line(fill(
            text!("sessions/past-end.txt"),
            &[("total", &t), ("offset", &o)],
        )));
        return Ok(ok(text, said_n("sessions/past-end", "total", total)));
    }
    let end = total.min(offset.saturating_add(limit as usize));
    for one in &others[offset..end] {
        let state = match (
            store::taken(&desk.data, &one.id),
            store::marked_busy(&desk.data, &one.id),
        ) {
            (false, _) => "closed",
            (true, true) => "busy",
            (true, false) => "idle",
        };
        let id = shown(&one.id, &ids);
        let time = local_minute(one.updated);
        let mut fields = vec![
            ("id", id.as_str()),
            ("cwd", one.cwd.as_str()),
            ("state", state),
            ("time", time.as_str()),
        ];
        let template = match one.title.is_empty() {
            true => text!("sessions/listed-untitled.txt"),
            false => {
                fields.push(("title", one.title.as_str()));
                text!("sessions/listed.txt")
            }
        };
        text.push_str(&line(fill(template, &fields)));
    }
    if end < total {
        let [from, to, t, next] = [offset + 1, end, total, end].map(|n| n.to_string());
        text.push_str(&line(fill(
            text!("sessions/more.txt"),
            &[("from", &from), ("to", &to), ("total", &t), ("next", &next)],
        )));
    }
    Ok(ok(text, said_n("sessions/listed", "count", end - offset)))
}

/// 一个会话在这张列表里写成什么（同旧程序 `shown_ids`）：后 8 位；撞了的写后 12 位，还撞的写整个编号。
fn shown(id: &str, all: &[&str]) -> String {
    // 照字节数后几位；编号里有多字节字的（手改坏了的 `meta.json`）往后挪到字的边界，不切在字的中间（2026-11-28 帮手八十八）。
    let tail = |s: &str, n: usize| s[s.ceil_char_boundary(s.len().saturating_sub(n))..].to_owned();
    let shared = |n: usize| all.iter().any(|o| *o != id && tail(o, n) == tail(id, n));
    if !shared(8) {
        tail(id, 8)
    } else if !shared(12) {
        tail(id, 12)
    } else {
        id.to_owned()
    }
}

/// 毫秒时刻写成本地的「年-月-日 时:分」。
fn local_minute(ms: u64) -> String {
    let secs = (ms / 1000) as i64;
    let local = secs + crate::clock::utc_offset(secs).unwrap_or(0);
    let (date, hm) = crate::clock::civil(local);
    format!("{date} {hm}")
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 列表里会话写成编号的后几位：平常的编号照旧；编号里有中文、表情的（手改坏了的 `meta.json`）不 panic，截在字的边界上。
    #[test]
    fn a_shown_id_with_multibyte_characters_is_cut_on_a_character_boundary() {
        let all = [
            "0196a5f2-7b3c-7d10-8e9f-0123456789ab",
            "会话编号是中文的一个🙂",
            "编号🙂🙂",
        ];
        assert_eq!(super::shown(all[0], &all), "456789ab");
        assert_eq!(super::shown(all[1], &all), "个🙂");
        assert_eq!(super::shown(all[2], &all), "🙂🙂");
    }

    /// C-5（帮手九十二，同旧程序 `tool/sessions.rs`、`JobId::parse`）：会话编号的后缀 8 位起、只认十六进制；`j0`、`j01` 不是任务编号。
    #[test]
    fn suffixes_take_eight_hex_digits_and_jobs_count_from_one() {
        assert!(is_job("j2") && is_job("j2.1") && is_job("j10"));
        assert!(!is_job("j0") && !is_job("j01") && !is_job("j2.0") && !is_job("j"));
        let data = std::path::PathBuf::from(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../target/lm2-test/send-suffix"
        ));
        let _ = std::fs::remove_dir_all(&data);
        let w = std::path::Path::new("/w");
        let id = "0199aaaa-0000-7000-8000-0000c10c3b51";
        let other = store::create(&data, id, w, "p/m").expect("建得了");
        let desk = Desk::new(
            data.clone(),
            "0199bbbb-0000-7000-8000-00000000bbbb".into(),
            None,
            Box::new(|_, _, _| {}),
        );
        let to = |written: &str| find(&desk, written).map_err(|done| done.output);
        assert_eq!(to("c10c3b51").as_deref(), Ok(id));
        assert_eq!(to(id).as_deref(), Ok(id));
        for short in ["3b51", "0c3b51", "-0000c10c3b51"] {
            let said = to(short).expect_err("认不出");
            assert!(
                said.contains(&format!("No session has the id \"{short}\"")),
                "{short}：{said}"
            );
        }
        drop(other);
        let _ = std::fs::remove_dir_all(data);
    }
}
