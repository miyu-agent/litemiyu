//! 设置、提示词、供应商、预设的内容、技能和工具这几种请求，规则都在配置程序里：转给旁边的 `mi-config --rpc` 办，它的回答原样交回。至多一个，
//! 要用时才起，一件一件地给它，闲够了就关掉。手机的程序里带着那些规则，不走这里，见 [`jobs::More`]。属于 head 层。
//!
//! 两头之间是一条连接，一行一句，密钥只从里面走：
//! - 它先说自己是哪一版：`{"version":"…"}`。不是同一版的不用它，两边的写法可能不一样。
//! - 我们说一句请求，和客户端说的一样；上网取完了东西再问的，多一格 `ran`：`{"args":[…],"code":0,"said":"…"}`。
//! - 它答一行：写好的回答，或者 `{"run":[…],"params":{…}}`，请我们照这几个参数另起一份去取，见 [`Next::Run`]。
//!
//! 连接断了它就退出，所以我们不管怎么没的，都不留下它。它在标准错误里写的也从这里来，不是这几种的一行不看。

use super::jobs::Ran;
use super::*;
use crate::base::door::pair;
use crate::head::shell::configurator;
use say::{CONFIG_STOPPED, OTHER_VERSION};
use std::collections::VecDeque;
use std::ffi::CString;
use words::phone::say;

/// 归它办的，方法名的头一段。
const OWN: &str = "settings\nprompt\nproviders\nmodels\npresets\nskills\ntools\n";

/// 一件还没有答的：请求的编号、方法、给它的一行。
struct Task {
    id: String,
    method: String,
    line: String,
}

/// 起着的一个。
struct Up {
    child: sys::Child,
    line: sys::Pipe,
    lines: rpc::Lines,
    /// 正在给它的一行写到了哪里；`None` 是还没有给。
    sent: Option<usize>,
    /// 说过自己是哪一版了，是同一版。
    met: bool,
}

