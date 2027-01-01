//! 首次引导：还没有 `config.toml` 的时候代替主菜单，操作方式、图标、模型、AI 提示词、用户身份、选择预设、shell 集成七步。填的先写在配置目录里的草稿目录，走完才写成正式的几个文件：
//! 走到一半退出的下次接着走，主程序只看 `config.toml` 在不在。挑供应商、填表、测试、挑模型用的是 `providers.rs` 的那一份。属于 config 层。

use crate::base::split::lean;
use super::providers::{AUTH, ENV, Form, KEY, MODEL, Over, URL, prefix, vendor, written};
use super::*;
use std::path::Path;

/// 草稿目录，在配置目录里。
const DRAFT: &str = ".setup";
/// 草稿目录里指着真的缓存目录的链接：旁边的 `mi` 把草稿目录当成数据目录，取来的模型资料就直接在该在的地方。
const CACHE: &str = "cache";
/// 草稿目录里指着它自己的链接：那个 `mi` 在数据目录的 `config` 里找配置。
const CONFIG: &str = "config";
/// 先填好的提示词，照旧版。
const STARTER: &str = "You are a helpful software engineer.\n";
/// 引导里列出来的几家：[`VENDORS`](super::providers::VENDORS) 去掉 ClinePass，它 2026-12-16 起不能新注册，2027-01-15 停用（https://docs.cline.bot/joining-replit.md）。
pub const LISTED: &str = "opencode\nopencode-go\ndeepseek\nanthropic\nopenai\nopenrouter\nopendesign\nmoonshotai\nmoonshotai-cn\nzhipuai\nzai\nalibaba\nalibaba-cn\nminimax\nminimax-cn\ncommandcode\nmeta\n";
/// 这几家的密钥常放在哪个环境变量里，后面都是 `_API_KEY`；照 models.dev 的目录，OpenDesign 照它的文档（https://router.open-design.ai/docs/md/en/quickstart.md）。先后和 [`LISTED`] 一样，错开一行就会把密钥发给别家。
pub const KEYS: &str = "OPENCODE\nOPENCODE\nDEEPSEEK\nANTHROPIC\nOPENAI\nOPENROUTER\nOPENDESIGN\nMOONSHOT\nMOONSHOT\nZHIPU\nZHIPU\nDASHSCOPE\nDASHSCOPE\nMINIMAX\nMINIMAX\nCMD\nMETA_MODEL\n";
const WIDE: usize = 60;

// 第几步；都走完了是 `DONE`。
const MODE: usize = 0;
const ICONS: usize = 1;
const CHOOSE: usize = 2;
const PROMPT: usize = 3;
const USER: usize = 4;
const PRESET: usize = 5;
const SHELL: usize = 6;
const DONE: usize = 7;

pub struct Guide {
    /// 配置目录，和里面的草稿目录。
    pub real: PathBuf,
    pub dir: PathBuf,
    step: usize,
    at: usize,
    /// 能集成进哪一种 shell；没有的，没有那一步。
    pub hook: Option<shell::Hook>,
}

/// 还没有配置的要走引导，和主程序用同一个说法。有了的，上次没有来得及删的草稿删掉：里面有密钥。
pub fn begin(c: &Conf) -> Option<Guide> {
    let real = c.dir.clone()?;
    let dir = real.join(DRAFT);
    if c.fresh {
        return Some(Guide { real, dir, step: 0, at: 0, hook: shell::Hook::missing() });
    }
    if dir.exists() && real.join("config.toml").exists() {
        clear(&dir);
    }
    None
}

/// 每一步开头的标题和说明。
#[lean]
fn head(b: &mut Block, title: &str, about: &str) {
    b.para(0, title, theme::TEXT.with(BOLD));
    b.para(0, about, theme::DIM);
    b.rows.push(Line::new());
}

/// 空着的 `row` 里写还有 `n` 个，没有就不写。
#[cold]
fn more(row: &mut Line, t: T, n: usize) {
    if n > 0 {
        let mut said = String::new();
        t.num(n as u64, &mut said);
        geo::pad(row, 2, theme::TEXT);
        row.push(&said, theme::DIM);
    }
}

/// 引导里按键之间写的。配置页、小窗里是 [`GAP`]，都照旧版。
const DOT: &str = " · ";

/// 一格右端写的：怎么开始填。是底部的按键 `keys` 里的头一个。
#[lean]
pub fn cue(keys: T) -> &'static str {
    keys.get().split(GAP).next().unwrap_or("")
}

/// 整个草稿目录删掉：里面只有这几样，`.new` 是写到一半被结束的（见 [`fsx::rewrite`]）。标准库里删目录的那一个要多两千多字节代码。
#[lean]
fn clear(dir: &Path) {
    for name in ["secrets.toml", "secrets.toml.new", "config.toml", "config.toml.new", "prompt.md", "prompt.md.new", PAGES[3].2[3].key, CACHE, CONFIG] {
        let _ = std::fs::remove_file(dir.join(name));
    }
    let _ = std::fs::remove_dir(dir);
}

