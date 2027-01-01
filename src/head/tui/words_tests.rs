//! `words.rs` 的测试：哪些字收、哪些不收，两套图标怎么叠，每一项换掉以后画面上哪里变。属于 head 层。

use super::super::opt::{Back, config};
use super::*;
use crate::base::opt::{Bad, Kind, Why};
use std::path::Path;

/// 值是字的几项：是哪一项、记号。
fn items() -> impl Iterator<Item = (Opt, u8)> {
    (0..opt::COUNT).filter_map(|i| if let Kind::Text(rule) = TABLE.spec[i].0 { Some((Opt::nth(i)?, rule)) } else { None })
}

fn name(o: Opt) -> &'static str {
    TABLE.names.lines().nth(o as usize).unwrap()
}

/// 会弄坏屏幕的、空的、会让后面错位的都不收，原来的值不变；报出来的有行号、键名和该怎么写，没有写的值。
#[test]
fn text_that_would_break_the_screen_is_refused() {
    let _back = Back;
    let bad = ["", "\t", "\r", "\x07", "\x1b", "\x1b[2J", "\x1b[31m红", "\u{9b}2J", "\u{7f}", "前\n后", "\u{200b}", "\u{301}", "\u{fe0f}", "\u{200d}", "\u{1f3fb}", "a\u{200d}"];
    // 改变文字方向的控制符：单独一个、夹在中间、在末尾都不收。
    let bidi = ['\u{61c}', '\u{200e}', '\u{200f}', '\u{202a}', '\u{202b}', '\u{202c}', '\u{202d}', '\u{202e}', '\u{2066}', '\u{2067}', '\u{2068}', '\u{2069}'];
    let bidi: Vec<String> = bidi.iter().flat_map(|c| [format!("{c}"), format!("甲{c}乙|丙"), format!("甲|乙{c}")]).collect();
    // 占一列的一个字以外的：两列的、表情、连着组合字或变体选择符的、两个字的。
    let wide = ["中", "😀", "🇨🇳", "e\u{301}", "❤\u{fe0f}", "👨\u{200d}👩", "ab", "$ ", "｜"];
    for (o, rule) in items() {
        let more: &[&str] = match rule {
            ICON => &wide,
            EACH => &["中", "⠋😀", "⠋e\u{301}", "❤\u{fe0f}", "｜"],
            THREE => &["▪•", "▪•◦◦", "▪•中", "▪•e\u{301}", "▪", "▪ • ◦"],
            LINE => &[],
            TIP => &[],
            TIPS => &["|", "一|", "|一", "一||二", "一|\u{301}二", "一|\x1b[2J", "一|二\r"],
            WORDS => &["一", "一|一", "一|一|一", "|", "一|", "一||二", "一|\u{200b}", "一|二\x07"],
            _ => &["Nerd", "ascii", " plain", "nerd "],
        };
        config(&[]);
        let was = o.get();
        for val in bad.iter().chain(more).copied().chain(bidi.iter().map(String::as_str)) {
            assert_eq!(config(&[("tui.tab", "2"), (name(o), val)]), [Bad { line: 2, key: name(o).into(), why: Why::Value(Kind::Text(rule)) }], "{} = {val:?}", name(o));
            assert_eq!(o.get(), was, "{}", name(o));
        }
    }
}

/// 提示的花括号里写的不是按键：说出行号，用默认的。值是 0 的项（`tui.icons`、几段字）以前会让界面卡死，别的念成不相干的按键，
/// 写错了键名、少了半边的字会丢。
#[test]
fn a_brace_in_a_hint_that_is_not_a_key_is_refused() {
    let _back = Back;
    for o in [opt::TIPS, opt::HOME_TIP] {
        for val in ["{keys.quti} 退出", "按 { 打开面板，结尾是中文", "{keys.quit", "{}", "{tui.icons} 图标", "{icon.spinner}", "{icon.prompt}", "{color.accent}", "{tui.tips}", "{keys.quit} 退出，{keys.} 别的😀"] {
            assert_eq!(config(&[("tui.tab", "2"), (name(o), val)]), [Bad { line: 2, key: name(o).into(), why: Why::Value(Kind::Text(BRACES)) }], "{} = {val:?}", name(o));
            assert_eq!(o.text("没有写"), "没有写");
        }
        assert_eq!((config(&[(name(o), "{keys.quit}、{keys.stash} 结尾是表情😀 }")]), o.text("没有写")), (vec![], "{keys.quit}、{keys.stash} 结尾是表情😀 }"));
    }
    // `|` 先把句子切开，花括号跨不过去。
    assert_eq!(config(&[("tui.tips", "{keys.|quit}")]).len(), 1);
    // 别的字里花括号就是花括号。
    assert_eq!(config(&[("icon.separator", " { "), ("icon.tool", "{"), ("pulse.words", "{甲}|{乙")]), []);
}

