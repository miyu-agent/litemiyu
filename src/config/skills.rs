//! 技能那一页：一个一行，写着名字、开没开、说明，按一下就换，当场存；头一行是要不要共用的那一个文件夹里的。样子照旧版。属于 config 层。

use super::*;
use crate::base::split::lean;
use crate::core::skills;

#[path = "skills/rpc.rs"]
pub mod rpc;

/// 关掉一个技能的键怎么开头，后面是它的名字；预设的名单里也是。
pub const SKILL: &str = "skill-";

/// 一行。
pub struct One {
    /// 在配置里的键；[`known`] 交回的是预设名单里的。
    pub key: String,
    pub title: String,
    pub about: String,
    pub on: bool,
    /// 没有写的是开着的。
    pub usual: bool,
}

#[derive(Default)]
pub struct Page {
    pub at: usize,
    pub list: Vec<One>,
    /// 不能用的，一个一句。
    pub bad: Vec<String>,
    /// 前几行和后面的隔开一行。
    pub lead: usize,
}

/// 配置 `c` 里的技能，和不能用的几个各一句。
#[lean]
pub fn known(c: &Conf) -> (Vec<One>, Vec<String>) {
    let (mut list, mut bad) = (Vec::new(), Vec::new());
    for one in skills::shown(c, say::lang()) {
        let k = one.skill;
        if let Some(why) = k.bad {
            let mut said = String::new();
            say::SKILL_BAD.put(&[S(&shell::short(k.path.parent().unwrap_or(&k.path))), S(table::nth(say::SKILL_WHY.get(), '\n', why as usize))], &mut said);
            bad.push(said);
            continue;
        }
        // 自带的没有写在哪里。
        let mut about = String::new();
        for (_, note) in [(k.path.as_os_str().is_empty(), tx::PRESET_IS.at(0).get()), (k.hidden, say::UNTOLD.get())].iter().filter(|x| x.0) {
            fmt::put(&mut about, &[note, words::sep()]);
        }
        about.push_str(text::one_line(&k.about, &mut String::new()));
        list.push(One { key: [SKILL, &k.name].concat(), title: one.title, about, on: one.on, usual: true });
    }
    (list, bad)
}

impl Page {
    #[lean]
    fn read(c: &Conf) -> Page {
        let (mut list, bad) = known(c);
        list.iter_mut().for_each(|x| x.key.insert_str(0, "features."));
        list.insert(0, One { key: AGENTS.key.into(), title: AGENTS.name.get().into(), about: AGENTS.about.get().into(), on: AGENTS.value(false) > 0, usual: false });
        Page { at: 0, list, bad, lead: 1 }
    }

    /// 排进 `b`，至多 `room` 行；交回停着的在第几行。说明写不下的，停在那一行上时在下面写全。
    #[lean]
    pub fn rows(&self, room: usize, b: &mut Block) -> usize {
        let wide = |s: &str| text::width(text::one_line(s, &mut String::new()));
        let col = b.half(self.list.iter().map(|x| wide(&x.title)).max().unwrap_or(0) + 2);
        let from = 2 + col + text::width(say::ON.get()).max(text::width(say::OFF.get())) + 2;
        let mut mid = 0;
        // 写全的几行：每一个各要几行，照最多的留，换到别的一行时上面的不挪。
        let (mut full, mut most) = (Vec::new(), 0);
        for (k, one) in self.list.iter().enumerate() {
            if k == self.lead && k > 0 {
                b.rows.push(Line::new());
            }
            b.row(k == self.at, (&one.title, if one.on { theme::TEXT } else { theme::DIM }), col, "");
            b.put(2 + col, if one.on { say::ON } else { say::OFF }.get(), theme::TEXT.with(BOLD));
            b.put(from, &one.about, theme::DIM);
            if k == self.at {
                mid = b.rows.len() - 1;
            }
            if from + text::width(&one.about) > b.w {
                // 截断的末尾要放得下省略号。
                let mut all = Block { w: b.w - 1, mark: "", rows: Vec::new() };
                all.para(2, &one.about, theme::DIM);
                most = most.max(all.rows.len());
                if k == self.at {
                    full = all.rows;
                }
            }
        }
        if !self.bad.is_empty() {
            b.rows.push(Line::new());
            self.bad.iter().for_each(#[cold] |s| b.para(2, s, theme::ERROR));
        }
        let most = most.min(room / 3);
        let shown = if most > 0 { room - most - 1 } else { room };
        // 停在末一个上的，下面不能用的几个尽量都露出来。
        let last = b.rows.len().saturating_sub(1);
        let to = if self.at + 1 < self.list.len() { mid } else { last.min(mid + shown / 2) };
        let top = mouse::first(to, shown, b.rows.len()).min(mid);
        mouse::cut(top, shown);
        b.rows = core::mem::take(&mut b.rows).into_iter().skip(top).take(shown).collect();
        if !full.is_empty() {
            b.rows.push(Line::new());
            if full.len() > most && most > 0 {
                full.truncate(most);
                full[most - 1].push("…", theme::DIM);
            }
            b.rows.extend(full.into_iter().take(most));
        }
        mid - top
    }
}

impl App {
    /// 打开这一页。
    #[lean]
    pub fn open_skills(&mut self) {
        self.skills = Some(Page::read(&self.conf));
    }

    #[lean]
    pub fn skills_key(&mut self, k: Key) {
        self.said.0.clear();
        let Some(mut p) = self.skills.take() else { return };
        match k {
            Key::Esc | Key::Char('q' | 'h') | Key::Left => {
                self.page = None;
                // 这一页的代码不再占着。
                return split::rest();
            }
            Key::Char('j') | Key::Down => p.at = Self::step(p.at, true, p.list.len()),
            Key::Char('k') | Key::Up => p.at = Self::step(p.at, false, p.list.len()),
            Key::Enter | Key::Char(' ') => {
                let one = &p.list[p.at];
                // 和默认一样的不写。
                let val = if one.on != one.usual { "" } else if one.on { "false" } else { "true" };
                self.change(&mut |was| Some(edit::set(was, &one.key, val)));
                let now = Page::read(&self.conf);
                p = Page { at: now.list.iter().position(|x| x.key == one.key).unwrap_or(p.at.min(now.list.len() - 1)), ..now };
            }
            _ => {}
        }
        self.skills = Some(p);
    }
}
