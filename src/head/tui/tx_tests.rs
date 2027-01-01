//! `tx.rs` 的测试：两种语言的字对得上，数字和字怎么换进去，照哪种语言写。属于 head 层。

use super::super::keys;
use super::super::opt::{self, Back, config};
use super::*;
use crate::base::fmt::Arg::{N as Num, S};
use crate::base::opt::{Kind, Why};

fn put(t: T, args: &[Arg]) -> String {
    let mut out = String::from("前");
    t.put(args, &mut out);
    out
}

fn num(t: T, n: u64) -> String {
    let mut out = String::new();
    t.num(n, &mut out);
    out
}

/// 清单里的每一种语言，配置里怎么写。
fn langs() -> impl Iterator<Item = (usize, &'static str)> {
    LANGS.lines().enumerate()
}

/// 清单里的每一种语言，每一句都和头一种对得上：要换进去的东西一样多、按键一样、没有控制字符。错的一次说完，写明是哪种语言的哪一句。
#[test]
fn every_language_says_every_sentence() {
    let keys_of = |s: &str| {
        // `{ secret = … }` 是配置的写法，不是按键。
        let mut all: Vec<String> = s.split('{').skip(1).filter(|k| !k.starts_with(' ')).map(|k| k.split('}').next().unwrap().into()).collect();
        all.sort();
        all
    };
    let mut wrong = Vec::new();
    for ((lang, code), i) in langs().flat_map(|l| (0..N).map(move |i| (l, i))) {
        let (first, said, name) = (WORDS[0][i], WORDS[lang][i], NAMES[i]);
        assert_eq!(T(i as u16).of(lang as u32), said);
        let mut no = |what: &str| wrong.push(format!("{code}.rs 的 {name} {what}：{said:?}"));
        if said.is_empty() {
            // 程序自己的错误、系统的原因可以空着，显示英文原文。
            if i < FAULTS.1.0 as usize && !name.starts_with("OS_") || lang == 0 {
                no("是空的");
            }
            continue;
        }
        if said.chars().any(super::super::text::barred) {
            no("里有控制字符");
        }
        // 分单数、复数的，每一种写法里都有那个数。
        let holes = |s: &str| s.matches('%').count();
        if if holes(first) > 0 { said.split('|').any(|one| holes(one) != holes(first)) } else { holes(said) > 0 } {
            no(&format!("里的 % 应为 {} 个", holes(first)));
        }
        if said.split('|').take(if holes(first) > 0 { 9 } else { 0 }).any(|one| keys_of(one) != keys_of(first)) || holes(first) == 0 && keys_of(said) != keys_of(first) {
            no(&format!("里的按键应为 {:?}", keys_of(first)));
        }
        if name.starts_with("PULSE") && words::read(words::WORDS, said, &mut String::new()).is_err() {
            no("至少要有两个不同的词");
        }
    }
    assert!(wrong.is_empty(), "\n{}\n", wrong.join("\n"));
}

/// 40 列的窗口里，弹出来的提示、等压缩的时候写的那一行，每一种语言都放得下。
#[test]
fn what_matters_fits_in_a_narrow_window() {
    let _back = Back;
    let g = super::super::geo::Geo::of(40, 20);
    let toast = [
        NO_CLEAR, INPUT_CLEARED, UNKNOWN_COMMAND, NOTHING_TO_STOP, NOTHING_TO_COPY, NO_SESSIONS, NO_UNDO, NO_REDO, NO_COMPACT, UNCOMPACTED, LOOPING, TURN_RUNNING, NO_CONFIGURATOR, SWITCHING, UNREAD, LISTING, ESC_HINT, EXIT_HINT,
        COPY_TOO_BIG, PASTE_TOO_BIG, COPIED, CLIP_READ, CLIP_WAIT, CLIP_EMPTY, CLIP_LATE, NO_IMAGES, BANG_IMAGES,
    ];
    let mut wrong = Vec::new();
    for (_, code) in langs() {
        config(&[("ui.language", code)]);
        let rooms = [(COMPACTING, g.w - g.text_x), (TO_BOTTOM, g.box_w)].map(|(t, w)| (t, w as usize));
        for (t, room) in toast.map(|t| (t, super::super::toast::room(&g))).into_iter().chain(rooms) {
            let mut said = String::new();
            keys::told(&num(t, 64), usize::MAX, &mut said);
            let w = super::super::text::width(&said);
            if w > room {
                wrong.push(format!("{code}.rs 的 {} 占 {w} 列，40 列的窗口里只有 {room} 列：{said:?}", NAMES[t.0 as usize]));
            }
        }
    }
    assert!(wrong.is_empty(), "\n{}\n", wrong.join("\n"));
}

