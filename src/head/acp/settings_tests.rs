//! 图形界面从 `mi acp` 改配置的四种请求：`_litemiyu/settings/…`、`_litemiyu/prompt/…`。属于 head 层。

use super::*;
use crate::base::fsx;
use crate::core::written;

const LIST: &str = "_litemiyu/settings/list";
const SET: &str = "_litemiyu/settings/set";
const GET: &str = "_litemiyu/prompt/get";
const PROMPT: &str = "_litemiyu/prompt/set";
/// 用着的语言没有写，跟着系统（测试里是中文）。
const LANGUAGE: &str = r#"{"key":"ui.language","group":"display","groupLabel":"界面","label":"界面语言","help":"界面文字使用的语言。选择「跟随系统」时使用系统的语言。修改以后立即生效。","kind":"choice","value":"auto","default":"auto","choices":[{"value":"auto","label":"跟随系统"},{"value":"zh","label":"中文"},{"value":"en","label":"English"}],"isDefault":true}"#;
const REST: [&str; 9] = [
    r#"{"key":"tui.history_shared","group":"display","groupLabel":"界面","label":"共享输入历史","help":"所有会话共用输入历史。关闭后，按 ↑ 和 Ctrl+R 只能找到在当前会话中输入过的内容。","kind":"choice","value":"true","default":"true","choices":[{"value":"true","label":"开启"},{"value":"false","label":"关闭"}],"isDefault":true}"#,
    r#"{"key":"sessions.default","group":"new_session","groupLabel":"新会话","label":"默认预设","help":"新会话默认使用的预设。","kind":"choice","value":"full","default":"full","choices":[{"value":"full","label":"全部功能"},{"value":"bare","label":"无功能"}],"isDefault":true}"#,
    r#"{"key":"compaction.line","group":"compaction","groupLabel":"压缩","label":"压缩触发线","help":"上下文用到窗口的百分之多少时自动压缩。0 表示不自动压缩。","kind":"int","value":80,"default":80,"min":0,"max":100,"isDefault":true}"#,
    r#"{"key":"jobs.max_running","group":"sessions","groupLabel":"后台命令","label":"最长运行时间","help":"一条后台命令最多运行多久，到了时间就终止它，并且告诉 AI。0 表示不限制。","kind":"duration","value":"2h","default":"2h","min":0,"max":MOST,"isDefault":true}"#,
    r#"{"key":"profile.name","group":"profile","groupLabel":"用户提示词","label":"用户名称","help":"AI 对你的称呼，例如名字、昵称。","kind":"text","value":null,"default":null,"maxLength":64,"isDefault":true}"#,
    r#"{"key":"profile.preferred_reply_language","group":"profile","groupLabel":"用户提示词","label":"期望回复语言","help":"AI 默认使用哪种语言回复。你可以随时在对话里让 AI 更换。","kind":"text","value":null,"default":null,"maxLength":64,"isDefault":true}"#,
    r#"{"key":"profile.about","group":"profile","groupLabel":"用户提示词","label":"具体描述","help":"你想让 AI 了解的关于你的信息。","kind":"multiline","value":null,"default":null,"maxLength":2000,"isDefault":true}"#,
    r#"{"key":"tool.block_dangerous","group":"tools","groupLabel":"工具","label":"拦截危险命令","help":"不运行 AI 的这几种命令：结束上级进程或全部进程，退出登录，删除家目录、~/.config 等整个目录，把全部设备交给容器。只能防止失误。","kind":"choice","value":"true","default":"true","choices":[{"value":"true","label":"开启"},{"value":"false","label":"关闭"}],"isDefault":true}"#,
    r#"{"key":"skills.agents_dir","group":"skills","groupLabel":"技能","label":"共用技能","help":"同时使用 ~/.agents/skills 中的技能，它们由多个 AI agent 共用","kind":"choice","value":"false","default":"false","choices":[{"value":"true","label":"开启"},{"value":"false","label":"关闭"}],"isDefault":true}"#,
];

impl Editor {
    pub fn conf(&self, name: &str) -> PathBuf {
        self.dir.join("home/config").join(name)
    }

