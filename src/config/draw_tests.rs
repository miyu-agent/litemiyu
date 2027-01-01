//! 配置程序的每一页、每一个小窗、引导的每一屏，在各种大小的窗口里都画得出来。

use super::providers::Over as Sheet;
use super::*;
use crate::base::fsx::test_dir;

const PROVIDERS: &str = r#"
[providers.relay]
name = "公司里的中转站，名字很长很长😀"
base_url = "https://relay.example.com/v1"
key = { secret = "relay" }
[providers.opencode-go]
key = "直接写着的"
[providers.deepseek]
key = { env = "DEEPSEEK_API_KEY" }
[providers.relay.models."自己加的😀"]
added = true
"#;
const MINE: &str = "\n[presets.\"只看，名字很长很长很长很长很长很长很长很长😀\"]\nunlisted = \"off\"\n[presets.\"只看，名字很长很长很长很长很长很长很长很长😀\".features]\nview = true\nenv-time = false\nremind = true\n\"很长很长很长很长很长很长很长很长的开关😀\" = false\n[presets.b]\nunlisted = \"on\"\n";
/// 技能：写了给人看的名字、说明的，说明很长的，读不成的，名字很长的。
const SKILLED: [(&str, &str); 4] = [
    ("pdf", "---\ndescription: Read PDF files.\nmetadata:\n  display_name: PDF forms\n  display_name_zh: 处理 PDF😀\n  summary: Read and fill in PDF files\n  summary_zh: 读取、填写 PDF\n---\n正文\n"),
    ("tidy", "---\ndescription: 很长的一句说明，很长的一句说明，很长的一句说明，很长的一句说明，很长的一句说明，很长的一句说明，很长的一句说明，很长的一句说明，很长的一句说明，到这里结束😀\n---\n"),
    ("坏的😀", "没有开头\n"),
    ("long", "---\ndescription: 名字很长\nmetadata:\n  display_name: 名字很长很长很长很长很长很长很长很长很长很长很长很长很长很长很长很长很长很长很长很长的技能😀\n---\n"),
];
/// 目录里的几家，写法同 `mi --vendors` 印的。
const NAMES: &str = "302.AI\t302ai\tX_302AI_KEY\nAzure\tazure\t\nDeepSeek\tdeepseek\tDEEPSEEK_API_KEY\nxAI\txai\tMI_AGENT_TEST_XAI\n名字很长很长很长很长很长很长很长很长很长很长很长很长很长很长很长很长很长的一家😀\tlong\t";
const CHAT: &str = "[models]\nchat = \"relay/组织一/很长很长的模型名-3😀\"\n";
const LONG: &str = "HTTP 401: 密钥无效或没有权限😀 {\"error\":{\"message\":\"Incorrect API key provided: sk-1234567890. You can find your API key at https://example.com/account/api-keys.\"}}";
const LINE: &str = "很长的一行很长的一行很长的一行很长的一行很长的一行很长的一行😀";

thread_local! { static AT: std::cell::RefCell<PathBuf> = std::cell::RefCell::default(); }

/// 一份配置：在 `dir` 里，`config.toml` 里是 `text`；`draft` 是引导的草稿，写着走过的几步。画的时候不写文件，几屏共用一份：盘忙的时候
/// 一屏建一份要二十多秒。
fn setup(dir: PathBuf, draft: bool, text: &str) -> PathBuf {
    let home = if draft { dir.join(".setup") } else { dir.clone() };
    let mut models = String::new();
    for i in 0..30 {
        let (org, api) = (["一", "二", "三"][i % 3], ["openai-chat", "别的接口"][i / 20]);
        fmt::put(&mut models, &["组织", org, "/很长很长的模型名-", &decimal(i), "😀\t", api, "\t\t128000\t8000\ti\tlow high\n"]);
    }
    for (file, text) in [(dir.join("cache/models/relay.tsv"), &*models), (home.join("config.toml"), text), (home.join("secrets.toml"), "relay = \"sk-abcdefghijklmn\""), (home.join("prompt.md"), LINE)] {
        std::fs::create_dir_all(file.parent().unwrap()).unwrap();
        std::fs::write(file, text).unwrap();
    }
    dir
}

/// `dir` 里再放上几个技能。
fn skilled(dir: PathBuf, all: &[(&str, &str)]) -> PathBuf {
    for (name, text) in all {
        let dir = dir.join("skills").join(name);
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("SKILL.md"), text).unwrap();
    }
    dir
}

/// 用 `dir` 里的配置，刚起来的样子；是草稿的，接着走上次停下的那一步。
fn app(code: &str, dir: &std::path::Path) -> App {
    // 几个程序共用的几份放在 `dir/user` 里的，也读。
    AT.set(dir.into());
    let shared: Option<conf::Shelf> = dir.join("user").is_dir().then_some((|| [Some(AT.with_borrow(|d| d.join("user"))), None], Conf::join));
    let mut conf = Conf { skills: dir.join("skills"), shipped: include_str!("../head/skill-creator.md"), ..reread(dir, shared) };
    let mut guide = guide::begin(&conf);
    if let Some(g) = &mut guide {
        // 照跑测试的人的环境找的，每台机器不一样。
        g.hook = None;
        conf = load(guide.as_ref(), String::new());
        conf.cache = dir.join("cache");
    }
    opt::LANGUAGE.set(tx::language(code).unwrap());
    let mut app = start(Term::none(), Loop::new(), conf, guide);
    (app.w, app.h) = (80, 24);
    if app.guide.is_some() {
        app.resume();
    }
    app
}

/// `keys` 里的回车、`\x1b` 是那两个键，别的是字。
fn press(mut app: App, keys: &str) -> App {
    for c in keys.chars() {
        app.key(if c == '\n' { Key::Enter } else if c == '\x1b' { Key::Esc } else { Key::Char(c) }, 0);
    }
    app
}

/// 要画的每一屏：叫什么，和画之前的样子。`dirs` 是配置齐全的、空的，和引导走过零到四步的。
fn scenes(code: &str, dirs: &[PathBuf]) -> Vec<(String, App)> {
    let mut all = Vec::new();
    let mut add = |name: &[&str], app: App| all.push(([&[code][..], name].concat().join(" ").escape_debug().to_string(), app));
    let page = |tab: usize, at: usize| {
        let mut a = app(code, &dirs[0]);
        (a.page, a.tab, a.at) = (Some(PAGES[tab].2), tab, at);
        a
    };
    let mut menu = page(3, 0);
    menu.page = None;
    assert!(menu.conf.bad.len() > 1);
    add(&["主菜单"], menu);
    // 每一项，和改它的几种小窗。供应商和模型那一页的在它的后两个子页里。
    for (tab, p) in PAGES.iter().enumerate().filter(|x| x.0 != 2) {
        for (at, i) in p.2.iter().enumerate() {
            let a = page(tab, at);
            let mut overs = vec![Over::Reset(false)];
            if let Some((nth, _)) = i.choices(&a.conf) {
                overs.extend([Over::Pick(0), Over::Pick((0..).map_while(nth).count() - 1)]);
            }
            if let How::Preset = i.how {
                let names = preset::names(&a.text);
                overs.extend([0, names.len() - 1].map(|at| Over::Preset(names.clone(), at)));
            }
            let filled = |s: &str| {
                let mut f = Input::default();
                f.replace(s);
                f
            };
            match i.how {
                How::Text | How::Who(prompt::ABOUT) => overs.push(Over::Text(filled(&[LINE, "\n"].concat().repeat(30)), String::new())),
                How::Num(..) | How::Span | How::Who(_) => overs.extend([false, true].map(|wrong| Over::Num(filled(LINE), wrong))),
                _ => {}
            }
            add(&[i.key], a);
            for over in overs {
                let mut a = page(tab, at);
                a.over = Some(over);
                add(&[i.key, "的小窗"], a);
            }
        }
    }
    // 供应商和模型：三栏、搜索、每一个小窗；一家都没有的。挑一个模型也是三栏。
    let sub = |sub: usize, keys: &str| {
        let mut a = page(2, 0);
        a.show(sub, 0);
        press(a, keys)
    };
    let providers = |picking: bool, keys: &str| if picking { sub(2, &["\n", keys].concat()) } else { sub(1, keys) };
    for keys in ["", "j", "d", "jd", "j\n", "j\n/没有的"] {
        add(&["默认模型的子页", keys], sub(2, keys));
    }
    for keys in ["", "j", "jj", "jj\n"] {
        add(&["模型分级", keys], sub(3, keys));
    }
    let last = "j".repeat(19);
    for keys in ["", "l", "ll", "llkkk", "ll/模型", "ll/没有的", "jj", "a", &["a", &last].concat(), "d", "llkkkkkkd"] {
        add(&["供应商", keys], providers(false, keys));
    }
    for keys in ["", &last.repeat(2), "h", "/型"] {
        add(&["默认模型", keys], providers(true, keys));
    }
    let own = ["a", &last, "\n"].concat();
    for keys in ["\n", "j\n", "jj\n", "ll\n", "a\n", "ajjjj\n", "n", &own] {
        add(&["表单", keys], providers(false, keys));
        // 不填了，下面写着哪里不对。
        let mut a = providers(false, keys);
        let Some(Sheet::Form(f)) = &mut a.prov.as_mut().unwrap().over else { panic!("{keys}") };
        (f.edit, f.wrong) = (None, LONG.into());
        add(&["表单不对", keys], a);
    }
    // 「更多供应商…」：没有下载成的、一家都没有的、搜到几家的、搜不到的，停在末尾的。
    let more = |list: &str, keys: &str| {
        let mut a = providers(false, &["a", &last[1..], "\n"].concat());
        a.prov.as_mut().unwrap().list_all(list);
        press(a, keys)
    };
    for (list, keys) in [("", ""), ("", "/"), (NAMES, ""), (NAMES, "/很长"), (NAMES, "/没有的"), (NAMES, "/没有的\n"), (NAMES, "jjjjjjjjj"), (NAMES, "jj")] {
        add(&["更多供应商", keys], more(list, keys));
    }
    // 预设：列表，编辑的窗停在每一样上，改名、新建、删除，存不下的；只看的，排不下两列的在下面的几种大小里。
    let presets = |keys: &str| {
        let mut a = page(PRESETS, 0);
        a.open_presets();
        press(a, keys)
    };
    let sheet = "jjj\n";
    for keys in ["", sheet, "a", "a\n", "jjjd"] {
        add(&["预设", keys], presets(keys));
    }
    for keys in ["\n", "d"] {
        add(&["预设的窗", keys], presets(&[sheet, keys].concat()));
    }
    for i in 1..=14 {
        add(&["预设的窗停在第几样"], presets(&[sheet, &"j".repeat(i)].concat()));
        add(&["预设的窗停在第几样，右边"], presets(&[sheet, "jl", &"j".repeat(i)].concat()));
    }
    for (what, name) in [("new", ""), ("view", preset::FULL), ("edit", "b")] {
        let mut a = page(PRESETS, 0);
        assert!(a.open_preset(what, name));
        add(&["只开一个窗", what], a);
    }
    // 技能：停在每一行上，换过一次的；只有自带的一个的。
    let skilled = |dir: usize, keys: &str| {
        let mut a = app(code, &dirs[dir]);
        (a.page, a.tab) = (Some(PAGES[SKILLS].2), SKILLS);
        a.open_skills();
        press(a, keys)
    };
    for keys in ["", "j", "jj", "jjj", "jjjj", "jjjjj"] {
        add(&["技能", keys], skilled(0, keys));
    }
    add(&["技能，只有自带的"], skilled(1, "j"));
    let mut none = app(code, &dirs[1]);
    none.tab = 2;
    none.show(1, 0);
    add(&["一家都没有"], none);
    // 引导的每一屏。
    let guided = |past: usize, keys: &str| {
        let a = press(app(code, &dirs[2 + past]), keys);
        assert!(a.guide.is_some(), "{past} {keys}");
        a
    };
    add(&["引导：操作方式"], guided(0, "j"));
    add(&["引导：图标"], guided(1, "j"));
    for keys in ["", &last, "j\n", "j\n\x1b", &[&last, "\n"].concat()] {
        add(&["引导：供应商", keys], guided(2, keys));
    }
    for (list, keys) in [("", ""), (NAMES, ""), (NAMES, "/很长"), (NAMES, "/没有的")] {
        let mut a = guided(2, &[&last[2..], "\n"].concat());
        a.prov.as_mut().unwrap().list_all(list);
        add(&["引导：更多供应商", keys], press(a, keys));
    }
    for (vendor, asks) in [("jj\n\x1b", false), ("jj\n\x1b", true), (&[&last, "\n\x1b"].concat(), true)] {
        let mut a = guided(2, vendor);
        let Some(Sheet::Form(f)) = &mut a.prov.as_mut().unwrap().over else { panic!("{vendor}") };
        (f.asks, f.acts, f.at) = (asks, &[say::AGAIN, say::ANYWAY], f.fields.len());
        add(&["引导：没有连上"], a);
    }
    for keys in ["", &last.repeat(2), "/模型", "/没有的"] {
        let mut a = guided(3, "");
        a.prov.as_mut().unwrap().over = None;
        add(&["引导：默认模型", keys], press(a, keys));
    }
    for keys in ["", "\n", "j\n", "j\n\n", "j\nj\n", "j\njj\n", "j\njjj\n", "j\njjj\n ", "j\njjj\nj\n", "j\njjj\n\n"] {
        add(&["引导：后面几步", keys], guided(4, keys));
    }
    let mut a = guided(4, "j\n");
    a.guide.as_mut().unwrap().hook = shell::Hook::read(1, dirs[6].join(LINE)).ok();
    add(&["引导：shell 集成"], press(a, "jjj\n\n"));
    let mut a = guided(4, "j\njjj\n");
    a.conf.preset = r#"{"name":"名字很长很长很长很长很长很长很长很长很长很长的一张😀","unlisted":true}"#.into();
    add(&["引导：保留现在的默认预设"], a);
    all
}

