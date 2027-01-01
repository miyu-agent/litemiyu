//! 会话另外的几种方法：撤回到哪一轮，改名，换预设，全部停下，和 [`jobs`] 的几种。属于 head 层。

use super::*;
use words::phone::say;

/// 换预设的一句：等这一轮结束了才换，设成默认的还要等配置写好。
pub struct Wear {
    id: String,
    name: String,
    ask: bool,
    usual: bool,
    /// 换过了，在等配置写好：会话的那一张变了没有。
    sent: Option<bool>,
}

/// 全部停下的一句：停的时候有什么在跑；`open` 是那一轮还没有停下。
pub struct Halt {
    id: String,
    open: bool,
    did: String,
}

/// 等着办完才回答的几句，前面是请求的编号。
#[derive(Default)]
pub struct Owed {
    /// 编号是空的，是还没有说过话时改的：早就回答了，占着位置，它有没有写成才不会算到后一次头上。
    pub names: Vec<(String, String)>,
    pub wears: Vec<Wear>,
    pub stops: Vec<(String, String)>,
    pub halts: Vec<Halt>,
}

const METHODS: &str = "session/undo\nsession/rename\nsession/preset\nsession/stop_all\nsession/jobs/list\nsession/jobs/output\nsession/jobs/stop\npresets/list\nsession/loop/start\nsession/loop/stop\nsession/agents/view\nsession/agents/unview\nsession/agents/say\nsession/agents/interrupt\nsession/context\nsession/say\nsession/unsay\nsession/window\n";

/// 参数 `field` 不对。
#[lean]
pub fn bad(id: &str, field: &str, reason: &str, why: &str, out: &mut Vec<u8>) {
    let mut said = String::from(why);
    if why.is_empty() {
        say::BAD_VALUE.put(&[S(field)], &mut said);
    }
    rpc::fault(id, rpc::PARAMS, &said, &fmt::fill("{\"field\":\"%\",\"reason\":\"%\"}", &[S(field), S(reason)]), out);
}

/// 眼下办不了，或者没有办成。
#[lean]
pub fn refuse(id: &str, code: i32, reason: &str, why: &str, out: &mut Vec<u8>) {
    rpc::fault(id, code, why, &fmt::fill("{\"reason\":\"%\"}", &[S(reason)]), out);
}

/// 没有叫 `name` 的预设。
#[lean]
fn unknown(id: &str, name: &str, out: &mut Vec<u8>) {
    let mut why = String::new();
    tx::NO_PRESET.put(&[S(name)], &mut why);
    bad(id, "preset", "unknown_preset", &why, out);
}

/// 参数 `key`，没有写的、写着 `null` 的都是 `None`。
#[cold]
pub fn given<'a>(p: Raw<'a>, key: &str) -> Option<Raw<'a>> {
    p.child(key).filter(#[cold] |v| v.0 != "null")
}

/// 会话钉着的预设：编号、名字、和配置里的比怎么样了。
#[lean]
pub fn worn(core: &Core, sid: SessionId) -> String {
    let mut out = String::new();
    core.presets(sid, &mut #[cold] |p| {
        if p.now {
            let mut name = String::from(words::preset(p.name));
            let state = if p.gone { apart!("cold", "gone") } else if p.edited { "changed" } else { apart!("cold", "same") };
            if state != apart!("cold", "same") {
                // 半角的括号前面空一格，全角的自己带着空。
                if tx::STATE.get().starts_with('(') {
                    name.push(' ');
                }
                tx::STATE.put(&[S(tx::PRESET_IS.at(3 + p.gone as usize).get())], &mut name);
            }
            out = fmt::fill("{\"id\":\"@\",\"name\":\"@\",\"state\":\"%\"}", &[S(p.name), S(&name), S(state)]);
        }
    });
    out
}

