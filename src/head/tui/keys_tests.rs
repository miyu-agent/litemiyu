//! `keys.rs` 的测试。属于 head 层。

use super::super::opt::Back;
use super::super::{term, tx};
use super::*;
use crate::base::keys::each;

/// 表里管按键的几项：第几项、记号。
fn items() -> impl Iterator<Item = (usize, u8)> {
    (0..COUNT).filter_map(|i| if let Kind::Key(f) = TABLE.spec[i].0 { Some((i, f)) } else { None })
}

const NAMED: [Key; 13] = [Key::Enter, Key::Tab, Key::Back, Key::Del, Key::Esc, Key::Up, Key::Down, Key::Left, Key::Right, Key::Home, Key::End, Key::PgUp, Key::PgDn];

fn id(i: usize) -> &'static str {
    super::id(i).strip_prefix("keys.").unwrap()
}

/// 这个按键在这一组里是哪个动作；没有就是空的。
fn does_in(group: u8, key: Key, mods: u8) -> &'static str {
    act(key, mods, group).map_or("", |o| id(o as usize))
}

/// 这个按键在平时、在正在收打的字的列表里各是哪个动作。
fn does(key: Key, mods: u8) -> [&'static str; 2] {
    [0, LIST | TYPING].map(|g| does_in(g, key, mods))
}

/// 照配置文件读几行，键名不写 `keys.`；交回没有收下的几处。
fn config(lines: &[(&str, &str)]) -> Vec<Bad> {
    let lines: Vec<_> = lines.iter().map(|(key, val)| (format!("keys.{key}"), *val)).collect();
    super::super::opt::config(&lines.iter().map(|(key, val)| (key.as_str(), *val)).collect::<Vec<_>>())
}

/// `term.rs` 的键和 `base/keys.rs` 的名字是同一个先后。
#[test]
fn every_named_key_has_its_own_name() {
    let mut said = String::new();
    for key in NAMED {
        name(one(0, key.code()), &mut said);
        said.push(' ');
    }
    assert_eq!(said, "Enter Tab Backspace Delete Esc Up Down Left Right Home End PgUp PgDn ");
}

fn same(line: u32, key: &str, other: &str) -> Bad {
    Bad { line, key: format!("keys.{key}"), why: Why::Same(items().find(|x| id(x.0) == other).unwrap().0 as u32) }
}

/// 没有配置时，每个按键做的事和做成配置项以前一样：`was` 是那时 `app.rs`、`input.rs` 里的几个 `match`。
#[test]
fn without_a_config_every_key_does_what_it_always_did() {
    let was = |key: Key, mods: u8| match (key, mods) {
        (Key::Char('c'), CTRL) => "clear",
        (Key::Char('d'), CTRL) => "quit",
        (Key::Char('l'), CTRL) => "redraw",
        // 后来加的。
        (Key::Char('r'), CTRL) => "history",
        (Key::Char('z'), CTRL) => "suspend",
        (Key::Char('v'), CTRL | ALT) => "paste",
        (Key::PgUp, _) => "page_up",
        (Key::PgDn, _) => "page_down",
        (Key::End, CTRL) => "bottom",
        (Key::Enter, 1..) if mods != CTRL => "newline",
        (Key::Char('j'), m) if m & CTRL != 0 => "newline",
        (Key::Char('a'), m) if m & CTRL != 0 => "text_start",
        (Key::Char('w'), m) if m & CTRL != 0 => "delete_word",
        (Key::Back, m) if m & (CTRL | ALT) != 0 => "delete_word",
        (Key::Char('s'), m) if m & CTRL != 0 => "stash",
        (Key::Char('g'), CTRL) => "editor",
        (Key::Left, m) if m & CTRL != 0 => "word_left",
        (Key::Right, m) if m & CTRL != 0 => "word_right",
        (Key::Char('e'), m) if m & CTRL != 0 => "text_end",
        (Key::Up, SHIFT) => "effort_up",
        (Key::Down, SHIFT) => "effort_down",
        _ => "",
    };
    let chars = (' '..='~').chain("é中😀\u{fffc}".chars()).filter(|c| !c.is_ascii_uppercase()).map(Key::Char);
    for key in chars.chain(NAMED) {
        for mods in 0..8 {
            let list = match (key, mods) {
                (Key::Char('k'), CTRL) => "list_up",
                (Key::Char('j'), CTRL) => "list_down",
                (Key::Char('s'), CTRL) => "list_session_only",
                // 必需的两个在列表里也认得出来，列表自己不管它们。
                (Key::Char('c'), CTRL) => "clear",
                (Key::Char('d'), CTRL) => "quit",
                _ => "",
            };
            let panel = match (key, mods) {
                (Key::Char('k'), 0 | CTRL) => "background_up",
                (Key::Char('j'), 0 | CTRL) => "background_down",
                (Key::Char('x'), 0) => "background_stop",
                _ if list.starts_with("list") => "",
                _ => list,
            };
            assert_eq!(does(key, mods), [was(key, mods), list], "{key:?} {mods}");
            // 不收打的字的列表多认几个单独的字，别的一样。
            let bare = match (key, mods) {
                (Key::Char('k'), 0) => "list_up",
                (Key::Char('j'), 0) => "list_down",
                (Key::Char('s'), 0) => "list_session_only",
                (Key::Char('/'), 0) => "list_search",
                _ => list,
            };
            assert_eq!(does_in(LIST, key, mods), bare, "{key:?} {mods}");
            assert_eq!(does_in(PANEL, key, mods), panel, "{key:?} {mods}");
        }
    }
}