#[derive(Default)]
pub struct Clerk {
    up: Option<Up>,
    tasks: VecDeque<Task>,
    /// 用不了的：代号、给人看的原因。用得了的是空的。
    pub lack: (&'static str, String),
}

impl Clerk {
    /// 手上没有事了，也不等它报是哪一版。
    #[cold]
    pub fn idle(&self) -> bool {
        self.tasks.is_empty() && self.up.as_ref().is_none_or(#[cold] |u| u.met)
    }

    /// 没有人等了。
    #[cold]
    pub fn forget(&mut self) {
        self.tasks.clear();
    }
}

/// 配置程序在哪。
#[cold]
fn place() -> PathBuf {
    #[cfg(test)]
    if let Some(at) = std::env::var_os("YUJIAN_TEST_CONFIGURATOR") {
        return at.into();
    }
    configurator()
}

impl Server {
    /// 没有起着的起一个；起不来的写下为什么，交回假。
    #[lean]
    pub fn meet(&mut self) -> bool {
        if self.clerk.up.is_some() {
            return true;
        }
        let at = place();
        // 都不写成固定的一组：那要一张指针表，每个进程起来都要改写。
        let [prog, word] = [at.as_os_str().as_encoded_bytes(), b"--rpc"].map(#[cold] |s| CString::new(s).unwrap_or_default());
        self.clerk.lack = Default::default();
        if let (Some(line), Some(theirs)) = pair()
            && let Ok(child) = sys::spawn(&prog, &[&word], &#[cold] |_| true, &[&self.core.pin()], Some((c".", [0, sys::raw(&theirs), sys::raw(&theirs)])))
        {
            self.lp.set(sys::raw(&line), CLERK, ev::READ);
            self.clerk.up = Some(Up { child, line, lines: rpc::Lines::new(0), sent: None, met: false });
            return true;
        }
        let mut said = String::new();
        tx::WHERE_CONFIGURATOR.put(&[S(&at.parent().unwrap_or(&at).to_string_lossy())], &mut said);
        self.clerk.lack = (apart!("cold", "config_missing"), said);
        false
    }

    /// 归它办的收下，排在后面；不是的交回假。`ran` 是它请我们取的取完了。
    #[lean]
    pub fn hand(&mut self, id: &str, method: &str, params: Raw, ran: Option<Ran>) -> bool {
        let own = method.strip_prefix("_litemiyu/").and_then(#[cold] |m| index(OWN, b'\n', crate::base::opt::split(m, '/')?.0));
        if own.is_none() || !phone::on() {
            return false;
        }
        let form = "{\"jsonrpc\":\"2.0\",\"id\":%,\"method\":\"@\",\"params\":%%}\n";
        let ran = ran.map_or_else(String::new, #[cold] |r| {
            let mut args = Vec::new();
            r.args.iter().for_each(#[cold] |a| {
                args.push(b',');
                crate::base::json::esc(&a.to_string_lossy(), &mut args);
            });
            let code = r.code.map_or_else(#[cold] || String::from("null"), #[cold] |c| fmt::fill("%", &[N(c as u64)]));
            fmt::fill(",\"ran\":{\"args\":[%],\"code\":%,\"said\":\"@\"}", &[S(args.get(1..).and_then(#[cold] |a| core::str::from_utf8(a).ok()).unwrap_or_default()), S(&code), S(r.said)])
        });
        let line = fmt::fill(form, &[S(id), S(method), S(params.0), S(&ran)]);
        self.clerk.tasks.push_back(Task { id: id.into(), method: method.into(), line });
        self.lp.timer_del(IDLE);
        self.pass();
        true
    }

    /// 排在头一个的给它。起不来的，排着的都答不行：再起也是一样。
    #[lean]
    fn pass(&mut self) {
        if self.clerk.tasks.is_empty() {
            return self.rest();
        }
        if !self.meet() {
            return self.fail(usize::MAX);
        }
        let (Some(u), Some(t)) = (&mut self.clerk.up, self.clerk.tasks.front()) else { return };
        if !u.met {
            return;
        }
        let (fd, bytes) = (sys::raw(&u.line), t.line.as_bytes());
        let mut at = u.sent.unwrap_or(0);
        while at < bytes.len()
            && let n @ 1.. = sys::pour(fd, &bytes[at..], -1, 0).0
        {
            at += n as usize;
        }
        u.sent = Some(at);
        self.lp.set(fd, CLERK, if at < bytes.len() { ev::READ | ev::WRITE } else { ev::READ });
    }

    /// 从这时起闲着，够久了就不用它。
    #[cold]
    fn rest(&mut self) {
        if self.clerk.up.is_some() {
            self.lp.timer(opt::CONFIG_IDLE_S.get() as u64 * 1000, IDLE);
        }
    }

    /// 闲够了。正替它取东西的接着等：取完了还要问它，它记着前一半。
    #[cold]
    pub fn rested(&mut self) {
        if self.jobs.is_empty() { self.dismiss() } else { self.rest() }
    }

    /// 前面的几件答办不了，照 [`Clerk::lack`] 说。
    #[lean]
    fn fail(&mut self, n: usize) {
        let (reason, said) = &self.clerk.lack;
        let data = fmt::fill("{\"reason\":\"%\"}", &[S(reason)]);
        for t in core::iter::from_fn(#[cold] || self.clerk.tasks.pop_front()).take(n) {
            rpc::fault(&t.id, rpc::INTERNAL, said, &data, &mut self.desk.out);
        }
    }

    /// 不用它了。不结束它：它读到头自己退出，正在写的配置写得完。
    #[lean]
    pub fn dismiss(&mut self) {
        if let Some(u) = self.clerk.up.take() {
            self.lp.del(sys::raw(&u.line));
            u.child.loose(false);
        }
        self.lp.timer_del(IDLE);
    }

    /// 它那一头有动静：说了话，收得下字了，或者没了。
    #[lean]
    pub fn heard(&mut self) {
        let Some(u) = &mut self.clerk.up else { return };
        let fd = sys::raw(&u.line);
        let open = sys::ready(fd, false, 0) == 0 || u.lines.fill(fd);
        while let Some(line) = self.clerk.up.as_mut().and_then(#[cold] |u| u.lines.line()) {
            if let Some(all) = line.as_deref().ok().and_then(#[cold] |l| crate::base::json::get(l, &[]))
                && all.is_object()
            {
                self.said(all);
            }
        }
        if open {
            return self.pass();
        }
        // 没有报过是哪一版的，是不认得 `--rpc` 的以前的配置程序。
        let Some(u) = &self.clerk.up else { return };
        let met = u.met;
        self.dismiss();
        if met {
            self.clerk.lack = (apart!("cold", "config_stopped"), CONFIG_STOPPED.get().into());
            // 头一件不管给没给出去都答：一报完版本就没了的，每起一次至少少一件，不会起个没完。
            self.fail(1);
            self.reread();
            self.pass();
        } else {
            self.stranger();
        }
    }

    /// 它不是同一版：不用它，排着的都答不行。
    #[lean]
    fn stranger(&mut self) {
        self.dismiss();
        let mut said = String::new();
        OTHER_VERSION.put(&[S(&String::from(env!("CARGO_PKG_VERSION")))], &mut said);
        self.clerk.lack = (apart!("cold", "config_version"), said);
        self.fail(usize::MAX);
    }

    /// 它说的一行。
    #[lean]
    fn said(&mut self, all: Raw) {
        let Some(u) = &mut self.clerk.up else { return };
        if !u.met {
            u.met = text(all, apart!("cold", "version")) == env!("CARGO_PKG_VERSION");
            if !u.met {
                self.stranger();
            }
            return;
        }
        if u.sent.take().is_none() {
            return;
        }
        let Some(t) = self.clerk.tasks.pop_front() else { return };
        if let Some(run) = all.child("run") {
            let mut args = Vec::new();
            run.each(&mut #[cold] |a| {
                let mut one = String::new();
                a.unescape_into(&mut one);
                args.push(CString::new(one).unwrap_or_default());
            });
            return self.launch(&t.id, &t.method, args, all.child("params").map_or("{}", #[cold] |p| p.0).into());
        }
        self.desk.out.extend_from_slice(all.0.as_bytes());
        self.desk.out.push(b'\n');
        // 改了的当场用上，同终端里改完配置回来；先回答，再报新的配置项。
        self.reread();
    }
}
