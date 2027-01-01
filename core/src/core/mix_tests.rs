//! 界面的随机走（`head/tui/app_mix_tests.rs`）要问核心的几样：都停下了没有，哪些话还在它手里，子代理派出、报回各几次。
use super::*;

impl Core {
    /// 配置、会话都在 `dir` 里，一秒当五毫秒。
    pub fn home(dir: &Path) -> Core {
        let mut core = Core::with(Conf { data: dir.join("data"), memory: Some(".testhost"), skills: dir.join("skills"), ..Conf::at(dir) });
        core.second_ms = 5;
        short();
        core
    }

    /// 配置改过了，照平常那样重新读。
    pub fn reread(&mut self, dir: &Path) {
        let c = conf::read(&mut || Conf::place(dir), String::new(), Some(&mut self.conf.writing), &mut |_, _, _| Err(crate::base::opt::Why::Unknown));
        self.renew(Conf { data: dir.join("data"), watch: self.conf.watch, memory: self.conf.memory, skills: self.conf.skills.clone(), ..c });
        short();
    }

    /// 见 [`conf::Watch`](super::conf::Watch)。
    pub fn watched_by(&mut self, watch: super::conf::Watch) {
        self.conf.watch = Some(watch);
    }

    /// 当作来了信号：看一遍信箱。
    pub fn arrive(&mut self) {
        self.informed();
    }

    /// 派出去的还有没有在做的；人打断了、整轮撤掉了，等人接着说的不算。
    fn toils_on(&self, i: usize) -> bool {
        let halted = |k: usize| self.sessions[k].log.entries().iter().rev().find(|e| e.kind == log::END).is_none_or(|e| e.n == 1);
        self.kids.iter().any(|k| k.works_for(i) && !self.dozes(k) && !(self.still(k.at as usize) && halted(k.at as usize)))
    }

    /// 都停下了：没有回合、没有后台命令、没有要办的话、没有派出去的还在做，盘也写完了。
    pub fn at_rest(&self) -> bool {
        self.sessions.iter().enumerate().filter(|(_, s)| s.id != NOBODY).all(|(i, s)| matches!(s.st, St::Idle) && !s.roused() && s.hand.is_none() && !self.toils_on(i))
            && self.jobs.is_empty() && self.looks.iter().all(|l| l.run.is_none()) && self.saving.is_empty() && self.erasing.is_empty()
    }

    /// 定时、循环都不要了，不然停不下来；子代理的不管。
    pub fn unloop(&mut self, lp: &mut Loop) {
        for i in 0..self.sessions.len() {
            if self.sessions[i].id != NOBODY && self.sessions[i].wake.is_some() && !self.kids.iter().any(|k| k.at as usize == i) {
                let _ = self.repeat(SessionId(i as u32), "off", lp);
                self.sessions[i].wake = None;
                lp.timer_del(K_WAKE | i as u32);
            }
        }
    }

    /// 每个会话、每个子代理现在怎么样，红了的时候看。
    pub fn state(&self) -> String {
        let one = |s: &Session| {
            let st = match &s.st { St::Idle => "闲", St::Read(_) => "读记忆", St::Start => "要发", St::Req(_) => "收", St::Tool(_) => "命令", St::Load(_) => "读", St::Look(_) => "看图", St::Fold(_) => "压", St::Copy(_) => "抄", St::Count(_) => "数" };
            format!("{}:{st} 排{} 叫{} 手{} 待{:?}", &s.id[s.id.len().saturating_sub(4)..], s.notes.len(), s.roused(), s.hand.is_some(), s.pending.iter().map(|p| &*p.text).collect::<Vec<_>>())
        };
        let kid = |k: &Kid| format!("{}→{} 第{} 欠{} 报{} 信{} 到{} 走{} 歇{}", k.parent, k.at, k.n, k.owed, k.told, k.hail, k.due, k.go, k.rests);
        format!("{:?} 后台命令 {} 子代理 {:?}", self.sessions.iter().map(one).collect::<Vec<_>>(), self.jobs.len(), self.kids.iter().map(kid).collect::<Vec<_>>())
    }

    /// 还在核心手里的话：等着的、要还给人的、写不进日志的、排着的。
    pub fn held_words(&self) -> String {
        let mut all: Vec<&str> = Vec::new();
        for s in &self.sessions {
            all.extend(s.back.iter().map(|b| &*b.text));
            all.extend(s.pending.iter().map(|p| &*p.text));
            all.extend(s.unsaved.iter().map(|u| &*u.1.text));
            all.extend(s.notes.iter().filter_map(|n| if let Words::Here(t) = &n.words { Some(&**t) } else { None }));
        }
        all.join("\n")
    }

    /// 日志里子代理派出去、报回来各几次，照它们的编号（撤掉的不算）。还在等命令、等到点的先报一次，做完再报：算一次。
    pub fn tally(&self, s: SessionId) -> ([i32; 99], [i32; 99]) {
        let (mut sent, mut told, mut more) = ([0; 99], [0; 99], [false; 99]);
        for (e, row) in self.log(s).entries().iter().zip(self.rows_of(s)) {
            e.agent().into_iter().for_each(|n| sent[n as usize] += 1);
            if e.kind == log::USER && e.flags & log::AGENT == log::AGENT {
                let n = (e.n >> prompt::FACTS) as usize;
                told[n] += !more[n] as i32;
                more[n] = [r#""report":"waiting""#, r#""report":"scheduled""#].iter().any(|w| row.contains(w));
            }
        }
        (sent, told)
    }

    /// 会话 `s` 的累计：内存里的接着加完，和 `meta.json` 里存着的（没有的是空的）。盘要先写完。
    pub fn paid(&self, s: SessionId) -> [log::Paid; 2] {
        let s = &self.sessions[s.0 as usize];
        let mut now = s.paid.clone();
        now.count(&s.log);
        [now, meta::read(&s.dir, true).map_or_else(Default::default, |m| m.0.paid)]
    }

    /// 日志里现在算数的每一行。
    pub fn rows_of(&self, s: SessionId) -> Vec<String> {
        let log = self.log(s);
        (0..log.len()).map(|i| String::from_utf8_lossy(&log.line(i)).into_owned()).collect()
    }
}

/// 几句话就压得了：留着的尾巴短，省多少都压。读一遍配置就又是默认的了。
fn short() {
    opt::TAIL_TOKENS.set(300);
    opt::LEAST.set(0);
}