/// 从 1×1 到 40×12 逐个大小，加上几种常见的：每一屏都画得出来，停着的那一行、按钮、光标看得见。
#[test]
fn every_screen_can_be_drawn_in_every_window() {
    let _back = table::Back;
    let mut sizes: Vec<_> = (1..=40).flat_map(|w| (1..=12).map(move |h| (w, h))).collect();
    sizes.extend([(43, 20), (80, 24), (99, 10), (100, 10), (100, 30), (250, 12)]);
    let (dir, wrong_keys) = (test_dir("draw"), "vision = \"relay/组织一/很长很长的模型名-3😀\"\nflagship = \"relay/组织一/很长很长的模型名-没有了😀\"\nnormal = \"没有的/模型\"\nlite = \"@lite\"\n[tui]\nicons = \"写错的\"\nkeys = \"写错的\"\n");
    let mut dirs = vec![skilled(setup(dir.join("full"), false, &[CHAT, wrong_keys, PROVIDERS, MINE].concat()), &SKILLED), setup(dir.join("empty"), false, "")];
    let mut draft = String::from("[tui]\n");
    for (i, step) in ["", "keys = \"vim\"\n", "icons = \"plain\"\n", PROVIDERS, CHAT].iter().enumerate() {
        draft.push_str(step);
        dirs.push(setup(dir.join(decimal(i)), true, &draft));
    }
    // 哪一屏、哪里不对：头一种大小，一共几种。
    let mut wrong: Vec<(String, String, u32)> = Vec::new();
    for (code, _) in (1..).map_while(say::language) {
        for (name, mut app) in scenes(code, &dirs) {
            opt::LANGUAGE.set(tx::language(code).unwrap());
            for (said, more) in [("", ""), (LONG, "，底部有一长句")] {
                app.said = (said.into(), false);
                for &(w, h) in &sizes {
                    (app.w, app.h) = (w, h);
                    let why = match std::panic::catch_unwind(core::panic::AssertUnwindSafe(|| app.frame())) {
                        Err(_) => "崩溃",
                        Ok(_) if app.small() => continue,
                        Ok((_, Some((x, y)))) if x as usize >= w || y as usize >= h => "光标在窗口外面",
                        Ok((_, Some(_))) => continue,
                        Ok((rows, None)) => {
                            // 引导里一家都没有的名单没有停着的行，只有一句话。
                            let none = rows.iter().any(|l| l.text.contains(say::NO_VENDOR.get().split_at(6).0)) || app.over.is_none() && app.prov.as_ref().is_some_and(|p| p.over.is_none() && p.count().1 == 0);
                            let buttons = [say::DROP, say::RESET].map(|b| [b.get(), "  ", say::CANCEL.get()].concat());
                            if none || rows.iter().any(|l| l.text.contains(['┃', '❯']) || buttons.iter().any(|b| l.text.contains(b.as_str()))) {
                                continue;
                            }
                            "看不见停着的那一行"
                        }
                    };
                    let what = [&name, more, "：", why].concat();
                    match wrong.iter_mut().find(|x| x.0 == what) {
                        Some(x) => x.2 += 1,
                        None => wrong.push((what, fmt::fill("@×@", &[N(w as u64), N(h as u64)]), 1)),
                    }
                }
            }
        }
    }
    assert!(wrong.is_empty(), "{wrong:#?}");
}

/// 一行拆成一格一格：每一列是什么字、什么样子；宽字的后半格没有字。
fn cells(l: &Line) -> Vec<(&str, Sty)> {
    let (mut all, mut from) = (Vec::new(), 0);
    for &(to, sty) in &l.spans {
        for (s, w) in text::clusters(&l.text[from..to as usize]) {
            all.extend((0..w).map(|i| (if i == 0 { s } else { "" }, sty)));
        }
        from = to as usize;
    }
    all
}

/// `s` 在哪一行、哪一列，要正好有一处；和它的头一个字是什么样子。
fn find(rows: &[Line], s: &str) -> (usize, usize, Sty) {
    let at: Vec<_> = rows.iter().enumerate().flat_map(|(y, l)| l.text.match_indices(s).map(move |(i, _)| (y, text::width(&l.text[..i])))).collect();
    let [(y, x)] = at[..] else { panic!("{s}：{at:?}\n{}", rows.iter().map(|l| &*l.text).collect::<Vec<_>>().join("\n")) };
    (y, x, cells(&rows[y])[x].1)
}

fn bold(role: Role) -> Sty {
    Sty::of(role).with(BOLD)
}

/// 一百列三十行的窗口里，配置齐全的那一份的一页。
fn wide(dir: &std::path::Path, tab: usize, at: usize) -> App {
    let mut a = app("zh", dir);
    (a.w, a.h, a.page, a.tab, a.at) = (100, 30, Some(PAGES[tab].2), tab, at);
    a
}

/// 停着的那一行，页面和小窗一个样子：左边一条蓝竖线，整行铺着同一种底色，比小窗的底深。小窗的标题、选项、按键左边对齐；后面的字都暗下去。
#[test]
fn a_window_looks_like_the_page_and_everything_behind_it_is_dimmer() {
    let _back = table::Back;
    let dir = setup(test_dir("look"), false, &[CHAT, PROVIDERS].concat());
    let mut a = wide(&dir, 1, 2);
    let page = a.frame().0;
    let here = |rows: &[Line], from: usize, to: usize| {
        let (y, x, sty) = find(rows, "┃");
        assert_eq!((x, sty), (from, Sty { bg: HERE, ..Sty::of(Role::Accent) }));
        assert!(cells(&rows[y])[from..to].iter().all(|c| c.1.bg == HERE), "{}", rows[y].text);
        y
    };
    let y = here(&page, 10, 90);
    assert!(page[y].text.trim_start().starts_with("┃ 图标"), "{}", page[y].text);
    assert_eq!(find(&page[y..=y], "Nerd Font 图标").2, Sty { bg: HERE, ..bold(Role::Chip) });
    assert_eq!(["配置", "外观"].map(|s| find(&page[..y], s).2), [theme::DIM, bold(Role::Accent)]);
    a.over = Some(Over::Pick(1));
    let rows = a.frame().0;
    // 小窗从第 17 列起，66 列宽。
    let y = rows.iter().position(|l| l.text.contains("┃ ") && l.text.contains("普通字符")).unwrap();
    let under = [&rows[..y], &rows[y + 1..]].concat();
    assert_eq!(["配置", "外观"].map(|s| find(&rows[..3], s).2.role), [Role::Faint, Role::Dim]);
    here(&rows[y..=y], 19, 81);
    for l in &under {
        for (x, (s, sty)) in cells(l).into_iter().enumerate() {
            match sty.bg {
                Bg::Shade => assert!((17..83).contains(&x), "{x} {}", l.text),
                _ => assert!(matches!(sty.role, Role::Dim | Role::Faint) || s == " ", "{x} {s} {}", l.text),
            }
        }
    }
    let (from, keys) = (find(&rows[y - 3..y - 2], "图标"), find(&rows[y..], "k 选择"));
    assert_eq!(from.2, Sty { bg: Bg::Shade, ..bold(Role::Accent) });
    assert_eq!((from.1, keys.1, find(&rows[y..=y], "普通字符").1), (21, 23, 23));
    assert_eq!((cells(&rows[y - 1])[21].0, cells(&rows[y - 1])[21].1.role), ("●", Role::Accent));
}

/// 停着的那一行的底色，从小窗的底色往更淡的字走三分之一；有一种是终端自己的颜色，就不铺。底是深的，上面的字就是浅的，哪怕终端的字是深的；
/// 写了字色的照写的。
#[test]
fn what_is_on_a_ground_can_be_read_in_any_terminal() {
    let _back = table::Back;
    const NO: u32 = table::NO_COLOR;
    let all = [
        ("", 0x373d58, 0xc0caf5, [Role::Chip; 2]),
        ("text = \"#123456\"\n", 0x373d58, 0x123456, [Role::Chip; 2]),
        ("shade = \"#ffffff\"\nfaint = \"#000000\"\n", 0xafafaf, NO, [Role::Chip; 2]),
        ("shade = \"none\"\n", NO, NO, [Role::Text; 2]),
        ("faint = \"none\"\n", NO, 0xc0caf5, [Role::Text, Role::Chip]),
    ];
    for (i, (colors, here, text, roles)) in all.into_iter().enumerate() {
        let dir = setup(test_dir("ground").join(decimal(i)), true, &["[tui]\nkeys = \"vim\"\nicons = \"plain\"\n", PROVIDERS, CHAT, "[color]\n", colors].concat());
        // 挑回复语言的小窗，停在头一个上。
        let mut a = press(app("zh", &dir), "j\nj\n");
        assert_eq!([opt::CHIP_GROUND.color(), opt::CHIP.color()], [here, text], "{colors}");
        // 小窗里写着按键，引导最下面的就不写了。
        assert_eq!(press(app("zh", &dir), "j\n\n").frame().0[22].text, "");
        let rows = a.frame().0;
        assert_eq!(["不设", "简体中文"].map(|s| find(&rows, s).2.role), roles, "{colors}");
    }
    // 终端显示不了真彩色：256 色的铺它自己的 60 号，16 色的不铺；字用终端自己的，不写深色底上的那种浅字。
    let _back = table::Back;
    for (depth, here) in [(256, theme::NTH | 60), (16, NO), (0, NO)] {
        table::reset(&opt::TABLE);
        theme::fit(depth, &[0; opt::COUNT]);
        grounds();
        assert_eq!([opt::CHIP_GROUND.color(), opt::CHIP.color()], [here, NO], "{depth}");
    }
}

/// 终端自己的字是浅的，停着的那一行就用它，换了配色跟着换；是深的、压在写死的深色底上的，换成浅的。
#[test]
fn the_line_it_is_on_is_written_in_the_colour_of_the_terminal() {
    let _back = table::Back;
    let told_in = |depth: u32, mode: u32, fg: &str, bg: &str, wrote: &[(u16, u32)]| {
        table::reset(&opt::TABLE);
        table::store(&opt::TABLE.now[opt::THEME as usize], mode);
        table::store(&opt::TABLE.now[opt::FILL as usize], (depth == theme::FULL) as u32);
        let mut line = [0; opt::COUNT];
        for &(i, c) in wrote {
            table::store(&opt::TABLE.now[i as usize], c);
            line[i as usize] = 1;
        }
        theme::fit(depth, &line);
        theme::listen();
        [["10;rgb:", fg].concat(), ["11;rgb:", bg].concat()].iter().for_each(|said| theme::hear(said.as_bytes()));
        theme::heard();
        assert_eq!(theme::change(false).0, 2);
        grounds();
        opt::CHIP.color()
    };
    let told = |fg: &str, bg: &str, wrote: &[(u16, u32)]| told_in(theme::FULL, 0, fg, bg, wrote);
    for (fg, bg) in [("c0/ca/f5", "1a/1b/26"), ("eb/e2/cb", "17/13/06"), ("34/3b/58", "e1/e2/e7")] {
        assert_eq!(told(fg, bg, &[]), table::NO_COLOR, "{fg} {bg}");
        assert!(opt::CHIP_GROUND.color() < theme::FULL);
    }
    let dark = [(opt::SHADE as u16, 0x202020), (opt::FAINT as u16, 0x606060)];
    assert_eq!([told("eb/e2/cb", "17/13/06", &dark), told("34/3b/58", "e1/e2/e7", &dark)], [table::NO_COLOR, 0xc0caf5]);
    // 终端的字是浅的，可是界面铺着浅色的那一套，上面平常的字是深的。
    assert_eq!(told_in(theme::FULL, 2, "eb/e2/cb", "17/13/06", &dark), 0xc0caf5);
    // 只有 256 色的：浅色的终端里铺浅的，深的字才看得清；深色的终端选了浅色、不铺底，字还是终端自己的，浅的。
    let (night, day) = (["eb/e2/cb", "17/13/06"], ["34/3b/58", "e1/e2/e7"]);
    for (mode, [fg, bg], here) in [(0, night, 60), (2, night, 60), (0, day, 153), (2, day, 153)] {
        assert_eq!([told_in(256, mode, fg, bg, &[]), opt::CHIP_GROUND.color()], [table::NO_COLOR, theme::NTH | here], "{mode} {fg} {bg}");
    }
}

/// 三栏：停着的一栏的栏名亮着，别的几栏停在哪里淡一档、没有竖线；供应商、组织后面是有几个模型。只有一种组织的不画那一栏，左右移动跳过它。
#[test]
fn the_columns_show_where_each_of_them_is() {
    let _back = table::Back;
    let dir = setup(test_dir("columns"), false, &[CHAT, PROVIDERS].concat());
    std::fs::write(dir.join("cache/models/deepseek.tsv"), "深度/pro\topenai-chat\n深度/flash\topenai-chat\n").unwrap();
    let mut a = wide(&dir, 2, 0);
    a.show(1, 0);
    a = press(a, "ll");
    let rows = a.frame().0;
    assert_eq!(["供应商", "组织", "模型"].map(|n| find(&rows[6..7], n).1), [12, 40, 58]);
    assert_eq!(["供应商", "组织", "模型"].map(|n| find(&rows[6..7], n).2), [theme::DIM, theme::DIM, bold(Role::Accent)]);
    let (y, x, _) = find(&rows, "┃");
    assert_eq!(x, 56);
    assert!(cells(&rows[y])[56..90].iter().all(|c| c.1.bg == HERE));
    for (from, to, name, many) in [(10, 36, "公司里的中转站", "31"), (38, 54, "全部", "31")] {
        let line = rows.iter().find(|l| l.text.contains(name)).unwrap();
        assert!(cells(line)[from..to].iter().all(|c| c.1.bg == Bg::Shade), "{}", line.text);
        assert_eq!(cells(line)[to - 3..to - 1].iter().map(|c| (c.0, c.1.role)).collect::<Vec<_>>(), many.split_inclusive(|_| true).map(|c| (c, Role::Dim)).collect::<Vec<_>>());
    }
    // 停着的、没有停着的几家，每个组织，都写着有几个模型；没有写组织的算在「其他」里。
    let col = |rows: &[Line], from| rows[7..].iter().map(|l| cells(l).iter().skip(from).take(16).map(|c| c.0).collect::<String>().split_whitespace().collect::<Vec<_>>().join(" ")).filter(|s| !s.is_empty()).collect::<Vec<_>>();
    assert_eq!(col(&rows, 38)[..5], ["全部 31", "其他 1", "组织一 10", "组织三 10", "组织二 10"]);
    let many = |a: &mut App| col(&a.frame().0, 20)[..3].iter().map(|s| s.rsplit(' ').next().unwrap().parse().unwrap()).collect::<Vec<usize>>();
    assert_eq!(many(&mut a), [31, 0, 2]);
    // 第三家只有两个模型，都是一个组织的。
    a = press(a, "hhjj");
    let head = |a: &mut App| a.frame().0[6].text.split_whitespace().map(String::from).collect::<Vec<_>>();
    assert_eq!(head(&mut a), ["供应商", "模型"]);
    for (keys, col) in [("l", 2), ("h", 0), ("l", 2), ("h", 0)] {
        a = press(a, keys);
        assert_eq!(a.prov.as_ref().unwrap().at(), (col, 2), "{keys}");
    }
    assert_eq!(many(&mut a), [31, 0, 2]);
    a = press(a, "kk");
    assert_eq!(head(&mut a), ["供应商", "组织", "模型"]);
}

