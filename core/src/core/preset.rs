//! 预设：一个会话里 AI 能用哪几件工具、带哪几样环境信息。属于 core 层。
//!
//! 写法和旧版的一样，两边的会话、配置互相读得懂。会话记着的是整张名单，不是名字：配置里后来改了、删了这一张，会话照自己记着的走。
//! 核心里用的是一个数「关了哪几样」，一样一位，0 是全部功能；认不得、写坏了的往「不给」那一边靠。

use crate::base::split::lean;
use super::prompt::{ENV, FACTS, MODEL, USER};
use super::tools::{Arg::S, fill, join};
use super::{conf, edit, route};
use crate::base::json;
use crate::base::opt::{Why, index, split};
use crate::base::split::{apart, boot};

/// 自带的两张：全部功能、无功能。
pub const FULL: &str = "full";
pub const BARE: &str = "bare";

/// 能关的几样在名单里的键，一样一位。前六样的先后同事实的六样（`env-workdir` 是 `<env …>` 那一行里的目录），接着是时间、教学、记忆，工具在最后。
pub const KEYS: &str = apart!("cold", "env-machine\nenv-harness\nenv-profile\nenv-workdir\nenv-session\nenv-model\nenv-time\nenv-tool-guide\nmemory\nschedule_wakeup\nshell\nview\nsend_message\nsessions\nsubagent\njobs\nsession_usage\nweb\n");
/// `<env …>` 那一行里的时间。
const TIME: u32 = 1 << FACTS;
/// 「工具使用教学」，见 [`super::prompt::GUIDE`]。
pub const GUIDE: u32 = 2 << FACTS;
/// 记忆，见 [`super::memory`]。
pub const MEMORY: u32 = 4 << FACTS;
/// 旧版起初用的键。
pub const OLD_MEMORY: &str = "env-memory";
/// 几件工具从第几位起：直接调用的三件先后同 [`prompt::TOOLS`]，后面是在 `shell` 里用的（见 [`super::peers`]）。
pub const TOOL: u32 = FACTS as u32 + 3;
/// 直接调用的三件；在 `shell` 里用的几件。
pub const CALLED: u32 = 7 << TOOL;
pub const SHELL: u32 = 1 << (TOOL + 1);
pub const VIEW: u32 = 1 << (TOOL + 2);
pub const TYPED: u32 = 63 << (TOOL + 3);
pub const ALL: u32 = (1 << (TOOL + 9)) - 1;
pub const SESSIONS: u32 = 1 << (TOOL + 4);
pub const SUBAGENT: u32 = 1 << (TOOL + 5);
/// 用这个库的程序自己带的，由它照这一位提供；库里没有别的地方认得它。
pub const WEB: u32 = 1 << (TOOL + 8);

/// 会话里记着的那一格（`{"name":…,"unlisted":…,"features":{…}}`）关了哪几样。没有写成 `true` 的工具都关，除非名单外的都开；环境信息、记忆没有写的都开。
#[lean]
pub fn off(raw: &str) -> u32 {
    match json::get(raw, &["name"]).and_then(|n| n.as_str_raw()) {
        Some(FULL) => return 0,
        Some(BARE) => return ALL,
        _ => {}
    }
    let is = |v: json::Raw| v.0 == "true";
    let rest = json::get(raw, &["unlisted"]).is_some_and(is);
    let (mut off, mut bit, mut keys) = (0, 0, KEYS);
    while let Some((key, more)) = split(keys, '\n') {
        let of = |key: &str| json::get(raw, &["features", key]);
        // 不让编译器把这一格写成一张带地址的表：那种表每个进程都要占着改过的一份。
        let old = #[cold] || of(core::hint::black_box(OLD_MEMORY)).filter(|_| 1 << bit == MEMORY);
        off |= (!of(key).or_else(old).map_or(bit < TOOL || rest, is) as u32) << bit;
        (bit, keys) = (bit + 1, more);
    }
    off
}

/// 会话里记着的那一格（没有记的是空的）用不用叫 `name` 的技能：没有写的，照名单外的算。`skills` 是用这个库的程序写的，说的是每一个。
#[boot("turn")]
pub fn skill(raw: &str, name: &str) -> bool {
    let of = |key: &str| json::get(raw, &["features", key]);
    of(&["skill-", name].concat()).or_else(|| of("skills")).or_else(|| json::get(raw, &["unlisted"])).is_none_or(|v| v.0 == "true")
}

/// 会话里记着的那一格叫什么；没有写的是空的。
#[cold]
pub fn name(raw: &str) -> String {
    let mut name = String::new();
    json::get(raw, &["name"]).map(|n| n.unescape_into(&mut name));
    name
}

