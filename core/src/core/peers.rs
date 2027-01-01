//! 命令那一头的 `sessions`、`send_message`：列出别的会话、给它们发消息。属于 core 层，由宿主的 `tool` 子命令叫（见 `head/tool.rs`），不认识
//! [`super::Core`]：它跑在另一个进程里，要问自己的会话的从套接字问（见 [`super::door`]）。

use crate::base::split::{self, lean};
use std::path::{Path, PathBuf};

use super::api::Enc;
pub use super::door::reach;
use super::acp::ELSEWHERE;
use super::door::{self, State};
use super::log::{self, Log};
use super::meta::{self, Meta};
use super::preset::{self, KEYS, TOOL, WEB};
use super::route::SAY_OUTSIDE;
use super::tools::{Arg::{N, S}, defuse, fill};
use super::jobs::{escape, number};
use super::{conf::{self, Host}, opt, tier};
use crate::base::opt::{Why, index, nth};
use crate::base::{fmt, fsx, json, sys};

/// 外面的程序（不是会话自己起的命令）能用哪几件：`tool.outside` 没有写的时候。一件一位，同 [`KEYS`]。
const OUTSIDE: u32 = 3 << (TOOL + 3);
/// `tool.outside` 里能写哪几件：别的要有自己的会话才行。
const OPEN: u32 = OUTSIDE;

/// 收下 `tool.outside` 写的 `v`。写了别的（要会话自己的几件，或者拼错的）都不收：悄悄收下的话，人以为开了的没有开。
#[lean]
pub fn outside(v: &str, out: &mut Option<u32>) -> Result<(), Why> {
    let mut all = 0;
    for word in v.split_ascii_whitespace() {
        let Some(k) = index(KEYS, b'\n', word).filter(#[cold] |k| OPEN >> k & 1 == 1) else {
            return Err(Why::Say(SAY_OUTSIDE));
        };
        all |= 1 << k;
    }
    *out = Some(all);
    Ok(())
}

/// 发给别的会话以后说的一句：`on` 是它开着，`busy` 是它正忙着，这一封排在它那里。没有开着的那一句，正在打开、正在关掉的也说得通。
#[cold]
fn sent(on: bool, busy: bool) -> &'static str {
    if !on {
        "Message saved for %. % is not open and reads it once it is open.\n"
    } else if busy { "Message sent to %. % is busy and reads it with its next request.\n" } else { "Message sent to %.\n" }
}

/// 对方关着，请人打开它以后，见 [`Me::wake`]。
#[derive(Default)]
struct Woken {
    /// 是为这一封信打开的；不是的，它已经在别处开着了。
    here: bool,
    /// 打开了，但是发不了请求，因为什么。
    lack: String,
    /// 外面的程序请来打开它的那一个：信放好以前不放开，它听到断开才会退出。
    _line: Option<sys::Pipe>,
}

const OPENED: &str = "Message sent to %. % was closed; it has been opened in the background and is working on it.\n";
const UNFIT: &str = "Message sent to %. % was closed; it has been opened in the background but cannot answer: %\n";
const SHUT: &str = "Message saved for %. % is closed and could not be opened: %. It reads the message once it is open.\n";
const UNSENT: &str = "% is closed and could not be opened: %. The message was not sent.\n";

/// 开着它的程序正要退出的，隔多少毫秒再问一次。
const AGAIN_MS: i32 = 50;

/// 发完要等回答，见 [`Me::send`]。
pub struct Wait<'a> {
    /// 送到了，在等以前告诉人一声。
    pub tell: fn(&str),
    /// 对方没有开着的，可以改用哪条命令，后面接它的编号。
    pub ask: &'a str,
}

/// 编号至少写这么多位才算数，平常也只写这么多位。
const SHORT: usize = 8;

/// 这条命令是谁起的。
pub struct Me {
    /// 放着全部会话的目录。
    root: PathBuf,
    /// 自己的会话；外面的是空的。
    id: String,
    /// 不能用哪几件，同会话的 `off`。
    off: u32,
    /// 一条消息最多多少个字、对方没有读的最多几条：会话说的，和它自己用的一样。
    chars: u64,
    unread: u64,
    /// 会话的工作目录：命令自己可能已经 `cd` 到了别处。外面的是现在的目录。
    pub cwd: PathBuf,
    /// 会话记着的那一张预设的原文，见 [`preset`]；外面的是空的。
    pub preset: String,
    /// 外面的程序给关着的会话发信时，另起一个程序在后台打开它（[`super::Core::welcome`]），交回等着它答的连接；没有给的不打开。会话起的命令不用：由会话打开。
    pub opener: Option<fn(&str) -> Option<sys::Pipe>>,
}