/// 收的：默认的照抄一遍还是原来的样子；一段字里有两列的字、表情、组合字都行。
#[test]
fn every_default_can_be_written_and_wide_text_is_fine_where_it_is_the_last_thing() {
    let _back = Back;
    let def = |o: Opt| if TABLE.spec[o as usize].1 == 0 { written(o).trim_matches('"').to_string() } else { String::new() };
    let all: Vec<_> = items().map(|(o, _)| (name(o), written(o).trim_matches('"').to_string())).collect();
    assert_eq!(config(&all.iter().map(|(k, v)| (*k, v.as_str())).collect::<Vec<_>>()), []);
    for (o, rule) in items() {
        match rule {
            ICON | SET | LANG | MODE | LOOK | GROUND => assert_eq!(o.get(), TABLE.spec[o as usize].1, "{}", name(o)),
            _ => assert_eq!(o.text("没有写"), def(o)),
        }
    }
    assert_eq!(items().count(), 40);
    for (o, val) in [
        (opt::ICON_SEPARATOR, "中文😀e\u{301}❤\u{fe0f}"),
        (opt::ICON_SEPARATOR, "|"),
        (opt::ICON_SEPARATOR, " "),
        (opt::HOME_TIP, "一句话 | 后半句，结尾是表情👨\u{200d}👩\u{200d}👧"),
        (opt::TIPS, "只有一句，结尾是中文"),
        (opt::PULSE_WORDS, "😀|e\u{301}"),
        (opt::ICON_SPINNER, "|"),
        (opt::ICON_SPINNER, "|/-\\"),
        (opt::ICON_BULLETS, "***"),
    ] {
        assert_eq!(config(&[(name(o), val)]), []);
        assert_eq!(o.text("没有写"), val);
        assert_eq!((config(&[]), o.text("没有写")), (vec![], "没有写"));
    }
    for c in ["#", "|", "\"", " ", "\u{f489}", "é", "Σ"] {
        assert_eq!(config(&[("icon.tool", c)]), []);
        assert_eq!(opt::ICON_TOOL.char().to_string(), c);
    }
}

/// 几段字写在一起，各取各的；同一项写了两遍，后面的算数；写错的不影响旁边的。
#[test]
fn several_texts_do_not_mix() {
    let _back = Back;
    assert_eq!(config(&[("tui.home_tip", "头一遍"), ("icon.separator", " | "), ("tui.tips", "甲|乙，结尾是中文"), ("tui.home_tip", "第二遍😀"), ("icon.bullets", "一二三")]).len(), 1);
    assert_eq!([opt::HOME_TIP, opt::ICON_SEPARATOR, opt::TIPS, opt::ICON_BULLETS].map(|o| o.text("没有写")), ["第二遍😀", " | ", "甲|乙，结尾是中文", "没有写"]);
    // 上一次取到的字留着，配置换了也还在。
    let (tip, sep) = (opt::HOME_TIP.text(""), super::sep());
    assert_eq!(config(&[("icon.separator", "/")]), []);
    assert_eq!((tip, sep, super::sep()), ("第二遍😀", " | ", "/"));
    assert_eq!([0, 1, 2, 3, 7].map(|i| nth_part("甲|乙|丙，中文", i)), ["甲", "乙", "丙，中文", "甲", "乙"]);
    assert_eq!([0, 1, 2, 5].map(|i| nth_char("▪•", i)), ['▪', '•', '▪', '•']);
}

