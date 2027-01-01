//! 切进一个子代理看它的对话，往里说话，打断它这一轮。发的更新写着子代理自己的会话编号，先照日志重放到现在，以后流到哪发到哪；日志里不是流出来的几行（人
//! 说的、回报、压缩、一轮的明细）写进去以后照重放的样子发。没有人看的不发，也不攒。属于 head 层。

use super::*;
use crate::core::acp::ToolKind;
use past::Past;
use words::phone::say;

/// 切进去看着的一个。
pub struct Seen {
    job: String,
    title: String,
    /// 当成一个会话报，只用到流出来的那几样。
    chat: Chat,
    /// 重放过了，日志报到第几行；日志还没有读完的是 `None`。
    past: Option<(Past, usize)>,
    /// 等着重放完了才答的几句。
    pub asks: Vec<String>,
    /// 日志读不了，因为什么。
    lost: String,
}

impl Seen {
    /// 答看它的那几句。
    #[lean]
    fn reply(&mut self, core: &Core, out: &mut Vec<u8>) {
        let mut tag = String::new();
        tx::AGENT_TAG.put(&[S(&self.title)], &mut tag);
        for id in core::mem::take(&mut self.asks) {
            rpc::reply(&id, out);
            let word = #[cold] |on: bool| S(if on { "true" } else { "false" });
            let (fork, running) = (word(core.log(self.chat.sid).forked()), word(core.busy(self.chat.sid)));
            let form = "{\"job\":\"@\",\"session\":\"%\",\"fork\":%,\"running\":%,\"tag\":\"@\"}}\n";
            out.extend_from_slice(fmt::fill(form, &[S(&self.job), S(&self.chat.id), fork, running, S(tag.trim())]).as_bytes());
        }
    }
}

/// 会话 `session` 没有了、读不了。
#[lean]
fn gone(id: &str, session: &str, why: &str, out: &mut Vec<u8>) {
    let data = fmt::fill("{\"reason\":\"session_gone\",\"session\":\"@\"}", &[S(session)]);
    rpc::fault(id, rpc::NOT_FOUND, &words::told(why), &data, out);
}

/// 不是开着的会话的一条更新：看着的子代理的，照现场的样子发。
#[lean]
pub fn flow(desk: &mut Desk, sid: SessionId, u: &Update) {
    let Desk { chats, out, .. } = desk;
    for s in chats.iter_mut().flat_map(#[cold] |c| &mut c.more.seen).filter(#[cold] |s| s.chat.sid == sid) {
        if s.past.is_some() {
            before(&mut s.chat, u, out);
            stream(&mut s.chat, u, out);
        } else if let Update::TurnEnd { error: Some(why), .. } = u {
            s.lost = (*why).into();
        }
    }
}

/// 会话列表里编号是 `id` 的那一项：没有打开，别的会话发来了几封信。
#[lean]
pub fn mail(core: &Core, id: &str, out: &mut Vec<u8>) {
    let n = if on() { core.mail(id) } else { 0 };
    if n > 0 {
        out.extend_from_slice(fmt::fill(apart!("cold", ",\"_meta\":{\"litemiyu\":{\"mail\":%}}"), &[N(n as u64)]).as_bytes());
    }
}

