use super::*;

const NAMES: [&str; 3] = ["schedule_wakeup", "shell", "view"];

/// 用配置原文 `text` 里的 `我的` 开一个会话。
fn with(r: &mut Rig, text: &str) -> SessionId {
    r.core.conf.preset = preset::find("我的", text).unwrap();
    r.new_session()
}

/// 第 `n` 个请求给了哪几件工具，各是什么原文。
fn tools(fake: &Fake, n: usize) -> Vec<String> {
    let body = &fake.bodies()[n];
    assert!(json::valid(body), "{body}");
    (0..).map_while(|i| json::get(body, &["tools", &i.to_string()]).map(|t| t.0.to_owned())).collect()
}

fn names(tools: &[String]) -> Vec<String> {
    tools.iter().map(|t| field(t, &["function", "name"])).collect()
}

fn try_all() -> Vec<u8> {
    call_reply(&[("c1", "schedule_wakeup", r#"{"delay_seconds":600,"prompt":"再来","reason":"等"}"#), ("c2", "shell", r#"{"command":"touch 跑过了","description":"试"}"#), ("c3", "view", r#"{"path":"笔记.txt"}"#)])
}

/// 十七样各关一次、各只留一样，再加上都关、都开：请求里只有开着的；模型硬要调用关掉的，不执行，参数写坏了的也只说没有这件工具。
/// 在 `shell` 里用的几件一件都没有开的，`shell` 的说明里不讲它们。
/// 教学里只讲用得上的。
#[test]
fn what_is_turned_off_is_not_sent_and_cannot_be_used() {
    let mut whole: Vec<String> = Vec::new();
    let keys = ["env-machine", "env-harness", "env-profile", "env-workdir", "env-session", "env-model", "env-time", "env-tool-guide", "schedule_wakeup", "shell", "view", "send_message", "sessions", "subagent", "jobs", "session_usage", "web"];
    let who = "<user>\nname: 小林😀\n</user>\n";
    for (k, alone) in [(17, false), (17, true)].into_iter().chain((0..17).flat_map(|k| [(k, false), (k, true)])) {
        // `alone` 只开第 k 样；不然只关第 k 样。17 是一样都没有挑出来。
        let on = |i: usize| (i == k) == alone;
        let list: String = keys.iter().enumerate().map(|(i, key)| format!("features.{key} = {}\n", on(i))).collect();
        let text = format!("[presets.我的]\nunlisted = \"{}\"\n{list}", if k % 2 == 0 { "on" } else { "off" });
        let fake = serve(|_, n| Canned::whole(if n == 0 { try_all() } else { text_reply("好😀") }));
        let mut r = rig("p-each", &fake, false);
        std::fs::write(r.dir.join("work/笔记.txt"), "记着的事，结尾是中文\n").unwrap();
        let s = with(&mut r, &text);
        r.core.conf.user[0] = "小林😀".into();
        r.core.who = introduce(&mut r.core.conf);
        r.core.prompt(s, "试试", &mut r.lp);
        r.pump(ended);
        let (sent, case) = (tools(&fake, 0), format!("{k} {alone}"));
        if whole.is_empty() {
            whole.clone_from(&sent);
            assert_eq!(names(&sent), NAMES);
        }
        let more = |t: &String| if (11..17).any(on) { t.clone() } else { t.replace(prompt::word(prompt::word::MORE), "") };
        let want: Vec<String> = whole.iter().enumerate().filter(|t| on(8 + t.0)).map(|t| more(t.1)).collect();
        assert_eq!(sent, want, "{case}");
        assert_eq!(fake.bodies()[0].contains("\"tools\""), !want.is_empty(), "{case}");
        let results: Vec<String> = r.log_lines(s).iter().filter(|l| l.starts_with(r#"{"k":"tool""#)).map(|l| field(l, &["output"])).collect();
        for (i, name) in NAMES.iter().enumerate() {
            assert_eq!(results[i] == format!("There is no tool named \"{name}\".\n"), !on(8 + i), "{case} {results:?}");
        }
        assert_eq!((r.dir.join("work/跑过了").exists(), r.core.sessions[s.0 as usize].wake.is_some()), (on(9), on(8)), "{case}");
        let context = field(&r.log_lines(s)[0], &["context"]).replace("<none>", "");
        for (i, part) in ["The local machine runs ", "You run in TestHost ", who, " cwd=\"", "<session ", "<model ", " time=\""].iter().enumerate() {
            assert_eq!(context.contains(part), on(i), "{case} {context}");
        }
        assert_eq!(context.contains("<env"), on(3) || on(6), "{case} {context}");
        assert!(context.replace(who, "").lines().all(|l| l.is_empty() || l.ends_with('.') || l.ends_with("\"/>")), "{case} {context}");
        let used = [on(9), on(9) && on(13), on(9) && (11..17).any(on)].map(|x| x && on(7));
        assert_eq!(["background command", "subagent", "Before doing"].map(|w| context.contains(w)), used, "{case} {context}");
        // 下一句：没有变的不再带，关掉的也不会冒出来。
        r.seen.clear();
        r.core.prompt(s, "再说一句", &mut r.lp);
        r.pump(ended);
        let next = field(r.log_lines(s).iter().rfind(|l| l.starts_with(r#"{"k":"user""#)).unwrap(), &["context"]);
        assert!(matches!(&*next, "" | "<none>"), "{case} {next}");
    }
    let fake = serve(|_, n| Canned::whole(if n == 0 { call_reply(&[("c1", "shell", "[不是对象")]) } else { text_reply("好") }));
    let mut r = rig("p-each", &fake, false);
    let s = with(&mut r, "[presets.我的]\nunlisted = \"on\"\nfeatures.shell = false");
    r.core.prompt(s, "试试", &mut r.lp);
    r.pump(ended);
    assert!(r.log_lines(s).iter().any(|l| field(l, &["output"]) == "There is no tool named \"shell\".\n"));
}

/// 「工具使用教学」的字。
const WAIT: &str = "Need the result of a background command or subagent? End your turn: it arrives as a message and starts your next turn. No sleep, no polling.\n";
const FIND: &str = "Before doing a job by hand: `\"$TESTHOST_BIN\" tool list`, then `\"$TESTHOST_BIN\" tool <name> --help`.\n";

impl Rig {
    /// 说一句，交回这一句前面带的教学：从它的头一个字起，后面还有别的也算。
    fn taught(&mut self, s: SessionId, text: &str) -> String {
        self.talk(s, text);
        let row = self.log_lines(s).into_iter().rfind(|l| l.starts_with(r#"{"k":"user""#)).unwrap();
        let context = field(&row, &["context"]);
        [WAIT, FIND].iter().filter_map(|w| context.find(&w[..20])).min().map_or(String::new(), |at| context[at..].into())
    }
}

/// 教学接在事实的最后，说过一次就不再说，重开也一样；撤掉了说过的那一句，下一句重新带。原来没有它的会话，前面的一个字节不改，接着说的那一句
/// 前面补上。只问一句的等不到后台命令，不讲等。
#[test]
fn the_guide_is_told_once_and_only_in_a_new_message() {
    let fake = serve(|_, _| Canned::whole(text_reply("好😀")));
    let mut r = rig("p-guide", &fake, false);
    let whole = [WAIT, "\n", FIND].concat();
    let s = r.new_session();
    assert_eq!([r.taught(s, "头一句"), r.taught(s, "第二句，结尾是中文")], [&*whole, ""]);
    r.same_reopened(s);
    let s = r.reopen(s);
    assert_eq!(r.taught(s, "重开以后"), "");
    for text in ["重开以后", "第二句，结尾是中文"] {
        assert_eq!(r.undo(s).unwrap(), text);
        r.same_reopened(s);
    }
    assert_eq!(r.taught(s, "撤了两句"), "");
    assert_eq!([r.undo(s), r.undo(s)].map(Option::unwrap), ["撤了两句", "头一句"]);
    assert_eq!(r.taught(s, "都撤了"), whole);
    r.same_reopened(s);
    let new = r.log_lines(s).last().unwrap().clone();
    let log = r.log_lines(s).into_iter().filter(|l| !l.contains("\"withdraw\"")).collect::<Vec<_>>().join("\n") + "\n";
    assert!(new.contains("completed") && log.contains("Before doing"));
    // 升级以前的；旧版的，它那一句找工具的说的是现在没有的 `tool search`。
    let (escaped, theirs) = (|s: &str| quote(s).trim_matches('"').to_owned(), FIND.replace("list", "search <word>"));
    for (told, want) in [(log.replace(&escaped(&whole), ""), &*whole), (log.replace(&escaped(FIND), &escaped(&theirs)), FIND)] {
        assert_ne!(told, log);
        let s = r.open_with(told.as_bytes());
        r.spin(|core, _| !core.loading(s));
        let before = super::undo::body(r.core.log(s));
        assert_eq!([r.taught(s, "接着说"), r.taught(s, "再说")], [want, ""]);
        assert!(super::undo::body(r.core.log(s)).starts_with(before.split_once(r#"],"tools""#).unwrap().0), "以前说过的都没有动");
        r.same_reopened(s);
    }
    let once = r.new_session();
    r.core.single_turn(once, 0);
    assert_eq!(r.taught(once, "只问一句"), FIND);
}

/// 说完一轮就退出的，每一句前面都说一声后台和定时用不了，关了教学、两件都关了的不说；工具的说明一个字节不变。换到界面里接着说就没有了，补上怎么等。
#[test]
fn a_single_turn_says_each_time_that_nothing_runs_after_it() {
    let fake = serve(|_, _| Canned::whole(text_reply("好😀")));
    let mut r = rig("p-one-turn", &fake, false);
    let config = "[presets.mute]\nunlisted = \"on\"\nfeatures.env-tool-guide = false\n[presets.wake]\nunlisted = \"on\"\nfeatures.shell = false\n[presets.look]\nunlisted = \"off\"\nfeatures.env-tool-guide = true\nfeatures.view = true\n";
    std::fs::write(r.dir.join("config.toml"), config).unwrap();
    let was = r.core.conf.route.clone();
    r.core = Core::with(Conf { data: r.dir.join("data"), route: was, ..Conf::at(&r.dir) });
    let tools = |r: &Rig, s| super::undo::body(r.core.log(s)).split_once(r#""tools""#).unwrap().1.to_owned();
    let said = |r: &mut Rig, s, text: &str| {
        r.taught(s, text);
        let row = r.log_lines(s).into_iter().rfind(|l| l.contains(text)).unwrap();
        field(&row, &["context"]).matches(prompt::ONE_TURN).count()
    };
    let s = r.new_session();
    r.core.single_turn(s, 0);
    assert_eq!([said(&mut r, s, "头一句"), said(&mut r, s, "第二句，结尾是表情😀")], [1, 1]);
    let before = tools(&r, s);
    r.same_reopened(s);
    let s = r.reopen(s);
    assert_eq!(r.taught(s, "到界面里接着说"), WAIT);
    assert_eq!((said(&mut r, s, "再说一句"), tools(&r, s)), (0, before));
    for (name, want) in [("mute", 0), ("wake", 1), ("look", 0), ("bare", 0)] {
        let s = r.new_session();
        r.core.set_preset(s, name, false, &mut r.lp);
        r.core.single_turn(s, 0);
        assert_eq!(said(&mut r, s, "换了预设的一句"), want, "{name}");
    }
}

/// 换了预设：新开的几样补讲，讲过的、关掉的不再说。压缩拿走了的，照这时的预设写在检查点后面，只有一份。
#[test]
fn the_guide_follows_the_preset_and_comes_back_after_a_compaction() {
    let fake = serve(|_, _| Canned::whole(pondered(&"很长的回答，结尾是中文。".repeat(400))));
    let mut r = rig("p-guide-more", &fake, false);
    let deny = |name: &str, off: &[&str]| format!("[presets.{name}]\nunlisted = \"on\"\n{}", off.iter().map(|k| format!("features.{k} = false\n")).collect::<String>());
    let config = [deny("alone", &["subagent"]), deny("mute", &["env-tool-guide"]), deny("tied", &["shell"]), deny("plain", &["send_message", "sessions", "subagent", "jobs", "session_usage", "web"])].concat();
    std::fs::write(r.dir.join("config.toml"), config).unwrap();
    let was = r.core.conf.route.clone();
    r.core = Core::with(Conf { data: r.dir.join("data"), route: was, ..Conf::at(&r.dir) });
    (opt::TAIL_TOKENS.set(0), opt::LEAST.set(0));
    let alone = WAIT.replace(" or subagent", "");
    let s = r.new_session();
    let steps = [
        ("tied", String::new()),
        ("mute", String::new()),
        ("plain", alone.clone()),
        ("alone", FIND.into()),
        ("full", WAIT.replace("background command or ", "")),
        ("alone", String::new()),
        ("tied", String::new()),
        ("full", String::new()),
    ];
    for (name, want) in &steps {
        r.core.set_preset(s, name, false, &mut r.lp);
        assert_eq!([r.taught(s, "一句"), r.taught(s, "又一句😀")], [&**want, ""], "{name}");
        r.same_reopened(s);
    }
    let (whole, alone) = ([WAIT, "\n", FIND].concat(), [&*alone, "\n", FIND].concat());
    for (name, told, kept) in [("full", "", &*whole), ("alone", "", &alone), ("tied", "", ""), ("full", &whole, &whole), ("mute", "", "")] {
        r.core.set_preset(s, name, false, &mut r.lp);
        assert_eq!(r.taught(s, "压以前说的"), told, "{name}");
        assert!(r.compact(s), "{name}");
        let context = field(&r.row(s), &["context"]);
        assert!(context.ends_with(kept) && [WAIT, FIND].iter().all(|w| context.matches(&w[..20]).count() == !kept.is_empty() as usize), "{name} {context}");
        r.same_reopened(s);
        assert_eq!(r.taught(s, "压以后说的，结尾是中文"), "", "{name}");
        r.same_reopened(s);
    }
    // 一样在换掉的几行里讲的，别的在留着的那一句里补讲的：各只有一份。
    let s = r.new_session();
    r.core.set_preset(s, "plain", false, &mut r.lp);
    (0..3).for_each(|_| r.talk(s, "关着几样的时候说的"));
    r.core.set_preset(s, "full", false, &mut r.lp);
    r.talk(s, "打开以后说的😀");
    opt::TAIL_TOKENS.set(6000);
    assert!(r.compact(s));
    let context = field(&r.row(s), &["context"]);
    assert!(field(&r.row(s), &["upto"]).parse::<usize>().unwrap() < r.core.log(s).len() - 3 && context.ends_with(&alone[..WAIT.len() - " or subagent".len()]) && !context.contains(FIND), "{context}");
    r.same_reopened(s);
}

/// 会话记着自己用的是哪一张：`meta.json`、日志头一行都写，写法和旧版的一样；配置里后来怎么改都不影响它。全部功能的两处都不写。
#[test]
fn a_session_keeps_the_preset_it_was_made_with() {
    let fake = serve(|_, _| Canned::whole(text_reply("好")));
    let mut r = rig("p-keep", &fake, false);
    let s = with(&mut r, "[presets.我的]\nunlisted = \"off\"\nfeatures.view = true\nfeatures.env-time = false\nfeatures.shel = true");
    let cell = r#","preset":{"name":"我的","unlisted":false,"features":{"env-time":false,"shel":true,"view":true}}"#;
    r.core.prompt(s, "头一句", &mut r.lp);
    r.pump(ended);
    r.core.conf.preset.clear();
    let id = r.core.id(s).to_owned();
    let meta = std::fs::read_to_string(r.dir.join("data/sessions").join(&id).join("meta.json")).unwrap();
    assert!(meta.contains(&[cell, ",\"spent\":{"].concat()), "{meta}");
    assert!(r.log_lines(s)[0].contains(&[r#""text":"头一句""#, cell, ","].concat()), "{}", r.log_lines(s)[0]);
    r.seen.clear();
    r.core.prompt(s, "第二句", &mut r.lp);
    r.pump(ended);
    assert_eq!(r.log_lines(s).iter().filter(|l| l.contains("\"preset\"")).count(), 1, "只有头一行");
    let full = r.new_session();
    r.seen.clear();
    r.core.prompt(full, "全部功能", &mut r.lp);
    r.pump(ended);
    let id = r.core.id(full).to_owned();
    assert!(!std::fs::read_to_string(r.dir.join("data/sessions").join(&id).join("meta.json")).unwrap().contains("preset") && !r.log_lines(full)[0].contains("preset"));
    let sent: Vec<_> = (0..3).map(|n| names(&tools(&fake, n))).collect();
    assert_eq!(sent, [vec!["view"], vec!["view"], NAMES.to_vec()]);
}

/// 旧版写下的会话：日志里最后一次换的算数，没有换过的照 `meta.json`，它没了的照日志头一行。换过预设不是说过的话，撤回不撤掉它。
#[test]
fn a_session_from_the_old_version_opens_with_the_tools_it_had() {
    let mine = r#"{"name":"只看😀","unlisted":false,"features":{"edit":true,"env-time":false,"subagent":false,"view":true}}"#;
    let (full, bare) = (r#"{"name":"full"}"#, r#"{"name":"bare"}"#);
    let row = |p: &str| format!("{{\"k\":\"preset\",\"preset\":{p},\"at\":1766233800000}}\n");
    let said = |tail: &str| format!("{{\"k\":\"user\",\"context\":\"<env time=\\\"早先\\\" timezone=\\\"UTC\\\" cwd=\\\"CWD\\\"/>\\n\",\"text\":\"说过的😀\",\"at\":1766233800000{tail}}}\n{{\"k\":\"assistant\",\"text\":\"好\"}}\n{{\"k\":\"end\",\"reason\":\"completed\"}}\n");
    let head = |p: &str| said(&format!(",\"preset\":{p}"));
    let thought = "{\"k\":\"user\",\"text\":\"撤掉的\"}\n{\"k\":\"assistant\",\"reasoning\":\"想\",\"text\":\"好\"}\n{\"k\":\"end\",\"reason\":\"completed\"}\n{\"k\":\"withdraw\",\"skip\":[[3,6]]}\n";
    for (case, log, meta, want, time) in [
        ("全部功能", head(full), "", 3, true),
        ("自己定义的", head(mine), mine, 1, false),
        ("meta 没了", head(mine), "没了", 1, false),
        ("meta 没了，日志里没有记", said(""), "没了", 3, true),
        ("换到无功能，meta 是旧的", head(full) + &row(bare), "", 0, false),
        ("换回全部功能，meta 是旧的", head(mine) + &row(full), mine, 3, true),
        ("换来换去，meta 没了", head(full) + &row(bare) + &row(mine), "没了", 1, false),
        ("换了以后撤回", head(full) + &row(mine) + &thought.replace("[3,6]", "[4,7]"), "", 1, false),
        ("换在撤掉的几行中间", head(full) + &thought.replace("{\"k\":\"end\"", &(row(mine) + "{\"k\":\"end\"")).replace("[3,6]", "[3,7]"), "", 1, false),
        ("撤掉了有思考的回答", head(full) + thought, "", 3, true),
        ("那一行坏了", head(full) + &row("[1,"), "", 3, true),
        ("那一格写坏了", head(full) + &row("\"只看\""), "", 0, true),
    ] {
        let fake = serve(|_, _| Canned::whole(text_reply("好")));
        let mut r = rig("p-open", &fake, false);
        let id = "0198c9a0-0000-7000-8000-000000000001";
        let (dir, cwd) = (r.dir.join("data/sessions").join(id), r.dir.join("work").to_str().unwrap().to_owned());
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("log.jsonl"), log.replace("CWD", &cwd)).unwrap();
        if meta != "没了" {
            let cell = if meta.is_empty() { String::new() } else { format!(",\n \"preset\": {}", meta.replace(",\"features\"", ",\n \"features\"")) };
            std::fs::write(dir.join("meta.json"), format!("{{\"id\":\"{id}\",\"cwd\":\"{cwd}\"{cell}}}")).unwrap();
        }
        let s = r.core.load_session(id, &mut r.lp).unwrap();
        r.spin(|core, _| !core.loading(s));
        r.core.prompt(s, "接着说", &mut r.lp);
        r.pump(ended);
        let got = tools(&fake, 0);
        assert_eq!(names(&got), if want == 1 { vec!["view"] } else { NAMES[..want].to_vec() }, "{case}");
        let last = r.log_lines(s).iter().rfind(|l| l.starts_with(r#"{"k":"user""#)).unwrap().clone();
        assert_eq!(field(&last, &["context"]).contains("<env time="), time, "{case} {last}");
        // 新写的 `meta.json` 照现在用的这一张，下一次打开也对。
        let stored = std::fs::read_to_string(dir.join("meta.json")).unwrap();
        assert_eq!((stored.lines().count(), stored.contains("\"preset\":")), (1, want != 3), "{case} {stored}");
        let mut again = Core::with(Conf { data: r.dir.join("data"), ..Conf::default() });
        drop(r.core);
        r.core = Core::with(Conf::default());
        let k = again.load_session(id, &mut r.lp).unwrap();
        assert_eq!(names_of(again.sessions[k.0 as usize].off), names(&got), "{case}");
    }
}

fn names_of(off: u32) -> Vec<&'static str> {
    NAMES.into_iter().filter(|n| !preset::denied(off, n)).collect()
}

/// 压缩抄下来的那几行事实里也没有关掉的：以前带过的，压完不能又告诉一遍。
#[test]
fn compaction_does_not_tell_what_is_turned_off() {
    let fake = serve(|_, _| Canned::whole(pondered(&"很长的回答，结尾是中文。".repeat(400))));
    let mut r = rig("p-fold", &fake, false);
    r.core.conf.user[0] = "小林😀".into();
    r.core.who = introduce(&mut r.core.conf);
    opt::TAIL_TOKENS.set(0);
    let s = r.new_session();
    for text in ["头一句", "第二句", "第三句😀"] {
        r.seen.clear();
        r.core.prompt(s, text, &mut r.lp);
        r.pump(ended);
    }
    keep(&mut r.core.sessions[s.0 as usize], r#"{"name":"x","unlisted":true,"features":{"env-time":false,"env-model":false}}"#);
    assert!(r.compact(s));
    let row = r.log_lines(s).last().unwrap().clone();
    let context = field(&row, &["context"]);
    assert!(row.starts_with(r#"{"k":"compact""#) && context.contains("<env cwd=\"") && context.contains("<session ") && !context.contains("time") && !context.contains("<model"), "{row}");
    assert_eq!(context.matches("<user>\nname: 小林😀\n</user>\n").count(), 1, "{row}");
}

/// 从来没有带过那一行环境的会话（无功能的、时间和目录都关了的，或者在旧版里从无功能换过来的）照样能压缩，抄下来的几行里也没有关掉的。
#[test]
fn a_session_that_was_never_told_the_time_can_be_compacted() {
    let one = |off: &str| format!(r#"{{"name":"x","unlisted":true,"features":{{{off}}}}}"#);
    let (time, dir, both) = (one("\"env-time\":false"), one("\"env-workdir\":false"), one("\"env-time\":false,\"env-workdir\":false"));
    let bare = r#"{"name":"bare"}"#;
    for (made, now, session) in [(bare, bare, false), (&both, &both, true), (bare, &time, false), (bare, &dir, false), (bare, &both, false)] {
        let fake = serve(|_, _| Canned::whole(pondered(&"很长的回答，结尾是中文。".repeat(400))));
        let mut r = rig("p-untold", &fake, false);
        opt::TAIL_TOKENS.set(0);
        r.core.conf.preset = made.into();
        let s = r.new_session();
        for text in ["头一句", "第二句", "第三句😀"] {
            r.talk(s, text);
        }
        keep(&mut r.core.sessions[s.0 as usize], now);
        assert!(r.compact(s));
        let row = r.log_lines(s).last().unwrap().clone();
        let context = field(&row, &["context"]).replace("<none>", "");
        assert!(row.starts_with(r#"{"k":"compact""#) && !context.contains("<env") && !context.contains("/>\n/>") && !context.starts_with("/>"), "{made} {now} {row}");
        assert_eq!(context.contains("<session "), session, "{made} {now} {row}");
        r.talk(s, "压完接着说😀");
    }
}

/// 带过的那一行里本来就没有目录的：压缩抄下来的还是一行完整的，时间也关掉了的就没有这一行。
#[test]
fn compaction_keeps_a_line_that_never_had_the_directory_whole() {
    let one = |off: &str| format!(r#"{{"name":"x","unlisted":true,"features":{{{off}}}}}"#);
    let (dir, time) = (one("\"env-workdir\":false"), one("\"env-time\":false"));
    for (now, told) in [(&dir, true), (&time, false)] {
        let fake = serve(|_, _| Canned::whole(pondered(&"很长的回答，结尾是中文。".repeat(400))));
        let mut r = rig("p-nodir", &fake, false);
        opt::TAIL_TOKENS.set(0);
        r.core.conf.preset = dir.clone();
        let s = r.new_session();
        for text in ["头一句", "第二句", "第三句😀"] {
            r.talk(s, text);
        }
        keep(&mut r.core.sessions[s.0 as usize], now);
        assert!(r.compact(s));
        let row = r.log_lines(s).last().unwrap().clone();
        let context = field(&row, &["context"]);
        let env: Vec<_> = context.lines().filter(|l| l.contains("env") || l.starts_with('/')).collect();
        assert_eq!(env.len(), told as usize, "{now} {row}");
        assert!(env.iter().all(|l| l.starts_with("<env time=") && l.ends_with("\"/>") && l.matches("/>").count() == 1), "{now} {row}");
    }
}

/// 默认的预设、命令行上写的一张：不存在的不能反而给了全部功能。
#[test]
fn the_default_preset_that_does_not_exist_gives_nothing() {
    let dir = test_dir("p-default");
    let core = |text: &str| {
        std::fs::write(dir.join("config.toml"), text).unwrap();
        Core::with(Conf { data: dir.join("data"), ..Conf::at(&dir) })
    };
    let mine = "[presets.我的]\nunlisted = \"on\"\nfeatures.shell = false\n";
    for (text, want, bad) in [
        ("", "", None),
        ("sessions.default = \"full\"", "", None),
        ("sessions.default = \"\"", "", None),
        ("sessions.default = \"bare\"", r#"{"name":"bare"}"#, None),
        ("sessions.default = \"我的\"\nPRE", r#"{"name":"我的","unlisted":true,"features":{"shell":false}}"#, None),
        ("PRE[sessions]\ndefault = \"没有的😀\"", r#"{"name":"bare"}"#, Some(5)),
        ("sessions.default = \"没有的\"\nsessions.default = \"full\"", r#"{"name":"bare"}"#, Some(1)),
        // 读不懂的也一样：想限制它的那一行写错了，不能当作没有写。
        ("sessions.default = \"我的\nPRE", r#"{"name":"bare"}"#, Some(1)),
        ("PRE[sessions]\ndefault = '我的😀", r#"{"name":"bare"}"#, Some(5)),
        ("sessions.default = \"我的\"\nPREfeatures.view = \"false", r#"{"name":"bare"}"#, Some(1)),
        ("sessions.default = \"我的\"\nPREfeatures.view = \"false\\q\"", r#"{"name":"bare"}"#, Some(1)),
    ] {
        let mut c = core(&text.replace("PRE", mine));
        let said: Vec<_> = c.bad_config().iter().filter(|b| !b.key.starts_with("presets.")).map(|b| (b.line, b.key.clone())).collect();
        assert_eq!((c.conf.preset.as_str(), said), (want, bad.into_iter().map(|l| (l, "sessions.default".to_owned())).collect()), "{text}");
        assert_eq!(c.no_default(), bad.is_some());
        // 命令行上写的一张只管它自己开的那一个，不改默认。
        assert!(c.new_session_with(&dir, "没有的😀").is_none() && c.sessions.is_empty());
        for (name, off) in [("full", 0), ("bare", preset::ALL)] {
            let s = c.new_session_with(&dir, name).unwrap().unwrap();
            assert_eq!((c.sessions[s.0 as usize].off, c.conf.preset.as_str()), (off, want));
        }
        let s = c.new_session(&dir).unwrap();
        assert_eq!(c.sessions[s.0 as usize].off, preset::off(if want.is_empty() { "{\"name\":\"full\"}" } else { want }));
        let _ = c.aim("", "", "", "");
        assert_eq!((c.conf.preset.as_str(), c.no_default()), ("", false), "应急模式不照默认的，也不说它");
    }
    let mut c = core(mine);
    let s = c.new_session_with(&dir, "我的").unwrap().unwrap();
    assert_eq!(names_of(c.sessions[s.0 as usize].off), ["schedule_wakeup", "view"]);
}

const CONFIG: &str = "# 我的😀\n[presets.\"审查脚本\"] # 只看\nunlisted = \"off\"\n[presets.\"审查脚本\".features]\nview = true\nenv-session = false\n[presets.no-wake]\nunlisted = \"on\"\nfeatures.schedule_wakeup = false\n[presets.没写]\nfeatures.view = true\n";
const MINE: &str = r#"{"name":"审查脚本","unlisted":false,"features":{"env-session":false,"view":true}}"#;

/// 照 [`CONFIG`] 配好的一份，压缩时最近的也不留。
fn shop(name: &str, fake: &Fake) -> Rig {
    let mut r = rig(name, fake, false);
    let was = r.core.conf.route.clone();
    std::fs::write(r.dir.join("config.toml"), CONFIG).unwrap();
    r.core = Core::with(Conf { data: r.dir.join("data"), route: was, ..Conf::at(&r.dir) });
    (opt::TAIL_TOKENS.set(0), opt::LEAST.set(0));
    r
}

/// 日志里换预设的几行，去掉末尾的时刻。
fn switches(r: &Rig, s: SessionId) -> Vec<String> {
    let rows = r.log_lines(s).into_iter().filter(|l| l.starts_with(r#"{"k":"preset""#));
    rows.map(|l| l.rsplit_once(",\"at\":").map(|(row, at)| (row.to_owned(), at.trim_end_matches('}').parse::<u64>().unwrap()).0).unwrap()).collect()
}

/// 默认的预设还没有写完，又读了一遍配置：照新的，没有配置文件的也是；列表、以后新开的会话、AI 能用的工具都跟着它。正在删的那一张没有回来，默认是
/// 它的回到全部功能；没有删成，等交回去了它才回来。
#[test]
fn a_default_preset_still_being_written_counts_when_the_config_is_read_again() {
    let fake = serve(|_, _| Canned::whole(text_reply("好")));
    let mut r = shop("s-preset-again", &fake);
    let path = r.dir.join("config.toml");
    let s = r.new_session();
    let given = |r: &mut Rig| {
        let new = r.new_session();
        names_of(r.core.sessions[new.0 as usize].off)
    };
    for text in [CONFIG, ""] {
        let _ = if text.is_empty() { std::fs::remove_file(&path) } else { Ok(()) };
        let name = if text.is_empty() { "bare" } else { "审查脚本" };
        let stuck = disk::tests::stall();
        r.core.set_preset(s, name, true, &mut r.lp);
        read_again(&mut r.core, &r.dir);
        assert!(listed_in(&r, s).iter().any(|x| x.starts_with(name) && x.contains("默认")), "{:?}", listed_in(&r, s));
        assert_eq!(given(&mut r), if text.is_empty() { &[][..] } else { &["view"] }, "{name}");
        drop(stuck);
        disk::wait();
        while r.core.kept().is_some() {}
    }
    std::fs::write(&path, format!("{CONFIG}[sessions]\ndefault = \"审查脚本\"\n")).unwrap();
    read_again(&mut r.core, &r.dir);
    assert_eq!(given(&mut r), ["view"]);
    let stuck = disk::tests::stall();
    r.core.drop_preset(s, "审查脚本", &mut r.lp);
    read_again(&mut r.core, &r.dir);
    assert!(!listed_in(&r, s).iter().any(|x| x.contains("审查脚本")) && given(&mut r).len() > 1);
    // 等着写的时候，文件换成了目录：写不成。
    let was = std::fs::read(&path).unwrap();
    std::fs::remove_file(&path).unwrap();
    std::fs::create_dir(&path).unwrap();
    drop(stuck);
    disk::wait();
    std::fs::remove_dir(&path).unwrap();
    std::fs::write(&path, was).unwrap();
    read_again(&mut r.core, &r.dir);
    assert!(!listed_in(&r, s).iter().any(|x| x.contains("审查脚本")));
    assert!(matches!(r.core.kept(), Some((_, Core::DROPPED, Some(Err(_))))));
    assert_eq!(given(&mut r), ["view"]);
}

/// 首次引导以前就开好了的会话，用引导里设的默认。命令行上写了别的预设的、已经说过话的不换。
#[test]
fn the_session_opened_before_the_guide_follows_the_default_chosen_there() {
    let fake = serve(|_, _| Canned::whole(text_reply("好😀")));
    let mut r = shop("p-guide", &fake);
    let (open, spoke, dir) = (r.new_session(), r.chat("说过一句😀"), r.dir.clone());
    let named = r.core.new_session_with(&dir, "bare").unwrap().unwrap();
    // 没有选别的，还是全部功能。
    r.core.guided(open, &mut r.lp);
    assert_eq!(r.core.preset(open), "full");
    r.core.conf.preset = MINE.into();
    for (s, now) in [(open, "审查脚本"), (named, "bare"), (spoke, "full")] {
        r.core.guided(s, &mut r.lp);
        assert_eq!(r.core.preset(s), now);
    }
    r.talk(open, "头一句");
    assert_eq!(names(&tools(&fake, 1)), ["view"]);
    r.same_reopened(open);
}

/// 换了从下一句话起算数，日志里记一行，写法和旧版的一样；撤回不撤掉它，重开以后还是它。还没说过话的直接换，什么都不写。
#[test]
fn switching_counts_from_the_next_message_and_survives_undo_and_reopening() {
    let fake = serve(|_, _| Canned::whole(text_reply("好😀")));
    let mut r = shop("p-switch", &fake);
    let s = r.new_session();
    for name in ["审查脚本", "full", "没有这一张", "没写"] {
        assert_eq!(r.core.breaks(s, name), (name != "没有这一张" && name != "没写").then_some(false), "没有可压缩的，不用问");
        r.core.set_preset(s, name, false, &mut r.lp);
    }
    assert!(r.core.log(s).len() == 0 && !r.dir.join("data/sessions").exists());
    r.talk(s, "头一句");
    assert_eq!((r.core.breaks(s, "full"), r.core.breaks(s, "bare"), r.core.breaks(s, "没写")), (Some(false), Some(true), None));
    let row = |p: &str| [r#"{"k":"preset","preset":"#, p].concat();
    for (name, text, want) in [("bare", "第二句", r#"{"name":"bare"}"#), ("审查脚本", "第三句，结尾是中文", MINE)] {
        r.core.set_preset(s, name, false, &mut r.lp);
        // 同一张再换一次，不再记一行。
        r.core.set_preset(s, name, false, &mut r.lp);
        disk::wait();
        assert_eq!(switches(&r, s).last().unwrap(), &row(want));
        let meta = std::fs::read_to_string(r.dir.join("data/sessions").join(r.core.id(s)).join("meta.json")).unwrap();
        assert!(meta.contains(&[",\"preset\":", want, ",\"spent\":{"].concat()), "{meta}");
        r.same_reopened(s);
        r.talk(s, text);
    }
    assert_eq!((0..3).map(|n| names(&tools(&fake, n))).collect::<Vec<_>>(), [NAMES.to_vec(), vec![], vec!["view"]]);
    // 环境信息没有变的不再带；关掉的一样也不冒出来。
    assert_eq!(last_message(&fake.bodies()[2]).1, "第三句，结尾是中文");
    for text in ["第三句，结尾是中文", "第二句", "头一句"] {
        assert_eq!(r.undo(s).unwrap(), text);
        assert_eq!(r.core.sessions[s.0 as usize].off, preset::off(MINE), "{text}");
    }
    let s = r.reopen(s);
    r.talk(s, "都撤了以后😀");
    assert_eq!((names(&tools(&fake, 3)), switches(&r, s).len()), (vec!["view".to_owned()], 2));
    r.core.set_preset(s, "full", false, &mut r.lp);
    disk::wait();
    assert_eq!(switches(&r, s).last().unwrap(), &row(r#"{"name":"full"}"#));
    let meta = std::fs::read_to_string(r.dir.join("data/sessions").join(r.core.id(s)).join("meta.json")).unwrap();
    assert!(!meta.contains("preset"), "{meta}");
    r.same_reopened(s);
    r.talk(s, "又是全部功能");
    assert_eq!(names(&tools(&fake, 4)), NAMES);
}

/// 排在对话前面的变了，缓存就断一次：换了工具、换了系统提示以后的头一次请求在用量里记 `broke`，后面的不再记。没有成的请求没有用量，留给重试的
/// 那一次。会话的头一次请求、压缩和撤回以后的一次不算。
#[test]
fn a_request_that_breaks_the_cache_says_so_once() {
    let fake = serve(|_, n| {
        Canned::whole(match n {
            0 => call_reply(&[("c1", "shell", r#"{"command":"seq 500"}"#)]),
            6 => super::retry::status(503, "", "{}"),
            _ => text_reply("好😀"),
        })
    });
    let mut r = shop("p-broke", &fake);
    std::fs::write(r.dir.join("config.toml"), format!("models.chat = \"r/m\"\n[providers.r]\nbase_url = \"{}\"\n{CONFIG}", fake.url())).unwrap();
    let read = |r: &mut Rig| {
        r.core.renew(Conf { data: r.dir.join("data"), ..Conf::at(&r.dir) });
        (opt::TAIL_TOKENS.set(0), opt::LEAST.set(0));
    };
    read(&mut r);
    r.core.second_ms = 0;
    let s = r.new_session();
    r.talk(s, "头一句");
    r.core.set_preset(s, "bare", false, &mut r.lp);
    r.talk(s, "换了工具");
    r.talk(s, "没有变");
    r.core.set_preset(s, "full", false, &mut r.lp);
    assert!(r.compact(s) && r.row(s).contains("manual"));
    r.talk(s, "压缩以后");
    r.core.set_preset(s, "bare", false, &mut r.lp);
    r.undo(s).unwrap();
    r.talk(s, "撤回以后");
    std::fs::write(r.dir.join("prompt.md"), "你是翻译😀").unwrap();
    for text in ["换了系统提示，头一次没有成", "又读了一遍配置，字没有变，结尾是中文"] {
        read(&mut r);
        r.talk(s, text);
    }
    assert_eq!(fake.bodies().len(), 9);
    let broke: Vec<bool> = r.log_lines(s).iter().filter(|l| l.starts_with(r#"{"k":"assistant""#)).map(|l| l.contains(r#""broke":1"#)).collect();
    assert_eq!(broke, [false, false, true, false, false, false, true, false]);
}

/// 随便换预设、换模型、改系统提示、压缩、清空、撤回：前后两次请求的系统提示、工具真的不一样了，才算断；换了模型，压缩、清空、撤回以后的一次不算。
/// 预设只关环境信息、教学，或者只关一部分在 `shell` 里用的，请求的前面没有变。
#[test]
fn the_cache_breaks_only_when_what_is_in_front_differs() {
    let fake = serve(|_, _| Canned::whole(text_reply("好😀")));
    let mut r = shop("p-front", &fake);
    let more = "[presets.少说]\nunlisted = \"on\"\nfeatures.env-time = false\nfeatures.env-tool-guide = false\nfeatures.jobs = false\n[presets.不说]\nunlisted = \"on\"\nfeatures.send_message = false\nfeatures.sessions = false\nfeatures.subagent = false\nfeatures.jobs = false\n";
    // 模型 `看` 收不收图片，在配置里也改得了：名字没有变，`view` 的说明变了。
    let write = |r: &mut Rig, image: &str, wake: u32| {
        let models = format!("models.chat = \"r/看\"\n[providers.r]\nbase_url = \"{}\"\nmodels.看.inputs = [\"text\"{image}]\nmodels.也看.inputs = [\"text\", \"image\"]\nmodels.不看.inputs = [\"text\"]\n", fake.url());
        std::fs::write(r.dir.join("config.toml"), format!("{models}{CONFIG}{more}")).unwrap();
        let c = Conf { data: r.dir.join("data"), ..Conf::at(&r.dir) };
        (opt::TAIL_TOKENS.set(0), opt::LEAST.set(0), opt::WAKEUP_MIN_S.set(wake));
        r.core.renew(c);
    };
    write(&mut r, "", 60);
    let s = r.new_session();
    let mut dice = log::tests::dice(3);
    let (mut last, mut fresh, mut met, mut wake, mut told) = (None, true, [0; 4], 60, false);
    let images = [", \"image\"", ""];
    for n in 0..600 {
        for _ in 0..dice(3) {
            match dice(11) {
                0..=3 => drop(r.core.set_preset(s, ["full", "bare", "审查脚本", "no-wake", "少说", "不说"][dice(6)], false, &mut r.lp)),
                4 => {
                    let to = ["r/看", "r/也看", "r/不看"][dice(3)];
                    fresh |= r.core.chosen(s).0 != to;
                    assert_eq!(r.core.set_model(s, to), "");
                }
                5 => {
                    std::fs::write(r.dir.join("prompt.md"), ["你是翻译😀", "", "你是审查，结尾是中文"][dice(3)]).unwrap();
                    let to = [60, 90][dice(2)];
                    (told, wake) = (told || to != wake, to);
                    write(&mut r, images[dice(2)], to);
                }
                6 => write(&mut r, images[dice(2)], wake),
                7 => {
                    (told, wake) = (true, 150 - wake);
                    write(&mut r, images[1], wake);
                }
                // 没有可压、可撤的不写日志，不算。
                k => {
                    let was = r.log_lines(s).len();
                    match k {
                        8 => drop(r.compact(s)),
                        9 => drop(r.undo(s)),
                        _ => drop(r.core.clear(s, &mut r.lp)),
                    }
                    disk::wait();
                    fresh |= r.log_lines(s).len() > was;
                }
            }
        }
        r.talk(s, &format!("第 {n} 句😀"));
        let body = fake.bodies().pop().unwrap();
        let system = json::get(&body, &["messages", "0", "role"]).filter(|v| v.0 == "\"system\"").and_then(|_| json::get(&body, &["messages", "0"])).map(|v| v.0.to_owned());
        let now = Some((system, json::get(&body, &["tools"]).map(|v| v.0.to_owned())));
        let differs = last.is_some() && last != now;
        let broke = r.log_lines(s).iter().rfind(|l| l.starts_with(r#"{"k":"assistant""#)).unwrap().contains(r#""broke":1"#);
        // 工具说明里的数改了，没有带那一件工具的也算：它是读配置的时候算好的，不分预设。
        assert!(broke == (differs && !fresh) || broke && told, "第 {n} 句 {fresh} {last:?} {now:?}");
        met[(differs as usize) << 1 | fresh as usize] += 1;
        (last, fresh, told) = (now, false, false);
    }
    assert!(std::env::var_os("YUJIAN_TEST_SEED").is_some() || met.iter().all(|&n| n > 0), "有一种情形没有碰到：{met:?}");
}

/// 会话里换成不带用户身份的一张：带过的说一声不再适用，只说一次；换回来又带上。压缩并切换的，压掉了的不用再说。
#[test]
fn a_profile_that_the_new_preset_leaves_out_is_said_to_be_gone_once() {
    // 说得长，压缩了才比原来短；最近的几轮不留。
    let fake = serve(|_, _| Canned::whole(pondered(&"很长的回答，结尾是中文。".repeat(400))));
    let mut r = shop("p-who", &fake);
    opt::TAIL_TOKENS.set(0);
    std::fs::write(r.dir.join("config.toml"), "[presets.不带]\nunlisted = \"on\"\nfeatures.env-profile = false\n").unwrap();
    r.core.conf.user[0] = "小林😀".into();
    r.core.who = introduce(&mut r.core.conf);
    let s = r.new_session();
    let who = "<user>\nname: 小林😀\n</user>\n";
    let gone = "The user profile above no longer applies.\n";
    let said = |r: &mut Rig, text: &str| {
        r.talk(s, text);
        last_message(&fake.bodies().pop().unwrap()).1
    };
    assert!(said(&mut r, "一").contains(who));
    for (name, now) in [("不带", gone), ("full", who)] {
        r.core.set_preset(s, name, false, &mut r.lp);
        r.same_reopened(s);
        assert_eq!(said(&mut r, "换了，结尾是中文"), [now, "换了，结尾是中文"].concat(), "{name}");
        assert_eq!(said(&mut r, "再说"), "再说", "{name}");
    }
    assert!(r.core.compact_then(s, "不带", false, &mut r.lp));
    r.spin(|core, _| !core.compacting(s));
    r.settle(s);
    let last = said(&mut r, "压完了😀");
    assert!(last.ends_with("\n压完了😀") && !last.contains(who) && !last.contains(gone), "{last}");
    let lines = r.log_lines(s);
    let context = field(lines.iter().rfind(|l| l.starts_with(r#"{"k":"compact""#)).unwrap(), &["context"]);
    assert!(context.contains("<env ") && !context.contains("user"), "{context}");
    // 撤掉压缩，以前带过的又看得到了：现在这一张不带它，说一声；再压一次，又没有了，不用说。
    r.same_reopened(s);
    assert!(r.undo(s).is_some() && r.undo(s).is_some());
    r.same_reopened(s);
    assert_eq!(said(&mut r, "撤了压缩，结尾是中文"), [gone, "撤了压缩，结尾是中文"].concat());
    r.core.set_preset(s, "full", false, &mut r.lp);
    assert_eq!(said(&mut r, "又带"), [who, "又带"].concat());
    r.core.set_preset(s, "不带", false, &mut r.lp);
    assert!(r.core.compact(s, "", &mut r.lp));
    r.spin(|core, _| !core.compacting(s));
    r.settle(s);
    r.same_reopened(s);
    let last = said(&mut r, "又压完了😀");
    assert!(!last.contains(who) && !last.contains(gone), "{last}");
}

/// 压缩并切换：先压再换，压的时候说的话已经照新的。关掉定时触发的，挂着的当场取消，照人停掉的告诉模型。没有可压的、正忙着的什么都不做。
#[test]
fn compacting_comes_before_the_switch_and_a_pending_wakeup_goes() {
    let args = wake_args("600", "看看 CI😀");
    let fake = serve(move |_, n| Canned::whole(if n == 0 { call_reply(&[("w1", "schedule_wakeup", &args)]) } else { text_reply("好😀") }));
    let mut r = shop("p-then", &fake);
    let s = r.new_session();
    assert!(!r.core.compact_then(s, "审查脚本", true, &mut r.lp) && !r.core.keeping(), "没有可压的");
    r.talk(s, "定一个");
    assert!(r.waits(s) && !r.core.compact_then(s, "没有这一张", false, &mut r.lp) && r.core.steady(s));
    // 没有关掉它的一张：照样挂着。
    r.core.set_preset(s, "full", false, &mut r.lp);
    assert!(r.waits(s));
    assert!(r.core.compact_then(s, "审查脚本", false, &mut r.lp) && !r.core.steady(s));
    assert!(r.waits(s) && !r.core.compact_then(s, "bare", false, &mut r.lp), "还没压完");
    r.core.prompt(s, "压着的时候说的", &mut r.lp);
    r.spin(|core, _| !core.compacting(s));
    r.settle(s);
    assert!(!r.waits(s));
    assert!(matches!(r.core.kept(), Some((at, Core::PRESET, None)) if at == s) && !r.core.keeping());
    let lines = r.log_lines(s);
    assert_eq!(kinds(&lines)[5..8], ["compact", "preset", "user"]);
    // 检查点后面的环境信息里，刚关掉的已经没有了。
    let context = field(&lines[5], &["context"]);
    assert!(context.contains("<env ") && !context.contains("<session ") && !context.contains("Before doing"), "{context}");
    let (body, stopped) = (fake.bodies().pop().unwrap(), "<scheduled-task id=\"t1\" reason=\"stopped\">\nThe user stopped this.\n</scheduled-task>\n");
    assert_eq!(names(&tools(&fake, 2)), ["view"]);
    assert!(last_message(&body).1.contains("压着的时候说的") && last_message(&body).1.ends_with(stopped), "{body}");
    assert!(!field(&body, &["messages", "0", "content"]).contains("TESTHOST_SESSION_LOG"), "不能运行命令的，不说怎么去日志里找");
    r.same_reopened(s);
    // 压缩时没有抄的，又开了就重新带上；检查点里怎么去日志里找的那几句也有了。
    r.core.set_preset(s, "full", false, &mut r.lp);
    r.talk(s, "又开了");
    let body = fake.bodies().pop().unwrap();
    let said = last_message(&body).1;
    assert!(field(&body, &["messages", "0", "content"]).contains("TESTHOST_SESSION_LOG"), "{body}");
    assert!(said.starts_with("<session id=") && said.ends_with(" --help`.\n又开了"), "{said}");
    r.same_reopened(s);
    // 也设为默认的，只说一次：写成了默认。
    assert!(r.core.compact_then(s, "bare", true, &mut r.lp));
    r.spin(|core, _| !core.compacting(s));
    disk::wait();
    assert!(matches!(r.core.kept(), Some((at, Core::PRESET, Some(Ok(())))) if at == s) && !r.core.keeping());
}

/// 压缩并切换，压完不会变短的：不压，照样换，不说没有可压缩的；数的时候说的话照新的发。先 `/compact` 过一次的，当场就知道没有可压的，
/// 换以前也不用问。
#[test]
fn a_switch_goes_on_when_compacting_would_save_nothing() {
    let fake = serve(|_, _| Canned::whole(text_reply("好😀")));
    let mut r = shop("p-flat", &fake);
    let s = r.new_session();
    r.talk(s, "记住暗号「石榴 7」");
    r.seen.clear();
    assert!(r.core.compact_then(s, "审查脚本", false, &mut r.lp) && r.core.sessions[0].off == 0);
    r.core.prompt(s, "数的时候说的😀", &mut r.lp);
    r.spin(|core, _| !core.compacting(s));
    r.settle(s);
    assert!(matches!(r.core.kept(), Some((at, Core::PRESET, None)) if at == s) && !r.seen.iter().any(|l| l.contains(NO_FOLD)), "{:?}", r.seen);
    assert_eq!(kinds(&r.log_lines(s)), ["user", "assistant", "end", "preset", "user", "assistant", "end"]);
    let body = fake.bodies().pop().unwrap();
    assert!(names(&tools(&fake, 1)) == ["view"] && body.contains("记住暗号") && last_message(&body).1.ends_with("数的时候说的😀"), "{body}");
    r.same_reopened(s);
    let s = r.new_session();
    r.talk(s, "另一个会话");
    assert_eq!(r.core.breaks(s, "审查脚本"), Some(true));
    assert!(r.compact(s) && !r.core.compact_then(s, "审查脚本", false, &mut r.lp) && r.core.steady(s));
    assert_eq!(r.core.breaks(s, "审查脚本"), Some(false));
    assert_eq!(kinds(&r.log_lines(s)), ["user", "assistant", "end"]);
}

/// `/preset` 列的几张：自带的两张、配置里写对了的，各是不是正在用、默认、改过、删了；会话记着的是那时的一整张，不是名字。
#[test]
fn the_list_says_which_is_in_use_and_whether_it_changed() {
    let fake = serve(|_, _| Canned::whole(text_reply("好")));
    let mut r = shop("p-list", &fake);
    let s = r.new_session();
    let list = |r: &Rig| {
        let mut all = Vec::new();
        r.core.presets(s, &mut |p| {
            let marks = [(p.now, "在用"), (p.usual, "默认"), (p.edited, "改过"), (p.gone, "删了")].into_iter().filter(|m| m.0).map(|m| m.1).collect::<Vec<_>>().join(" ");
            all.push((p.name.to_owned(), marks));
        });
        all
    };
    let is = |name: &str, marks: &str| (name.to_owned(), marks.to_owned());
    // 自己的几张照名字排。
    let first = [is("full", "在用 默认"), is("bare", ""), is("no-wake", ""), is("审查脚本", "")];
    assert_eq!(list(&r), first);
    r.talk(s, "说一句");
    r.core.set_preset(s, "审查脚本", true, &mut r.lp);
    disk::wait();
    assert!(matches!(r.core.kept(), Some((_, Core::PRESET, Some(Ok(()))))));
    let path = r.dir.join("config.toml");
    let now = std::fs::read_to_string(&path).unwrap();
    assert_eq!(now, [CONFIG, "\n[sessions]\ndefault = \"审查脚本\"\n"].concat());
    assert_eq!((list(&r)[3].clone(), r.core.preset(s), r.core.sessions[s.0 as usize].off), (is("审查脚本", "在用 默认"), "审查脚本".into(), preset::off(MINE)));
    // 以后新开的用它，开着的别的会话不变。
    let new = r.new_session();
    assert_eq!((r.core.sessions[new.0 as usize].off, Conf::at(&r.dir).preset.as_str()), (preset::off(MINE), MINE));
    // 重读过配置，最近的又是照平常留。
    opt::TAIL_TOKENS.set(0);
    std::fs::write(&path, now.replace("view = true\nenv", "view = true\nshell = true\nenv")).unwrap();
    assert_eq!(list(&r)[3], is("审查脚本", "在用 默认 改过"));
    assert_eq!(r.core.breaks(s, "审查脚本"), Some(true), "改过的再选一次，就换成改过的");
    std::fs::write(&path, now.replace("[presets.\"审查脚本\"", "[presets.\"别的\"")).unwrap();
    assert_eq!(list(&r)[2..], [is("no-wake", ""), is("别的", ""), is("审查脚本", "在用 默认 删了")]);
    // 配置读不了、也写不进去：这个会话照样换了，不知道原来默认的是哪一张，这一次运行里新开的也用它。
    std::fs::remove_file(&path).unwrap();
    std::fs::create_dir(&path).unwrap();
    r.core.set_preset(s, "bare", true, &mut r.lp);
    disk::wait();
    assert!(matches!(r.core.kept(), Some((_, Core::PRESET, Some(Err(_))))));
    let new = r.new_session();
    assert_eq!([s, new].map(|s| r.core.sessions[s.0 as usize].off), [preset::ALL; 2]);
}

/// 选的就是正在用的、没有改过的：会话不变，日志里不记，只设默认。
#[test]
fn choosing_the_one_in_use_only_sets_the_default() {
    let fake = serve(|_, _| Canned::whole(text_reply("好😀")));
    let mut r = shop("p-same", &fake);
    let s = r.new_session();
    assert!(r.core.set_preset(s, "审查脚本", false, &mut r.lp) && !r.core.set_preset(s, "审查脚本", false, &mut r.lp));
    assert!(!r.core.keeping());
    r.talk(s, "说一句");
    let was = r.log_lines(s);
    assert!(!r.core.set_preset(s, "审查脚本", true, &mut r.lp));
    disk::wait();
    assert!(matches!(r.core.kept(), Some((at, Core::USUAL, Some(Ok(())))) if at == s));
    assert_eq!((r.log_lines(s), Conf::at(&r.dir).preset.as_str()), (was, MINE));
}

/// 从配置里删掉一张：别的一个字节不变；它是默认的，以后新开的用全部功能；说过话的会话照自己记着的走，还没说过话的换成默认的。写不成的说原因。
#[test]
fn a_preset_dropped_from_the_config_stays_with_the_sessions_that_use_it() {
    let fake = serve(|_, _| Canned::whole(text_reply("好😀")));
    let mut r = shop("p-drop", &fake);
    let path = r.dir.join("config.toml");
    let (used, new) = (r.new_session(), r.new_session());
    r.core.set_preset(used, "审查脚本", true, &mut r.lp);
    r.talk(used, "说一句");
    r.core.set_preset(new, "审查脚本", false, &mut r.lp);
    disk::wait();
    assert!(matches!(r.core.kept(), Some((_, Core::PRESET, Some(Ok(()))))));
    let was = std::fs::read_to_string(&path).unwrap();
    // 硬盘还没有写：已经不列它，默认的是全部功能，也换不成它。
    let stuck = disk::tests::stall();
    r.core.drop_preset(new, "审查脚本", &mut r.lp);
    assert_eq!([r.core.preset(used), r.core.preset(new)], ["审查脚本", "full"]);
    assert_eq!(std::fs::read_to_string(&path).unwrap(), was);
    assert_eq!(listed_in(&r, new), ["full 默认", "bare", "no-wake"]);
    assert!(!r.core.set_preset(new, "审查脚本", true, &mut r.lp) && r.core.breaks(new, "审查脚本").is_none() && r.core.kept().is_none());
    let cwd = r.dir.clone();
    assert!(r.core.new_session_with(&cwd, "审查脚本").is_none());
    drop(stuck);
    disk::wait();
    assert!(matches!(r.core.kept(), Some((at, Core::DROPPED, Some(Ok(())))) if at == new));
    let now = std::fs::read_to_string(&path).unwrap();
    assert_eq!(now, preset::dropped(&was, "审查脚本").unwrap());
    assert!(!now.contains("审查脚本") && now.contains("no-wake") && !now.contains("default"), "{now}");
    let next = r.new_session();
    assert_eq!([used, new, next].map(|s| r.core.sessions[s.0 as usize].off), [preset::off(MINE), 0, 0]);
    // 说过话的，删的是它也不换。
    std::fs::write(&path, &was).unwrap();
    r.core.drop_preset(used, "审查脚本", &mut r.lp);
    disk::wait();
    assert!(r.core.kept().is_some() && r.core.preset(used) == "审查脚本");
    std::fs::remove_file(&path).unwrap();
    std::fs::create_dir(&path).unwrap();
    r.core.drop_preset(used, "no-wake", &mut r.lp);
    disk::wait();
    assert!(matches!(r.core.kept(), Some((_, Core::DROPPED, Some(Err(_))))));
}

/// 没有删成的还在列表里，默认的是它的还是它。
#[test]
fn a_preset_that_could_not_be_dropped_is_still_there() {
    let fake = serve(|_, _| Canned::whole(text_reply("好😀")));
    let mut r = shop("p-drop-fails", &fake);
    let (path, s) = (r.dir.join("config.toml"), r.new_session());
    r.core.set_preset(s, "审查脚本", true, &mut r.lp);
    disk::wait();
    assert!(r.core.kept().is_some());
    let had = ["full", "bare", "no-wake", "审查脚本 默认"];
    assert_eq!(listed_in(&r, s), had);
    let mut mode = std::fs::metadata(&path).unwrap().permissions();
    mode.set_readonly(true);
    std::fs::set_permissions(&path, mode).unwrap();
    for (name, left) in [("审查脚本", &["full 默认", "bare", "no-wake"][..]), ("no-wake", &["full", "bare", "审查脚本 默认"])] {
        r.core.drop_preset(s, name, &mut r.lp);
        assert_eq!(listed_in(&r, s), left);
        disk::wait();
        assert!(matches!(r.core.kept(), Some((_, Core::DROPPED, Some(Err(_))))));
        assert_eq!(listed_in(&r, s), had);
    }
    let new = r.new_session();
    assert_eq!(r.core.preset(new), "审查脚本");
    // 刚选的默认没有写成，又去删它，也没有删成：默认是文件里的那一张，不能变成全部功能。
    r.core.set_preset(s, "no-wake", true, &mut r.lp);
    r.core.drop_preset(s, "no-wake", &mut r.lp);
    disk::wait();
    while r.core.kept().is_some() {}
    assert_eq!(listed_in(&r, s), ["full", "bare", "no-wake", "审查脚本 默认"]);
    // 这回删成了，也一样。
    r.core.set_preset(s, "no-wake", true, &mut r.lp);
    disk::wait();
    while r.core.kept().is_some() {}
    assert_eq!(listed_in(&r, s), had, "没有设成默认的，默认还是原来的");
    let mut mode = std::fs::metadata(&path).unwrap().permissions();
    mode.set_readonly(false);
    std::fs::set_permissions(&path, mode).unwrap();
    r.core.drop_preset(s, "no-wake", &mut r.lp);
    disk::wait();
    assert!(r.core.kept().is_some());
    assert_eq!(listed_in(&r, s), ["full", "bare", "审查脚本 默认"]);
}

/// 列出来的几张，默认的后面写着；配置里已经没有的不算。
fn listed_in(r: &Rig, s: SessionId) -> Vec<String> {
    let mut all = Vec::new();
    r.core.presets(s, &mut |p| if !p.gone { all.push(format!("{}{}", p.name, if p.usual { " 默认" } else { "" })) });
    all
}

/// 回答说到一半停住，放行了才说完。
fn slowly(answer: String) -> (Fake, Arc<AtomicBool>) {
    let hold = Arc::new(AtomicBool::new(false));
    let held = hold.clone();
    let wait = move || while held.load(Ordering::SeqCst) { std::thread::sleep(std::time::Duration::from_millis(1)) };
    let fake = serve_held(wait, move |_, _| {
        let whole = pondered(&answer);
        let (a, b) = whole.split_at(whole.windows(13).position(|w| w == b"finish_reason").unwrap());
        Canned { parts: vec![a.to_vec(), b.to_vec()], gap_ms: 0, hold: false }
    });
    (fake, hold)
}

impl Rig {
    /// 说一句，等回答开始。
    fn asks(&mut self, s: SessionId, hold: &AtomicBool) {
        hold.store(true, Ordering::SeqCst);
        self.core.prompt(s, "问一句，结尾是中文", &mut self.lp);
        self.spin(|core, _| matches!(&core.sessions[s.0 as usize].st, St::Req(r) if r.first.is_some()));
    }

    /// 等会话空下来，压缩、换预设都办完。
    fn quiet(&mut self, s: SessionId) {
        self.spin(|core, _| core.steady(s));
        disk::wait();
    }
}

/// 正在回答时换：这一轮从头到尾是原来的，结束了才换，接着自己开的一轮已经照新的。再选一次的，以后一次为准；选回正在用的等于不换，日志里不记。
#[test]
fn a_switch_while_answering_waits_for_the_turn_to_end() {
    let (fake, hold) = slowly("好😀".into());
    let mut r = shop("p-busy", &fake);
    let s = r.chat("头一句");
    for (picks, now) in [(&["审查脚本"][..], "审查脚本"), (&["bare", "no-wake"], "no-wake"), (&["bare", "no-wake"], "no-wake"), (&["full"], "full")] {
        let (was, rows) = (r.core.preset(s), switches(&r, s).len());
        let new = was != now;
        r.asks(s, &hold);
        for name in picks {
            assert!(r.core.set_preset(s, name, false, &mut r.lp), "{name}");
        }
        // 这时不能撤回，等着的不受影响。没有等着的，再选正在用的什么都没有变。
        assert!(r.core.undo(s, &mut r.lp).is_none());
        assert!(new || !r.core.set_preset(s, now, false, &mut r.lp));
        assert_eq!((r.core.preset(s), r.core.soon(s).as_str()), (was, if new { now } else { "" }));
        let mut listed = String::new();
        r.core.presets(s, &mut |p| if p.now { listed.push_str(p.name) });
        assert_eq!((listed, switches(&r, s).len(), r.core.keeping()), (r.core.preset(s), rows, false));
        hold.store(false, Ordering::SeqCst);
        r.quiet(s);
        assert_eq!((r.core.preset(s).as_str(), r.core.soon(s).as_str(), switches(&r, s).len()), (now, "", rows + new as usize));
        assert!(!new || matches!(r.core.kept(), Some((at, Core::PRESET, None)) if at == s));
        assert!(!r.core.keeping() && kinds(&r.log_lines(s)).join(" ").ends_with(if new { "end preset" } else { "assistant end" }));
        r.same_reopened(s);
    }
    // 回答途中到了别的会话的消息，这一轮结束马上又开一轮：已经是新的。
    r.asks(s, &hold);
    assert!(r.core.set_preset(s, "审查脚本", false, &mut r.lp));
    r.letter(s, "回答途中来的😀");
    hold.store(false, Ordering::SeqCst);
    r.arrived(s, 1);
    assert_eq!(kinds(&r.log_lines(s)).last_chunk::<5>().unwrap(), &["end", "preset", "user", "assistant", "end"]);
    let last = fake.bodies().len() - 1;
    assert_eq!([last - 1, last].map(|n| names(&tools(&fake, n))), [NAMES.to_vec(), vec!["view"]]);
    r.same_reopened(s);
}

/// 正在回答时设为默认：默认当场就写，新开的会话已经用它，这个会话等这一轮结束。打断、全部停下的，那时就换；还没说几句的一轮照样撤得掉。
#[test]
fn the_default_does_not_wait_for_the_turn_and_a_stopped_turn_switches_too() {
    let (fake, hold) = slowly("好😀".into());
    let mut r = shop("p-soon", &fake);
    let s = r.new_session();
    for (name, stop) in [("审查脚本", false), ("no-wake", true)] {
        r.asks(s, &hold);
        assert!(r.core.set_preset(s, name, true, &mut r.lp));
        disk::wait();
        assert!(matches!(r.core.kept(), Some((at, Core::USUAL, Some(Ok(())))) if at == s) && r.core.soon(s) == name);
        let text = std::fs::read_to_string(r.dir.join("config.toml")).unwrap();
        assert!(text.contains(&format!("default = \"{name}\"")), "{text}");
        let new = r.new_session();
        assert_eq!((r.core.preset(new).as_str(), r.core.preset(s) == name), (name, false));
        if stop {
            assert!(r.core.stop(s, &mut r.lp));
        } else {
            r.core.cancel(s, &mut r.lp);
        }
        r.quiet(s);
        hold.store(false, Ordering::SeqCst);
        assert_eq!((r.core.preset(s).as_str(), r.core.soon(s).as_str()), (name, ""));
        assert!(matches!(r.core.kept(), Some((at, Core::PRESET, None)) if at == s) && !r.core.keeping());
        assert!(kinds(&r.log_lines(s)).join(" ").ends_with("end preset"));
        r.same_reopened(s);
    }
    // 回答途中退出：默认已经写了，会话还是原来的，和换模型一样。
    r.asks(s, &hold);
    assert!(r.core.set_preset(s, "bare", false, &mut r.lp));
    r.core.halt(s, &mut r.lp);
    assert!(kinds(&r.log_lines(s)).join(" ").ends_with("end"));
    let s = r.reopen(s);
    hold.store(false, Ordering::SeqCst);
    assert_eq!(r.core.preset(s), "no-wake");
}

/// 正在回答时要压缩并切换：要不要问当场就知道，这一轮结束再压，压完再换，途中到了的消息照新的发。压缩的时候再选的，照后选的；选回正在用的就不换了。
#[test]
fn a_compaction_picked_while_answering_starts_after_the_turn() {
    let (fake, hold) = slowly("很长的回答，结尾是中文。".repeat(400));
    let mut r = shop("p-soon-fold", &fake);
    let s = r.chat("头一句");
    r.asks(s, &hold);
    assert_eq!((r.core.breaks(s, "审查脚本"), r.core.breaks(s, "full"), r.core.breaks(s, "没有这一张")), (Some(true), Some(false), None));
    assert!(r.core.compact_then(s, "审查脚本", false, &mut r.lp) && !r.core.compacting(s) && r.core.soon(s) == "审查脚本");
    r.letter(s, "回答途中来的😀");
    hold.store(false, Ordering::SeqCst);
    r.arrived(s, 1);
    assert_eq!(kinds(&r.log_lines(s)).last_chunk::<6>().unwrap(), &["end", "compact", "preset", "user", "assistant", "end"]);
    assert_eq!(names(&tools(&fake, fake.bodies().len() - 1)), ["view"]);
    assert!(matches!(r.core.kept(), Some((at, Core::PRESET, None)) if at == s) && !r.core.keeping());
    r.same_reopened(s);
    // 打断的也压。
    r.asks(s, &hold);
    assert!(r.core.compact_then(s, "full", false, &mut r.lp));
    r.core.cancel(s, &mut r.lp);
    r.quiet(s);
    hold.store(false, Ordering::SeqCst);
    assert!(kinds(&r.log_lines(s)).join(" ").ends_with("end compact preset") && r.core.preset(s) == "full" && !r.core.compacting(s));
    // 已经在压的：不用问；最后选的算数。
    for (picks, now) in [(&["no-wake", "审查脚本"][..], "审查脚本"), (&["no-wake", "审查脚本"], "审查脚本")] {
        r.talk(s, "再说一句");
        let rows = switches(&r, s).len();
        assert!(r.core.compact_then(s, "bare", false, &mut r.lp));
        assert_eq!(r.core.breaks(s, "no-wake"), Some(false));
        for name in picks {
            assert!(r.core.set_preset(s, name, false, &mut r.lp), "{name}");
        }
        let new = r.core.preset(s) != now;
        r.quiet(s);
        assert_eq!((r.core.preset(s).as_str(), switches(&r, s).len()), (now, rows + new as usize));
        assert!(kinds(&r.log_lines(s)).join(" ").ends_with(if new { "compact preset" } else { "end compact" }));
        r.same_reopened(s);
    }
}

/// 命令正在跑，说好了先压缩再切换，又让等着的话马上发：命令停下，压完、换了才发，照新的发；压的时候没有另一次请求。
#[test]
fn words_sent_at_once_still_wait_for_the_compaction_before_a_switch() {
    let (fake, hold) = slowly("很长的回答，结尾是中文。".repeat(400));
    let mut r = shop("p-now-fold", &fake);
    let s = r.chat("头一句");
    hold.store(false, Ordering::SeqCst);
    r.core.say(s, Said { text: "sleep 300".into(), bang: true, ..Said::default() }, &mut r.lp);
    r.spin(|core, _| core.banging(s).is_some());
    assert!(r.core.compact_then(s, "审查脚本", false, &mut r.lp) && r.core.soon(s) == "审查脚本");
    r.core.prompt(s, "马上发的😀", &mut r.lp);
    r.core.send_now(s, &mut r.lp);
    r.spin(|core, _| core.steady(s) && !core.busy(s) && core.preset(s) == "审查脚本");
    disk::wait();
    assert_eq!(kinds(&r.log_lines(s)).last_chunk::<7>().unwrap(), &["user", "end", "compact", "preset", "user", "assistant", "end"]);
    assert_eq!(names(&tools(&fake, fake.bodies().len() - 1)), ["view"]);
    assert!(!r.core.compacting(s) && !r.core.busy(s));
    r.same_reopened(s);
}

/// 头一句后面跟着用的预设，撤回时照样还给人。
#[test]
fn a_first_message_written_with_a_preset_comes_back() {
    let fake = serve(|_, _| Canned::whole(text_reply("好😀")));
    let mut r = shop("p-first", &fake);
    let s = r.new_session();
    r.core.set_preset(s, "审查脚本", false, &mut r.lp);
    r.talk(s, "头一句，结尾是中文");
    assert!(r.log_lines(s)[0].contains(",\"preset\":"));
    assert_eq!(r.undo(s).as_deref(), Some("头一句，结尾是中文"));
}

/// 换成不能约定时的一张，排着的信还在。
#[test]
fn a_preset_without_wakeups_keeps_the_messages_waiting() {
    let fake = serve(|_, _| Canned::whole(text_reply("好😀")));
    let mut r = shop("p-wear", &fake);
    let s = r.chat("垫一句");
    r.letter(s, "空闲时来的，结尾是表情😀");
    r.arrived(s, 1);
    assert_eq!(r.undo(s).as_deref(), Some(""));
    r.core.set_preset(s, "no-wake", false, &mut r.lp);
    assert_eq!(r.core.sessions[s.0 as usize].notes.iter().filter(|n| n.peer()).count(), 1);
    r.talk(s, "接着说");
    assert!(last_message(&fake.bodies().pop().unwrap()).1.contains("空闲时来的，结尾是表情😀"));
}

/// 预设没有设成默认的：当前会话用新的，以后新开的会话照文件里的。
#[test]
fn a_default_preset_that_was_not_saved_is_not_used_for_new_sessions() {
    let fake = serve(|_, _| Canned::whole(text_reply("好的😀")));
    let mut r = rig("s-preset-lost", &fake, false);
    let path = r.dir.join("config.toml");
    std::fs::write(&path, "presets.default = \"full\"\n").unwrap();
    let mut c = Conf::at(&r.dir);
    c.data = r.dir.join("data");
    r.core = Core::with(c);
    let s = r.new_session();
    // 写的时候文件坏了：不是一份 TOML，不往里写。
    let stuck = disk::tests::stall();
    r.core.set_preset(s, "bare", true, &mut r.lp);
    std::fs::remove_file(&path).unwrap();
    std::fs::create_dir(&path).unwrap();
    disk::tests::go_on(stuck);
    std::fs::remove_dir(&path).unwrap();
    std::fs::write(&path, "presets.default = \"full\"\n").unwrap();
    assert!(matches!(r.core.kept(), Some((_, Core::PRESET, Some(Err(_))))));
    let new = r.new_session();
    assert_eq!([s, new].map(|s| r.core.preset(s).to_owned()), ["bare", "full"]);
}