/// 默认值自己不撞（查重靠它停下来），写成配置也收得下。
#[test]
fn the_defaults_do_not_clash_and_can_be_written() {
    // 另抄的一份记号和表里的一样，表里没有落在外面的。
    assert!((0..COUNT).filter_map(|i| Some((i, marks(i)?))).eq(items()));
    let _back = Back;
    assert!(Lines::default().clash().is_none());
    let mut lines = Vec::new();
    for (i, _) in items() {
        let mut val = String::new();
        for k in each(TABLE.spec[i].1) {
            name(k, &mut val);
            val.push(' ');
        }
        lines.push((id(i), val));
    }
    let lines: Vec<_> = lines.iter().map(|x| (x.0, x.1.as_str())).collect();
    assert_eq!((lines.len(), config(&lines)), (26, vec![]));
    assert!(items().all(|(i, _)| now(i) == TABLE.spec[i].1));
}

#[test]
fn a_configured_key_replaces_the_default_ones_and_wins_over_a_loose_match() {
    let _back = Back;
    assert_eq!(does(Key::Left, CTRL | SHIFT), ["word_left", ""]);
    // 写在后面的 word_left 多按一个 Shift 也算，但是正好配了的那一项优先，不管哪一项在表的前面。
    assert_eq!(config(&[("stash", "ctrl+shift+left"), ("redraw", "ctrl+x F")]).len(), 1);
    assert_eq!(does(Key::Left, CTRL | SHIFT), ["stash", ""]);
    assert_eq!(does(Key::Left, CTRL), ["word_left", ""]);
    assert_eq!(does(Key::Left, CTRL | ALT), ["word_left", ""]);
    assert_eq!(does(Key::Char('s'), CTRL), ["", "list_session_only"]);
    assert_eq!(does(Key::Char('l'), CTRL), ["redraw", ""]);
    // 清屏这几项要正好按对，多按一个不算。
    assert_eq!(config(&[("page_up", "ctrl+up alt+b"), ("redraw", "ctrl+pgup")]), []);
    assert_eq!([does(Key::PgUp, CTRL), does(Key::PgUp, CTRL | SHIFT), does(Key::PgUp, 0)], [["redraw", ""], ["", ""], ["", ""]]);
    assert_eq!([does(Key::Up, CTRL | ALT), does(Key::Char('b'), ALT), does(Key::Char('b'), CTRL)], [["page_up", ""], ["page_up", ""], ["", ""]]);
    // 没有 kitty 协议的终端把 Alt+Shift+X 送成 Alt 和大写的 X；打一个大写的字还是打字。
    assert_eq!(config(&[("bottom", "alt+shift+x")]), []);
    assert_eq!([does(Key::Char('X'), ALT), does(Key::Char('x'), ALT | SHIFT), does(Key::Char('X'), 0), does(Key::Char('x'), ALT)], [["bottom", ""], ["bottom", ""], ["", ""], ["", ""]]);
}