impl Server {
    /// 第 `k` 个会话派的 `job`；没有它的答了错，是 `None`。
    #[lean]
    fn agent(&mut self, id: &str, k: usize, job: &str) -> Option<jobs::Agent> {
        let Desk { chats, out, .. } = &mut self.desk;
        let c = &chats[k];
        jobs::agent(&self.core, c.sid, job, &c.more.talk).map_err(#[cold] |why| jobs::refuse(id, why, out)).ok()
    }

    /// 切进去看。日志读完、重放完了才答，见 [`Server::follow`]；已经在看的从头再来一遍。
    #[lean]
    pub fn view(&mut self, id: &str, k: usize, job: &str) {
        let Some(a) = self.agent(id, k, job) else { return };
        let sid = match self.core.watch(&a.session, &mut self.lp) {
            Ok(sid) => sid,
            Err(why) => return gone(id, &a.session, why, &mut self.desk.out),
        };
        let c = &mut self.desk.chats[k];
        let chat = Chat { sid, id: a.session, cwd: self.core.cwd(sid).into(), ask: None, calls: Vec::new(), fold: 0, due: false, moved: false, told: Vec::new(), spent: Default::default(), paged: None, more: Default::default() };
        let mut asks = c.more.seen.extract_if(.., #[cold] |s| s.job == job).next().map_or_else(Vec::new, #[cold] |s| s.asks);
        asks.push(id.into());
        c.more.seen.push(Seen { job: job.into(), title: a.title, chat, past: None, asks, lost: String::new() });
    }

    /// 不看了。还没有等到的那一句先答。
    #[lean]
    pub fn unview(&mut self, id: &str, k: usize, job: &str) {
        let Desk { chats, out, .. } = &mut self.desk;
        let mine = chats[k].more.seen.extract_if(.., #[cold] |s| s.job == job).next();
        if let Some(mut s) = mine {
            s.reply(&self.core, out);
            self.core.unwatch(s.chat.sid, &mut self.lp);
        }
        rpc::reply(id, out);
        out.extend_from_slice(fmt::fill("{\"job\":\"@\",\"viewing\":false}}\n", &[S(job)]).as_bytes());
    }

    /// 第 `k` 个会话里看着的几个：日志读完了的重放，多出来的几行报上，已经没有了的不再看。
    #[lean]
    pub fn follow(&mut self, k: usize) {
        let mut j = 0;
        while let Desk { chats, out, count, .. } = &mut self.desk
            && let seen = &mut chats[k].more.seen
            && let Some(s) = seen.get_mut(j)
        {
            let sid = s.chat.sid;
            let here = self.core.seated(sid) && self.core.id(sid) == s.chat.id;
            if !here || !s.lost.is_empty() {
                let s = seen.remove(j);
                let why = if s.lost.is_empty() { NO_SUCH } else { &s.lost };
                s.asks.iter().for_each(#[cold] |id| gone(id, &s.chat.id, why, out));
                if here {
                    self.core.unwatch(sid, &mut self.lp);
                }
                continue;
            }
            j += 1;
            if self.core.loading(sid) {
                continue;
            }
            let log = self.core.log(sid);
            let Some((past, at)) = &mut s.past else {
                self.show(k, j - 1);
                continue;
            };
            let from = core::mem::replace(at, log.len());
            // 回答、调用、结果已经流过了。
            let new = (from..log.len()).filter(#[cold] |&i| !matches!(log.entries()[i].kind, log::ASSISTANT | log::TOOL | log::OTHER));
            for (n, i) in new.enumerate() {
                if n == 0 {
                    past.grow(log);
                }
                past.row(&self.core, &s.chat, i, out, count);
            }
        }
    }

    /// 看着的第 `j` 个从头报到现在：写完的几行照日志，正在流着的这一条，已经到了的思考、回答各一段。
    #[lean]
    fn show(&mut self, k: usize, j: usize) {
        let sid = self.desk.chats[k].more.seen[j].chat.sid;
        let mut past = Past::new(self.core.log(sid), self.desk.folds);
        let len = self.core.log(sid).len();
        for i in self.core.log(sid).top()..len {
            let Desk { chats, out, count, .. } = &mut self.desk;
            past.row(&self.core, &chats[k].more.seen[j].chat, i, out, count);
            if self.desk.out.len() > replay::ENOUGH {
                self.flush();
            }
            if self.dead {
                return;
            }
        }
        let Desk { chats, out, .. } = &mut self.desk;
        let s = &mut chats[k].more.seen[j];
        s.chat.more.ran.extend(past.running());
        let (said, calls) = arrived(&mut self.core, sid);
        stream(&mut s.chat, &Update::AgentThoughtChunk { text: &said[0] }, out);
        stream(&mut s.chat, &Update::AgentMessageChunk { text: &said[1] }, out);
        for [id, name] in &calls {
            stream(&mut s.chat, &Update::ToolCall { id, name, title: "", kind: ToolKind::Other, raw_input: "" }, out);
        }
        s.past = Some((past, len));
        s.reply(&self.core, out);
    }

    /// 往里说一句：只取字，不认命令。它在忙的跟着下一次请求走，歇着的、放开了的叫起来另开一轮。
    #[lean]
    pub fn talk(&mut self, id: &str, k: usize, job: &str, p: Raw) {
        let Some(a) = self.agent(id, k, job) else { return };
        let mut said = String::new();
        p.child("prompt").unwrap_or(Raw("[]")).each(&mut #[cold] |b| {
            if text(b, "type") == "text" {
                said += &text(b, "text");
            }
        });
        if said.trim().is_empty() {
            return session::bad(id, "prompt", "bad_value", "", &mut self.desk.out);
        }
        self.reread();
        let to = if a.able { self.core.address(a.up, a.n, &mut self.lp) } else { None };
        let Some(to) = to else {
            if a.able {
                self.desk.chats[k].more.quiet(a.session);
            }
            return rpc::fault(id, rpc::INVALID, say::AGENT_OVER.get(), "{\"field\":\"job\",\"reason\":\"session_stopped\"}", &mut self.desk.out);
        };
        self.core.say(to, Said { text: said, ..Said::default() }, &mut self.lp);
        self.desk.done(id);
    }

    /// 打断它这一轮，不停掉它。
    #[lean]
    pub fn break_in(&mut self, id: &str, k: usize, job: &str) {
        let Some(a) = self.agent(id, k, job) else { return };
        let on = a.live.is_some_and(#[cold] |s| self.core.interrupt(s, &mut self.lp));
        let out = &mut self.desk.out;
        rpc::reply(id, out);
        out.extend_from_slice(if on { b"{\"interrupted\":true}}\n" } else { b"{\"interrupted\":false}}\n" });
    }
}

impl Chat {
    /// 打开好了：以前派的子代理不能再和它说话。再载入一次的不重新算。
    #[cold]
    pub fn dated(&mut self, how: How) {
        if how != How::New && self.more.talk.since == 0 {
            self.more.talk.since = fmt::now_ms();
        }
    }
}