/// 三个子页的名字写在路径下面，正在看的亮着、铺着停着的那一行的底色；窄的窗口里去掉左边的几个，矮的窗口里和路径挨着。挑模型的时候没有这一行。
#[test]
fn the_names_of_the_three_parts_are_under_the_path() {
    let _back = table::Back;
    let dir = setup(test_dir("subs"), false, &[CHAT, PROVIDERS].concat());
    let mut a = wide(&dir, 2, 0);
    let names = ["供应商", "默认模型", "模型分级"];
    for sub in 1..=3 {
        a.show(sub, 0);
        let rows = a.frame().0;
        for (i, name) in names.iter().enumerate() {
            let want = if i + 1 == sub { Sty { bg: HERE, ..bold(Role::Accent) } } else { theme::DIM };
            assert_eq!(find(&rows[4..5], name).2, want, "{sub} {name}");
        }
    }
    (a.w, a.h) = (25, 12);
    let rows = a.frame().0;
    assert_eq!(rows[2].text.trim(), "默认模型 │ 模型分级");
    // 一个名字放不下，后面的就不写了。
    for w in 18..40 {
        for sub in 1..=3 {
            let said = subs(sub, w).text;
            assert!(said.matches('…').count() < 2 && text::width(&said) <= w && !said.ends_with('│'), "{w} {said}");
        }
    }
    a = press(a, "\n");
    (a.w, a.h) = (100, 30);
    assert!(a.frame().0.iter().all(|l| !l.text.contains("默认模型")));
}

/// 三档的说明都写着谁能用它：派子代理的 AI，和在 `/model` 里选的人。
#[test]
fn every_tier_says_who_can_use_it() {
    let _back = table::Back;
    let dir = setup(test_dir("tiers"), false, PROVIDERS);
    for (code, said) in [("zh", "派子代理时 AI 可以指定用它，/model 里也可以选。"), ("en", "The AI can start subagents on it, and /model can pick it.")] {
        let mut a = app(code, &dir);
        (a.w, a.tab) = (120, 2);
        a.show(TIER_SUB, 0);
        for at in 0..3 {
            a.at = at;
            // 长的折成两行。
            let shown = a.frame().0.iter().map(|l| l.text.trim()).collect::<Vec<_>>().join(" ");
            assert!(shown.contains(said), "{code} {at} {shown}");
        }
    }
}

/// 填着的模型找不到了的，整格写成红的，说是没有这一家，还是这一家的列表里没有它；自己加的、还没有取来过列表的、写成一档的都不说。
#[test]
fn a_model_that_is_gone_is_said_in_red() {
    let _back = table::Back;
    let gone = ["relay/没有的😀", "没有的/m", "没有斜杠"];
    for (i, (val, more)) in gone.iter().zip(["（不在模型列表中）", "（不存在）", "（不存在）"]).chain(["relay/组织一/很长很长的模型名-3😀", "relay/自己加的😀", "deepseek/没有取来过", "@lite"].iter().zip([""; 4])).enumerate() {
        let dir = setup(test_dir(&["gone", &decimal(i)].concat()), false, &["[models]\nchat = \"", *val, "\"\n", PROVIDERS].concat());
        let mut a = wide(&dir, 2, 0);
        a.show(2, 0);
        let (rows, shown) = (a.frame().0, if *val == "@lite" { "@轻量" } else { *val });
        assert_eq!(find(&rows, &[shown, more].concat()).2, Sty { bg: HERE, ..bold(if more.is_empty() { Role::Chip } else { Role::Error }) }, "{val}");
        assert_eq!(rows.iter().filter(|l| l.text.contains('（')).count(), !more.is_empty() as usize, "{val}");
    }
}

/// 正在填的一行也有记号；光标就在填的字后面，小窗里、引导里都是。
#[test]
fn the_cursor_is_right_after_what_is_typed() {
    let _back = table::Back;
    let dir = setup(test_dir("cursor"), false, &[CHAT, PROVIDERS].concat());
    let mut a = wide(&dir, 2, 0);
    a.show(1, 0);
    a = press(a, &["a", &"j".repeat(19), "\nzhong"].concat());
    let (rows, cursor) = a.frame();
    let (y, x, sty) = find(&rows, "zhong");
    assert_eq!((cursor, sty.bg), (Some((x as u16 + 5, y as u16)), HERE));
    assert!(rows[y].text.contains("┃ 编号"), "{}", rows[y].text);
    let draft = setup(test_dir("cursor-guide"), true, "[tui]\nkeys = \"vim\"\nicons = \"nerd\"\n");
    let mut a = app("zh", &draft);
    a = press(a, &["j".repeat(18).as_str(), "\nzhong"].concat());
    for (w, h) in [(100, 30), (60, 20), (60, 12)] {
        (a.w, a.h) = (w, h);
        let (rows, cursor) = a.frame();
        let (y, x, sty) = find(&rows, "zhong");
        assert_eq!((cursor, sty.bg), (Some((x as u16 + 5, y as u16)), HERE), "{w}×{h}");
        assert!(rows[y].text.contains("❯ 编号"), "{}", rows[y].text);
    }
}

/// 引导：走过的、正在做的、还没到的几步一样比一样暗；每一格都铺着底色，停着的亮一档、写着怎么填；放不下时几项挨着。
#[test]
fn the_guide_shows_how_far_it_is_and_where_to_fill() {
    let _back = table::Back;
    let dir = setup(test_dir("steps"), true, &["[tui]\nkeys = \"vim\"\nicons = \"plain\"\n", PROVIDERS, CHAT].concat());
    let mut a = press(app("zh", &dir), "j\n");
    (a.w, a.h) = (100, 30);
    let rows = a.frame().0;
    let top = |s| find(&rows[1..2], s).2;
    assert_eq!([top("操作方式"), top("用户身份")], [theme::DIM, bold(Role::Accent)]);
    let (y, x, sty) = find(&rows, "Enter 编辑");
    assert_eq!((x, sty), (69, Sty { bg: HERE, ..theme::DIM }));
    let fields: Vec<_> = rows.iter().enumerate().skip(3).filter(|(_, l)| l.spans.iter().any(|s| s.1.bg != Bg::None)).collect();
    assert_eq!(fields.iter().map(|f| f.0).collect::<Vec<_>>(), [y, y + 2, y + 4]);
    for (at, l) in fields {
        let (from, want) = (cells(l).iter().position(|c| c.1.bg != Bg::None).unwrap(), if at == y { HERE } else { Bg::Shade });
        assert!(from > 30 && cells(l)[from..80].iter().all(|c| c.1.bg == want), "{}", l.text);
        assert_eq!(cells(l)[22].1, if at == y { bold(Role::Accent) } else { theme::DIM });
    }
    // 矮的窗口：先去掉最后的空行，再去掉几格之间的，说明下面的留到最后。
    for (h, gap, under) in [(17, 2, 2), (16, 2, 2), (15, 1, 2), (13, 1, 2), (12, 1, 1)] {
        (a.w, a.h) = (60, h);
        let low = a.frame().0;
        let at: Vec<_> = (0..h).filter(|&y| low[y].spans.iter().any(|s| s.1.bg != Bg::None)).collect();
        assert_eq!(at, [0, 1, 2].map(|k| at[0] + k * gap), "{h}");
        assert_eq!(at[0] - find(&low, "AI 会参考").0, under, "{h}");
    }
    // 放不下的先缩短中间的横线，再只写走到的这一步；窄的只写走到哪一步。
    for (w, want) in [
        (74, "  ● 操作方式 ─ ● 图标 ─ ● 模型 ─ ● AI 提示词 ─ ◉ 用户身份 ─ ○ 选择预设"),
        (75, "  ● 操作方式 ── ● 图标 ── ● 模型 ── ● AI 提示词 ── ◉ 用户身份 ── ○ 选择预设"),
        (69, "  ● ─ ● ─ ● ─ ● ─ ◉ 用户身份 ─ ○"),
    ] {
        a.w = w;
        assert_eq!(a.frame().0[1].text, want, "{w}");
    }
    (a.w, a.h) = (20, 14);
    assert_eq!(a.frame().0[1].text, "  ◉ 用户身份  5/6");
    // 都走完了也是：有没有「shell 集成」一步，都不会写成比一共还多一步。
    for (code, hook, want) in [("zh", false, "  ● 选择预设  6/6"), ("zh", true, "  ● shell 集成  7/7"), ("en", false, "  ● Preset  6/6"), ("en", true, "  ● Shell  7/7")] {
        let mut a = press(app(code, &dir), "j\n");
        if hook {
            a.guide.as_mut().unwrap().hook = shell::Hook::read(1, dir.join("zshrc")).ok();
        }
        a = press(a, if hook { "jjj\n\n\n" } else { "jjj\n\n" });
        a.w = 20;
        opt::LANGUAGE.set(tx::language(code).unwrap());
        assert_eq!(a.frame().0[1].text, want);
    }
    let first = setup(test_dir("steps-0"), true, "[tui]\n");
    let mut a = app("zh", &first);
    (a.w, a.h) = (100, 30);
    let rows = a.frame().0;
    assert_eq!(["操作方式", "图标"].map(|s| find(&rows[1..2], s).2), [bold(Role::Accent), Sty::of(Role::Faint)]);
}

/// 引导里选供应商：放不下的，上面、下面写着各还有几家，和看得见的加起来是全部；放得下的不写。窄的也看得见每一家的名字。
#[test]
fn the_guide_says_how_many_more_vendors_there_are() {
    let _back = table::Back;
    let dir = setup(test_dir("more"), true, "[tui]\nkeys = \"vim\"\nicons = \"nerd\"\n");
    for (code, up, down) in [("zh", "↑ 还有 ", "↓ 还有 "), ("en", "↑ ", "↓ ")] {
        for at in [0, 1, 9, 16, 17, 18] {
            let mut a = press(app(code, &dir), &"j".repeat(at));
            let names: Vec<_> = guide::LISTED.lines().map(providers::vendor).chain([say::MORE_VENDORS.get(), say::CUSTOM_VENDOR.get()]).collect();
            for (w, h, seen) in [(100, 30, 18), (80, 24, 13), (60, 20, 9), (43, 14, 3), (30, 12, 1), (20, 30, 5)] {
                (a.w, a.h) = (w, h);
                let rows = a.frame().0;
                let lines: Vec<_> = rows.iter().map(|l| l.text.trim()).collect();
                // 最下面的按键上面空一行；列表上面没有别的几家的，和说明也隔一行。
                let gap = |s: &str| lines[lines.iter().rposition(|l| l.contains(s)).unwrap() - 1].is_empty();
                assert!(w < 60 || gap("Esc") && (at > 1 || gap(names[0])), "{code} {at} {w}×{h}\n{}", lines.join("\n"));
                let more = |s: &str| lines.iter().find_map(|l| l.strip_prefix(s)).map_or(0, |n| fmt::parse_u64(n.split(' ').next().unwrap()).unwrap() as usize);
                // 名字放不下的截短了。
                let is = |l: &str, name: &str| l.starts_with(name) || l.strip_suffix('…').is_some_and(|l| name.starts_with(l));
                let shown: Vec<_> = (0..names.len()).filter(|&i| lines.iter().any(|l| is(l.trim_start_matches("❯ "), names[i]))).collect();
                assert_eq!((shown[0], names.len() - 1 - shown[shown.len() - 1]), (more(up), more(down)), "{code} {at} {w}×{h}\n{}", lines.join("\n"));
                assert!(shown.contains(&at) && shown.len() >= seen, "{code} {at} {w}×{h}：{}\n{}", shown.len(), lines.join("\n"));
            }
        }
    }
}

/// 引导里少列 ClinePass，别的几家和先后都一样；停在哪一家，打开的就是哪一家。还在用它的人在「自定义…」里填，配置程序里照样能添加。
#[test]
fn the_guide_leaves_out_a_vendor_that_is_closing() {
    let _back = table::Back;
    let left: String = providers::VENDORS.split_inclusive('\n').filter(|id| *id != "cline-pass\n").collect();
    assert_eq!(guide::LISTED, left);
    // 环境变量和这几家一行对一行。
    assert_eq!(guide::KEYS.lines().count(), left.lines().count());
    for (id, key) in [("opencode-go", "OPENCODE"), ("deepseek", "DEEPSEEK"), ("opendesign", "OPENDESIGN"), ("moonshotai", "MOONSHOT"), ("alibaba-cn", "DASHSCOPE"), ("minimax-cn", "MINIMAX"), ("commandcode", "CMD"), ("meta", "META_MODEL")] {
        assert_eq!(table::nth(guide::KEYS, '\n', table::index(guide::LISTED, b'\n', id).unwrap()), key, "{id}");
    }
    let dir = setup(test_dir("closing"), true, "[tui]\nkeys = \"vim\"\nicons = \"nerd\"\n");
    for (at, id) in left.lines().enumerate() {
        let a = press(app("zh", &dir), &["j".repeat(at).as_str(), "\n"].concat());
        assert!(matches!(&a.prov.as_ref().unwrap().over, Some(Sheet::Form(f)) if f.id == id), "{at} {id}");
    }
    let mut a = press(app("zh", &dir), &"j".repeat(30));
    (a.w, a.h) = (100, 40);
    let rows = a.frame().0;
    find(&rows, "❯ 自定义…");
    assert!(rows.iter().all(|l| !l.text.contains("ClinePass")));
    a = press(a, "\ncline-pass\n");
    assert!(matches!(&a.prov.as_ref().unwrap().over, Some(Sheet::Form(f)) if f.wrong.is_empty() && f.fields[0].val == "cline-pass" && f.at == 1), "{:?}", a.frame().0);

    let full = setup(test_dir("closing-full"), false, "[tui]\nkeys = \"vim\"\n");
    let mut a = app("zh", &full);
    a.show(1, 0);
    (a.w, a.h) = (100, 40);
    a = press(a, "a");
    find(&a.frame().0, "ClinePass");
}