#[test]
fn two_actions_on_one_key_fall_back_until_nothing_clashes() {
    let _back = Back;
    // 写在后面的那一行不算，不管哪一项在表的前面。
    assert_eq!(config(&[("stash", "ctrl+x"), ("newline", "alt+n ctrl+x")]), [same(2, "newline", "stash")]);
    assert_eq!([does(Key::Char('x'), CTRL), does(Key::Char('n'), ALT), does(Key::Enter, SHIFT)], [["stash", ""], ["", ""], ["newline", ""]]);
    // 用了别人的默认键：别人没有写，所以是写的这一行不算。
    assert_eq!(config(&[("stash", "ctrl+l")]), [same(1, "stash", "redraw")]);
    assert_eq!([does(Key::Char('l'), CTRL), does(Key::Char('s'), CTRL)], [["redraw", ""], ["stash", "list_session_only"]]);
    // 对调不算撞。
    assert_eq!(config(&[("stash", "ctrl+l"), ("redraw", "ctrl+s")]), []);
    assert_eq!([does(Key::Char('l'), CTRL), does(Key::Char('s'), CTRL)], [["stash", ""], ["redraw", "list_session_only"]]);
    // 退回默认以后又撞上用了它的默认键的那一项：接着退。
    assert_eq!(
        config(&[("suspend", "ctrl+x"), ("bottom", "ctrl+l"), ("redraw", "ctrl+x"), ("stash", "ctrl+end")]),
        [same(3, "redraw", "suspend"), same(2, "bottom", "redraw"), same(4, "stash", "bottom")]
    );
    assert_eq!([does(Key::Char('x'), CTRL), does(Key::Char('l'), CTRL), does(Key::End, CTRL), does(Key::Char('s'), CTRL)], [["suspend", ""], ["redraw", ""], ["bottom", ""], ["stash", "list_session_only"]]);
    // 照抄默认值的一行不算改过：不算它的错，不管写在哪。
    assert_eq!(config(&[("stash", "ctrl+l"), ("redraw", "ctrl+l")]), [same(1, "stash", "redraw")]);
    // 列表里的两个另算一组，可以和平时的相同，互相不行，也不能盖住退出和清空。
    assert_eq!(config(&[("list_up", "ctrl+w"), ("list_down", "ctrl+l")]), []);
    assert_eq!(does(Key::Char('l'), CTRL), ["redraw", "list_down"]);
    assert_eq!(config(&[("list_up", "ctrl+j")]), [same(1, "list_up", "list_down")]);
    // 列表和面板里都用着它：说出其中一个。
    assert_eq!(config(&[("quit", "ctrl+k")]), [same(1, "quit", "background_up")]);
    assert_eq!(config(&[("list_up", "ctrl+c")]), [same(1, "list_up", "clear")]);
}

/// 后台面板自己一组：单独的字也能用，可以和平时的、列表里的相同；互相不行，也不能盖住退出和清空。别的组还是不能用单独的字。
#[test]
fn the_panel_has_its_own_keys_and_takes_plain_letters() {
    let _back = Back;
    let panel = |key, mods| does_in(PANEL, key, mods);
    assert_eq!(config(&[("background_stop", "D ctrl+l"), ("background_up", "ctrl+up p"), ("background_down", "pgdn")]), []);
    assert_eq!([panel(Key::Char('d'), 0), panel(Key::Char('l'), CTRL), panel(Key::Up, CTRL), panel(Key::Char('p'), 0), panel(Key::PgDn, 0)], ["background_stop", "background_stop", "background_up", "background_up", "background_down"]);
    // 换掉的默认键不再起作用；大写的是 Shift 加它，另算一个按键。
    assert_eq!([(Key::Char('x'), 0), (Key::Char('k'), 0), (Key::Char('k'), CTRL), (Key::Char('j'), 0), (Key::Char('D'), 0), (Key::Char('d'), SHIFT)].map(|(k, m)| panel(k, m)), [""; 6]);
    assert_eq!([does(Key::Char('d'), 0), does(Key::Char('l'), CTRL), does(Key::PgDn, 0), does(Key::Char('k'), CTRL)], [["", ""], ["redraw", ""], ["page_down", ""], ["", "list_up"]]);
    assert_eq!([steps(super::super::opt::JOB_DOWN, super::super::opt::JOB_UP), listed(super::super::opt::JOB_STOP)], ["PgDn/Ctrl+Up", "d"]);
    assert_eq!(config(&[("background_stop", "shift+x")]), []);
    assert_eq!([panel(Key::Char('X'), 0), panel(Key::Char('x'), SHIFT), panel(Key::Char('x'), 0)], ["background_stop", "background_stop", ""]);
    assert_eq!(config(&[("background_stop", "j")]), [same(1, "background_stop", "background_down")]);
    assert_eq!(config(&[("background_stop", "ctrl+c")]), [same(1, "background_stop", "clear")]);
    let fixed = |line, key: &str| Bad { line, key: format!("keys.{key}"), why: Why::Fixed };
    assert_eq!(config(&[("bottom", "k"), ("background_up", "enter"), ("suspend", "x")]), [fixed(1, "bottom"), fixed(2, "background_up"), fixed(3, "suspend")]);
}