/// 先换成整套的，单独写的再盖过它，写在它前面还是后面都一样；写错的那一项用这一套里的。
#[test]
fn a_single_icon_wins_over_the_set() {
    let _back = Back;
    let eight = || [opt::ICON_SHELL, opt::ICON_TOOL, opt::ICON_THINK, opt::ICON_ERROR, opt::ICON_STASH, opt::ICON_WAKEUP, opt::ICON_VIEW, opt::ICON_FORK].map(Opt::char);
    let plain = ['$', '⚙', '✳', '✗', '▤', '◷', '⚙', '⑂'];
    let nerd = ['\u{f489}', '\u{f0ad}', '\u{ee99}', '\u{f00d}', '\u{f0c7}', '\u{f017}', '\u{f0f6}', '\u{f126}'];
    assert_eq!(eight(), plain);
    assert_eq!((config(&[("tui.icons", "nerd")]), eight()), (vec![], nerd));
    for set in [[("icon.tool", "T"), ("tui.icons", "nerd")], [("tui.icons", "nerd"), ("icon.tool", "T")]] {
        assert_eq!((config(&set), eight()), (vec![], [nerd[0], 'T', nerd[2], nerd[3], nerd[4], nerd[5], nerd[6], nerd[7]]));
    }
    // 单独写成普通的那个，也算写了。
    assert_eq!((config(&[("icon.shell", "$"), ("tui.icons", "nerd")]), eight()[0]), (vec![], '$'));
    assert_eq!((config(&[("icon.shell", "中"), ("tui.icons", "nerd")]).len(), eight()), (1, nerd));
    assert_eq!((config(&[("tui.icons", "plain")]), eight()), (vec![], plain));
    // 用着的时候来回换：单独写了的不变，写的正好和哪一套的一样也不变；写错的那一项跟着换。
    for (first, was) in [("plain", plain), ("nerd", nerd)] {
        assert_eq!(config(&[("tui.icons", first), ("icon.shell", "$"), ("icon.tool", "\u{f0ad}"), ("icon.think", "T"), ("icon.error", "中")]).len(), 1);
        for (name, all) in [(first, was), ("plain", plain), ("nerd", nerd), ("nerd", nerd), ("plain", plain)] {
            wear(name == "nerd");
            assert_eq!((set(), eight()), (name, ['$', '\u{f0ad}', 'T', all[3], all[4], all[5], all[6], all[7]]));
        }
    }
    // 没有配置的时候是 Nerd Font 那一套（`config` 替别的测试写明了普通的那一套，这里照真的来）。
    table::reset(&TABLE);
    keys::Lines::default().settle(&mut Vec::new());
    assert_eq!(eight(), nerd);
    // 别的图标不跟着这一套换。
    config(&[("tui.icons", "nerd")]);
    let eight = [opt::ICONS, opt::ICON_SHELL, opt::ICON_TOOL, opt::ICON_THINK, opt::ICON_ERROR, opt::ICON_STASH, opt::ICON_WAKEUP, opt::ICON_VIEW, opt::ICON_FORK].map(|o| o as usize);
    assert!(items().all(|(o, _)| eight.contains(&(o as usize)) || o.get() == TABLE.spec[o as usize].1));
}

