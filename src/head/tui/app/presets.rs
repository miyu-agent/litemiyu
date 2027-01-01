//! `/preset`：列出几张预设，换当前会话的，要的话也设为默认；看、编辑、新建一张交给配置程序，删除在这里。样子和按键照旧版。属于 head 层。
//!
//! 会话里有可以压缩的内容时先问一句：换了以后，模型服务的缓存从头算起。

use crate::base::split::lean;
use super::{App, Core, Key, Kind, Menu, fmt, keys, menu, opt, text, tx, words};
use crate::base::fmt::Arg::S;
use crate::base::opt::split;
use std::ffi::CString;

/// 打了一半的 `typed` 补成什么（照旧版）：正好是一个名字的换成下一个，到头回第一个；以它开头的补到它们共同的开头，补不长的取头一个。
/// 都对不上的是 `None`。不分大小写。
#[lean]
fn completed<'a>(typed: &str, names: &'a [String]) -> Option<&'a str> {
    if let Some(at) = names.iter().position(#[cold] |n| menu::same(n, typed)) {
        return Some(&names[(at + 1) % names.len()]);
    }
    let mut hits = names.iter().filter(#[cold] |n| n.get(..typed.len()).is_some_and(#[cold] |h| menu::same(h, typed)));
    let first = hits.next()?;
    let lead = hits.fold(first.len(), #[cold] |most, n| {
        first.char_indices().zip(n.chars()).find(#[cold] |((_, a), b)| !a.eq_ignore_ascii_case(b)).map_or(first.len().min(n.len()), #[cold] |((i, _), _)| i).min(most)
    });
    Some(if lead > typed.len() { &first[..lead] } else { first })
}

impl App {
    /// 新开一个会话。`word` 是命令后面跟着的预设的名字，照列表里写的、照配置里写的都认；没有写的用默认的那一张。
    #[lean]
    pub(super) fn anew(&mut self, word: &str) {
        let name = ["full", "bare"].into_iter().find(|n| menu::same(words::preset(n), word)).unwrap_or(word);
        match if name.is_empty() { Some(self.core.new_session(&self.cwd)) } else { self.core.new_session_with(&self.cwd, name) } {
            Some(Ok(sid)) => self.show(sid),
            Some(Err(e)) => self.say(&words::told(e), false),
            None => self.no_preset(name),
        }
    }

    /// `/new` 和一个空格后面按 Tab：补上预设的名字，再按一次换下一张。别的交回 false：先换了行再写的是一段话，`!` 后面的是要运行的命令。
    #[lean]
    pub(super) fn complete(&mut self) -> bool {
        let new = #[cold] |n: &str| menu::like(n) && menu::named(n, false).0 == "new" && !self.input.bang();
        let Some((head, typed)) = split(self.input.text(), ' ').filter(#[cold] |x| x.0.strip_prefix('/').is_some_and(new)) else { return false };
        let (mut shown, mut ids) = (Vec::new(), Vec::new());
        self.core.presets(self.view.sid, &mut #[cold] |p| {
            if !p.gone {
                shown.push(words::preset(p.name).to_owned());
                ids.push(p.name.to_owned());
            }
        });
        // 自带的两张照配置里写的也认，同 [`App::anew`]。
        if let Some(name) = completed(typed, &shown).or_else(#[cold] || completed(typed, &ids)) {
            let full = [head, " ", name].concat();
            self.input.replace(&full);
        }
        true
    }

    /// `word` 是命令后面跟着的名字：有这一张的直接换，同按 Enter；没有写、没有这一张的打开列表。
    #[cold]
    pub(super) fn preset(&mut self, word: &str) {
        self.list_presets("");
        let Some(m) = &mut self.menu else { return };
        if let Some(i) = m.named(word) {
            m.sel = i;
            self.take_preset(true);
        }
    }

