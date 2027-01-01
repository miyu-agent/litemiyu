//! 除了超过 [`opt::CLEARED`] 份被挤掉的，任意次序的打字、清空、翻、暂存、粘贴、发送、退回，一个字都不丢：每一步都和一摞纸比，
//! 比的是留着的每一份，不只是框里的。按键从界面进，连着命令列表一起走：没有看得见的列表时，↑ ↓ 一定翻得动。
//! `MI_AGENT_TEST_SEED` 换一个种子就是另外一批。
use super::super::app::App;
use super::super::menu::{Kind, Menu};
use super::super::term::{self, SHIFT, Term};
use super::*;
use crate::base::ev::Loop;
use crate::core::Core;
use crate::core::acp::Said;

/// 纸上的一个字，或者一个粘贴块；`Bang` 只在最前面，这一张是要运行的命令。
#[derive(Clone, PartialEq, Debug)]
enum T {
    Bang,
    C(char),
    P(String),
}

type Sheet = Vec<T>;

/// 等着剪贴板的那一块。
const HELD: &str = "\u{1}\u{1}";

fn sheet(s: &str) -> Sheet {
    s.chars().map(T::C).collect()
}

fn flat(s: &Sheet) -> String {
    let one = |t: &T| match t {
        T::Bang => "!".into(),
        T::C(c) => c.to_string(),
        // 等着的那一块看不见，前面有它的也不弹列表。
        T::P(p) if p == HELD => "⋯".into(),
        T::P(p) => sent(p).to_owned(),
    };
    s.iter().map(one).collect()
}

/// 人看到的字。
fn mark(s: &Sheet) -> String {
    let mut out = String::new();
    s.iter().for_each(|t| match t {
        T::Bang => out.push('!'),
        T::C(c) => out.push(*c),
        T::P(p) => label(p, &mut out),
    });
    out
}

/// 一个字都没有。
fn blank(s: &Sheet) -> bool {
    s.iter().all(|t| *t == T::Bang)
}

fn read(d: &Draft) -> Sheet {
    d.bang.then_some(T::Bang).into_iter().chain(d.text.chars().map(|c| if is_atom(c) { T::P(d.pastes[(c as u32 - ATOM) as usize].clone()) } else { T::C(c) })).collect()
}

/// 一摞纸：最前面是输入历史，再是清掉的，最后是正写的；看着哪一张就改哪一张。历史里的一张改过了，翻走时算清掉的一张，历史照旧。
#[derive(Default)]
struct Pile {
    hist: Vec<Sheet>,
    cleared: Vec<Sheet>,
    draft: Sheet,
    stash: Sheet,
    /// 正看着第几张。
    at: usize,
    /// 看着的是历史里的一张时，上面写的字；动过没有。
    copy: Sheet,
    edited: bool,
    /// 光标前面有几个字，`Bang` 不算。
    cur: usize,
    picked: bool,
    /// 翻的时候只看以它开头的。`whole`：`/undo` 放回来的原话，刚打字换掉的也是，不照它找。
    prefix: String,
    whole: bool,
    /// 历史里改过的收起来几次，翻着执行命令时留下草稿几次，挤掉几张，发了几条要运行的命令，照开头找的时候跳过了几回。
    met: [usize; 5],
}

impl Pile {
    fn top(&self) -> usize {
        self.hist.len() + self.cleared.len()
    }

    fn here(&mut self) -> &mut Sheet {
        match self.at.checked_sub(self.hist.len()) {
            None => &mut self.copy,
            Some(k) => self.cleared.get_mut(k).unwrap_or(&mut self.draft),
        }
    }

    /// 正看着的那一张是不是要运行的命令。
    fn bang(&mut self) -> usize {
        (self.here().first() == Some(&T::Bang)) as usize
    }

    /// 收一张；空的不收，只留最近几张。
    fn file(&mut self, s: Sheet) {
        self.cleared.push(s);
        self.cleared.retain(|s| !blank(s));
        // 退回来的几条那一次可以多留，再收一张就照平常的来。
        while self.cleared.len() > opt::CLEARED.get() as usize {
            self.cleared.remove(0);
            self.met[2] += 1;
        }
    }

    fn look(&mut self, at: usize) {
        self.at = at;
        if let Some(h) = self.hist.get(at) {
            self.copy = h.clone();
        }
        (self.cur, self.picked, self.edited) = (self.here().len() - self.bang(), false, false);
    }

    /// 翻一张；交回翻动了没有。只翻以框里的字开头的，历史里和它一模一样的跳过。
    fn turn(&mut self, older: bool) -> bool {
        if self.at == self.top() || self.edited {
            self.prefix = if self.whole { String::new() } else { mark(self.here()) };
        }
        if self.at < self.hist.len() && self.edited && !blank(&self.copy) {
            let s = core::mem::take(&mut self.copy);
            self.file(s);
            self.at = self.top() - 1;
            self.met[0] += 1;
        }
        self.picked = false;
        let fits = |at: &usize| match at.checked_sub(self.hist.len()) {
            Some(k) => self.cleared.get(k).is_none_or(|s| mark(s).starts_with(&self.prefix)),
            None => self.prefix.is_empty() || Some(mark(&self.hist[*at])).is_some_and(|s| s != self.prefix && s.starts_with(&self.prefix)),
        };
        let to = if older { (0..self.at).rfind(fits) } else { (self.at + 1..=self.top()).find(fits) };
        if let Some(to) = to {
            self.met[4] += (to.abs_diff(self.at) > 1) as usize;
            self.look(to);
        }
        to.is_some()
    }

    /// 退回来几条：话接在一起放进框，命令只在框空着、没有话的时候放进头一条，框里正写着命令的都不放。交回没有放进去几条，它们收在最上面。
    fn regain(&mut self, all: &[&str]) -> usize {
        let order = |s: &str| s.starts_with('!') || menu::asked(s, false).is_some();
        let here: String = self.here().iter().map(|t| match t { T::Bang => '!', T::C(c) => *c, T::P(_) => '⋯' }).collect();
        let bare = blank(self.here());
        let (words, orders): (Vec<&str>, Vec<&str>) = all.iter().partition(|s| !order(s));
        let mut into = words.join("\n\n");
        let kept: Vec<&str> = if !bare && (self.bang() > 0 || menu::asked(&here, false).is_some()) {
            into.clear();
            all.to_vec()
        } else if bare && words.is_empty() {
            into = orders[0].into();
            orders[1..].to_vec()
        } else {
            orders
        };
        if !into.is_empty() {
            self.plain();
            let gap = if self.here().is_empty() { "" } else { "\n\n" };
            if let Some(cmd) = into.strip_prefix('!') {
                self.here().push(T::Bang);
                into = cmd.into();
            }
            self.put(0, sheet(&(into + gap)));
        }
        if !kept.is_empty() {
            let here = core::mem::take(self.here());
            let mut new = vec![core::mem::take(&mut self.draft)];
            new.extend(kept.iter().map(|s| if let Some(cmd) = s.strip_prefix('!') { [vec![T::Bang], sheet(cmd)].concat() } else { sheet(s) }));
            new.retain(|s| !blank(s));
            let most = new.len().max(opt::CLEARED.get() as usize);
            self.cleared.append(&mut new);
            self.cleared.retain(|s| !blank(s));
            self.cleared.drain(..self.cleared.len().saturating_sub(most));
            (self.draft, self.at, self.whole) = (here, self.top(), true);
        }
        kept.len()
    }