    pub fn holds(&self, name: &str) -> String {
        std::fs::read_to_string(self.conf(name)).unwrap_or_default()
    }

    /// 问一句，回答的那一行。
    #[track_caller]
    pub fn get(&mut self, method: &str, params: &str) -> String {
        self.call(method, params).1
    }

    #[track_caller]
    fn set(&mut self, key: &str, value: &str) -> String {
        self.get(SET, &format!("{{\"key\":\"{key}\",\"value\":{value}}}"))
    }
}

fn run(prog: &str, args: &[&std::ffi::OsStr]) -> String {
    let out = Command::new(prog).args(args).output().unwrap();
    assert!(out.status.success(), "{prog}");
    String::from_utf8(out.stdout).unwrap().trim().into()
}

pub fn mode(path: &Path, mode: &str) {
    run("chmod", &[mode.as_ref(), path.as_ref()]);
}

/// 配置里去掉写着 `key`（带分组）的那一行。
fn without(text: &str, key: &str) -> String {
    let (group, name) = key.split_once('.').unwrap();
    let mut here = false;
    text.split_inclusive('\n')
        .filter(|l| {
            if l.starts_with('[') {
                here = l.starts_with(&format!("[{group}]"));
            }
            !(here && l.trim_start().starts_with(name))
        })
        .collect()
}

/// 不照办的：错误码、是哪一格、代号。
pub fn no(line: &str) -> (&str, &str, &str) {
    let data = |k| at(line, &["error", "data", k]).trim_matches('"');
    (code(line), data("field"), data("reason"))
}

/// 几项都在，格子、字和配置程序的一样；换了语言，下一句就照新的写；恢复默认以后照系统的。
#[test]
fn the_settings_are_listed_with_the_words_of_the_config_program() {
    let fake = serve(|_, _| says("好"));
    let mut e = Editor::gui("acp-set-list", &fake, "");
    let line = e.get(LIST, "{}");
    let max = at(&line, &["result", "items", "4", "max"]);
    assert!(max.parse::<u64>().unwrap() >= 7200, "{max}");
    let all = [&[LANGUAGE], &REST[..]].concat().join(",").replace("MOST", max);
    assert_eq!(at(&line, &["result"]), format!("{{\"items\":[{all}],\"broken\":null,\"ignored\":[]}}"));
    let line = e.set("ui.language", "\"en\"");
    assert_eq!((at(&line, &["result", "groupLabel"]), at(&line, &["result", "value"]), at(&line, &["result", "isDefault"])), ("\"Interface\"", "\"en\"", "false"), "{line}");
    let line = e.set("compaction.line", "101");
    assert_eq!(at(&line, &["error", "message"]), "\"must be an integer, 0 to 100\"");
    for (key, group, label) in [("tui.history_shared", "Interface", "HISTORY"), ("tool.block_dangerous", "Tools", "BLOCK"), ("skills.agents_dir", "Skills", "SHARED_SKILLS")] {
        let line = e.set(key, "\"false\"");
        let said = |name: &str| include_str!("../../config/say/en.rs").lines().find_map(|l| l.strip_prefix(&format!("pub const {name}: &str = "))?.strip_suffix(';')).unwrap();
        let help = format!("{label}_IS");
        assert_eq!(["groupLabel", "label", "help", "value"].map(|k| at(&line, &["result", k])), [&*quoted(group), said(label), said(&help), "\"false\""], "{line}");
        assert_eq!(at(&e.set(key, "\"关闭\""), &["error", "message"]), "\"must be true or false\"");
        e.set(key, "null");
    }
    let line = e.set("ui.language", "null");
    assert_eq!(at(&line, &["result"]), LANGUAGE);
}