impl Me {
    /// 认出自己是谁；`dir` 是起它的那个会话的目录，外面的程序起的没有，照 `host` 找。会话起的命令，会话却已经没有了的是 `None`；不留在硬盘上的会话也是，它给命令的目录是空的。
    #[lean]
    pub fn new(dir: Option<PathBuf>, host: Host) -> Option<Me> {
        if let Some(dir) = dir {
            let (root, id) = (dir.parent()?, dir.file_name()?);
            let said = door::ask(&dir, "_yujian/tools", "{}")?;
            let row = json::root(&said)?;
            let n = #[cold] |key| row.child(key)?.as_u64();
            // 用 `setsid` 甩开了会话的命令，会话不认它：照外面的算。
            if let (Some(off), Some(chars), Some(unread)) = (n("off"), n("chars"), n("unread")) {
                let mut cwd = String::new();
                row.child("cwd").map(#[cold] |v| v.unescape_into(&mut cwd));
                return Some(Me { root: root.into(), id: id.to_string_lossy().into_owned(), off: off as u32, chars, unread, cwd: cwd.into(), preset: row.child("preset").map_or("", #[cold] |p| p.0).into(), opener: None });
            }
        }
        let c = conf::read(host, String::new(), None, &mut #[cold] |_, _, _| Ok(()));
        let (chars, unread) = (opt::MESSAGE_CHARS.get() as u64, opt::MESSAGE_UNREAD.get() as u64);
        Some(Me { root: c.data.join("sessions"), id: String::new(), off: !(c.outside.unwrap_or(OUTSIDE) | WEB), chars, unread, cwd: std::env::current_dir().unwrap_or_default(), preset: String::new(), opener: None })
    }

    /// 不是会话起的。
    #[cold]
    pub fn outside(&self) -> bool {
        self.id.is_empty()
    }

    /// 能不能用 `name` 这一件。
    #[cold]
    pub fn has(&self, name: &str) -> bool {
        !preset::denied(self.off, if name == "agent" { "subagent" } else { name })
    }

    /// `sessions`：头一行是自己，接着从第 `offset` 个起至多 `limit` 个别的主会话，近的在前；末尾写着记录在哪里、怎么读，用 `shell` 直接读那个文件。
    #[lean]
    pub fn sessions(&self, limit: u64, offset: u64) -> String {
        let all = meta::all(&self.root);
        let (mut out, mut total) = (String::new(), 0);
        if !self.id.is_empty() {
            out += &fill("You are session %.\n", &[S(short(&self.id, &all))]);
        }
        let to = offset.saturating_add(limit);
        for m in &all {
            if m.id == self.id || m.sub {
                continue;
            }
            total += 1;
            if total <= offset || total > to {
                continue;
            }
            let state = match door::state(&self.root.join(&m.id)) {
                State::Closed => "closed",
                State::Idle | State::Jobs => "idle",
                State::Busy => "busy",
            };
            let mut time = String::new();
            fmt::local_minute(m.updated, &mut time);
            let form = if m.title.is_empty() { "% (untitled)% in %: %, last active %\n" } else { "% \"%\" in %: %, last active %\n" };
            out += &fill(form, &[S(short(&m.id, &all)), S(&m.title), S(&m.cwd), S(state), S(&time)]);
        }
        if total == 0 {
            out += "You have no other sessions.\n";
        } else if offset >= total {
            out += &fill("(offset % is past your % other sessions.)\n", &[N(offset), N(total)]);
        } else if to < total {
            out += &fill("(%-% of %. Next: offset=%.)\n", &[N(offset + 1), N(to), N(total), N(to)]);
        }
        if offset < total {
            // 只叫工具、没有说话的回答不印；正在写的会话末尾是半行，跳过它。目录总加引号，里面有空格、引号的也对；`*` 在引号外面，照着编号的末几位找。
            let form = "The conversation in a session, without thinking: jq -rR 'fromjson? | select((.k==\"user\" or .k==\"assistant\") and .text) | .k + \": \" + .text' '%'/*<id>/log.jsonl\n";
            out += &fill(form, &[S(&self.root.to_string_lossy().replace('\'', "'\\''"))]);
        }
        out
    }

    /// `send_message`：把 `text` 发给会话 `to`。交回说给模型的一句，没有发成的是 `Err`。`wait` 是等到读到它的那个回合结束，交回最后说的话。
    #[lean]
    pub fn send(&self, to: &str, text: &str, wait: Option<Wait>) -> Result<String, String> {
        let chars = text.chars().count() as u64;
        if chars > self.chars {
            return Err(fill("The message has % characters, over the limit of %.\n", &[N(chars), N(self.chars)]));
        }
        if to == "parent" || number(to).is_some() {
            return self.kin(to, text);
        }
        if !self.id.is_empty() && preset::denied(self.off, "sessions") && meta::read(&self.root.join(&self.id), false).is_some_and(#[cold] |(m, _)| m.sub) {
            return Err(String::from("This session cannot message or watch other sessions.\n"));
        }
        let all = meta::all(&self.root);
        let mut found = all.iter().filter(#[cold] |m| fits(&m.id, to));
        let (m, form) = match (found.next(), found.next()) {
            _ if fits(&self.id, to) => (None, "\"%\" is this session.\n"),
            (Some(m), None) => (Some(m), "% has too many unread messages.\n"),
            (None, _) => (None, "No session has the id \"%\".\n"),
            _ => (None, "\"%\" matches more than one session.\n"),
        };
        let said = #[cold] |form| fill(form, &[S(to)]);
        let lost = #[cold] || said("The message could not be delivered.\n");
        let Some(m) = m else { return Err(said(form)) };
        let dir = self.root.join(&m.id);
        // 子代理的会话只和派它的说话。
        if m.sub {
            return Err(lost());
        }
        if door::unread(&dir) as u64 >= self.unread {
            return Err(said(form));
        }
        // 第几手由自己的会话说，到了上限的说 0：不发了，也告诉对方一声。外面来的是头一手。
        let (mut me, mut title, mut hops) = ("outside", "", 1);
        if !self.id.is_empty() {
            let said = door::ask(&self.root.join(&self.id), "_yujian/send", "{}").ok_or_else(lost)?;
            hops = json::root(&said).and_then(#[cold] |r| r.child("hops")?.as_u64()).ok_or_else(lost)?;
            (me, title) = (&self.id, all.iter().find(#[cold] |m| m.id == self.id).map_or("", #[cold] |m| &m.title));
        }
        let mut letter = fill("{\"from\":\"@\",\"title\":\"@\",\"hops\":%}\n", &[S(me), S(title), N(hops)]);
        if hops > 0 {
            letter += &fill("<session-message from=\"%\">\n", &[S(short(me, &all))]);
            let close = "\n</session-message>\n";
            defuse(text, &close[1..close.len() - 1], &mut letter);
            letter += &close[text.ends_with('\n') as usize..];
        }
        let now = door::state(&dir);
        let busy = now == State::Busy;
        // 说暂停了的那一封不用它读。
        let mut woken = if now == State::Closed && hops > 0 { self.wake(&m.id, &dir) } else { Ok(Some(Woken::default())) };
        if let Some(wait) = wait {
            // 要等很久：列出来的几百个会话不留着。
            drop(all);
            return stay(self, to, &dir, letter, busy, wait, woken);
        }
        let (_, mut on) = door::post(&dir, &letter).map_err(#[cold] |_| lost())?;
        // 送到以前它又关掉了、换了地方：信已经在了，再请人打开就读得到。
        for _ in 0..2 {
            if on || hops == 0 || !matches!(woken, Ok(Some(_))) {
                break;
            }
            woken = self.wake(&m.id, &dir);
            on = door::knock(&dir);
        }
        if hops > 0 {
            Ok(match woken {
                Err(why) if !on => fill(SHUT, &[S(to), S(to), S(&why)]),
                Ok(Some(w)) if on && w.here => fill(if w.lack.is_empty() { OPENED } else { UNFIT }, &[S(to), S(to), S(&w.lack)]),
                _ => fill(sent(on, busy), &[S(to), S(to)]),
            })
        } else { Err(said("Too many messages to % just now.\n")) }
    }
}

const GONE: &str = "% has been deleted.\n";

/// 把 `letter` 发给会话 `to`（目录是 `dir`），等到读到它的那个回合结束。先说好要等再投：没有人在听、不答应的都不投，不然人照着再问一次就重复了。
#[lean]
fn stay(me: &Me, to: &str, dir: &Path, letter: String, busy: bool, wait: Wait, mut woken: Result<Option<Woken>, String>) -> Result<String, String> {
    let name = door::name();
    let no = #[cold] |form| Err(fill(form, &[S(to), S(to)]));
    // 送到以前它又关掉了的，再请人打开，同 [`Me::send`]。
    let mut line = None;
    for k in 0..3 {
        if k > 0 {
            woken = me.wake(&dir.file_name().unwrap_or_default().to_string_lossy(), dir);
        }
        line = if woken.is_ok() { door::wait(dir, &name) } else { None };
        if line.is_some() || !matches!(woken, Ok(Some(_))) {
            break;
        }
    }
    let line = match line {
        Some(Ok(line)) => line,
        Some(Err(0)) => return no("% is open in an older version of this program that cannot report the answer. The message was not sent.\n"),
        Some(Err(1)) => return no("1 program is already waiting for an answer from the program that has % open, the most it allows (tool.connections). The message was not sent.\n"),
        Some(Err(most)) => return Err(fill("% programs are already waiting for answers from the program that has % open, the most it allows (tool.connections). The message was not sent.\n", &[N(most), S(to)])),
        None if let Err(why) = &woken => return Err(fill(UNSENT, &[S(to), S(why)])),
        None => return Err(fill("% is not open. The message was not sent. To continue the session from here: % %\n", &[S(to), S(wait.ask), S(to)])),
    };
    let Ok((path, _)) = door::put(dir, &name, &letter) else { return no("The message could not be delivered.\n") };
    drop((letter, woken));
    (wait.tell)(&fill(sent(true, busy), &[S(to), S(to)]));
    // 可能要等几个小时：用过的程序文件不占着。
    split::doze();
    let rows = door::told(dir, line);
    let gone = fsx::stat(&dir.join("log.jsonl")).is_err();
    let Some([end, said]) = rows else {
        return no(if gone { GONE } else { "% has finished the turn, but the answer cannot be read: the session log has changed.\n" });
    };
    let get = #[cold] |row: &str, key| {
        let mut out = String::new();
        json::get(row, &[key]).map(#[cold] |v| v.unescape_into(&mut out));
        out
    };
    match &*get(&end, "reason") {
        "completed" if said.is_empty() => no("% has finished the turn without a text answer.\n"),
        "completed" => Ok(get(&said, "text")),
        "error" => Err(fill("% stopped on an error: %\n", &[S(to), S(&get(&end, "error"))])),
        "" if gone => no(GONE),
        "" if fsx::stat(&path).is_ok() => no("% did not read the message: it was stopped, closed, opened in another window, or could not write its log. The message is kept and will be read later; do not send it again.\n"),
        "" => no("% did not finish the turn that read the message: it was closed, opened in another window, or could not write its log.\n"),
        _ => no("% was interrupted before it finished the turn that read the message.\n"),
    }
}

impl Me {
    /// 会话 `id` 关着，请人打开它：自己的会话，外面的程序另起一个。不打开的（没有人肯、配置里关掉了）是 `None`，打不开的是因为什么。
    /// 开着它的程序正要退出的等一等，它放开了再打开，一共至多 `LEAVING_MS`。只有一头等：自己的会话当场就答，在这里等；另起的那个自己等满了才答，这里
    /// 至多再起一个，给它刚答完那边就放开了的。
    #[lean]
    fn wake(&self, id: &str, dir: &Path) -> Result<Option<Woken>, String> {
        let (own, since, mut again) = (!self.id.is_empty(), fmt::mono_ms(), false);
        loop {
            let line = match self.opener {
                _ if own => door::wake(&self.root.join(&self.id), id),
                Some(open) if opt::MESSAGE_WAKE.get() > 0 => {
                    let line = open(id);
                    if line.is_none() {
                        return Err(String::from("its program could not be started"));
                    }
                    line
                }
                _ => None,
            };
            let Some(line) = line else { return Ok(None) };
            let said = door::next(&line);
            let get = #[cold] |key| {
                let mut out = String::new();
                json::get(said.as_deref()?, &["result", key])?.unescape_into(&mut out).then_some(out)
            };
            if let Some(lack) = get("lack") {
                return Ok(Some(Woken { here: true, lack, _line: Some(line).filter(#[cold] |_| !own) }));
            }
            match get("why") {
                Some(why) if why == ELSEWHERE => {
                    if door::state(dir) != State::Closed {
                        return Ok(Some(Woken::default()));
                    }
                    // 旧版开着的不会听。
                    if again && !own || fmt::mono_ms() - since >= opt::LEAVING_MS.get() as u64 || door::older(dir).is_err() {
                        return Err(why);
                    }
                    again = true;
                    sys::ready(-1, false, AGAIN_MS);
                }
                Some(why) => return Err(why),
                None if own || said.is_some() => return Ok(None),
                None => return Err(String::from("its program ended before it was open")),
            }
        }
    }
}

impl Me {
    /// 自己的会话的标题；起了名字的是名字。
    #[lean]
    fn title(&self) -> String {
        meta::read(&self.root.join(&self.id), false).map(#[cold] |(m, _)| meta::shown(&m.title).into()).unwrap_or_default()
    }

    /// 问自己的会话 `method`，交回答的那个对象。
    #[lean]
    fn ask(&self, method: &str, key: &str, val: &str) -> Option<String> {
        door::ask(&self.root.join(&self.id), method, &fill("{\"%\":\"@\"}", &[S(key), S(val)]))
    }

    /// 和派自己的会话（`parent`）、自己派的子代理（`j3`）说话。
    #[lean]
    fn kin(&self, to: &str, text: &str) -> Result<String, String> {
        let said = #[cold] |form| fill(form, &[S(to), S(to)]);
        let lost = #[cold] || said("The message could not be delivered.\n");
        let up = to == "parent";
        let raw = if self.id.is_empty() { fill("{\"why\":\"%\"}", &[S(if up { "no-parent" } else { "not-yours" })]) } else { self.ask("_yujian/send", "to", to).ok_or_else(lost)? };
        let row = json::root(&raw).ok_or_else(lost)?;
        let get = #[cold] |key| row.child(key).and_then(#[cold] |v| v.as_str_raw());
        let refused = #[cold] |why| {
            Err(said(match why {
                Some("no-parent") => "This session has no parent.\n",
                Some("not-yours") => "\"%\" is not a subagent you started.\n",
                Some("stopped") => "Subagent % was stopped and takes no more messages.\n",
                Some("open") => "The subagent's session is open in another window. It takes messages again once it is closed there.\n",
                _ => return Err(lost()),
            }))
        };
        let Some(id) = get("id") else { return refused(get("why")) };
        let hops = row.child("hops").and_then(#[cold] |n| n.as_u64()).unwrap_or(0);
        let (dir, title) = (self.root.join(id), self.title());
        // 没有发成的，会话那边记着的「在等回话」要拿掉。
        let unsent = #[cold] |form| {
            if up {
                self.ask("_yujian/unsent", "to", to);
            }
            Err(said(form))
        };
        if hops == 0 {
            return unsent("Too many messages to % just now.\n");
        }
        if door::unread(&dir) as u64 >= self.unread {
            return unsent("% has too many unread messages.\n");
        }
        let mut letter = fill("{\"from\":\"@\",\"title\":\"@\",\"hops\":%}\n", &[S(&self.id), S(&title), N(hops)]);
        if up {
            let named = escape(&fill("\"@\"", &[S(&title)]));
            letter += &fill("<subagent-message job=\"%\" title=%>\n", &[S(get("job").unwrap_or_default()), S(&named)]);
            defuse(text, "</subagent-message", &mut letter);
            letter += &"\n</subagent-message>\n"[text.ends_with('\n') as usize..];
        } else {
            // 派它的会话说的话就是给它的任务，不用再包一层。
            letter += text;
        }
        let busy = up && door::state(&dir) == State::Busy;
        let Ok((path, _)) = door::post(&dir, &letter) else { return unsent("The message could not be delivered.\n") };
        if up {
            return Ok(said(sent(true, busy)));
        }
        // 信放好了才说：这一步以前被杀了的，开着的照样读得到、照样报告，没有开着的等下次打开。刚好在这时被别的窗口打开了的，信拿回来。
        let woke = self.ask("_yujian/sent", "to", to).unwrap_or_default();
        if json::get(&woke, &["ok"]).is_none_or(#[cold] |v| v.0 != "true") {
            let _ = fsx::unlink(&path, false);
            return refused(json::get(&woke, &["why"]).and_then(#[cold] |v| v.as_str_raw()));
        }
        let busy = row.child("busy").is_some_and(#[cold] |b| b.0 == "true");
        Ok(said(if busy {
            "Message sent to %. % is busy and reads it with its next request. Its report wakes you when it finishes.\n"
        } else {
            "Message sent to %. % was idle and is now awake. Its report wakes you when it finishes.\n"
        }))
    }

    /// `name` 是不是模型分级的一档（`lite`），填没填都算。
    #[cold]
    pub fn tier(name: &str) -> bool {
        tier::takes(&["models.", name].concat())
    }

    /// `agent` 的说明 `tool` 后面接上 `--model`：能点名用哪几档，各是哪个模型。填了模型的才列，一档都没有填就没有这个参数。
    /// 再接上 `--effort`：自己的模型有思考强度才有。
    #[lean]
    pub fn tiers(&self, tool: &str) -> String {
        let said = self.ask("_yujian/tiers", "", "").unwrap_or_default();
        let (mut names, mut all, mut own) = (String::new(), String::new(), String::new());
        // 有哪几档强度、自己用的哪一档、接在后面的一句。
        let mut mine = [String::new(), String::new(), String::new()];
        json::root(&said).map(#[cold] |r| r.fields(&mut #[cold] |tier, model| {
            if tier == "own" {
                model.unescape_into(&mut own);
                return;
            }
            if let Some(k) = index("levels effort more ", b' ', tier) {
                model.unescape_into(&mut mine[k]);
                return;
            }
            let sep = if names.is_empty() { "" } else { ", " };
            fmt::put(&mut names, &[sep, tier]);
            fmt::put(&mut all, &[sep, tier, " ("]);
            model.unescape_into(&mut all);
            all += match tier {
                "flagship" => ", most capable)",
                "lite" => ", fastest, cheapest)",
                _ => ")",
            };
        }));
        let form = "%  --model <string>, one of: %\n      Model for the subagent: %. Default: your model (%).\n";
        let mut out = if names.is_empty() { tool.into() } else { fill(form, &[S(tool), S(&names), S(&all), S(&own)]) };
        let [levels, effort, more] = &mine;
        if !levels.is_empty() {
            out += &fill("  --effort <string>, one of: %\n      Reasoning effort for the subagent. Default: your effort (%).%\n", &[S(levels), S(effort), S(more)]);
        }
        out
    }

    /// `agent`：派一个子代理做 `task`，标题是 `title`（没有写的取任务的开头），用 `tier` 那一档的模型（空的是用自己的）、
    /// `effort` 这一档思考强度（空的是没有写）。`fork` 是带着自己的会话到这里为止的对话，模型、强度照它的，不能另写。派出去就返回。
    #[lean]
    pub fn agent(&self, task: &str, title: Option<&str>, tier: &str, effort: &str, fork: bool) -> Result<String, String> {
        let clash = "A fork uses this session's model and effort. Leave out --model and --effort.\n";
        if fork && !(tier.is_empty() && effort.is_empty()) {
            return Err(clash.into());
        }
        let fail = "The subagent could not be started.\n";
        // 要带的对话还没有写进文件的，等一等再问。
        let ask = #[cold] |call: &str| {
            let mut left = UNFILED_MS;
            loop {
                let said = door::ask(&self.root.join(&self.id), "_yujian/agent", call).unwrap_or_default();
                if !said.contains("\"busy\"") {
                    return said;
                }
                if left == 0 {
                    return "{\"why\":\"The conversation is not saved to disk yet, so the subagent was not started.\\n\"}".into();
                }
                left -= 10;
                sys::ready(-1, false, 10);
            }
        };
        let not = #[cold] |said: &str| {
            let mut why = String::new();
            json::get(said, &["why"]).map(#[cold] |w| w.unescape_into(&mut why));
            Err(if why.is_empty() { fail.into() } else { why })
        };
        // 带得了才往下做：等的时候命令被停掉的，什么都没有留下。
        let ready = if fork { ask("{\"fork\":true}") } else { String::new() };
        if fork && !ready.contains("\"ok\"") {
            return not(&ready);
        }
        let mut id = String::new();
        fmt::uuid_v7(&mut id);
        let dir = self.root.join(&id);
        let first = task.trim().lines().next().unwrap_or("");
        let short = first.char_indices().nth(40).map_or(first, #[cold] |c| &first[..c.0]);
        let title = title.map(str::trim).filter(#[cold] |t| !t.is_empty()).unwrap_or(short);
        // 任务先放好，会话收下它的时候就看得见。
        let mut letter = fill("{\"from\":\"@\",\"title\":\"@\",\"hops\":1}\n", &[S(&self.id), S(&self.title())]);
        let mut venue = String::from(if fork { FORK } else { VENUE });
        if ready.contains("\"folded\"") {
            // 压缩那一行说的是哪个文件，照它自己的会话写就错了：前面的对话在这边的日志里。
            venue += &fill(" The compacted part of the conversation is in %.", &[S(&self.root.join(&self.id).join("log.jsonl").to_string_lossy())]);
        }
        fmt::put(&mut letter, &[&venue, if fork { FORK_END } else { "" }, task]);
        let put = fsx::mkdir(&dir).and_then(#[cold] |_| door::post(&dir, &letter));
        let call = fill("{\"id\":\"@\",\"title\":\"@\",\"model\":\"%\",\"effort\":\"@\"%}", &[S(&id), S(title), S(tier), S(effort), S(if fork { ",\"fork\":true" } else { "" })]);
        let said = put.map_or(String::new(), #[cold] |_| ask(&call));
        let job = json::root(&said).and_then(#[cold] |r| r.child("job")?.as_u64());
        let Some(n) = job else {
            // 没有人收的，刚建的几样收走。
            let inbox = dir.join(door::INBOX);
            fsx::names(&inbox).unwrap_or_default().iter().for_each(#[cold] |n| drop(fsx::unlink(&inbox.join(n), false)));
            let _ = (fsx::unlink(&inbox, true), fsx::unlink(&dir, true));
            return not(&said);
        };
        let form = "Started subagent j%: \"%\". When it finishes, its report arrives as a message, which starts a new turn if this turn has ended; a reply given before then is followed by that turn. Its log is %.\n";
        Ok(fill(form, &[N(n), S(title), S(&dir.join("log.jsonl").to_string_lossy())]))
    }

    /// 问自己的会话 `method`，交回它答的和它的日志。上一条命令刚派出去的，那一行可能还排着等写盘：写进去了才看。
    #[lean]
    fn own(&self, method: &str) -> (String, Option<Log>) {
        let mut now;
        loop {
            now = self.ask(method, "", "").unwrap_or_default();
            if fmt::find(now.as_bytes(), b"\"busy\"").is_none() {
                break;
            }
            sys::ready(-1, false, 10);
        }
        // 从别的会话分出来的：前面有几行不是它的。
        let rows = json::root(&now).and_then(#[cold] |r| r.child("rows")?.as_u64()).unwrap_or(0) as usize;
        (now, Log::skim(&self.root.join(&self.id).join("log.jsonl"), rows, &mut Enc::meter(false)).ok())
    }

    /// 自己的会话的日志，和它的上下文：占多少 token、窗口多大、用到多少自动压缩；不知道窗口、不自动压缩的是 0。最后一个是日志从第几行起
    /// 是它自己的。
    #[lean]
    pub fn context(&self) -> Option<([u64; 4], Log)> {
        let (said, log) = self.own("_yujian/usage");
        let row = json::root(&said)?;
        let get = #[cold] |key| row.child(key)?.as_u64();
        Some(([get("used")?, get("window")?, get("line")?, get("rows").unwrap_or(0)], log?))
    }

    /// `jobs`：这个会话起过的后台命令、派过的子代理，照先后。都从日志里看；已经完了、回报还没有写进去的，还排着的，要问会话。
    #[lean]
    pub fn jobs(&self) -> String {
        let (now, log) = self.own("_yujian/jobs");
        let (mut out, mut io) = (String::new(), [0; 4096]);
        let e = log.as_ref().map_or(&[][..], #[cold] |l| l.entries());
        for (i, x) in e.iter().enumerate() {
            let (n, kind) = match x.agent() {
                Some(n) => (n, "subagent"),
                None if x.kind == log::TOOL && x.flags & log::JOB != 0 => (x.n as u32, "command"),
                None => continue,
            };
            let its = #[cold] |k: usize| log::Entry::reports(&e[k]) == Some(n) || e[k].agent() == Some(n);
            let Some(log) = &log else { break };
            // 又叫起来过的，写在最后那一次。
            let last = (i + 1..e.len()).rev().find(#[cold] |&k| its(k));
            if last.is_some_and(#[cold] |k| e[k].agent().is_some()) {
                continue;
            }
            // 派出去的那一行，几格都在 `said` 里面。
            let mut get = #[cold] |k: usize, key: &str| {
                let (mut raw, mut val, sent) = (Vec::new(), String::new(), e[k].agent().is_some());
                log.value(k, if sent { "said" } else { key }, &mut io, &mut raw);
                let raw = core::str::from_utf8(&raw).unwrap_or_default();
                if sent { json::get(raw, &["fields", key]) } else { Some(json::Raw(raw)) }.map(#[cold] |v| v.unescape_into(&mut val));
                val
            };
            let title = get(i, "title");
            let at = #[cold] |k: usize| log.near(k, true).number("\"at\":").unwrap_or(0);
            let head = fill("j%=", &[N(n as u64)]);
            // 一项后面总跟着一个空格。
            let told = fmt::find(now.as_bytes(), head.as_bytes()).map(#[cold] |at| nth(&now[at + head.len()..], ' ', 0));
            let (status, ms) = match last {
                _ if told.is_some() => (told.unwrap_or_default().into(), fmt::now_ms().saturating_sub(at(i))),
                Some(k) => {
                    let mut why = get(k, "report");
                    if why.is_empty() {
                        why = get(k, "reason");
                    }
                    (why, log.near(k, true).number("\"ms\":").unwrap_or_else(#[cold] || at(k).saturating_sub(at(i))))
                }
                None => ("running".into(), fmt::now_ms().saturating_sub(at(i))),
            };
            let mut next = String::new();
            json::get(&now, &[&fill("j%", &[N(n as u64)])]).map(#[cold] |v| v.unescape_into(&mut next));
            out += &fill("j% % \"%\": %, % ms%\n", &[N(n as u64), S(kind), S(&title), S(&status), N(ms), S(&next)]);
        }
        if out.is_empty() { "No jobs yet.\n".into() } else { out }
    }

    /// `jobs --action stop`：停下 `id`。
    #[lean]
    pub fn stop(&self, id: &str) -> Result<String, String> {
        if self.ask("_yujian/stop", "id", id).is_some_and(#[cold] |s| s != "{}") {
            return Ok(fill("Stopped %.\n", &[S(id)]));
        }
        // 不在做的：做过的说一声已经完了。
        let known = number(id).is_some_and(#[cold] |n| {
            let log = self.own("_yujian/jobs").1;
            let its = #[cold] |e: &log::Entry| e.agent() == Some(n) || e.kind == log::TOOL && e.flags & log::JOB != 0 && e.n as u32 == n;
            log.is_some_and(#[cold] |l| l.entries().iter().any(its))
        });
        Err(fill(if known { "% has already ended.\n" } else { "There is no job %.\n" }, &[S(id)]))
    }
}

/// 任务前面说明它是谁，不接在系统提示后面：这样系统提示、工具说明就和派它的会话一字不差，缓存共用。
pub const VENUE: &str = "You are a subagent, started by another session to do one task. That parent session wrote the task, not a person. Your final answer is your report and goes back to the parent on its own.\n\n";

/// 同上，带着派它的会话的对话的（`--fork`）。后面可能接一句，再是 [`FORK_END`]。
pub const FORK: &str = "<fork>\nYou are a fork of the agent above. It wrote the task below, not the person. Your final answer is your report and goes back to it on its own.";

pub const FORK_END: &str = "\n</fork>\n\n";

/// 派它的会话说的一句，去掉写在任务前面的说明。
#[lean]
pub fn task(said: &str) -> &str {
    let fork = #[cold] || Some(said.strip_prefix(FORK)?.split_once(FORK_END)?.1);
    said.strip_prefix(VENUE).or_else(fork).unwrap_or(said)
}

/// 要带的对话还没有写进文件的，至多等这么多毫秒。
const UNFILED_MS: u32 = if cfg!(any(test, feature = "testing")) { 300 } else { 5000 };

/// 写着的 `to` 指的是不是会话 `id`：整个编号，或者它末尾的至少 [`SHORT`] 位。
#[cold]
pub(super) fn fits(id: &str, to: &str) -> bool {
    id == to && !to.is_empty() || to.len() >= SHORT && id.ends_with(to) && to.bytes().all(#[cold] |b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
}

/// 编号平常写末尾的几位；`all` 里有别的会话也是这几位的多写几位，再不行写整个。
#[lean]
fn short<'a>(id: &'a str, all: &[Meta]) -> &'a str {
    let mut n = SHORT;
    for m in all {
        while n < id.len() && m.id != id && m.id.ends_with(&id[id.len().saturating_sub(n)..]) {
            n = if n == SHORT { 12 } else { id.len() };
        }
    }
    &id[id.len().saturating_sub(n)..]
}

#[cfg(test)]
#[path = "peers_tests.rs"]
mod tests;
