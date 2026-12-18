//! 预设、MCP 的几个 `_litemiyu/…` 方法（帮手一百一十四；只在 Android 上编，规则在本机的单元测试里守着，帮手一百二十）。

use lm2_core::presets::Chosen;
use lm2_core::setup::Paths;

use super::{answer, declared, knows, presets};
use crate::json::Value;

/// 一个空的数据目录，`config` 写进配置文件；用完删掉。
struct Dir(std::path::PathBuf);

impl Dir {
    fn new(name: &str, config: &str) -> Dir {
        let dir = std::env::temp_dir().join(format!("lm2-acp-ext-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let paths = Paths::under(&dir);
        let file = paths.config_file();
        std::fs::create_dir_all(file.parent().expect("有上一级")).expect("建得了");
        std::fs::write(file, config).expect("写得进");
        Dir(dir)
    }

    fn paths(&self) -> Paths {
        Paths::under(&self.0)
    }
}

impl Drop for Dir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn params(preset: Value) -> Value {
    let mut litemiyu = crate::json::Map::new();
    litemiyu.insert("preset".to_owned(), preset);
    let mut meta = crate::json::Map::new();
    meta.insert("litemiyu".to_owned(), Value::Object(litemiyu));
    let mut all = crate::json::Map::new();
    all.insert("_meta".to_owned(), Value::Object(meta));
    Value::Object(all)
}

#[test]
fn the_list_follows_the_preset_box_and_the_language_in_the_config() {
    let config = "[ui]\nlanguage = \"en\"\n[sessions]\ndefault = \"不在了\"\n\
                  [presets.\"b写代码💻\"]\nunlisted = \"on\"\n[presets.a]\nunlisted = \"off\"\n";
    let dir = Dir::new("list", config);
    // 调的一方起来时认中文，配置里选了英文：照英文。
    let listed = answer(&dir.paths(), "zh", "presets/list", &Value::Null).expect("列得出");
    let ids: Vec<&str> = (listed["presets"].as_array().expect("表").iter())
        .map(|p| p["id"].as_str().unwrap_or_default())
        .collect();
    assert_eq!(
        ids,
        ["full", "bare", "a", "b写代码💻"],
        "自带的在前，自己定义的照名字排：{listed}"
    );
    assert_eq!(listed["presets"][0]["name"], "All features");
    assert_eq!(listed["presets"][1]["name"], "No features");
    assert_eq!(listed["presets"][3]["name"], "b写代码💻");
    // 写的默认预设没了：照全部功能，另给写的那个名字（同终端）。
    assert_eq!(listed["default"], "full");
    assert_eq!(listed["presets"][0]["default"], true);
    assert_eq!(listed["missingDefault"], "不在了");
    assert_eq!(listed["presets"][2]["builtin"], false);
    assert!(knows("presets/list") && !knows("presets/set") && !knows("skills/list"));
}

#[test]
fn a_preset_asked_for_is_checked_against_the_config_now() {
    let dir = Dir::new("wanted", "[presets.\"只读📖\"]\nunlisted = \"off\"\n");
    let paths = dir.paths();
    assert_eq!(
        presets::wanted(&paths, "zh", &Value::Null),
        Ok(None),
        "没给的照默认"
    );
    assert_eq!(
        presets::wanted(&paths, "zh", &params(Value::Null)),
        Ok(None)
    );
    assert_eq!(
        presets::wanted(&paths, "zh", &params("bare".into())),
        Ok(Some(Chosen::Bare))
    );
    let mine = presets::wanted(&paths, "zh", &params("只读📖".into())).expect("有");
    assert_eq!(mine.map(|c| c.name().to_owned()).as_deref(), Some("只读📖"));
    let refused = presets::wanted(&paths, "zh", &params("没有🙃".into())).expect_err("没有");
    assert_eq!(refused.code, -32602);
    assert_eq!(refused.data["field"], "preset");
    assert_eq!(refused.data["reason"], "unknown_preset");
    assert_eq!(refused.message, "没有预设「没有🙃」");
    let english = presets::wanted(&paths, "en", &params("nope".into())).expect_err("没有");
    assert!(
        english.message.contains("nope") && english.message.is_ascii(),
        "{}",
        english.message
    );
    let bad = presets::wanted(&paths, "zh", &params(3u64.into())).expect_err("不是字");
    assert_eq!(bad.data["reason"], "bad_value");
}

#[test]
fn the_capability_is_added_next_to_whatever_is_there() {
    let mut mine = crate::json::Map::new();
    mine.insert("settings".to_owned(), 1u64.into());
    let mut meta = crate::json::Map::new();
    meta.insert("litemiyu".to_owned(), Value::Object(mine));
    let mut caps = crate::json::Map::new();
    caps.insert("_meta".to_owned(), Value::Object(meta));
    let android = declared(Value::Object(caps));
    assert_eq!(android["_meta"]["litemiyu"]["settings"], 1, "原有的照留");
    assert_eq!(android["_meta"]["litemiyu"]["presets"], 3);
    let fresh = declared(Value::Object(crate::json::Map::new()));
    assert_eq!(fresh["_meta"]["litemiyu"]["presets"], 3, "没有的新起一个");
}

/// 两个服务（命令的带环境变量、网址的带令牌和请求头）和一个写错的；配置里原有的字（注释、别的开关）。
const MCP: &str = "# 我的配置📝\n[ui]\nlanguage = \"zh\"\n\n[features]\n\"skill-web\" = false   # 关着\n\n\
                   [mcp.files]\ncommand = [\"python3\", \"/srv/文件📁.py\"]\nenv = { TOKEN = { env = \"FAKE_TOKEN\" } }\n\n\
                   [mcp.tracker]\nurl = \"https://mcp.example.invalid/mcp\"\nbearer = \"sk-fake-不该出现\"\n\
                   headers = { X-Key = \"hdr-fake-不该出现\" }\n\n[mcp.Bad]\ncommand = []\n";

#[test]
fn mcp_servers_are_listed_like_the_mcp_page_without_their_secrets() {
    let dir = Dir::new("mcp-list", MCP);
    let listed = answer(&dir.paths(), "en", "mcp/list", &Value::Null).expect("列得出");
    let text = listed.to_string();
    assert!(
        !text.contains("不该出现") && !text.contains("FAKE_TOKEN"),
        "密钥不出：{text}"
    );
    let servers = listed["servers"].as_array().expect("表");
    let names: Vec<&str> = servers
        .iter()
        .map(|s| s["name"].as_str().unwrap_or_default())
        .collect();
    assert_eq!(names, ["files", "tracker"], "{listed}");
    assert_eq!(servers[0]["reach"], "command");
    assert_eq!(servers[0]["what"], "python3 /srv/文件📁.py");
    assert_eq!(
        servers[0]["state"], "命令 python3 /srv/文件📁.py · 尚未启动过",
        "照配置里的中文"
    );
    assert_eq!(servers[0]["tools"], Value::Null);
    assert_eq!(servers[0]["on"], true, "没写开关的算开");
    assert_eq!(servers[1]["reach"], "url");
    assert_eq!(servers[1]["what"], "https://mcp.example.invalid/mcp");
    let broken = listed["broken"].as_array().expect("表");
    assert_eq!(broken.len(), 1, "{listed}");
    assert!(
        broken[0]
            .as_str()
            .unwrap_or_default()
            .starts_with("config.toml 第 "),
        "{listed}"
    );
}

#[test]
fn an_mcp_switch_writes_only_its_own_line() {
    let dir = Dir::new("mcp-set", MCP);
    let paths = dir.paths();
    let mut on = crate::json::Map::new();
    on.insert("name".to_owned(), "tracker".into());
    on.insert("on".to_owned(), false.into());
    let done = answer(&paths, "zh", "mcp/set", &Value::Object(on.clone())).expect("关得掉");
    assert_eq!(done["server"]["name"], "tracker");
    assert_eq!(done["server"]["on"], false);
    let after = std::fs::read_to_string(paths.config_file()).expect("读得了");
    let added: Vec<&str> = after
        .lines()
        .filter(|l| !MCP.lines().any(|o| o == *l))
        .collect();
    assert_eq!(added, ["mcp-tracker = false"], "只多这一行：{after}");
    let listed = answer(&paths, "zh", "mcp/list", &Value::Null).expect("列得出");
    assert_eq!(listed["servers"][1]["on"], false);
    // 没有这个服务、参数不对。
    on.insert("name".to_owned(), "没有🙃".into());
    let refused = answer(&paths, "zh", "mcp/set", &Value::Object(on.clone())).expect_err("没有");
    assert_eq!(
        (refused.code, refused.data["reason"].as_str()),
        (-32602, Some("unknown_server"))
    );
    assert_eq!(refused.message, "配置里没有这个 MCP 服务");
    on.insert("on".to_owned(), "off".into());
    let bad = answer(&paths, "en", "mcp/set", &Value::Object(on)).expect_err("不是真假");
    assert_eq!(bad.data["reason"], "bad_value");
    assert!(knows("mcp/list") && knows("mcp/set"));
}

/// 帮手一百一十四电脑上走查（`play114.py`）的那份配置：中文界面、默认预设「只读📖」、两个 MCP 服务（带假的密钥）。
const WALK: &str = "[ui]\nlanguage = \"zh\"\n\n[sessions]\ndefault = \"只读📖\"\n\n\
                    [presets.\"只读📖\"]\nunlisted = \"off\"\n\n[presets.\"只读📖\".features]\nread = true\n\n\
                    [mcp.files]\ncommand = [\"python3\", \"/srv/文件📁.py\"]\nenv = { TOKEN = \"env-fake-不该出现\" }\n\n\
                    [mcp.tracker]\nurl = \"https://mcp.example.invalid/mcp\"\nbearer = \"sk-fake-不该出现\"\n";

/// 收回只给 Android 以后（2026-12-07 帮手一百二十），这几样经标准输出发的字照帮手一百一十四走查记下的报文逐字核对（`format!("{v}")`
/// 就是 `rpc.rs` 写出去的那一行里的样子）：列预设、MCP 的列表和开关、几个错误。
#[test]
fn the_answers_are_byte_for_byte_what_the_walk_recorded() {
    let dir = Dir::new("walk", WALK);
    let paths = dir.paths();
    let listed = answer(&paths, "zh", "presets/list", &Value::Null).expect("列得出");
    assert_eq!(
        listed.to_string(),
        r#"{"default":"只读📖","marks":{"builtin":"自带","current":"当前会话","default":"默认","join":" · "},"missingDefault":null,"presets":[{"builtin":true,"default":false,"id":"full","name":"全部功能"},{"builtin":true,"default":false,"id":"bare","name":"无功能"},{"builtin":false,"default":true,"id":"只读📖","name":"只读📖"}]}"#
    );
    let unknown = presets::wanted(&paths, "zh", &params("没有这个🙃".into())).expect_err("没有");
    assert_eq!(
        (
            unknown.code,
            unknown.message.as_str(),
            unknown.data.to_string()
        ),
        (
            -32602,
            "没有预设「没有这个🙃」",
            r#"{"field":"preset","reason":"unknown_preset"}"#.to_owned()
        )
    );
    assert_eq!(super::said_bad_value("zh", "how"), "「how」的值不对");
    let servers = answer(&paths, "zh", "mcp/list", &Value::Null).expect("列得出");
    assert_eq!(
        servers.to_string(),
        r#"{"broken":[],"servers":[{"name":"files","on":true,"reach":"command","state":"命令 python3 /srv/文件📁.py · 尚未启动过","tools":null,"what":"python3 /srv/文件📁.py"},{"name":"tracker","on":true,"reach":"url","state":"网址 https://mcp.example.invalid/mcp · 尚未启动过","tools":null,"what":"https://mcp.example.invalid/mcp"}]}"#
    );
    let mut off = crate::json::Map::new();
    off.insert("name".to_owned(), "tracker".into());
    off.insert("on".to_owned(), false.into());
    let done = answer(&paths, "zh", "mcp/set", &Value::Object(off.clone())).expect("关得掉");
    assert_eq!(
        done.to_string(),
        r#"{"server":{"name":"tracker","on":false,"reach":"url","state":"网址 https://mcp.example.invalid/mcp · 尚未启动过","tools":null,"what":"https://mcp.example.invalid/mcp"}}"#
    );
    off.insert("name".to_owned(), "没有".into());
    let none = answer(&paths, "zh", "mcp/set", &Value::Object(off)).expect_err("没有");
    assert_eq!(
        (none.code, none.message.as_str(), none.data.to_string()),
        (
            -32602,
            "配置里没有这个 MCP 服务",
            r#"{"field":"name","reason":"unknown_server"}"#.to_owned()
        )
    );
}

/// 会话里换预设要的字（原来电脑上的端到端 `acp::presets` 守着的那几样，2026-12-07 帮手一百二十挪成单元测试）：先问的那一句和三个
/// 选项、换成了的那一句、换成以后的样子，照走查记下的逐字核对；记成默认预设只改 `sessions.default` 那一行。
#[test]
fn switching_words_and_the_default_follow_the_terminal() {
    let dir = Dir::new("switch", WALK);
    let paths = dir.paths();
    let words = presets::switching(&paths, "en", &Chosen::Bare).expect("有字");
    assert_eq!(
        words.ask.to_string(),
        r#"{"choices":["确认","压缩并切换","取消"],"text":"会话中切换预设会导致缓存断裂，确认要继续吗？"}"#,
        "照配置里的中文"
    );
    assert_eq!(words.said, "预设已换成「无功能」");
    assert_eq!(
        words.shown.to_string(),
        r#"{"id":"bare","name":"无功能","state":"same"}"#
    );
    let full = presets::switching(&paths, "zh", &Chosen::Full).expect("有字");
    assert_eq!(full.said, "预设已换成「全部功能」");
    presets::set_default(&paths, "zh", "bare").expect("写得进");
    let after = std::fs::read_to_string(paths.config_file()).expect("读得了");
    assert!(after.contains("default = \"bare\""), "{after}");
    let gone: Vec<&str> = (WALK.lines())
        .filter(|l| !after.lines().any(|a| a == *l))
        .collect();
    assert_eq!(gone, ["default = \"只读📖\""], "只换了这一行：{after}");
    let listed = answer(&paths, "zh", "presets/list", &Value::Null).expect("列得出");
    assert_eq!(listed["default"], "bare");
}