/// 一行末尾的小字放不下的不写，不盖住前面的。
#[test]
fn a_note_at_the_end_never_covers_what_is_before_it() {
    for (w, seen) in [(11, false), (12, true), (3, false)] {
        for here in [false, true] {
            let mut b = Block { w, mark: "❯ ", rows: Vec::new() };
            b.row(here, ("名字😀", theme::TEXT), 0, "");
            let was = b.rows[0].text.trim_end().to_string();
            b.tail("12", theme::DIM);
            let text = &b.rows[0].text;
            assert!(text.starts_with(&was) && text.trim_end().ends_with(" 12") == seen && text::width(text) <= w, "{w}：{text}");
        }
    }
}

/// 引导里自己填的一家：没有地址的不去测试，停在地址上说要填，离开时照样留着草稿。没有连上的，问模型名称；密钥不对的先改密钥。
#[test]
fn a_provider_of_your_own_needs_an_address() {
    let _back = table::Back;
    let dir = setup(test_dir("address"), true, "[tui]\nkeys = \"vim\"\nicons = \"nerd\"\n");
    let own = ["j".repeat(18).as_str(), "\n"].concat();
    let mut a = press(app("zh", &dir), &own);
    find(&a.frame().0, "例如：relay");
    a = press(a, "relay\njjjj\n");
    let rows = a.frame().0;
    for s in ["❯ 地址", "例如：https://api.example.com/v1", "请填写地址", "OpenAI 兼容"] {
        find(&rows, s);
    }
    assert!(a.job.is_none());
    press(a, "\x1b");
    let kept = std::fs::read_to_string(dir.join(".setup/config.toml")).unwrap();
    assert!(kept.contains("[providers.relay]\ndriver = \"openai-chat\"\n"), "{kept}");
    for (code, said, at, asks) in [("zh", "无法获取模型列表：HTTP 404: 没有😀", "❯ 模型名称", true), ("en", "Cannot get the model list: HTTP 401: no", "❯ Key", false)] {
        let mut a = press(app(code, &dir), "\n");
        a.said = (said.into(), false);
        let mut p = a.prov.take().unwrap();
        a.tested(&mut p, false);
        a.prov = Some(p);
        let rows = a.frame().0;
        find(&rows, at);
        assert_eq!(rows.iter().any(|l| l.text.contains(say::ASKS.get().split_at(12).0)), asks, "{code}");
    }
}

/// 密钥一栏填 `$变量名`：存成 `key = { env = "…" }`，和选了环境变量再填名字一字不差，配置程序里、引导里、自己填的一家都行。没有设置的变量说出是哪一个，
/// 照样能存。`$` 后面不是变量名的、前面多写了一个 `$` 的是密钥。
#[test]
fn a_key_written_as_a_variable_is_read_from_the_environment() {
    let _back = table::Back;
    for (i, (keys, env, secret, said)) in [
        ("$PATH", "PATH", "", ""),
        (" $PA\tTH ", "PATH", "", ""),
        ("$MI_AGENT_NOT_SET", own!("NOT_SET"), "", "未设置环境变量 MI_AGENT_NOT_SET"),
        ("$sk-abc", "", "$sk-abc", ""),
        ("$1abc", "", "$1abc", ""),
        ("$", "", "$", ""),
        ("$$PATH", "", "$PATH", ""),
        ("$$$PATH", "", "$$PATH", ""),
        ("a$PATH", "", "a$PATH", ""),
    ]
    .into_iter()
    .enumerate()
    {
        for fresh in [true, false] {
            let dir = setup(test_dir(&["dollar", &decimal(i), if fresh { "n" } else { "o" }].concat()), false, "[tui]\nkeys = \"vim\"\n[providers.relay]\nbase_url = \"https://h/v1\"\nkey = { secret = \"relay\" }\n");
            let mut a = app("zh", &dir);
            a.open_providers(None, 0);
            // 新加的直接填密钥；改一家的，从名称那一行走到密钥。
            a = press(a, if fresh { "ajjj\n" } else { "\njjjj\n" });
            find(&a.frame().0, "┃ 密钥");
            a = press(a, keys);
            a = press(a, "\n");
            let shown = a.frame().0;
            if !said.is_empty() {
                find(&shown, said);
            }
            if !fresh && !env.is_empty() && said.is_empty() {
                find(&shown, env);
            }
            if a.prov.as_ref().is_some_and(|p| p.over.is_some()) {
                a = press(a, "s");
            }
            assert!(a.prov.as_ref().unwrap().over.is_none(), "{keys} {fresh}");
            let [config, secrets] = ["config.toml", "secrets.toml"].map(|f| std::fs::read_to_string(dir.join(f)).unwrap());
            let id = if fresh { "deepseek" } else { "relay" };
            let line = if env.is_empty() { format!("key = {{ secret = \"{id}\" }}") } else { format!("key = {{ env = \"{env}\" }}") };
            assert!(config.contains(&line), "{keys} {fresh}：{config}");
            assert_eq!(secrets.contains(&["= \"", secret, "\""].concat()), !secret.is_empty(), "{keys} {fresh}：{secrets}");
            assert!(!secrets.contains("PATH") || !secret.is_empty(), "变量名没有当成密钥存下");
        }
    }
    // 引导里自己填的一家：变成变量名一行，认证也看得见，改得回密钥。
    let dir = setup(test_dir("dollar-guide"), true, "[tui]\nkeys = \"vim\"\nicons = \"nerd\"\n");
    let own = ["j".repeat(18).as_str(), "\nrelay\nj\nhttps://h/v1\nj\n$MI_AGENT_NOT_SET\n"].concat();
    let mut a = press(app("zh", &dir), &own);
    let rows = a.frame().0;
    for s in ["未设置环境变量 MI_AGENT_NOT_SET", "❯ 变量名"] {
        find(&rows, s);
    }
    a = press(a, "kl");
    find(&a.frame().0, "❯ 认证");
    press(press(a, "hj"), "\x1b");
    let kept = std::fs::read_to_string(dir.join(".setup/config.toml")).unwrap();
    assert!(kept.contains("key = { env = \"MI_AGENT_NOT_SET\" }"), "{kept}");
}

/// 取到了列表、却没有密钥的：选不了，下面写着为什么，按 `Enter` 也不走；取到了几个写在列表上面，不盖住它。
#[test]
fn a_model_that_cannot_be_used_says_why() {
    let _back = table::Back;
    let dir = setup(test_dir("unusable"), true, "[tui]\nkeys = \"vim\"\nicons = \"nerd\"\n[providers.relay]\nbase_url = \"https://h/v1\"\nkey = { env = \"MI_AGENT_NOT_SET\" }\n");
    let mut a = app("zh", &dir);
    a = fetched(a, "✓ 连接成功，找到 30 个模型");
    for keys in ["jj", "\n"] {
        a = press(a, keys);
        let rows = a.frame().0;
        for s in ["✓ 连接成功，找到 30 个模型", "❯ 组织三/很长很长的模型名-2", "未设置密钥"] {
            find(&rows, s);
        }
    }
    assert!(a.guide.is_some() && a.conf.chat.is_empty());
    find(&press(a, "/没有的").frame().0, "没有匹配的模型");
}

/// 引导里填好密钥、测试通过了，说了 `said`：到了选模型的一屏。
fn fetched(mut a: App, said: &str) -> App {
    let mut p = a.prov.take().unwrap();
    p.over = Some(Sheet::Form(p.guided(&a.conf, "relay")));
    a.said = (said.into(), true);
    a.tested(&mut p, true);
    a.prov = Some(p);
    a
}

/// 引导里选模型：名字写全，斜杠和它前面的写暗；露几个和窗口一样高，上面、下面写着还有几个；底部写停着的那个的资料；搜的时候光标在
/// 铺着底色的一格里。换了一家，上面不再写着前一家取到了几个。
#[test]
fn the_guide_lists_the_models_and_says_what_the_chosen_one_is() {
    let _back = table::Back;
    let dir = setup(test_dir("models"), true, &["[tui]\nkeys = \"vim\"\nicons = \"nerd\"\n", PROVIDERS].concat());
    for (code, search, more, facts) in [
        ("zh", "搜索模型", ["↑ 还有 ", "↓ 还有 "], "上下文 128k · 支持图片 · 强度 low 到 high"),
        ("en", "Search models", ["↑ ", "↓ "], "128k context · images · effort low to high"),
    ] {
        let mut a = fetched(app(code, &dir), "✓ 取到了");
        a.prov.as_mut().unwrap().at[2] = 15;
        // 60 列时英文的按键占两行。
        for (w, h, want) in [(120, 50, 16), (100, 30, 13), (80, 24, 7), (60, 20, 6 - (code == "en") as usize), (43, 16, 1)] {
            (a.w, a.h) = (w, h);
            let rows = a.frame().0;
            let lines: Vec<_> = rows.iter().map(|l| l.text.trim()).collect();
            let left = |s: &str| lines.iter().find_map(|l| l.strip_prefix(s)).map_or(0, |n| fmt::parse_u64(n.split(' ').next().unwrap()).unwrap() as usize);
            let shown = lines.iter().filter(|l| l.trim_start_matches("❯ ").starts_with("组织")).count();
            // 自己加的一个也在里面。
            assert_eq!(left(more[0]) + shown + left(more[1]), 31, "{code} {w}×{h}\n{}", lines.join("\n"));
            assert_eq!(shown, want, "{code} {w}×{h}");
            let (y, x, _) = find(&rows, "❯ 组织");
            let at = |x: usize| cells(&rows[y])[x].1;
            assert_eq!([at(x + 2), at(x + 8), at(x + 9)], [Sty { bg: HERE, ..theme::DIM }, Sty { bg: HERE, ..theme::DIM }, Sty { bg: HERE, ..Sty::of(Role::Chip) }]);
            assert_eq!(rows.iter().any(|l| l.text.contains(facts)), w >= 60, "{code} {w}×{h}\n{}", lines.join("\n"));
        }
        (a.w, a.h) = (80, 24);
        let rows = a.frame().0;
        let ((y, x, dark), said) = (find(&rows, search), find(&rows, "✓ 取到了"));
        assert_eq!((dark, said.0 + 2, find(&rows, facts).1), (theme::DIM, y, x));
        let field = |rows: &[Line]| cells(&rows[y])[x + text::width(search) + 2].1.bg;
        assert_eq!(field(&rows), Bg::Shade);
        // 搜到的变少了，搜索框还在原来那一行。
        a = press(a, "/型名-2");
        assert_eq!(find(&a.frame().0, search).0, y);
        a = press(a, "没有的");
        assert_eq!(find(&a.frame().0, search).0, y);
        a = press(a, "\x1b/型");
        let (rows, cursor) = a.frame();
        assert_eq!((find(&rows, search).2, field(&rows)), (bold(Role::Accent), HERE));
        assert_eq!(cursor.unwrap(), ((x + text::width(search) + 4) as u16, y as u16));
        // 搜的时候能选，写的和不搜时一样叫「选择」；搜完按 `Esc` 就回到供应商，不用按两次。
        for s in if code == "zh" { ["Ctrl+J/K 选择", "Esc 取消"] } else { ["Ctrl+J/K choose", "Esc cancel"] } {
            find(&rows, s);
        }
        for (key, at) in [('j', 1), ('j', 2), ('k', 1)] {
            a.key(Key::Char(key), CTRL);
            let p = a.prov.as_ref().unwrap();
            assert_eq!((p.at[2], p.find.text()), (at, "型"));
        }
        // 再按 `/` 是从头打，上次搜的不留着。
        a = press(a, "\n/");
        let p = a.prov.as_ref().unwrap();
        assert!(p.typing && p.find.is_empty() && p.rows.len() == 31);
        a = press(a, "型\n\x1b");
        let p = a.prov.as_ref().unwrap();
        assert!(matches!(p.over, Some(Sheet::Vendors(_))) && p.find.is_empty() && p.rows.len() == 31);
        a = press(a, "\n");
        assert!(a.prov.as_ref().unwrap().met.is_empty());
    }
}

/// 主菜单照旧版：一项两行，中间不空；第二行是这一页里的几组。底色铺到最宽的一行后面，至少 46 列。不写停在第几项。
#[test]
fn the_menu_says_what_each_page_has() {
    let _back = table::Back;
    let dir = setup(test_dir("menu"), false, PROVIDERS);
    for (code, has) in [
        ("zh", ["界面、新会话、压缩、后台命令、消息", "显示、时间线", "供应商、默认模型、模型分级", "AI 提示词、用户提示词", "新建、编辑、删除", "联网、拦截危险命令", "技能的说明、开关"]),
        ("en", ["Interface, New conversations, Compaction, Background commands, Messages", "Display, Timeline", "Providers, default models, model tiers", "AI prompt, User prompt", "Create, edit, delete", "Web, blocking dangerous commands", "Skill descriptions, on/off"]),
    ] {
        let mut a = app(code, &dir);
        (a.w, a.h, a.tab) = (100, 30, 1);
        let rows = a.frame().0;
        let (y, x, _) = find(&rows, has[0]);
        assert_eq!(has.map(|s| find(&rows, s).0), [0, 2, 4, 6, 8, 10, 12].map(|n| y + n));
        for (k, l) in rows.iter().enumerate() {
            let on = cells(l).iter().filter(|c| c.1.bg == HERE).count();
            assert_eq!(on, if k == y + 1 || k == y + 2 { 46.max(text::width(has[0]) + 4) } else { 0 }, "{code} {k}");
        }
        assert_eq!(cells(&rows[y - 1])[x].1, theme::TEXT);
        assert!(!rows.iter().any(|l| l.text.contains("/7")), "{code}");
    }
}