/// 会话的上下文窗口：正在用的，取消设置以后会用的，人在这个会话里设的；不知道的、没有设的是 `null`。
#[lean]
pub fn windows(core: &Core, sid: SessionId) -> String {
    let (set, usual) = core.windows(sid);
    let all = [core.window(sid), usual, set].map(#[cold] |n| if n > 0 { fmt::fill("%", &[N(n)]) } else { "null".into() });
    fmt::fill("\"window\":%,\"default\":%,\"set\":%", &[S(&all[0]), S(&all[1]), S(&all[2])])
}

/// 日志第 `row` 行是撤掉了的一句话、一次压缩。
#[cold]
fn undone(log: &Log, row: usize) -> bool {
    log.entries().get(row).is_some_and(#[cold] |e| e.kind == log::OTHER) && matches!(&*cell(log, row, "k"), b"\"user\"" | b"\"compact\"")
}

/// 派它的那一步还没有报完的一项，在报过的那份里先这样写着。
const HELD: &str = "?";

impl Server {
    /// 办会话的这几种方法；不是它们的交回假。
    #[lean]
    pub fn session(&mut self, id: &str, method: &str, p: Raw) -> bool {
        let Some(what) = on().then(#[cold] || index(METHODS, b'\n', method.strip_prefix("_litemiyu/")?)).flatten() else { return false };
        if what == 7 {
            self.presets(id);
            return true;
        }
        let Some(k) = self.find(p) else {
            self.missing(id, p);
            return true;
        };
        let (sid, out) = (self.desk.chats[k].sid, &mut self.desk.out);
        let mut job = String::new();
        if matches!(what, 5 | 6 | 10..=13) && !p.child("job").is_some_and(#[cold] |j| j.unescape_into(&mut job)) {
            bad(id, "job", "bad_value", "", out);
            return true;
        }
        match what {
            0 => self.undo(id, k, p),
            1 => self.rename(id, k, p),
            2 => self.preset(id, k, p),
            3 => self.halt_all(id, k),
            4 => {
                rpc::reply(id, out);
                out.extend_from_slice(b"{");
                kv(out, "sessionId", &self.desk.chats[k].id);
                jobs::list(&self.core, sid, &mut self.desk.chats[k].more, out);
                out.extend_from_slice(b"}}\n");
            }
            5 => {
                let most = given(p, apart!("cold", "maxBytes"));
                let n = most.and_then(#[cold] |m| m.as_u64()).filter(#[cold] |&n| n > 0);
                if most.is_some() && n.is_none() {
                    bad(id, apart!("cold", "maxBytes"), "bad_value", "", out);
                    return true;
                }
                let from = out.len();
                rpc::reply(id, out);
                if jobs::output(&self.core, sid, &job, n, out) {
                    out.extend_from_slice(b"}\n");
                } else {
                    out.truncate(from);
                    jobs::refuse(id, "unknown_job", out);
                }
            }
            8 => self.loop_now(id, k, p),
            9 => self.unloop(id, k),
            10 => self.view(id, k, &job),
            11 => self.unview(id, k, &job),
            12 => self.talk(id, k, &job, p),
            13 => self.break_in(id, k, &job),
            14 => {
                let mut body = Vec::new();
                let Some(driver) = self.core.request(sid, &mut body, &mut self.lp) else {
                    refuse(id, rpc::INVALID, "busy", tx::PROMPT_RUNNING.get(), out);
                    return true;
                };
                let from = out.len();
                rpc::reply(id, out);
                out.extend_from_slice(b"{");
                kv(out, "driver", driver);
                out.extend_from_slice(b",\"request\":");
                // 模型写的参数照原文带着，里面可能有真的换行。
                let at = out.len();
                wire::on_one_line(core::str::from_utf8(&body).unwrap_or(""), out);
                // 日志被截短、改过的，拼不出来。
                if !core::str::from_utf8(&out[at..]).is_ok_and(crate::base::json::valid) {
                    out.truncate(from);
                    refuse(id, rpc::INTERNAL, apart!("cold", "unreadable"), &words::told(NOT_READ), out);
                    return true;
                }
                out.extend_from_slice(b"}}\n");
            }
            15 => self.put_in(id, k, p),
            16 => self.unsay(id, k, p),
            17 => self.widen(id, k, p),
            _ => match jobs::stop(&mut self.core, &mut self.lp, sid, &job, &mut self.desk.chats[k].more) {
                Ok(()) => self.desk.chats[k].more.owed.stops.push((id.into(), job)),
                Err(why) => jobs::refuse(id, why, out),
            },
        }
        self.settle();
        true
    }

    /// 第 `k` 个会话正在回答，或者有一句等着回答：答一句办不了。
    #[lean]
    fn occupied(&mut self, id: &str, k: usize) -> bool {
        let c = &self.desk.chats[k];
        let busy = c.ask.is_some() || self.core.busy(c.sid);
        if busy {
            refuse(id, rpc::INVALID, "busy", tx::PROMPT_RUNNING.get(), &mut self.desk.out);
        }
        busy
    }

    /// 撤掉第 `turn` 轮和它以后的；没有写的是最后一轮。和一次一次地 `/undo` 撤到那里是一样的。
    #[lean]
    fn undo(&mut self, id: &str, k: usize, p: Raw) {
        let turn = given(p, apart!("cold", "turn"));
        let want = turn.map(#[cold] |t| t.as_u64());
        if want == Some(None) {
            return bad(id, apart!("cold", "turn"), "bad_value", "", &mut self.desk.out);
        }
        if self.occupied(id, k) {
            return;
        }
        let Desk { chats, out, .. } = &mut self.desk;
        let c = &mut chats[k];
        let log = self.core.log(c.sid);
        let turns = log.turns();
        let at = match want.flatten() {
            None if turns.is_empty() => return refuse(id, rpc::INVALID, "nothing_to_revert", tx::NO_UNDO.get(), out),
            None => turns.len() - 1,
            Some(n) => match turns.iter().position(#[cold] |&t| t as u64 + 1 == n) {
                Some(at) => at,
                None => {
                    let gone = undone(log, (n as usize).wrapping_sub(1));
                    let data = fmt::fill("{\"field\":\"turn\",\"reason\":\"unknown_turn\",\"undone\":%}", &[S(if gone { "true" } else { "false" })]);
                    return rpc::fault(id, rpc::PARAMS, if gone { say::UNDONE_TURN } else { say::FAR_TURN }.get(), &data, out);
                }
            },
        };
        let (from, e) = (turns[at], log.entries());
        let mut said = String::from("{\"turns\":[");
        for (i, &t) in turns[at..].iter().enumerate() {
            fmt::put(&mut said, &[if i > 0 { "," } else { "" }]);
            fmt::num(t as u64 + 1, &mut said);
        }
        said.push_str("],\"prompt\":[");
        // 开头几行里人说的；一起到的回报不算。
        let head = (from..e.len()).take_while(#[cold] |&i| matches!(e[i].kind, log::USER | log::OTHER));
        for i in head.filter(#[cold] |&i| pages::said(e[i].kind, e[i].flags)) {
            past::blocks(log, i, &mut #[cold] |b| {
                let sep = if said.ends_with('[') { "" } else { "," };
                fmt::put(&mut said, &[sep, b]);
            });
        }
        let (mut folds, mut clears) = (0, 0);
        for i in (from..e.len()).filter(#[cold] |&i| e[i].kind == log::COMPACT) {
            let clear = log.near(i, true).number("\"after\":").unwrap_or(0) == 0;
            (folds, clears) = (folds + !clear as u64, clears + clear as u64);
        }
        let jobs = jobs::since(&self.core, c.sid, from);
        said += &fmt::fill("],\"undid\":{\"compactions\":%,\"clears\":%,\"jobs\":%}}}\n", &[N(folds), N(clears), N(jobs)]);
        let at = (log.rev(), from as u32);
        if !self.core.edit(c.sid, at, &mut self.lp) {
            let why = words::told(crate::core::acp::NO_LOG);
            return refuse(id, rpc::INTERNAL, apart!("cold", "internal"), &why, out);
        }
        rpc::reply(id, out);
        out.extend_from_slice(said.as_bytes());
        c.due = true;
    }

    /// 改名，正在回答时也可以，同 `/rename`；`title` 是 `null`、空的是不要名字了。
    #[lean]
    fn rename(&mut self, id: &str, k: usize, p: Raw) {
        let out = &mut self.desk.out;
        let mut title = String::new();
        match p.child("title") {
            None if p.child("ai").is_some() => return bad(id, "ai", "unsupported", tx::RENAME_USE.get(), out),
            Some(t) if t.0 == "null" || t.unescape_into(&mut title) => {}
            _ => return bad(id, "title", "bad_value", "", out),
        }
        let title = match words::phone::named(&title) {
            Ok(title) => title,
            Err(why) => return bad(id, "title", apart!("cold", "too_long"), &why, out),
        };
        let c = &mut self.desk.chats[k];
        let kept = self.core.rename(c.sid, &title);
        // 还没有说过话的，目录还没有，写不了：名字先记着，说第一句的时候一起写。
        let said = self.core.log(c.sid).len() > 0;
        if kept && said {
            return c.more.owed.names.push((id.into(), title));
        }
        if kept {
            c.more.owed.names.push(Default::default());
        }
        c.named(id, &title, &mut self.desk.out);
    }

    /// 同 `/context`：会话的上下文窗口改成 `window`，0 是照默认的；没有写的只说现在的。
    #[lean]
    fn widen(&mut self, id: &str, k: usize, p: Raw) {
        self.reread();
        let Desk { chats, out, .. } = &mut self.desk;
        let c = &mut chats[k];
        if let Some(v) = p.child("window") {
            let Some(n) = v.as_u64().filter(#[cold] |n| *n == 0 || Core::WINDOWS.contains(n)) else {
                let mut why = String::new();
                say::WINDOW_RANGE.put(&[N(*Core::WINDOWS.start()), N(*Core::WINDOWS.end())], &mut why);
                return bad(id, "window", "bad_value", &why, out);
            };
            self.core.set_window(c.sid, n as u32);
            // 和上一次一样也报。
            c.told.clear();
            c.due = true;
        }
        rpc::reply(id, out);
        out.extend_from_slice(fmt::fill("{%}}\n", &[S(&windows(&self.core, c.sid))]).as_bytes());
    }

    /// 有哪几张预设。
    #[lean]
    fn presets(&mut self, id: &str) {
        self.reread();
        let (out, (names, usual, wrote)) = (&mut self.desk.out, self.core.all_presets());
        rpc::reply(id, out);
        out.extend_from_slice(b"{\"presets\":[");
        for (i, name) in names.iter().enumerate() {
            rpc::item(out);
            kv(out, "id", name);
            kv(out, "name", words::preset(name));
            let yes = #[cold] |b: bool| S(if b { "true" } else { "false" });
            out.extend_from_slice(fmt::fill(",\"builtin\":%,\"default\":%}", &[yes(i < 2), yes(*name == usual)]).as_bytes());
        }
        out.push(b']');
        kv(out, "default", &usual);
        if wrote.is_empty() || names.contains(&wrote) {
            out.extend_from_slice(b",\"missingDefault\":null");
        } else {
            kv(out, "missingDefault", &wrote);
        }
        let marks = [0, 1, 2].map(#[cold] |i| S(tx::PRESET_IS.at(i).get()));
        out.extend_from_slice(fmt::fill(",\"marks\":{\"builtin\":\"@\",\"default\":\"@\",\"current\":\"@\",\"join\":\"@\"}}}\n", &[marks[0], marks[1], marks[2], S(words::sep())]).as_bytes());
    }

    /// 换预设：排在这一轮后面，见 [`Server::owed`]。
    #[lean]
    fn preset(&mut self, id: &str, k: usize, p: Raw) {
        let (mut name, mut how, usual) = (String::new(), String::new(), given(p, "default").map_or("false", #[cold] |d| d.0));
        let wrong = if !p.child("preset").is_some_and(#[cold] |v| v.unescape_into(&mut name)) {
            "preset"
        } else if given(p, "how").is_some_and(#[cold] |v| !v.unescape_into(&mut how) || !matches!(&*how, "ask" | "now")) {
            "how"
        } else if !matches!(usual, "true" | "false") {
            "default"
        } else {
            ""
        };
        if !wrong.is_empty() {
            return bad(id, wrong, "bad_value", "", &mut self.desk.out);
        }
        self.reread();
        if !self.core.all_presets().0.contains(&name) {
            return unknown(id, &name, &mut self.desk.out);
        }
        self.desk.chats[k].more.owed.wears.push(Wear { id: id.into(), name, ask: how != "now", usual: usual == "true", sent: None });
    }

    /// 新会话要用哪一张，没有说的是 `None`；写错了的答了错，交回 `Err`。
    #[lean]
    pub fn asked_preset(&mut self, id: &str, p: Raw) -> Result<Option<String>, ()> {
        let mut name = String::new();
        let asked = p.child("_meta").and_then(#[cold] |m| given(m.child("litemiyu")?, "preset"));
        match asked.filter(#[cold] |_| on()) {
            None => return Ok(None),
            Some(v) if !v.unescape_into(&mut name) => bad(id, "preset", "bad_value", "", &mut self.desk.out),
            Some(_) if self.core.all_presets().0.contains(&name) => return Ok(Some(name)),
            Some(_) => unknown(id, &name, &mut self.desk.out),
        }
        Err(())
    }

    /// 全部停下：这一轮、后台命令、子代理、挂着的定时。都停完了才回答。
    #[lean]
    fn halt_all(&mut self, id: &str, k: usize) {
        let Desk { chats, out, .. } = &mut self.desk;
        let c = &mut chats[k];
        let (open, (jobs, mates)) = (self.core.busy(c.sid), self.core.at_work(c.sid));
        let yes = #[cold] |b: bool| S(if b { "true" } else { "false" });
        let did = [yes(open || c.ask.is_some()), N(jobs.len() as u64), N(mates.len() as u64), yes(self.core.standing(c.sid).1.is_some())];
        let did = fmt::fill("{\"turn\":%,\"commands\":%,\"agents\":%,\"loop\":%}}\n", &did);
        c.give_up(false, out);
        let mates: Vec<_> = mates.into_iter().map(#[cold] |m| m.1.sid).collect();
        self.core.stop(c.sid, &mut self.lp);
        mates.into_iter().for_each(#[cold] |m| c.more.halt(&mut self.core, m, &mut self.lp));
        c.more.owed.halts.push(Halt { id: id.into(), open, did });
    }

    /// 第 `k` 个会话在跑的几项变了的，报整份列表。新派出去的等派它的那一步报完（先记成 [`HELD`]），做完了又叫起来的不等。
    #[lean]
    pub fn news(&mut self, k: usize) {
        let Desk { chats, out, .. } = &mut self.desk;
        let c = &mut chats[k];
        if c.more.jobs.is_empty() && !self.core.leads() && self.core.standing(c.sid).0 == 0 {
            return;
        }
        let mut now = Vec::new();
        jobs::signs(&self.core, c.sid, "", &mut now);
        if !c.more.ran.is_empty() {
            // 编号后面都带着点：两个点的是子代理派的，和这一步没有关系。
            let (seen, core, sid) = (&c.more.jobs, &self.core, c.sid);
            for x in &mut now {
                if x.0.matches('.').count() < 2 && !seen.iter().any(#[cold] |o| o.0 == x.0 && *o.1 != *HELD) && !jobs::again(core, sid, &x.0) {
                    x.1 = HELD.into();
                }
            }
            // 还压着就结束了的也留着，到时候当成结束了的报一次。
            for (id, how) in seen {
                if **how == *HELD && !now.iter().any(#[cold] |x| x.0 == *id) && !jobs::again(core, sid, id) {
                    now.push((id.clone(), HELD.into()));
                }
            }
        }
        let was = core::mem::replace(&mut c.more.jobs, now);
        let now = &c.more.jobs;
        // 一起变的几个只报一次：结束了的先说。
        let gone = was.iter().find(#[cold] |o| !now.iter().any(#[cold] |x| x.0 == o.0));
        let Some((id, _)) = gone.or_else(#[cold] || now.iter().find(#[cold] |x| *x.1 != *HELD && !was.contains(x))) else { return };
        note("_litemiyu/session/jobs", &c.id, out);
        kv(out, "changed", id.trim_end_matches('.'));
        jobs::list(&self.core, c.sid, &mut c.more, out);
        out.extend_from_slice(b"}}\n");
    }

    /// 第 `k` 个会话等着办完的几句，办完了的回答。
    #[lean]
    pub fn owed(&mut self, k: usize) {
        let Desk { chats, out, .. } = &mut self.desk;
        let c = &mut chats[k];
        let (core, sid) = (&mut self.core, c.sid);
        let (idle, still) = (!core.busy(sid), !c.more.jobs.is_empty());
        c.more.owed.stops.retain(#[cold] |(id, job)| {
            let done = jobs::stopped(core, sid, job);
            if let Some(how) = &done {
                rpc::reply(id, out);
                out.extend_from_slice(fmt::fill("{\"job\":\"@\",%}}\n", &[S(job), S(how)]).as_bytes());
            }
            done.is_none()
        });
        c.more.owed.halts.retain_mut(#[cold] |h| {
            h.open &= !idle;
            let done = !h.open && !still;
            if done {
                rpc::reply(&h.id, out);
                out.extend_from_slice(h.did.as_bytes());
            }
            !done
        });
        while idle && c.more.owed.wears.first().is_some_and(#[cold] |w| w.sent.is_none()) {
            let w = c.more.owed.wears.remove(0);
            match core.breaks(sid, &w.name) {
                None => unknown(&w.id, &w.name, out),
                Some(true) if w.ask => {
                    rpc::reply(&w.id, out);
                    let [a, b, c] = [0, 1, 2].map(#[cold] |i| S(tx::ANSWERS.at(i).get()));
                    out.extend_from_slice(fmt::fill("{\"changed\":false,\"ask\":{\"text\":\"@\",\"choices\":[\"@\",\"@\",\"@\"]}}}\n", &[S(tx::ASK.get()), a, b, c]).as_bytes());
                }
                Some(_) => {
                    let new = core.set_preset(sid, &w.name, w.usual, &mut self.lp);
                    if w.usual {
                        c.more.owed.wears.insert(0, Wear { sent: Some(new), ..w });
                        break;
                    }
                    c.wore(core, &w, new, None, out);
                }
            }
        }
    }

    /// 写进硬盘的几样，好了没有：会话的名字，默认的预设。
    #[lean]
    pub fn saved(&mut self) {
        while let Some((sid, kind, kept)) = self.core.kept() {
            let Some(k) = self.desk.of(sid) else { continue };
            let Desk { chats, out, .. } = &mut self.desk;
            let (c, why) = (&mut chats[k], kept.and_then(#[cold] |k| k.err()).map(#[cold] |e| line::cause(&e)));
            if kind == Core::NAME && !c.more.owed.names.is_empty() {
                let (id, title) = c.more.owed.names.remove(0);
                match why {
                    _ if id.is_empty() => {}
                    None => c.named(&id, &title, out),
                    Some(why) => {
                        let mut said = String::new();
                        tx::NAME_LOST.put(&[S(&why)], &mut said);
                        refuse(&id, rpc::INTERNAL, apart!("cold", "internal"), &said, out);
                    }
                }
            } else if matches!(kind, Core::PRESET | Core::USUAL) && c.more.owed.wears.first().is_some_and(#[cold] |w| w.sent.is_some()) {
                let w = c.more.owed.wears.remove(0);
                c.wore(&self.core, &w, w.sent == Some(true), why, out);
            }
        }
    }

    /// 第 `k` 个会话钉着的预设在配置里改了、删了的，报一声。
    #[lean]
    pub fn pinned(&mut self, k: usize) {
        let Desk { chats, out, .. } = &mut self.desk;
        let c = &mut chats[k];
        let now = worn(&self.core, c.sid);
        if !c.more.worn.is_empty() && c.more.worn != now {
            note("_litemiyu/session/preset/state", &c.id, out);
            out.extend_from_slice(fmt::fill(",\"preset\":%}}\n", &[S(&now)]).as_bytes());
        }
        c.more.worn = now;
    }
}

impl Server {
    /// 关、删一个会话，单独打开着的、它派的几个跟着放开了：这里也不留。留着的话，它们的位子给了后来的会话，要答的、要说的就认错了会话。
    #[lean]
    pub fn gone_too(&mut self) {
        let Desk { chats, out, .. } = &mut self.desk;
        let gone = chats.extract_if(.., #[cold] |c| !self.core.seated(c.sid) || self.core.id(c.sid) != c.id);
        for mut c in gone {
            c.leave(out);
            c.give_up(true, out);
        }
    }
}

impl Chat {
    /// 改好了名。
    #[lean]
    fn named(&self, id: &str, title: &str, out: &mut Vec<u8>) {
        let title = if title.is_empty() { "null".into() } else { fmt::fill("\"@\"", &[S(title)]) };
        wire::update(&self.id, "session_info_update", out);
        out.extend_from_slice(fmt::fill(",\"title\":%%", &[S(&title), S(wire::SHUT)]).as_bytes());
        rpc::reply(id, out);
        out.extend_from_slice(fmt::fill("{\"title\":%}}\n", &[S(&title)]).as_bytes());
    }

    /// 换好了预设：`new` 是会话的那一张真的变了；`why` 是没有设成默认的原因。
    #[lean]
    fn wore(&mut self, core: &Core, w: &Wear, new: bool, why: Option<String>, out: &mut Vec<u8>) {
        self.more.worn = worn(core, self.sid);
        let (worn, mut said) = (&self.more.worn, String::from("null"));
        if new {
            said.clear();
            tx::WORN.put(&[S(words::preset(&w.name))], &mut said);
            said = fmt::fill("\"@\"", &[S(&said)]);
            note("_litemiyu/session/preset", &self.id, out);
            out.extend_from_slice(fmt::fill(",\"preset\":%,\"said\":%}}\n", &[S(worn), S(&said)]).as_bytes());
            looping::commands(core, self, out);
        }
        rpc::reply(&w.id, out);
        let yes = #[cold] |b: bool| S(if b { "true" } else { "false" });
        out.extend_from_slice(fmt::fill("{\"changed\":%,\"preset\":%,\"said\":%,\"default\":%", &[yes(new), S(worn), S(&said), yes(w.usual && why.is_none())]).as_bytes());
        if let Some(why) = why {
            said.clear();
            tx::NOT_USUAL.put(&[S(&why)], &mut said);
            kv(out, "defaultError", &said);
        }
        out.extend_from_slice(b"}}\n");
    }

    /// 会话要放开了，等着的话没有送出去，还没有回答的几句都答：没有这个会话了。
    #[lean]
    pub fn leave(&mut self, out: &mut Vec<u8>) {
        if !self.more.waits.all.is_empty() {
            self.more.waits.over(&self.id, None, out);
        }
        let Owed { names, wears, stops, halts } = core::mem::take(&mut self.more.owed);
        let ids = names.into_iter().chain(stops).map(#[cold] |x| x.0).chain(wears.into_iter().map(#[cold] |w| w.id)).chain(halts.into_iter().map(#[cold] |h| h.id));
        let ids = ids.chain(core::mem::take(&mut self.more.seen).into_iter().flat_map(#[cold] |s| s.asks));
        for id in ids.filter(#[cold] |id| !id.is_empty()) {
            rpc::fault(&id, rpc::NOT_FOUND, &words::told(NO_SUCH), &fmt::fill("{\"sessionId\":\"%\"}", &[S(&self.id)]), out);
        }
    }
}