/// 改一项：交回改完的样子，文件里只有那一项变，注释、次序、写坏的行、认不得的项都还在；恢复默认是删掉那一行。
#[test]
fn a_setting_is_written_without_touching_anything_else() {
    let fake = serve(|_, _| says("好"));
    let more = "# 手写的注释😀\n\n[compaction]   # 这一组\nline = 70 # 七成\n以后的 = 1\n[ui]\nlanguage=\"zh\"\n这一行写坏了\n[presets.\"看图🐚\"]\nunlisted = \"off\"\n";
    let mut e = Editor::gui("acp-set-one", &fake, more);
    let was = e.holds("config.toml");
    let long = "长".repeat(2000);
    let about = format!("\"{long}\"");
    for (key, value, want, kept) in [
        ("compaction.line", "80", "80", "80"),
        ("compaction.line", "\" 0 \"", "0", "0"),
        ("jobs.max_running", "\"30m\"", "\"30m\"", "30m"),
        ("jobs.max_running", "\"2 小时\"", "\"2h\"", "2h"),
        ("jobs.max_running", "\"0\"", "\"0\"", "0"),
        ("ui.language", "\"en\"", "\"en\"", "en"),
        ("sessions.default", "\"看图🐚\"", "\"看图🐚\"", "看图🐚"),
        ("sessions.default", "\"full\"", "\"full\"", "full"),
        ("tui.history_shared", "\"false\"", "\"false\"", "false"),
        ("tool.block_dangerous", "\"false\"", "\"false\"", "false"),
        ("tool.block_dangerous", "\"true\"", "\"true\"", "true"),
        ("skills.agents_dir", "\" true \"", "\"true\"", "true"),
        ("profile.name", "\"  小“明” \\\"甲\\\\\\u4e59\\ud83d\\ude00 \"", "\"小“明” \\\"甲\\\\乙😀\"", "小“明” \"甲\\乙😀"),
        ("profile.preferred_reply_language", "\"日本語\"", "\"日本語\"", "日本語"),
        ("profile.about", "\"第一行\\n\\t第二行 # 不是注释\"", "\"第一行\\n\\t第二行 # 不是注释\"", "第一行\n\t第二行 # 不是注释"),
        ("profile.about", &about, &about, &long),
    ] {
        let line = e.set(key, value);
        assert_eq!((at(&line, &["result", "value"]), at(&line, &["result", "isDefault"])), (want, "false"), "{key} {value} {line}");
        let now = e.holds("config.toml");
        assert_eq!(written(&now, key).as_deref(), Some(kept), "{key}");
        // 那一项以外，一个字节都没有变。
        let rest = without(&was, key);
        assert!(without(&now, key).trim_end_matches(&format!("[{}]\n", key.split_once('.').unwrap().0)).trim_end() == rest.trim_end(), "{key}\n{now}");
        for back in ["null", "\"  \""] {
            let line = e.set(key, back);
            assert_eq!(at(&line, &["result", "isDefault"]), "true", "{key} {line}");
            let now = e.holds("config.toml");
            assert!(written(&now, key).is_none() && now.starts_with(rest.trim_end()), "{key}\n{now}");
        }
        std::fs::write(e.conf("config.toml"), &was).unwrap();
    }
    // 写进去的带着引号，和配置程序写的一样。
    e.set("ui.language", "\"en\"");
    assert!(e.holds("config.toml").contains("\nlanguage = \"en\"\n") || e.holds("config.toml").contains("\nlanguage=\"en\"\n"), "{}", e.holds("config.toml"));
    e.set("ui.language", "\"zh\"");
    // 开关不加引号。
    e.set("tool.block_dangerous", "\"false\"");
    assert!(e.holds("config.toml").contains("\nblock_dangerous = false\n"), "{}", e.holds("config.toml"));
    // 一样的不写：文件还是原来的那一个。
    let one = fsx::stat(&e.conf("config.toml")).unwrap();
    e.set("compaction.line", "70");
    assert!(fsx::stat(&e.conf("config.toml")).unwrap() == one);
}