/// 预设的窗照旧版：工具、技能一列，环境信息、记忆一列，组名后面是开着几样、一共几样；停着的只铺那一格，右上角是它在配置里的键；开着的勾亮着，关着的整格暗。
/// 名单里写着、这个程序没有的在最后。放不下两列的排成一列，按键里就没有换列。
#[test]
fn a_preset_shows_what_it_turns_on() {
    let _back = table::Back;
    let dir = setup(test_dir("preset"), false, "features.skill-web = false\n[presets.\"只看😀\"]\nunlisted = \"off\"\n[presets.\"只看😀\".features]\nview = true\nenv-time = false\nremind = true\nskill-pdf = true\nskill-gone = false\n");
    let dir = skilled(dir, &[SKILLED[0], SKILLED[2], ("web", "---\ndescription: 上网\n---\n")]);
    let mut a = wide(&dir, PRESETS, 0);
    assert!(a.open_preset("edit", "只看😀"));
    let rows = a.frame().0;
    let (y, x, title) = find(&rows[..find(&rows, "名称").0], "只看😀");
    assert_eq!((x, title), (15, Sty { bg: Bg::Shade, ..bold(Role::Accent) }), "{y}");
    // 停在名称上：整行铺着。窗的左右可能露出后面的一页停着的那一行。
    let (y, ..) = find(&rows, "┃ 名称  只看😀");
    assert_eq!(cells(&rows[y])[11..89].iter().map(|c| c.1.bg == HERE).collect::<Vec<_>>(), [&[false; 2][..], &[true; 74], &[false; 2]].concat());
    let facts = preset::KEYS.lines().filter(|k| k.starts_with("env-")).count();
    let tools = preset::KEYS.lines().filter(|k| *k != "shell").count() - facts - 1;
    let (y, x, group) = find(&rows, "可用的工具  ");
    assert_eq!((x, group), (15, Sty { bg: Bg::Shade, ..bold(Role::Chip) }));
    assert!(rows[y].text.contains(&*fmt::fill("可用的工具  1/@ ", &[N(tools as u64)])), "{}", rows[y].text);
    let (_, right, _) = find(&rows[y..=y], &fmt::fill("注入环境信息  @/@", &[N(facts as u64 - 1), N(facts as u64)]));
    assert_eq!(find(&rows, "[*] 多模态"), (y + 1, 15, Sty { bg: Bg::Shade, ..Sty::of(Role::Accent) }));
    assert_eq!(find(&rows, "多模态").2.role, Role::Chip);
    assert_eq!(find(&rows, "[ ] 定时触发"), (y + 2, 15, Sty { bg: Bg::Shade, ..theme::DIM }));
    assert_eq!(find(&rows, "[ ] 时间"), (y + 1, right, Sty { bg: Bg::Shade, ..theme::DIM }));
    // 技能：照 `unlisted` 都关着，写明了的开着；在技能页关掉的注一句，读不成的不列。写着、文件夹里没有的在最后。
    assert_eq!(find(&rows, "技能  1/3").0, y + tools + 2);
    assert_eq!(find(&rows, "[*] 处理 PDF😀 "), (y + tools + 3, 15, Sty { bg: Bg::Shade, ..Sty::of(Role::Accent) }));
    assert_eq!(find(&rows, "[ ] 写技能 ").0, y + tools + 4);
    assert_eq!((find(&rows, "[ ] web  已在技能页关闭").0, find(&rows, "已在技能页关闭").2.role), (y + tools + 5, Role::Dim));
    assert_eq!((find(&rows, "记忆  1/1").1, find(&rows, "[*] 记忆").0), (right, y + facts + 3));
    assert_eq!(find(&rows, "[*] remind  已不存在，Enter 移除"), (y + facts + 5, right, Sty { bg: Bg::Shade, ..Sty::of(Role::Accent) }));
    assert_eq!(cells(&rows[y + facts + 5])[right + 12], ("已", Sty { bg: Bg::Shade, ..Sty::of(Role::Warn) }));
    assert_eq!(find(&rows, "[ ] skill-gone  已不存在").0, y + facts + 6);
    has(&rows, "j/k 选择 h/l 换列 空格 开关 Ctrl+A 全开/全关 Enter 编辑 d 删除 Esc 关闭");
    // 往下一样，再到右边同一行。
    for (keys, at, from, wide, key) in [("j", "┃ [*] 多模态", 13, right - 6, "view"), ("l", "┃ [ ] 时间", right - 2, right + 8, "env-time")] {
        a = press(a, keys);
        let rows = a.frame().0;
        let (here, x, _) = find(&rows, at);
        let ground: Vec<_> = cells(&rows[here]).iter().enumerate().filter(|c| c.1.1.bg == HERE).map(|c| c.0).collect();
        assert_eq!((here, x, ground), (y + 1, from, (from..wide).collect::<Vec<_>>()), "{}", rows[here].text);
        assert_eq!(find(&rows, key).1 + key.len(), 13 + 74);
    }
    a.w = 50;
    let rows = a.frame().0;
    let (y, x, _) = find(&rows, "┃ [ ] 时间");
    assert!(find(&rows, "注入环境信息").0 == y - 1 && rows[y - 2].text.trim().is_empty(), "{x}");
    has(&rows, "j/k 选择");
    assert!(!rows.iter().any(|l| l.text.contains("换列")));
}

/// MCP 页：一个一行，状态在前、网址在后，窄的窗口里截掉的是网址；底部的按键照停着的那一个。配置里没有服务的，主菜单不列它。
#[test]
fn the_mcp_page_lists_the_servers() {
    let _back = table::Back;
    let text = "[mcp.docs]\nurl = \"https://docs.example.com/mcp\"\n[mcp.notes]\ncommand = [\"x\"]\n[features]\nmcp-notes = false\n";
    let dir = setup(test_dir("servers"), false, text);
    let menu = |a: App| (0..7).fold((App { page: None, tab: 0, ..a }, Vec::new()), |(mut a, mut all), _| {
        let l = a.frame().0.into_iter().find(|l| l.text.contains('┃')).unwrap();
        all.push(l.text.trim().trim_start_matches("┃ ").to_owned());
        (press(a, "j"), all)
    }).1;
    assert_eq!(menu(wide(&dir, 0, 0))[5..], ["工具", "MCP"]);
    assert_eq!(menu(wide(&setup(test_dir("servers-none"), false, "[features]\nmcp-notes = false\n"), 0, 0))[5..], ["工具", "技能"]);
    let said = "2\tdocs\t1\t已登录 · 12 个工具 · https://docs.example.com/a/very/long/path/to/the/server/mcp\n1\tissues\t1\t登录已过期 · 尚未列出工具 · https://issues.example.com/mcp\n0\tnotes\t0\t在本机运行 · 1 个工具 · x\n!\t\t\t无法使用 mail，config.toml 第 9 行有误：😀\n";
    let mut a = wide(&dir, SERVERS, 0);
    a.page = Some(PAGES[SERVERS].2);
    a.servers = Some(servers::Page::read(said, "issues"));
    let rows = a.frame().0;
    let (y, x, _) = find(&rows, "┃ issues  开启  登录已过期 · 尚未列出工具 · https://issues.example.com/mcp");
    assert_eq!([find(&rows, "docs    开启  已登录 · 12 个工具 · "), find(&rows, "notes   关闭  在本机运行 · 1 个工具 · x")].map(|f| (f.0, f.1)), [(y - 1, x + 2), (y + 1, x + 2)]);
    assert_eq!((find(&rows, "notes").2, find(&rows, "无法使用 mail").2, find(&rows, "无法使用 mail").0), (theme::DIM, theme::ERROR, y + 3));
    has(&rows, "◉ MCP");
    has(&rows, "Enter 开关   l 登录   Esc 返回");
    has(&rows, "2/3");
    a = press(a, "j");
    has(&a.frame().0, "Enter 开关   Esc 返回");
    // 不能登录的，按了什么都不做。
    a = press(a, "l");
    assert!(a.child.is_none());
    a = press(a, "kk");
    (a.w, a.h) = (60, 24);
    let rows = a.frame().0;
    has(&rows, "Enter 开关   l 退出登录   Esc 返回");
    let (y, ..) = find(&rows, "┃ docs    开启  已登录 · 12 个工具 · https://docs.");
    assert!(rows[y].text.trim_end().ends_with('…'), "{}", rows[y].text);
    find(&rows, "登录已过期 · 尚未列出工具 · https://");
    // 退出登录先问，停在取消上。
    a = press(a, "l");
    let rows = a.frame().0;
    has(&rows, "退出登录 docs？");
    has(&rows, "[ 退出登录 ]");
    assert!(joined(&rows).contains("本机保存的令牌会被删除"));
    a = press(a, "\n");
    assert!(a.child.is_none() && !joined(&a.frame().0).contains("退出登录docs"));
    // 旁边没有那个程序的：照配置列出来，说为什么没有状态；开关照样能用。
    a.open_servers("notes");
    has(&a.frame().0, "┃ notes  关闭");
    assert!(joined(&a.frame().0).contains("无法运行程序mi-mcp"));
    a = press(a, "\n");
    has(&a.frame().0, "┃ notes  开启");
    assert!(!std::fs::read_to_string(dir.join("config.toml")).unwrap().contains("mcp-notes"));
    a = press(a, "q");
    assert!(a.page.is_none() && a.servers.is_none() && !a.quit);
}

/// 技能页照旧版：一个一行，名字、开关、说明各对齐，关着的名字暗；说明写不下的，停在那一行上时在下面写全；不能用的在最后，写着为什么。
#[test]
fn the_skills_page_lists_what_there_is() {
    let _back = table::Back;
    let text = "features.skill-web = false # 上网😀\nfeatures.skill-old = false\n";
    let dir = skilled(setup(test_dir("skills"), false, text), &[SKILLED[0], SKILLED[1], SKILLED[2], ("web", "---\ndescription: 上网\n---\n"), ("quiet", "---\ndescription: 点名才用\ndisable-model-invocation: true\n---\n")]);
    let mut a = wide(&dir, SKILLS, 0);
    a.open_skills();
    let rows = a.frame().0;
    let (y, x, _) = find(&rows, "┃ 共用技能    关闭  同时使用 ~/.agents/skills 中的技能");
    assert_eq!(cells(&rows[y]).iter().filter(|c| c.1.bg == HERE).count(), 80);
    // 照名字排，不照给人看的名字；自带的没有写进缓存目录也在。
    let all = ["处理 PDF😀  开启  读取、填写 PDF", "quiet       开启  对 AI 隐藏 · 点名才用", "写技能      开启  内置 · 在技能文件夹里写一个技能", "tidy        开启  很长的一句说明", "web         关闭  上网"];
    assert_eq!(all.map(|s| (find(&rows, s).0, find(&rows, s).1)), [2, 3, 4, 5, 6].map(|n| (y + n, x + 2)));
    let web = cells(&rows[y + 6]);
    assert_eq!([x + 2, x + 14, x + 20].map(|x| web[x].1), [theme::DIM, theme::TEXT.with(BOLD), theme::DIM]);
    assert_eq!(find(&rows, "quiet").2, theme::TEXT);
    let bad = [&*shell::short(&dir.join("skills").canonicalize().unwrap().join("坏的😀")), "：开头缺少 --- 包围的说明"].concat();
    assert!(joined(&rows).contains(&["无法使用", &bad].concat().replace(' ', "")));
    assert_eq!(rows[y + 8].spans.last().unwrap().1, theme::ERROR);
    has(&rows, "Enter 开关   Esc 返回");
    has(&rows, "1/6");
    assert!(!rows.iter().any(|l| l.text.contains("到这里结束")));
    // 停在写不下的一行上：下面写全。上面的一行都不挪。
    a = press(a, "jjjj");
    let now = a.frame().0;
    assert!(joined(&now).contains("到这里结束😀"));
    assert!((0..5).all(|k| now[y + 2 + k].text.replace('┃', " ").trim_end() == rows[y + 2 + k].text.trim_end()), "{}", all_of(&now));
    // 开关：关掉写一行，打开就去掉它；别的一个字节不变。
    let file = dir.join("config.toml");
    let read = || std::fs::read_to_string(&file).unwrap();
    a = press(a, " ");
    has(&a.frame().0, "┃ tidy        关闭");
    assert_eq!(read(), [text, "features.skill-tidy = false\n"].concat());
    a = press(a, "\n");
    has(&a.frame().0, "┃ tidy        开启");
    assert_eq!(read(), text);
    a = press(a, "jj\n");
    has(&a.frame().0, "┃ web         开启");
    assert_eq!(read(), "features.skill-old = false\n");
    a = press(a, "kkkkk\n");
    has(&a.frame().0, "┃ 共用技能    开启");
    assert!(read().ends_with("agents_dir = true\n"), "{}", read());
    a = press(a, " ");
    assert!(own::AGENTS_DIR.get() == 0 && !read().contains("agents_dir"), "{}", read());
    // 存不下的说为什么，还是原来的样子。
    std::fs::create_dir(dir.join("config.toml.new")).unwrap();
    a = press(a, "j\n");
    has(&a.frame().0, "┃ 处理 PDF😀  开启");
    has(&a.frame().0, "无法保存：");
    // 停着的一个被别的程序删掉了：停在原来那么远，不越过末尾。
    std::fs::remove_dir(dir.join("config.toml.new")).unwrap();
    a = press(a, "jjjj");
    std::fs::remove_dir_all(dir.join("skills")).unwrap();
    a = press(a, " ");
    has(&a.frame().0, "┃ 写技能    开启");
    a = press(a, "q");
    assert!(a.page.is_none() && a.skills.is_none() && !a.quit);
}

/// 很多个技能、很多个不能用的：停着的一行、它的说明总看得见，往下走时一行一行地挪；停在末一个上时，不能用的露得出来。
#[test]
fn many_skills_are_walked_through_line_by_line() {
    let _back = table::Back;
    let about = |i: usize| ["---\ndescription: ", &"很长的说明，".repeat(i % 7 * 4), "第", &decimal(i), "个结束😀\n---\n"].concat();
    let all: Vec<_> = (100..160).map(|i| (["s", &decimal(i)].concat(), about(i))).chain((0..5).map(|i| (["坏", &decimal(i)].concat(), String::new()))).collect();
    let dir = skilled(setup(test_dir("many-skills"), false, ""), &all.iter().map(|x| (&*x.0, &*x.1)).collect::<Vec<_>>());
    for (w, h) in [(80, 24), (60, 16), (120, 40)] {
        let mut a = wide(&dir, SKILLS, 0);
        (a.w, a.h) = (w, h);
        a.open_skills();
        let mut was = None;
        for k in 0..60 {
            a = press(a, "j");
            let rows = a.frame().0;
            let name = ["┃ s", &decimal(100 + k)].concat();
            let (y, ..) = find(&rows, &name);
            // 很矮的只写得下前几行。
            assert!(h < 20 || joined(&rows).contains(&["第", &decimal(100 + k), "个结束😀"].concat()), "{}", all_of(&rows));
            let step = was.map_or(0, |was: usize| y as isize - was as isize);
            assert!((0..=1).contains(&step), "{w}×{h} {name} {step}");
            was = Some(y);
        }
        a = press(a, "j");
        let rows = a.frame().0;
        has(&rows, "┃ 写技能");
        // 走到底了，下面不能用的几个尽量露出来：末一个还放不下的，它停在最上面。矮的放不放得下，看路径折成几行。
        let y = find(&rows, "┃ 写技能").0;
        assert!(joined(&rows).contains("坏4") || h < 40 && y < 4, "{w}×{h} {y}\n{}", all_of(&rows));
    }
}