/// 自己填的一家，没有填密钥的是不用密钥。
#[lean]
fn settle(f: &mut Form) {
    if f.own() && f.fields[AUTH].val != "env" {
        f.fields[AUTH].val = if f.fields[KEY].val.is_empty() { "none" } else { "secret" }.into();
    }
}

/// 写成 `new`。
#[cold]
pub fn put(to: &Path, new: &str) -> Result<()> {
    fsx::rewrite(to, &mut |was| (was != new).then(|| new.into()))
}

/// 环境变量里有没有这一家的密钥：变量叫什么。
#[lean]
pub fn found(id: &str) -> Option<String> {
    let name = [table::nth(KEYS, '\n', table::index(LISTED, b'\n', id)?), "_API_KEY"].concat();
    set(&name).then_some(name)
}

/// 环境变量 `name` 设了，不是空的。
#[cold]
pub fn set(name: &str) -> bool {
    std::env::var_os(name).is_some_and(|v| !v.is_empty())
}

/// 不在列表里、自己填的一家。
pub fn own(id: &str) -> bool {
    table::index(LISTED, b'\n', id).is_none()
}

impl Guide {
    /// 给旁边的 `mi` 的环境变量：数据目录是草稿目录。
    #[lean]
    pub fn home(&self, cache: &Path) -> Option<CString> {
        let _ = fsx::link(cache, &self.dir.join(CACHE));
        let _ = fsx::link(&self.dir, &self.dir.join(CONFIG));
        CString::new([concat!(own!("HOME"), "=").as_bytes(), self.dir.as_os_str().as_encoded_bytes()].concat()).ok()
    }
}

impl App {
    /// 从上次停着的那一步接着走：每一步写下的东西在，就是走过了。
    #[lean]
    pub fn resume(&mut self) {
        let text = self.conf.file("config.toml").unwrap_or_default();
        let past = #[cold]
        |key| edit::get(&text, key).is_some();
        self.go_to(if !self.conf.chat.is_empty() { PROMPT } else if past("tui.icons") { CHOOSE } else { past("tui.keys") as usize });
    }

    #[lean]
    fn go_to(&mut self, step: usize) {
        let Some(g) = &mut self.guide else { return };
        // 装不装都要人自己选，停在「跳过」上。
        (g.step, g.at) = (step, (step == SHELL) as usize);
        (self.page, self.at, self.prov) = (None, 0, None);
        self.said.0.clear();
        match step {
            MODE | ICONS => g.at = 1 - if step == MODE { opt::MODE } else { opt::ICONS }.get() as usize,
            CHOOSE => {
                self.open_providers(Some(&MODELS[0]), 2);
                self.vendors(None, false);
            }
            PROMPT => {
                self.page = Some(PAGES[3].2);
                // 没有写过的先填好：原来就有一份的照原来的。
                let (from, to) = (g.real.join("prompt.md"), g.dir.join("prompt.md"));
                let wrote = if to.exists() { Ok(()) } else { put(&to, &std::fs::read_to_string(from).unwrap_or(STARTER.into())) };
                self.keep_quiet(wrote);
            }
            USER => self.page = Some(PAGES[3].2),
            _ => {}
        }
    }

    /// 写完了：存下的不用说，画面上看得见。
    #[cold]
    fn keep_quiet(&mut self, wrote: Result<()>) -> bool {
        let ok = self.wrote(wrote);
        if ok {
            self.said.0.clear();
        }
        ok
    }

    /// 回到挑供应商的那一屏，停在 `id` 上：刚才那一家，或者已经填过的那一家。`more` 是停在「更多供应商…」上。
    #[lean]
    fn vendors(&mut self, id: Option<&str>, more: bool) {
        if let Some(p) = &mut self.prov {
            let id = id.or(p.ids.first().map(|x| x.0.as_str()));
            let last = |id: &str| LISTED.lines().count() + (!more && providers::twin(&self.conf, id).is_empty()) as usize;
            p.over = Some(Over::Vendors(id.map_or(0, |id| table::index(LISTED, b'\n', id).unwrap_or_else(|| last(id)))));
        }
    }