/// `mi --help` 的每一行在 80 列的终端里都放得下，选项的说明上下对齐，每种语言写的是同样的选项。
#[test]
fn the_usage_fits_in_eighty_columns() {
    fn options(s: &str) -> impl Iterator<Item = &str> {
        s.split([' ', ',']).filter(|w| w.starts_with('-'))
    }
    for (lang, code) in langs() {
        for part in [USAGE, USAGE_INPUT, USAGE_OPTIONS] {
            let mut from = Vec::new();
            for (first, said) in (0..part.len()).map(|i| (part.at(i).of(0), part.at(i).of(lang as u32))) {
                let w = super::super::text::width(said);
                assert!(w <= 80, "{code}.rs 有一行占 {w} 列：{said:?}");
                assert!(options(said).eq(options(first)), "{code}.rs 的选项和 {first:?} 不一样：{said:?}");
                let about = said.trim_start().find("    ").map(|k| k + said.len() - said.trim_start().len());
                from.extend(about.map(|k| super::super::text::width(&said[..k]) + said[k..].len() - said[k..].trim_start().len()));
            }
            assert!(from.windows(2).all(|w| w[0] == w[1]), "{code}.rs 的说明没有对齐：{from:?}");
        }
    }
}

/// 中文、英文不混着：英文里没有汉字和全角的标点，中文里只有这几个英文词。
#[test]
fn chinese_and_english_do_not_mix() {
    let _back = Back;
    let mut shared: Vec<String> = Vec::new();
    for i in 0..N {
        let of = |code| WORDS[langs().find(|l| l.1 == code).unwrap().0][i];
        assert!(!of("en").chars().any(|c| ('\u{3000}'..'\u{a000}').contains(&c) || ('\u{ff00}'..'\u{ffef}').contains(&c)), "{}", of("en"));
        let bare: String = of("zh").split('{').map(|p| p.split_once('}').map_or(p, |x| x.1)).collect::<Vec<_>>().join(" ");
        shared.extend(bare.split(|c: char| !c.is_ascii_alphabetic()).filter(|w| w.len() > 1).map(String::from));
    }
    shared.sort();
    shared.dedup();
    let known = [
        "ACP", "AES", "AGENT", "AI", "API", "CERT", "CNY", "Ctrl", "EDITOR", "Enter", "Esc", "FILE", "GCM", "GIF", "HOME", "HTTP", "ID", "JPEG", "JSON", "KB", "KEY", "MB", "MCP", "MI", "MODEL", "PATH", "PNG", "RESCUE", "SOCKS", "SSL", "Shift", "TLS", "URL", "UTF", "VISUAL", "WebP", "aa", "acp",
        "agent", "anthropic", "api", "arrows", "ask", "auto", "bare", "base", "before", "cd", "chat", "clipboard", "compact", "config", "context", "continue", "create", "ctrl", "dark", "default", "delete", "effort", "env", "ephemeral", "false", "fg", "file", "format", "from",
        "full", "help", "http", "https", "image", "initialize", "json", "jsonl", "jump", "key", "light", "list", "loop", "max", "maxBytes", "mcp", "md", "memfd", "message", "mi", "model", "models", "nerd", "new", "none", "off", "openai", "output", "plain",
        "preset", "prompt", "providers", "redo", "reload", "rename", "rescue", "responses", "resume", "secret", "secrets", "send", "session", "sessions", "shell", "shellhook", "steps", "system", "text", "timeout", "token", "toml",
        "tool", "true", "tui", "turns", "undo", "uninstall", "url", "utils", "version", "vim", "window", "wl", "xclip", "xdg", "yes",
    ];
    assert_eq!(shared, known);
}

/// 系统的语言怎么写就用哪一种：清单里的每一种都认得到自己（写在前面的开头太短，会把后面的盖住）；不认识的、没有写的是英文。
#[test]
fn the_system_language_is_known_by_its_beginning() {
    for (i, code) in langs() {
        for tail in ["", "_XX.UTF-8", "@latin"] {
            assert_eq!(spoken([LOCALES[i], tail].concat().as_bytes()), i as u32 * 2 + AUTO, "{code}");
            assert_eq!(spoken([&*LOCALES[i].to_uppercase(), tail].concat().as_bytes()), i as u32 * 2 + AUTO, "{code}");
        }
    }
    let as_en = Lang::en as u32 * 2 + AUTO;
    for other in ["", "C", "C.UTF-8", "POSIX", "x", "中文", "xx_YY.UTF-8"] {
        assert_eq!(spoken(other.as_bytes()), as_en, "{other}");
    }
    let zh = Lang::zh as u32 * 2 + AUTO;
    assert_eq!(["zh_CN.UTF-8", "zh_TW.Big5", "zh-Hant", "ZH"].map(|l| spoken(l.as_bytes())), [zh; 4]);
}