    fn clear(&mut self) {
        if !blank(self.here()) {
            let here = core::mem::take(self.here());
            let draft = core::mem::take(&mut self.draft);
            self.file(draft);
            self.file(here);
            self.look(self.top());
        }
    }

    fn put(&mut self, at: usize, s: Sheet) {
        self.cur += s.len();
        let at = at + self.bang();
        self.here().splice(at..at, s);
        (self.picked, self.edited) = (false, true);
    }

    /// 选着整段时去掉它，还是命令的照旧。
    fn cut(&mut self) {
        if self.picked {
            let bang = self.bang();
            self.clear();
            self.here().splice(0..0, [T::Bang][..bang].to_vec());
        }
    }

    /// 打字、粘贴：选着整段时换掉它。
    fn typed(&mut self, s: Sheet) {
        self.whole |= self.picked;
        self.cut();
        self.put(self.cur, s);
    }

    /// 按了一个字：最前面的 `!` 不是字。
    fn key(&mut self, c: char) {
        if c == '!' && (self.picked || self.cur == 0) {
            self.cut();
            let bang = self.bang();
            if self.here().get(bang) != Some(&T::C('!')) {
                self.here().splice(0..bang, [T::Bang]);
                self.edited = true;
                return;
            }
        }
        self.typed(vec![T::C(c)]);
    }

    fn back(&mut self) {
        if self.picked {
            return self.cut();
        }
        // 前面没有字可删，也算动过。
        self.edited = true;
        if self.cur > 0 {
            self.cur -= 1;
            let at = self.cur + self.bang();
            self.here().remove(at);
        } else if blank(self.here()) {
            self.here().clear();
        }
    }

    /// 命令变回话：前面补回 `!`。
    fn plain(&mut self) {
        if self.bang() > 0 {
            let some = !blank(self.here());
            self.here().splice(0..1, [T::C('!')][..some as usize].to_vec());
            (self.cur, self.edited) = (self.cur + some as usize, true);
            // 一个字都没有了，后面来的不是原话。
            self.whole &= some;
        }
    }

    /// 选中列表里的一条：整张换成它。
    fn replace(&mut self, name: &str) {
        self.here().clear();
        (self.cur, self.picked) = (0, false);
        self.put(0, sheet(&format!("/{name}")));
    }

    fn swap(&mut self) {
        let mine = core::mem::take(self.here());
        *self.here() = core::mem::replace(&mut self.stash, if blank(&mine) { Vec::new() } else { mine });
        (self.cur, self.picked, self.edited) = (self.here().len() - self.bang(), false, true);
    }

    /// 剪贴板读到了：不管那一块在哪一张纸上，换成 `new`。
    fn land(&mut self, new: Sheet) {
        let at = |s: &Sheet| s.iter().position(|t| *t == T::P(HELD.into()));
        if let Some(i) = at(self.here()) {
            self.cur = if self.cur + self.bang() > i { self.cur + new.len() - 1 } else { self.cur };
            (self.picked, self.edited) = (false, true);
            self.here().splice(i..i + 1, new);
        } else if let Some((s, i)) = [&mut self.draft, &mut self.stash].into_iter().chain(&mut self.cleared).find_map(|s| at(s).map(|i| (s, i))) {
            s.splice(i..i + 1, new);
        }
        // 暂存的一份里一个字都没有了，就算没有暂存。
        if blank(&self.stash) {
            self.stash.clear();
        }
    }

    fn send(&mut self) -> Option<String> {
        let out = flat(self.here());
        if out[self.bang()..].trim().is_empty() {
            return None;
        }
        self.met[3] += self.bang();
        let said = core::mem::take(self.here());
        let draft = core::mem::take(&mut self.draft);
        self.met[1] += (out.starts_with('/') && !draft.is_empty()) as usize;
        self.file(draft);
        if menu::asked(&out, false).is_none() {
            self.cleared.clear();
        }
        self.hist.push(said);
        self.look(self.top());
        Some(out)
    }

    fn same(&mut self, i: &Input, did: &str) {
        self.whole &= !self.here().is_empty();
        let (mut cleared, mut draft) = (i.cleared.iter().map(read).collect::<Vec<_>>(), read(&i.draft));
        // 正看着的那一份移到框里了，放回去再比。
        match cleared.len().checked_sub(i.back) {
            Some(k) if i.back > 0 => cleared[k] = read(&i.d),
            Some(_) => draft = read(&i.d),
            None => {}
        }
        assert_eq!(read(&i.d), *self.here(), "框里的字，做过的：{did}");
        assert_eq!((&cleared, &draft), (&self.cleared, &self.draft), "留着的几份，做过的：{did}");
        assert_eq!(i.stash.as_ref().map(read).unwrap_or_default(), self.stash, "暂存的，做过的：{did}");
        let hist = i.hist.iter().map(|h| read(&recall(h))).collect::<Vec<_>>();
        assert_eq!((&hist, i.d.text[..i.cur].chars().count(), i.sel().is_some()), (&self.hist, self.cur, self.picked), "历史、光标、选着，做过的：{did}");
    }
}

/// 打字以后该不该弹命令列表：`/` 后面像命令的名字、至少对得上一条。
fn listed(s: &str) -> bool {
    s.strip_prefix('/').is_some_and(|t| menu::like(t) && !Menu::commands(t, false).is_empty())
}

/// 列表里选着的那一条。有列表就看得见：没地方画的，画那一帧时就收了（见 `app_tests.rs`）。
fn shown(app: &App) -> Option<String> {
    app.menu.as_ref().map(|m| m.key().to_string())
}

fn press(app: &mut App, key: Key, mods: u8) {
    app.on_input(term::Input::Key(key, mods));
}

fn write(app: &mut App, m: &mut Pile, s: &str) {
    for c in s.chars() {
        press(app, Key::Char(c), 0);
        m.key(c);
    }
}

/// 带修饰键的方向键配给了别的动作，列表开着时照配置的来，不当成单独的 ↑ ↓。
#[test]
fn a_configured_key_wins_over_the_arrows_of_the_list() {
    let _back = opt::Back;
    let dir = fsx::test_dir("list-arrows");
    let mut core = Core::at(dir.clone(), String::new());
    let sid = core.new_session(&dir).unwrap();
    let mut app = App::new(core, Loop::new(), Term::none(), sid, &dir);
    app.geo = Geo::of(80, 24);
    assert_eq!(opt::config(&[("keys.list_down", "ctrl+up"), ("keys.clear", "ctrl+c ctrl+down")]), []);
    press(&mut app, Key::Char('/'), 0);
    press(&mut app, Key::Up, CTRL);
    assert_eq!(app.menu.as_ref().unwrap().sel, 1);
    press(&mut app, Key::Up, 0);
    assert_eq!(app.menu.as_ref().unwrap().sel, 0);
    press(&mut app, Key::Down, CTRL);
    assert!(app.menu.is_none() && app.input.is_empty());
}