/// 几行接起来，不要空格：折了行的一段也找得到。
fn joined(rows: &[Line]) -> String {
    rows.iter().flat_map(|l| l.text.split(' ')).collect()
}

fn all_of(rows: &[Line]) -> String {
    rows.iter().map(|l| &*l.text).collect::<Vec<_>>().join("\n")
}

fn has(rows: &[Line], s: &str) {
    assert!(rows.iter().any(|l| l.text.contains(s)), "{s}\n{}", all_of(rows));
}

/// 一家供应商都没有的，选默认模型的一屏里也能添加，画面上写着按哪个键；已经有了的不能。
#[test]
fn a_provider_can_be_added_where_the_default_model_is_chosen() {
    let _back = table::Back;
    for (name, text, adds) in [("none", "", true), ("some", PROVIDERS, false)] {
        let dir = setup(test_dir("choose").join(name), false, text);
        for (code, said) in [("zh", "尚未添加供应商，按 a 添加"), ("en", "No providers yet; press a to add one")] {
            let mut a = wide(&dir, 2, 0);
            opt::LANGUAGE.set(tx::language(code).unwrap());
            a.w = 80;
            a.open_providers(Some(&MODELS[0]), 2);
            assert_eq!(a.frame().0.iter().any(|l| l.text.contains(said)), adds);
            a = press(a, "a");
            assert_eq!(matches!(a.prov.as_ref().unwrap().over, Some(Sheet::Vendors(0))), adds);
        }
    }
}

/// 「更多供应商…」：打的字在名称、编号里都找，不分大小写；引导里用方向键的，打开就在搜，`Enter` 选、`Esc` 关；别的要先按 `/`，`Enter` 收起，
/// `Esc` 先清掉搜的字再关。配置程序里末尾是「自定义…」，引导里没有。
#[test]
fn every_provider_in_the_catalog_can_be_searched() {
    let _back = table::Back;
    let dir = setup(test_dir("more-all"), false, &["[tui]\nkeys = \"vim\"\n", PROVIDERS].concat());
    let draft = |keys: &str| setup(test_dir(&["more-guide-", keys].concat()), true, &["[tui]\nkeys = \"", keys, "\"\nicons = \"nerd\"\n"].concat());
    let seen = |a: &mut App| {
        let rows = a.frame().0;
        let names: Vec<_> = ["302.AI", "Azure", "DeepSeek", "xAI", "名字很长", "自定义…"].into_iter().filter(|s| rows.iter().any(|l| l.text.contains(s))).collect();
        names.join(" ")
    };
    let open = |dir: &std::path::Path, keys: &str| {
        let mut a = app("zh", dir);
        (a.w, a.h) = (100, 40);
        if a.guide.is_none() {
            a.show(1, 0);
        }
        a = press(a, keys);
        // 旁边没有 `mi`：说出来，不去等。
        find(&a.frame().0, "程序 mi 不存在");
        assert!(a.job.is_none());
        a.prov.as_mut().unwrap().list_all(NAMES);
        a
    };
    let mut a = open(&dir, &["a", &"j".repeat(18), "\n"].concat());
    let rows = a.frame().0;
    for s in ["添加供应商", "/ 按名称或编号搜索", "┃ 302.AI", "1/6", "/ 搜索", "已添加"] {
        assert!(rows.iter().any(|l| l.text.contains(s)), "{s}");
    }
    assert_eq!(seen(&mut a), "302.AI Azure DeepSeek xAI 名字很长 自定义…");
    // 环境变量叫什么不算，那不是写在屏幕上的。
    a = press(a, "/_KEY");
    assert_eq!(seen(&mut a), "自定义…");
    a = press(a, "\x1b");
    // 没有在搜的，单独的字母不是打字。
    a = press(a, "jj/AI");
    assert_eq!(seen(&mut a), "302.AI xAI 自定义…");
    a = press(a, "\n");
    find(&a.frame().0, "/ AI");
    a = press(a, "j");
    find(&a.frame().0, "┃ xAI");
    a = press(a, "\x1b");
    assert_eq!(seen(&mut a), "302.AI Azure DeepSeek xAI 名字很长 自定义…");
    a = press(a, "/azure\x1b/没有的");
    assert_eq!(seen(&mut a), "自定义…");
    find(&a.frame().0, "没有匹配的供应商");
    a = press(a, "\n\n");
    find(&a.frame().0, "┃ 编号");
    // 粘贴也是搜。
    let mut a = open(&dir, &["a", &"j".repeat(18), "\n"].concat());
    a.prov.as_mut().unwrap().paste(" x\nai ");
    find(&a.frame().0, "没有匹配的供应商");
    a.prov.as_mut().unwrap().paste("\t");
    a = press(a, "\x1b/xai\n\x1b\x1b");
    assert!(a.prov.as_ref().unwrap().over.is_none());

    // 名单来以前按过上下的，停在「自定义…」上不动；没有碰过的落在第一家（同旧版）。来以前就在搜的，落在搜到的第一家。
    for (keys, at) in [("", "┃ 302.AI"), ("j", "┃ 自定义…"), ("k", "┃ 自定义…"), ("j/deep", "┃ DeepSeek")] {
        let a = open(&dir, &["a", &"j".repeat(18), "\n", keys].concat());
        find(&{ a }.frame().0, at);
    }

    // 引导里没有「自定义…」那一行：按过的也落在第一家。
    let mut a = open(&draft("arrows"), &["j".repeat(17).as_str(), "\n"].concat());
    a.key(Key::Down, 0);
    a.prov.as_mut().unwrap().list_all(NAMES);
    find(&a.frame().0, "┃ 302.AI");
    let mut a = open(&draft("arrows"), &["j".repeat(17).as_str(), "\n"].concat());
    a = press(a, "jq");
    find(&a.frame().0, "/ jq");
    let mut a = open(&draft("arrows"), &["j".repeat(17).as_str(), "\n"].concat());
    a = press(a, "deep");
    let rows = a.frame().0;
    find(&rows, "↑/↓ 选择   Enter 确定   Esc 取消");
    find(&rows, "/ deep");
    assert!(rows.iter().filter(|l| l.text.contains("自定义…")).count() < 2);
    a.key(Key::Enter, 0);
    assert!(matches!(&a.prov.as_ref().unwrap().over, Some(Sheet::Form(f)) if f.id == "deepseek" && f.twin.is_empty()));
    let mut a = open(&draft("arrows"), &["j".repeat(17).as_str(), "\n"].concat());
    a = press(a, "x\x1b");
    find(&a.frame().0, "❯ 更多供应商…");
    let mut a = open(&draft("vim"), &["j".repeat(17).as_str(), "\n"].concat());
    a = press(a, "j");
    find(&a.frame().0, "┃ Azure");
}

/// 鼠标停在哪一条上就选中哪一条，那一条不从鼠标底下挪走：几百行的列表里从上到下一行一行地停，屏幕上还是原来的几条。停在空白、标题、按键上的不变。
/// 填着字的不动。
#[test]
fn what_is_under_the_mouse_is_what_gets_chosen() {
    let _back = table::Back;
    let dir = skilled(setup(test_dir("hover"), false, &[CHAT, "[tui]\nkeys = \"vim\"\n", PROVIDERS, MINE].concat()), &SKILLED[..3]);
    let many: Vec<_> = (0..50).map(|i| ["s", &decimal(i)].concat()).collect();
    let many = skilled(setup(test_dir("hover-many"), false, ""), &many.iter().map(|n| (&**n, SKILLED[1].1)).collect::<Vec<_>>());
    let guide = |n: usize, text: &str| setup(test_dir(&["hover-guide-", &decimal(n)].concat()), true, text);
    let names: String = (0..90).map(|i| ["第", &decimal(i), "家😀\tid", &decimal(i), "\t\n"].concat()).collect();
    let open = |dir: &std::path::Path, keys: &str, (w, h): (usize, usize)| {
        let mut a = app("zh", dir);
        (a.w, a.h) = (w, h);
        // 从主菜单进去会重新读配置，读的不是这一份。
        match keys.strip_prefix("供应商") {
            Some(keys) => {
                a.tab = 2;
                a.show(VENDOR_SUB, 0);
                press(a, keys)
            }
            None => press(a, keys),
        }
    };
    let last = "j".repeat(18);
    let (icons, vendor) = ("[tui]\nkeys = \"vim\"\n", "[tui]\nkeys = \"vim\"\nicons = \"plain\"\n");
    let marked = |rows: &[Line]| (0..rows.len()).filter(|&y| rows[y].text.contains(['┃', '❯'])).collect::<Vec<_>>();
    // 哪一屏，按几下哪些键；至少有几行选得中。
    let all: [(&str, Option<App>, usize); 14] = [
        ("主菜单", Some(open(&dir, "", (100, 30))), 10),
        ("一页", Some(open(&dir, "j\n", (100, 40))), 5),
        ("矮的一页", Some(open(&dir, "\n", (60, 14))), 4),
        ("小窗", Some(open(&dir, "j\n\n", (100, 30))), 2),
        ("技能", Some(open(&dir, "jjjjjj\n", (100, 30))), 4),
        ("很多技能", Some(open(&many, &["jjjjjj\n", &last].concat(), (80, 24))), 8),
        ("供应商", Some(open(&dir, "供应商a", (100, 24))), 9),
        ("供应商的末尾", Some(open(&dir, &["供应商a", &last].concat(), (100, 24))), 9),
        ("更多供应商", Some(open(&dir, &["供应商a", &last, "\n"].concat(), (100, 30))), 9),
        ("在搜的更多供应商", Some(open(&dir, &["供应商a", &last, "\n/"].concat(), (100, 30))), 9),
        ("表单", Some(open(&dir, "供应商\n", (100, 30))), 3),
        ("引导的操作方式", Some(open(&guide(0, ""), "", (100, 30))), 2),
        ("引导的图标", Some(open(&guide(1, icons), "", (60, 20))), 2),
        ("引导的供应商", Some(open(&guide(2, vendor), "jjjjjjjjj", (80, 20))), 6),
    ];
    for (name, a, least) in all {
        let mut a = a.unwrap();
        if name.contains("更多") {
            a.prov.as_mut().unwrap().list_all(&names);
            a = press(a, if name.contains("搜") { "第" } else { "jjjjjjjjjjjjjjjjjjjjjjjj" });
        }
        a.said = ("说着的话😀".into(), true);
        let bare = |l: &Line| l.text.replace(['┃', '❯'], " ").trim_end().to_string();
        let (x, mut met) = (a.w / 2, 0);
        for y in 0..a.h {
            let was = a.frame().0;
            a.point(x, y, false);
            let now = a.frame().0;
            assert_eq!(a.said.0, "说着的话😀", "{name} {y}");
            if marked(&now).contains(&y) {
                met += 1;
                assert_eq!(bare(&now[y]), bare(&was[y]), "{name} {y}");
            } else {
                assert_eq!(marked(&now), marked(&was), "{name} {y}");
            }
        }
        assert!(met >= least, "{name}：{met}");
    }
    // 矮的引导去掉了几行空行，剩下的照样对得上：停在哪一行，标记就在哪一行，一行也不挪。
    for (n, text) in ["", icons].into_iter().enumerate() {
        let dir = guide(n + 3, text);
        let mut met = 0;
        for h in 8..24 {
            for y in 0..h {
                let mut a = open(&dir, "", (80, h));
                let was = a.frame().0;
                a.point(40, y, false);
                let now = a.frame().0;
                if marked(&now) != marked(&was) {
                    assert_eq!(marked(&now), [y], "{n} {h}");
                    met += 1;
                }
            }
        }
        assert!(met > 8, "{met}");
    }
    // 预设的窗：两列里的每一样都停得到。
    for (h, keys, least) in [(34, "", 10), (15, "jjjjjjjjjjjjjjj", 3)] {
        // 矮的只露出中间的几行。
        let mut a = open(&dir, "", (120, h));
        (a.page, a.tab) = (Some(PAGES[PRESETS].2), PRESETS);
        assert!(a.open_preset("edit", "b"));
        a = press(a, keys);
        let rows = a.frame().0;
        assert_eq!(rows.iter().any(|l| l.text.contains("名称")), keys.is_empty());
        let all: Vec<_> = rows.iter().enumerate().flat_map(|(y, l)| l.text.match_indices("[").map(move |(i, _)| (text::width(&l.text[..i]), y))).collect();
        assert!(all.iter().map(|p| p.0).collect::<std::collections::BTreeSet<_>>().len() == 2 && all.len() >= least, "{all:?}");
        for &(x, y) in all.iter().rev() {
            a.point(x + 4, y, false);
            let now = a.frame().0;
            // 矮的两边露出后面的一页，那里也有停着的。
            assert!(now[y].text.match_indices('┃').any(|(i, _)| text::width(&now[y].text[..i]) == x - 2), "{x} {}", now[y].text);
        }
    }
    // 三栏里停着不跟；正在填的一行不收。
    for (keys, seen) in [("供应商l", "┃"), ("供应商\nj\nabc", "abc")] {
        let mut a = open(&dir, keys, (100, 30));
        let was: Vec<_> = a.frame().0.iter().map(|l| l.text.to_string()).collect();
        assert!(was.iter().any(|l| l.contains(seen)), "{was:#?}");
        for y in 0..30 {
            a.point(50, y, false);
        }
        assert_eq!(a.frame().0.iter().map(|l| l.text.to_string()).collect::<Vec<_>>(), was, "{keys}");
    }
}