/// 列表也能用单独的字；正在收打的字时它们是打的字。提示写的是这时按得出来的头一个。
#[test]
fn a_list_takes_plain_letters_unless_they_are_typed_into_the_search() {
    let _back = Back;
    let hint = || {
        use super::super::opt::*;
        [LIST_DOWN, LIST_UP, LIST_ONCE, LIST_FIND].map(listed).join(" ")
    };
    assert_eq!(hint(), "j k s /");
    super::super::opt::MODE.set(0);
    assert_eq!(hint(), "Ctrl+J Ctrl+K Ctrl+S /");
    // 换掉的照换掉的写；只剩单独的字的，照写。
    assert_eq!(config(&[("list_up", "u p alt+u"), ("list_down", "shift+d"), ("list_session_only", "alt+s x"), ("list_search", "f ctrl+f")]), []);
    assert_eq!(hint(), "Shift+D u Alt+S f");
    super::super::opt::MODE.set(0);
    assert_eq!(hint(), "Shift+D Alt+U Alt+S Ctrl+F");
    let both = |key, mods| [LIST, LIST | TYPING].map(|g| does_in(g, key, mods));
    assert_eq!([both(Key::Char('u'), 0), both(Key::Char('D'), 0), both(Key::Char('u'), ALT), both(Key::Char('f'), CTRL), both(Key::Char('k'), CTRL)], [["list_up", ""], ["list_down", ""], ["list_up"; 2], ["list_search"; 2], [""; 2]]);
    assert_eq!(config(&[("list_search", "j")]), [same(1, "list_search", "list_down")]);
    assert_eq!(config(&[("list_search", "ctrl+c")]), [same(1, "list_search", "clear")]);
}

/// 要按住 Shift 才打得出的符号：终端实际送来的字节，照文档的写法配了就管用，写成按不出来的样子要说。
#[test]
fn a_symbol_typed_with_shift_is_written_the_way_the_terminal_sends_it() {
    let _back = Back;
    let sent = |group, bytes: &[u8]| {
        let mut got = Vec::new();
        term::Decoder::default().feed(bytes, &mut |i| {
            let term::Input::Key(key, mods) = i else { panic!("不是按键") };
            got.push(does_in(group, key, mods));
        });
        got
    };
    // 面板里 Shift+1 送来的就是 `!`。
    assert_eq!(config(&[("background_stop", "!"), ("background_up", "?")]), []);
    assert_eq!(sent(PANEL, b"!?1/"), ["background_stop", "background_up", "", ""]);
    assert_eq!(config(&[("background_stop", "shift+1")]), [Bad { line: 1, key: "keys.background_stop".into(), why: Why::Shift }]);
    // 加了 Alt、Ctrl 的：开了 kitty 协议的送按下的那个键（1 是 49），没开的 Alt+Shift+1 送 `ESC !`。
    assert_eq!(config(&[("stash", "alt+shift+1 alt+!"), ("redraw", "ctrl+shift+1")]), []);
    assert_eq!(sent(0, b"\x1b[49;4u\x1b!\x1b[49;6u"), ["stash", "stash", "redraw"]);
}

/// `docs/配置.md` 里的例子照抄下来就能用，说的事也对。
#[test]
fn the_example_in_the_docs_works() {
    let _back = Back;
    let doc = include_str!("../../../docs/配置.md");
    let example = doc.split("```toml\n[keys]\n").nth(1).unwrap().split("```").next().unwrap();
    let lines: Vec<_> = example.lines().map(|l| l.split_once(" = ").unwrap()).map(|(k, v)| (k, v.trim_matches('"'))).collect();
    assert_eq!((lines.len(), config(&lines)), (6, vec![]));
    assert_eq!([does(Key::Char('q'), CTRL), does(Key::Char('d'), CTRL), does(Key::Char('y'), CTRL)], [["quit", "quit"], ["quit", "quit"], ["redraw", ""]]);
    assert_eq!([does(Key::Char('b'), ALT), does(Key::Char('f'), ALT), does(Key::Left, CTRL)], [["word_left", ""], ["word_right", ""], ["", ""]]);
    assert_eq!([does(Key::Char('k'), ALT), does(Key::Char('j'), ALT), does(Key::PgUp, 0), does(Key::PgDn, 0)], [["page_up", ""], ["page_down", ""], ["page_up", ""], ["page_down", ""]]);
    assert_eq!(told(tx::EXIT_HINT.get()), "按 Ctrl+Q 退出");
}

