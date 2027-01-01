//! 循环和定时：状态的通知，输入框里的 `/loop`，正忙的时候当场开、当场停。规矩都是核心的（[`Core::repeat`]），这里只管报。属于 head 层。

use super::*;
use words::phone::say;

/// 报过的样子：编号，下一次是什么时候，交过几次。
pub type Told = Option<(u32, u64, u32)>;

/// `said` 是一条 `/loop` 的话，后面写的是什么。
#[lean]
pub fn typed(said: &str) -> Option<&str> {
    let rest = said.trim().strip_prefix("/loop")?;
    (rest.is_empty() || rest.starts_with(char::is_whitespace)).then(#[cold] || rest.trim_start())
}

/// 会话 `sid` 开得了循环。
#[lean]
pub fn able(core: &Core, sid: SessionId) -> bool {
    core.loops(sid, "").is_ok()
}

/// 会话 `c` 能用的几条命令，写在 [`options::commands`] 那几条后面。
#[lean]
pub(in crate::head::acp) fn commands(core: &Core, c: &Chat, out: &mut Vec<u8>) {
    options::commands(&c.id, out);
    if able(core, c.sid) {
        let shut = "]}}}\n";
        out.truncate(out.len() - shut.len());
        let form = ",{\"name\":\"loop\",\"description\":\"@\",\"input\":{\"hint\":\"@\"}}%";
        out.extend_from_slice(fmt::fill(form, &[S(tx::ABOUT.at(11).get()), S(tx::TAKES.at(3).get().trim()), S(shut)]).as_bytes());
    }
}

impl Chat {
    /// 循环变了的报一声；倒着数的不算变。
    #[lean]
    pub fn looping(&mut self, core: &Core, out: &mut Vec<u8>) {
        let now = core.looped(self.sid);
        let told = now.as_ref().map(#[cold] |l| (l.id, l.at, l.count));
        if core::mem::replace(&mut self.more.looped, told) == told {
            return;
        }
        note("_litemiyu/session/loop", &self.id, out);
        let Some(l) = now else {
            return out.extend_from_slice(b",\"loop\":null}}\n");
        };
        out.extend_from_slice(fmt::fill(",\"loop\":{\"id\":\"t%\",\"pace\":\"%\"", &[N(l.id as u64), S(l.pace)]).as_bytes());
        if l.every > 0 {
            kn(out, "every", l.every);
        }
        kv(out, "prompt", l.prompt);
        out.extend_from_slice(if l.auto { b",\"auto\":true" } else { b",\"auto\":false" });
        if l.at > 0 {
            kn(out, apart!("cold", "next"), l.at);
        }
        // 撤回以后没有「恢复」，到点的从来不搁着。
        out.extend_from_slice(fmt::fill(",\"held\":false,\"count\":%}}}\n", &[N(l.count as u64)]).as_bytes());
    }

    /// 重开的会话里，上一次退出时挂着的循环、定时没有了：说一声，字同界面。
    #[lean]
    pub fn closed(&self, core: &Core, out: &mut Vec<u8>) {
        if let Some(looped) = core.stopped(self.sid) {
            result(&self.id, &words::phone::left(looped), "loop", "closed", None, out);
        }
    }

    /// 照 `/loop` 后面写的 `words` 办，状态先报。交回给人看的一句，和 `notice` 那一格；不照办的是代号和为什么。
    #[lean]
    fn repeat(&mut self, core: &mut Core, lp: &mut Loop, words: &str, out: &mut Vec<u8>) -> Result<(String, String), (&'static str, String)> {
        let sid = self.sid;
        let starts = core.loops(sid, words).map_err(#[cold] |why| (if able(core, sid) { "bad_params" } else { apart!("cold", "loop_unavailable") }, words::told(why)))?;
        let once = core.looped(sid).is_some_and(#[cold] |l| l.pace == apart!("cold", "once"));
        let done = core.repeat(sid, words, lp);
        self.looping(core, out);
        let form = apart!("cold", "{\"command\":\"loop\",\"result\":\"%\"%}");
        let l = match (done, core.looped(sid).filter(#[cold] |_| starts)) {
            (Err(why), _) => return Ok((words::told(why), String::from("{\"command\":\"loop\",\"result\":\"none\"}"))),
            (_, None) => {
                let said = if once { tx::WAKEUP_STOPPED } else { tx::LOOP_STOPPED }.get();
                return Ok((said.into(), String::from("{\"command\":\"loop\",\"result\":\"stopped\"}")));
            }
            (_, Some(l)) => l,
        };
        let mut more = fmt::fill(",\"pace\":\"%\"", &[S(if l.auto { "auto" } else { l.pace })]);
        if l.every > 0 {
            more += &fmt::fill(",\"every\":%", &[N(l.every)]);
        }
        Ok((words::phone::repeats(l.every, if l.auto { "" } else { l.prompt }), fmt::fill(form, &[S("started"), S(&more)])))
    }
}

impl Server {
    /// 第 `k` 个会话空了，等着的 `/loop` 就办：开成了的，这一句就是它的头一轮。
    #[lean]
    pub fn loops(&mut self, k: usize) {
        let Desk { out, chats, .. } = &mut self.desk;
        let c = &mut chats[k];
        if self.core.busy(c.sid) {
            return;
        }
        let Some(Ask { of: Of::Loop(words), .. }) = &mut c.ask else { return };
        let (words, from) = (core::mem::take(words), self.core.log(c.sid).len());
        let (said, notice) = c.repeat(&mut self.core, &mut self.lp, &words, out).unwrap_or_else(#[cold] |(_, said)| (said, "{\"command\":\"loop\",\"result\":\"bad_params\"}".into()));
        wire::write_json(&c.id, &Update::AgentMessageChunk { text: &said }, out);
        meta(out, &fmt::fill("\"notice\":%", &[S(&notice)]));
        if !notice.contains("\"started\"") {
            c.ask.take().iter().for_each(#[cold] |a| ended(&a.id, "end_turn", out));
            c.due = true;
        } else if let Some(a) = &mut c.ask {
            (a.sent, a.of) = (true, Of::Say);
            (c.more.on, c.more.from) = (true, from);
        }
    }

    /// 当场停掉第 `k` 个会话的循环、定时，正在跑的一轮不停。
    #[lean]
    pub fn unloop(&mut self, id: &str, k: usize) {
        let Desk { out, chats, .. } = &mut self.desk;
        let (said, notice) = chats[k].repeat(&mut self.core, &mut self.lp, "off", out).unwrap_or_default();
        rpc::reply(id, out);
        let form = "{\"stopped\":%,\"said\":\"@\"}}\n";
        out.extend_from_slice(fmt::fill(form, &[S(if notice.contains("\"stopped\"") { "true" } else { "false" }), S(&said)]).as_bytes());
    }

    /// 第 `k` 个会话正忙，当场开一个循环：交的头一次跟着这一轮的下一次请求走，没有下一次的，接着自己开一轮。
    #[lean]
    pub fn loop_now(&mut self, id: &str, k: usize, p: Raw) {
        let Desk { out, chats, .. } = &mut self.desk;
        let (c, mut words) = (&mut chats[k], String::new());
        if !p.child("words").is_some_and(#[cold] |w| w.unescape_into(&mut words)) {
            return session::bad(id, "words", "bad_value", "", out);
        }
        if let Err(why) = self.core.loops(c.sid, "") {
            return session::refuse(id, rpc::INVALID, apart!("cold", "loop_unavailable"), &words::told(why), out);
        }
        if !self.core.busy(c.sid) && c.ask.is_none() {
            return session::refuse(id, rpc::INVALID, "not_running", say::NOT_RUNNING.get(), out);
        }
        match c.repeat(&mut self.core, &mut self.lp, &words, out) {
            Err((why, said)) => session::bad(id, "words", why, &said, out),
            Ok((said, notice)) => {
                rpc::reply(id, out);
                out.extend_from_slice(fmt::fill("{\"said\":\"@\",\"notice\":%}}\n", &[S(&said), S(&notice)]).as_bytes());
            }
        }
    }
}