/// `docs/配置.md` 里「图标」「提示和进度文字」两节的例子照抄下来就能用；报错的例子就是写成那样时说的话。
#[test]
fn the_examples_in_the_docs_are_what_happens() {
    let _back = Back;
    let docs = include_str!("../../../docs/配置.md");
    let ours = docs.split_once("### 图标\n").and_then(|d| d.1.split_once("### 输入历史")).unwrap().0;
    let blocks = |kind: &str| ours.split(&format!("\n```{kind}\n")).skip(1).map(|b| b.split("```").next().unwrap()).collect::<Vec<_>>();
    let mut seen = Vec::new();
    for example in blocks("toml") {
        let (mut group, mut set) = ("", Vec::new());
        for l in example.lines().filter(|l| !l.is_empty()) {
            match l.strip_prefix('[') {
                Some(name) => group = name.strip_suffix(']').unwrap(),
                None => {
                    let (key, val) = l.split_once(" = ").unwrap();
                    set.push((format!("{group}.{key}"), val.trim_matches(['"', '\''])));
                }
            }
        }
        assert_eq!(config(&set.iter().map(|(k, v)| (k.as_str(), *v)).collect::<Vec<_>>()), []);
        seen.push((opt::ICON_PROMPT.char(), opt::ICON_SHELL.char(), opt::ICON_SPINNER.text(""), opt::ICON_SEPARATOR.text(""), parts(opt::TIPS.text("")), opt::PULSE_WORDS.text("")));
    }
    assert_eq!(seen, [('❯', '$', "", "", 1, ""), ('>', '$', "|/-\\", " | ", 1, ""), ('❯', '$', "", "", 2, "正在思考|正在查找资料|请稍等")]);
    let mut said = String::new();
    for b in config(&[("tui.tab", "2"), ("icon.tool", "中"), ("icon.bullets", "▪•"), ("tui.icons", "nerdfont")]) {
        crate::head::line::bad_config(&b, &mut said);
        said.push('\n');
    }
    assert!(ours.contains(&format!("\n```\n{said}```\n")), "{said}");
    said.clear();
    crate::head::line::bad_config(&config(&[("tui.tab", "2"), ("tui.home_tip", "按 { 打开面板")])[0], &mut said);
    assert!(ours.contains(&format!("\n```\n{said}\n```\n")), "{said}");
    said.clear();
    for val in ["Vim", "arrow", ""] {
        crate::head::line::bad_config(&config(&[("tui.keys", val)])[0], &mut said);
        assert_eq!((said.split_off(0).as_str(), opt::MODE.get()), ("已忽略 config.toml 第 1 行：tui.keys 应为 \"vim\" 或 \"arrows\"", 1));
    }
    assert_eq!((config(&[("tui.keys", "arrows")]), opt::MODE.get()), (vec![], 0));
    said.clear();
    crate::head::line::bad_config(&config(&[("tui.theme_mode", "Dark")])[0], &mut said);
    assert_eq!((said.as_str(), opt::THEME.get()), ("已忽略 config.toml 第 1 行：tui.theme_mode 应为 \"auto\"、\"dark\" 或 \"light\"", 0));
    for (i, val) in ["auto", "dark", "light"].into_iter().enumerate() {
        assert_eq!((config(&[("tui.theme_mode", val)]), opt::THEME.get()), (vec![], i as u32));
    }
    // 铺不铺底色：以前只有 `true`、`false`，写着的照样读。
    for (i, val) in ["false", "auto", "true"].into_iter().enumerate() {
        assert_eq!((config(&[("tui.theme_background", val)]), opt::FILL.get()), (vec![], i as u32));
    }
    said.clear();
    crate::head::line::bad_config(&config(&[("tui.theme_background", "on")])[0], &mut said);
    assert_eq!((said.as_str(), opt::FILL.get()), ("已忽略 config.toml 第 1 行：tui.theme_background 应为 \"auto\"、true 或 false", 1));
    // 只有一句的可以有 `|`，提示里不说它。
    said.clear();
    crate::head::line::bad_config(&config(&[("tui.home_tip", "")])[0], &mut said);
    assert_eq!(said, "已忽略 config.toml 第 1 行：tui.home_tip 不能为空或包含控制字符");
}