fn with_history(name: &str, hist: Vec<String>) -> App {
    let dir = fsx::test_dir(name);
    let mut core = Core::at(dir.clone(), String::new());
    let sid = core.new_session(&dir).unwrap();
    let mut app = App::new(core, Loop::new(), Term::none(), sid, &dir);
    app.geo = Geo::of(60, 24);
    app.input = Input { loaded: true, hist, bangs: true, ..Input::default() };
    app
}

/// 按 `Ctrl+R`，等列表读好。
fn list(app: &mut App) {
    press(app, Key::Char('r'), CTRL);
    app.list_read();
}

/// 列表画出来的每一行，边框、空格不要；空着的几行（预览里的，小框的边、横线）也不要。
fn rows(app: &mut App) -> Vec<String> {
    let high = app.listed(20);
    let (m, mut line) = (app.menu.as_ref().unwrap(), Line::new());
    let mut row = |r| {
        m.draw(&app.geo, r, high, &mut line);
        assert_eq!(text::width(&line.text), 59, "{:?}", line.text);
        line.text.trim_matches([' ', '─', '╭', '╮', '╰', '╯', '│', '├', '┤']).split_whitespace().collect::<Vec<_>>().join(" ")
    };
    (0..high).map(&mut row).filter(|r| !r.is_empty()).collect()
}

/// `Ctrl+R` 的列表：新的在下面，一样的只有最近的一次，多行的只写头一行、后面还有几行；下面是选中那一条的全文。再按一次往早选；能搜索；没发的
/// 草稿连同粘贴块还翻得到。
#[test]
fn the_history_list_has_the_newest_next_to_the_box() {
    let _back = opt::Back;
    let long = format!("很长的{}末", "长".repeat(2000));
    let mut app = with_history("hist-list", ["旧的，结尾是中文", "重复😀", "/undo", "两行的\n\t第二行\n第三行 abc😀\n", "\u{1b}[31m", &long, "重复😀"].map(String::from).to_vec());
    let body = "贴的\n".repeat(12) + "结尾😀";
    press(&mut app, Key::Char('写'), 0);
    app.on_input(term::Input::Paste(body.clone()));
    let was = read(&app.input.d);
    list(&mut app);
    let cut = format!("{}…", &long[..long.floor_char_boundary(3 * 26)]);
    let keys = "/ 搜索 · j/k 选择 · Enter 填入输入框 · Esc 关闭";
    assert_eq!(rows(&mut app), ["历史 5 条", "旧的，结尾是中文", "/undo", "两行的 · +2 行", &cut, "❯ 重复😀", "重复😀", "筛选历史…", keys]);
    press(&mut app, Key::Char('r'), CTRL);
    // 放不下的，预览的最后一行写还有几行：一行 25 个字，一共 81 行。
    let all = rows(&mut app);
    assert_eq!((&*all[4], all[6].chars().count(), &*all[11]), (&*format!("❯ {cut}"), 25, "⋮ 还有 76 行"), "{all:?}");
    press(&mut app, Key::Up, 0);
    assert_eq!(rows(&mut app)[3..9], ["❯ 两行的 · +2 行", &cut, "重复😀", "两行的", "第二行", "第三行 abc😀"]);
    // 搜得到后面几行里的字；清掉搜索，选中的又是最新的。
    for c in ['/', '第', '三'] {
        press(&mut app, Key::Char(c), 0);
    }
    assert_eq!(rows(&mut app), ["历史 1 条", "❯ 两行的 · +2 行", "两行的", "第二行", "第三行 abc😀", "第三▏", "输入以搜索 · Ctrl+J/K 选择 · Enter 完成 · Esc 取消"]);
    press(&mut app, Key::Esc, 0);
    assert_eq!(rows(&mut app)[5], "❯ 重复😀");
    // 很长的一条只搜开头。
    for c in ['/', '末'] {
        press(&mut app, Key::Char(c), 0);
    }
    assert_eq!(rows(&mut app)[..3], ["历史 0 条", "无匹配项", "末▏"]);
    press(&mut app, Key::Esc, 0);
    assert_eq!(read(&app.input.d), was, "列表开着时框里的字没有变");
    // `s` 在这里不是「只切换」。
    press(&mut app, Key::Char('s'), 0);
    press(&mut app, Key::Up, 0);
    press(&mut app, Key::Up, 0);
    press(&mut app, Key::Enter, 0);
    assert!(app.menu.is_none());
    assert!(app.input.text().starts_with("两行的\n") && app.input.text().ends_with("abc😀\n"), "{:?}", app.input.text());
    // 接着按 ↓ 翻到比它新的，最后是没发的草稿。
    app.input.cur = app.input.d.text.len();
    (0..4).for_each(|_| press(&mut app, Key::Down, 0));
    assert_eq!(read(&app.input.d), was);
    // 命令照样能选，选中了不弹命令列表。方向键方式：打开就能搜索。
    opt::MODE.set(0);
    list(&mut app);
    for c in "undo".chars() {
        press(&mut app, Key::Char(c), 0);
    }
    press(&mut app, Key::Enter, 0);
    assert_eq!((app.input.text(), app.menu.is_none(), app.input.recalled), ("/undo", true, true));
    // 一条都没有。
    let mut none = with_history("hist-none", Vec::new());
    list(&mut none);
    assert!(none.menu.is_none());
}