/// 键 `key` 属于叫 `name` 的那一张的，交回后面的一截。引号对不上的，认不出是哪一张：每一张都算，后面的一截是空的。
#[lean]
fn own<'a>(name: &str, key: &'a str) -> Option<&'a str> {
    let ("presets", key) = route::seg(key) else { return None };
    if torn(key) {
        return Some("");
    }
    let (who, rest) = route::seg(key);
    (who == name).then_some(rest)
}

/// 键名里少了一个引号，前一个、后一个都算。
#[boot]
pub fn torn(key: &str) -> bool {
    let mut open = 0;
    for b in key.bytes().filter(|b| matches!(b, b'"' | b'\'')) {
        open = match open {
            0 => b,
            q if q == b => 0,
            q => q,
        };
    }
    open != 0
}

/// 配置原文 `text` 里叫 `name` 的那一张，写成会话里记的那一格。没有写 `unlisted`、写错了的不算，名字不合写法的也不算。
#[lean]
pub fn find(name: &str, text: &str) -> Option<String> {
    if matches!(name, FULL | BARE) {
        return Some(fill("{\"name\":\"@\"}", &[S(name)]));
    }
    if name.is_empty() || name.starts_with('-') || name.chars().count() > 32 || name.contains(|c: char| c == '.' || c.is_whitespace() || c.is_control()) {
        return None;
    }
    // 名单照键排好；同一个键写了几遍，后面的算数。
    let (mut rest, mut list, mut bad) = (None, Vec::<(String, &str)>::new(), Vec::new());
    conf::each(text, &mut bad, &mut #[cold] |_, key, val| {
        let on = |yes: &str| if val == yes { "true" } else { "false" };
        let Some(key) = own(name, key) else { return Ok(()) };
        match route::seg(key) {
            ("unlisted", "") => rest = matches!(val, "on" | "off").then(|| on("on")),
            ("features", key) => {
                let key = route::seg(key).0;
                let at = list.iter().position(|x| *x.0 >= *key).unwrap_or(list.len());
                if list.get(at).is_some_and(|x| x.0 == key) {
                    list.remove(at);
                }
                list.insert(at, (key.into(), on("true")));
            }
            ("", _) => return Err(Why::Quote),
            _ => {}
        }
        Ok(())
    });
    // 里面有一行读不懂的，整张不算：那一行可能正是要关掉什么。
    if bad.iter().any(|b| own(name, &b.key).is_some()) {
        return None;
    }
    let mut all = String::new();
    for (key, on) in &list {
        all += &fill(if all.is_empty() { "\"@\":%" } else { ",\"@\":%" }, &[S(key), S(on)]);
    }
    Some(fill("{\"name\":\"@\",\"unlisted\":%,\"features\":{%}}", &[S(name), S(rest?), S(&all)]))
}

/// 自带的两张，再是配置原文 `text` 里自己定义的，照名字排。用不了的也在里面，见 [`find`]。
#[lean]
pub fn names(text: &str) -> Vec<String> {
    let mut names = vec![FULL.to_owned(), BARE.to_owned()];
    conf::each(text, &mut Vec::new(), &mut #[cold] |_, key, _| {
        if let ("presets", key) = route::seg(key)
            && let (name, _) = route::seg(key)
            && !names.iter().any(|n| n == name)
        {
            let at = names[2..].iter().position(|n| **n > *name).map_or(names.len(), |i| i + 2);
            names.insert(at, name.into());
        }
        Ok(())
    });
    names
}

/// 配置原文 `text` 去掉叫 `name` 的那一张；新会话默认用它的，默认回到全部功能。
#[lean]
pub fn dropped(text: &str, name: &str) -> Option<String> {
    let out = edit::remove(text, &join(&["presets.", &edit::word(name)?]));
    Some(if edit::get(text, conf::DEFAULT).as_deref() == Some(name) { edit::set(&out, conf::DEFAULT, "") } else { out })
}

/// 关掉的几样事实不带：换成上次带过的 `last`，看起来就是没有变。用户身份当成没有填，带过的要说一声没有了。
///
/// 模型那一样关掉了的，日志里就没有哪里写着这一轮用的是哪个、哪一档强度：交回它，写成另外一格 `,"model":"…"`，重开时照它（见
/// [`super::session`] 的 `restore`），不告诉 AI。
#[lean]
pub fn mute(off: u32, now: &mut [String; FACTS], last: &[String; FACTS]) -> String {
    let used = if off >> MODEL & 1 != 0 { fill(",\"model\":\"@\"", &[S(&now[MODEL])]) } else { String::new() };
    let (env, none) = (&mut now[ENV], String::new());
    // 没有带过的是空的；带过的那一行里可能本来就没有目录。
    if let Some(line) = env.strip_suffix("/>") {
        let (time, dir) = line.split_at(line.find(" cwd=").unwrap_or(line.len()));
        *env = join(&[if off & TIME != 0 { "<env" } else { time }, if off >> ENV & 1 != 0 { "" } else { dir }, "/>"]);
    }
    for (i, now) in now.iter_mut().enumerate() {
        let gone = if i == ENV { now == "<env/>" } else { off >> i & 1 != 0 };
        if gone {
            now.clone_from(if i == USER { &none } else { &last[i] });
        }
    }
    used
}