/// 点一下等于停过去再按 Enter：分页、三栏（先选中，再点才打开）、预设窗里的两列、按钮。双击的第二下不落在刚打开的那一页上。
#[test]
fn a_click_is_enter_on_what_is_under_it() {
    let _back = table::Back;
    let dir = setup(test_dir("click"), false, &[CHAT, PROVIDERS, MINE].concat());
    let press_at = |a: &mut App, x: usize, y: usize| {
        // 存一次配置就重新读一遍，间隔又是默认的。
        opt::DOUBLE_CLICK_MS.set(0);
        a.point(x, y, true);
    };
    let click = |a: &mut App, s: &str| {
        let (y, x, _) = find(&a.frame().0, s);
        press_at(a, x, y);
    };
    let new = || {
        let mut a = app("zh", &dir);
        (a.w, a.h) = (120, 34);
        a
    };
    let mut a = new();
    click(&mut a, "供应商和模型");
    assert_eq!((a.sub, a.prov.is_some()), (VENDOR_SUB, true));
    // 还没有画出新的一页，又点了一下：照原来那一页算的，不要。
    let mut b = new();
    let (y, x, _) = find(&b.frame().0, "通用");
    (0..2).for_each(|_| press_at(&mut b, x, y));
    assert!(b.page.is_some() && b.over.is_none());
    click(&mut a, "模型分级");
    assert_eq!(a.sub, TIER_SUB);
    click(&mut a, "默认模型");
    assert_eq!(a.sub, VENDOR_SUB + 1);
    click(&mut a, " 供应商 ");
    assert_eq!(a.sub, VENDOR_SUB);
    // 三栏。
    let mut a = new();
    a.tab = 2;
    a.show(VENDOR_SUB, 0);
    click(&mut a, "DeepSeek");
    let at = a.prov.as_ref().unwrap().at();
    assert!(at.0 == 0 && at.1 > 0 && a.prov.as_ref().unwrap().over.is_none(), "{at:?}");
    click(&mut a, "DeepSeek");
    assert!(matches!(&a.prov.as_ref().unwrap().over, Some(Sheet::Form(f)) if f.id == "deepseek"));
    find(&a.frame().0, "编辑供应商 · DeepSeek");
    // 改不了的编号点不动；填着一行时点别的一行，先收下。
    let was = a.frame().0;
    click(&mut a, "编号");
    assert_eq!(a.frame().0.len(), was.len());
    click(&mut a, "显示名称");
    a = press(a, "甲😀");
    // 正在填的，鼠标经过别的行不走开。
    let (y, x, _) = find(&a.frame().0, "地址");
    a.point(x, y, false);
    find(&a.frame().0, "┃ 显示名称");
    // 点正在填的那一行，接着填。
    click(&mut a, "显示名称");
    a = press(a, "乙");
    click(&mut a, "地址");
    find(&a.frame().0, "甲😀乙");
    find(&a.frame().0, "┃ 地址");
    click(&mut a, "[ 取消 Esc ]");
    assert!(a.prov.as_ref().unwrap().over.is_none());
    // 小窗外面的点不到；在填一行字的，点哪里都不算。
    let mut a = new();
    click(&mut a, "通用");
    let items = PAGES[0].2;
    let num = items.iter().find(|i| matches!(i.how, How::Num(..))).unwrap();
    click(&mut a, num.name.get());
    assert!(matches!(a.over, Some(Over::Num(..))));
    for y in 0..34 {
        press_at(&mut a, 60, y);
        press_at(&mut a, 12, y);
    }
    assert!(matches!(a.over, Some(Over::Num(..))));
    // 技能页点一下就换，可以接着点别的一个；点进这一页的那一下，双击的第二下不算。
    let mut a = new();
    click(&mut a, "技能的说明、开关");
    let shared = find(&a.frame().0, "共用技能");
    a.point(shared.1, shared.0, true);
    assert!(a.skills.is_some() && own::AGENTS_DIR.get() == 0);
    std::thread::sleep(core::time::Duration::from_millis(opt::DOUBLE_CLICK_MS.get() as u64 + 20));
    for (name, want) in [("写技能", "┃ 写技能    关闭"), ("共用技能", "┃ 共用技能  开启"), ("写技能", "┃ 写技能    开启"), ("共用技能", "┃ 共用技能  关闭")] {
        let (y, x, _) = find(&a.frame().0, name);
        a.point(x, y, true);
        has(&a.frame().0, want);
    }
    // 预设的名称填到一半的，点下面的开关不算。
    let mut a = new();
    assert!(a.open_preset("edit", "b"));
    a = press(a, "\n");
    assert!(a.presets.as_ref().unwrap().naming());
    let was = a.text.clone();
    let all: Vec<_> = a.frame().0.iter().enumerate().filter_map(|(y, l)| Some((text::width(&l.text[..l.text.find('[')?]), y))).collect();
    assert!(all.len() > 5);
    for (x, y) in all {
        press_at(&mut a, x + 4, y);
        assert!(a.presets.as_ref().unwrap().naming() && a.text == was, "{x} {y}");
        a.frame();
    }
    // 习惯双击的。
    let mut a = new();
    click(&mut a, "通用");
    opt::DOUBLE_CLICK_MS.set(5000);
    for y in 0..34 {
        a.frame();
        a.point(60, y, true);
    }
    assert!(a.page.is_some() && a.over.is_none());
}

/// 输入类型的两格各点各的，不用先按左右键；点这一行别的地方，换的是停着的那一格。停在别的行上时，头一下只走到这一行：那时还没有画出停在哪一格。
#[test]
fn a_click_ticks_the_one_under_it() {
    let _back = table::Back;
    let dir = setup(test_dir("click-ticks"), false, "[providers.relay]\nbase_url = \"http://127.0.0.1:9/v1\"\nmodels.\"看图😀\".inputs = [\"text\", \"image\"]\n");
    for (lang, [words, image, inputs, heat]) in [("zh", ["文字", "图像", "输入类型", "温度"]), ("en", ["Text", "Images", "Input types", "Temperature"])] {
        for w in [120, 50] {
            let mut a = app(lang, &dir);
            (a.w, a.h, a.tab) = (w, 34, 2);
            a.show(VENDOR_SUB, 0);
            a = press(a, "ll\n");
            let click = |a: &mut App, s: &str| {
                let (y, x, _) = find(&a.frame().0, s);
                opt::DOUBLE_CLICK_MS.set(0);
                a.point(x, y, true);
            };
            let shows = |a: &mut App, on: [bool; 2], at: usize| {
                let rows = a.frame().0;
                let all = [words, image];
                let shown = [0, 1].map(|k| [if on[k] { "[*] " } else { "[ ] " }, all[k]].concat());
                find(&rows, &shown.join("  "));
                assert_eq!([0, 1].map(|k| find(&rows, &shown[k]).2.attr & UNDER != 0), [0, 1].map(|k| k == at), "{lang} {w}");
            };
            // 鼠标刚到、还没有画过的那一下也一样。
            opt::DOUBLE_CLICK_MS.set(0);
            let (y, x, _) = find(&a.frame().0, image);
            a.point(x, y, false);
            a.point(x, y, true);
            shows(&mut a, [true, true], 0);
            click(&mut a, image);
            shows(&mut a, [true, false], 1);
            click(&mut a, words);
            // 最后一格也去掉了，照资料：没有资料的都勾着。
            shows(&mut a, [true, true], 0);
            click(&mut a, words);
            shows(&mut a, [false, true], 0);
            click(&mut a, inputs);
            shows(&mut a, [true, true], 0);
            click(&mut a, image);
            shows(&mut a, [true, false], 1);
            // 没有画过的时候从别的行绕回来再点：只走回这一行，不点错。
            let at = |a: &mut App, s: &str| find(&a.frame().0, s);
            let (other, back) = (at(&mut a, heat), at(&mut a, words));
            for (y, x, press) in [(other.0, other.1, false), (back.0, back.1, false), (back.0, back.1, true)] {
                a.point(x, y, press);
            }
            shows(&mut a, [true, false], 0);
            a = press(a, "l");
            // 上下的行照样点得准；回来时从头一格起。
            click(&mut a, heat);
            find(&a.frame().0, &["┃ ", heat].concat());
            a = press(a, "\x1b");
            click(&mut a, image);
            shows(&mut a, [true, false], 0);
        }
    }
}

/// 存过一次以后重新读的、接着存的，还是自己这一份：测试不碰跑它的人的配置。
#[test]
fn what_is_changed_goes_back_to_where_it_was_read() {
    let _back = table::Back;
    let dir = setup(test_dir("own"), false, &[CHAT, PROVIDERS].concat());
    let mut a = PAGES.iter().enumerate().find_map(|(tab, p)| Some(wide(&dir, tab, p.2.iter().position(|i| i.key == "tui.theme_background")?))).unwrap();
    let read = || std::fs::read_to_string(dir.join("config.toml")).unwrap();
    let was = read();
    for keys in ["\nj\n", "\nk\n"] {
        let before = read();
        a = press(a, keys);
        assert_ne!(read(), before);
        assert_eq!(a.conf.dir.as_deref(), Some(&*dir));
    }
    assert!(read().starts_with(&was) && a.conf.chat.starts_with("relay/"));
}

/// 引导的完成页，模型和预设下面、「开始对话」上面写着怎样打开命令列表和查看按键，窄的窗口里折行，不丢字；装好了 shell 集成的、没有存成的，说的话照样在下面。
/// 小得放不下的，先让出这一行：按钮和说的话还在。
#[test]
fn the_last_page_of_the_guide_says_where_the_commands_and_keys_are() {
    let _back = table::Back;
    let dir = setup(test_dir("guide-end"), true, &["[tui]\nkeys = \"vim\"\nicons = \"plain\"\n", PROVIDERS, CHAT].concat());
    for (code, _) in (1..).map_while(say::language) {
        let mut a = press(app(code, &dir), "j\njjj\n\n");
        // 直接在终端里运行测试程序的，和自己运行配置程序一样：写的是「保存并退出」，没有这一行。
        let alone = sys::leads();
        let (tip, start) = (say::DONE_IS.get(), format!("❯ {}", if alone { say::END } else { say::START }.get()));
        assert!(["/", "/help"].iter().all(|c| tip.split(' ').any(|w| w.trim_end_matches(',').ends_with(c))), "{tip}");
        for (said, ok) in [("", false), ("装到了 ~/.zshrc😀", true), ("无法保存😀", false)] {
            a.said = (said.into(), ok);
            for (w, h) in [(100, 30), (80, 24), (60, 12), (30, 18), (24, 10), (20, 10)] {
                (a.w, a.h) = (w, h);
                let rows = a.frame().0;
                let y = rows.iter().position(|l| l.text.contains(&start)).unwrap_or_else(|| panic!("{code} {w}x{h}"));
                let [above, below] = [&rows[..y], &rows[y + 1..]].map(|r| r.iter().map(|l| l.text.trim()).collect::<String>().replace(' ', ""));
                assert!(below.contains(&said.replace(' ', "")), "{code} {w}x{h} {below}");
                assert!(h < 12 || above.contains(&tip.replace(' ', "")) != alone, "{code} {w}x{h} {above}");
            }
        }
    }
}

/// 自己的配置是 `own`，共用的是 `user`、密钥是 `keys`；共用的 `second` 有三个模型。
fn shared(name: &str, own: &str, user: &str, keys: &str) -> PathBuf {
    let dir = setup(test_dir(name), false, &["[tui]\nkeys = \"vim\"\n", own].concat());
    for (file, text) in [("user/config.toml", user), ("user/secrets.toml", keys), ("cache/models/second.tsv", "甲😀\n乙\n丙\n")] {
        std::fs::create_dir_all(dir.join(file).parent().unwrap()).unwrap();
        std::fs::write(dir.join(file), text).unwrap();
    }
    dir
}
const RELAY: &str = "[providers.relay]\nname = \"公司里的\"\nbase_url = \"https://relay.example.com/v1\"\nkey = { secret = \"relay\" }\n";
const TWO: &str = "[providers.relay]\nname = \"共用的中转站\"\nbase_url = \"https://shared.example.com/v1\"\n[providers.second]\nname = \"共用的一家😀\"\nbase_url = \"https://second.example.com/v1\"\ndriver = \"openai-chat\"\n[providers.second.models.\"一起写在那里的\"]\nadded = true\n[providers.third]\nbase_url = \"https://third.example.com/v1\"\n";
const KEYS: &str = "second = \"sk-common-abcdefgh7788\"\ntavily = \"sk-not-a-provider\"\n";

/// 头一栏从栏名下面起的几行，后面的空行不要。
fn vendors_in(rows: &[Line], from: usize, w: usize) -> Vec<String> {
    let head = rows.iter().position(|l| l.text.trim_start().starts_with("供应商") && !l.text.contains('│')).unwrap();
    let mut all: Vec<_> = rows[head + 2..].iter().take_while(|l| !l.text.contains('─')).map(|l| cells(l).iter().skip(from).take(w).map(|c| c.0).collect::<String>().trim_end().to_string()).collect();
    while all.last().is_some_and(|l| l.is_empty()) {
        all.pop();
    }
    all
}

