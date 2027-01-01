//! `phone/session.rs`、`phone/jobs.rs` 的测试：会话的几种方法，每个代号一条。属于 head 层。

use super::*;

const CONFIG: &str = "[presets.\"只读📖\"]\nunlisted = \"on\"\n[presets.\"只读📖\".features]\nview = false\n";

/// 不是测试：假模型的命令把这个程序当成 `mi tool` 起来，参数用 `|` 隔开。
#[test]
fn as_a_tool() {
    if let Ok(args) = std::env::var("YUJIAN_TEST_TOOL") {
        crate::head::tool::run(&args.split('|').map(String::from).collect::<Vec<_>>());
    }
}

/// 派一个子代理的命令。
pub(super) fn send_off(title: &str, task: &str) -> String {
    let me = "\"$MI_AGENT_BIN\" --exact head::acp::tests::phone::session::as_a_tool --nocapture -q";
    format!("{{\"command\":{},\"description\":\"派出去\"}}", quoted(&format!("YUJIAN_TEST_TOOL='agent|{task}|--description|{title}' {me}")))
}

/// 「派」派一个，它跑一条等 `go` 的命令再报告；「派一串」的那一个又派一个。别的同 [`model`]。
pub(super) fn boss(req: &[u8], n: usize) -> Reply {
    let all = String::from_utf8_lossy(req);
    let last = &all[all.rfind("\"role\":\"").unwrap()..];
    if last.starts_with("\"role\":\"tool\"") {
        return costs("好😀", 1000);
    }
    let said = |s: &str| last.contains(s);
    // 人说的一句可能和一份报告进了同一次请求，不是最后一条。
    let fresh = &all[all.rfind("\"role\":\"assistant\"").unwrap_or(0)..];
    match () {
        _ if said("分一个") => runs(&[("shell", &send_off("分出去的😀", "慢查|--fork"))]),
        _ if said("派一串") => runs(&[("shell", &send_off("头一层", "接着派"))]),
        _ if said("接着派") => runs(&[("shell", &send_off("第二层", "慢查"))]),
        _ if said("两步") => runs(&[("shell", &send_off("并排的", "慢查")), ("shell", r#"{"command":"until [ -e free ]; do sleep 0.02; done","description":"占"}"#)]),
        _ if said("派快的") => runs(&[("shell", &send_off("快的😀", "马上答").replacen(" -q\"", " -q; until [ -e free ]; do sleep 0.02; done\"", 1))]),
        _ if said("派") => runs(&[("shell", &send_off("查测试😀", "慢查"))]),
        _ if said("大输出") => runs(&[("shell", r#"{"command":"yes 很长的一行😀 | head -c 300000; until [ -e go ]; do sleep 0.02; done","description":"大","run_in_background":true}"#)]),
        _ if fresh.contains("再查") => {
            let me = "\"$MI_AGENT_BIN\" --exact head::acp::tests::phone::session::as_a_tool --nocapture -q";
            runs(&[("shell", &format!("{{\"command\":{},\"description\":\"再叫\"}}", quoted(&format!("YUJIAN_TEST_TOOL='send_message|j1|慢查' {me}"))))])
        }
        _ if said("占着") => runs(&[("shell", r#"{"command":"until [ -e free ]; do sleep 0.02; done","description":"占"}"#)]),
        _ if said("慢查") => runs(&[("shell", r#"{"command":"until [ -e go ]; do sleep 0.02; done","description":"等"}"#)]),
        _ => model(req, n),
    }
}

impl Editor {
    /// 问一句，交回回答以前来的和回答；都 [`tidy`] 过，编号去掉。
    #[track_caller]
    pub(super) fn asks(&mut self, method: &str, params: &str) -> (Vec<String>, String) {
        let n = self.ask(method, params);
        let mut all = self.through(&format!("\"id\":{n},"));
        let last = all.pop().unwrap();
        let one = if code(&last).is_empty() { at(&last, &["result"]).to_owned() } else { format!("{} {} {}", code(&last), at(&last, &["error", "message"]), at(&last, &["error", "data"])) };
        (all.iter().map(|l| tidy(l)).collect(), tidy(&one))
    }

    /// 会话 `id` 的一种方法，`more` 是另外几格；只要回答。
    #[track_caller]
    pub(super) fn on(&mut self, id: &str, method: &str, more: &str) -> String {
        self.asks(&format!("_litemiyu/{method}"), &format!("{{\"sessionId\":{id}{more}}}")).1
    }
}

#[test]
fn a_turn_and_everything_after_it_can_be_taken_back() {
    let fake = serve(model);
    let mut e = Editor::phone("phone-undo", &fake, "[compaction]\ntail_tokens = 1\n");
    let id = e.open();
    let undo = "session/undo";
    assert_eq!(e.on(&id, undo, ""), "-32600 \"没有可撤回的消息\" {\"reason\":\"nothing_to_revert\"}");
    assert_eq!(e.on("\"没有\"", undo, ""), "-32002 \"会话不存在\" {\"sessionId\":\"没有\"}");
    for bad in ["\"1\"", "1.5", "-1", "[]"] {
        assert_eq!(e.on(&id, undo, &format!(",\"turn\":{bad}")), "-32602 \"「turn」的值无效\" {\"field\":\"turn\",\"reason\":\"bad_value\"}");
    }
    e.turn(&id, "头一句，结尾是中文");
    e.turn(&id, "第二句\n两行😀");
    e.turn(&id, "第三句");
    // 正在答的时候撤不了。
    let n = e.say(&id, "后台做");
    let busy = "-32600 \"上一条消息尚未处理完毕\" {\"reason\":\"busy\"}";
    assert_eq!(e.on(&id, undo, ""), busy);
    e.through(&format!("\"id\":{n},"));
    // 命令还在跑：连它一起撤，不再回报。
    let said = |s: &str| format!("{{\"type\":\"text\",\"text\":{}}}", quoted(s));
    let (told, answer) = e.asks("_litemiyu/session/undo", &format!("{{\"sessionId\":{id},\"turn\":null}}"));
    assert_eq!(answer, format!("{{\"turns\":[10],\"prompt\":[{}],\"undid\":{{\"compactions\":0,\"clears\":0,\"jobs\":1}}}}", said("后台做")));
    assert!(told.iter().all(|l| !l.contains("undo")), "{told:?}");
    let news = e.through("_litemiyu/session/jobs\"").pop().unwrap();
    assert!(news.contains("\"changed\":\"j1\",\"running\":{\"commands\":0,\"agents\":0},\"jobs\":[],\"omitted\":0"), "{news}");
    // 一次撤两轮；撤过的、不是一轮开头的、还没有的分开说。
    assert_eq!(e.on(&id, undo, ",\"turn\":4"), format!("{{\"turns\":[4,7],\"prompt\":[{}],\"undid\":{{\"compactions\":0,\"clears\":0,\"jobs\":0}}}}", said("第二句\n两行😀")));
    let far = |gone: bool, why: &str| format!("-32602 \"{why}\" {{\"field\":\"turn\",\"reason\":\"unknown_turn\",\"undone\":{gone}}}");
    for n in [4, 7, 10] {
        assert_eq!(e.on(&id, undo, &format!(",\"turn\":{n}")), far(true, "这一轮已经撤回"));
    }
    for n in ["0", "2", "3", "999", "18446744073709551615"] {
        assert_eq!(e.on(&id, undo, &format!(",\"turn\":{n}")), far(false, "找不到这一轮，无法撤回"), "{n}");
    }
    // 模型那边也没有了；接着说的轮号更大，载入时只有留下的。
    e.turn(&id, "想想");
    let last = fake.texts().pop().unwrap();
    assert!(last.contains("头一句") && !last.contains("第二句") && !last.contains("后台做"), "{last}");
    let (mut e, all, _) = e.reload(&id);
    let turns: Vec<_> = all.iter().filter(|l| l.contains("user_message_chunk")).map(|l| at(l, &["params", "update", "_meta", "litemiyu", "turn"]).to_owned()).collect();
    assert!(turns.len() == 2 && turns[0] == "1" && turns[1].parse::<u32>().unwrap() > 13, "{turns:?}");
    // 压缩、清空各算一轮，一起撤的数得出来。
    let long = "很长的一句。".repeat(2000);
    for (text, mark) in [(&*long, "\"turn\":{\"parts\""), ("/compact", "\"id\":"), ("你好", "\"turn\":{\"parts\""), ("/clear", "\"id\":")] {
        e.say(&id, text);
        e.through(mark);
    }
    let back = e.on(&id, undo, ",\"turn\":1");
    assert!(back.ends_with(&format!("\"prompt\":[{}],\"undid\":{{\"compactions\":1,\"clears\":1,\"jobs\":0}}}}", said("头一句，结尾是中文"))), "{back}");
    assert!(e.on(&id, undo, "").contains("nothing_to_revert"));
}

/// 累计的用量和 `meta.json` 里记着的是同一个数：撤回以后两边都不减，压缩、后台命令叫起来的一轮都在内，重新载入也一样。
#[test]
fn the_total_is_the_one_kept_with_the_session() {
    let fake = serve(model);
    let mut e = Editor::phone("phone-paid", &fake, &[PRICED, "[compaction]\ntail_tokens = 1\n"].concat());
    let id = e.open();
    e.any();
    e.turn(&id, "头一句");
    e.turn(&id, &"很长的一句。".repeat(2000));
    let n = e.say(&id, "/compact 只留结论");
    e.through(&format!("\"id\":{n},"));
    e.turn(&id, "后台做");
    std::fs::write(e.dir.join("work/go"), "").unwrap();
    e.through("\"state\":\"ended\"");
    e.on(&id, "session/undo", ",\"turn\":1");
    e.say(&id, "撤回以后再说一句");
    let now = e.through("\"turn\":{\"parts\"").pop().unwrap();
    let meta = e.dir.join("home/data/sessions").join(id.trim_matches('"')).join("meta.json");
    let (e, _, _) = e.reload(&id);
    let meta = std::fs::read_to_string(meta).unwrap();
    let old = e.through("\"session\":{\"parts\"").pop().unwrap();
    for line in [&now, &old] {
        let update = at(line, &["params", "update"]);
        let session = at(update, &["_meta", "litemiyu", "session"]);
        assert_eq!(at(session, &["total"]), at(&meta, &["spent", "tokens"]), "{line} {meta}");
        assert_eq!(at(update, &["cost", "amount"]).parse::<f64>().unwrap(), at(&meta, &["spent", "cost", "0", "n"]).parse::<f64>().unwrap() / 1e12, "{update} {meta}");
    }
}

/// 图撤回来还是一张一块；一句里先到的回报不放进去。
#[test]
fn what_is_taken_back_can_be_said_again() {
    let fake = serve(model);
    let mut e = Editor::phone("phone-again", &fake, "");
    let id = e.open();
    let shot = crate::testkit::png(9, 9, 200);
    let b64 = raw(&shot);
    let n = e.ask("session/prompt", &format!("{{\"sessionId\":{id},\"prompt\":[{{\"type\":\"text\",\"text\":\"看这张\"}},{{\"type\":\"image\",\"mimeType\":\"image/png\",\"data\":\"{b64}\"}}]}}"));
    e.through(&format!("\"id\":{n},"));
    let back = e.on(&id, "session/undo", "");
    assert!(back.contains("\"prompt\":[{\"type\":\"text\",\"text\":\"看这张\"},{\"type\":\"resource_link\",\"uri\":\"file:///") && back.contains("\"mimeType\":\"image/png\",\"size\":"), "{back}");
    // 人写过一样的几个字：去掉的是附图时填的那一处。
    let n = e.ask("session/prompt", &format!("{{\"sessionId\":{id},\"prompt\":[{},{{\"type\":\"image\",\"mimeType\":\"image/png\",\"data\":\"{b64}\"}}]}}", text("甲\n[图片 1]\n乙")));
    e.through(&format!("\"id\":{n},"));
    let back = e.on(&id, "session/undo", "");
    assert!(back.contains(&format!("\"prompt\":[{},{{\"type\":\"resource_link\"", text("甲\n[图片 1]\n乙"))), "{back}");
    e.turn(&id, "后台做");
    std::fs::write(e.dir.join("work/go"), "").unwrap();
    // 后台命令的回报叫起来的那一轮也撤得掉，没有人说的话。
    e.through("\"state\":\"ended\"");
    let back = e.on(&id, "session/undo", "");
    assert!(back.contains("\"prompt\":[],\"undid\":{\"compactions\":0,\"clears\":0,\"jobs\":0}"), "{back}");
}

#[test]
fn a_session_can_be_renamed() {
    let fake = serve(model);
    let mut e = Editor::phone("phone-name", &fake, "");
    let id = e.open();
    e.any();
    let set = |e: &mut Editor, title: &str| e.asks("_litemiyu/session/rename", &format!("{{\"sessionId\":{id}{title}}}"));
    let told = |title: &str| (vec![format!("{{\"sessionUpdate\":\"session_info_update\",\"title\":{title}}}")], format!("{{\"title\":{title}}}"));
    let list = |e: &mut Editor| {
        let all = e.asks("session/list", "{}").1;
        at(&all, &["sessions", "0", "title"]).to_owned()
    };
    // 还没说过话的也改得了，说了第一句以后还是它。
    assert_eq!(set(&mut e, ",\"title\":\"先起好的名字\""), told("\"先起好的名字\""));
    e.turn(&id, "你好");
    assert_eq!(list(&mut e), "\"先起好的名字\"");
    assert_eq!(set(&mut e, ",\"title\":\"  新的\\n名字🙂 \""), told("\"新的 名字🙂\""));
    assert_eq!(list(&mut e), "\"新的 名字🙂\"");
    let full = "字".repeat(200);
    assert_eq!(set(&mut e, &format!(",\"title\":\"{full}\"")), told(&format!("\"{full}\"")));
    let bad = |field: &str, reason: &str, why: &str| (vec![], format!("-32602 {} {{\"field\":\"{field}\",\"reason\":\"{reason}\"}}", quoted(why)));
    assert_eq!(set(&mut e, &format!(",\"title\":\"{full}长\"")), bad("title", "too_long", "标题最多 200 个字"));
    for wrong in ["", ",\"title\":1", ",\"title\":[\"名字\"]"] {
        assert_eq!(set(&mut e, wrong), bad("title", "bad_value", "「title」的值无效"));
    }
    assert_eq!(set(&mut e, ",\"ai\":true"), bad("ai", "unsupported", "用法：/rename <新名字>，/rename - 清除标题"));
    assert_eq!(e.on("1", "session/rename", ",\"title\":\"名\""), "-32002 \"会话不存在\" {\"sessionId\":1}");
    for none in ["null", "\" \\n\""] {
        assert_eq!(set(&mut e, &format!(",\"title\":{none}")), told("null"));
        assert_eq!(list(&mut e), "\"你好\"");
    }
    // 写不进去：说为什么。
    let dir = e.dir.join("home/data/sessions").join(id.trim_matches('"'));
    // 上一次的可能还在写。
    wait("占住 meta.json.tmp", || std::fs::create_dir(dir.join("meta.json.tmp")).is_ok());
    let (_, line) = set(&mut e, ",\"title\":\"名\"");
    assert!(line.starts_with("-32603 \"更改标题失败：") && line.ends_with("{\"reason\":\"internal\"}"), "{line}");
}

/// 正在回答时也改得了名，头一句还没有答完的也是：回答照样做完，改了的名字还在，连着改的算最后一个，写在硬盘上。
#[test]
fn a_session_can_be_renamed_while_it_answers() {
    let fake = serve(boss);
    let mut e = Editor::phone("phone-name-busy", &fake, "");
    let id = e.open();
    let free = e.dir.join("work/free");
    let meta = e.dir.join("home/data/sessions").join(id.trim_matches('"')).join("meta.json");
    for round in ["头一轮", "第二轮"] {
        let n = e.say(&id, "占着");
        e.through("\"in_progress\"");
        for name in [&*format!("{round}里的名字😀"), "", &format!("{round}最后的名字😀")] {
            let title = if name.is_empty() { quoted("占着") } else { quoted(name) };
            let (told, back) = e.asks("_litemiyu/session/rename", &format!("{{\"sessionId\":{id},\"title\":{}}}", quoted(name)));
            let want = if name.is_empty() { "null" } else { &*title };
            assert!(told.contains(&format!("{{\"sessionUpdate\":\"session_info_update\",\"title\":{want}}}")), "{told:?}");
            assert_eq!(back, format!("{{\"title\":{want}}}"));
            assert_eq!(at(&e.asks("session/list", "{}").1, &["sessions", "0", "title"]), title);
        }
        std::fs::write(&free, "").unwrap();
        assert_eq!(stops(e.through(&format!("\"id\":{n},")).last().unwrap()), "\"end_turn\"");
        std::fs::remove_file(&free).unwrap();
        let last = format!("{round}最后的名字😀");
        assert_eq!(at(&e.asks("session/list", "{}").1, &["sessions", "0", "title"]), quoted(&last));
        assert!(std::fs::read_to_string(&meta).unwrap().contains(&last));
    }
}

/// 还没有说过话时改的那一次写不成（目录还没有建），不算到后一次头上：硬盘慢，几次的结果一起到，后面写成了的答写成了。
#[test]
fn a_name_given_before_the_first_words_does_not_fail_the_next_one() {
    let fake = serve(boss);
    let mut e = Editor::phone("phone-name-slow", &fake, "");
    let base = e.dir.join("home/data/sessions");
    let slow = e.open();
    let n = e.say(&slow, "你好");
    e.through(&format!("\"id\":{n},"));
    e.asks("_litemiyu/session/rename", &format!("{{\"sessionId\":{slow},\"title\":\"先写完\"}}"));
    // 写盘线程写这一个时停在管道上，像硬盘卡了一下。
    let pipe = base.join(slow.trim_matches('"')).join("meta.json.tmp");
    assert!(std::process::Command::new("mkfifo").arg(&pipe).status().unwrap().success());
    let id = e.open();
    let line = |n: u64, method: &str, id: &str, more: &str| format!("{{\"jsonrpc\":\"2.0\",\"id\":{n},\"method\":\"{method}\",\"params\":{{\"sessionId\":{id},{more}}}}}\n");
    let name = |n: u64, id: &str, title: &str| line(n, "_litemiyu/session/rename", id, &format!("\"title\":\"{title}\""));
    let words = line(902, "session/prompt", &id, "\"prompt\":[{\"type\":\"text\",\"text\":\"占着\"}]");
    e.send([name(900, &slow, "卡住"), name(901, &id, "甲"), words].concat().as_bytes());
    // 没有说过话的当场答；要运行命令了，就是说过话了。
    let mut got = e.through("\"tool_call\"");
    assert!(got.iter().any(|l| l.contains("\"id\":901,") && l.contains("\"title\":\"甲\"")), "{got:?}");
    e.send(name(903, &id, "乙😀").as_bytes());
    // 列表答了，改名也收下了：几次的结果都等着这一个管道。
    e.asks("session/list", "{}");
    std::io::Read::read_to_end(&mut std::fs::File::open(&pipe).unwrap(), &mut Vec::new()).unwrap();
    got.extend(e.through("\"id\":903,"));
    assert!(got.last().unwrap().contains("\"result\":{\"title\":\"乙😀\"}"), "{got:?}");
    assert_eq!(got.iter().filter(|l| l.contains("\"id\":\"\"") || l.contains("\"id\":,")).count(), 0, "{got:?}");
    assert!(std::fs::read_to_string(base.join(id.trim_matches('"')).join("meta.json")).unwrap().contains("乙😀"));
    std::fs::write(e.dir.join("work/free"), "").unwrap();
}

/// 开会话时指定、换、改了配置以后的几种样子。
#[test]
fn presets_are_listed_and_changed() {
    let fake = serve(model);
    let mut e = Editor::phone("phone-preset", &fake, &[CONFIG, "[compaction]\ntail_tokens = 1\n"].concat());
    let config = e.dir.join("home/config/config.toml");
    let base = std::fs::read_to_string(&config).unwrap();
    let one = |id: &str, name: &str, own: bool, usual: bool| format!("{{\"id\":\"{id}\",\"name\":\"{name}\",\"builtin\":{own},\"default\":{usual}}}");
    let marks = "\"marks\":{\"builtin\":\"内置\",\"default\":\"默认\",\"current\":\"当前会话\",\"join\":\" · \"}";
    let list = |e: &mut Editor| e.asks("_litemiyu/presets/list", "{}").1;
    let all = |usual: usize, missing: &str| {
        let ids = [("full", "全部功能"), ("bare", "无功能"), ("只读📖", "只读📖")];
        let each: Vec<_> = ids.iter().enumerate().map(|(i, (id, name))| one(id, name, i < 2, i == usual)).collect();
        format!("{{\"presets\":[{}],\"default\":\"{}\",\"missingDefault\":{missing},{marks}}}", each.join(","), ids[usual].0)
    };
    assert_eq!(list(&mut e), all(0, "null"));
    let cell = |id: &str, name: &str, state: &str| format!("{{\"id\":\"{id}\",\"name\":\"{name}\",\"state\":\"{state}\"}}");
    let new = |e: &mut Editor, preset: &str| {
        let line = e.ask("session/new", &format!("{{\"cwd\":{},\"mcpServers\":[],\"_meta\":{{\"litemiyu\":{{\"preset\":{preset}}}}}}}", quoted(&e.work())));
        e.through(&format!("\"id\":{line},")).pop().unwrap()
    };
    let used = |line: &str| at(line, &["result", "_meta", "litemiyu", "preset"]).to_owned();
    assert_eq!(used(&new(&mut e, "null")), cell("full", "全部功能", "same"));
    for (bad, why) in [("7", "\"reason\":\"bad_value\""), ("\"没有\"", "\"预设 没有 不存在\",\"data\":{\"field\":\"preset\",\"reason\":\"unknown_preset\"}")] {
        let line = new(&mut e, bad);
        assert!(line.contains(why) && code(&line) == "-32602", "{line}");
    }
    let line = new(&mut e, "\"只读📖\"");
    assert_eq!(used(&line), cell("只读📖", "只读📖", "same"));
    let id = at(&line, &["result", "sessionId"]).to_owned();
    let method = "_litemiyu/session/preset";
    let to = |e: &mut Editor, more: &str| e.asks(method, &format!("{{\"sessionId\":{id},{more}}}"));
    let bad = |field: &str| format!("-32602 \"「{field}」的值无效\" {{\"field\":\"{field}\",\"reason\":\"bad_value\"}}");
    for (more, field) in [("\"how\":\"now\"", "preset"), ("\"preset\":7", "preset"), ("\"preset\":\"bare\",\"how\":\"later\"", "how"), ("\"preset\":\"bare\",\"default\":1", "default")] {
        assert_eq!(to(&mut e, more).1, bad(field));
    }
    assert_eq!(to(&mut e, "\"preset\":\"没有\"").1, "-32602 \"预设 没有 不存在\" {\"field\":\"preset\",\"reason\":\"unknown_preset\"}");
    assert!(e.on("\"没有\"", "session/preset", ",\"preset\":\"bare\"").starts_with("-32002 "));
    // 没有说过话的不问；换的就是正在用的，什么都不变。
    let changed = |id: &str, name: &str, usual: bool| {
        let (preset, said) = (cell(id, name, "same"), format!("\"已切换预设：{name}\""));
        (format!("{method} {{\"preset\":{preset},\"said\":{said}}}"), format!("{{\"changed\":true,\"preset\":{preset},\"said\":{said},\"default\":{usual}}}"))
    };
    let (note, answer) = changed("bare", "无功能", false);
    let n = e.ask(method, &format!("{{\"sessionId\":{id},\"preset\":\"bare\"}}"));
    // 先是通知，再是命令的清单，再回答。
    let lines: Vec<String> = std::iter::from_fn(|| Some(e.line())).take(3).collect();
    assert_eq!(tidy(&lines[0]), note);
    assert!(lines[1].contains("available_commands_update") && at(&lines[2], &["id"]) == n.to_string(), "{lines:?}");
    assert_eq!(at(&lines[2], &["result"]), answer);
    let same = |usual: bool| format!("{{\"changed\":false,\"preset\":{},\"said\":null,\"default\":{usual}}}", cell("bare", "无功能", "same"));
    assert_eq!(to(&mut e, "\"preset\":\"bare\""), (vec![], same(false)));
    // 有话可以压缩了，先问；一轮正在进行的等它结束。
    e.turn(&id, "你好");
    e.turn(&id, "再来");
    let asks = "{\"changed\":false,\"ask\":{\"text\":\"会话中切换预设会导致缓存断裂，确认要继续吗？\",\"choices\":[\"确认\",\"压缩并切换\",\"取消\"]}}";
    assert_eq!(to(&mut e, "\"preset\":\"full\",\"how\":\"ask\""), (vec![], asks.into()));
    let n = e.say(&id, "后台做");
    let (before, line) = to(&mut e, "\"preset\":\"full\",\"how\":\"now\",\"default\":true");
    let (note, answer) = changed("full", "全部功能", true);
    assert_eq!(line, answer);
    let ended = before.iter().position(|l| l.contains(&format!("\"id\":{n},"))).unwrap();
    assert!(before.iter().position(|l| *l == note).unwrap() > ended, "{before:?}");
    assert!(std::fs::read_to_string(&config).unwrap().contains("sessions.default = \"full\"") || std::fs::read_to_string(&config).unwrap().contains("default = \"full\""));
    // 设成默认的，下一个会话就用它；写不进配置的照样换了，另说原因。
    assert!(to(&mut e, "\"preset\":\"只读📖\",\"how\":\"now\",\"default\":true").1.contains("\"changed\":true"));
    assert_eq!(list(&mut e), all(2, "null"));
    let taken = config.with_file_name("config.toml.new");
    std::fs::create_dir(&taken).unwrap();
    let line = to(&mut e, "\"preset\":\"full\",\"how\":\"now\",\"default\":true").1;
    std::fs::remove_dir(&taken).unwrap();
    assert!(line.starts_with("{\"changed\":true,") && line.contains("\"default\":false,\"defaultError\":\"无法设为默认："), "{line}");
    assert!(to(&mut e, "\"preset\":\"只读📖\",\"how\":\"now\"").1.contains("\"changed\":true"));
    // 配置里改了、删了：开着的会话说一声，载入的回答里是那时的样子。
    let state = |e: &mut Editor| tidy(&e.through("preset/state\"").pop().unwrap());
    let about = |name: &str, state: &str| format!("_litemiyu/session/preset/state {{\"preset\":{}}}", cell("只读📖", name, state));
    std::fs::write(&config, base.replace("view = false", "shell = false")).unwrap();
    e.ask("_litemiyu/presets/list", "{}");
    assert_eq!(state(&mut e), about("只读📖（已修改）", "changed"));
    std::fs::write(&config, format!("sessions.default = \"只读📖\"\n{}", base.replace(CONFIG, ""))).unwrap();
    e.ask("_litemiyu/presets/list", "{}");
    assert_eq!(state(&mut e), about("只读📖（已删除）", "gone"));
    // 英文里括号前面空一格。
    let was = std::fs::read_to_string(&config).unwrap();
    std::fs::write(&config, was.clone() + "\n[ui]\nlanguage = \"en\"\n").unwrap();
    e.ask("_litemiyu/presets/list", "{}");
    let line = e.through("(deleted)").pop().unwrap();
    assert_eq!(tidy(&line), about("只读📖 (deleted)", "gone"));
    // 多一个空行：大小不同才认得出改过，旧内核的时刻粗，这两次写可能是同一刻。
    std::fs::write(&config, was + "\n\n[ui]\nlanguage = \"zh\"\n").unwrap();
    e.ask("_litemiyu/presets/list", "{}");
    e.through("（已删除）");
    let gone = list(&mut e);
    assert!(gone.contains("\"default\":\"bare\",\"missingDefault\":\"只读📖\""), "{gone}");
    let (_, _, line) = e.reload(&id);
    assert_eq!(used(&line), cell("只读📖", "只读📖（已删除）", "gone"));
}

/// 后台命令：派出去、结束各报一次，时机照约定；输出、停下、全部停下，和每个代号。
#[test]
fn background_commands_are_listed_read_and_stopped() {
    let fake = serve(model);
    let mut e = Editor::phone("phone-jobs", &fake, "");
    let id = e.open();
    e.any();
    let empty = format!("{{\"sessionId\":{id},\"running\":{{\"commands\":0,\"agents\":0}},\"jobs\":[],\"omitted\":0}}");
    assert_eq!(e.on(&id, "session/jobs/list", ""), empty);
    let all = e.turn(&id, "后台做");
    let command = "until [ -e go ]; do sleep 0.02; done; echo 完了";
    let one = |state: &str, reason: &str, exit: &str, label: &str| {
        let ends = if state == "running" { "\"endedAt\":null" } else { "\"endedAt\":0" };
        format!("{{\"job\":\"j1\",\"kind\":\"command\",\"title\":\"等一等😀\",\"command\":\"{command}\",\"state\":\"{state}\",\"reason\":{reason},\"exitCode\":{exit},\"signal\":null,\"startedAt\":0,{ends},\"tookMs\":0,\"label\":\"{label}\",\"parent\":null}}")
    };
    let whole = |n: u32, item: &str| format!("\"running\":{{\"commands\":{n},\"agents\":0}},\"jobs\":[{item}],\"omitted\":0}}");
    let news = |n: u32, item: &str| format!("_litemiyu/session/jobs {{\"changed\":\"j1\",{}", whole(n, item));
    let on = one("running", "null", "null", "（运行中 0s）");
    // 派出去的那一条紧跟着那一步的结束。
    let i = all.iter().position(|l| *l == news(1, &on)).unwrap_or_else(|| panic!("{all:#?}"));
    assert!(all[i - 1].contains("\"status\":\"completed\"") && all.iter().filter(|l| l.contains("session/jobs")).count() == 1, "{all:#?}");
    let bad = |field: &str, reason: &str, why: &str| format!("-32602 \"{why}\" {{\"field\":\"{field}\",\"reason\":\"{reason}\"}}");
    let (output, stop) = ("session/jobs/output", "session/jobs/stop");
    for m in [output, stop] {
        for wrong in ["", ",\"job\":1", ",\"job\":null"] {
            assert_eq!(e.on(&id, m, wrong), bad("job", "bad_value", "「job」的值无效"));
        }
        for wrong in ["", "j", "j2", "j1.1", "1", "jj1", "j4294967297", "j99999999999999999999", "j1x", "任务😀"] {
            assert_eq!(e.on(&id, m, &format!(",\"job\":\"{wrong}\"")), bad("job", "unknown_job", "任务已结束"), "{wrong}");
        }
        assert!(e.on("\"没有\"", m, ",\"job\":\"j1\"").starts_with("-32002 "));
    }
    for wrong in ["0", "-1", "1.5", "\"9\""] {
        assert_eq!(e.on(&id, output, &format!(",\"job\":\"j1\",\"maxBytes\":{wrong}")), bad("maxBytes", "bad_value", "「maxBytes」的值无效"));
    }
    let read = |running: bool, text: &str, size: usize, cut: bool, note: &str| format!("{{\"job\":\"j1\",\"kind\":\"command\",\"running\":{running},\"text\":\"{text}\",\"size\":{size},\"truncated\":{cut},\"cleared\":false,\"note\":{note}}}");
    assert_eq!(e.on(&id, output, ",\"job\":\"j1\""), read(true, "", 0, false, "\"没有输出\""));
    // 没有事的时候一次都不醒，命令在跑也一样。
    e.rests(2);
    // 自己结束：先报列表，再报为什么开了一轮。
    std::fs::write(e.dir.join("work/go"), "").unwrap();
    let all: Vec<_> = e.through("\"state\":\"ended\"").iter().map(|l| tidy(l)).collect();
    assert_eq!(all[0], news(0, &one("done", "\"exited\"", "0", "（完成 2s）")).replace("（完成 2s）", at(&all[0][all[0].find('{').unwrap()..], &["jobs", "0", "label"]).trim_matches('"')));
    assert!(all[1].contains("session/woke") && all[1].contains("started"), "{all:#?}");
    assert_eq!(e.on(&id, output, ",\"job\":\"j1\""), read(false, "完了\\n", 7, false, "null"));
    // 切在字的边上，至多要的那么多。
    assert_eq!(e.on(&id, output, ",\"job\":\"j1\",\"maxBytes\":5"), read(false, "了\\n", 7, true, "null"));
    assert_eq!(e.on(&id, output, ",\"job\":\"j1\",\"maxBytes\":3"), read(false, "\\n", 7, true, "null"));
    assert_eq!(e.on(&id, stop, ",\"job\":\"j1\""), "-32600 \"任务已结束\" {\"reason\":\"job_ended\"}");
    // 载入以后照日志还是那样，不发通知。
    let listed = e.on(&id, "session/jobs/list", "");
    let (mut e, all, _) = e.reload(&id);
    assert!(all.iter().all(|l| !l.contains("session/jobs")), "{all:#?}");
    assert_eq!(e.on(&id, "session/jobs/list", ""), listed);
    std::fs::remove_file(e.dir.join("work/go")).unwrap();
    // 人停下一条：停完了才回答，叫醒模型。
    e.turn(&id, "后台做");
    let (before, answer) = e.asks("_litemiyu/session/jobs/stop", &format!("{{\"sessionId\":{id},\"job\":\"j2\"}}"));
    assert_eq!(answer, "{\"job\":\"j2\",\"state\":\"stopped\",\"reason\":\"stopped\"}");
    assert!(before.len() == 1 && before[0].contains("\"changed\":\"j2\"") && before[0].contains("\"label\":\"（已停止）\""), "{before:#?}");
    e.through("\"turn\":{\"parts\"");
    // 全部停下：都停完了才回答，不叫醒模型。
    e.turn(&id, "后台做");
    let (before, answer) = e.asks("_litemiyu/session/stop_all", &format!("{{\"sessionId\":{id}}}"));
    assert!(before.iter().any(|l| l.contains("\"changed\":\"j3\",\"running\":{\"commands\":0,")), "{before:#?}");
    assert_eq!(answer, "{\"turn\":false,\"commands\":1,\"agents\":0,\"loop\":false}");
    let n = e.ask("_litemiyu/session/stop_all", &format!("{{\"sessionId\":{id}}}"));
    let rest = e.through(&format!("\"id\":{n},"));
    assert!(rest.len() <= 2 && rest.iter().all(|l| !l.contains("woke")) && rest.last().unwrap().contains("{\"turn\":false,\"commands\":0,\"agents\":0,\"loop\":false}"), "{rest:?}");
    // 会话关了。
    e.asks("session/close", &format!("{{\"sessionId\":{id}}}"));
    for m in ["session/jobs/list", output, stop, "session/stop_all", "session/undo"] {
        assert!(e.on(&id, m, ",\"job\":\"j1\"").starts_with("-32002 "));
    }
}

/// 正在答的时候全部停下：那一句、排着的一句都答停下了，再停后台的。
#[test]
fn everything_stops_at_once() {
    let fake = serve(boss);
    let mut e = Editor::phone("phone-halt", &fake, "");
    let id = e.open();
    e.turn(&id, "后台做");
    let all = e.turn(&id, "派一个");
    assert!(all.iter().any(|l| l.contains("Started subagent")), "{all:#?} {}", fake.texts().last().unwrap());
    let n = e.say(&id, "慢查");
    e.through("\"in_progress\"");
    let (before, answer) = e.asks("_litemiyu/session/stop_all", &format!("{{\"sessionId\":{id}}}"));
    assert_eq!(answer, "{\"turn\":true,\"commands\":1,\"agents\":1,\"loop\":false}");
    assert!(before.iter().any(|l| l.contains(&format!("\"id\":{n},")) && l.contains("\"cancelled\"")), "{before:#?}");
    let list = e.on(&id, "session/jobs/list", "");
    assert!(list.contains("\"running\":{\"commands\":0,\"agents\":0}") && list.matches("\"reason\":\"stopped\"").count() == 2, "{list}");
    // 输出至多给这么多，要得再多也是。
    e.turn(&id, "大输出");
    let mut read = String::new();
    wait("写完三十万字节", || {
        read = e.on(&id, "session/jobs/output", ",\"job\":\"j3\",\"maxBytes\":1000000");
        read.contains("\"size\":300000,")
    });
    let len = |s: &str| crate::base::json::get(s, &["text"]).unwrap().0.replace("\\n", "\n").len() - 2;
    assert!(read.contains("\"truncated\":true") && (65530..=65536).contains(&len(&read)), "{}", len(&read));
    let read = e.on(&id, "session/jobs/output", ",\"job\":\"j3\"");
    assert!((16380..=16384).contains(&len(&read)), "{}", len(&read));
    e.on(&id, "session/stop_all", "");
    // 停完再说，回报跟着这一句给模型，没有自己开过一轮。
    let all = e.turn(&id, "你好");
    assert!(all.iter().all(|l| !l.contains("session/woke")), "{all:#?}");
    assert!(fake.texts().last().unwrap().contains("The user stopped this."));
}

/// 子代理：正在做什么变了就报，它派的挂在它下面，停下它连它派的一起停。
#[test]
fn subagents_are_listed_with_what_they_do() {
    let fake = serve(boss);
    let mut e = Editor::phone("phone-agents", &fake, "");
    let id = e.open();
    // 说一句，到编号是 `job` 的那一个报了在跑命令为止：可能在这一轮结束以前，也可能在以后；几个一起变了的只有一条通知。
    let runs = |e: &mut Editor, text: &str, job: &str| {
        let mut all = e.turn(&id, text);
        while !all.iter().any(|l| l.contains("session/jobs {\"changed\"") && l.contains(&format!("\"job\":\"{job}\"")) && l.contains("\"status\":\"执行命令 · until")) {
            all.push(tidy(&e.any()));
        }
        all
    };
    let all = runs(&mut e, "派一个", "j1");
    let first = all.iter().position(|l| l.contains("\"changed\":\"j1\"")).unwrap();
    assert!(all[..first].iter().any(|l| l.contains("\"status\":\"completed\"")), "{all:#?}");
    let list = e.on(&id, "session/jobs/list", "");
    let kid = at(&list, &["jobs", "0"]).to_owned();
    let session = at(&kid, &["session"]).to_owned();
    let want = format!(
        "{{\"job\":\"j1\",\"kind\":\"agent\",\"title\":\"查测试😀\",\"command\":null,\"state\":\"running\",\"reason\":null,\"exitCode\":null,\"signal\":null,\"startedAt\":0,\"endedAt\":null,\"tookMs\":0,\"label\":{},\"parent\":null,\"session\":{session},\"fork\":false,\"talkable\":true,\
         \"status\":\"执行命令 · until [ -e go ]; do sleep 0.02; done\",\"activity\":{{\"working\":true,\"tools\":[\"shell\"],\"doing\":\"tool\",\"tool\":{{\"name\":\"shell\",\"subject\":\"until [ -e go ]; do sleep 0.02; done\"}},\"tokens\":{}}}}}",
        at(&kid, &["label"]),
        at(&kid, &["activity", "tokens"])
    );
    assert_eq!(kid, want);
    let read = e.on(&id, "session/jobs/output", ",\"job\":\"j1\"");
    assert_eq!(read, format!("{{\"job\":\"j1\",\"kind\":\"agent\",\"running\":true,\"text\":\"\",\"truncated\":false,\"thisTurn\":false,\"tools\":[\"shell\"],\"session\":{session}}}"));
    std::fs::write(e.dir.join("work/go"), "").unwrap();
    let woke = e.through("\"turn\":{\"parts\"");
    let over = woke.iter().position(|l| l.contains("\"changed\":\"j1\"") && l.contains("\"state\":\"done\"")).unwrap_or_else(|| panic!("{woke:#?}"));
    assert!(woke[over].contains("\"status\":\"完成\"") && woke[over].contains("\"reason\":\"done\"") && !woke[over].contains("activity"), "{woke:#?}");
    assert!(woke[over + 1].contains("session/woke"), "{woke:#?}");
    let read = e.on(&id, "session/jobs/output", ",\"job\":\"j1\",\"maxBytes\":5");
    assert!(read.contains("\"running\":false,\"text\":\"好\",\"truncated\":true,\"thisTurn\":true,\"tools\":[]"), "{read}");
    std::fs::remove_file(e.dir.join("work/go")).unwrap();
    // 报告过的又叫起来：写成在跑的，不是留着的那一份。
    let list = e.on(&id, "session/jobs/list", "");
    assert!(list.contains("\"state\":\"done\""), "{list}");
    runs(&mut e, "再查一遍", "j1");
    let list = e.on(&id, "session/jobs/list", "");
    assert!(list.contains("\"state\":\"running\"") && !list.contains("\"state\":\"done\""), "{list}");
    std::fs::write(e.dir.join("work/go"), "").unwrap();
    e.through("\"changed\":\"j1\"");
    std::fs::remove_file(e.dir.join("work/go")).unwrap();
    // 孙辈。
    runs(&mut e, "派一串", "j2.1");
    let list = e.on(&id, "session/jobs/list", "");
    let ids: Vec<_> = (0..3).map(|i| (at(&list, &["jobs", &i.to_string(), "job"]).to_owned(), at(&list, &["jobs", &i.to_string(), "parent"]).to_owned())).collect();
    assert_eq!(ids, [("\"j1\"".into(), "null".into()), ("\"j2\"".into(), "null".into()), ("\"j2.1\"".into(), "\"j2\"".to_owned())]);
    assert!(list.contains("\"running\":{\"commands\":0,\"agents\":1}"), "{list}");
    assert!(e.on(&id, "session/jobs/output", ",\"job\":\"j2.1\"").contains("\"tools\":[\"shell\"]"));
    assert_eq!(e.on(&id, "session/jobs/stop", ",\"job\":\"j2\""), "{\"job\":\"j2\",\"state\":\"stopped\",\"reason\":\"stopped\"}");
    let list = e.on(&id, "session/jobs/list", "");
    assert!(list.contains("\"running\":{\"commands\":0,\"agents\":0}"), "{list}");
}

/// 上下文窗口：设的、默认的、正在用的各是各的；设一次报一次用量，正在回答时也是；写错的什么都不改；重新打开还在。
#[test]
fn the_window_of_a_session_can_be_set() {
    let fake = serve(|req, n| {
        let all = String::from_utf8_lossy(req);
        if all[all.rfind("\"role\":\"").unwrap()..].contains("太长") {
            let why = r#"{"error":{"message":"This model's maximum context length is 90000 tokens. However, your messages resulted in 130000 tokens."}}"#;
            return Reply::whole(format!("HTTP/1.1 400 X\r\nContent-Length: {}\r\n\r\n{why}", why.len()).into_bytes());
        }
        boss(req, n)
    });
    let mut e = Editor::phone("phone-window", &fake, "");
    let (id, way) = (e.open(), "session/window");
    let three = |now: &str, usual: &str, set: &str| format!("\"window\":{now},\"default\":{usual},\"set\":{set}");
    // 设成 `n`：回答，和紧接着的一次用量。
    let set = |e: &mut Editor, n: u64, want: &str| {
        assert_eq!(e.on(&id, way, &format!(",\"window\":{n}")), format!("{{{want}}}"));
        let used = e.through("usage_update").pop().unwrap();
        let size = at(&used, &["params", "update", "size"]);
        assert!(used.contains(&format!("{want},\"compactionLine\":")) && want.starts_with(&format!("\"window\":{size},")), "{used}");
    };
    assert_eq!(e.on(&id, way, ""), format!("{{{}}}", three("null", "null", "null")));
    set(&mut e, 200_000, &three("200000", "null", "200000"));
    // 配置里写了的是默认的；设得和它一样，还是设过的。
    let path = e.dir.join("home/config/config.toml");
    std::fs::write(&path, format!("context = 500000\n{}", std::fs::read_to_string(&path).unwrap())).unwrap();
    assert_eq!(e.on(&id, way, ""), format!("{{{}}}", three("200000", "500000", "200000")));
    for _ in 0..2 {
        set(&mut e, 500_000, &three("500000", "500000", "500000"));
    }
    set(&mut e, 0, &three("500000", "500000", "null"));
    for n in [8000, 100_000_000, 200_000] {
        set(&mut e, n, &three(&n.to_string(), "500000", &n.to_string()));
    }
    for bad in ["7999", "1", "-1", "100000001", "4294967296", "99999999999999999999999", "9000.0", "2e5", "\"200000\"", "\"200k😀\"", "null", "true", "[]", "{}"] {
        assert_eq!(e.asks("_litemiyu/session/window", &format!("{{\"sessionId\":{id},\"window\":{bad}}}")), (vec![], "-32602 \"应为 0，或者 8000 到 100000000 的整数\" {\"field\":\"window\",\"reason\":\"bad_value\"}".into()), "{bad}");
    }
    assert_eq!(e.on(&id, way, ""), format!("{{{}}}", three("200000", "500000", "200000")));
    // 正在回答。
    let n = e.say(&id, "占着");
    e.through("\"in_progress\"");
    set(&mut e, 300_000, &three("300000", "500000", "300000"));
    std::fs::write(e.dir.join("work/free"), "").unwrap();
    assert_eq!(stops(e.through(&format!("\"id\":{n},")).last().unwrap()), "\"end_turn\"");
    e.through("usage_update");
    // 对方报过更小的，用的是它的；再设一次是再试一次。
    let n = e.say(&id, "太长😀");
    e.through(&format!("\"id\":{n},"));
    e.through("usage_update");
    assert_eq!(e.on(&id, way, ""), format!("{{{}}}", three("90000", "90000", "300000")));
    set(&mut e, 0, &three("90000", "90000", "null"));
    set(&mut e, 300_000, &three("300000", "500000", "300000"));
    // 别的会话不受影响；没有的、子代理的、删掉了的都是没有这个会话。
    let other = e.open();
    assert_eq!(e.on(&other, way, ""), format!("{{{}}}", three("500000", "500000", "null")));
    e.turn(&other, "派一个");
    let list = e.on(&other, "session/jobs/list", "");
    let kid = at(&list, &["jobs", "0", "session"]).to_owned();
    e.asks("session/delete", &format!("{{\"sessionId\":{other}}}"));
    assert!(kid.len() > 9, "{list}");
    for gone in ["\"没有\"", &kid, &other] {
        assert_eq!(e.on(gone, way, ",\"window\":9000"), format!("-32002 \"会话不存在\" {{\"sessionId\":{gone}}}"));
    }
    let dir = e.dir.clone();
    drop(e);
    let mut e = Editor::again(&dir);
    let all = e.asks("session/resume", &e.of(&id)).0;
    let used = all.into_iter().find(|l| l.contains("usage_update")).unwrap_or_else(|| e.through("usage_update").pop().unwrap());
    assert!(used.contains(&three("300000", "500000", "300000")), "{used}");
    assert_eq!(e.on(&id, way, ""), format!("{{{}}}", three("300000", "500000", "300000")));
}

/// 下一次请求的内容：接着说一句，真发出去的只在对话的末尾多了那一句。压缩过的、正在回答的也给得出来。
#[test]
fn the_next_request_can_be_looked_at() {
    let fake = serve(model);
    let mut e = Editor::phone("phone-context", &fake, "[compaction]\ntail_tokens = 1\n");
    let id = e.open();
    let look = |e: &mut Editor| {
        let n = e.ask("_litemiyu/session/context", &format!("{{\"sessionId\":{id}}}"));
        let line = e.through(&format!("\"id\":{n},")).pop().unwrap();
        assert_eq!(at(&line, &["result", "driver"]), "\"openai-chat\"");
        at(&line, &["result", "request"]).to_owned()
    };
    assert!(look(&mut e).contains("\"tools\":["), "还没有说过话的，也有系统提示和工具");
    for text in ["头一句😀", "跑命令", "第三句", "/compact", "再说一句"] {
        let shown = look(&mut e);
        let n = e.say(&id, text);
        e.through(&format!("\"id\":{n},"));
        if text == "/compact" {
            continue;
        }
        let body = fake.bodies().into_iter().find(|b| b.contains(text)).unwrap();
        let same = shown.bytes().zip(body.bytes()).take_while(|(a, b)| a == b).count();
        assert!(same > 0 && body.as_bytes().ends_with(&shown.as_bytes()[same..]) && body.len() > shown.len(), "{shown}\n{body}");
    }
    let n = e.say(&id, "后台做");
    look(&mut e);
    e.through(&format!("\"id\":{n},"));
    assert_eq!(e.on("\"没有\"", "session/context", ""), "-32002 \"会话不存在\" {\"sessionId\":\"没有\"}");
}

/// 模型写参数时换了行，每一种接口的请求照样写在一行里。
#[test]
fn the_next_request_stays_on_one_line_whatever_the_arguments_hold() {
    let fake = serve(|req, n| {
        let all = String::from_utf8_lossy(req);
        let last = &all[all.rfind("\"role\":\"").unwrap()..];
        if last.contains("跑") { runs(&[("shell", "{\r\n\t\"command\": \"echo '一\\n二😀'\",\n\t\"description\": \"中文\"\n}\n")]) } else { model(req, n + 9) }
    });
    let mut more = String::new();
    for (id, driver) in [("r", "openai-responses"), ("a", "anthropic")] {
        more += &format!("[providers.{id}]\nbase_url = \"{}\"\ndriver = \"{driver}\"\n[providers.{id}.models.z]\nadded = true\n", fake.url());
    }
    let mut e = Editor::phone("phone-context-line", &fake, &more);
    let id = e.open();
    e.turn(&id, "跑");
    for (name, driver) in [("p/m", "openai-chat"), ("r/z", "openai-responses"), ("a/z", "anthropic")] {
        let (_, set) = e.asks("session/set_config_option", &format!("{{\"sessionId\":{id},\"configId\":\"model\",\"value\":\"{name}\"}}"));
        assert!(set.contains(&format!("\"currentValue\":\"{name}\"")), "{set}");
        let n = e.ask("_litemiyu/session/context", &format!("{{\"sessionId\":{id}}}"));
        let line = e.through(&format!("\"id\":{n},")).pop().unwrap();
        assert!(json::valid(&line) && line.ends_with("}}"), "{line}");
        assert_eq!(at(&line, &["result", "driver"]), quoted(driver));
        assert!(line.contains("二😀'"), "{line}");
    }
}

/// 会话的日志被截短了，从哪里截断都一样：对话还全的照旧，不全的说明是日志读不了，不留着空白当成完整的内容。
#[test]
fn a_log_cut_short_never_breaks_the_answer() {
    let fake = serve(model);
    let mut more = String::new();
    for (id, driver) in [("r", "openai-responses"), ("a", "anthropic")] {
        more += &format!("[providers.{id}]\nbase_url = \"{}\"\ndriver = \"{driver}\"\n[providers.{id}.models.z]\nadded = true\n", fake.url());
    }
    let mut e = Editor::phone("phone-context-cut", &fake, &more);
    for name in ["p/m", "r/z", "a/z"] {
        let id = e.open();
        e.turn(&id, "你好😀");
        e.asks("session/set_config_option", &format!("{{\"sessionId\":{id},\"configId\":\"model\",\"value\":\"{name}\"}}"));
        let log = e.dir.join(format!("home/data/sessions/{}/log.jsonl", id.trim_matches('"')));
        let look = |e: &mut Editor| {
            let n = e.ask("_litemiyu/session/context", &format!("{{\"sessionId\":{id}}}"));
            let line = e.through(&format!("\"id\":{n},")).pop().unwrap();
            assert!(json::valid(&line), "{name} {line}");
            line
        };
        let whole = at(&look(&mut e), &["result"]).to_owned();
        assert!(whole.contains("你好😀"), "{name}");
        wait("写进硬盘", || std::fs::read_to_string(&log).is_ok_and(|t| t.contains("\"end\"")));
        let (file, mut size, mut bad) = (std::fs::File::options().write(true).open(&log).unwrap(), std::fs::metadata(&log).unwrap().len(), 0);
        while size > 0 {
            size = size.saturating_sub(41);
            file.set_len(size).unwrap();
            let line = look(&mut e);
            if line.contains("\"result\"") {
                assert_eq!((at(&line, &["result"]), bad), (&whole[..], 0), "{size}");
            } else {
                bad += 1;
                assert_eq!((at(&line, &["error", "code"]), at(&line, &["error", "message"]), at(&line, &["error", "data", "reason"])), ("-32603", "\"无法读取会话日志\"", "\"unreadable\""), "{line}");
            }
        }
        assert!(bad > 9, "{name}");
    }
}

/// 一口气发很多句：每一句都有一个回答，一句不少，照先后。
#[test]
fn many_requests_at_once_are_all_answered_in_order() {
    let fake = serve(model);
    let mut e = Editor::phone("phone-many", &fake, "");
    let id = e.open();
    e.turn(&id, "后台做");
    let kinds = ["session/jobs/list", "session/jobs/output", "session/undo", "session/jobs/stop", "session/rename", "session/preset", "session/stop_all", "presets/list"];
    let first = e.n + 1;
    let lines: String = (0..200).map(|i| format!("{{\"jsonrpc\":\"2.0\",\"id\":{},\"method\":\"_litemiyu/{}\",\"params\":{{\"sessionId\":{id},\"job\":\"j1\",\"turn\":7,\"title\":\"第 {i} 个\",\"preset\":\"{}\",\"how\":\"now\"}}}}\n", first + i, kinds[i as usize % 8], ["bare", "full"][i as usize / 8 % 2])).collect();
    e.send(lines.as_bytes());
    let mut left: Vec<u64> = (first..first + 200).collect();
    while !left.is_empty() {
        let line = e.any();
        if let Ok(n) = at(&line, &["id"]).parse::<u64>() {
            let i = left.iter().position(|&x| x == n).unwrap_or_else(|| panic!("答了两次：{line}"));
            left.remove(i);
        }
    }
    e.n = first + 200;
    let (_, all) = e.asks("session/list", "{}");
    assert_eq!(at(&all, &["sessions", "0", "title"]), "\"第 196 个\"");
}

/// 结束了的各种写法照日志；每一层只列最近的五十个，在跑的不占数。上次没有做完就退出的，也写得出来。
#[test]
fn what_ended_is_told_from_the_log() {
    let fake = serve(model);
    let mut e = Editor::phone("phone-old", &fake, "");
    let id = e.open();
    e.turn(&id, "你好");
    let start = |n: usize| {
        let args = quoted(&format!("{{\"command\":\"make {n}\\n第二行😀\",\"description\":\"编译 {n}\"}}"));
        format!("{{\"k\":\"assistant\",\"text\":\"\",\"calls\":[{{\"id\":\"c\",\"name\":\"shell\",\"args\":{args}}}],\"at\":{n}000}}\n{{\"k\":\"tool\",\"id\":\"c\",\"name\":\"shell\",\"ok\":true,\"output\":\"Started\",\"job\":\"j{n}\",\"title\":\"编译 {n}\",\"at\":{n}005}}\n")
    };
    let ends = |n: usize, more: &str| format!("{{\"k\":\"user\",\"text\":\"<command-ended>\",\"job\":\"j{n}\",\"title\":\"编译 {n}\",{more},\"at\":99000}}\n");
    let how = [
        ("\"reason\":\"exited\",\"exit\":2,\"ms\":8100", "\"state\":\"failed\",\"reason\":\"exited\",\"exitCode\":2,\"signal\":null", "（失败 · 退出码 2）"),
        ("\"reason\":\"exited\",\"signal\":9,\"ms\":8100", "\"state\":\"failed\",\"reason\":\"exited\",\"exitCode\":null,\"signal\":9", "（失败 · 信号 9）"),
        ("\"reason\":\"exited, exit status not known\",\"ms\":8100", "\"state\":\"stopped\",\"reason\":\"exited\",\"exitCode\":null,\"signal\":null", "（已停止）"),
        ("\"reason\":\"timed_out\",\"ms\":8100", "\"state\":\"stopped\",\"reason\":\"timed_out\",\"exitCode\":null,\"signal\":null", "（已停止 · 运行超时）"),
        ("\"reason\":\"too_large\",\"ms\":8100", "\"state\":\"stopped\",\"reason\":\"too_large\",\"exitCode\":null,\"signal\":null", "（已停止 · 输出超出上限）"),
        ("\"reason\":\"restarted\",\"ms\":8100", "\"state\":\"stopped\",\"reason\":\"restarted\",\"exitCode\":null,\"signal\":null", "（已停止 · mi 已退出）"),
    ];
    let mut rows: String = (1..=60).map(|n| start(n) + &ends(n, how.get(n.wrapping_sub(55)).map_or("\"reason\":\"exited\",\"exit\":0,\"ms\":3000", |h| h.0))).collect();
    let agent = |n: usize, title: &str| format!("{{\"k\":\"inner\",\"name\":\"subagent\",\"said\":{{\"key\":\"agent/started\",\"fields\":{{\"job\":\"j{n}\",\"title\":\"{title}\",\"session\":\"子{n}\"}}}},\"at\":70000}}\n");
    let reports = |n: usize, how: &str| format!("{{\"k\":\"user\",\"text\":\"<subagent-report job=\\\"j{n}\\\">\\n查到了三处😀\\n第二行\\n</subagent-report>\\n\",\"job\":\"j{n}\",\"title\":\"查{n}\",{how},\"agent\":true,\"session\":\"子{n}\",\"ms\":65000,\"at\":99000}}\n");
    rows += &[agent(61, "查61"), reports(61, "\"report\":\"done\""), agent(62, "查62"), reports(62, "\"report\":\"aborted\""), agent(63, "查63"), reports(63, "\"report\":\"waiting\""), agent(64, "没有报过"), start(65)].concat();
    e.to = None;
    e.left();
    let log = e.dir.join("home/data/sessions").join(id.trim_matches('"')).join("log.jsonl");
    std::fs::OpenOptions::new().append(true).open(&log).unwrap().write_all(rows.as_bytes()).unwrap();
    let (mut e, _, _) = e.reload(&id);
    let mut ask = || {
        let n = e.ask("_litemiyu/session/jobs/list", &format!("{{\"sessionId\":{id}}}"));
        at(&e.through(&format!("\"id\":{n},")).pop().unwrap(), &["result"]).to_owned()
    };
    // 结束了的写好以后留着，再列一次还是那样。
    let list = ask();
    assert_eq!(ask(), list);
    let list = &*list;
    assert!(list.ends_with("\"omitted\":15}") && list.contains("\"running\":{\"commands\":0,\"agents\":0}"), "{list}");
    let jobs = |i: usize| at(list, &["jobs", &i.to_string()]);
    assert_eq!((at(jobs(0), &["job"]), at(jobs(49), &["job"]), jobs(50)), ("\"j16\"", "\"j65\"", ""));
    assert_eq!(
        jobs(0),
        "{\"job\":\"j16\",\"kind\":\"command\",\"title\":\"编译 16\",\"command\":\"make 16\\n第二行😀\",\"state\":\"done\",\"reason\":\"exited\",\"exitCode\":0,\"signal\":null,\"startedAt\":16000,\"endedAt\":19000,\"tookMs\":3000,\"label\":\"（完成 3s）\",\"parent\":null}"
    );
    for (i, (_, want, label)) in how.iter().enumerate() {
        let one = jobs(39 + i);
        let times = format!("\"startedAt\":{0}000,\"endedAt\":{1}100,\"tookMs\":8100,\"label\":\"{label}\"", 55 + i, 63 + i);
        assert!(one.contains(want) && one.contains(&times), "{one}");
    }
    let agents: Vec<_> = (45..49).map(|i| ["state", "reason", "status", "label", "session"].map(|k| at(jobs(i), &[k]).trim_matches('"').to_owned())).collect();
    assert_eq!(
        agents,
        [
            ["done", "done", "完成", "（完成 1m 05s）", "子61"],
            ["failed", "aborted", "失败", "（失败）", "子62"],
            ["stopped", "aborted", "已停止 · mi 已退出", "（已停止 · mi 已退出）", "子63"],
            ["stopped", "aborted", "已停止 · mi 已退出", "（已停止 · mi 已退出）", "子64"],
        ]
    );
    assert!(jobs(49).contains("\"reason\":\"aborted\"") && jobs(49).contains("\"tookMs\":null"), "{}", jobs(49));
    let read = e.on(&id, "session/jobs/output", ",\"job\":\"j61\"");
    assert!(read.contains("\"text\":\"查到了三处😀\\n第二行\",\"truncated\":false,\"thisTurn\":true"), "{read}");
    // 换了语言，留着的也换。
    let config = e.dir.join("home/config/config.toml");
    let was = std::fs::read_to_string(&config).unwrap();
    std::fs::write(&config, was.clone() + "\n[ui]\nlanguage = \"en\"\n").unwrap();
    e.asks("_litemiyu/presets/list", "{}");
    let new = e.on(&id, "session/jobs/list", "");
    assert!(new.contains("one 3s") && !new.contains("完成"), "{new}");
    std::fs::write(&config, was + "\n\n[ui]\nlanguage = \"zh\"\n").unwrap();
    e.asks("_litemiyu/presets/list", "{}");
    // 输出的文件没有了。
    let read = e.on(&id, "session/jobs/output", ",\"job\":\"j1\"");
    assert!(read.contains("\"text\":\"\",\"size\":0,\"truncated\":false,\"cleared\":false,\"note\":\"输出文件不存在\""), "{read}");
}

/// 结束了的几项留着的有上限，照什么次序结束都一样（超了由 `jobs.rs` 里的断言停下程序）。
#[test]
fn what_is_kept_of_the_ended_has_a_limit() {
    let fake = serve(|req, _| {
        let all = String::from_utf8_lossy(req);
        if !all[all.rfind("\"role\":\"").unwrap()..].contains("一起起") {
            return costs("好😀", 1000);
        }
        let one = |i: usize| ("shell", format!("{{\"command\":\"until [ -e g{i} ] || [ -e go ]; do sleep 0.02; done # {}\",\"description\":\"第{i}\",\"run_in_background\":true}}", "长".repeat(1000)));
        let many: Vec<_> = (0..9).map(one).collect();
        runs(&many.iter().map(|(name, args)| (*name, &**args)).collect::<Vec<_>>())
    });
    let mut e = Editor::phone("phone-kept", &fake, "");
    let id = e.open();
    e.turn(&id, "一起起");
    for left in (0..9).rev() {
        std::fs::write(e.dir.join(format!("work/g{left}")), "").unwrap();
        let t0 = std::time::Instant::now();
        while !e.on(&id, "session/jobs/list", "").contains(&format!("\"running\":{{\"commands\":{left},")) {
            assert!(t0.elapsed().as_secs() < 60, "还剩 {left}");
        }
    }
    assert_eq!(e.on(&id, "session/jobs/list", "").matches("\"state\":\"done\"").count(), 9);
}

/// 等着办完的时候会话关了、撤回了：每一句都有回答。
#[test]
fn what_is_still_owed_is_answered_when_the_session_goes() {
    let fake = serve(model);
    let mut e = Editor::phone("phone-gone", &fake, "");
    let id = e.open();
    e.any();
    // 停不下来的命令：停它要等一会儿，等的时候整轮撤回。
    e.turn(&id, "后台做");
    let first = e.n + 1;
    let ask = |n: u64, method: &str, more: &str| format!("{{\"jsonrpc\":\"2.0\",\"id\":{n},\"method\":\"{method}\",\"params\":{{\"sessionId\":{id}{more}}}}}\n");
    e.send([ask(first, "_litemiyu/session/jobs/stop", ",\"job\":\"j1\""), ask(first + 1, "_litemiyu/session/undo", "")].concat().as_bytes());
    e.n += 2;
    let (mut all, both) = (String::new(), [first, first + 1].map(|n| format!("\"id\":{n},")));
    while !both.iter().all(|n| all.contains(n)) {
        all += &e.any();
    }
    assert!(all.contains("{\"job\":\"j1\",\"state\":\"stopped\",\"reason\":\"") && all.contains("\"turns\":[1]"), "{all}");
    // 一轮正在进行，换预设的那一句还排着。
    e.say(&id, "后台做");
    let first = e.n + 1;
    e.send([ask(first, "_litemiyu/session/preset", ",\"preset\":\"bare\""), ask(first + 1, "_litemiyu/session/stop_all", ""), ask(first + 2, "session/close", "")].concat().as_bytes());
    e.n += 3;
    let all = e.through(&format!("\"id\":{},", first + 2)).join("\n");
    for n in [first, first + 1] {
        assert!(all.contains(&format!("\"id\":{n},")), "{all}");
    }
}
