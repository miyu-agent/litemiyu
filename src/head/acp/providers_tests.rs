//! 图形界面从 `mi acp` 看、改供应商和模型：`_litemiyu/providers/…`、`_litemiyu/models/…`。要上网的几种另起的是一段脚本（[`plays`]），
//! 不真的上网。属于 head 层。

use super::settings::{mode, no};
use super::*;
use crate::core::written;

const LIST: &str = "_litemiyu/providers/list";
const CATALOG: &str = "_litemiyu/providers/catalog";
const ADD: &str = "_litemiyu/providers/add";
const UPDATE: &str = "_litemiyu/providers/update";
const REMOVE: &str = "_litemiyu/providers/remove";
const REFRESH: &str = "_litemiyu/providers/refresh";
const TEST: &str = "_litemiyu/providers/test";
const USUAL: &str = "_litemiyu/models/default";
const NEW: &str = "_litemiyu/models/add";
const EDIT: &str = "_litemiyu/models/update";
const DROP: &str = "_litemiyu/models/remove";
/// 假的密钥，后面各接一截。
const KEY: &str = "sk-phone-";
/// 目录的名单。
const NAMES: &str = "假供应商🏪\\tfakevendor\\tFAKE_KEY\\nDeepSeek\\tdeepseek\\tDEEPSEEK_API_KEY\\n接不上的\\toddone\\t\\n";
/// 平常的几种：名单、接口，和一家的模型列表：两个都在目录里，一个看得了图。
const PLAY: &str = r#"case "$1$2" in
--vendors) echo 提醒一句😀 >&2; printf 'NAMES' ;;
--vendorsoddone) exit 6 ;;
--vendors*) printf 'openai-chat\thttps://fake.example/v1\n' ;;
--models*) printf 'm1😀\topenai-chat\thttps://fake.example/v1\t64000\t4000\ti\tlow high\nm2\topenai-chat\thttps://fake.example/v1\t32000\t0\tst\t\n' > "$2" ;;
esac"#;
const Q: &str = "[providers.q]\nname = \"中转😀\"\nbase_url = \"http://q.example/v1\"\ndriver = \"anthropic\"\nkey = { secret = \"q\" }\n";

/// 另起的自己换成这一段：它的参数、环境接在 `seen` 后面，编号写进 `pid`；模型列表写在当前目录的 `$2`，完了挪成 `<编号>.tsv`。
pub fn plays(dir: &Path, script: &str) {
    let all = format!(
        "#!/bin/sh\nD={0}\n{{ printf '%s\\0' \"$0\" \"$@\"; echo; env; }} >> $D/seen\n[ \"$1\" = --held ] || exit 9; shift; echo $$ > $D/pid.new; mv $D/pid.new $D/pid\nmkdir -p $D/home/cache/models; cd $D/home/cache/models\n{1}\n[ -f \"$2\" ] && mv \"$2\" \"$2.tsv\"\nexit ${{CODE:-0}}\n",
        dir.to_str().unwrap(),
        script.replace("NAMES", NAMES)
    );
    std::fs::write(dir.join("self.new"), all).unwrap();
    mode(&dir.join("self.new"), "755");
    std::fs::rename(dir.join("self.new"), dir.join("self")).unwrap();
}

/// 起一个，配置里有 `p`（没有密钥）和 `q`。
fn begin(name: &str, fake: &Fake, more: &str) -> Editor {
    let dir = test_dir(name);
    settle_in(&dir, &fake.url(), &[Q, more].concat());
    std::fs::write(dir.join("home/config/secrets.toml"), format!("q = \"{KEY}q\"\n")).unwrap();
    plays(&dir, PLAY);
    configurator(&dir, "");
    Editor::again(&dir)
}

impl Editor {
    fn seen(&self) -> String {
        std::fs::read_to_string(self.dir.join("seen")).unwrap_or_default().replace('\0', " ")
    }

    /// 另起的那一份的编号，等它起来。
    #[track_caller]
    fn pid(&self) -> String {
        let path = self.dir.join("pid");
        wait("另起的那一份", || path.exists());
        let pid = std::fs::read_to_string(&path).unwrap();
        std::fs::remove_file(path).unwrap();
        pid.trim().into()
    }

    fn facts(&self, id: &str) -> PathBuf {
        self.dir.join("home/cache/models").join(id.to_owned() + ".tsv")
    }
}

/// 列表里编号是 `id` 的那一家的原文；没有的是空的。
fn one<'a>(line: &'a str, id: &str) -> &'a str {
    (0..99).map(|i| at(line, &["result", "providers", &i.to_string()])).find(|v| at(v, &["id"]) == quoted(id)).unwrap_or_default()
}

/// 一家里叫 `name` 的模型的原文。
fn model<'a>(vendor: &'a str, name: &str) -> &'a str {
    (0..99).map(|i| at(vendor, &["models", &i.to_string()])).find(|v| at(v, &["id"]) == quoted(name)).unwrap_or_default()
}

fn alive(pid: &str) -> bool {
    crate::testkit::peek::state(pid.parse().unwrap()).is_some()
}

