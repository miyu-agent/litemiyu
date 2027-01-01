//! MCP 服务那一页：一个一行，写着开没开、登录了没有、有几件工具、在哪里，按一下就开关；登录、退出登录也在这里。配置里一个都没有的，主菜单不列这一页。
//! 状态是和本程序放在一起的 `mi-mcp` 说的，登录也由它办，和 `mi mcp` 是同一套，见 `mcp/login.rs`。属于 config 层。

use super::*;
use crate::config::providers::Work;
use crate::core::route::seg;

/// 开关一个服务的键怎么开头，后面是它的名字；配置的 `features` 里、预设的名单里都是。
pub const SERVER: &str = "mcp-";

pub struct Page {
    /// 几行，画法同技能那一页。
    pub list: skills::Page,
    /// 一行一个：可以登录的是 `1`，登录了的是 `2`，别的是 `0`。
    can: Vec<u8>,
    /// 正在问要不要退出登录：停在「退出登录」上。
    ask: Option<bool>,
}

/// 配置 `text` 里的几个服务，照写的先后：名字，开没开（`features.mcp-<名字>`）。
#[lean]
pub fn servers(text: &str) -> Vec<(String, bool)> {
    let (mut all, mut off) = (Vec::<(String, bool)>::new(), Vec::new());
    let mut add = #[cold] |name: &str| {
        if !name.is_empty() && !all.iter().any(#[cold] |x| x.0 == name) {
            all.push((name.into(), true));
        }
    };
    conf::tables(text, &mut Vec::new(), &mut #[cold] |_, key, v| {
        match seg(key) {
            // 写在一行里的整张表。
            ("mcp", "{") => _ = conf::table(v, &mut #[cold] |k, _| add(seg(k).0)),
            ("mcp", rest) => add(seg(rest).0),
            ("features", rest) if v != "true" => off.push(seg(rest).0.to_owned()),
            _ => {}
        }
        Ok(())
    });
    all.iter_mut().for_each(#[cold] |x| x.1 = !off.iter().any(#[cold] |o| o.strip_prefix(SERVER) == Some(&x.0)));
    all
}

