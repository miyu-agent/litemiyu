//! 人自己运行的命令（输入框里前面有 `!`）：和 AI 的命令一样起、一样停下，输出留的一样多；结果记成人说的一句，跟着下一次请求交给模型。
//! 不设时限（人就在旁边，卡住了自己会停），所以也不会挪到后台。

use crate::base::split::lean;
use super::tools::Arg::{N, S};
use super::*;

/// 报一声会话 `s` 在运行 `said`。
#[cold]
pub fn running(s: SessionId, said: &str, sink: Sink) {
    sink(s, &Update::ToolCallUpdate { id: "", status: ToolStatus::InProgress, title: Some(said), raw_input: None, delta: None, text: None });
}

impl Core {
    /// 会话空下来以前说的几句 `all`，照平常说的办。
    #[lean]
    pub(crate) fn say_all(&mut self, sid: SessionId, all: Vec<Said>, lp: &mut Loop) {
        if !all.iter().any(#[cold] |p| p.bang) {
            return self.say(sid, joined(all), lp);
        }
        let s = &mut self.sessions[sid.0 as usize];
        (s.pending, s.st) = (all, St::Start);
        lp.timer(0, K_KICK | sid.0);
    }

    /// 会话空着，运行 `said`。
    #[cold]
    pub(crate) fn say_own(&mut self, sid: SessionId, said: Said, lp: &mut Loop) {
        self.say_all(sid, vec![said], lp);
    }

    /// 等着的轮到了：里面有命令的先运行它，交回 true；都是话的接成一句写进日志。
    #[lean]
    pub(crate) fn waited(&mut self, i: usize, lp: &mut Loop, sink: Sink) -> bool {
        let own = self.sessions[i].pending.iter().any(#[cold] |p| p.bang);
        if own {
            self.bang(i, lp, sink);
        } else {
            let said = joined(core::mem::take(&mut self.sessions[i].pending));
            self.push_user(i, &said.text, &said.tail());
            sink(SessionId(i as u32), &Update::UserMessageChunk { text: &said.text });
        }
        own
    }

    /// 等着的几句里的头一条命令：它前面的话写进日志，它开始运行，它后面的接着等。请求等它结束了再发。
    #[lean]
    pub fn bang(&mut self, i: usize, lp: &mut Loop, sink: Sink) {
        let (sid, s) = (SessionId(i as u32), &mut self.sessions[i]);
        let mut all = core::mem::take(&mut s.pending);
        let at = all.iter().position(#[cold] |p| p.bang).unwrap_or(0);
        s.pending = all.split_off(at);
        let before = joined(all);
        if !before.text.is_empty() {
            self.push_user(i, &before.text, &before.tail());
            sink(sid, &Update::UserMessageChunk { text: &before.text });
        }
        if self.sessions[i].fault {
            return self.end_turn(i, "error", Some(NO_LOG), lp, sink);
        }
        let said = self.sessions[i].pending.remove(0).text;
        running(sid, &said, sink);
        self.mark(i);
        // 命令里可能又起宿主来找这个会话；头一句就是它的，会话的目录还没有建：先让写盘线程建好。不等它，硬盘停住的时候命令也要能运行。
        let out = self.sessions[i].log.out();
        if out.unborn() {
            out.append(Vec::new());
        }
        let (s, t0) = (&mut self.sessions[i], fmt::mono_ms());
        let route = s.route(&self.conf).clone();
        let prog = self.prog.get_or_insert_with(#[cold] || shell::Prog::find(&self.conf.shell, self.conf.env));
        let ctx = tools::Ctx { cwd: &s.cwd, vision: false, model: &route.model, effort: prompt::effort_name(&route.effort), dir: &s.dir, prog, hide: &self.conf.hidden_env, background: false, env: self.conf.env, own: None, #[cfg(any(target_os = "android", test, feature = "testing", phone))] machine: &s.facts[0] };
        match shell::gone(&s.cwd).map_or_else(|| tools::start("shell", tools::fill("{\"command\":\"@\",\"description\":\"\"}", &[S(&said)]), &ctx), tools::failed) {
            Outcome::Running(sh) => {
                if let Some(fd) = sh.fd() {
                    lp.set(fd, K_PIPE | i as u32, ev::READ);
                }
                if self.conf.guard.is_some() {
                    lp.timer(opt::GUARD_AFTER_MS.get() as u64, K_TIME | i as u32);
                }
                s.st = St::Tool(Box::new(Run { calls: Vec::new(), cur: 0, line: 0, said: Box::default(), sh: Some(sh), was: None, gone: None, pic: None, bang: Some((said, t0)) }));
            }
            // 没有起来的照 shell 找不到命令时的退出码记。
            Outcome::Done(done) => self.ran(i, &said, t0, (",\"exit\":", "Exit status ", 127), "exited", &done.output, lp, sink),
            Outcome::Picture(pic) => drop(pic),
        }
    }

    /// 命令结束了，或者人打断了它。
    #[lean]
    pub(crate) fn banged(&mut self, i: usize, (said, t0): (String, u64), mut sh: Box<shell::Shell>, lp: &mut Loop, sink: Sink) {
        let (end, why) = match sh.how().0 {
            shell::How::Exited(st) => (shell::status(st), "exited"),
            shell::How::Killed => ((",\"signal\":", "Killed by signal ", 9), "interrupted"),
        };
        self.ran(i, &said, t0, end, why, &sh.cap.body(), lp, sink);
    }

    /// 人打断了自己运行的命令，会话是 `i`：停下它，全文还在写的等写完了再记（[`Core::landed`] 再叫），不然说不出文件在哪里。交回要不要等；又按了一次的
    /// 不等了。
    #[lean]
    pub(crate) fn lingers(&mut self, i: usize, lp: &mut Loop, sink: Sink) -> bool {
        if self.banging(SessionId(i as u32)).is_none() || !self.kill(i, lp, sink) {
            return false;
        }
        let s = &mut self.sessions[i];
        s.cancel = matches!(&s.st, St::Tool(run) if run.sh.as_ref().is_some_and(#[cold] |sh| sh.cap.landing()));
        s.cancel
    }

    /// 结果写进日志，接着发请求。
    #[lean]
    fn ran(&mut self, i: usize, said: &str, t0: u64, (key, words, n): (&str, &str, u64), why: &str, output: &str, lp: &mut Loop, sink: Sink) {
        let mut text = tools::fill("<user-shell reason=\"%\">\n$ ", &[S(why)]);
        tools::defuse(said, "</user-shell", &mut text);
        text.push('\n');
        tools::defuse(output, "</user-shell", &mut text);
        text.push_str(&tools::fill("%%.\n</user-shell>\n", &[S(words), N(n)]));
        let ms = N(fmt::mono_ms() - t0);
        let reason = if why == "exited" { "" } else { ",\"reason\":\"interrupted\"" };
        let tail = tools::fill("%\"@\"%%,\"ms\":%%,\"output\":\"@\"", &[S(SHELL), S(said), S(key), N(n), ms, S(reason), S(output)]);
        self.push_user(i, &text, &tail);
        sink(SessionId(i as u32), &Update::ToolCallUpdate { id: "", status: ToolStatus::Completed, title: None, raw_input: None, delta: None, text: Some(output) });
        self.sessions[i].st = St::Start;
        lp.timer(0, K_KICK | i as u32);
    }
}