/// 文件里更早的也列，写着多久以前；以前没有记时间的那几行不写。选了更早的，填进来的是原来的内容，草稿还翻得到，历史一条不少；预览的是文件里的那一条。
#[test]
fn entries_older_than_what_is_kept_in_memory_are_listed_from_the_file() {
    let _back = opt::Back;
    let path = fsx::test_dir("hist-older").join("history.jsonl");
    let ago = |min: u64| fmt::now_ms() - min * 60_000;
    let old = "更早的头一行\n第二行，结尾是中文";
    let file = [
        format!("{{\"text\":{old:?}}}\n"),
        // 旧版写的，贴过一段。
        format!("{{\"at\":{},\"text\":\"看 [粘贴 12 行]😀\",\"blocks\":[{{\"start\":4,\"end\":19,\"text\":{:?}}}]}}\n", ago(3000), "贴的\n".repeat(11) + "贴的😀"),
        // 上一条只写进去半截。
        format!("{{\"at\":{},\"text\":\"写到一半", ago(200)),
        format!("{{\"at\":{},\"session\":\"甲\",\"text\":\"内存里的😀\"}}\n", ago(130)),
        format!("{{\"at\":{},\"session\":\"乙\",\"text\":\"内存里的😀\"}}\n", ago(5)),
    ];
    std::fs::write(&path, file.concat()).unwrap();
    let mut app = with_history("hist-older-app", vec!["内存里的😀".into(), "刚说的，文件里还没有".into()]);
    app.input.path = Some(path.clone());
    press(&mut app, Key::Char('写'), 0);
    list(&mut app);
    assert_eq!(rows(&mut app)[..6], ["历史 4 条", "更早的头一行 · +1 行", "2 天前 看 [已粘贴 12 行]😀", "5 分钟前 内存里的😀", "❯ 刚才 刚说的，文件里还没有", "刚说的，文件里还没有"]);
    press(&mut app, Key::Up, 0);
    press(&mut app, Key::Up, 0);
    assert_eq!(rows(&mut app)[5], "看 [已粘贴 12 行]😀");
    press(&mut app, Key::Up, 0);
    assert_eq!(rows(&mut app)[5..7], ["更早的头一行", "第二行，结尾是中文"]);
    // 选中的那条还没读到：列表留着，读到了再按就填进来。
    let from = app.menu.as_mut().unwrap().peek.as_mut().unwrap().from.take();
    press(&mut app, Key::Enter, 0);
    assert_eq!((app.input.text(), app.menu.is_some()), ("写", true));
    app.menu.as_mut().unwrap().peek.as_mut().unwrap().from = from;
    press(&mut app, Key::Enter, 0);
    assert_eq!((app.input.text(), app.menu.is_none()), (old, true));
    // 往新的翻：内存里的两条，再是草稿。
    let mut went = Vec::new();
    for _ in 0..3 {
        app.input.cur = app.input.d.text.len();
        press(&mut app, Key::Down, 0);
        went.push(app.input.text().to_owned());
    }
    assert_eq!(went, ["内存里的😀", "刚说的，文件里还没有", "写"]);
    // 贴的还是一块。
    list(&mut app);
    (0..2).for_each(|_| press(&mut app, Key::Up, 0));
    press(&mut app, Key::Enter, 0);
    assert_eq!(app.input.seen(), "看 [已粘贴 12 行]😀|");
    assert_eq!(std::fs::read_to_string(&path).unwrap(), file.concat(), "列、选都不写文件");
    // 不留在内存里的（`tui.history_kb` 是 0），也不列。
    opt::HISTORY_KB.set(0);
    let mut none = with_history("hist-off", Vec::new());
    none.input.path = Some(path);
    list(&mut none);
    assert!(none.menu.is_none());
}

/// 断电时一个字只写了一截，后来的一条接在它后面：后来的这一条列得出来，也选得了。
#[test]
fn an_entry_after_half_a_character_can_be_picked() {
    let mut app = with_history("hist-half", Vec::new());
    app.input.path = Some(fsx::test_dir("hist-half-file").join("history.jsonl"));
    let mut file = "{\"at\":1,\"text\":\"写了一".as_bytes().to_vec();
    file.truncate(file.len() - 2);
    file.extend("{\"at\":2,\"text\":\"后来说的😀\"}\n".bytes());
    std::fs::write(app.input.path.as_ref().unwrap(), file).unwrap();
    list(&mut app);
    assert!(rows(&mut app).iter().any(|r| r.ends_with("后来说的😀")));
    press(&mut app, Key::Enter, 0);
    assert_eq!((app.input.text(), app.menu.is_some()), ("后来说的😀", false));
}

/// 从文件末尾往前一块一块读的，和整份读进来、从后往前一条一条看的一样：长长短短、跨过两块的、比一块还长的都有；只看最近的一千条，合计至多 256 KB。
#[test]
fn the_file_is_read_backwards_line_by_line() {
    let path = fsx::test_dir("hist-back").join("history.jsonl");
    for (n, long) in [(0, 0), (1, 0), (1, 200_000), (40, 70_000), (2600, 300), (900, 9000)] {
        let texts: Vec<String> = (0..n).map(|i| format!("第 {} 条{}😀", i * 7 % 1900, "长".repeat(i * 7919 % (long / 3 + 1)))).collect();
        let file: String = texts.iter().map(|t| format!("{{\"at\":1,\"text\":\"{t}\"}}\n")).collect();
        std::fs::write(&path, &file).unwrap();
        let (mut want, mut met) = (Vec::new(), Vec::new());
        for t in texts.iter().rev().take(1000) {
            if !met.contains(&t) {
                met.push(t);
                want.push(&t[..t.floor_char_boundary(1024)]);
            }
        }
        let got = App::listed_from(&path);
        assert!(got.len() < (256 + 2) << 10, "{n} 条：列了 {} 个字节", got.len());
        let got: Vec<&str> = got.lines().map(|l| l.split('\t').nth(1).unwrap()).collect();
        let most = got.len();
        assert!(got == want[..most] && (most == want.len() || got.iter().map(|g| g.len()).sum::<usize>() > 200 << 10), "{n} 条：列了 {most}，该有 {}", want.len());
    }
}