/// 换进去的字里有 `%`、`|`、`@`、`{` 都照旧，不会再当成记号；多给的不写，少给的那一处空着。
#[test]
fn what_is_put_in_is_never_read_as_a_form() {
    let _back = Back;
    for (lang, state, wait) in [("zh", ["前（", "）"], "（约 121 分钟后可重试）"), ("en", ["前(", ")"], " (try again in about 121 minutes)")] {
        config(&[("ui.language", lang)]);
        for odd in ["100% 的 %% 和 %，结尾是表情😀", "a|b|c", "x@y.z", "{keys.quit}", ""] {
            assert_eq!(put(STATE, &[S(odd), S("多的")]), [state[0], odd, state[1]].concat());
            assert!(put(BAD_FILE, &[S(odd)]).contains(odd));
            assert!(put(BAD_SAME, &[S(odd), S("")]).contains(odd));
        }
        assert_eq!(put(STATE, &[]), state.concat());
        assert_eq!(num(WAIT_MIN, 121), wait);
    }
    // 模型服务的原话接在重试、出错的后面，不经过换字的那一步。
    let why = "HTTP 503: 忙，已用 100% 的 %，结尾是中文";
    assert_eq!(words::told(why), why);
}

/// 英文的单数、复数；中文只有一种写法。
#[test]
fn one_and_many() {
    let _back = Back;
    config(&[("ui.language", "en")]);
    assert_eq!([0, 1, 2, 21].map(|n| num(COPIED, n)), ["Copied 0 characters", "Copied 1 character", "Copied 2 characters", "Copied 21 characters"]);
    assert_eq!([1, 2].map(|n| put(OMITTED, &[Num(n), S("")])), ["前 1 line omitted", "前 2 lines omitted"]);
    assert_eq!(put(OMITTED, &[Num(90), S("+")]), "前 90+ lines omitted");
    assert_eq!(put(RETRY, &[Num(1), Num(8)]), "前Retry 1/8: ");
    config(&[("ui.language", "zh")]);
    assert_eq!([0, 1, 2].map(|n| num(COPIED, n)), ["已复制 0 个字符", "已复制 1 个字符", "已复制 2 个字符"]);
    assert_eq!(put(OMITTED, &[Num(1), S("+")]), "前 已省略 1+ 行");
}

/// `ui.language` 的每一种写法；概要行跟着系统的时候写英文，手动选了的照选的写。配置里去掉以后回到跟着系统。
#[test]
fn the_language_follows_the_config() {
    let _back = Back;
    let look = || {
        let mut brief = String::new();
        RAN.brief(2, &mut brief);
        (INTERRUPTED.get(), brief)
    };
    // 测试里系统的语言总是中文。
    let auto = ("已中断", "Ran 2 commands".to_owned());
    assert_eq!(look(), auto);
    for (set, want) in [("en", ("Interrupted", "Ran 2 commands")), ("zh", ("已中断", "执行了 2 条命令")), ("auto", ("已中断", "Ran 2 commands"))] {
        assert_eq!(config(&[("ui.language", set)]), []);
        assert_eq!(look(), (want.0, want.1.to_owned()), "{set}");
    }
    config(&[("ui.language", "en")]);
    assert_eq!((config(&[]), look()), (vec![], auto.clone()));
    for no in ["", "xx", "zh_CN", "english", "zh en", "中文"] {
        let bad = config(&[("ui.language", no)]);
        assert_eq!((bad.len(), &bad[0].why, look()), (1, &Why::Value(Kind::Text(words::LANG)), auto.clone()), "{no}");
        let mut said = String::new();
        crate::head::line::bad_config(&bad[0], &mut said);
        let all: Vec<String> = ["auto"].into_iter().chain(LANGS.lines()).map(|l| format!("\"{l}\"")).collect();
        assert_eq!(said, format!("已忽略 config.toml 第 1 行：ui.language 应为 {} 中的一个", all.join(" ")));
    }
}

/// 人自己写的提示、流光词，哪种语言都照人写的。
#[test]
fn words_from_the_config_win_in_both_languages() {
    let _back = Back;
    let mine = [("tui.tips", "甲|乙 100%"), ("tui.home_tip", "先看这一句😀"), ("pulse.words", "想|再想"), ("pulse.words_later", "还在想|还在"), ("pulse.words_latest", "快了|就快了")];
    for lang in LANGS.lines().chain(["auto"]) {
        let all: Vec<_> = mine.iter().copied().chain([("ui.language", lang)]).collect();
        assert_eq!(config(&all), []);
        for (o, (_, want)) in [opt::TIPS, opt::HOME_TIP, opt::PULSE_WORDS, opt::PULSE_LATER, opt::PULSE_LATEST].into_iter().zip(mine) {
            assert_eq!(o.text("默认的"), want);
        }
    }
}

/// 模型分级的三档，每一种语言都有自己的写法，哪一种写法说的都是同一档。
#[test]
fn every_language_names_the_tiers() {
    use crate::core::Core;
    let _back = Back;
    let mut all = Vec::new();
    for (_, lang) in langs() {
        config(&[("ui.language", lang)]);
        all.push([1, 2, 3].map(words::tier));
    }
    assert_eq!(all, [["@旗舰", "@普通", "@轻量"], ["@flagship", "@normal", "@lite"]]);
    assert_eq!([1, 2, 3].map(|n| Core::tier_name(n, None)), ["@flagship", "@normal", "@lite"], "日志、配置里的写法，不能换");
    assert!(all.iter().all(|x| x.map(Core::tier) == [1, 2, 3]));
}