/// 程序自己报的错都有给人看的字：源码里报出来的每一句都在表里，表里的每一句也都还有地方报。对方、系统的原话照旧。
#[test]
#[cfg_attr(target_os = "android", ignore = "要读源码，那台机器上没有")]
fn every_error_of_our_own_is_told_in_words() {
    let _back = Back;
    // 会报错的两层，一个文件都不漏：新加的文件不用登记。交给模型看的话（`tools`）不算。
    let src = Path::new(env!("CARGO_MANIFEST_DIR")).join("core/src");
    let (mut dirs, mut files) = (vec![src.join("core"), src.join("net")], Vec::new());
    while let Some(dir) = dirs.pop() {
        for path in std::fs::read_dir(dir).unwrap().map(|e| e.unwrap().path()) {
            let name = path.to_str().unwrap().to_owned();
            if path.is_dir() {
                dirs.extend((!name.ends_with("tools")).then_some(path));
            } else if name.ends_with(".rs") && !name.ends_with("tests.rs") {
                let text = std::fs::read_to_string(&path).unwrap();
                let code = text.split("#[cfg(test)]\nmod ").next().unwrap().lines().filter(|l| !l.trim_start().starts_with("//"));
                // 里面有程序名字的写在 `prompt::words` 里，名字空着。
                files.push((name, code.collect::<Vec<_>>().join("\n").replace("\", $env, \"", "MI_AGENT_")));
            }
        }
    }
    let all: String = files.iter().map(|f| f.1.as_str()).collect();
    for (i, own) in tx::OWN.iter().enumerate() {
        assert!(own.len() + "HTTP 308".len() <= LONGEST);
        assert!(all.contains(own.trim_matches([':', ' '])), "没有地方报：{own}");
        let at = if own.starts_with(':') { "HTTP 308" } else { "" };
        let said = |own: &str| told(&format!("{at}{own}原话😀: 100% x"));
        config(&[("ui.language", "zh")]);
        // 有 `%` 的，后面接着的写在那里。
        let zh = tx::FAULTS.1.at(i).get();
        // 迁移的命令是这里填的，不是后面接着的。
        if *own == crate::core::UNDONE {
            assert_eq!(told(own), zh.replace('%', tx::MOVE));
            config(&[("ui.language", "en")]);
            assert_eq!(told(own), tx::FAULTS.1.at(i).get().replace('%', tx::MOVE));
            continue;
        }
        assert_eq!(zh.contains('%'), ["provider ", "models.", "variable "].iter().any(|end| own.ends_with(end)), "{own}");
        assert_eq!(said(own), [at, &zh.replace('%', "原话😀: 100% x"), if zh.contains('%') { "" } else { "原话😀: 100% x" }].concat());
        // 英文界面直接用原文，开头换成大写；还要说怎么办的几句另写。
        config(&[("ui.language", "en")]);
        let mut whole = [at, own].concat();
        whole[..1].make_ascii_uppercase();
        let (en, more) = (tx::FAULTS.1.at(i).get(), ["the conversation", "the reply hit the output limit", "the replies keep", "the reply was stopped by", "cannot tell whose", "the session is in an old format", "no base_url in config.toml to use"].iter().any(|k| own.starts_with(k)));
        assert_eq!(en.is_empty(), !more, "{own}");
        assert_eq!(said(own), [if more { en.replace('%', "原话😀: 100% x") } else { whole }, if en.contains('%') { "" } else { "原话😀: 100% x" }.into()].concat());
    }
    // 只有 macOS 上会有的一句，不在那张表里。
    for (lang, want) in [("zh", "读取系统证书超时"), ("en", "Reading the system's certificates timed out")] {
        config(&[("ui.language", lang)]);
        let own = crate::core::CERTS_LATE;
        assert_eq!(told(own), want);
    }
    let mut seen = 0;
    // 报错的写法。
    let usual = ["\"the ", "\"no ", "\"cannot ", "\"this ", "\"part ", "\"a ", "Err(\"", "fail(\"", "ok_or(\"", "os_err(\"", "why = [\"", "map_err(|_| \"", "(([\""];
    // 这几种在别的文件里多半不是报错。
    let tls = ["From(\"", "from(\"", "=> \"", "General(\"", "{ \""];
    let more = |name: &str| if name.ends_with("/tls.rs") { &tls[..] } else if name.ends_with("/models.rs") { &["NONE: &str = \""][..] } else { &[] };
    for (src, before) in files.iter().flat_map(|(name, src)| usual.iter().chain(more(name)).map(move |b| (src, b))) {
        for rest in src.split(before).skip(1) {
            let why = [before.split_once('"').unwrap().1, rest.split('"').next().unwrap(), ": "].concat();
            assert!(why == ": " || told(&why) != why, "没有给人看的字：{why}");
            seen += 1;
        }
    }
    assert!(seen > 30, "{seen}");
    for why in ["HTTP 500: boom", "HTTP 502: dial: connect: refused", "HTTP 500: x: redirected to y", "Insufficient Balance", ""] {
        assert_eq!(told(why), why);
    }
}