    #[lean]
    pub fn guide_key(&mut self, k: Key, m: u8) {
        let Some(g) = &mut self.guide else { return };
        if g.step == CHOOSE {
            return self.choose_key(k, m);
        }
        if m & CTRL != 0 {
            return;
        }
        let last = match g.step {
            DONE => 0,
            USER => 3,
            // 默认的不是全部功能，头上多一行「保留」。
            PRESET => 1 + (presets::usual(&self.conf) != preset::FULL) as usize,
            _ => 1,
        };
        match k {
            Key::Char('j') | Key::Down => g.at = App::step(g.at, true, last + 1),
            Key::Char('k') | Key::Up => g.at = App::step(g.at, false, last + 1),
            Key::Esc | Key::Char('q') if g.step == MODE => self.quit = true,
            Key::Esc | Key::Char('q') => {
                let to = g.step - 1 - (g.step == DONE && g.hook.is_none()) as usize;
                self.go_to(to);
            }
            Key::Char(' ') if g.step == PRESET && g.at < last => {
                let name = if g.at + 1 < last { presets::usual(&self.conf) } else { preset::FULL.into() };
                self.open_preset("view", &name);
            }
            Key::Enter => match (g.step, g.at) {
                // 选的是默认的那一种也写下：再打开时认得出这一步走过了。
                (step @ (MODE | ICONS), at) => {
                    let (item, val) = if step == MODE { (&PAGES[0].2[1], ["\"vim\"", "\"arrows\""]) } else { (&PAGES[1].2[2], ["\"nerd\"", "\"plain\""]) };
                    self.save(item, val[at]);
                    if self.said.1 {
                        self.go_to(step + 1);
                    }
                }
                (PROMPT, 0) => self.open(&PAGES[3].2[0]),
                (PROMPT, _) => self.go_to(USER),
                (USER, 3) => self.go_to(PRESET),
                (PRESET, at) if at == last => _ = self.open_preset("new", ""),
                (PRESET, at) => self.settle_preset((at + 1 == last).then_some("")),
                (SHELL, 0) if let Some(hook) = &g.hook => {
                    let done = hook.install();
                    if done.is_ok() {
                        self.go_to(DONE);
                    }
                    self.said.1 = done.is_ok();
                    self.said.0 = done.unwrap_or_else(|why| why);
                }
                (SHELL, _) => self.go_to(DONE),
                (USER, at) => {
                    self.at = at + 1;
                    self.page_key(PAGES[3].2, &PAGES[3].2[at + 1], k);
                }
                _ => self.finish(),
            },
            _ => {}
        }
    }

    /// 新会话默认用的换成 `val` 那一张（配置里的写法，空的是全部功能），`None` 是不换。写成了走下一步：没有能集成的 shell，就都走完了。
    #[cold]
    pub fn settle_preset(&mut self, val: Option<&str>) {
        if val.is_none_or(#[cold] |val| self.change(&mut |was| Some(edit::set(was, conf::DEFAULT, val)))) {
            let to = if self.guide.as_ref().is_some_and(|g| g.hook.is_some()) { SHELL } else { DONE };
            self.go_to(to);
        }
    }

    /// 模型那一步：挑供应商，填表、测试，挑默认模型。
    #[lean]
    fn choose_key(&mut self, k: Key, m: u8) {
        let back = matches!(k, Key::Esc | Key::Char('q'));
        // 测试的时候只能停下。
        if self.testing() {
            return if back { self.stop() };
        }
        let Some(mut p) = self.prov.take() else { return };
        match p.over.take() {
            Some(Over::Vendors(_)) if back => return self.go_to(ICONS),
            Some(Over::Vendors(at)) if k == Key::Enter => {
                self.said.0.clear();
                p.met.clear();
                let mut id = String::from(table::nth(LISTED, '\n', at));
                p.over = Some(if at == LISTED.lines().count() {
                    self.more()
                } else {
                    if id.is_empty() {
                        id = p.ids.iter().find(|x| own(&x.0) && providers::twin(&self.conf, &x.0).is_empty()).map_or_else(|| providers::chosen(&self.conf), |x| x.0.clone());
                    }
                    Over::Form(p.guided(&self.conf, &id))
                });
            }
            Some(over @ Over::More(_)) => {
                p.over = self.over_key(&mut p, over, k, m);
                if p.over.is_none() {
                    self.prov = Some(p);
                    return self.vendors(Some(""), true);
                }
            }
            Some(Over::Form(f)) if back && f.edit.is_none() => {
                let (id, more) = (f.id.clone(), !f.twin.is_empty());
                p.over = Some(Over::Form(f));
                self.prov = Some(p);
                self.set_aside();
                self.said.0.clear();
                return self.vendors(Some(&id), more);
            }
            Some(Over::Form(f)) if k == Key::Enter && f.at >= f.fields.len() => self.act(&mut p, f),
            Some(Over::Form(f)) => {
                let (at, filling) = (f.at, f.edit.is_some());
                self.said.0.clear();
                p.over = self.over_key(&mut p, Over::Form(f), k, m);
                if filling && k == Key::Enter && let Some(Over::Form(mut f)) = p.over.take_if(|o| matches!(o, Over::Form(f) if f.edit.is_none())) {
                    // 变量没有设的，停在这一行说是哪一个；往下走照样能测试。
                    if !f.wrong.is_empty() {
                        p.over = Some(Over::Form(f));
                        self.prov = Some(p);
                        return;
                    }
                    // 填好密钥就能测试了；认识的一家不用再按一次，填了模型名称的除外：那是要花钱的，见 [`App::test`]。
                    if at == KEY {
                        f.at = f.fields.len();
                    } else {
                        f.step(true);
                    }
                    if at == KEY && !f.own() && !f.asks {
                        self.act(&mut p, f);
                    } else {
                        // 刚填的这一行不对的，停在它上面说；还缺别的，等按测试再说。
                        let next = f.at;
                        settle(&mut f);
                        if !f.check(&p) && f.at != at {
                            f.at = next;
                            f.wrong.clear();
                        }
                        p.over = Some(Over::Form(f));
                    }
                }
            }
            over => {
                p.over = over;
                // 搜完以后也是走：底部写的就是「更换供应商」。
                let leave = back && !p.typing;
                // 用不了的不给选：走完了却说不了话。左右、测试在这里没有用。
                let idle = !p.typing && (k == Key::Enter && (p.why().is_some() || p.rows.is_empty()) || matches!(k, Key::Left | Key::Right | Key::Char('h' | 'l' | 'r')));
                self.prov = Some(p);
                if leave || idle && k == Key::Enter {
                    // 用不了的，露出为什么。
                    self.said.0.clear();
                }
                if leave {
                    if self.prov.as_ref().is_some_and(|p| !p.find.is_empty()) {
                        self.provider_key(k, m);
                    }
                    return self.vendors(None, false);
                }
                if !idle {
                    self.provider_key(k, m);
                }
                // 挑好了。
                if self.prov.is_none() {
                    if self.said.1 {
                        self.go_to(PROMPT);
                    } else {
                        self.open_providers(Some(&MODELS[0]), 2);
                    }
                    split::rest();
                }
                return;
            }
        }
        // 走到下一步的，这一页不要了。
        if self.guide.as_ref().is_some_and(|g| g.step == CHOOSE) {
            self.prov = Some(p);
        }
    }