/// 收不下的各有代号，文件一个字节都不变。
#[test]
fn a_refused_setting_has_its_code_and_writes_nothing() {
    let fake = serve(|_, _| says("好"));
    let mut e = Editor::gui("acp-set-no", &fake, "[presets.坏的]\nunlisted = 3\n");
    let was = e.holds("config.toml");
    let [name, about] = [65, 2001].map(|n| format!("\"{}\"", "字".repeat(n)));
    // 说的是应当怎么写，不说一句「无效」。
    let want = |key: &str, value: &str| match key {
        "compaction.line" => "应为 0 到 100 的整数",
        "ui.language" => r#"应为 \"auto\" \"zh\" \"en\" 中的一个"#,
        "sessions.default" => "预设不存在",
        "tool.block_dangerous" | "skills.agents_dir" | "tui.history_shared" => "应为 true 或 false",
        _ if value.len() > 1000 => "最多 2000 个字",
        _ if value.len() > 100 => "最多 64 个字",
        _ => "应为不含控制字符的文字",
    };
    for (key, value) in [
        ("compaction.line", "101"), ("compaction.line", "-1"), ("compaction.line", "80.5"), ("compaction.line", "true"), ("compaction.line", "[80]"), ("compaction.line", "\"八十\""),
        ("compaction.line", "99999999999999999999"), ("jobs.max_running", "3600"), ("jobs.max_running", "\"abc\""), ("jobs.max_running", "\"999999999h\""), ("jobs.max_running", "\"-1m\""),
        ("ui.language", "\"fr\""), ("ui.language", "1"), ("ui.language", "\"English\""), ("sessions.default", "\"没有的\""), ("sessions.default", "\"坏的\""), ("sessions.default", "{}"),
        ("profile.name", &name), ("profile.name", "\"两\\n行\""), ("profile.name", "\"\\u0000\""), ("profile.name", "7"), ("profile.about", &about), ("profile.about", "\"\\u001b[2J\""),
    ] {
        let line = e.set(key, value);
        assert_eq!(no(&line), ("-32602", "value", "bad_value"), "{key} {value} {line}");
        let (said, span) = (at(&line, &["error", "message"]).trim_matches('"'), key == "jobs.max_running");
        assert!(if span { said.starts_with("应为 \\\"30m\\\" 或") } else { said == want(key, value) }, "{key} {value} {line}");
    }
    for (params, want) in [
        (r#"{"key":"tui.theme_mode","value":"dark"}"#, ("-32602", "key", "unknown_key")),
        (r#"{"key":"compaction.prepare","value":true}"#, ("-32602", "key", "unknown_key")),
        (r#"{"key":"providers.p.base_url","value":"http://x"}"#, ("-32602", "key", "unknown_key")),
        (r#"{"key":"","value":1}"#, ("-32602", "key", "unknown_key")),
        (r#"{"key":7,"value":1}"#, ("-32602", "key", "bad_value")),
        ("{}", ("-32602", "key", "bad_value")),
        ("null", ("-32602", "key", "bad_value")),
        ("[]", ("-32602", "key", "bad_value")),
    ] {
        let line = e.get(SET, params);
        assert_eq!((no(&line), at(&line, &["error", "message"])), (want, "\"设置项不存在\""), "{params} {line}");
    }
    assert_eq!(e.holds("config.toml"), was);
    let line = e.get("_litemiyu/settings/reset", "{}");
    assert_eq!(code(&line), "-32601");
}

/// 没有配置文件、空的：几项都是默认的；改一项就新建一个，只有自己读得到。连目录都没有的也建。
#[test]
fn an_absent_or_empty_file_is_filled() {
    let dir = test_dir("acp-set-none");
    std::fs::create_dir_all(dir.join("work")).unwrap();
    configurator(&dir, "");
    let mut e = Editor::again(&dir);
    for round in 0..2 {
        let line = e.get(LIST, "{}");
        assert_eq!((at(&line, &["result", "items", "3", "isDefault"]), at(&line, &["result", "broken"])), ("true", "null"), "{line}");
        let line = e.set("profile.name", "\"甲\"");
        assert_eq!(at(&line, &["result", "value"]), "\"甲\"", "{line}");
        assert_eq!(e.holds("config.toml").trim(), "[profile]\nname = \"甲\"");
        if round == 0 {
            assert_eq!(crate::testkit::peek::mode(&e.conf("config.toml")), "600");
            std::fs::write(e.conf("config.toml"), "").unwrap();
        }
    }
}

/// 整份读不出来的不列、不写；写坏几行的照用，坏在哪里写在 `ignored` 里；写不进的说为什么。
#[test]
fn a_file_it_cannot_read_is_never_overwritten() {
    let fake = serve(|_, _| says("好"));
    let mut e = Editor::gui("acp-set-broken", &fake, "");
    let (path, dir) = (e.conf("config.toml"), e.dir.join("home/config"));
    let was = std::fs::read(&path).unwrap();
    let bytes = [&was[..], b"# \xff\xfe\n"].concat();
    std::fs::write(&path, &bytes).unwrap();
    let line = e.get(LIST, "{}");
    let result = at(&line, &["result"]);
    assert_eq!(result, "{\"items\":[],\"broken\":\"无法读取 config.toml（不是 UTF-8 编码），已使用默认值\",\"ignored\":[]}");
    for value in ["70", "null", "101"] {
        let line = e.set("compaction.line", value);
        assert_eq!(no(&line), ("-32602", "config", "config_broken"), "{line}");
    }
    assert_eq!(std::fs::read(&path).unwrap(), bytes);
    std::fs::write(&path, &was).unwrap();
    mode(&path, "000");
    let line = e.set("compaction.line", "70");
    assert_eq!((no(&line), at(&line, &["error", "message"])), (("-32602", "config", "config_broken"), "\"无法读取 config.toml（权限不足），已使用默认值\""));
    // 目录、文件只能读的：说没有存成，后面的照常。
    mode(&path, "400");
    let line = e.set("compaction.line", "70");
    assert_eq!((no(&line), at(&line, &["error", "message"])), (("-32603", "", "internal"), "\"无法保存：权限不足\""));
    mode(&path, "600");
    mode(&dir, "500");
    let lines = [e.set("compaction.line", "70"), e.get(PROMPT, r#"{"text":"字"}"#)];
    mode(&dir, "700");
    for line in lines {
        assert_eq!(no(&line), ("-32603", "", "internal"), "{line}");
    }
    assert_eq!(std::fs::read(&path).unwrap(), was);
    assert!(!e.conf("config.toml.new").exists() && !e.conf("prompt.md").exists());
    // 坏了几行的。
    std::fs::write(&path, [&was[..], "[ui]\nnope = 1\n写坏了\n[compaction]\nline = 300\n[sessions]\ndefault = \"不见了🐚\"\n".as_bytes()].concat()).unwrap();
    let line = e.get(LIST, "{}");
    let said = at(&line, &["result", "ignored"]);
    assert_eq!((said.matches("已忽略 config.toml 第").count(), at(&line, &["result", "broken"])), (4, "null"), "{said}");
    assert_eq!((at(&line, &["result", "items", "3", "value"]), at(&line, &["result", "items", "3", "isDefault"])), ("80", "false"), "{line}");
    let order = ["ui.nope", "compaction.line", "sessions.default"].map(|k| said.find(k).unwrap());
    assert!(order.is_sorted(), "{said}");
    // 引号写错的那一行也在，不是默认：不然人看不到「恢复默认」。
    std::fs::write(&path, [&was[..], "[compaction]\nline = \"七十\n[jobs]\nmax_running = '30m\n".as_bytes()].concat()).unwrap();
    let line = e.get(LIST, "{}");
    for (i, val) in [("3", "80"), ("4", "\"2h\"")] {
        assert_eq!((at(&line, &["result", "items", i, "value"]), at(&line, &["result", "items", i, "isDefault"])), (val, "false"), "{line}");
    }
    std::fs::write(&path, [&was[..], "写坏了\n[compaction]\nline = 300\n".as_bytes()].concat()).unwrap();
    // 写错了的一项恢复默认，那一行就没有了。
    let line = e.set("compaction.line", "null");
    assert_eq!(at(&line, &["result", "isDefault"]), "true");
    assert!(!e.holds("config.toml").contains("300") && e.holds("config.toml").contains("写坏了\n"));
}

/// 提示词：没有写过的、写了的、恢复的；很长的、有表情的一个字不差；末尾的空白不算。下一句话就用上。
#[test]
fn the_prompt_is_read_written_and_reset() {
    let fake = serve(|_, _| says("好"));
    let mut e = Editor::gui("acp-set-prompt", &fake, "");
    let none = "{\"text\":\"\",\"builtin\":true}";
    assert_eq!(at(&e.get(GET, "{}"), &["result"]), none);
    let long = "回答要短。🐱\n".repeat(40_000);
    for text in ["回答要短。🐱", "  两行\n\t第二行\r\n第三行", long.trim_end()] {
        for tail in ["", "\n\n  "] {
            let line = e.get(PROMPT, &format!("{{\"text\":{}}}", quoted(&[text, tail].concat())));
            assert_eq!(at(&line, &["result"]), format!("{{\"text\":{},\"builtin\":false}}", quoted(text)));
            assert_eq!(e.holds("prompt.md"), [text, "\n"].concat());
            // 一样的不再写一遍。
            let one = fsx::stat(&e.conf("prompt.md")).unwrap();
            e.get(PROMPT, &format!("{{\"text\":{}}}", quoted(text)));
            assert!(fsx::stat(&e.conf("prompt.md")).unwrap() == one);
        }
    }
    let line = e.get(PROMPT, "{\"text\":\"只说甲乙丙\",\"reset\":false}");
    assert_eq!(at(&line, &["result", "builtin"]), "false");
    let id = e.open();
    let n = e.say(&id, "嗨");
    e.until(n);
    assert!(fake.bodies().iter().any(|r| r.contains("只说甲乙丙")), "没有用上新的提示词");
    for params in ["{}", "null", r#"{"text":7}"#, r#"{"reset":"true"}"#, r#"{"reset":false}"#, r#"{"text":"字","reset":true}"#, r#"{"text":7,"reset":true}"#] {
        let line = e.get(PROMPT, params);
        assert_eq!(no(&line), ("-32602", "text", "bad_value"), "{params} {line}");
    }
    assert_eq!(e.holds("prompt.md"), "只说甲乙丙\n");
    for params in [r#"{"reset":true}"#, r#"{"reset":true,"text":null}"#, r#"{"text":" \n"}"#] {
        assert_eq!(at(&e.get(PROMPT, params), &["result"]), none, "{params}");
        assert!(!e.conf("prompt.md").exists());
        e.get(PROMPT, "{\"text\":\"又写\"}");
    }
    // 指着的那一份还没有的，也算自己写了；恢复默认去掉的是这个链接。
    let far = e.dir.join("别处.md");
    std::fs::remove_file(e.conf("prompt.md")).unwrap();
    run("ln", &["-s".as_ref(), far.as_ref(), e.conf("prompt.md").as_ref()]);
    assert_eq!(at(&e.get(GET, "{}"), &["result"]), "{\"text\":\"\",\"builtin\":false}");
    assert_eq!(at(&e.get(PROMPT, "{\"reset\":true}"), &["result"]), none);
    assert!(std::fs::symlink_metadata(e.conf("prompt.md")).is_err());
    // 指到别处的，写进它指的那一份；读不出来的不换掉，说在 `ignored` 里。
    std::fs::write(&far, "原来的\n").unwrap();
    run("ln", &["-s".as_ref(), far.as_ref(), e.conf("prompt.md").as_ref()]);
    e.get(PROMPT, "{\"text\":\"新的\"}");
    assert_eq!(std::fs::read_to_string(&far).unwrap(), "新的\n");
    std::fs::write(&far, b"\xff\n").unwrap();
    assert_eq!(no(&e.get(PROMPT, "{\"text\":\"新的\"}")), ("-32603", "", "internal"));
    assert_eq!((at(&e.get(GET, "{}"), &["result"]), std::fs::read(&far).unwrap()), ("{\"text\":\"\",\"builtin\":false}", b"\xff\n".to_vec()));
    assert!(at(&e.get(LIST, "{}"), &["result", "ignored"]).contains("prompt.md"));
}

/// 改完当场用上：先回答，再给开着的会话报配置项；一轮在跑的时候也答。没有变的不报。
#[test]
fn a_change_is_used_at_once_and_open_sessions_hear_of_it() {
    let hold = Arc::new(AtomicBool::new(true));
    let held = hold.clone();
    // `serve_held` 只在两段中间按住，这里的回答只有一段。
    let fake = serve(move |_, _| {
        wait("放行", || !held.load(Ordering::Relaxed));
        says("好")
    });
    let mut e = Editor::gui("acp-set-live", &fake, "");
    let id = e.open();
    let n = e.say(&id, "嗨");
    // 模型的资料取完了也报一次，什么时候取完说不准：那一次写的还是中文。
    let told = |e: &Editor, word: &str| e.side.borrow().iter().any(|u| u.contains("config_option_update") && u.contains(word));
    let line = e.set("ui.language", "\"en\"");
    assert_eq!(at(&line, &["result", "label"]), "\"Language\"");
    assert!(!told(&e, "\"Model\""), "先报了配置项，后回答");
    while !e.aside("config_option_update").contains("\"Model\"") {}
    hold.store(false, Ordering::Relaxed);
    e.until(n);
    // 没有变的不报。取资料的总有取完的时候，所以有一回没有报就行；每一回都报的过不去。
    let quiet = (0..20).any(|_| {
        e.side.borrow_mut().clear();
        e.set("ui.language", "\"en\"");
        e.get(LIST, "{}");
        !told(&e, "")
    });
    assert!(quiet, "没有变也报了");
    // 出错的话也换了语言。
    assert_eq!(at(&e.get("session/prompt", &format!("{{\"sessionId\":{id},\"prompt\":[]}}")), &["error", "message"]), "\"The prompt is empty\"");
}

/// 密钥只进不出：配置、环境变量、`secrets.toml` 里的，写错了位置的，一句回答、一行标准错误里都没有。
#[test]
fn no_answer_has_a_secret_in_it() {
    let fake = serve(|_, _| says("好"));
    let more = "[providers.q]\nbase_url = \"http://q\"\nkey = { secret = \"q\" }\nheaders = [\"X: sk-in-a-header\"]\n[providers.r]\nkey = \"sk-in-the-config\"\n[ui]\nlanguage = \"sk-in-a-wrong-place\"\n";
    let mut e = Editor::gui("acp-set-secret", &fake, more);
    std::fs::write(e.conf("secrets.toml"), "q = \"sk-in-secrets\"\n").unwrap();
    let mut all = String::new();
    for (method, params) in [
        (LIST, "{}"), (SET, r#"{"key":"compaction.line","value":70}"#), (SET, r#"{"key":"compaction.line","value":"sk-as-a-value"}"#), (SET, r#"{"key":"sk-as-a-key","value":1}"#),
        (SET, r#"{"key":"providers.r.key","value":"sk-as-a-value"}"#), (GET, "{}"), (PROMPT, r#"{"text":"甲","reset":"sk-as-a-value"}"#), (PROMPT, r#"{"text":"甲"}"#), (LIST, "{}"),
    ] {
        all.push_str(&e.get(method, params));
    }
    all.push_str(&e.told());
    assert!(!all.contains("sk-"), "{all}");
    assert!(all.contains("ui.language"), "写错的那一行没有说：{all}");
}

/// 应用和别的程序同时改：两边改的都在，谁都不丢；文件里别的字也都在。
#[test]
fn changes_made_at_the_same_time_are_all_kept() {
    let fake = serve(|_, _| says("好"));
    let mut e = Editor::gui("acp-set-both", &fake, "# 留着😀\n");
    let path = e.conf("config.toml");
    let other = std::thread::spawn(move || {
        for i in 0..60 {
            fsx::rewrite(&path, &mut |was| Some(format!("{was}[presets.\"表情😀{i}\"]\nunlisted = \"on\"\n"))).unwrap();
        }
    });
    for i in 0..60 {
        let line = e.set("compaction.line", &i.to_string());
        assert_eq!(at(&line, &["result", "value"]), i.to_string(), "{line}");
        e.set("profile.name", &format!("\"第{i}个\""));
    }
    other.join().unwrap();
    let text = e.holds("config.toml");
    assert!(text.contains("# 留着😀\n") && (0..60).all(|i| written(&text, &format!("presets.\"表情😀{i}\".unlisted")).is_some()), "{text}");
    assert_eq!((written(&text, "compaction.line").as_deref(), written(&text, "profile.name").as_deref()), (Some("59"), Some("第59个")));
}