/// 没有历史文件的（应急模式），刚说的也写着什么时候；文件里图片的名字带着控制字符的，列出来的、填进框里的都洗过。
#[test]
fn an_entry_without_a_file_has_its_time_and_a_picture_a_clean_name() {
    let _back = opt::Back;
    let mut app = with_history("hist-no-file", Vec::new());
    "没有文件的😀".chars().for_each(|c| press(&mut app, Key::Char(c), 0));
    app.input.take().unwrap();
    list(&mut app);
    assert_eq!(rows(&mut app)[..2], ["历史 1 条", "❯ 刚才 没有文件的😀"]);
    let path = fsx::test_dir("hist-name").join("history.jsonl");
    std::fs::write(&path, r#"{"text":"看[图\u001b[31m片\u0007 1]😀","blocks":[{"start":3,"end":19,"text":"[图片 1]","image":true,"name":"图片 1","path":"/没有/图.png"}]}"#).unwrap();
    let mut app = with_history("hist-name-app", Vec::new());
    app.input.path = Some(path);
    list(&mut app);
    assert_eq!(rows(&mut app)[..3], ["历史 1 条", "❯ 看[图片 1]😀", "看[图片 1]😀"]);
    press(&mut app, Key::Enter, 0);
    assert_eq!(app.input.seen(), "看[图片 1]😀|");
}

/// 列表开着、框里有没写完的草稿：带着修饰键的 `Enter` 也是选中，不会把草稿发出去；没有可选的什么都不做。配给别的动作的照配置。
#[test]
fn enter_with_a_modifier_never_sends_the_draft_under_the_list() {
    let _back = opt::Back;
    for mode in [1, 0] {
        opt::MODE.set(mode);
        for mods in [0, CTRL, SHIFT, term::ALT] {
            for key in [Key::Enter, Key::Tab] {
                let mut app = with_history("hist-mods", ["旧的，结尾是中文", "新的😀"].map(String::from).to_vec());
                "草稿".chars().for_each(|c| press(&mut app, Key::Char(c), 0));
                list(&mut app);
                // 搜不到的。
                ['/', '无'].iter().for_each(|&c| press(&mut app, Key::Char(c), 0));
                press(&mut app, Key::Tab, mods);
                assert!(app.menu.as_ref().is_some_and(Menu::is_empty) && app.input.text() == "草稿", "{mods}");
                press(&mut app, Key::Back, 0);
                press(&mut app, Key::Back, 0);
                if mode == 1 {
                    press(&mut app, Key::Esc, 0);
                }
                press(&mut app, Key::Up, 0);
                press(&mut app, key, mods);
                assert!(app.menu.is_none() && app.input.text() == "旧的，结尾是中文", "{mods}：{}", app.input.text());
                (0..2).for_each(|_| press(&mut app, Key::Down, 0));
                assert_eq!(app.input.text(), "草稿", "{mods}");
            }
        }
    }
    opt::MODE.set(1);
    assert_eq!(opt::config(&[("keys.newline", "ctrl+j"), ("keys.history", "alt+enter")]), []);
    let mut app = with_history("hist-mods-own", ["旧的", "新的"].map(String::from).to_vec());
    press(&mut app, Key::Enter, term::ALT);
    app.list_read();
    press(&mut app, Key::Enter, term::ALT);
    assert_eq!(rows(&mut app)[1], "❯ 旧的");
}

/// `/model` 后面跟着几行字的（贴进来的）：拿它们搜索，写在列表标题那一行里，换行当空格，不会原样印到终端。
#[test]
fn several_lines_after_slash_model_are_searched_as_one() {
    let _back = opt::Back;
    let mut app = with_history("model-lines", Vec::new());
    app.on_input(term::Input::Paste("/model 贴一\n贴二😀\n".into()));
    press(&mut app, Key::Enter, 0);
    assert_eq!(app.menu.as_ref().map(|m| (m.kind == Kind::Models, &*m.typed)), Some((true, "贴一 贴二😀")));
}

/// 按了 `Ctrl+R`、另一个线程还没读完：列表先不画，框里的字不变。读得慢的，不管写着什么提示，打了字就不等了，字进框里；Esc 也不等了，框里的
/// 字还在；滚轮不算。
#[test]
fn typing_while_the_history_is_slow_to_read_calls_it_off() {
    for how in 0..4 {
        let mut app = with_history("hist-slow", vec!["说过的😀".into()]);
        press(&mut app, Key::Char('写'), 0);
        press(&mut app, Key::Char('r'), CTRL);
        assert!(app.menu.is_none() && app.patience() > 0);
        app.say(if how % 2 == 0 { tx::LOADING_HISTORY } else { tx::NO_COMPACT }.get(), false);
        std::thread::sleep(std::time::Duration::from_millis(app.patience()));
        assert_eq!(app.patience(), 0);
        let i = match how {
            0 => term::Input::Key(Key::Char('字'), 0),
            1 => term::Input::Paste("字".into()),
            2 => term::Input::Key(Key::Esc, 0),
            _ => term::Input::Wheel(1),
        };
        assert_eq!(app.leave(&i), how == 2);
        if how != 2 {
            app.on_input(i);
        }
        app.list_read();
        assert_eq!((app.input.text(), app.menu.is_some()), (if how < 2 { "写字" } else { "写" }, how == 3), "{how}");
    }
}

/// 输入历史还没有读进内存就按了 `Ctrl+R`（还没有去读的，正在读、读得比列表慢的）：两样都读好了列表才出来；选中的那一条和一下一下按 ↑ 翻到的
/// 一样，按 ↓ 往新的翻，最后是没发的草稿，按 ↑ 往更早的翻。
#[test]
fn a_list_opened_before_the_history_is_in_memory_picks_its_place() {
    for slow in [false, true] {
        let mut app = with_history("hist-early", Vec::new());
        let path = fsx::test_dir("hist-early-file").join("history.jsonl");
        std::fs::write(&path, ["最早的", "早些的😀", "晚些的", "最近的，结尾是中文"].map(|s| format!("{{\"text\":\"{s}\"}}\n")).concat()).unwrap();
        app.input = Input { path: Some(path.clone()), loaded: slow, coming: slow.then(Arc::default), bangs: true, ..Input::default() };
        press(&mut app, Key::Char('写'), 0);
        press(&mut app, Key::Char('r'), CTRL);
        let mut early = false;
        if slow {
            early = app.list_alone();
            *app.input.coming.as_ref().unwrap().lock().unwrap() = Some(read_history(&path, hist_bytes(), entry_bytes()));
        }
        app.list_read();
        // 主循环闲下来就去读，读好了就收。
        app.input.load_history();
        while app.input.coming.is_some() {
            app.input.land();
        }
        (0..2).for_each(|_| press(&mut app, Key::Up, 0));
        press(&mut app, Key::Enter, 0);
        assert_eq!((app.input.text(), app.menu.is_none()), ("早些的😀", true), "{slow}");
        for (key, want) in
            [(Key::Down, "晚些的"), (Key::Up, "早些的😀"), (Key::Up, "最早的"), (Key::Down, "早些的😀"), (Key::Down, "晚些的"), (Key::Down, "最近的，结尾是中文"), (Key::Down, "写")]
        {
            press(&mut app, key, 0);
            assert_eq!(app.input.text(), want, "{slow}");
        }
        assert!(!early, "历史还没有读好，列表就打开了");
    }
}

/// 等历史读好，交回内存里的几条，老的在前。
fn landed(app: &mut App) -> Vec<String> {
    while app.input.loading() {
        app.input.land();
    }
    app.input.past().0.iter().map(|h| super::shown(h).replace(CHIP, "")).collect()
}

/// 「共享输入历史」关着：翻的、列的只有看着的会话里输入过的，在文件里隔着多少别人的都找得到，没有记会话的旧行不算；换会话、改回来当场就换。
/// 还没写进文件就换走的一句，换回来还在，不重。
#[test]
fn a_history_of_its_own_has_only_what_was_entered_in_that_session() {
    let _back = opt::Back;
    let path = fsx::test_dir("hist-own-file").join("history.jsonl");
    let mut app = with_history("hist-own", Vec::new());
    let [(a, one), (b, two)] = [(); 2].map(|()| app.watch(None));
    let ids = [one, two];
    let row = |sid: &str, text: &str, more: &str| format!("{{\"at\":{},\"session\":\"{sid}\",\"text\":{text:?}{more}}}\n", fmt::now_ms() - 60_000);
    let block = format!(",\"blocks\":[{{\"start\":4,\"end\":22,\"text\":{:?}}}]", "贴的\n".repeat(11) + "完😀");
    let far = (0..200).map(|i| row("别的", &format!("第 {i} 句{}😀", "长".repeat(600)), "")).collect::<String>();
    let file = [
        "{\"text\":\"以前的，没有记会话\"}\n".into(),
        row(&ids[0], "甲的头一句😀", ""),
        row(&ids[1], "乙的一句，结尾是中文", ""),
        far.clone(),
        // 上一条只写进去半截；话里写着别的会话。
        format!("{{\"at\":1,\"session\":\"{}\",\"text\":\"半截", ids[1]),
        row(&ids[0], &format!("\"session\":\"{}\"，甲的", ids[1]), ""),
        row(&ids[0], "看 [已粘贴 12 行]😀", &block),
        row("别的", "最近的一句", ""),
    ];
    std::fs::write(&path, file.concat()).unwrap();
    app.input = Input { path: Some(path.clone()), bangs: true, ..Input::default() };
    let quoted = format!("\"session\":\"{}\"，甲的", ids[1]);
    let mine = ["甲的头一句😀", &quoted, "看 [已粘贴 12 行]😀"];
    // 开着：和以前一样，读末尾的一块。
    app.watch(Some(a));
    app.input.load_history();
    let all = landed(&mut app);
    assert!(all.len() > 3 && all[all.len() - 3..] == [&quoted, mine[2], "最近的一句"] && !all.iter().any(|h| h == mine[0]), "{:?}", all.len());
    opt::SHARED.set(0);
    app.watch(Some(a));
    assert_eq!(landed(&mut app), mine);
    list(&mut app);
    let listed = rows(&mut app);
    assert_eq!(listed[0], "历史 3 条", "{listed:?}");
    press(&mut app, Key::Up, 0);
    press(&mut app, Key::Up, 0);
    press(&mut app, Key::Enter, 0);
    assert_eq!(app.input.text(), mine[0]);
    // 翻着的时候换会话：框里的留着，没发的草稿翻得回来，翻不到甲的。
    press(&mut app, Key::Down, 0);
    press(&mut app, Key::Char('改'), 0);
    app.input.set(Draft::default());
    press(&mut app, Key::Char('写'), 0);
    list(&mut app);
    press(&mut app, Key::Enter, 0);
    assert_eq!(app.input.seen(), "看 [已粘贴 12 行]😀|");
    app.watch(Some(b));
    assert_eq!((landed(&mut app), app.input.seen().as_str()), (vec!["乙的一句，结尾是中文".to_string()], "看 [已粘贴 12 行]😀|"));
    app.input.clear();
    let mut seen = Vec::new();
    for _ in 0..4 {
        press(&mut app, Key::Up, 0);
        seen.push(app.input.seen());
    }
    assert!(seen.iter().any(|s| s == "写|") && seen[3] == "乙的一句，结尾是中文|", "{seen:?}");
    // 正在读的时候说的，还没写就换走：换回来在，只有一条。
    let just = ["甲刚说的一😀", "甲刚说的二😀", "甲刚说的三😀"];
    for said in just {
        app.watch(Some(a));
        app.input.set(Draft::default());
        app.input.insert(said);
        app.input.take_in(&ids[0]).unwrap();
        app.watch(Some(b));
        assert_eq!(landed(&mut app), ["乙的一句，结尾是中文"]);
    }
    app.watch(Some(a));
    assert_eq!(landed(&mut app), [&mine[..], &just].concat());
    // 硬盘停着的时候说的：翻的、列的都等它写进文件了才读，不会少了它。
    let stuck = crate::base::disk::tests::stall();
    app.input.set(Draft::default());
    app.input.insert("甲在硬盘停着时说的😀");
    app.input.take_in(&ids[0]).unwrap();
    app.watch(Some(b));
    app.watch(Some(a));
    press(&mut app, Key::Char('r'), CTRL);
    std::thread::sleep(std::time::Duration::from_millis(200));
    app.input.land();
    assert!(app.input.loading(), "还没有写完就读了：{:?}", app.input.past().0);
    drop(stuck);
    assert_eq!(landed(&mut app), [&mine[..], &just, &["甲在硬盘停着时说的😀"]].concat());
    app.list_read();
    assert_eq!(rows(&mut app)[0], "历史 7 条");
    press(&mut app, Key::Esc, 0);
    // 没有说过话的会话里什么都没有。
    app.watch(None);
    assert!(landed(&mut app).is_empty());
    list(&mut app);
    assert!(app.menu.is_none());
    // 改回来：都在。开着的列表是换以前的，关掉。
    app.watch(Some(a));
    landed(&mut app);
    list(&mut app);
    assert!(app.menu.is_some());
    opt::SHARED.set(1);
    app.watch(Some(a));
    assert!(app.menu.is_none());
    let back = landed(&mut app);
    assert_eq!(back[back.len() - 5..], ["最近的一句", just[0], just[1], just[2], "甲在硬盘停着时说的😀"]);
    // 不留在内存里的不读。
    opt::SHARED.set(0);
    opt::HISTORY_KB.set(0);
    app.watch(Some(b));
    assert!(!app.input.loading() && landed(&mut app).is_empty());
}

/// 应急模式没有文件：别的会话说的先放在一边，换回去、改回来都还在。
#[test]
fn without_a_file_each_session_still_has_its_own_history() {
    let _back = opt::Back;
    let mut app = with_history("hist-own-rescue", Vec::new());
    let [a, b] = [(); 2].map(|()| app.watch(None).0);
    opt::SHARED.set(0);
    for (sid, said) in [(a, "甲一😀"), (b, "乙一"), (a, "!ls 甲二")] {
        let (_, id) = app.watch(Some(sid));
        app.input.insert(said);
        app.input.take_in(&id).unwrap();
    }
    assert_eq!(landed(&mut app), ["甲一😀", "!ls 甲二"]);
    app.watch(Some(b));
    assert_eq!(landed(&mut app), ["乙一"]);
    opt::SHARED.set(1);
    app.watch(Some(b));
    assert_eq!(landed(&mut app).len(), 3);
}

/// 「共享输入历史」关着，正翻着甲的历史就换到乙：框里还是甲的那一条，这时按 ↑ 接着翻的是乙的，再按 ↓ 回得到换以前框里的。
#[test]
fn the_history_of_the_new_session_is_browsed_right_after_switching() {
    let _back = opt::Back;
    let path = fsx::test_dir("hist-own-up").join("history.jsonl");
    let mut app = with_history("hist-own-up-s", Vec::new());
    let [(a, one), (b, two)] = [(); 2].map(|()| app.watch(None));
    std::fs::write(&path, format!("{{\"at\":1,\"session\":\"{one}\",\"text\":\"甲的话\"}}\n{{\"at\":1,\"session\":\"{two}\",\"text\":\"乙的话😀\"}}\n")).unwrap();
    app.input = Input { path: Some(path), bangs: true, ..Input::default() };
    opt::SHARED.set(0);
    app.watch(Some(a));
    landed(&mut app);
    press(&mut app, Key::Up, 0);
    assert_eq!(app.input.seen(), "甲的话|");
    app.watch(Some(b));
    landed(&mut app);
    for (key, want) in [(Key::Up, "乙的话😀|"), (Key::Down, "甲的话|")] {
        press(&mut app, key, 0);
        assert_eq!(app.input.seen(), want);
    }
}

/// 贴过长的字、图片的几条：列的是块上写的字，数的是这些字的行数；同样的话发几次只列最近的一次，贴的不一样的各列各的。选了还是块。
#[test]
fn what_was_pasted_is_listed_by_its_label() {
    let mut app = with_history("hist-blocks", Vec::new());
    let say = |app: &mut App, n: usize| {
        app.input.insert("看\n这里");
        app.input.paste("报错的一行\n".repeat(n) + "完😀");
        assert!(app.input.take().is_some());
        std::thread::sleep(std::time::Duration::from_millis(2));
    };
    for n in [12, 20, 12, 12] {
        say(&mut app, n);
    }
    list(&mut app);
    // 没有文件的，什么时候说的在内存里记着。
    assert_eq!(rows(&mut app)[..5], ["历史 2 条", "刚才 看 · +1 行", "❯ 刚才 看 · +1 行", "看", "这里[已粘贴 13 行]"]);
    press(&mut app, Key::Enter, 0);
    assert_eq!(app.input.seen(), "看\n这里[已粘贴 13 行]|");
    let said = app.input.take().unwrap();
    assert_eq!((said.text, said.pasted.len()), ("看\n这里".to_owned() + &"报错的一行\n".repeat(12) + "完😀", 1));
}

/// 历史留得多的时候（配置里能改到 4 MB）：只列最近的一千条，去掉重复的；很快。
#[test]
fn tens_of_thousands_of_entries_are_listed_once_each() {
    let hist: Vec<String> = (0..40_000).map(|i| format!("第 {} 句，结尾是表情😀", i * 7919 % 701)).collect();
    let mut app = with_history("hist-many", hist);
    let at = std::time::Instant::now();
    list(&mut app);
    let took = at.elapsed();
    let m = app.menu.as_mut().unwrap();
    assert_eq!(m.len(), 701);
    for n in 1..=701 {
        assert_eq!(m.key(), n.to_string());
        m.step(false);
    }
    assert!(took.as_secs() < 2, "{took:?}");
}

/// 只有 `/new` 和一个空格后面，`Tab` 才补全预设的名称：先换了行再写的话、`!` 后面要运行的命令，一个字都不添。
#[test]
fn a_preset_is_completed_only_right_after_the_command() {
    let _back = opt::Back;
    for (typed, want) in [("/new ", "/new 全部功能"), ("/new\n😀 ", "/new\n😀 "), ("/new\n ", "/new\n "), ("!/new ", "!/new ")] {
        let mut app = with_history("new-tab", Vec::new());
        for c in typed.chars() {
            let (key, mods) = if c == '\n' { (Key::Enter, SHIFT) } else { (Key::Char(c), 0) };
            press(&mut app, key, mods);
        }
        press(&mut app, Key::Tab, 0);
        assert_eq!(flat(&read(&app.input.d)), want, "{typed:?}");
    }
}

#[test]
fn nothing_typed_is_lost_in_any_order_of_events() {
    let _back = opt::Back;
    let given = std::env::var(own!("TEST_SEED")).ok().map(|s| s.parse::<u64>().unwrap());
    let mut met = [0; 14];
    let dir = fsx::test_dir("input-order");
    let mut core = Core::at(dir.clone(), String::new());
    let sid = core.new_session(&dir).unwrap();
    let mut app = App::new(core, Loop::new(), Term::none(), sid, &dir);
    // 末两颗碰得到：`/compact` 后面带着图，按发送；`/new` 后面补全预设的名称。
    for first in given.map_or((0..40).chain([659003197919, 485]).collect::<Vec<_>>(), |s| vec![s]) {
        let mut seed = first;
        let mut rnd = move |n: usize| {
            seed = seed.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
            (seed >> 33) as usize % n
        };
        for _ in 0..100 {
            let hist: Vec<String> = (0..rnd(4)).map(|_| ["旧的一句，结尾是中文", "/undo", "两行的\n旧话😀", "/copy"][rnd(4)].to_owned()).collect();
            (app.input, app.menu) = (Input { loaded: true, hist: hist.clone(), bangs: true, ..Input::default() }, None);
            app.geo = Geo::of(20 + rnd(40) as u16, 24);
            let w = app.geo.text_w;
            let mut m = Pile { at: hist.len(), hist: hist.iter().map(|h| sheet(h)).collect(), ..Pile::default() };
            opt::CLEARED.set([3, 3, 2, 5][rnd(4)]);
            let mut did = format!("种子 {first}：");
            for step in 0..60 {
                let mut op = rnd(33);
                // 等着剪贴板的话不发，这里先等它读到。
                if matches!(op, 24 | 25) && app.input.held() {
                    op = 29;
                }
                did += &format!("{op} ");
                let picked = shown(&app);
                match op {
                    0..5 => write(&mut app, &mut m, ["字", "😀", "/", " ", "o", "!"][rnd(6)]),
                    5 | 6 => write(&mut app, &mut m, ["/home/a", "/co", "/undo", "!字"][rnd(4)]),
                    7 => {
                        press(&mut app, Key::Enter, SHIFT);
                        m.typed(vec![T::C('\n')]);
                    }
                    8 | 9 => {
                        press(&mut app, Key::Back, 0);
                        m.back();
                    }
                    10 => {
                        press(&mut app, Key::Left, 0);
                        (m.cur, m.picked) = (if m.picked { 0 } else { m.cur.saturating_sub(1) }, false);
                    }
                    11 | 12 => {
                        // 选着的只复制。
                        press(&mut app, Key::Char('c'), CTRL);
                        if !m.picked {
                            m.clear();
                        }
                    }
                    13..19 => {
                        let up = op < 17;
                        app.input.layout(w);
                        // 不在头一行、末一行时只在行间走，字不变。
                        let inside = if up { app.input.row() > 0 } else { app.input.row() + 1 < app.input.rows.len() };
                        let slash = m.here().first() == Some(&T::C('/'));
                        press(&mut app, if up { Key::Up } else { Key::Down }, 0);
                        if picked.is_some() {
                            met[3] += 1;
                        } else if inside {
                            (m.cur, m.picked) = (app.input.d.text[..app.input.cur].chars().count(), false);
                        } else if m.turn(up) {
                            // 没有看得见的列表，就一定翻；翻到的是命令也不弹。
                            assert_eq!(shown(&app), None, "翻到的弹了列表，做过的：{did}");
                            met[4] += slash as usize;
                        }
                    }
                    19 => {
                        press(&mut app, Key::Char('s'), CTRL);
                        m.swap();
                    }
                    20 => {
                        let long = format!("贴{step}😀\n").repeat(11) + "结尾是中文";
                        app.on_input(term::Input::Paste(long.clone()));
                        m.typed(vec![T::P(long)]);
                    }
                    21 => {
                        app.on_input(term::Input::Paste("短贴😀".into()));
                        m.typed(sheet("短贴😀"));
                    }
                    22 => {
                        // 有列表就关掉它；是命令、还一个字都没有的，变回话。
                        press(&mut app, Key::Esc, 0);
                        assert_eq!(shown(&app), None, "{did}");
                        m.picked = false;
                        if blank(m.here()) {
                            m.plain();
                        }
                    }
                    23 => {
                        press(&mut app, Key::Tab, 0);
                        m.picked = false;
                        if let Some(name) = picked {
                            m.replace(&name);
                        } else if let Some(typed) = flat(m.here()).strip_prefix("/new ") {
                            // 补全预设的名称：自带的两张没有共同的开头，正好是一张的换成另一张。
                            let all = ["全部功能", "无功能"];
                            let at = all.iter().position(|n| *n == typed).map(|i| 1 - i).or(all.iter().position(|n| n.starts_with(typed)));
                            if let Some(i) = at {
                                m.replace(&["new ", all[i]].concat());
                                met[11] += 1;
                            }
                        }
                    }
                    24 | 25 => {
                        let text = flat(m.here());
                        let name = picked.clone().or_else(|| menu::asked(&text, false).map(str::to_owned));
                        match name.as_deref() {
                            // 这两个后面的字交给模型，图带不过去：说一声，命令和图都留在框里。
                            Some("compact" | "loop") if m.here().iter().any(|t| matches!(t, T::P(p) if p.starts_with("\u{1}[图片 "))) => {
                                press(&mut app, Key::Enter, 0);
                                met[8] += 1;
                            }
                            // 没有打全的 `/loop` 只补全，等人往后写。
                            Some("loop") if picked.is_some() && text != "/loop" => {
                                press(&mut app, Key::Enter, 0);
                                m.replace("loop ");
                            }
                            // 真的会去开配置器、建会话、开循环、写文件。
                            Some("config" | "new" | "loop" | "export") => continue,
                            Some(name) => {
                                if picked.is_some() {
                                    m.replace(name);
                                }
                                press(&mut app, Key::Enter, 0);
                                m.send();
                                // 换成选模型、选强度、选预设的列表，会话的状态，命令和按键：框里空了，Esc 关掉它。
                                if matches!(name, "model" | "effort" | "preset" | "status" | "help") {
                                    assert!(app.menu.as_ref().is_some_and(|m| matches!(m.kind, Kind::Models | Kind::Efforts | Kind::Presets | Kind::Status | Kind::Help)), "{did}");
                                    // `/model` 后面还有别的字的，列表拿它搜索：头一下 Esc 清掉搜索，再按一下才关掉。
                                    let finding = app.menu.as_ref().is_some_and(|m| m.kind == Kind::Models && !m.typed.is_empty());
                                    (0..1 + finding as usize).for_each(|_| press(&mut app, Key::Esc, 0));
                                }
                            }
                            // 平常的话会真的发出去：只从框里取走。
                            None => assert_eq!(app.input.take().map(|s| [if s.bang { "!" } else { "" }, &s.text].concat()), m.send(), "{did}"),
                        }
                    }
                    26 => {
                        // 清空，执行 `/undo`，原话放回来选着。
                        if core::mem::take(&mut m.picked) {
                            press(&mut app, Key::Esc, 0);
                        }
                        press(&mut app, Key::Char('c'), CTRL);
                        m.clear();
                        if m.bang() > 0 {
                            press(&mut app, Key::Esc, 0);
                            m.plain();
                        }
                        write(&mut app, &mut m, "/undo");
                        press(&mut app, Key::Enter, 0);
                        m.send();
                        let body = format!("原话{step}😀\n").repeat(11);
                        app.put_back(vec![Said { text: format!("看：{body}结尾是中文"), pasted: vec![(6, 6 + body.len(), 0)], ..Said::default() }]);
                        app.input.pick();
                        m.typed([sheet("看："), vec![T::P(body)], sheet("结尾是中文")].concat());
                        (m.picked, m.whole) = (true, true);
                    }
                    27 => {
                        // `Ctrl+R` 选一条，和一下一下按 ↑ 翻到它一样；关掉的什么都没变。
                        list(&mut app);
                        if m.hist.is_empty() {
                            assert_eq!(shown(&app), picked, "{did}");
                            continue;
                        }
                        (0..rnd(4)).for_each(|_| press(&mut app, [Key::Up, Key::Char('k')][rnd(2)], 0));
                        let list = app.menu.as_ref().unwrap();
                        assert!(list.kind == Kind::History, "{did}");
                        // 键是从新的数第几条。
                        let i = m.hist.len() - list.key().parse::<usize>().unwrap();
                        if rnd(4) == 0 {
                            press(&mut app, Key::Esc, 0);
                        } else {
                            press(&mut app, [Key::Enter, Key::Tab][rnd(2)], 0);
                            while m.at < m.top() {
                                m.turn(false);
                            }
                            m.whole = true;
                            while m.at > i {
                                m.turn(true);
                            }
                            m.whole = false;
                            met[5] += 1;
                        }
                        assert_eq!(shown(&app), None, "{did}");
                    }
                    29 | 30 if !app.input.held() => {
                        // 别处还等着的那一块不要了。
                        app.input.fill(Vec::new());
                        app.input.hold("", false);
                        app.refresh_menu();
                        m.land(Vec::new());
                        m.typed(vec![T::P(HELD.into())]);
                    }
                    29.. if app.input.holds() => {
                        // 读到了几样，或者一样都没有。
                        let long = format!("读到{step}😀\n").repeat(11);
                        let item = |k: usize| format!("{{\"name\":\"图片 {k}\",\"path\":\"/甲\"}}");
                        let all = [("", "短的😀"), ("", &long), ("图片 7", ",\"path\":\"/甲\"}"), ("图片 8", ",\"path\":\"/甲\"}")];
                        let new = [sheet("短的😀"), vec![T::P(long.clone())], vec![T::P(format!("\u{1}[图片 7]\u{1}{}", item(7)))], vec![T::P(format!("\u{1}[图片 8]\u{1}{}", item(8)))]];
                        let from = rnd(4);
                        let some = from..from + rnd(5 - from);
                        met[6 + app.input.held() as usize] += !some.is_empty() as usize;
                        app.input.fill(all[some.clone()].iter().map(|s| (s.0.into(), s.1.into())).collect());
                        app.refresh_menu();
                        m.land(new[some].join(&T::C(' ')));
                    }
                    _ => {
                        // 没送出去的几条退回来：放在已有的字前面的，另外收着的。
                        let all: Vec<&str> = (0..1 + rnd(4)).map(|_| ["退回的😀", "退回的😀", "又一句", "!ls😀", "/loop 5m 看看"][rnd(5)]).collect();
                        let said = |s: &&str| Said { text: s.trim_start_matches('!').into(), bang: s.starts_with('!'), ..Said::default() };
                        did += &format!("{all:?} ");
                        app.put_back(all.iter().map(said).collect());
                        let kept = m.regain(&all);
                        met[12] += (kept > 0) as usize;
                        met[13] += (kept > opt::CLEARED.get() as usize) as usize;
                    }
                }
                m.same(&app.input, &did);
                let fits = listed(&flat(m.here()));
                assert!(shown(&app).is_none() || fits, "列表和框里的字对不上，做过的：{did}");
                assert!(shown(&app).is_some() || !fits || !matches!(op, 0..7), "打了字没有弹，做过的：{did}");
            }
            (0..5).for_each(|k| met[[0, 1, 2, 9, 10][k]] += m.met[k]);
        }
    }
    // 换种子跑的一次只有一个种子，不一定每种都碰得到。
    assert!(given.is_some() || met.iter().all(|&n| n > 0), "有一种情形没有碰到：{met:?}");
}