/// 几家都在，格子和约定的一样：密钥只说有没有；模型的几行各是自己写的、资料里的、还是不知道。
#[test]
fn the_providers_are_listed_with_their_models() {
    let fake = serve(|_, _| says("好"));
    let more = "[providers.q.models.\"手加的🐚\"]\nadded = true\nwindow = 128000\ninputs = [\"text\", \"image\"]\neffort = \"high\"\n[providers.deepseek]\nkey = { env = \"NOT_SET\" }\n[providers.\"没有地址🐚\"]\nname = \"空\"\n";
    let mut e = begin("acp-ven-list", &fake, "");
    let text = e.holds("config.toml").replace("chat = \"p/m\"\n", "chat = \"p/m\"\nvision = \"q/手加的🐚\"\n") + more;
    std::fs::write(e.conf("config.toml"), text).unwrap();
    std::fs::create_dir_all(e.facts("q").parent().unwrap()).unwrap();
    std::fs::write(e.facts("q"), "m1😀\topenai-chat\thttps://fake.example/v1\t64000\t4000\ti\tlow high\t\nm2\topenai-chat\thttps://fake.example/v1\t32000\t0\tst\t\t\n").unwrap();
    let line = e.get(LIST, "{}");
    assert_eq!([&["result", "chat"][..], &["result", "vision"], &["result", "broken"]].map(|p| at(&line, p)), ["\"p/m\"", "\"q/手加的🐚\"", "null"], "{line}");
    let q = one(&line, "q");
    let head = &q[..q.find("\"models\"").unwrap()];
    assert_eq!(head, r#"{"id":"q","name":"中转😀","catalog":null,"driver":"anthropic","baseUrl":"http://q.example/v1","key":"secret","usable":true,"reason":null,"#);
    let cell = |val: &str, own: &str, known: &str, from: &str, more: &str| {
        format!("{{\"value\":{val},\"own\":{own},\"inherited\":{known},\"source\":\"{from}\",\"sourceLabel\":\"{}\"{more}}}", if from == "catalog" { "目录" } else { "默认" })
    };
    let own = model(q, "手加的🐚");
    let both = "[\"text\",\"image\"]";
    for (key, want) in [
        ("inputs", cell(both, both, both, "default", "")),
        ("window", cell("128000", "128000", "null", "default", "")),
        ("maxOutput", cell("null", "null", "null", "default", "")),
        ("effort", cell("\"high\"", "\"high\"", "null", "default", "")),
        ("temperature", cell("null", "null", "null", "default", ",\"supported\":true")),
        ("images", "true".into()),
        ("custom", "true".into()),
        ("selectable", "true".into()),
    ] {
        assert_eq!(at(own, &[key]).replace(", ", ","), want, "{key} {own}");
    }
    let m1 = model(q, "m1😀");
    assert_eq!(["custom", "images", "efforts"].map(|k| at(m1, &[k])), ["false", "true", r#"["low","high"]"#], "{m1}");
    assert_eq!(["value", "own", "inherited", "source"].map(|k| at(m1, &["window", k])), ["64000", "null", "64000", "\"catalog\""], "{m1}");
    assert_eq!(["value", "source"].map(|k| at(m1, &["maxOutput", k])), ["4000", "\"catalog\""], "{m1}");
    // 不收温度的、看不了图的。
    let m2 = model(q, "m2");
    assert_eq!((at(m2, &["temperature", "supported"]), at(m2, &["images"]), at(m2, &["inputs", "value"])), ("false", "false", "[\"text\"]"), "{m2}");
    assert!(at(q, &["modelsFetchedAt"]).ends_with("Z\"") && at(q, &["reported"]) == "true", "{q}");
    // 环境变量没有设的，用不了，说为什么；没有写名字、地址的照内置的。
    let far = one(&line, "deepseek");
    assert_eq!(["name", "key", "usable", "driver", "catalog"].map(|k| at(far, &[k])), ["\"DeepSeek\"", "\"missing\"", "false", "\"openai-chat\"", "\"deepseek\""], "{far}");
    assert!(at(far, &["reason"]).contains("密钥") && at(far, &["baseUrl"]).contains("https://"), "{far}");
    assert_eq!(at(one(&line, "p"), &["key"]), "\"none\"");
    // 只说缺什么：手机上没有配置程序。
    let bare = one(&line, "没有地址🐚");
    assert_eq!(["usable", "reason", "baseUrl", "driver"].map(|k| at(bare, &[k])), ["false", "\"未设置接口地址\"", "null", "null"], "{bare}");
    assert!(!line.contains("mi-config"), "{line}");
    assert!(e.seen().is_empty(), "列一遍不该上网");
    // 整份读不出来的不列，也不改。
    let was = std::fs::read(e.conf("config.toml")).unwrap();
    std::fs::write(e.conf("config.toml"), [&was[..], b"# \xff\n"].concat()).unwrap();
    let line = e.get(LIST, "{}");
    assert!(at(&line, &["result", "providers"]) == "[]" && at(&line, &["result", "broken"]).contains("UTF-8"), "{line}");
    for (method, params) in [
        (ADD, r#"{"catalog":"deepseek","key":"k"}"#), (UPDATE, r#"{"id":"q","name":"x"}"#), (REMOVE, r#"{"id":"q"}"#), (REFRESH, r#"{"id":"q"}"#), (TEST, r#"{"id":"q"}"#),
        (USUAL, r#"{"chat":null}"#), (NEW, r#"{"provider":"q","model":"x"}"#), (EDIT, r#"{"provider":"q","model":"m2"}"#), (DROP, r#"{"provider":"q","model":"m2"}"#),
    ] {
        let line = e.get(method, params);
        assert_eq!(no(&line), ("-32602", "config", "config_broken"), "{method} {line}");
    }
    assert!(std::fs::read(e.conf("config.toml")).unwrap().ends_with(b"# \xff\n"));
}

/// 能添加的几家：取一次就记着，点名要刷新的才再取；取不到的不算出错，说为什么。
#[test]
fn the_catalog_is_fetched_once_and_says_why_it_cannot() {
    let fake = serve(|_, _| says("好"));
    let mut e = begin("acp-ven-names", &fake, "");
    for (params, times) in [("{}", 1), ("{\"refresh\":false}", 1), ("{\"refresh\":true}", 2)] {
        let line = e.get(CATALOG, params);
        let all = at(&line, &["result", "all"]);
        assert_eq!(at(all, &["0"]), r#"{"id":"fakevendor","name":"假供应商🏪","supported":true,"env":["FAKE_KEY"]}"#, "{line}");
        assert_eq!(at(all, &["2", "env"]), "[]");
        let featured = at(&line, &["result", "featured"]);
        assert!(featured.contains(r#"{"id":"deepseek","name":"DeepSeek","supported":true,"env":["DEEPSEEK_API_KEY"]}"#), "{line}");
        assert_eq!((at(&line, &["result", "available"]), at(&line, &["result", "error"])), ("true", "null"));
        assert_eq!(e.seen().matches("--vendors").count(), times);
    }
    for (play, want) in [("echo 连接被拒绝 >&2; CODE=2", "连接被拒绝"), ("CODE=7", "停用"), ("kill -9 $$", "意外退出")] {
        plays(&e.dir, play);
        let line = e.get(CATALOG, "{\"refresh\":true}");
        assert_eq!(["available", "featured", "all"].map(|k| at(&line, &["result", k])), ["false", "[]", "[]"], "{line}");
        assert!(at(&line, &["result", "error"]).contains(want), "{want} {line}");
    }
    // 没有取到的，原来的名单还在：不再取也列得出来，添加的时候也用它。
    plays(&e.dir, PLAY);
    let was = e.seen().len();
    let line = e.get(CATALOG, "{}");
    assert_eq!((at(&line, &["result", "available"]), at(&line, &["result", "all", "0", "id"])), ("true", "\"fakevendor\""), "{line}");
    assert_eq!(e.seen().len(), was);
}

/// 添加：目录里的先看接口，内置的不用；重名的另起编号；自己填的照名字起。写完了取它的模型列表，取不到的也算添加了。
#[test]
fn a_provider_is_added_and_its_models_fetched() {
    let fake = serve(|_, _| says("好"));
    let mut e = begin("acp-ven-add", &fake, "# 留着😀\n");
    let secret = |e: &Editor, id: &str| written(&e.holds("secrets.toml"), id);
    for (params, id, name, start) in [
        (format!("{{\"catalog\":\"fakevendor\",\"key\":\"{KEY}1\"}}"), "fakevendor", "假供应商🏪", "--vendors  "),
        (format!("{{\"catalog\":\"fakevendor\",\"key\":\" {KEY}2\\n\"}}"), "fakevendor-2", "假供应商🏪 2", "--vendors fakevendor"),
        ("{\"catalog\":\"openai\",\"keyEnv\":\"PATH\"}".into(), "openai", "OpenAI", "--models openai"),
        (format!("{{\"catalog\":\"deepseek\",\"key\":\"{KEY}3\"}}"), "deepseek", "DeepSeek", "--models deepseek"),
        (format!("{{\"custom\":{{\"name\":\"My Relay😀\",\"baseUrl\":\"http://r.example/v1\",\"driver\":\"openai-responses\",\"key\":\"{KEY}4\"}}}}"), "my-relay", "My Relay😀", "--models my-relay"),
        ("{\"custom\":{\"name\":\"中转\",\"baseUrl\":\"http://r.example/v1\"}}".into(), "custom", "中转", "--models custom"),
        ("{\"custom\":{\"id\":\"jia\",\"baseUrl\":\"http://r.example/v1\",\"driver\":\"openai-chat\",\"keyEnv\":\"PATH\"}}".into(), "jia", "jia", "--models jia"),
    ] {
        let was = e.seen().len();
        let line = e.get(ADD, &params);
        assert_eq!((at(&line, &["result", "id"]), at(&line, &["result", "name"]), at(&line, &["result", "modelsError"])), (&*quoted(id), &*quoted(name), "null"), "{line}");
        assert!(e.seen()[was..].contains(start), "{id} {}", &e.seen()[was..]);
        assert_eq!(at(model(at(&line, &["result"]), "m1😀"), &["window", "value"]), "64000", "{line}");
        assert_eq!(at(&line, &["result", "usable"]), "true", "{line}");
        assert!(!line.contains(KEY));
    }
    for (id, n) in [("fakevendor", "1"), ("fakevendor-2", "2"), ("deepseek", "3"), ("my-relay", "4"), ("q", "q")] {
        assert_eq!(secret(&e, id), Some([KEY, n].concat()), "{}", e.holds("secrets.toml"));
    }
    let text = e.holds("config.toml");
    assert!(text.contains("# 留着😀\n") && written(&text, "providers.my-relay.driver").as_deref() == Some("openai-responses") && !text.contains(KEY), "{text}");
    // 列表取不到的也写下了，说为什么；对方抄回来的密钥是另起的那一份抹的。
    plays(&e.dir, "echo 'mi: 无法获取模型列表：密钥无效：HTTP 401: 不对😀' >&2; CODE=2");
    let line = e.get(ADD, r#"{"custom":{"id":"late","baseUrl":"http://r.example/v1","driver":"openai-chat","key":"k"}}"#);
    assert!(at(&line, &["result", "modelsError"]).contains("HTTP 401") && at(&line, &["result", "models"]) == "[]", "{line}");
}

/// 添加、改时收不下的，各说是哪一格、哪一种，什么都不写。
#[test]
fn a_refused_provider_has_its_code_and_writes_nothing() {
    let fake = serve(|_, _| says("好"));
    let mut e = begin("acp-ven-no", &fake, "");
    let was = [e.holds("config.toml"), e.holds("secrets.toml")];
    let custom = |more: &str| format!("{{\"custom\":{{\"baseUrl\":\"http://x\",\"driver\":\"openai-chat\",{more}}}}}");
    let long = custom(&format!("\"id\":\"{}\"", "长".repeat(100)));
    for (method, params, field, reason) in [
        (ADD, "{}", "catalog", "bad_value"),
        (ADD, "null", "catalog", "bad_value"),
        (ADD, r#"{"catalog":7,"key":"k"}"#, "catalog", "bad_value"),
        (ADD, r#"{"catalog":"deepseek"}"#, "key", "need_key"),
        (ADD, r#"{"catalog":"deepseek","key":" \n "}"#, "key", "need_key"),
        (ADD, r#"{"catalog":"deepseek","key":"k","keyEnv":"MY_KEY"}"#, "keyEnv", "bad_value"),
        (ADD, r#"{"catalog":"没有的","key":"k"}"#, "catalog", "unknown_provider"),
        (ADD, r#"{"catalog":"oddone","key":"k"}"#, "catalog", "bad_value"),
        (ADD, &custom(r#""id":"q""#), "id", "id_taken"),
        (ADD, &custom(r#""id":"a/b""#), "id", "bad_id"),
        (ADD, &custom(r#""id":"a\"b""#), "id", "bad_id"),
        (ADD, &long, "id", "bad_id"),
        (ADD, r#"{"custom":{"id":"x","baseUrl":"ftp://x","driver":"openai-chat"}}"#, "baseUrl", "bad_url"),
        (ADD, r#"{"custom":{"id":"x","driver":"openai-chat"}}"#, "baseUrl", "bad_url"),
        (ADD, r#"{"custom":{"id":"x","baseUrl":"http://x","driver":"gemini"}}"#, "driver", "bad_value"),
        (ADD, &custom(r#""id":"x","key":"k","keyEnv":"MY_KEY""#), "keyEnv", "bad_value"),
        (ADD, &custom(r#""id":"x","keyEnv":"sk-这像是密钥""#), "keyEnv", "env_like_key"),
        (ADD, &custom(r#""id":"x","key":"两 段""#), "key", "bad_value"),
        (UPDATE, r#"{"id":"没有的","name":"x"}"#, "id", "unknown_provider"),
        (UPDATE, r#"{"name":"x"}"#, "id", "bad_value"),
        (UPDATE, r#"{"id":"q","baseUrl":"不是地址"}"#, "baseUrl", "bad_url"),
        (UPDATE, r#"{"id":"q","driver":"x"}"#, "driver", "bad_value"),
        (UPDATE, r#"{"id":"p","key":""}"#, "key", "need_key"),
        (UPDATE, r#"{"id":"q","name":7}"#, "name", "bad_value"),
        (REMOVE, r#"{"id":"没有的"}"#, "id", "unknown_provider"),
        (REFRESH, r#"{"id":"没有的"}"#, "id", "unknown_provider"),
        (TEST, "{}", "id", "bad_value"),
        (USUAL, r#"{"chat":"没有的/x"}"#, "chat", "bad_value"),
        (USUAL, r#"{"chat":null,"vision":"q/没有👻"}"#, "vision", "bad_value"),
        (USUAL, r#"{"chat":"q"}"#, "chat", "bad_value"),
    ] {
        let line = e.get(method, params);
        assert_eq!(no(&line), ("-32602", field, reason), "{method} {params} {line}");
        assert!(at(&line, &["error", "message"]).len() > 8, "{line}");
        assert_eq!([e.holds("config.toml"), e.holds("secrets.toml")], was, "{method} {params}");
    }
    assert!(!e.seen().contains("--models"), "{}", e.seen());
}

/// 改：没有给的不动，`null` 恢复默认；动了地址、密钥的才再取一次列表。
#[test]
fn a_provider_is_changed_only_where_told() {
    let fake = serve(|_, _| says("好"));
    let mut e = begin("acp-ven-edit", &fake, "[providers.\"q.r\"]\n以后的 = 1 # 注释\n");
    let line = e.get(UPDATE, r#"{"id":"q","name":" 新名字🌙 "}"#);
    assert_eq!((at(&line, &["result", "name"]), at(&line, &["result", "modelsError"])), ("\"新名字🌙\"", "null"), "{line}");
    assert!(e.seen().is_empty(), "只改名字的不用上网");
    // 空的密钥是没有填，原来的还用着。
    assert_eq!(at(&e.get(UPDATE, r#"{"id":"q","key":""}"#), &["result", "key"]), "\"secret\"");
    let line = e.get(UPDATE, r#"{"id":"q","name":null}"#);
    assert_eq!(at(&line, &["result", "name"]), "\"q\"", "{line}");
    let line = e.get(UPDATE, &format!("{{\"id\":\"q\",\"key\":\"{KEY}new\",\"baseUrl\":\"http://new.example/v1\",\"driver\":\"openai-chat\"}}"));
    assert_eq!(["baseUrl", "driver", "key"].map(|k| at(&line, &["result", k])), ["\"http://new.example/v1\"", "\"openai-chat\"", "\"secret\""], "{line}");
    assert_eq!(written(&e.holds("secrets.toml"), "q"), Some(KEY.to_owned() + "new"));
    assert_eq!(e.seen().matches("--models q").count(), 1);
    // 没有密钥了，存着的那一份还在。
    let line = e.get(UPDATE, r#"{"id":"q","key":null}"#);
    assert_eq!((at(&line, &["result", "key"]), written(&e.holds("secrets.toml"), "q").is_some()), ("\"none\"", true), "{line}");
    assert!(e.holds("config.toml").contains("以后的 = 1 # 注释\n"));
}

/// 删掉：连带清掉的几项说出来，没有的不说；`forgetKey` 是密钥也删，别的一家还用着的留着。
#[test]
fn removing_says_what_else_it_cleared() {
    let fake = serve(|_, _| says("好"));
    let more = "[providers.r]\nbase_url = \"http://r\"\nkey = { secret = \"q\" }\n[providers.s]\nbase_url = \"http://s\"\nkey = { secret = \"s\" }\n[providers.t]\nbase_url = \"http://t\"\n";
    let mut e = begin("acp-ven-gone", &fake, more);
    let text = e.holds("config.toml").replace("chat = \"p/m\"\n", "chat = \"q/m\"\nvision = \"q/m\"\nnormal = \"q/m\"\nflagship = \"p/m\"\n");
    std::fs::write(e.conf("config.toml"), text).unwrap();
    std::fs::write(e.conf("secrets.toml"), format!("q = \"{KEY}q\"\ns = \"{KEY}s\"\n")).unwrap();
    std::fs::create_dir_all(e.facts("q").parent().unwrap()).unwrap();
    std::fs::write(e.facts("q"), "x\n").unwrap();
    let line = e.get(REMOVE, r#"{"id":"q","forgetKey":true}"#);
    assert_eq!(at(&line, &["result"]), r#"{"cleared":["models.chat","models.vision","models.normal"]}"#);
    assert!(!e.facts("q").exists() && !e.holds("config.toml").contains("[providers.q]") && e.holds("config.toml").contains("flagship"), "{}", e.holds("config.toml"));
    assert_eq!(written(&e.holds("secrets.toml"), "q"), Some(KEY.to_owned() + "q"), "r 还用着");
    assert_eq!(at(&e.get(REMOVE, r#"{"id":"s"}"#), &["result"]), "{}");
    assert_eq!(written(&e.holds("secrets.toml"), "s"), Some(KEY.to_owned() + "s"), "没有说要删");
    assert_eq!(at(&e.get(REMOVE, r#"{"id":"r","forgetKey":true}"#), &["result"]), "{}");
    assert_eq!(e.holds("secrets.toml"), format!("s = \"{KEY}s\"\n"));
    assert_eq!(at(&e.get(REMOVE, r#"{"id":"t","forgetKey":true}"#), &["result"]), "{}");
}

/// 模型：添加、改、恢复、删掉；默认的两个一次写完，都不给的只是读。
#[test]
fn models_are_added_changed_and_made_the_default() {
    let fake = serve(|_, _| says("好"));
    let mut e = begin("acp-ven-models", &fake, "");
    e.get(REFRESH, r#"{"id":"q"}"#);
    let name = "组织/我的模型🚀";
    let line = e.get(NEW, &format!("{{\"provider\":\"q\",\"model\":\"{name}\",\"inputs\":[\"text\"],\"window\":\"64k\",\"maxOutput\":1234,\"temperature\":0.3}}"));
    let got = |line: &str, key: &str, what: &str| at(model(at(line, &["result"]), name), &[key, what]).to_owned();
    assert_eq!(["window", "maxOutput", "temperature", "inputs"].map(|k| got(&line, k, "own")), ["64000", "1234", "0.3", "[\"text\"]"], "{line}");
    let line = e.get(EDIT, &format!("{{\"provider\":\"q\",\"model\":\"{name}\",\"window\":\"1.5M\",\"temperature\":null,\"effort\":\"low\",\"inputs\":[\"image\"]}}"));
    assert_eq!(["window", "maxOutput", "temperature", "effort"].map(|k| got(&line, k, "own")), ["1500000", "1234", "null", "\"low\""], "{line}");
    assert!(got(&line, "inputs", "own").contains("image"), "{line}");
    let line = e.get(EDIT, &format!("{{\"provider\":\"q\",\"model\":\"{name}\",\"inputs\":[],\"window\":null,\"effort\":null}}"));
    assert_eq!(["window", "effort", "inputs"].map(|k| got(&line, k, "own")), ["null"; 3], "{line}");
    // 列表里的也能改，只写自己的那几项；不是自己加的删不掉。
    let line = e.get(EDIT, r#"{"provider":"q","model":"m1😀","window":1000}"#);
    let m1 = model(at(&line, &["result"]), "m1😀");
    assert_eq!(["value", "own", "inherited"].map(|k| at(m1, &["window", k])), ["1000", "1000", "64000"], "{line}");
    let (was, long) = (e.holds("config.toml"), "长".repeat(43));
    for (method, model, more, field, reason) in [
        (NEW, name, "", "model", "id_taken"),
        (NEW, "m2", "", "model", "id_taken"),
        (NEW, "", "", "model", "bad_value"),
        (NEW, &*long, "", "model", "bad_value"),
        (NEW, "两\\n行", "", "model", "bad_value"),
        (NEW, "x", ",\"window\":\"很多\"", "window", "bad_value"),
        (NEW, "x", ",\"window\":-1", "window", "bad_value"),
        (NEW, "x", ",\"window\":0", "window", "bad_value"),
        (NEW, "x", ",\"window\":\"0.0001k\"", "window", "bad_value"),
        (EDIT, "m2", ",\"window\":\"0\"", "window", "bad_value"),
        (NEW, "x", ",\"maxOutput\":\"99999999999999999999k\"", "maxOutput", "bad_value"),
        (NEW, "x", ",\"temperature\":9", "temperature", "bad_value"),
        (NEW, "x", ",\"temperature\":true", "temperature", "bad_value"),
        (NEW, "x", ",\"inputs\":[\"text\",\"audio\"]", "inputs", "bad_value"),
        (NEW, "x", ",\"inputs\":\"text\"", "inputs", "bad_value"),
        (NEW, "x", ",\"effort\":\"最强\"", "effort", "bad_value"),
        (EDIT, "m1😀", ",\"effort\":\"medium\"", "effort", "bad_value"),
        (EDIT, "m2", ",\"temperature\":1", "temperature", "bad_value"),
        (EDIT, "没有👻", "", "model", "unknown_model"),
        (DROP, "没有👻", "", "model", "unknown_model"),
        (DROP, "m1😀", "", "model", "not_custom"),
    ] {
        let line = e.get(method, &format!("{{\"provider\":\"q\",\"model\":\"{model}\"{more}}}"));
        assert_eq!(no(&line), ("-32602", field, reason), "{method} {model} {more} {line}");
        assert_eq!(e.holds("config.toml"), was, "{method} {model} {more}");
    }
    assert_eq!(no(&e.get(NEW, r#"{"provider":"没有的","model":"x"}"#)), ("-32602", "provider", "unknown_provider"));
    // 看图的要看得了图；一个不收，两个都不写。
    assert_eq!(at(&e.get(USUAL, "{}"), &["result"]), r#"{"chat":"p/m","vision":null,"flagship":null,"normal":null,"lite":null,"shared":[]}"#);
    assert_eq!(no(&e.get(USUAL, &format!("{{\"chat\":\"q/{name}\",\"vision\":\"q/m2\"}}"))), ("-32602", "vision", "bad_value"));
    let line = e.get(USUAL, &format!("{{\"chat\":\"q/{name}\",\"vision\":\"q/m1😀\"}}"));
    assert_eq!(at(&line, &["result"]), format!("{{\"chat\":\"q/{name}\",\"vision\":\"q/m1😀\",\"flagship\":null,\"normal\":null,\"lite\":null,\"shared\":[]}}"));
    let line = e.get(DROP, &format!("{{\"provider\":\"q\",\"model\":\"{name}\"}}"));
    assert_eq!((at(&line, &["result", "cleared"]), model(at(&line, &["result"]), name)), (r#"["models.chat"]"#, ""), "{line}");
    assert_eq!(at(&e.get(USUAL, "{\"vision\":null}"), &["result"]), r#"{"chat":null,"vision":null,"flagship":null,"normal":null,"lite":null,"shared":[]}"#);
    // 写不进的说没有存成。
    mode(&e.dir.join("home/config"), "500");
    let lines = [e.get(USUAL, "{\"chat\":\"q/m2\"}"), e.get(NEW, r#"{"provider":"q","model":"x"}"#), e.get(REMOVE, r#"{"id":"q"}"#), e.get(UPDATE, r#"{"id":"q","name":"x"}"#)];
    mode(&e.dir.join("home/config"), "700");
    for line in lines {
        assert_eq!(no(&line), ("-32603", "", "internal"), "{line}");
    }
}

/// 刷新：取不到的说是哪一种；一分钟以内不再取。
#[test]
fn a_refresh_says_how_it_failed_and_waits_a_minute() {
    let fake = serve(|_, _| says("好"));
    let more: String = ["a", "b", "c", "d", "f", "g", "h"].iter().map(|id| format!("[providers.{id}]\nbase_url = \"http://{id}\"\n")).collect::<String>() + "[providers.e]\nbase_url = \"http://e\"\nkey = { env = \"NOT_SET\" }\n";
    let mut e = begin("acp-ven-again", &fake, &more);
    let late = "mi: 无法获取模型列表：操作超时";
    for (id, play, data, said) in [
        ("a", "echo 'mi: 无法获取模型列表：密钥无效：HTTP 401: 不对😀' >&2; CODE=2".to_owned(), r#"{"reason":"http","status":401}"#, "HTTP 401: 不对😀"),
        ("b", format!("echo '{late}' >&2; CODE=2"), r#"{"reason":"timeout"}"#, "操作超时"),
        ("c", "echo 'mi: 无法获取模型列表：无法解析域名 c' >&2; CODE=5".into(), r#"{"reason":"network"}"#, "无法解析域名 c"),
        ("d", "kill -9 $$".into(), r#"{"reason":"network"}"#, "意外退出"),
    ] {
        plays(&e.dir, &play);
        let line = e.get(REFRESH, &format!("{{\"id\":\"{id}\"}}"));
        assert_eq!((code(&line), at(&line, &["error", "data"])), ("-32050", data), "{line}");
        assert!(at(&line, &["error", "message"]).contains(said), "{line}");
        // 一分钟以内的照存下的回。
        let line = e.get(REFRESH, &format!("{{\"id\":\"{id}\"}}"));
        assert_eq!((at(&line, &["result", "id"]), at(&line, &["result", "modelsError"])), (&*quoted(id), "null"), "{line}");
    }
    // 英文界面里，系统的话照原样；这个数是 `ETIMEDOUT`。
    let n = if cfg!(target_os = "macos") { 60 } else if cfg!(target_arch = "mips64") { 145 } else { 110 };
    let late = std::io::Error::from_raw_os_error(n).to_string().replace(&format!(" (os error {n})"), "");
    e.get("_litemiyu/settings/set", r#"{"key":"ui.language","value":"en"}"#);
    for (id, said, want) in [("g", "Connection refused".into(), "network"), ("h", late, "timeout")] {
        plays(&e.dir, &format!("echo 'mi: cannot get the model list: {said}' >&2; CODE=2"));
        let line = e.get(REFRESH, &format!("{{\"id\":\"{id}\"}}"));
        assert_eq!(at(&line, &["error", "data", "reason"]), quoted(want), "{line}");
    }
    e.get("_litemiyu/settings/set", r#"{"key":"ui.language","value":"zh"}"#);
    plays(&e.dir, PLAY);
    let was = e.seen().matches("--models").count();
    for _ in 0..2 {
        assert_eq!(at(model(at(&e.get(REFRESH, r#"{"id":"q"}"#), &["result"]), "m2"), &["window", "value"]), "32000");
    }
    assert_eq!(e.seen().matches("--models").count(), was + 1);
    // 别的程序刚取过的，也不再取。
    std::fs::write(e.facts("f"), "刚取的\n").unwrap();
    assert_eq!(at(&e.get(REFRESH, r#"{"id":"f"}"#), &["result", "models", "0", "id"]), "\"刚取的\"");
    assert_eq!(e.seen().matches("--models").count(), was + 1);
    for method in [REFRESH, TEST] {
        assert_eq!(no(&e.get(method, r#"{"id":"e"}"#)), ("-32602", "id", "need_key"));
    }
}

/// 测试连接：没有点名模型的取一次列表，点了名的说一句；连不上不算出错。
#[test]
fn a_test_tells_whether_the_provider_answers() {
    let fake = serve(|_, _| says("好"));
    let mut e = begin("acp-ven-test", &fake, "");
    let line = e.get(TEST, r#"{"id":"q","model":null}"#);
    assert_eq!((at(&line, &["result", "ok"]), at(&line, &["result", "model"])), ("true", "\"m1😀\""), "{line}");
    assert!(at(&line, &["result", "detail"]).contains("中转😀"), "{line}");
    let line = e.get(TEST, r#"{"id":"q","model":"组织/m🚀"}"#);
    assert_eq!((at(&line, &["result", "ok"]), at(&line, &["result", "model"])), ("true", "\"组织/m🚀\""), "{line}");
    assert!(e.seen().contains("ask --bare --ephemeral Hi --model q/组织/m🚀"), "{}", e.seen());
    plays(&e.dir, "echo 'mi: HTTP 402: 没有钱😀' >&2; CODE=1");
    for params in [r#"{"id":"q"}"#, r#"{"id":"q","model":"m2"}"#] {
        let line = e.get(TEST, params);
        assert_eq!(at(&line, &["result", "ok"]), "false", "{line}");
        assert!(at(&line, &["result", "detail"]).contains("HTTP 402: 没有钱😀"), "{line}");
    }
}

/// 上网的时候别的照常：说得了话，改得了配置；叫停的当场答，那个进程和它起的都没有了；叫停以后再来的照样去取。
#[test]
fn a_slow_fetch_holds_nothing_up_and_can_be_stopped() {
    let fake = serve(|_, _| says("好"));
    let mut e = begin("acp-ven-slow", &fake, "");
    let id = e.open();
    plays(&e.dir, "sleep 1000 & echo $! > ../../../kid; wait");
    let n = e.ask(REFRESH, r#"{"id":"q"}"#);
    let pid = e.pid();
    // 先有文件，后有字。
    wait("它起的", || std::fs::read_to_string(e.dir.join("kid")).is_ok_and(|s| s.ends_with('\n')));
    let kid = std::fs::read_to_string(e.dir.join("kid")).unwrap().trim().to_owned();
    let say = e.say(&id, "嗨");
    assert_eq!(stops(&e.until(say).1), "\"end_turn\"");
    assert_eq!(at(&e.get(NEW, r#"{"provider":"q","model":"慢🐢"}"#), &["result", "id"]), "\"q\"");
    assert!(alive(&pid) && alive(&kid));
    // 不认得的编号什么都不停。
    e.send("{\"jsonrpc\":\"2.0\",\"method\":\"$/cancel_request\",\"params\":{\"requestId\":12345}}\n".as_bytes());
    e.get(LIST, "{}");
    assert!(alive(&pid));
    e.send(format!("{{\"jsonrpc\":\"2.0\",\"method\":\"$/cancel_request\",\"params\":{{\"requestId\":{n}}}}}\n").as_bytes());
    let line = e.until(n).1;
    assert_eq!((code(&line), at(&line, &["error", "data"])), ("-32800", ""), "{line}");
    wait("那几个进程结束", || !alive(&pid) && !alive(&kid));
    // 两句一起跑，先完的先答；停一句，另一句不受影响。
    plays(&e.dir, &["[ \"$2\" = p ] && while [ ! -f $D/go ] && [ $((i += 1)) -lt 6000 ]; do sleep 0.01; done\n", PLAY].concat());
    let slow = e.ask(REFRESH, r#"{"id":"p"}"#);
    e.pid();
    assert_eq!(at(&e.get(REFRESH, r#"{"id":"q"}"#), &["result", "modelsError"]), "null");
    // 正在取的时候删掉了的，取来的不留。
    e.get(REMOVE, r#"{"id":"p"}"#);
    std::fs::write(e.dir.join("go"), "").unwrap();
    assert_eq!(no(&e.until(slow).1), ("-32602", "id", "unknown_provider"));
    assert!(!e.facts("p").exists());
}

/// 列表换了新的，开着的会话当场能选；配置一个字都没有变。
#[test]
fn open_sessions_get_the_new_models() {
    let fake = serve(|_, _| says("好"));
    let mut e = begin("acp-ven-told", &fake, "");
    let id = e.open();
    let was = e.holds("config.toml");
    assert_eq!(at(&e.get(REFRESH, r#"{"id":"q"}"#), &["result", "id"]), "\"q\"");
    while !e.aside("config_option_update").contains("\"q/m1😀\"") {}
    let line = e.get("session/set_config_option", &format!("{{\"sessionId\":{id},\"configId\":\"model\",\"value\":\"q/m1😀\"}}"));
    assert!(at(&line, &["result", "configOptions"]).contains("\"q/m1😀\""), "{line}");
    assert_eq!(e.holds("config.toml"), was);
}

/// 五个值，照先后；空的是 `null`。
fn five(v: [&str; 5], shared: &str) -> String {
    let v = v.map(|v| if v.is_empty() { "null".into() } else { quoted(v) });
    format!("{{\"chat\":{},\"vision\":{},\"flagship\":{},\"normal\":{},\"lite\":{},\"shared\":[{shared}]}}", v[0], v[1], v[2], v[3], v[4])
}

/// 模型分级：三档填模型，默认的两个也收一档，哪种语言写的都行；都照一起改完的样子查，有一个不收的一个都不写。中英文各一遍。
#[test]
fn the_tiers_are_read_set_and_cleared() {
    let fake = serve(|_, _| says("好"));
    let more = "[providers.\"@a\"]\nbase_url = \"http://a\"\n[providers.\"@a\".models.\"@轻量\"]\nadded = true\n[providers.\"@a\".models.'x/“引\"号”😀']\nadded = true\n";
    let odd = "@a/x/“引\"号”😀";
    for lang in ["zh", "en"] {
        let mut e = begin("acp-ven-tiers", &fake, more);
        let start = e.holds("config.toml").replace("chat = \"p/m\"\n", "# 默认的😀\n  chat = \"p/m\"   # 平常用\n以后的 = 1\n") + &format!("[ui]\nlanguage = \"{lang}\"\n");
        std::fs::write(e.conf("config.toml"), &start).unwrap();
        e.get(REFRESH, r#"{"id":"q"}"#);
        let set = |e: &mut Editor, params: &str| at(&e.get(USUAL, params), &["result"]).to_owned();
        assert_eq!(set(&mut e, "{}"), five(["p/m", "", "", "", ""], ""));
        assert_eq!(e.holds("config.toml"), start);
        // 填一档，同一句里就用上它；模型的编号里有斜杠、`@`、引号、中文。
        assert_eq!(set(&mut e, r#"{"chat":"@轻量","lite":"q/m2","normal":"@a/@轻量"}"#), five(["@lite", "", "", "@a/@轻量", "q/m2"], ""));
        assert_eq!(set(&mut e, &format!("{{\"flagship\":{},\"vision\":\"@旗舰\"}}", quoted(odd))), five(["@lite", "@flagship", odd, "@a/@轻量", "q/m2"], ""));
        let line = e.get(LIST, "{}");
        assert_eq!(["chat", "vision", "flagship", "normal", "lite", "shared"].map(|k| at(&line, &["result", k])), ["\"@lite\"", "\"@flagship\"", &quoted(odd), "\"@a/@轻量\"", "\"q/m2\"", "[]"], "{line}");
        assert_eq!(set(&mut e, r#"{"vision":"@flagship","chat":"@normal","flagship":"q/m1😀"}"#), five(["@normal", "@flagship", "q/m1😀", "@a/@轻量", "q/m2"], ""));
        // 只动了这几行：注释、认不得的、别的几组都还在。
        let now = e.holds("config.toml");
        assert!(now.contains("# 默认的😀\n  chat = \"@normal\"   # 平常用\n以后的 = 1\n"), "{now}");
        assert_eq!(now.lines().filter(|l| !["vision", "flagship", "normal", "lite"].iter().any(|k| l.starts_with(k))).collect::<Vec<_>>().join("\n").replace("@normal", "p/m"), start.trim_end());
        // 清掉一档：指着它的不动，同配置程序；没有填的一档选不了，别的也不写。
        assert_eq!(set(&mut e, r#"{"normal":null,"lite":null}"#), five(["@normal", "@flagship", "q/m1😀", "", ""], ""));
        let was = e.holds("config.toml");
        let [named, unset, tier, blind] = match lang {
            "zh" => ["应为列表中的模型", "@普通 未设置模型", "应为具体的模型，不能填写另一档", "@轻量 的模型不支持图像"],
            _ => ["must be a model in the list", "No model is set for @normal", "must be a specific model, not another tier", "The model of @lite does not support images"],
        };
        for (params, field, reason, said) in [
            (r#"{"flagship":"q/m2","chat":"@normal"}"#, "chat", "tier_unset", unset),
            (r#"{"vision":"@普通"}"#, "vision", "tier_unset", unset),
            (r#"{"normal":null,"chat":"@normal"}"#, "chat", "tier_unset", unset),
            (r#"{"normal":"@lite"}"#, "normal", "bad_value", tier),
            (r#"{"lite":"@轻量","chat":"q/m2"}"#, "lite", "bad_value", tier),
            (r#"{"lite":"q/m2","vision":"@lite"}"#, "vision", "bad_value", blind),
            (r#"{"chat":"q/m2","lite":"q/没有的"}"#, "lite", "bad_value", named),
            (r#"{"chat":"@旗舰 "}"#, "chat", "bad_value", named),
            (r#"{"chat":"@Flagship"}"#, "chat", "bad_value", named),
            (r#"{"chat":"＠flagship"}"#, "chat", "bad_value", named),
            (r#"{"chat":"flagship"}"#, "chat", "bad_value", named),
            (r#"{"lite":"没有的/m2"}"#, "lite", "bad_value", named),
        ] {
            let line = e.get(USUAL, params);
            assert_eq!((no(&line), at(&line, &["error", "message"])), (("-32602", field, reason), &*quoted(said)), "{params}");
            assert_eq!(e.holds("config.toml"), was, "{params}");
        }
        assert_eq!(no(&e.get(USUAL, r#"{"lite":3}"#)), ("-32602", "lite", "bad_value"));
        // 一档里手写着另一档、不成样子的，不算填了；手写的中文名照样认。
        std::fs::write(e.conf("config.toml"), was.replace("flagship = \"q/m1😀\"", "flagship = \"@lite\"\nlite = \"q/m1😀\"").replace("\"@normal\"", "\"@轻量\"")).unwrap();
        assert_eq!(set(&mut e, "{}"), five(["@lite", "@flagship", "", "", "q/m1😀"], ""));
        // 删掉模型、供应商：指着它的几档一起清掉，写成一档的留着。
        assert_eq!(set(&mut e, r#"{"normal":"@a/@轻量","flagship":"q/m1😀"}"#), five(["@lite", "@flagship", "q/m1😀", "@a/@轻量", "q/m1😀"], ""));
        assert_eq!(at(&e.get(DROP, r#"{"provider":"@a","model":"@轻量"}"#), &["result", "cleared"]), r#"["models.normal"]"#);
        assert_eq!(at(&e.get(REMOVE, r#"{"id":"q"}"#), &["result", "cleared"]), r#"["models.flagship","models.lite"]"#);
        assert_eq!(set(&mut e, "{}"), five(["@lite", "@flagship", "", "", ""], ""));
    }
}

/// 几个程序共用的配置：配置程序自己找到的那一份（`~/.config/yujian`）也算，说得出来源；设了 `MI_AGENT_HOME` 的不看它。
#[test]
fn what_is_shared_is_left_out_with_a_home_of_its_own() {
    let fake = serve(|_, _| says("好"));
    for own in [false, true] {
        let e = begin("acp-ven-shared", &fake, "");
        let dir = e.dir.clone();
        drop(e);
        std::fs::create_dir_all(dir.join(".config/yujian")).unwrap();
        std::fs::write(dir.join(".config/yujian/config.toml"), "[providers.z]\nbase_url = \"http://z\"\n[providers.z.models.m]\nadded = true\n[models]\nchat = \"z/m\"\nlite = \"z/m\"\n").unwrap();
        std::fs::rename(dir.join("home"), dir.join(".mi-agent")).unwrap();
        configurator(&dir, if own { "export MI_AGENT_HOME=$HOME/.mi-agent" } else { "unset MI_AGENT_HOME XDG_CONFIG_HOME" });
        let mut e = Editor::again(&dir);
        let line = e.get(LIST, "{}");
        let got = ["chat", "lite", "shared"].map(|k| at(&line, &["result", k]).to_owned());
        assert_eq!(got, if own { ["\"p/m\"", "null", "[]"] } else { ["\"p/m\"", "\"z/m\"", "[\"lite\"]"] }, "{line}");
        assert_eq!(at(&e.get(USUAL, r#"{"chat":null}"#), &["result"]), if own { five([""; 5], "") } else { five(["z/m", "", "", "", "z/m"], "\"chat\",\"lite\"") });
    }
}

/// 开着的会话用着一档：从接口换掉它填的模型，当场报给应用，下一句就发给新的。
#[test]
fn an_open_session_follows_its_tier() {
    let fake = serve(|_, _| says("好"));
    let mut e = begin("acp-ven-tier-live", &fake, "[providers.p.models.m]\nadded = true\n[providers.p.models.\"新的😀\"]\nadded = true\n");
    e.get(USUAL, r#"{"lite":"p/m","chat":"@lite"}"#);
    let id = e.open();
    let n = e.say(&id, "嗨");
    e.until(n);
    let asked = |fake: &Fake| fake.texts().iter().rev().find_map(|b| Some(at(b, &["model"]).to_owned()).filter(|m| !m.is_empty())).unwrap();
    assert_eq!(asked(&fake), "\"m\"");
    e.side.borrow_mut().clear();
    e.get(USUAL, r#"{"lite":"p/新的😀"}"#);
    while !e.aside("config_option_update").contains("\"description\":\"p/新的😀\"") {}
    let n = e.say(&id, "再来");
    e.until(n);
    assert_eq!(asked(&fake), "\"新的😀\"");
    // 清掉了的：下一句说清楚，不改用别的。
    e.get(USUAL, r#"{"lite":null}"#);
    let line = e.get("session/prompt", &format!("{{\"sessionId\":{id},\"prompt\":[{}]}}", text("还在吗")));
    assert!(at(&line, &["error", "message"]).contains("@轻量 未设置模型"), "{line}");
}

/// 应用走了，正在取的也结束掉。
#[test]
fn nothing_is_left_running_when_the_client_goes() {
    let fake = serve(|_, _| says("好"));
    let mut e = begin("acp-ven-left", &fake, "");
    plays(&e.dir, "exec sleep 1000");
    e.ask(REFRESH, r#"{"id":"q"}"#);
    let pid = e.pid();
    e.ask(CATALOG, "{}");
    let other = e.pid();
    drop(e.to.take());
    assert_eq!(e.left(), Some(0));
    wait("那两个进程结束", || !alive(&pid) && !alive(&other));
}

/// 起不来的说为什么，后面的照常。
#[test]
fn one_that_cannot_start_is_an_answer_too() {
    let fake = serve(|_, _| says("好"));
    let mut e = begin("acp-ven-none", &fake, "");
    std::fs::remove_file(e.dir.join("self")).unwrap();
    let line = e.get(REFRESH, r#"{"id":"q"}"#);
    assert_eq!((code(&line), at(&line, &["error", "data", "reason"])), ("-32050", "\"network\""), "{line}");
    assert_eq!(at(&e.get(CATALOG, "{}"), &["result", "available"]), "false");
}

/// 列表写坏了，里面的密钥不当成一家供应商列出来；编号带斜杠的，删的时候不碰外面的文件。
#[test]
fn a_broken_or_odd_provider_leaks_and_deletes_nothing() {
    let fake = serve(|_, _| says("好"));
    let mut e = begin("acp-ven-odd", &fake, "[providers.\"../../甲\"]\nbase_url = \"http://h/v1\"\n");
    let outside = e.dir.join("home/甲.tsv");
    std::fs::create_dir_all(e.facts("q").parent().unwrap()).unwrap();
    for slow in [false, true] {
        std::fs::write(&outside, "外面的").unwrap();
        // 一次直接删，一次是正在取的时候删。
        if slow {
            plays(&e.dir, "while [ ! -f $D/go ] && [ $((i += 1)) -lt 6000 ]; do sleep 0.01; done; exit 0");
            std::fs::write(e.conf("config.toml"), format!("{}[providers.\"../../甲\"]\nbase_url = \"http://h/v1\"\n", e.holds("config.toml"))).unwrap();
            let n = e.ask(REFRESH, r#"{"id":"../../甲"}"#);
            e.pid();
            assert_eq!(at(&e.get(REMOVE, r#"{"id":"../../甲"}"#), &["result"]), "{}");
            std::fs::write(e.dir.join("go"), "").unwrap();
            assert_eq!(no(&e.until(n).1), ("-32602", "id", "unknown_provider"));
        } else {
            assert_eq!(at(&e.get(REMOVE, r#"{"id":"../../甲"}"#), &["result"]), "{}");
        }
        assert_eq!(std::fs::read_to_string(&outside).unwrap(), "外面的");
    }
    for bad in ["  X-Token: KEY=,", "  \"X-Token: KEY\" = 1,", "KEY = 1"] {
        let text = format!("[providers]\na.base_url = \"http://h/v1\"\na.headers = [\n{}\n]\n", bad.replace("KEY", KEY));
        std::fs::write(e.conf("config.toml"), text).unwrap();
        let line = e.get(LIST, "{}");
        assert!(at(&line, &["result", "providers", "0", "id"]) == "\"a\"" && !line.contains(KEY), "{line}");
    }
}

/// 密钥只进不出：几种请求都问一遍，成的、不成的；回答、标准错误、另起的那几份的命令行和环境里都没有。
#[test]
fn a_key_only_goes_in() {
    let fake = serve(|_, _| says("好"));
    let more = format!("[providers.r]\nbase_url = \"http://r\"\nkey = \"{KEY}in-the-config\"\nheaders = [\"X: {KEY}in-a-header\"]\n");
    let mut e = begin("acp-ven-secret", &fake, &more);
    // 直接写在配置里的用不了，当成没有。
    let mut all = e.get(LIST, "{}");
    assert_eq!(at(one(&all, "r"), &["key"]), "\"missing\"", "{all}");
    for (method, params) in [
        (CATALOG, "{}".into()),
        (ADD, format!("{{\"catalog\":\"fakevendor\",\"key\":\"{KEY}1\"}}")), (ADD, format!("{{\"catalog\":\"没有的\",\"key\":\"{KEY}2\"}}")), (ADD, format!("{{\"catalog\":\"oddone\",\"key\":\"{KEY}3\"}}")),
        (ADD, format!("{{\"custom\":{{\"id\":\"y\",\"baseUrl\":\"http://y\",\"driver\":\"openai-chat\",\"key\":\"{KEY}4\"}}}}")),
        (ADD, format!("{{\"custom\":{{\"id\":\"z\",\"baseUrl\":\"http://z\",\"driver\":\"openai-chat\",\"key\":\"{KEY}5 两段\"}}}}")),
        (ADD, format!("{{\"custom\":{{\"id\":\"z\",\"baseUrl\":\"http://z\",\"driver\":\"openai-chat\",\"keyEnv\":\"{KEY}6\"}}}}")),
        (UPDATE, format!("{{\"id\":\"q\",\"key\":\"{KEY}7\"}}")), (UPDATE, format!("{{\"id\":\"q\",\"driver\":\"x\",\"key\":\"{KEY}8\"}}")),
        (REFRESH, "{\"id\":\"q\"}".into()), (TEST, "{\"id\":\"q\"}".into()), (TEST, "{\"id\":\"q\",\"model\":\"m2\"}".into()), (NEW, "{\"provider\":\"q\",\"model\":\"x\"}".into()),
        (REMOVE, "{\"id\":\"q\",\"forgetKey\":true}".into()), (LIST, "{}".into()),
    ] {
        all.push_str(&e.get(method, &params));
    }
    let seen = e.seen();
    assert!(seen.matches("--models").count() >= 4 && seen.contains("--vendors oddone") && seen.contains("MI_AGENT_HOME="), "{seen}");
    all.push_str(&e.told());
    assert!(!all.contains(KEY) && !seen.contains(KEY), "{all}\n{seen}");
    assert!(e.holds("secrets.toml").contains(&(KEY.to_owned() + "4")));
}