/// 对方拒绝的几种，先说是怎么回事，它的原话一个字不动地跟在后面；别的状态码、不是开头的、已经说过一遍的不变。取模型列表时 404 说的是地址。
#[test]
fn a_status_we_know_is_explained_before_what_they_said() {
    let _back = Back;
    for (lang, want) in [
        ("zh", ["密钥无效：", "额度已用完：", "没有权限：", "模型或接口地址不存在，请检查：", "请求受限或额度不足：", "请检查接口地址："]),
        ("en", ["The key is not valid: ", "Out of credit: ", "No permission: ", "No such model or endpoint; check both: ", "Rate limited or out of credit: ", "Check the base URL: "]),
    ] {
        config(&[("ui.language", lang)]);
        for (code, said) in ["401", "402", "403", "404", "429"].iter().zip(want) {
            for rest in ["", ": Insufficient Balance，结尾是表情😀", ": HTTP 404: x", ": Connection refused"] {
                let why = format!("HTTP {code}{rest}");
                assert_eq!((told(&why), ended(&why)), (format!("{said}{why}"), format!("{said}{why}")));
                assert_eq!(told(&told(&why)), told(&why), "再说一遍不会又加一次");
                assert_eq!(listed(&why), format!("{}{why}", if *code == "404" { want[5] } else { said }));
            }
        }
        // 要等很久的，末尾照界面的语言说；`ask`、提示符后面、编辑器里印的也是这一句。
        for (asked, zh, en) in [("5 min)", "（约 5 分钟后可重试）", " (try again in about 5 minutes)"), ("19 h)", "（约 19 小时后可重试）", " (try again in about 19 hours)")] {
            let (why, wait) = (format!("HTTP 429: 额度用完了😀{ASKED}{asked}"), if lang == "zh" { zh } else { en });
            assert_eq!((told(&why), ended(&why)), (format!("{}HTTP 429: 额度用完了😀{wait}", want[4]), told(&why)));
        }
        for why in ["HTTP 40", "HTTP 4😀", "HTTP ", "HTTP 400: x", "HTTP 500: HTTP 404: x", " HTTP 404", "http 404", "见 HTTP 429: x"] {
            assert_eq!((told(why), listed(why)), (why.into(), why.into()));
        }
    }
}

/// 系统说的原因换成界面的语言，前面是程序自己说的「做不成」才换；对方的原话里碰巧一样的不换。没有另外的说法的、英文界面照系统说的。
#[test]
fn what_the_system_says_is_told_in_the_language_of_the_window() {
    let _back = Back;
    let raw = |e: i32| fsx::strerror(e);
    let known = [(2, "文件或目录不存在"), (13, "权限不足"), (1, "操作不被允许"), (21, "是目录，不是文件"), (20, "路径中有一级不是目录"), (30, "文件系统是只读的"), (28, "磁盘已满"), (12, "内存不足"), (32, "连接已断开")];
    config(&[("ui.language", "zh")]);
    for (e, want) in known {
        assert_eq!(os(&raw(e)), want);
        for (own, said) in [("cannot connect to the provider: ", "无法连接模型服务："), ("cannot connect to the proxy: ", "无法连接代理："), ("cannot download the model catalog: ", "模型目录下载出错："), ("cannot send the request: ", "无法发送请求："), ("cannot receive the reply: ", "无法接收回答：")] {
            assert_eq!(told(&[own, &raw(e)].concat()), [said, want].concat());
        }
        // 整句就是它的、写在对方说的话后面的，可能是对方的原话。
        for why in [raw(e), format!("HTTP 500: {}", raw(e)), format!("{}😀", raw(e))] {
            assert_eq!(told(&why), why);
        }
        assert!(told(&format!("the reply was not a stream: {}", raw(e))).ends_with(&raw(e)));
        assert!(told(&format!("cannot connect to the provider: {}😀", raw(e))).ends_with(&format!("{}😀", raw(e))));
    }
    assert_eq!((os(""), os("没有这一种"), os(&raw(39))), ("", "没有这一种", &*raw(39)));
    config(&[("ui.language", "en")]);
    for (e, _) in known {
        assert_eq!((os(&raw(e)), told(&["cannot connect to the provider: ", &raw(e)].concat())), (&*raw(e), ["Cannot connect to the provider: ", &raw(e)].concat()));
    }
}

