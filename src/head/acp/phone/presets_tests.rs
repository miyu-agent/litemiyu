//! `config/presets/rpc.rs` 的测试：像应用那样从标准输入看、改预设，每个代号一条。属于 head 层。

use super::settings::{mode, no};
use super::*;

const HEAD: &str = "# 手写的注释😀\n\n[presets.\"只读📖\"] # 这一张\nunlisted = \"on\"\n以后的 = 1\n[presets.\"只读📖\".features]\nview = false # 不看\n\"旧工具\" = true\nskill-pdf = false\n[sessions]\ndefault = \"只读📖\"\n";

fn skill(dir: &Path, name: &str) {
    let own = dir.join("home/config/skills").join(name);
    std::fs::create_dir_all(&own).unwrap();
    std::fs::write(own.join("SKILL.md"), format!("---\nname: {name}\ndescription: 说明「{name}」😀\n---\n正文\n")).unwrap();
}

impl Editor {
    /// 一种方法的回答，`more` 是参数里的几格。
    #[track_caller]
    fn preset(&mut self, method: &str, more: &str) -> String {
        let n = self.ask(&format!("_litemiyu/presets/{method}"), &format!("{{{more}}}"));
        self.through(&format!("\"id\":{n},")).pop().unwrap()
    }

    /// 不照办的：错误码、是哪一格、代号、说的话。
    #[track_caller]
    fn refused(&mut self, method: &str, more: &str) -> (String, String, String, String) {
        let line = self.preset(method, more);
        let (code, field, reason) = no(&line);
        (code.into(), field.into(), reason.into(), at(&line, &["error", "message"]).trim_matches('"').into())
    }
}

fn why(field: &str, reason: &str, said: &str) -> (String, String, String, String) {
    ("-32602".into(), field.into(), reason.into(), said.into())
}

/// 一页里叫 `id` 的那一样。
fn feature<'a>(page: &'a str, id: &str) -> &'a str {
    let from = page.find(&format!("{{\"id\":\"{id}\",\"name\"")).unwrap_or_else(|| panic!("{id}: {page}"));
    &page[from..from + page[from..].find('}').unwrap() + 1]
}

#[test]
fn a_page_shows_what_the_config_program_shows() {
    let fake = serve(model);
    let dir = test_dir("phone-tree");
    settle_in(&dir, &fake.url(), HEAD);
    app(&dir);
    skill(&dir, "pdf");
    skill(&dir, "off");
    let conf = dir.join("home/config/config.toml");
    std::fs::write(&conf, std::fs::read_to_string(&conf).unwrap() + "[features]\nskill-off = false\nweb = false\nmcp-shut = false\n[mcp.docs]\ncommand = [\"docs\"]\n[mcp.shut]\nurl = \"https://e.com\"\n").unwrap();
    let mut e = Editor::again(&dir);
    let page = e.preset("tree", "\"preset\":\"只读📖\"");
    let one = at(&page, &["result"]);
    assert!(one.starts_with("{\"preset\":{\"id\":\"只读📖\",\"name\":\"只读📖\",\"builtin\":false,\"default\":true},\"groups\":[{\"group\":0,\"title\":\"可用的工具\",\"on\":7,\"total\":8,\"empty\":null},{\"group\":1,\"title\":\"MCP 服务\",\"on\":2,\"total\":2,\"empty\":null},{\"group\":2,\"title\":\"技能\",\"on\":"), "{one}");
    assert!(one.contains("{\"group\":3,\"title\":\"注入环境信息\",\"on\":8,\"total\":8,\"empty\":null},{\"group\":4,\"title\":\"记忆\",\"on\":1,\"total\":1,\"empty\":null},{\"group\":5,\"title\":null,\"on\":1,\"total\":1,\"empty\":null}],\"features\":["), "{one}");
    assert!(one.ends_with("],\"words\":{\"nameRow\":\"名称\",\"toggleAll\":\"全开/全关\"}}"), "{one}");
    for (id, rest) in [
        ("view", "\"name\":\"view\",\"label\":\"多模态\",\"group\":0,\"on\":false,\"globalOff\":false,\"missing\":false,\"note\":null,\"warn\":false}"),
        ("web", "\"name\":\"web\",\"label\":\"联网\",\"group\":0,\"on\":true,\"globalOff\":true,\"missing\":false,\"note\":\"已在工具页关闭\",\"warn\":true}"),
        ("skill-pdf", "\"name\":\"pdf\",\"label\":\"pdf\",\"group\":2,\"on\":false,\"globalOff\":false,\"missing\":false,\"note\":null,\"warn\":false}"),
        ("skill-off", "\"name\":\"off\",\"label\":\"off\",\"group\":2,\"on\":true,\"globalOff\":true,\"missing\":false,\"note\":\"已在技能页关闭\",\"warn\":true}"),
        ("mcp-docs", "\"name\":\"docs\",\"label\":\"docs\",\"group\":1,\"on\":true,\"globalOff\":false,\"missing\":false,\"note\":null,\"warn\":false}"),
        ("mcp-shut", "\"name\":\"shut\",\"label\":\"shut\",\"group\":1,\"on\":true,\"globalOff\":true,\"missing\":false,\"note\":\"已在 MCP 页关闭\",\"warn\":true}"),
        ("旧工具", "\"name\":\"旧工具\",\"label\":\"旧工具\",\"group\":5,\"on\":true,\"globalOff\":false,\"missing\":true,\"note\":\"已不存在，Enter 移除\",\"warn\":true}"),
    ] {
        assert_eq!(feature(one, id), format!("{{\"id\":\"{id}\",{rest}"));
    }
    // 自带的两张也看得到，全开、全关。
    for (name, on) in [("full", "8"), ("bare", "0")] {
        let page = e.preset("tree", &format!("\"preset\":\"{name}\""));
        assert_eq!((at(&page, &["result", "preset", "builtin"]), at(&page, &["result", "groups", "0", "on"])), ("true", on), "{page}");
    }
    assert_eq!(e.refused("tree", ""), why("preset", "bad_value", "「preset」的值无效"));
    assert_eq!(e.refused("tree", "\"preset\":7"), why("preset", "bad_value", "「preset」的值无效"));
    assert_eq!(e.refused("tree", "\"preset\":\"没有\""), why("preset", "unknown_preset", "预设 没有 不存在"));
    // 看的一个字都没有写。
    assert!(e.holds("config.toml").contains(HEAD));
}