    /// 离开自己填的那张表单，退出程序也算：填好的几行存进草稿。填的时候不写，盘忙时每填一行都要停一下。只看了一眼、没有改过的
    /// 不存：存一次，选好的模型就清掉了。有一行不对的，只丢那一行。
    #[lean]
    pub fn set_aside(&mut self) {
        let Some(mut p) = self.prov.take() else { return };
        if self.guide.is_some() && let Some(Over::Form(mut f)) = p.over.take_if(|o| matches!(o, Over::Form(f) if f.own())) {
            settle(&mut f);
            let was = p.guided(&self.conf, &f.id);
            if (0..MODEL).any(|i| f.fields[i].val != was.fields[i].val) {
                if !f.check(&p) {
                    f.fields[f.at].val.clear();
                }
                self.store(&mut p, &mut f);
            }
            p.over = Some(Over::Form(f));
        }
        self.prov = Some(p);
    }

    /// 表单存进草稿。
    #[lean]
    fn store(&mut self, p: &mut providers::Page, f: &mut Form) -> bool {
        settle(f);
        let ok = self.keep_form(p, f);
        self.said.0.clear();
        if ok {
            let id = &f.fields[0].val;
            // 改了编号的是另一家：共用的配置里给原来那一家写的，再存一次时不抄过来。
            if f.id != *id {
                (f.id, f.copy) = (id.clone(), Vec::new());
            }
        }
        ok
    }

    /// 按下表单下面的「测试连接」或者「仍然保存」：先存下。
    #[lean]
    fn act(&mut self, p: &mut providers::Page, mut f: Form) {
        let anyway = f.at > f.fields.len();
        let name = f.fields[MODEL].val.clone();
        settle(&mut f);
        // 自己填的一家，地址没有别处可以查。离开时照样存草稿，所以不在 `check` 里要。
        if f.own() && f.fields[URL].val.is_empty() && f.check(p) {
            (f.at, f.wrong) = (URL, say::NEED_ADDRESS.get().into());
        } else if self.store(p, &mut f) {
            if !anyway {
                self.test(&f.id, &name);
            } else if !name.is_empty() {
                return self.chosen(&f.id, &name);
            } else if !p.list.is_empty() {
                return;
            } else {
                if f.asks {
                    f.wrong = say::NEED_MODEL.get().into();
                }
                (f.asks, f.at) = (true, MODEL);
                f.fill();
            }
        }
        p.over = Some(Over::Form(f));
    }