/// 名字是 `name` 的工具关掉了。
#[cold]
pub fn denied(off: u32, name: &str) -> bool {
    index(KEYS, b'\n', name).is_some_and(|i| i >= TOOL as usize && off >> i & 1 != 0)
}

/// 工具说明（[`prompt::TOOLS`]）的一段里，后一件工具前面的逗号在第几个字节。`w` 是逗号和一件工具的开头。
#[cold]
pub fn cut(s: &str, w: &[u8]) -> usize {
    let (b, mut i, mut k) = (s.as_bytes(), 0, 0);
    while k < w.len() {
        k = if b[i] == w[k] { k + 1 } else { 0 };
        i += 1;
    }
    i - k
}

#[cfg(test)]
mod tests {
    use super::*;

    const TEXT: &str = "[presets.\"审查脚本😀\"]\nunlisted = \"off\"\n[presets.\"审查脚本😀\".features]\nview = true\nenv-session = false\nshell = \"on\"\nview = false\n\"mcp-a.b\\c\" = true\nview = true\n\
        [presets.全开]\nunlisted = \"on\"\nfeatures.shell = false\n[presets.没写]\nfeatures.view = true\n[presets.写错]\nunlisted = \"maybe\"\n[presets.\"a.b\"]\nunlisted = \"on\"\n[presets.-x]\nunlisted = \"on\"";