#[test]
fn a_clash_is_said_with_the_name_of_the_other_item() {
    let mut out = String::new();
    crate::head::line::bad_config(&same(14, "stash", "redraw"), &mut out);
    assert_eq!(out, "已忽略 config.toml 第 14 行：keys.stash 和 keys.redraw 的按键重复");
}

/// 随便写一批按键：读完以后同一组里没有两个动作用同一个按键，每个动作的每个按键都管用，退出和清空在什么终端里、在列表开着的时候都按得出来。
#[test]
fn any_config_leaves_every_action_reachable() {
    let _back = Back;
    let pool = [
        "ctrl+q", "ctrl+d", "ctrl+c", "ctrl+j", "ctrl+k", "ctrl+l", "ctrl+s", "ctrl+z", "ctrl+w", "ctrl+a", "ctrl+end", "ctrl+left", "ctrl+right", "ctrl+backspace", "alt+backspace",
        "shift+enter", "alt+enter", "shift+up", "shift+down", "pgup", "PgDn", "ctrl+shift+q", "alt+q", "ctrl+shift+left", "ctrl+i", "x", "enter", "ctrl+", "中文😀",
    ];
    let mut seed = 71u64;
    let mut rand = |n: usize| {
        seed = seed.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
        (seed >> 33) as usize % n
    };
    let ids: Vec<usize> = items().map(|x| x.0).collect();
    let (mut clashes, mut longest) = (0, 0);
    for round in 0..4000 {
        let lines: Vec<(&str, String)> = (0..rand(24)).map(|_| (id(ids[rand(ids.len())]), (0..1 + rand(3)).map(|_| pool[rand(pool.len())]).collect::<Vec<_>>().join(" "))).collect();
        let lines: Vec<_> = lines.iter().map(|x| (x.0, x.1.as_str())).collect();
        let bad = config(&lines);
        let fell: Vec<&Bad> = bad.iter().filter(|b| matches!(b.why, Why::Same(_))).collect();
        // 说了不算的，那一行真的写着它，而且现在是默认值；一项最多说一次。
        for b in &fell {
            assert_eq!(format!("keys.{}", lines[b.line as usize - 1].0), b.key, "{round} {lines:?}");
            let i = ids.iter().find(|&&i| format!("keys.{}", id(i)) == b.key).unwrap();
            assert_eq!(now(*i), TABLE.spec[*i].1, "{round} {lines:?} {bad:?}");
            assert_eq!(fell.iter().filter(|x| x.key == b.key).count(), 1, "{round} {lines:?} {bad:?}");
        }
        (clashes, longest) = (clashes + fell.len(), longest.max(fell.len()));
        for (i, f) in items() {
            for k in each(now(i)) {
                let (code, mods) = ((k & 0x7f) as u8, (k >> 7) as u8);
                let key = NAMED.into_iter().find(|n| n.code() == code).unwrap_or(Key::Char(code as char));
                assert_eq!(does_in(f & GROUP, key, mods), id(i), "{round} {lines:?} {bad:?}");
                assert!(f & MUST == 0 || [LIST, PANEL].iter().all(|&g| does_in(g, key, mods) == id(i)), "{round} {lines:?}");
            }
            let sure = |k| (k & 0x7f) as u8 > PGDN && ((k & 0x7f) as u8).is_ascii_lowercase() && k >> 7 == CTRL as u32;
            assert!(f & MUST == 0 || each(now(i)).any(sure), "{round} {lines:?}");
        }
    }
    assert!(clashes > 4000 && longest > 4, "撞得不够多，没有试到：{clashes} {longest}");
}

fn told(s: &str) -> String {
    let mut out = String::from("前");
    let ok = super::told(s, usize::MAX, &mut out);
    // 默认的那几句里写的都是有的按键，一个花括号也不剩。
    assert_eq!(ok, !out.contains('{'), "{out}");
    out.split_off("前".len())
}