#[test]
fn one_thing_or_all_of_them_are_switched_and_the_rest_of_the_file_stays() {
    let fake = serve(model);
    let mut e = Editor::phone("phone-flip", &fake, HEAD);
    let was = e.holds("config.toml");
    let set = |e: &mut Editor, id: &str, on: &str| e.preset("set", &format!("\"preset\":\"只读📖\",\"feature\":\"{id}\",\"on\":{on}"));
    // 本来就是这样的不写。
    let same = set(&mut e, "view", "false");
    assert!(at(&same, &["result"]).starts_with("{\"changed\":false,\"said\":null,\"preset\":{"), "{same}");
    assert_eq!(e.holds("config.toml"), was);
    let page = set(&mut e, "view", "true");
    assert!(at(&page, &["result"]).starts_with("{\"changed\":true,\"said\":\"已保存\",\"preset\":{") && feature(&page, "view").contains("\"on\":true"), "{page}");
    assert_eq!(e.holds("config.toml"), was.replace("view = false # 不看", "view = true # 不看"));
    // 环境信息只记关掉的；已经没有的一样不看 `on`，去掉它，那一组也就没有了。
    set(&mut e, "env-time", "false");
    assert!(e.holds("config.toml").contains("env-time = false"));
    set(&mut e, "env-time", "true");
    let page = set(&mut e, "旧工具", "true");
    assert!(!page.contains("旧工具") && page.contains("{\"group\":5,\"title\":null,\"on\":0,\"total\":1"), "{page}");
    assert_eq!(e.holds("config.toml"), was.replace("view = false # 不看", "view = true # 不看").replace("\"旧工具\" = true\n", ""));
    // 有关着的就全开，都开着才全关；命令行一直给。
    set(&mut e, "memory", "false");
    for some in ["18", "0"] {
        let all = e.preset("all", "\"preset\":\"只读📖\"");
        let on: u32 = (0..4).map(|i| at(&all, &["result", "groups", &i.to_string(), "on"]).parse::<u32>().unwrap()).sum();
        assert_eq!(on.to_string(), some, "{all}");
    }
    assert!(e.holds("config.toml").contains("shell = true"));
    for (more, field) in [("", "feature"), (",\"feature\":\"shell\",\"on\":true", "feature"), (",\"feature\":\"没有\",\"on\":true", "feature"), (",\"feature\":\"view\"", "on"), (",\"feature\":\"view\",\"on\":1", "on"), (",\"feature\":\"view\",\"on\":null", "on")] {
        assert_eq!(e.refused("set", &format!("\"preset\":\"只读📖\"{more}")), why(field, "bad_value", &format!("「{field}」的值无效")));
    }
    for (method, name, said) in [("set", "full", "无法编辑内置预设"), ("all", "bare", "无法编辑内置预设"), ("rename", "full", "无法编辑内置预设"), ("delete", "bare", "无法删除内置预设")] {
        assert_eq!(e.refused(method, &format!("\"preset\":\"{name}\"")), why("preset", "built_in", said));
    }
}

