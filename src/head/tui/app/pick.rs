//! `/model`、`/effort` 和加减思考强度的两个键：换当前会话的模型、思考强度，要的话也设为默认。属于 head 层。
//!
//! 换好了说一声默认有没有改：状态行上只看得出换了。加减一档的不改默认，不说。

use crate::base::split::lean;
use std::io::Error;

use super::{App, Core, Key, Kind, Menu, SessionId, fmt, keys, line, menu, meter, opt, text, tx, words};
use crate::base::fmt::Arg::S;
use crate::base::opt::{index, nth};
use crate::head::tui::term::{ALT, CTRL};

impl App {
    /// 打开列表。`word` 是命令后面跟着的名字：只对上一个的直接换，同按 Enter；别的列出来，模型的照它搜索。
    #[lean]
    pub(super) fn choose(&mut self, kind: Kind, word: &str) {
        let mut m = Menu::new(kind, String::new(), tx::NO_EFFORT);
        m.of = Some(self.view.sid);
        if self.core.ephemeral() {
            m.hint = tx::SWITCH_HINT;
        }
        self.menu = Some(m);
        self.refill();
        if let Some(m) = &mut self.menu
            && !word.is_empty()
        {
            // 一档用哪种语言写都行。临时换了地址的没有三档，照别的名字搜索。
            let n = if self.core.away() { 0 } else { Core::tier(word) };
            if let Some(i) = m.named(if n > 0 { words::tier(n) } else { word }) {
                m.sel = i;
                return self.pick(true);
            }
            if kind == Kind::Models && n > 0 {
                // 一档都没有填，列表里没有它：说缺什么，不拿它搜索。
                let why = self.core.set_model(self.view.sid, word);
                self.say(&words::told(&why), false);
            } else if kind == Kind::Models {
                m.typed.push_str(text::one_line(word, &mut String::new()));
                m.filter();
            }
        }
        if kind == Kind::Models {
            self.core.freshen(&mut self.lp);
        } else {
            self.core.learn(self.view.sid, &mut self.lp);
        }
        self.refill();
    }