    /// 关了的几样，照名单里的键写。
    fn shut(off: u32) -> Vec<&'static str> {
        KEYS.lines().enumerate().filter(|k| off >> k.0 & 1 == 1).map(|k| k.1).collect()
    }

    #[test]
    fn a_preset_in_the_config_is_written_like_the_old_format() {
        let raw = find("审查脚本😀", TEXT).unwrap();
        // 键照字节排，写了几遍的照最后一遍；开关写成别的值的是关。
        assert_eq!(raw, r#"{"name":"审查脚本😀","unlisted":false,"features":{"env-session":false,"mcp-a.b\\c":true,"shell":false,"view":true}}"#);
        assert!(json::valid(&raw));
        assert_eq!(shut(off(&raw)), ["env-session", "schedule_wakeup", "shell", "send_message", "sessions", "subagent", "jobs", "session_usage", "web"]);
        assert_eq!(find("全开", TEXT).unwrap(), r#"{"name":"全开","unlisted":true,"features":{"shell":false}}"#);
        for name in ["没写", "写错", "a.b", "-x", "没有这一张", "", "a b", &"长".repeat(33)] {
            assert_eq!(find(name, TEXT), None, "{name}");
        }
        assert_eq!((find(FULL, ""), find(BARE, "")), (Some("{\"name\":\"full\"}".into()), Some("{\"name\":\"bare\"}".into())));
    }

    /// 自带的两张在前，自己的照名字排，写了几处的只有一张。
    #[test]
    fn the_names_are_in_order() {
        assert_eq!(names(TEXT), [FULL, BARE, "-x", "a.b", "全开", "写错", "审查脚本😀", "没写"]);
        assert_eq!(names(""), [FULL, BARE]);
        // 自己写了一份 `full` 的，还是自带的那一张。
        assert_eq!(names("[presets.b]\nunlisted = \"on\"\n[presets.full]\nunlisted = \"off\"\n[presets.a.features]\nview = true\n[presets.b.features]\nview = true\n"), [FULL, BARE, "a", "b"]);
    }

    #[test]
    fn a_dropped_default_falls_back_to_all_features() {
        const TEXT: &str = "# 头\r\nsessions.default = \"审查😀\"  # 尾\r\n\r\n[presets.\"审查😀\"]\r\nunlisted = \"on\"\r\n\r\n[presets.\"审查😀\".features]\r\nview = false\r\n\r\n[ui]\r\nlanguage = \"zh\"\r\n";
        assert_eq!(dropped(TEXT, "审查😀").unwrap(), "# 头\r\n\r\n[ui]\r\nlanguage = \"zh\"\r\n");
        // 默认的是别的，照旧。
        let other = TEXT.replace("default = \"审查😀\"", "default = \"bare\"");
        assert_eq!(dropped(&other, "审查😀").unwrap(), "# 头\r\nsessions.default = \"bare\"  # 尾\r\n\r\n[ui]\r\nlanguage = \"zh\"\r\n");
        assert_eq!((dropped(TEXT, "没有").as_deref(), dropped(TEXT, "a'b\"c")), (Some(TEXT), None));
    }

    /// 写法合 TOML、这边读不懂的，不能当作没有写：那样关掉的又开了。
    #[test]
    fn a_preset_with_a_line_that_cannot_be_read_is_not_used() {
        let shell = |text: &str| find("我的😀", &["[presets.\"我的😀\"]\nunlisted = \"on\"\n", text].concat()).map(|raw| denied(off(&raw), "shell"));
        for text in ["\"features\".shell = false", "features.'shell' = false", "[presets.\"我的😀\".\"features\"]\nshell = false", "['presets'.'我的😀'.'features']\n\"shell\" = false", "features . shell = false", "[ presets . \"我的😀\" . features ]\nshell = false", "features = { shell = \"false\" }"] {
            assert_eq!(shell(text), Some(true), "{text}");
        }
        for text in ["features = { shell = false }", "features = { view = true, shell = false }", "features.shell = \"false", "features.shell = 'false' 结尾😀", "unlisted = \"off", "[presets.\"我的😀.features]\nshell = false", "[presets.'别的]\nunlisted = \"on\"",
            "[presets.我的😀\".features]\nshell = false", "[presets.\"我的😀.features]\n\"shell\" = false", "features.\"shell = false", "features.shell' = false", "\"features.shell = false"] {
            assert_eq!(shell(text), None, "{text}");
        }
        // 名字里本来就有引号的，不是少了一个。
        assert_eq!(find("it's", "[presets.\"it's\"]\nunlisted = \"on\"\nfeatures.shell = false\n[presets.'a\"b']\nunlisted = \"on\"").map(|raw| denied(off(&raw), "shell")), Some(true));
        // 别的预设、别的项写坏了不管它。
        assert_eq!(shell("features.shell = false\n[presets.别的]\nunlisted = \"on\nfeatures = { shell = false }\n[tui]\nmax_rows = \"3"), Some(true));
    }

    #[test]
    fn what_cannot_be_read_is_turned_off() {
        let tools = ["schedule_wakeup", "shell", "view", "send_message", "sessions", "subagent", "jobs", "session_usage", "web"];
        for raw in ["", "null", "[]", "\"bare\"", "{}", "{\"name\":\"x\"}", "{\"name\":\"x\",\"unlisted\":\"on\"}", "{\"name\":\"x\",\"unlisted\":1,\"features\":[]}", "{\"features\":{\"view\":\"true\"}}"] {
            assert_eq!(shut(off(raw)), tools, "{raw}");
        }
        assert_eq!((off("{\"name\":\"full\"}"), off("{\"以后的格\" : 1,\"name\" : \"bare\"}")), (0, ALL));
        // 认不得的功能名不起作用，也不会让别的打开。
        assert_eq!(shut(off(r#"{"name":"x","unlisted":true,"features":{"shel":false,"apply_patch":false,"env-time":0}}"#)), ["env-time"]);
        assert_eq!(KEYS.lines().count(), ALL.count_ones() as usize);
        assert_eq!(ALL, CALLED | TYPED | (1 << TOOL) - 1);
        for (i, name) in tools.iter().enumerate() {
            assert!(denied(1 << TOOL << i, name) && !denied(ALL ^ 1 << TOOL << i, name), "{name}");
        }
        assert!(!denied(ALL, "env-time") && !denied(ALL, "没有的😀"));
    }

    #[test]
    fn a_line_of_facts_that_is_turned_off_is_not_told() {
        let line = |s: &str| s.to_string();
        let now = || [line("机"), line("版"), line("<user>人"), line("<env time=\"周三\" timezone=\"UTC\" cwd=\"/家 cwd=\\\"😀\"/>"), line("会"), line("模")];
        let last = [line("旧机"), String::new(), line("<user>旧人"), line("旧的"), line("旧会"), line("旧模")];
        for (off, env) in [(0, "<env time=\"周三\" timezone=\"UTC\" cwd=\"/家 cwd=\\\"😀\"/>"), (TIME, "<env cwd=\"/家 cwd=\\\"😀\"/>"), (1 << ENV, "<env time=\"周三\" timezone=\"UTC\"/>"), (1 << ENV | TIME, "旧的")] {
            let mut got = now();
            mute(off, &mut got, &last);
            assert_eq!(got, [line("机"), line("版"), line("<user>人"), line(env), line("会"), line("模")]);
        }
        for i in (0..FACTS).filter(|&i| i != ENV) {
            let (mut got, mut want) = (now(), now());
            mute(1 << i, &mut got, &last);
            want[i] = if i == USER { String::new() } else { last[i].clone() };
            assert_eq!(got, want);
        }
        let mut got = now();
        mute(ALL, &mut got, &last);
        // 用户身份带过的，关掉以后要说一声没有了，不是当成没有变。
        assert_eq!(got, [line("旧机"), String::new(), String::new(), line("旧的"), line("旧会"), line("旧模")]);
    }
}