/// 新建、改名、删除：先问再办；默认跟着改；开着的会话钉着的那一张变了，回答以后说一声。
#[test]
fn presets_are_made_renamed_and_dropped() {
    let fake = serve(model);
    let mut e = Editor::phone("phone-made", &fake, HEAD);
    let id = e.open();
    e.any();
    let setting = |line: &str| (at(line, &["result", "setting", "value"]).to_owned(), at(line, &["result", "setting", "isDefault"]).to_owned());
    let result = |line: &str| at(line, &["result"]).to_owned();
    assert_eq!(result(&e.preset("create", "")), "{\"created\":false,\"ask\":{\"title\":\"新建预设：名称\"}}");
    assert_eq!(result(&e.preset("create", "\"name\":null,\"base\":\"bare\"")), "{\"created\":false,\"ask\":{\"title\":\"基于「无功能」新建：名称\"}}");
    for (name, reason, said) in [
        ("", "name_empty", "请输入名称"),
        ("  \\n ", "name_empty", "请输入名称"),
        ("full", "name_built_in", "full 和 bare 是内置预设的名称"),
        (" bare ", "name_built_in", "full 和 bare 是内置预设的名称"),
        ("a b", "name_bad", "最多 32 个字符，不能有空格、句点，不能以 - 开头"),
        ("a\\nb", "name_bad", "最多 32 个字符，不能有空格、句点，不能以 - 开头"),
        ("a.b", "name_bad", "最多 32 个字符，不能有空格、句点，不能以 - 开头"),
        ("-a", "name_bad", "最多 32 个字符，不能有空格、句点，不能以 - 开头"),
        ("一二三四五六七八九十一二三四五六七八九十一二三四五六七八九十一二三", "name_bad", "最多 32 个字符，不能有空格、句点，不能以 - 开头"),
        ("a'\\\"b", "name_bad", "不能同时包含单引号和双引号"),
        ("只读📖", "name_taken", "已有同名预设"),
    ] {
        assert_eq!(e.refused("create", &format!("\"name\":\"{name}\"")), why("name", reason, said));
        let same = name == "只读📖";
        assert!(same || e.refused("rename", &format!("\"preset\":\"只读📖\",\"name\":\"{name}\"")) == why("name", reason, said), "{name}");
    }
    assert_eq!(e.refused("create", "\"name\":5"), why("name", "bad_value", "「name」的值无效"));
    assert_eq!(e.refused("create", "\"base\":\"半\""), why("base", "bad_value", "「base」的值无效"));
    assert!(e.holds("config.toml").contains(HEAD));
    // 引号、表情都写得进去，读回来是同一张。
    let line = e.preset("create", "\"name\":\" 审\\\"查🐚\\\" \"");
    assert!(result(&line).starts_with("{\"created\":true,\"preset\":{\"id\":\"审\\\"查🐚\\\"\",\"name\":\"审\\\"查🐚\\\"\",\"builtin\":false,\"default\":false},\"said\":\"已新建「审\\\"查🐚\\\"」\",\"setting\":{\"key\":\"sessions.default\""), "{line}");
    assert!(at(&line, &["result", "setting", "choices"]).contains("审\\\"查🐚"), "{line}");
    let page = e.preset("tree", "\"preset\":\"审\\\"查🐚\\\"\"");
    assert!(!at(&page, &["result", "features"]).contains("\"on\":false"), "{page}");
    e.preset("create", "\"name\":\"空\",\"base\":\"bare\"");
    let page = e.preset("tree", "\"preset\":\"空\"");
    assert!(!at(&page, &["result", "features"]).contains("\"on\":true"), "{page}");
    // 改名：问、没有改、改了。默认跟着，会话钉着的是旧名字。
    assert_eq!(result(&e.preset("rename", "\"preset\":\"只读📖\"")), "{\"renamed\":false,\"ask\":{\"title\":\"名称\",\"value\":\"只读📖\"}}");
    assert_eq!(result(&e.preset("rename", "\"preset\":\"只读📖\",\"name\":\" 只读📖 \"")), "{\"renamed\":false,\"preset\":{\"id\":\"只读📖\",\"name\":\"只读📖\",\"builtin\":false,\"default\":true},\"said\":null}");
    let line = e.preset("rename", "\"preset\":\"只读📖\",\"name\":\"只看\"");
    assert!(result(&line).starts_with("{\"renamed\":true,\"preset\":{\"id\":\"只看\",\"name\":\"只看\",\"builtin\":false,\"default\":true},\"said\":\"已保存\""), "{line}");
    assert_eq!(setting(&line), ("\"只看\"".into(), "false".into()));
    let gone = "_litemiyu/session/preset/state {\"preset\":{\"id\":\"只读📖\",\"name\":\"只读📖（已删除）\",\"state\":\"gone\"}}";
    assert_eq!(tidy(&e.any()), gone);
    assert!(e.holds("config.toml").contains("以后的 = 1"), "{}", e.holds("config.toml"));
    assert!(e.holds("config.toml").contains("view = false\n"), "{}", e.holds("config.toml"));
    // 删掉：先问，再删；默认回到全部功能。
    let ask = "{\"deleted\":false,\"ask\":{\"title\":\"删除「只看」？\",\"text\":\"已开始的会话不受影响\",\"choices\":[\"删除\",\"取消\"]}}";
    assert_eq!(result(&e.preset("delete", "\"preset\":\"只看\"")), ask);
    assert_eq!(result(&e.preset("delete", "\"preset\":\"只看\",\"how\":\"ask\"")), ask);
    assert_eq!(e.refused("delete", "\"preset\":\"只看\",\"how\":\"快\""), why("how", "bad_value", "「how」的值无效"));
    let line = e.preset("delete", "\"preset\":\"只看\",\"how\":\"now\"");
    assert!(result(&line).starts_with("{\"deleted\":true,\"said\":\"已删除「只看」\",\"setting\":{"), "{line}");
    assert_eq!(setting(&line), ("\"full\"".into(), "true".into()));
    assert_eq!(e.refused("delete", "\"preset\":\"只看\",\"how\":\"now\""), why("preset", "unknown_preset", "预设 只看 不存在"));
    // 改了钉着的那一张，会话也听到；会话照旧用它开时的那一份。
    let all = e.on(&id, "session/preset", ",\"preset\":\"审\\\"查🐚\\\"\",\"how\":\"now\"");
    assert!(all.contains("\"changed\":true"), "{all}");
    e.preset("set", "\"preset\":\"审\\\"查🐚\\\"\",\"feature\":\"view\",\"on\":false");
    assert!(e.any().contains("\"state\":\"changed\""));
}