    /// 开着的列表照现在的配置、模型资料重新列，选中的还是那一条；刚打开的选中正在用的。
    #[lean]
    pub(super) fn refill(&mut self) {
        let App { core, view, menu: Some(m), .. } = self else { return };
        let ((model, effort), mut all, mut said, mut buf) = (core.chosen(view.sid), String::new(), String::new(), String::new());
        let cells = words::used(core, view.sid);
        let now = |is: bool| if is { menu::NOW } else { "" };
        let used = match m.kind {
            Kind::Models => {
                // 模型分级的三档总在最前；填了一档的，没有填的也在。
                core.tiers(view.sid, &mut #[cold] |name, real, lack, _| {
                    let (label, mark) = (words::tier(Core::tier(name)), if lack.is_empty() { now(name == model) } else { menu::OFF });
                    said.clear();
                    // 界面上的写法和配置里的不同，配置里的也写出来。
                    if label != name {
                        fmt::put(&mut said, &[&name[1..], words::sep()]);
                    }
                    said.push_str(if real.is_empty() { tx::UNSET.get() } else { real });
                    fmt::put(&mut all, &[name, "\t", label, "\t\t", text::one_line(&said, &mut buf), "\t", mark, "\n"]);
                });
                for (full, id, window, lack) in words::models(core).split('\0').filter_map(words::model) {
                    let (id, name, mark) = (&full[..id], &full[id + 1..], if lack.is_some() { menu::OFF } else { now(full == model) });
                    said.clear();
                    match lack {
                        Some("") => said.push_str(if core.ephemeral() { tx::NOT_LOADED } else { tx::LOADING_MODELS }.get()),
                        Some(why) => {
                            let why = words::told(why);
                            said.push_str(text::one_line(why.strip_prefix(tx::NO_MODELS.get()).unwrap_or(&why), &mut buf));
                        }
                        None if window > 0 => meter::short(window, &mut said),
                        None => {}
                    }
                    // 说的是这一家怎么了的，名字就是它。
                    let sep = if name.is_empty() || said.is_empty() { "" } else { words::sep() };
                    fmt::put(&mut all, &[full, "\t", if name.is_empty() { id } else { "" }, "\t\t", sep, &said, "\t", mark, "\n"]);
                }
                // 正在用的总要在：资料还没取来，或者对方没有列它。这一次运行里给的也是，换走了才换得回来。
                let mut more = #[cold] |[full, name, via]: [&str; 3], mark| {
                    if !full.is_empty() && !all.lines().any(#[cold] |l| nth(l, '\t', 0) == full) {
                        fmt::put(&mut all, &[full, "\t", name, "\t\t", via, "\t", mark, "\n"]);
                    }
                };
                more([model, cells[0], cells[1]], menu::NOW);
                core.given(&mut #[cold] |given| more(given, ""));
                m.own = core.typable(view.sid);
                m.none = if core.looking(None) { tx::LOADING_MODELS } else if all.is_empty() { tx::ADD_MODEL } else { tx::NO_SUCH_MODEL };
                model
            }
            Kind::Efforts => {
                let levels = core.levels(view.sid);
                // 选过的那一档，换了的模型没有：用的是默认的。一直没有指定、默认的后来改了的，哪一条都不是它。
                let effort = if index(levels, b' ', effort).is_some() || effort == "=" { effort } else { "" };
                if !levels.is_empty() {
                    fmt::put(&mut all, &["\t", tx::DEFAULT.get(), "\t\t", core.model(view.sid).2, "\t", now(effort.is_empty()), "\n"]);
                }
                for l in levels.split_ascii_whitespace() {
                    fmt::put(&mut all, &[l, "\t", l, "\t\t\t", now(l == effort), "\n"]);
                }
                m.about = text::one_line(cells[0], &mut buf).into();
                m.none = no_levels(core, view.sid);
                effort
            }
            _ => return,
        };
        let key = if m.is_empty() { used.to_string() } else { m.key().to_string() };
        m.fill(all, &key);
    }

    /// 换成选中的那一条。`keep` 是也设为默认，写进配置；应急模式不写。
    #[lean]
    pub(super) fn pick(&mut self, keep: bool) {
        let Some(m) = self.menu.as_ref().filter(|m| !m.is_empty()) else { return };
        if let Some(why) = m.stuck() {
            return self.say(&why.to_string(), false);
        }
        let (kind, key, sid) = (m.kind, m.key().to_string(), self.view.sid);
        if kind == Kind::Models {
            if m.typed_name() {
                self.core.lend(sid, &key);
            }
            let why = self.core.set_model(sid, &key);
            // 用不了的：说一声，列表留着，好选别的。
            if !why.is_empty() {
                return self.say(&words::told(&why), false);
            }
            self.core.hurry(sid, &mut self.lp);
        } else {
            self.core.set_effort(sid, &key);
        }
        self.menu = None;
        let effort = kind == Kind::Efforts;
        // 写进配置要等硬盘，写完再说。
        if !keep || self.core.ephemeral() || !self.core.keep(sid, effort) {
            self.switched(effort as usize, None);
        }
    }

    /// 换另一套图标，写进配置；应急模式不写。照眼前的这一套换，不管配置文件里现在写的是什么。
    #[cold]
    pub(super) fn icons(&mut self) {
        words::wear(opt::ICONS.get() == 0);
        self.view.stale(&self.core);
        self.dirty = true;
        if self.core.ephemeral() {
            self.switched(Core::OTHER, None);
        } else {
            self.core.store(self.view.sid, "tui.icons", words::set());
        }
    }

    /// 换好了的提示：换的是哪一样（见 [`Core::kept`]），默认怎么样了，没有写成的接着写为什么。
    #[lean]
    pub(super) fn switched(&mut self, kind: usize, kept: Option<Result<(), Error>>) {
        self.unfix(kind == Core::PRESET);
        let (said, good) = told(&self.core, self.view.sid, kind, kept);
        self.say(&said, good);
    }

    /// 换好了、默认也写完了的说一声。只有一条提示的位置：不在眼前的会话换好了不说；没有写成的都说，不被后面写成了的盖掉。换了预设开不成的
    /// 循环，那一句退回输入框。
    #[lean]
    pub(super) fn kept(&mut self) {
        let mut told = None;
        while let Some((sid, kind, kept)) = self.core.kept() {
            // 删掉了的，按下去的时候就说过了，列表里也去掉了。
            if kind == Core::DROPPED && kept.as_ref().is_some_and(|r| r.is_ok()) {
                continue;
            }
            // 没有删成的回到列表里；等到这一轮结束才换的，「当前会话」标到它上面。
            if matches!(kind, Core::PRESET | Core::DROPPED) {
                self.relist(false);
            }
            let bad = #[cold] |kept: &Option<Result<(), Error>>| matches!(kept, Some(Err(_)));
            if bad(&kept) || sid == self.view.sid && !told.as_ref().is_some_and(#[cold] |t: &(usize, _)| bad(&t.1)) {
                told = Some((kind, kept));
            }
        }
        if let Some((kind, kept)) = told {
            self.switched(kind, kept);
        }
        self.take_back(self.view.sid);
        // 改配置（写盘线程里）也走到起来时的代码，写完了放掉，同 [`App::command`]。
        if !self.core.keeping() {
            self.lp.timer(0, super::T_IDLE);
        }
    }

    /// 会话、模型、输入历史、说过的话、思考强度的列表开着时另外认的键：只换当前会话的那一个，搜索，填进输入框，跳过去。
    #[lean]
    pub(super) fn picking(&mut self, key: Key, mods: u8) -> bool {
        // 带着修饰键的 Enter、Tab 同单独按：不然会落到输入框，Ctrl+Enter 把里面没写完的发出去，Shift+Enter 给它换行。配给了列表的、配给了
        // 打开输入历史的照配置。
        let ours = mods != 0 && matches!(key, Key::Enter | Key::Tab) && !matches!(keys::act(key, mods, 0), Some(opt::HISTORY));
        if ours && self.menu.as_ref().is_some_and(#[cold] |m| keys::act(key, mods, m.group()).is_none()) {
            return self.menu_key(key, 0);
        }
        if self.session_key(key, mods) {
            return true;
        }
        if self.menu.as_ref().is_some_and(|m| m.kind.shows()) {
            return self.status_key(key, mods);
        }
        let Some(m) = self.menu.as_mut().filter(|m| m.kind.finds() || m.kind == Kind::Efforts) else { return false };
        let vim = keys::vim();
        match (keys::act(key, mods, m.group()), key) {
            (Some(opt::LIST_ONCE), _) if matches!(m.kind, Kind::Models | Kind::Efforts) => self.pick(false),
            (Some(opt::LIST_UP | opt::LIST_DOWN), _) => return false,
            _ if !m.kind.finds() => return false,
            // Vim：Enter 收起搜索，筛出来的留着，再按一次才选中；Esc 不搜了，恢复全部，再按一次才关掉。
            (_, Key::Enter) if vim && m.typing && mods == 0 => m.typing = false,
            (_, Key::Esc) if vim && (m.typing || !m.typed.is_empty()) => m.seek(false),
            // 一条都没有，没有可选的。
            (_, Key::Enter | Key::Tab) if mods == 0 && m.is_empty() => {}
            (_, Key::Enter | Key::Tab) if mods == 0 && m.kind.peeks() => self.decide(),
            // 再按一次，往早选一条。
            (None, _) if m.kind == Kind::History && matches!(keys::act(key, mods, 0), Some(opt::HISTORY)) => m.step(false),
            (Some(opt::LIST_FIND), _) => m.seek(true),
            // 没有在搜索的，别的字不起作用：关掉列表再打进输入框，会让人摸不着头脑。
            (_, Key::Char(c)) if mods & (CTRL | ALT) == 0 && !text::barred(c) => {
                if m.typing {
                    m.typed.push(c);
                    m.filter();
                }
            }
            // 删光了再按也不退出搜索：那样太容易误触。
            (None, Key::Back) => {
                if m.typing {
                    m.typed.pop();
                    m.filter();
                }
            }
            // 搜索的字只在末尾改：左右移动的几个键不管用，也不关掉列表。
            (None, Key::Left | Key::Right | Key::Home | Key::End | Key::Del) => {}
            (None, _) if matches!(keys::act(key, mods, 0), Some(opt::DELETE_WORD)) => {
                if m.typing {
                    m.typed.truncate(m.typed.trim_end().rfind(' ').map_or(0, |i| i + 1));
                    m.filter();
                }
            }
            _ => return false,
        }
        true
    }

    /// 粘贴进能搜索的列表：当成搜索的字。开着的不是这种列表，交回 false。
    #[lean]
    pub(super) fn search(&mut self, s: &str) -> bool {
        let Some(m) = self.menu.as_mut().filter(|m| m.kind.finds()) else { return false };
        (m.typing, m.ask) = (true, 0);
        m.typed.push_str(text::one_line(s.trim(), &mut String::new()));
        m.filter();
        true
    }

    /// 取完了一家的模型资料；`said` 是出了什么错。
    #[lean]
    pub(super) fn learned(&mut self, said: &str) {
        self.dirty = true;
        self.unfix(false);
        self.refill();
        // 列表已经关了、眼前的会话也用不着的不说，免得盖住别的提示。
        if !said.is_empty() && (self.menu.is_some() || self.core.unknown(self.view.sid)) {
            self.say(&words::told(said), false);
        }
    }

    /// 当前会话的思考强度加一档（`up`）、减一档，到头不动。
    #[cold]
    pub(super) fn shift(&mut self, up: bool) {
        if self.must_wait(true) {
            return;
        }
        let sid = self.view.sid;
        self.core.learn(sid, &mut self.lp);
        if !self.core.step_effort(sid, up) {
            self.say(no_levels(&self.core, sid).get(), false);
        }
    }
}