/// 提示里的按键名跟着配置走；花括号里写的都是有的项。
#[test]
fn hints_name_the_configured_keys() {
    let _back = Back;
    let tip = |i| tx::TIPS.at(i).get();
    let all = || [tip(1), tip(3), tip(4), tip(5), tip(15), tx::TO_BOTTOM.get(), tx::EXIT_HINT.get()].map(told);
    let help = || tx::KEYS.lines().map(every).collect::<Vec<_>>();
    // 不知道终端认不认 kitty 键盘协议的时候，不叫人按 Shift+Enter；只配了它的，写的还是它。
    assert_eq!([told(tip(1)), help().swap_remove(1)], ["Alt+Enter 换行", "Alt+Enter、Ctrl+J"]);
    assert_eq!(config(&[("newline", "shift+enter")]), []);
    assert_eq!(told(tip(1)), "Shift+Enter 换行");
    crate::base::opt::reset(&TABLE);
    term::Decoder::default().feed(b"\x1b[?1u", &mut |_| {});
    assert_eq!(all(), [
        "Shift+Enter 换行", "Ctrl+S 暂存输入，再按一次取回", "PgUp、PgDn 滚动正文", "Ctrl+Z 挂起，fg 恢复", "Ctrl+V 粘贴图片", "跳转到底部（Ctrl+End）↓", "按 Ctrl+D 退出",
    ]);
    // `/help` 里写全部的按键，方向键是箭头。
    assert_eq!(help(), [
        "Enter", "Shift+Enter、Alt+Enter、Ctrl+J", "↑ ↓", "Ctrl+R", "Ctrl+A Ctrl+E", "Ctrl+← Ctrl+→", "Ctrl+W、Ctrl+Backspace、Alt+Backspace", "Ctrl+C", "Ctrl+G", "Ctrl+Enter", "Esc Esc", "Shift+↑ Shift+↓", "Ctrl+S",
        "Ctrl+V、Alt+V", "↓", "←", "PgUp PgDn", "Ctrl+End", "Ctrl+L", "Ctrl+Z", "Ctrl+D",
    ]);
    let set = [("newline", "alt+enter ctrl+n"), ("stash", "ctrl+t"), ("page_up", "alt+u"), ("page_down", "ctrl+down"), ("suspend", "alt+z"), ("paste", "alt+p"), ("bottom", "alt+/"), ("quit", "ctrl+q")];
    assert_eq!(config(&set), []);
    assert_eq!(all(), [
        "Alt+Enter 换行", "Ctrl+T 暂存输入，再按一次取回", "Alt+U、Ctrl+Down 滚动正文", "Alt+Z 挂起，fg 恢复", "Alt+P 粘贴图片", "跳转到底部（Alt+/）↓", "按 Ctrl+Q 退出",
    ]);
    assert_eq!([1, 12, 16, 17, 19, 20].map(|i| help().remove(i)), ["Alt+Enter、Ctrl+N", "Ctrl+T", "Alt+U Ctrl+↓", "Alt+/", "Alt+Z", "Ctrl+Q"]);
    // 没有按键的不写：两个里少了一个的，只写另一个；都没有的是空的，`/help` 不列这一行。
    let pages = [super::super::opt::PAGE_UP, super::super::opt::PAGE_DOWN];
    for (o, left) in pages.into_iter().zip(["Ctrl+↓", ""]) {
        o.set(0);
        assert_eq!(help()[16], left);
    }
    assert_eq!(config(&set), []);
    assert_eq!(["没有花括号，结尾是中文", "", "多一个 } 不要紧", "头 {keys.quit}{keys.stash}😀"].map(told), ["没有花括号，结尾是中文", "", "多一个 } 不要紧", "头 Ctrl+QCtrl+T😀"]);
    // 写的不是按键：照原样留着，一个字也不丢。值是 0 的项（`tui.icons`）和不是 0 的一样。
    for s in ["半个 {keys.quit", "按 { 打开面板，结尾是中文", "{", "{}", "{keys.quitt}后面", "{ keys.quit }", "{tui.icons} 图标", "{icon.spinner}", "{icon.prompt}", "{color.accent}", "{tui.timeline_output_rows}", "{键😀}"] {
        assert_eq!(told(s), s);
        assert_eq!(told(&format!("{{keys.quit}} 退出，{s}")), format!("Ctrl+Q 退出，{s}"));
    }
    let mut out = String::from("前😀");
    super::told(tx::EXIT_HINT.get(), 10, &mut out);
    assert_eq!(out, "前😀按 Ctrl+Q…");
}