/// 配置整份读不出来的、写坏了一行的、写不进去的：说为什么，文件一个字节不动。
#[test]
fn a_file_that_cannot_be_read_or_written_is_left_alone() {
    let fake = serve(model);
    let mut e = Editor::phone("phone-preset-bad", &fake, HEAD);
    let conf = e.conf("config.toml");
    let was = e.holds("config.toml");
    let (create, own) = ("\"name\":\"新\"", "\"preset\":\"只读📖\"");
    let bytes = [was.as_bytes(), b"\xff\n"].concat();
    std::fs::write(&conf, &bytes).unwrap();
    for (method, more) in [("tree", own), ("create", create), ("delete", own), ("all", own)] {
        let (code, field, reason, said) = e.refused(method, more);
        assert_eq!((&*code, &*field, &*reason), ("-32602", "config", "config_broken"), "{said}");
    }
    assert_eq!(std::fs::read(&conf).unwrap(), bytes);
    // 预设里有一行没有写完：说不清是哪一张的。
    let text = was.replace("unlisted = \"on\"", "unlisted = \"on");
    std::fs::write(&conf, &text).unwrap();
    assert_eq!(e.refused("tree", own), why("config", "config_broken", "config.toml 中的预设有错误，请先修正"));
    assert_eq!(e.refused("rename", "\"preset\":\"只读📖\",\"name\":\"新\""), why("config", "config_broken", "config.toml 中的预设有错误，请先修正"));
    assert_eq!(e.holds("config.toml"), text);
    // 目录不让写。
    std::fs::write(&conf, &was).unwrap();
    let dir = conf.parent().unwrap().to_owned();
    mode(&dir, "555");
    for (method, more) in [("create", create), ("rename", "\"preset\":\"只读📖\",\"name\":\"新\""), ("delete", "\"preset\":\"只读📖\",\"how\":\"now\""), ("all", own)] {
        let (code, _, reason, said) = e.refused(method, more);
        assert!(code == "-32603" && reason == "internal" && said.starts_with("无法保存："), "{method}: {said}");
    }
    mode(&dir, "755");
    assert_eq!(e.holds("config.toml"), was);
}