/// 会话的模型为什么没有档位可选。
#[cold]
fn no_levels(core: &Core, sid: SessionId) -> tx::T {
    match (core.unknown(sid), core.looking(Some(sid))) {
        (true, true) => tx::LOADING_MODELS,
        (true, false) => tx::NO_DATA,
        _ => tx::NO_EFFORT,
    }
}

/// [`App::switched`] 说的话，后一个是换成了。
#[lean]
fn told(core: &Core, sid: SessionId, kind: usize, kept: Option<Result<(), Error>>) -> (String, bool) {
    let (now, soon) = (core.preset(sid), core.soon(sid));
    // 等这一轮结束再换的，说的是它。
    let later = !soon.is_empty();
    let name = if later { soon } else { now };
    let mut what = match kind {
        Core::PRESET | Core::USUAL if !matches!(kept, Some(Err(_))) => words::preset(&name),
        Core::USUAL | Core::DROPPED | Core::NAME => "",
        _ => [tx::WHAT_MODEL, tx::WHAT_EFFORT, tx::WHAT_PRESET, tx::WHAT_ICONS][kind].get(),
    };
    let (said, why, good) = match kept {
        // 会话的预设、名字没有变，没写成的只写原因。
        Some(Err(e)) if kind > Core::OTHER => {
            let why = line::cause(&e);
            let mut out = String::new();
            match kind {
                Core::DROPPED => tx::NOT_DELETED,
                Core::NAME => tx::NAME_LOST,
                _ => tx::NOT_USUAL,
            }
            .put(&[S(&why)], &mut out);
            return (out, false);
        }
        None | Some(Ok(())) if kind == Core::NAME => {
            what = core.name(sid).unwrap_or_default();
            (if what.is_empty() { tx::UNNAMED } else { tx::RENAMED }, String::new(), true)
        }
        None if kind == Core::PRESET => (if later { tx::PRESET_SOON } else { tx::PRESET_NOW }, String::new(), true),
        Some(Ok(())) if kind == Core::PRESET => (tx::PRESET_BOTH, String::new(), true),
        Some(Ok(())) if kind == Core::USUAL => (if later { tx::SOON_BOTH } else { tx::PRESET_USUAL }, String::new(), true),
        None | Some(Ok(())) if kind == Core::OTHER => {
            what = words::set();
            (tx::ICONS, String::new(), true)
        }
        None => (tx::NOT_DEFAULT, String::new(), true),
        Some(Ok(())) => (tx::KEPT, String::new(), true),
        Some(Err(e)) => (tx::NOT_KEPT, line::cause(&e), false),
    };
    let mut out = String::new();
    said.put(&[S(what), S(&why)], &mut out);
    (out, good)
}

/// 换好了的在会话 `sid` 里说一句，没有的是 `None`：shell 的提示符后面，压完才换的预设没有列表开着，见 `shell.rs`。
#[cold]
pub fn kept(core: &mut Core, sid: SessionId) -> Option<String> {
    let mut said = None;
    while let Some((at, kind, kept)) = core.kept() {
        if at == sid {
            said = Some(told(core, sid, kind, kept).0);
        }
    }
    said
}