/// 少了模型、地址、密钥：界面里说输入 `/config`，`mi ask` 和 shell 里说运行 `mi-config`，应急模式和配置程序说配置文件里的哪一项。
#[test]
fn what_is_missing_points_to_where_it_is_set() {
    let _back = Back;
    let whys = ["no model is set; in config.toml, set models.chat", "no base_url in config.toml for provider 甲😀", "no valid key in secrets.toml or the environment for provider 甲😀"];
    for (lang, place, want) in [
        ("zh", 0, ["未设置模型，请在 config.toml 的 [models] 中填写 chat", "未设置供应商 甲😀 的接口地址，请在 config.toml 中填写 base_url", "供应商 甲😀 的密钥不存在或含有无效字符，请检查 secrets.toml 和环境变量"]),
        ("zh", 1, ["未设置模型，请运行 mi-config 设置", "未设置供应商 甲😀 的接口地址，请运行 mi-config 设置", "供应商 甲😀 的密钥不存在或含有无效字符，请运行 mi-config 设置"]),
        ("zh", 2, ["未设置模型，请输入 /config 设置", "未设置供应商 甲😀 的接口地址，请输入 /config 设置", "供应商 甲😀 的密钥不存在或含有无效字符，请输入 /config 设置"]),
        ("en", 1, ["No model is set; run mi-config to set it", "No base URL is set for provider 甲😀; run mi-config to set it", "Provider 甲😀 has no key, or the key has characters that cannot be sent; run mi-config to set it"]),
        ("en", 2, ["No model is set; type /config to set it", "No base URL is set for provider 甲😀; type /config to set it", "Provider 甲😀 has no key, or the key has characters that cannot be sent; type /config to set it"]),
    ] {
        SETTINGS.store(place, Relaxed);
        config(&[("ui.language", lang)]);
        assert_eq!(whys.map(told), want.map(String::from));
    }
    SETTINGS.store(0, Relaxed);
}

/// 用着的一档没有填模型：界面里说去 `/config` 里填，`mi ask` 说运行 `mi-config`，应急模式说配置文件里的哪一项。写在一轮末尾的，也可以换一个模型。用着默认模型的只说去哪里填。
#[test]
fn a_tier_without_a_model_points_to_the_settings() {
    let _back = Back;
    let why = |name: &str| ["no model is set; in config.toml, set models.", name].concat();
    let mut said = Vec::new();
    for (place, lang) in [(0, "zh"), (1, "zh"), (2, "zh"), (1, "en"), (2, "en")] {
        SETTINGS.store(place, Relaxed);
        config(&[("ui.language", lang)]);
        said.push(["flagship", "normal", "lite", "chat", "lite😀"].map(|name| [told(&why(name)), ended(&why(name))]));
    }
    SETTINGS.store(0, Relaxed);
    let same = |s: String| [s.clone(), s];
    let file = |name: &str| same(format!("未设置模型，请在 config.toml 的 [models] 中填写 {name}"));
    let zh = |name: &str| ["请在 /config 的", "请更换模型，或者在 /config 的"].map(|to| format!("{name} 未设置模型：{to}「供应商和模型」→「模型分级」里设置"));
    let en = |name: &str| {
        ["set one in /config,", "switch to another model, or set one in /config,"].map(|to| format!("No model is set for {name}: {to} under Providers and models → Model tiers"))
    };
    let ask = |name: &str| same(format!("{name} 未设置模型：请更换模型，或者运行 mi-config，在「供应商和模型」→「模型分级」里设置"));
    let ask_en = |name: &str| same(format!("No model is set for {name}: switch to another model, or run mi-config and set one under Providers and models → Model tiers"));
    let usual = |how: &str| same(how.into());
    assert_eq!(said[0], ["flagship", "normal", "lite", "chat", "lite😀"].map(file));
    assert_eq!(said[1], [ask("@旗舰"), ask("@普通"), ask("@轻量"), usual("未设置模型，请运行 mi-config 设置"), usual("未设置模型，请运行 mi-config 设置")]);
    assert_eq!(said[2], [zh("@旗舰"), zh("@普通"), zh("@轻量"), usual("未设置模型，请输入 /config 设置"), usual("未设置模型，请输入 /config 设置")]);
    assert_eq!(said[3], [ask_en("@flagship"), ask_en("@normal"), ask_en("@lite"), usual("No model is set; run mi-config to set it"), usual("No model is set; run mi-config to set it")]);
    assert_eq!(said[4], [en("@flagship"), en("@normal"), en("@lite"), usual("No model is set; type /config to set it"), usual("No model is set; type /config to set it")]);
}