/// 能做服务的名字，规矩同 `mcp/conf.rs`。
#[cold]
pub fn fit(name: &str) -> bool {
    name.starts_with(#[cold] |c: char| c.is_ascii_lowercase()) && name.len() <= 32 && name.bytes().all(#[cold] |b| matches!(b, b'a'..=b'z' | b'0'..=b'9' | b'-'))
}

#[cold]
fn helper() -> CString {
    // 几种检查一起跑的时候，测试的程序旁边真的有一个。
    if cfg!(test) {
        return CString::default();
    }
    CString::new(env::sibling(concat!(own!(), "-mcp")).into_os_string().into_encoded_bytes()).unwrap_or_default()
}

impl Page {
    /// 照 `said`（见 [`App::rows_came`]）排出来，停在叫 `at` 的上面。
    #[lean]
    pub fn read(said: &str, at: &str) -> Page {
        let (mut list, mut can, mut bad) = (Vec::new(), Vec::new(), Vec::new());
        for line in said.lines() {
            let part = #[cold] |i| table::nth(line, '\t', i);
            if part(0) == "!" {
                bad.push(part(3).to_owned());
                continue;
            }
            can.push(part(0).as_bytes().first().copied().unwrap_or(b'0'));
            list.push(skills::One { key: ["features.", SERVER, part(1)].concat(), title: part(1).into(), about: part(3).into(), on: part(2) == "1", usual: true });
        }
        let at = list.iter().position(#[cold] |x| x.title == at).unwrap_or(0);
        Page { list: skills::Page { at, list, bad, lead: 0 }, can, ask: None }
    }

    #[cold]
    fn name(&self) -> &str {
        self.list.list.get(self.list.at).map_or("", #[cold] |x| &x.title)
    }

    #[cold]
    pub fn keys(&self) -> T {
        match self.can.get(self.list.at) {
            Some(b'1') => say::LOGIN_KEYS,
            Some(b'2') => say::LOGOUT_KEYS,
            _ => say::SKILL_KEYS,
        }
    }

    /// 盖着的窗：问要不要退出登录。
    #[lean]
    pub fn draw_over(&self, w: usize, rows: &mut [Line]) {
        let Some(yes) = self.ask else { return };
        let (mut b, mut title) = (Block { w: (w - 2).min(OVER_W) - 4, mark: "┃ ", rows: Vec::new() }, String::new());
        say::ASK_LOGOUT.put(&[S(self.name())], &mut title);
        b.para(2, say::LOGOUT_IS.get(), theme::DIM);
        b.rows.push(Line::new());
        b.buttons(yes, say::LOGOUT);
        window(b, &title, "", say::ASK_KEYS.get(), w, None, rows);
    }
}

impl App {
    /// 打开这一页，或者照现在的样子重新列，停在叫 `at` 的上面。先照配置列出名字和开关（重新列的，别的几格先留着原来的），登录了没有、有几件工具
    /// 要问旁边那个程序：它说完了再换上（[`App::rows_came`]）。平常几十毫秒，等它一下，画面不会先少几格；还没有说完的不再等，键盘照常用。
    #[lean]
    pub fn open_servers(&mut self, at: &str) {
        let had = self.servers.take();
        let said = servers(&self.text).iter().fold(String::new(), #[cold] |s, (name, on)| {
            let old = had.as_ref().and_then(#[cold] |p| p.list.list.iter().position(#[cold] |x| x.title == *name).map(#[cold] |i| (p.can[i], &*p.list.list[i].about)));
            let (can, about) = old.unwrap_or((b'0', ""));
            s + (if can == b'1' { "1" } else if can == b'2' { "2" } else { "0" }) + "\t" + name + (if *on { "\t1\t" } else { "\t0\t" }) + about + "\n"
        });
        let mut p = Page::read(&said, at);
        p.list.bad = had.map_or(Vec::new(), #[cold] |p| p.list.bad);
        self.servers = Some(p);
        self.run(&helper(), &[c"mcp", c"--rows"], Work::Rows, "");
        if self.job.is_none() {
            // 说它没有起来，不说系统的原话。
            self.said.0.clear();
            return self.rows_came(None);
        }
        for _ in 0..20 {
            sys::ready(-1, false, 5);
            self.job_step();
            if self.job.is_none() {
                break;
            }
        }
    }

    /// 旁边那个程序说的几行，格式见 `mcp/login.rs` 的 `rows`；它没有起来、出错了的是 `None`。停在哪个上面、正问着的，照人现在的。
    #[lean]
    pub fn rows_came(&mut self, said: Option<&str>) {
        let Some(was) = &self.servers else { return };
        let Some(said) = said else {
            // 登录、退出登录刚说完的那一句不盖掉。
            if self.said.0.is_empty() {
                self.said = (say::NO_MCP.get().into(), false);
            }
            return;
        };
        let mut p = Page::read(said, was.name());
        p.list.bad.retain(#[cold] |b| !self.said.0.contains(&**b));
        p.ask = was.ask.filter(#[cold] |_| p.name() == was.name() && p.can.get(p.list.at) == Some(&b'2'));
        self.servers = Some(p);
    }

    #[lean]
    pub fn servers_key(&mut self, k: Key) {
        self.said.0.clear();
        let Some(p) = &mut self.servers else { return };
        let (n, can) = (p.list.list.len(), p.can.get(p.list.at).copied());
        match k {
            _ if let Some(yes) = p.ask => {
                p.ask = match k {
                    Key::Esc | Key::Char('q') => None,
                    Key::Enter => None,
                    _ => Some(choice(yes, k)),
                };
                if k == Key::Enter && yes {
                    self.hand_over(c"logout");
                }
            }
            Key::Esc | Key::Char('q' | 'h') | Key::Left => {
                // 还没有说完的不等了，见 [`App::stop`]。
                self.stop();
                (self.servers, self.page) = (None, None);
                self.reload();
                // 这一页的代码不再占着。
                split::rest();
            }
            _ if n == 0 => {}
            Key::Char('j') | Key::Down => p.list.at = Self::step(p.list.at, true, n),
            Key::Char('k') | Key::Up => p.list.at = Self::step(p.list.at, false, n),
            Key::Char('l') if can == Some(b'1') => self.hand_over(c"login"),
            Key::Char('l') if can == Some(b'2') => p.ask = Some(false),
            Key::Enter | Key::Char(' ') => {
                let one = &p.list.list[p.list.at];
                // 没有写的是开着的。
                let (key, name, val) = (one.key.clone(), one.title.clone(), if one.on { "false" } else { "" });
                if self.change(&mut |was| Some(edit::set(was, &key, val))) {
                    self.open_servers(&name);
                }
            }
            _ => {}
        }
    }

    /// 终端交给旁边那个程序，登录或者退出登录（`what`）停着的那一个；它退出以后（`SIGCHLD`）再拿回来，见 [`App::handed_back`]。
    #[lean]
    fn hand_over(&mut self, what: &CStr) {
        self.stop();
        let pipe = std::io::pipe().ok().map(#[cold] |(a, b)| (sys::Pipe::from(a), sys::Pipe::from(b)));
        term::watch(&mut self.lp, T_KEYS, false);
        self.term.leave();
        let name = self.servers.as_ref().map_or("", #[cold] |p| p.name());
        let name = CString::new(name).unwrap_or_default();
        self.child = pipe.and_then(#[cold] |(from, to)| {
            self.told = Some(from);
            sys::spawn_told(&helper(), &[c"mcp", c"--said", what, &name], sys::raw(&to))
        });
        if self.child.is_none() {
            self.handed_back(false);
        }
    }

    /// 它退出了，`ok` 是办成了：拿回终端，重新列，它最后说的写在下面。按 `Ctrl+C` 放弃了的没有说。
    #[lean]
    pub fn handed_back(&mut self, ok: bool) {
        self.child = None;
        term::watch(&mut self.lp, T_KEYS, true);
        self.quit |= !self.term.back();
        self.resize();
        self.reload();
        let at = self.servers.as_ref().map_or(String::new(), #[cold] |p| p.name().into());
        self.open_servers(&at);
        // 它已经退出了，说的都在管道里；另有程序还拿着写的一头的，也不等。
        let (mut said, mut buf) = (Vec::new(), [0; 4096]);
        while let Some(from) = self.told.as_ref().map(sys::raw).filter(#[cold] |&f| sys::ready(f, false, 0) > 0) {
            match sys::read(from, &mut buf) {
                n @ 1.. => said.extend_from_slice(&buf[..n as usize]),
                _ => break,
            }
        }
        self.told = None;
        if !said.is_empty() {
            let said = String::from_utf8_lossy(&said).into_owned();
            // 存着登录的文件读不了的，这一页本来就写着，它又说了一遍：留它说的，那里写着是哪个服务。
            if let Some(p) = &mut self.servers {
                p.list.bad.retain(#[cold] |b| !said.contains(&**b));
            }
            self.said = (said, ok);
        }
    }
}