    /// 测试完了，说的话已经在底部。取到了的去挑默认模型，说的话挪到列表上面；回答了一句的就用它。没有成的留在表单里：自己填的一家，可以填模型名称再试。
    #[lean]
    pub fn tested(&mut self, p: &mut providers::Page, ok: bool) {
        let Some(Over::Form(mut f)) = p.over.take() else { return };
        let name = f.fields[MODEL].val.clone();
        if ok && !name.is_empty() {
            return self.chosen(&f.id, &name);
        }
        if ok {
            p.met = core::mem::take(&mut self.said.0);
        } else {
            f.acts = &[say::AGAIN, say::ANYWAY];
            // 自己填的一家，没有列表的填模型名称再试。密钥不对的先改密钥。
            let ask = f.own() && !f.asks && !["HTTP 401", "HTTP 403"].iter().any(|c| fmt::find(self.said.0.as_bytes(), c.as_bytes()).is_some());
            f.asks |= ask;
            f.at = if ask { MODEL } else if f.fields[AUTH].val == "env" { ENV } else { KEY };
            p.over = Some(Over::Form(f));
        }
    }

    /// 默认模型用 `id` 这一家的 `name`，列表里没有的，记下是自己加的；接着下一步。
    #[lean]
    fn chosen(&mut self, id: &str, name: &str) {
        let wrote = self.file("config.toml").and_then(|f| match (prefix(id, Some(name)), edit::quote(&[id, "/", name].concat())) {
            (Some(at), Some(chat)) => swap(&f, &[(&[&at, ".added"].concat(), "true"), ("models.chat", &chat)]).map(|_| ()),
            _ => Ok(()),
        });
        if self.keep_quiet(wrote) {
            self.go_to(PROMPT);
        }
    }