    /// 打开列表，选中叫 `at` 的；空的选中会话正在用的。会话用着的那一张改过、删掉了，写在 `/status` 里；删掉了的这里不列。
    #[lean]
    fn list_presets(&mut self, at: &str) {
        let (mut all, mut key) = (String::new(), at.to_string());
        self.core.presets(self.view.sid, &mut #[cold] |p| {
            if p.gone {
                return;
            }
            let (mut buf, mut note) = (String::new(), String::new());
            let name = text::one_line(p.name, &mut buf);
            for (i, _) in [matches!(name, "full" | "bare"), p.usual, p.now].into_iter().enumerate().filter(|x| x.1) {
                let sep = if note.is_empty() { "" } else { words::sep() };
                fmt::put(&mut note, &[sep, tx::PRESET_IS.at(i).get()]);
            }
            if p.now && key.is_empty() {
                key.push_str(name);
            }
            fmt::put(&mut all, &[name, "\t", words::preset(name), "\t\t", &note, "\t", if p.usual { menu::NOW } else { "" }, "\n"]);
        });
        let mut m = Menu::new(Kind::Presets, String::new(), tx::NO_MATCH);
        m.hint = if self.core.ephemeral() { tx::PRESET_RESCUE_HINT } else { tx::PRESET_HINT };
        m.of = Some(self.view.sid);
        m.fill(all, &key);
        self.menu = Some(m);
    }

    /// 列表照现在的配置重写。还停在原来那一张上，它没有了的停在原来那一行；`made` 时多出来一张的（刚建的、改了名的）停在那一张上。没有删成的回到列表里：
    /// 删了以后人还没有动过的停在它上面，移到别处了的不拉回来。
    #[lean]
    pub(super) fn relist(&mut self, made: bool) {
        self.unfix(true);
        let Some(was) = self.menu.take_if(|m| m.kind == Kind::Presets) else { return };
        self.list_presets(was.key());
        self.menu.iter_mut().for_each(|m| m.follow(&was, made));
    }

    /// 对选中的那一张：空格看开了什么，`e` 编辑，`a` 新建，`d` 删除，`asked` 是删它的头一次已经按过了。看、编辑、新建都在配置程序里，关了回到
    /// 列表，见 [`App::relist`]。
    #[lean]
    fn tend(&mut self, key: char, asked: bool) {
        let Some(name) = self.menu.as_ref().map(|m| m.key().to_string()) else { return };
        let what = match key {
            'a' => return self.arrange(&[c"preset", c"new"]),
            ' ' => c"view",
            _ if matches!(&*name, "full" | "bare") => return self.say(if key == 'e' { tx::NO_EDIT_PRESET } else { tx::NO_DELETE }.get(), false),
            'e' => c"edit",
            _ => {
                let mut said = String::new();
                if asked { tx::DELETED } else { tx::DELETE_PRESET }.put(&[S(&name)], &mut said);
                self.say(&said, asked);
                if asked {
                    self.core.drop_preset(self.view.sid, &name, &mut self.lp);
                    self.view.sync_core(&self.core);
                    // 和提示同一刻去掉那一行：写完了再去掉的话，看着像没有删掉，再按一下又按在它上面。
                    self.relist(false);
                    return self.menu.iter_mut().for_each(|m| m.about.clone_from(&name));
                }
                // 问的停到人动键盘。
                self.held = true;
                return self.menu.iter_mut().for_each(|m| m.ask = 1);
            }
        };
        if self.core.breaks(self.view.sid, &name).is_none() {
            return self.no_preset(&name);
        }
        self.arrange(&[c"preset", what, &CString::new(name.into_bytes()).unwrap_or_default()]);
    }

    /// 换成选中的那一张，`usual` 是也设为默认。正在回答、正在压缩的，等这一轮结束再换；要问的当场就问，那时人可能正在打字。
    #[lean]
    fn take_preset(&mut self, usual: bool) {
        let (sid, Some(name)) = (self.view.sid, self.menu.as_ref().map(|m| m.key().to_string())) else { return };
        if self.must_wait(true) {
            return;
        }
        match self.core.breaks(sid, &name) {
            None => self.no_preset(&name),
            Some(false) => self.wear(&name, usual),
            Some(true) => {
                let mut all = String::new();
                for i in 0..3 {
                    fmt::put(&mut all, &[["yes", "compact", "no"][i], "\t", tx::ANSWERS.at(i).get(), "\t\t\t\n"]);
                }
                let mut m = Menu::new(Kind::Ask, all, tx::NO_MATCH);
                (m.of, m.typed, m.about, m.hint, m.usual) = (Some(sid), name, tx::ASK.get().into(), tx::ASK_HINT, usual);
                self.menu = Some(m);
            }
        }
    }

    #[cold]
    pub(super) fn no_preset(&mut self, name: &str) {
        let mut out = String::new();
        tx::NO_PRESET.put(&[S(name)], &mut out);
        self.say(&out, false);
    }

    /// 换。应急模式不写配置。
    #[lean]
    fn wear(&mut self, name: &str, usual: bool) {
        self.menu = None;
        let usual = usual && !self.core.ephemeral();
        let new = self.core.set_preset(self.view.sid, name, usual, &mut self.lp);
        self.view.sync_core(&self.core);
        // 写进配置要等硬盘，写完再说。选的就是正在用的，也没有别的等着换，没有变什么，不说。
        if new && !usual {
            self.switched(Core::PRESET, None);
        }
    }

    /// 答了：换、压完再换、回到列表。问的时候配置可能改了，所以再看一次。
    #[lean]
    fn answer_ask(&mut self) {
        let Some(m) = &self.menu else { return };
        let (key, name, usual, sid) = (m.key().to_string(), m.typed.clone(), m.usual, self.view.sid);
        match &*key {
            "no" => self.list_presets(&name),
            _ if self.core.breaks(sid, &name).is_none() => self.no_preset(&name),
            "yes" => self.wear(&name, usual),
            _ if self.core.compact_then(sid, &name, usual && !self.core.ephemeral(), &mut self.lp) => {
                self.menu = None;
                if !usual && !self.core.soon(sid).is_empty() {
                    self.switched(Core::PRESET, None);
                }
            }
            _ => self.say(tx::NO_COMPACT.get(), false),
        }
    }

    /// 这几种列表开着时另外认的键。
    #[lean]
    pub(super) fn preset_key(&mut self, key: Key, mods: u8) -> bool {
        let Some(m) = self.menu.as_mut().filter(|m| matches!(m.kind, Kind::Presets | Kind::Ask)) else { return false };
        let (list, act, plain, asked) = (m.kind == Kind::Presets, keys::act(key, mods, m.group()), mods == 0, core::mem::take(&mut m.ask) > 0);
        if list {
            m.about.clear();
        }
        match key {
            _ if list && matches!(act, Some(opt::LIST_ONCE)) => self.take_preset(false),
            Key::Enter | Key::Tab if plain && list => self.take_preset(true),
            Key::Enter | Key::Tab if plain => self.answer_ask(),
            Key::Esc if !list => {
                let name = core::mem::take(&mut m.typed);
                self.list_presets(&name);
            }
            // 配置里把这几个字配给了别的动作的，照配置。
            Key::Char(c @ (' ' | 'a' | 'e' | 'd')) if list && plain && act.is_none() && (c == ' ' || !self.core.ephemeral()) => self.tend(c, asked),
            _ => return false,
        }
        // 又读了配置，同 [`App::command`]。
        self.lp.timer(0, super::T_IDLE);
        true
    }
}

#[cfg(test)]
mod tests {
    use super::completed;

    /// 补到共同的开头，补不长的取头一个，已经是一个名字的换下一个，到头回第一个；一个字的中间不断开。
    #[test]
    fn a_name_is_completed_as_far_as_it_is_certain() {
        let names = ["全部", "只看", "review-core", "review-ui", "Review", "写文档", "写文章😀", "带 空格"].map(String::from);
        for (typed, want) in [
            ("", Some("全部")),
            ("全部", Some("只看")),
            ("带 空格", Some("全部")),
            ("rev", Some("review")),
            ("review", Some("写文档")),
            ("REVIEW-", Some("review-core")),
            ("review-", Some("review-core")),
            ("review-core", Some("review-ui")),
            ("review-u", Some("review-ui")),
            ("写", Some("写文")),
            ("写文", Some("写文档")),
            ("写文章", Some("写文章😀")),
            ("带", Some("带 空格")),
            ("没有这个", None),
            ("全部的", None),
            ("é", None),
        ] {
            assert_eq!(completed(typed, &names), want, "{typed:?}");
        }
        assert_eq!(completed("", &[]), None);
    }
}