/// 只写在共用的配置里的几家另成一组，写着它们从哪来；两边都有的在上面，只有密钥的不列。标题和空行停不住，点了也没有用。
#[test]
fn what_programs_share_is_a_group_of_its_own() {
    let _back = table::Back;
    let own = [RELAY, "[providers.mine]\nbase_url = \"https://mine.example.com/v1\"\n[models]\nchat = \"relay/m\"\n"].concat();
    let dir = shared("grouped", &own, TWO, KEYS);
    let open = |dir: &std::path::Path, (w, h): (usize, usize)| {
        let mut a = wide(dir, 2, 0);
        (a.w, a.h) = (w, h);
        a.show(1, 0);
        a
    };
    let mut a = open(&dir, (100, 30));
    let rows = a.frame().0;
    let squeezed = |rows: &[Line]| vendors_in(rows, 10, 28).iter().map(|l| l.split_whitespace().collect::<Vec<_>>().join(" ")).collect::<Vec<_>>();
    assert_eq!(squeezed(&rows)[..], ["┃ 公司里的 30", "mine 0", "", "系统共用", "共用的一家😀 4", "third 0"], "{}", joined(&rows));
    let (y, x, sty) = find(&rows, "系统共用");
    assert_eq!((x, sty), (12, theme::DIM));
    assert!(cells(&rows[y - 1])[10..38].iter().all(|c| c.0 == " "));
    // 往下走跳过标题，到底了就停在那里；底部的按键跟着换。
    let mut names = Vec::new();
    for _ in 0..5 {
        let rows = a.frame().0;
        let here = squeezed(&rows).into_iter().find(|l| l.starts_with('┃')).unwrap();
        assert_eq!(all_of(&rows).contains("d 删除"), !here.contains("共用") && !here.contains("third"), "{here}");
        names.push(here);
        a = press(a, "j");
    }
    assert_eq!(names, ["┃ 公司里的 30", "┃ mine 0", "┃ 共用的一家😀 4", "┃ third 0", "┃ third 0"]);
    a = press(a, "k");
    // 一共几家、停在第几家，标题不算。
    has(&a.frame().0, "3/4");
    // 鼠标：点哪一家就选中哪一家，标题、空行不动。
    let first = a.frame().0.iter().position(|l| l.text.contains("公司里的")).unwrap();
    for (from, start) in [(0, 0), (3, 3)] {
        for (y, want) in [(0, Some(0)), (1, Some(1)), (2, None), (3, None), (4, Some(2)), (5, Some(3)), (6, None)] {
            let mut a = press(open(&dir, (100, 30)), &"j".repeat(from));
            a.frame();
            opt::DOUBLE_CLICK_MS.set(0);
            a.point(15, first + y, true);
            let p = a.prov.as_ref().unwrap();
            assert_eq!((p.at().1, p.over.is_some()), (want.unwrap_or(start), want == Some(start)), "{from} {y}");
        }
    }
    let mut a = open(&dir, (100, 30));
    for want in [1, 2, 3, 3] {
        a.wheel(1);
        assert_eq!(a.prov.as_ref().unwrap().at().1, want);
    }
    // 右边照常列它的模型；按了 `d` 的说一句，什么都不改。
    let was = std::fs::read(dir.join("config.toml")).unwrap();
    let mut a = press(open(&dir, (100, 30)), "jjd");
    let rows = a.frame().0;
    ["甲😀", "乙", "丙", "一起写在那里的"].iter().for_each(|m| has(&rows, m));
    has(&rows, "此供应商来自系统共用，不能在这里删除");
    // 那里加的模型一样删不了。
    a = press(a, "ld");
    has(&a.frame().0, "只能删除自己添加的模型");
    assert!(a.prov.as_ref().unwrap().over.is_none());
    assert_eq!(std::fs::read(dir.join("config.toml")).unwrap(), was);
    // 挑默认模型的那一页也有它们，不写标题。
    let mut a = wide(&dir, 2, 0);
    a.open_providers(Some(&MODELS[0]), 0);
    let rows = a.frame().0;
    assert!(!all_of(&rows).contains("系统共用"));
    has(&rows, "共用的一家😀");

    // 自己一家都没有的，头一行就是标题。共用的一家都没有的，和没有共用的配置一样。
    assert_eq!(squeezed(&open(&shared("grouped-none", "", TWO, KEYS), (100, 30)).frame().0), ["系统共用", "┃ 共用的一家😀 4", "共用的中转站 30", "third 0"]);
    let text = |a: &mut App| a.frame().0.iter().map(|l| (l.text.to_string(), l.spans.to_vec())).collect::<Vec<_>>();
    let plain = setup(test_dir("grouped-plain"), false, &["[tui]\nkeys = \"vim\"\n", &own].concat());
    assert!(text(&mut open(&shared("grouped-only", &own, "", KEYS), (100, 30))) == text(&mut open(&plain, (100, 30))));
}

/// 再矮的窗口里停着的一家也看得见；露出标题就露出它下面的一家，那一家在最上面的，标题也露出来。
#[test]
fn the_title_of_a_group_stays_with_what_is_under_it() {
    let _back = table::Back;
    let many = |name: &str, n: usize| (0..n).map(|i| ["[providers.", name, &decimal(i), "]\nbase_url = \"https://h/v1\"\n"].concat()).collect::<String>();
    let dir = shared("grouped-low", &many("o", 6), &many("s", 6), "");
    let mut seen = 0;
    for (w, h) in (10..26).flat_map(|h| [(100, h), (60, h), (40, h)]) {
        let mut a = wide(&dir, 2, 0);
        (a.w, a.h) = (w, h);
        a.show(1, 0);
        for keys in ["j".repeat(12), "k".repeat(12)] {
            for key in keys.chars() {
                a = press(a, &key.to_string());
                let rows: Vec<_> = a.frame().0.iter().map(|l| l.text.to_string()).collect();
                let at = |s: &str| rows.iter().position(|l| l.contains(s));
                let here = a.prov.as_ref().unwrap().at().1;
                let name = [["o", "s"][here / 6], &decimal(here % 6)].concat();
                assert!(rows.iter().any(|l| l.contains(&["┃ ", &name].concat())), "{w} {h} {name}\n{}", rows.join("\n"));
                let list = rows.iter().filter(|l| l.contains(" o") || l.contains(" s") || l.contains("系统共用")).count();
                if list < 2 {
                    continue;
                }
                match at("系统共用") {
                    Some(y) => assert_eq!(at(" s0 "), Some(y + 1), "{w} {h}\n{}", rows.join("\n")),
                    None => assert!(at(" s0 ").is_none(), "{w} {h} {name}\n{}", rows.join("\n")),
                }
                seen += at("系统共用").is_some() as usize;
            }
        }
    }
    assert!(seen > 200, "{seen}");
}

/// 窗开着的时候共用的配置改了：填的密钥只发到窗里写着的地址，不发到人没有看见过的；那里没有这一家了也一样。模型的设置也照打开时的。
#[test]
fn a_key_goes_where_the_form_says_even_if_what_is_shared_changes() {
    let _back = table::Back;
    let catalog = TWO.replace("[providers.second]\n", "[providers.second]\ncatalog = \"deepseek\"\n").replace("一起写在那里的", "后来加的");
    for (i, now) in [TWO.replace("second.example", "other.example"), RELAY.into(), catalog].iter().enumerate() {
        let dir = shared(&["moved-", &decimal(i)].concat(), "", TWO, KEYS);
        let mut a = wide(&dir, 2, 0);
        a.show(1, 0);
        a = press(a, "\n");
        std::fs::write(dir.join("user/config.toml"), now).unwrap();
        a = press(a, "jjjj\nsk-mine\n");
        has(&a.frame().0, "https://second.example.com/v1");
        press(a, "s");
        let text = std::fs::read_to_string(dir.join("config.toml")).unwrap();
        for part in ["base_url = \"https://second.example.com/v1\"", "driver = \"openai-chat\"", "一起写在那里的"] {
            assert!(text.contains(part), "{part}\n{text}");
        }
        assert!(!text.contains("other.example") && !text.contains("catalog") && !text.contains("后来加的"), "{text}");
    }
}

/// 改共用的一家：写明存到哪里，不露那里的密钥；没有改的不写，只改了名称的只写名称，地址、密钥接着用那里的；改了地址要另外填密钥；填了密钥，用着的
/// 几项一起写进自己的那一份。改完它到上面去，选中的还是它。
#[test]
fn what_is_shared_is_edited_into_what_is_your_own() {
    let _back = table::Back;
    let own = ["[models]\nchat = \"second/甲😀\"\n", RELAY].concat();
    let dir = shared("edited", &own, TWO, KEYS);
    let was = |file: &str| std::fs::read_to_string(dir.join(file)).unwrap();
    let common = was("user/config.toml") + &was("user/secrets.toml");
    let start = was("config.toml");
    let mut a = wide(&dir, 2, 0);
    a.show(1, 0);
    a = press(a, "\n");
    let rows = a.frame().0;
    let (y, x, sty) = find(&rows, "来自系统共用，修改后保存到 mi 的配置");
    let title = find(&rows, "编辑供应商");
    assert_eq!((x, sty.role, y > title.0 && y <= title.0 + 2), (title.1, theme::DIM.role, true), "{}", joined(&rows));
    has(&rows, "使用系统共用配置里的密钥，填写后改用新的");
    assert!(!all_of(&rows).contains("7788") && !all_of(&rows).contains('•'), "{}", joined(&rows));
    // 什么都没有改的。
    a = press(a, "s");
    assert_eq!(was("config.toml"), start);
    let at = |a: &App| a.prov.as_ref().unwrap().at().1;
    assert!(at(&a) == 1 && all_of(&a.frame().0).contains("系统共用"));
    // 接口、认证里没有去得掉那里写着的一种。
    for (down, gone) in [(2, "默认"), (3, "不使用密钥")] {
        a = press(a, &["\n", &"j".repeat(down)].concat());
        for _ in 0..4 {
            a = press(a, "l");
            let rows = a.frame().0;
            assert!(!rows.iter().any(|l| l.text.contains(&["‹ ", gone].concat())), "{}", joined(&rows));
        }
        a = press(a, "\x1b");
    }
    // 改了地址、没有填密钥的存不下，停在密钥上。
    a = press(a, "\nj\n/x\ns");
    let rows = a.frame().0;
    has(&rows, say::NEED_KEY.get());
    assert!(rows.iter().any(|l| l.text.contains("┃ 密钥")), "{}", joined(&rows));
    assert_eq!(was("config.toml"), start);
    // 只改名称。
    a = press(a, "\x1b\n\n我的\ns");
    assert_eq!(was("config.toml"), [&start, "\n[providers.second]\nname = \"共用的一家😀我的\"\n"].concat());
    let rows = a.frame().0;
    assert_eq!(at(&a), 1);
    assert!(find(&rows, "共用的一家😀我的").0 < find(&rows, "系统共用").0 && rows.iter().any(|l| l.text.contains("┃ 共用的一家😀我的")), "{}", joined(&rows));
    a = press(a, "\n");
    has(&a.frame().0, "来自系统共用，修改后保存到 mi 的配置");
    // 填密钥。
    a = press(a, "jjjj\nsk-mine\ns");
    let text = was("config.toml");
    for part in ["base_url = \"https://second.example.com/v1\"", "driver = \"openai-chat\"", "一起写在那里的", "key = { secret = \"second\" }"] {
        assert!(text.contains(part), "{part}\n{text}");
    }
    assert!(was("secrets.toml").contains("second = \"sk-mine\"") && !(text + &was("secrets.toml")).contains("7788"));
    a = press(a, "\n");
    let rows = all_of(&a.frame().0);
    assert!(!rows.contains("来自系统共用") && rows.contains(say::KEPT.get()), "{rows}");
    // 删掉它：共用的还在，默认模型不清空，也不说会清空；回到下面，选中的还是它。
    a = press(a, "\x1bd");
    let rows = all_of(&a.frame().0);
    assert!(rows.contains("删除供应商") && !rows.contains("正在使用"), "{rows}");
    a = press(a, "h\n");
    assert!(!was("config.toml").contains("second]") && was("config.toml").contains("chat = \"second/甲😀\""), "{}", was("config.toml"));
    let rows = a.frame().0;
    assert_eq!(at(&a), 1);
    assert!(find(&rows, "共用的一家😀").0 > find(&rows, "系统共用").0 && rows.iter().any(|l| l.text.contains("┃ 共用的一家😀")), "{}", joined(&rows));
    // 自己的一家没有那一行；它没有别处可用，删它照旧说会清空。
    assert!(!all_of(&press(a, "k\n").frame().0).contains("来自系统共用"));
    // 加模型、改模型，只写自己的那一份。
    let mut a = wide(&dir, 2, 0);
    a.show(1, 0);
    a = press(a, "n我加的😀\ns");
    assert!(was("config.toml").contains("[providers.second.models.\"我加的😀\"]\nadded = true\n"), "{}\n{}", was("config.toml"), joined(&a.frame().0));
    assert_eq!(was("user/config.toml") + &was("user/secrets.toml"), common);
}

/// 默认模型、几档由共用的配置选好的，照样显示，暗色写着从哪来；列表里标着默认；自己没有选的，恢复默认没有可清的，自己选了的清掉以后又用它。
#[test]
fn a_model_that_is_shared_is_shown_as_the_one_in_use() {
    let _back = table::Back;
    let picks = "[models]\nchat = \"second/甲😀\"\nvision = \"second/乙\"\nflagship = \"second/丙\"\nlite = \"@flagship\"\n";
    let dir = shared("kept", "", &[TWO, picks].concat(), KEYS);
    let was = || std::fs::read_to_string(dir.join("config.toml")).unwrap();
    let start = was();
    let mut a = wide(&dir, 2, 0);
    a.show(1, 0);
    let row = |rows: &[Line], s: &str| rows.iter().find(|l| l.text.contains(s)).unwrap_or_else(|| panic!("{s}\n{}", rows.iter().map(|l| &*l.text).collect::<Vec<_>>().join("\n"))).text.split_whitespace().collect::<Vec<_>>().join(" ");
    let rows = a.frame().0;
    assert_eq!((a.prov.as_ref().unwrap().at().1, row(&rows, "甲😀").ends_with("甲😀 默认")), (0, true), "{}", row(&rows, "甲😀"));
    let mut a = wide(&dir, 2, 0);
    a.show(2, 0);
    let rows = a.frame().0;
    has(&rows, "second/甲😀（来自系统共用）");
    has(&rows, "second/乙（来自系统共用）");
    // 没有停着的那一行看得出原来的颜色。
    let y = find(&rows, "second/乙").0;
    assert_eq!(["second/乙", "（来自"].map(|x| find(&rows[y..y + 1], x).2), [theme::TEXT.with(BOLD), theme::DIM]);
    // 没有可清的；挑的时候停在它上面，写着「当前」，照样选它的不写。
    a = press(a, "d");
    has(&a.frame().0, say::ALREADY.get());
    a = press(a, "\n");
    assert!(row(&a.frame().0, "┃ 甲😀").ends_with(say::CURRENT.get()));
    a = press(a, "\n");
    assert_eq!(was(), start);
    // 自己选一个，盖过它；恢复默认写明又会用哪一个。
    a = press(a, "\nj\n");
    assert_eq!(was(), [&start, "\n[models]\nchat = \"second/乙\"\n"].concat());
    let rows = a.frame().0;
    let y = find(&rows, "默认对话模型").0;
    assert!(rows[y].text.contains("second/乙") && !rows[y].text.contains("来自"), "{}", rows[y].text);
    a = press(a, "d");
    has(&a.frame().0, "默认值：second/甲😀（来自系统共用）");
    a = press(a, "h\n");
    has(&a.frame().0, "second/甲😀（来自系统共用）");
    // 几档也一样；一档又填成一档的，不算填了。
    let mut a = wide(&dir, 2, 0);
    a.show(3, 0);
    let rows = a.frame().0;
    has(&rows, "second/丙（来自系统共用）");
    assert_eq!(all_of(&rows).matches("来自系统共用").count(), 1, "{}", joined(&rows));
    let was = was();
    press(a, "d");
    assert_eq!(std::fs::read_to_string(dir.join("config.toml")).unwrap(), was);
}