    /// 走完了：草稿写成正式的几个文件，`config.toml` 在最后，写到一半断了的下次还是从草稿接着走。密钥只带用着的那一个，
    /// 正式的文件里别的都不动。
    #[lean]
    fn finish(&mut self) {
        let Some(g) = &self.guide else { return };
        let read = |dir: &Path, name| std::fs::read_to_string(dir.join(name));
        let mut file = "secrets.toml";
        let mut write = #[cold] || {
            // 走引导的时候别处写好了一份的（另一个窗口先走完了），以那一份为准。
            if read(&g.real, "config.toml").is_ok_and(|was| !was.is_empty()) {
                return Ok(true);
            }
            // 草稿只有一份：另一个窗口改过的，照现在的样子接着走，写出去的总是整的一份。
            let mut config = read(&g.dir, "config.toml").unwrap_or_default();
            if self.conf.chat.is_empty() || edit::get(&config, "models.chat").unwrap_or_default() != self.conf.chat {
                return Ok(false);
            }
            let id = table::split(&self.conf.chat, '/').map_or("", |x| x.0);
            let head = prefix(id, None).unwrap_or_default();
            let name = written(&config, &head, "key.secret");
            if let Some(at) = edit::word(&name).filter(|_| !name.is_empty())
                && let Some(key) = edit::get(&read(&g.dir, file)?, &at).filter(|key| !key.is_empty())
            {
                // 填完以后，正式的那一份里可能又多了同名的一把：再起一次名字。
                let name = providers::secret_name(&config, &head, id, &key, &read(&g.real, file).unwrap_or_default(), true);
                let at = edit::word(&name).unwrap_or_default();
                config = edit::set(&config, &[&head, ".key.secret"].concat(), &edit::quote(&name).unwrap_or_default());
                providers::keep_secret(&g.real.join(file), &at, &key)?;
            }
            // 原来就是空的没有草稿。没有改过的不写：原来的可能是只读的。
            file = "prompt.md";
            if let Ok(new) = read(&g.dir, file)
                && read(&g.real, file).ok().as_ref() != Some(&new)
            {
                put(&g.real.join(file), &new)?;
            }
            file = "config.toml";
            put(&g.real.join(file), &config)?;
            Ok(true)
        };
        match write() {
            Ok(true) => {
                clear(&g.dir);
                self.quit = true;
            }
            Ok(false) => {
                self.reload();
                self.resume();
            }
            Err(e) => {
                self.said = (String::new(), false);
                say::NOT_SAVED_TO.put(&[S(file), S(&cause(&e))], &mut self.said.0);
            }
        }
    }

    #[lean]
    pub fn draw_guide(&mut self, rows: &mut [Line]) -> Option<(u16, u16)> {
        let Some((step, at)) = self.guide.as_ref().map(|g| (g.step, g.at)) else { return None };
        let (w, h) = (self.w, self.h);
        let accent = Sty::of(Role::Accent);
        let hook = self.guide.as_ref().and_then(|g| g.hook.as_ref());
        let steps = if hook.is_some() { DONE } else { SHELL };
        let path = #[cold]
        |gap: &str, all: bool| {
            let mut path = Line::new();
            for i in 0..steps {
                if i > 0 {
                    path.push(gap, Sty::of(Role::Faint));
                }
                // 走过的、正在做的、还没到的，一样比一样暗。
                let (icon, sty) = if i < step { ("●", theme::DIM) } else if i == step { ("◉", accent.with(BOLD)) } else { ("○", Sty::of(Role::Faint)) };
                path.push(icon, sty);
                if all || i == step {
                    path.push(" ", sty);
                    path.push(table::nth(say::STEPS.get(), '\n', i), sty);
                }
            }
            path
        };
        // 放不下的先把中间的横线缩短，再只写走到的这一步的名字；还放不下，别的几步只写走到第几。照旧版。
        let mut line = path(" ── ", true);
        for all in [true, false] {
            if text::width(&line.text) + 2 > w {
                line = path(" ─ ", all);
            }
        }
        if text::width(&line.text) + 2 > w {
            line = Line::new();
            // 都走完了的照最后一步写。
            let last = step.min(steps - 1);
            line.cut(&[if step < steps { "◉ " } else { "● " }, table::nth(say::STEPS.get(), '\n', last)].concat(), w - 2, accent.with(BOLD));
            line.cut(&["  ", &decimal(last + 1), "/", &decimal(steps)].concat(), (w - 2).saturating_sub(text::width(&line.text)), Sty::of(Role::Faint));
        }
        lay(&mut rows[1], 2, &line);
        let mut b = Block { w: WIDE.min(w - 2), mark: "❯ ", rows: Vec::new() };
        // `spare` 是搜的时候少了几行：照没有搜的样子放，搜索框不跟着上下跳。
        // `airy` 是这几行上面再空一行。
        let (mut cursor, mut below, mut facts, mut spare, mut airy) = (None, 0, String::new(), 0, false);
        // 说的话那几行一直占着一行，画面不跳。
        let busy = self.testing();
        // 开着小窗的，照小窗里写的按。
        let feet = |keys: T| {
            let mut foot = Block { w: w - 2, mark: "", rows: Vec::new() };
            // 测试的时候只有 `Esc` 管用，写在转圈的那一行。
            if self.over.is_none() && !busy {
                foot.keys(0, DOT, keys.get());
            }
            foot.rows
        };
        // 标题、说明已经排在 `b` 里，列表还放得下几行：进度占三行，列表下面空一行，说的话一行，按键下面空一行。
        let room = |b: &Block, keys| (h - feet(keys).len()).saturating_sub(6 + b.rows.len()).max(1);
        let keys = match (step, self.prov.as_mut()) {
            (MODE, _) => {
                head(&mut b, say::MODE.get(), table::nth(say::MODE_IS.get(), '\n', 0));
                let name = |i| say::modes(i).map_or("", |x| x.1);
                let col = text::width(name(0)).max(text::width(name(1))) + 4;
                for i in 0..2 {
                    b.row(at == i, (name(i), theme::TEXT), 0, "");
                    b.put(col, say::mode(i)[name(i).len()..].trim_start_matches(|c| matches!(c, '：' | ':' | ' ')), theme::DIM);
                }
                say::FIRST_KEYS
            }
            (ICONS, _) => {
                head(&mut b, say::ICONS.get(), say::ICONS_ASK.get());
                // 有的字体里一个图标占两列，隔开了才不会叠在一起。
                let mut line = Line::new();
                geo::pad(&mut line, b.w.saturating_sub(words::NERD.len() * 5 - 4) / 2, theme::TEXT);
                for (_, c) in words::NERD {
                    line.push(c.encode_utf8(&mut [0; 4]), accent.with(BOLD));
                    line.push("    ", theme::TEXT);
                }
                b.rows.extend([line, Line::new()]);
                b.row(at == 0, (say::ICONS.get(), theme::TEXT), 0, "");
                b.row(at == 1, (say::BOXES.get(), theme::TEXT), 0, "");
                say::VENDOR_KEYS
            }
            (CHOOSE, Some(p)) => {
                let (name, whole) = p.ids.get(p.at[0]).map_or(("", 0), |x| (x.1.as_str(), x.2));
                // 「更多供应商…」是盖在列表上的一个窗，见 [`App::frame`]。
                let last = LISTED.lines().count();
                match &mut p.over {
                    Some(over @ (Over::Vendors(_) | Over::More(_))) => {
                        let at = if let Over::Vendors(at) = over { *at } else { last };
                        head(&mut b, say::VENDOR.get(), say::VENDOR_IS.get());
                        let (top, room) = (b.rows.len() - 1, room(&b, say::VENDOR_KEYS));
                        let all = providers::vendors(&mut b, at, room, None);
                        let above = mouse::first(at, room, all);
                        more(&mut b.rows[top], say::ABOVE, above);
                        below = all.saturating_sub(above + room);
                        say::VENDOR_KEYS
                    }
                    Some(Over::Form(f)) => {
                        let known = !f.own();
                        let about = if f.asks {
                            say::ASKS
                        } else if f.acts.len() > 1 && !busy {
                            // 原因写在下面，一动手改就收了；这一句一直在。
                            say::FAILED
                        } else if !known {
                            say::OWN_IS
                        } else if f.place {
                            say::PLACE_IS
                        } else if f.fields[AUTH].val == "env" && f.found.as_ref() == Some(&f.fields[ENV].val) {
                            say::ENV_IS
                        } else {
                            say::KEY_IS
                        };
                        let name = if f.twin.is_empty() { vendor(&f.id) } else { &f.fields[1].val };
                        head(&mut b, text::one_line(if known { name } else { say::OWN_VENDOR.get() }, &mut String::new()), about.get());
                        cursor = f.draw(&mut b).map(|(x, y)| (2 + x, y));
                        if f.edit.is_some() {
                            say::FIELD_KEYS
                        } else if matches!(f.fields.get(f.at), Some(x) if matches!(x.cell, providers::Cell::Pick(_))) {
                            say::TURN_KEYS
                        } else if f.at < f.fields.len() {
                            say::FILL_KEYS
                        } else {
                            say::ACT_KEYS
                        }
                    }
                    _ => {
                        head(&mut b, name, say::MODEL_IS.get());
                        let keys = if p.typing { say::FIND_KEYS } else { say::MODEL_KEYS };
                        // 说的是密钥对、连得上，所以留在这一屏上；没有测试过、仍然保存的没有。
                        if !p.met.is_empty() {
                            b.para(0, &p.met, tone(true));
                            b.rows.push(Line::new());
                        }
                        let col = b.half(text::width(say::FIND.get()) + 2);
                        let mut find = String::new();
                        let x = p.find.show((b.w - col).saturating_sub(3) as u16, 1, &mut |s| find.push_str(s)).0;
                        cursor = p.typing.then_some(((2 + col) as u16 + x, b.rows.len() as u16));
                        b.field(p.typing, say::FIND.get(), col, (&find, theme::TEXT), "");
                        mouse::none();
                        if !p.typing {
                            b.tail(cue(say::MODEL_KEYS), theme::DIM);
                        }
                        b.rows.push(Line::new());
                        // 够高的，「还有几个」、停着的模型的资料和别的几样都隔开一行；不然让给列表。
                        let mut room = room(&b, keys);
                        if room >= 10 {
                            b.rows.push(Line::new());
                            airy = p.list.contains('\t');
                            room -= 1 + 2 * airy as usize;
                        }
                        room = room.min(opt::MODEL_ROWS.get() as usize);
                        let (top, all) = (b.rows.len() - 1, p.rows.len());
                        let above = mouse::first(p.at[2], room, all);
                        more(&mut b.rows[top], say::ABOVE, above);
                        below = all.saturating_sub(above + room);
                        for i in (above..all).take(room) {
                            let name = providers::model(&p.list[p.rows[i] as usize..]);
                            b.row(i == p.at[2], (name, if p.route.locked { theme::DIM } else { theme::TEXT }), 0, "");
                            // 是谁的这一段常常几十行都一样，写暗，后面的名字才看得清。
                            b.put(2, &name[..name.rfind('/').map_or(0, |at| at + 1)], theme::DIM);
                        }
                        if all == 0 {
                            b.para(2, say::NO_MATCH.get(), theme::DIM);
                        }
                        (facts, spare) = (p.facts(b.w - 2), whole.min(room).saturating_sub(all.clamp(1, room)));
                        keys
                    }
                }
            }
            (PROMPT, _) => {
                head(&mut b, say::AI_PROMPT.get(), say::PROMPT_ASK.get());
                let name = say::PROMPT.get();
                b.field(at == 0, name, text::width(name) + 2, (&PAGES[3].2[0].shown(false, &self.conf, ""), theme::TEXT), cue(say::FILL_KEYS));
                b.rows.push(Line::new());
                b.action(at == 1, say::NEXT);
                say::PROMPT_KEYS
            }
            (USER, _) => {
                head(&mut b, table::nth(say::STEPS.get(), '\n', USER), say::USER_ASK.get());
                let items = &PAGES[3].2[1..];
                let col = items.iter().map(|i| text::width(i.name.get())).max().unwrap_or(0) + 2;
                let mut some = false;
                for (k, i) in items.iter().enumerate() {
                    let filled = matches!(i.how, How::Who(n) if !self.conf.user[n].trim().is_empty());
                    let val = i.shown(false, &self.conf, "");
                    let val = if filled { (&*val, theme::TEXT) } else { (table::nth(say::USER_LIKE.get(), '\n', k), theme::DIM) };
                    b.field(k == at, i.name.get(), col, val, cue(say::FILL_KEYS));
                    b.rows.push(Line::new());
                    some |= filled;
                }
                b.action(at == items.len(), if some { say::NEXT } else { say::SKIP });
                say::PROMPT_KEYS
            }
            (PRESET, _) => {
                head(&mut b, table::nth(say::STEPS.get(), '\n', PRESET), say::PRESET_ASK.get());
                let usual = presets::usual(&self.conf);
                let all = [(say::KEEP_USUAL, words::preset(&usual)), (say::USE_FULL, words::preset(preset::FULL)), (say::MAKE_PRESET, say::MAKE_IS.get())];
                for (i, (name, what)) in all.iter().skip((usual == preset::FULL) as usize).enumerate() {
                    b.row(at == i, (name.get(), theme::TEXT), 0, "");
                    b.put(4 + text::width(name.get()), what, theme::DIM);
                }
                say::PRESET_KEYS
            }
            (SHELL, _) if let Some(hook) = hook => {
                let (rival, mut said) = (hook.rival(), String::new());
                head(&mut b, say::HOOK_TITLE.get(), say::HOOK_ASK.get());
                match rival {
                    None => say::HOOK_INTO.put(&[S(hook.name())], &mut said),
                    Some((other, _)) => say::HOOK_OVER.put(&[S(other), S(hook.name())], &mut said),
                }
                let col = text::width(&said) + 2;
                b.row(at == 0, (&said, theme::TEXT), 0, "");
                b.put(2 + col, &shell::short(&hook.file), theme::DIM);
                b.row(at == 1, (say::SKIP.get(), theme::TEXT), 0, "");
                if let Some((other, at)) = rival {
                    said.clear();
                    say::RIVAL.put(&[S(other), S(&shell::short(at))], &mut said);
                    b.rows.push(Line::new());
                    b.para(2, &said, theme::DIM);
                }
                say::PROMPT_KEYS
            }
            _ => {
                let usual = presets::usual(&self.conf);
                let what = [table::nth(say::STEPS.get(), '\n', CHOOSE), "  ", &self.conf.chat, words::sep(), tx::WHAT_PRESET.get(), "  ", words::preset(&usual)].concat();
                head(&mut b, say::ALL_DONE.get(), &what);
                let alone = sys::leads();
                // 接在模型、预设的下一行。自己运行的，回车以后回到 shell，用不上。
                if !alone {
                    b.rows.pop();
                    b.para(0, say::DONE_IS.get(), theme::DIM);
                    b.rows.push(Line::new());
                }
                b.action(true, if alone { say::END } else { say::START });
                say::DONE_KEYS
            }
        };
        let mut was = b.rows.len();
        b.rows.push(Line::new());
        more(&mut b.rows[was], say::BELOW, below);
        was += 1 + airy as usize;
        b.rows.resize(was, Line::new());
        if busy {
            b.rows.push(self.spinner(b.w, DOT));
        } else if let Some(why) = self.prov.as_ref().filter(|p| p.over.is_none()).and_then(|p| p.why()).filter(|_| self.said.0.is_empty()) {
            b.para(0, why.get(), theme::DIM);
        } else if self.said.0.is_empty() || self.presets.is_some() {
            // 开着预设的窗，说的写在窗里。和列表里的名字对齐。
            b.para(2, &facts, theme::DIM);
        } else {
            b.para(0, &self.said.0, tone(self.said.1));
        }
        b.rows.resize(b.rows.len().clamp(was + 1, was + 4), Line::new());
        let foot = feet(keys);
        let end = h - foot.len() - 1;
        // 放不下的，先去掉说的话上面的空行，再去掉几项之间的，说明下面的留到最后。
        let gap = |l: &Line| l.text.is_empty();
        let tight = 3 + b.rows.len() > end + 1;
        for i in (0..was).rev() {
            if gap(&b.rows[i]) && (3 + b.rows.len() > end || tight && b.rows[..i].iter().any(gap)) {
                b.rows.remove(i);
                mouse::gone(i);
                was -= 1;
                cursor = cursor.map(|(cx, cy)| (cx, cy - (cy as usize > i) as u16));
            }
        }
        let (x, y) = ((w - b.w) / 2, (h.saturating_sub(b.rows.len() + spare) / 2).max(3));
        // 矮的窗口放不下整块：露出末尾那一段，停着的、正在填的那一行更靠上的，从它起。
        let at = cursor.map(|c| c.1 as usize).or_else(|| b.rows.iter().position(|l| l.text.starts_with(b.mark)));
        let skip = (y + b.rows.len()).saturating_sub(end).min(at.unwrap_or(was));
        mouse::placed((x, y), skip, end.saturating_sub(y), None);
        for (row, l) in rows[y..end.max(y)].iter_mut().zip(&b.rows[skip.min(b.rows.len())..]) {
            lay(row, x, l);
        }
        for (row, l) in rows[end..].iter_mut().zip(&foot) {
            lay(row, (w - text::width(&l.text)) / 2, l);
        }
        cursor.and_then(|(cx, cy)| Some((x as u16 + cx, y as u16 + cy.checked_sub(skip as u16)?)))
    }
}
