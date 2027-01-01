use super::*;
use crate::base::fsx::test_dir;
use crate::base::opt::Bad;
use crate::core::body::{Body, Plan};
use crate::core::log::Log;
use crate::net::http::BodySource;

/// 配置目录里的几个文件：`config.toml`、`secrets.toml`、模型资料（`编号` 那一家的）。
fn conf(name: &str, config: &str, secrets: &str, (id, rows): (&str, &str)) -> Conf {
    let dir = test_dir(name);
    std::fs::write(dir.join("config.toml"), config).unwrap();
    std::fs::write(dir.join("secrets.toml"), secrets).unwrap();
    if !id.is_empty() {
        std::fs::create_dir_all(dir.join("cache/models")).unwrap();
        std::fs::write(dir.join("cache/models").join([id, ".tsv"].concat()), rows).unwrap();
    }
    Conf::at(&dir)
}

/// 除了程序名以外的头，会话编号是 `S`。
fn headers(r: &Route) -> Vec<String> {
    let all = r.headers("S", (0, 0)).unwrap();
    let mut lines = all.lines().map(String::from);
    assert_eq!(lines.next().unwrap(), ["User-Agent: ", word(word::AGENT)].concat());
    lines.collect()
}

const FLASH: &str = "deepseek-flash\topenai-chat\thttps://opencode.ai/other/v1\t1000000\t384000\tr\toff low high \n";

#[test]
fn a_known_provider_needs_only_a_key_and_the_catalog_fills_in_the_model() {
    let text = "[providers.opencode-go]\nkey = { secret = \"go\" }\n[models]\nchat = \"opencode-go/deepseek-flash\"";
    let c = conf("route-known", text, "other = \"sk-别家的\"\ngo = \"sk-abcdefgh\" # 尾注\n", ("opencode-go", &["deepseek\t别的\n", FLASH].concat()));
    let r = &c.route;
    assert_eq!((c.bad.len(), r.lack().as_str(), r.model.as_str(), r.id(), r.name()), (0, "", "opencode-go/deepseek-flash", "opencode-go", "deepseek-flash"));
    assert_eq!(r.url, "https://opencode.ai/other/v1", "地址照这个模型的资料");
    assert_eq!(headers(r), ["x-opencode-session: S", "Authorization: Bearer sk-abcdefgh"]);
    assert_eq!((r.window, r.max_tokens(), r.sees(), r.always(), r.effort.as_str(), r.want), (1_000_000, 0, false, true, "", false));
    // 还没有资料：照出厂的地址说话，强度不发，要去取。
    let c = conf("route-known", text, "go = \"sk-abcdefgh\"", ("", ""));
    let r = &c.route;
    assert_eq!((r.lack().as_str(), r.url.as_str(), r.window, r.effort.as_str(), r.listed, r.want), ("", "https://opencode.ai/inference/go/openai/v1", 0, "", true, true));
    // 有资料，里面没有这个模型：不再去取。
    let c = conf("route-known", text, "go = \"sk-abcdefgh\"", ("opencode-go", "deepseek-flash-2\topenai-chat\n"));
    assert_eq!((c.route.lack().as_str(), c.route.window, c.route.want), ("", 0, false));
    // 不许联网取目录的，说话的时候不去取。自己填的一家没有取过的，还问它自己。
    let off = |model: &str| conf("route-known", &format!("models.chat = \"{model}\"\nproviders.mine.base_url = \"https://m/v1\"\n[models.catalog]\nupdate = false\nurl = \"https://models.dev/api.json\"\nevery = \"24h\""), "", ("", "")).route.want;
    assert_eq!((off("opencode-go/m"), off("mine/m")), (false, true));
    // 断电以后剩下的空文件、没有写完的一行，当成没有取过。以前的版本只存了名字的，没有在整份目录里找过的，再取。
    for left in ["", "deepseek-fl", "\0\0\0", "deepseek-flash\n", "deepseek-flash\t\t\t1000\t0\t?\tlow \n"] {
        assert!(conf("route-known", text, "go = \"sk-abcdefgh\"", ("opencode-go", left)).route.want, "{left:?}");
    }
}

/// 自己填的一家也去取资料：窗口、看不看得了图、强度、价格照取来的，接口和地址只照人写的。
#[test]
fn a_provider_of_ones_own_gets_the_facts_but_keeps_its_address() {
    let text = |more: &str| ["effort = \"high\"\nmodels.chat = \"relay/go/m😀\"\n[providers.relay]\nbase_url = \"http://h/v1\"\nkey = { secret = \"k\" }\n", more].concat();
    let open = |more: &str, row: &str| conf("route-own", &text(more), "k = \"sk-abcdefgh\"", (if row.is_empty() { "" } else { "relay" }, row)).route;
    let r = open("", "");
    assert_eq!((r.want, r.listed, r.lack().as_str(), r.window, r.effort.as_str()), (true, false, "", 0, "high"), "没有取过的去取，不拦着说话");
    let r = open("", "go/m😀\n");
    assert_eq!((r.want, r.window, r.effort.as_str()), (true, 0, "high"), "以前只存了名字");
    let r = open("", "go/m😀\t\t\t1000000\t384000\tir\tlow max \t0 0 150000 600000 3000 \n");
    assert_eq!((r.want, r.window, r.sees(), r.always(), r.levels(), r.effort.as_str(), r.prices.len()), (false, 1_000_000, true, true, "low max ", "", 1));
    assert_eq!((r.url.as_str(), r.driver, headers(&r)), ("http://h/v1", None, vec!["Authorization: Bearer sk-abcdefgh".to_owned()]));
    // 找过了还是不知道有哪几档的，人写的照发；不知道看不看得了图的，当成看得了。写了资料的照人写的。
    let r = open("", "go/m😀\t\t\t9\t0\tu\t?\n");
    assert_eq!((r.want, r.window, r.sees(), r.levels(), r.effort.as_str()), (false, 9, true, "", "high"));
    let r = open("[providers.relay.models.\"go/m😀\"]\nwindow = 5\ninputs = [\"image\"]\nreasoning = [\"high\"]\nprice.input = 1", "go/m😀\t\t\t9\t0\t\t\t0 0 1 2  \n");
    assert_eq!((r.window, r.sees(), r.levels(), r.effort.as_str(), r.prices.len()), (5, true, "high ", "high", 1));
}

#[test]
fn the_catalog_cannot_send_the_key_to_another_host() {
    let url = |id: &str, url: &str| {
        let text = ["[providers.", id, "]\nkey = { secret = \"k\" }\n[models]\nchat = \"", id, "/m\""].concat();
        conf("route-reach", &text, "k = \"sk-abcdefgh\"", (id, &["m\topenai-responses\t", url, "\t9\t0\t\t\n"].concat())).route
    };
    // 内置的：同一台主机上的别的路径照目录，接口也照目录；不加密的、别的主机、别的端口都用内置的地址。
    for ok in ["https://opencode.ai/other/v1", "HTTPS://OpenCode.AI:443/x"] {
        assert_eq!(url("opencode-go", ok).url, ok);
    }
    for bad in ["http://opencode.ai/v1", "http://opencode.ai:443/v1", "https://opencode.ai:8443/v1", "https://opencode.ai.h/v1", "https://api.opencode.ai/v1", "http://127.0.0.1/v1", "https://a@opencode.ai/v1", "opencode.ai", ""] {
        let r = url("opencode-go", bad);
        assert_eq!((r.url.as_str(), r.driver, r.window), ("https://opencode.ai/inference/go/openai/v1", Some(1), 9), "{bad:?}");
    }
    // 只有目录知道在哪里的：加密的、本机的。别的当成没有地址，要人自己写。
    for ok in ["https://h/v1", "http://127.0.0.1:1234/v1", "http://localhost:8080/v1", "http://[::1]:1/v1"] {
        assert_eq!(url("p", ok).url, ok);
    }
    for bad in ["http://h/v1", "http://localhost.h/v1", "http://127.0.0.1.h/v1", "http://127.h/v1", "http://192.168.1.2/v1", "${BASE}/v1"] {
        assert_eq!(url("p", bad).lack(), "no base_url in config.toml for provider p", "{bad:?}");
    }
}

#[test]
fn what_is_written_by_hand_covers_the_catalog_and_the_catalog_what_is_built_in() {
    let text = r#"
[models]
chat = "opencode-go/org/模型:27b.x😀"

[providers.opencode-go]
name = "名字"
base_url = "http://h:1/v1"
driver = "openai-chat"
key = { secret = "go" }
headers = [
  "X-OpenCode-Session: {session_digest}-{session}",  # 同名的换掉，不分大小写
  "X-Two: a: {secret:two}",
]
[providers.opencode-go.models."org/模型:27b.x😀"]
window = 128000
max_output = 32000
inputs = ["text", "image"]
reasoning = ["low", "max"]
effort = "max"
added = true
[providers.opencode-go.models.org]
window = 5
[providers.other]
key.env = "TESTHOST_没有"
always_reasoning = 是
"#;
    let row = "org/模型:27b.x😀\topenai-responses\thttps://b/v1\t9\t9\t\tlow \n";
    let c = conf("route-over", text, "go = 'g1'\ntwo = \"t 2\"", ("opencode-go", row));
    let r = &c.route;
    assert_eq!((r.lack().as_str(), r.url.as_str(), r.name()), ("", "http://h:1/v1", "org/模型:27b.x😀"));
    assert_eq!(headers(r), ["Authorization: Bearer g1", "X-OpenCode-Session: S-S", "X-Two: a: t 2"]);
    assert_eq!((r.window, r.max_output, r.sees(), r.effort.as_str()), (128_000, 32_000, true, "max"));
    // 别的一家写错了的也说，只是不用它。
    let say = |line, key: &str, why| Bad { line, key: key.into(), why };
    assert_eq!(c.bad, [say(24, "providers.other.key.env", Why::Say(SAY_KEY)), say(25, "providers.other.always_reasoning", Why::Value(Kind::Flag))]);
    // 接口是照目录走到的，也带着会话的两个头；只问有哪些模型的不带。
    let two = "session-id: S\r\nthread-id: S\r\n";
    let c = conf("route-over", "models.chat = \"opencode/m\"", "", ("opencode", "m\topenai-responses\t\t\t\t\t\t\n"));
    assert_eq!(headers(&c.route), ["x-opencode-session: S", "session-id: S", "thread-id: S"]);
    for (model, want) in [("openai/m", true), ("openai/", false), ("meta/m", true), ("deepseek/m", false), ("anthropic/m", false)] {
        assert_eq!(Route::open(&c, "", model, "").headers("S", (0, 0)).unwrap().ends_with(two), want, "{model}");
    }
    // 报给对方的程序名，`request.user_agent` 换得掉，这一家自己的头又盖过它。
    let c = conf("route-over", "[request]\nuser_agent = \"mine/1\"\n[models]\nchat = \"opencode/m\"", "", ("", ""));
    assert_eq!(c.route.headers("S", (0, 0)).as_deref(), Some("User-Agent: mine/1\r\nx-opencode-session: S\r\n"));
    let c = conf("route-over", "[request]\nuser_agent = \"mine/1\"\n[models]\nchat = \"p/m\"\n[providers.p]\nheaders = [\"user-agent: p/2\"]", "", ("", ""));
    assert_eq!(c.route.headers("S", (0, 0)).as_deref(), Some("user-agent: p/2\r\n"));
    // 看不了图也能写。
    let c = conf("route-over", "providers.p.base_url = \"http://h/v1\"\nmodels.chat = \"p/m\"\nproviders.p.models.m.inputs = [\"text\"]", "", ("p", "m\t\t\t\t\ti\t\n"));
    assert!(c.route.image.get() == Image::No && !c.route.listed && c.bad.is_empty(), "自己写了地址的，目录里没有它");
    // 写错了的不算，照目录里的。
    let c = conf("route-over", "models.chat = \"p/m\"\nproviders.p.models.m.inputs = \"image\"", "", ("p", "m\t\t\t\t\ti\t\n"));
    assert_eq!((c.route.sees(), &c.bad[0].why), (true, &Why::Say(SAY_LIST)));
}

/// 一家写着对应目录里的哪一家：地址、接口、请求头、规矩都照那一家，自己写了的照自己写的；密钥、编号还是自己的。
#[test]
fn a_provider_can_be_another_account_of_one_in_the_catalog() {
    let text = |twin: &str, more: &str| format!("models.chat = \"我的/m\"\n[providers.我的]\ncatalog = \"{twin}\"\nkey.secret = \"k\"\n{more}");
    let get = |twin, more: &str, row| conf("route-twin", &text(twin, more), "k = \"sk-1\"", ("我的", row)).route;
    let r = get("deepseek", "", "m\topenai-responses\thttps://api.deepseek.com/v2\t1000\t9\t\tlow \n");
    assert_eq!((r.lack().as_str(), r.id(), r.url.as_str(), r.always(), r.max_tokens(), r.window), ("", "我的", "https://api.deepseek.com", true, 9, 1000));
    assert_eq!(headers(&r), ["Authorization: Bearer sk-1"]);
    let r = get("opencode-go", "", "m\tanthropic\thttps://opencode.ai/a/v1\t0\t0\t\t\n");
    assert_eq!((r.url.as_str(), headers(&r)), ("https://opencode.ai/a/v1", ["x-opencode-session: S", "x-api-key: sk-1", "anthropic-version: 2023-06-01"].map(String::from).to_vec()));
    // 自己写了地址的中转站，还没有资料：要去取。那一家的规矩跟着来，新的一版接口不跟。
    let r = get("deepseek", "base_url = \"http://h/v1\"\n", "别的\n");
    assert_eq!((r.url.as_str(), r.always(), r.listed), ("http://h/v1", true, true));
    assert!(!get("deepseek", "base_url = \"http://h/v1\"\nalways_reasoning = false\n", "").always());
    assert!(conf("route-twin", &text("moonshotai", "base_url = \"http://h/v1\"\n"), "", ("", "")).route.want);
    let r = get("moonshotai", "base_url = \"http://h/v1\"\n", "m\topenai-chat\thttps://api.moonshot.ai/v1\t0\t0\t\toff on \n");
    assert_eq!((r.url.as_str(), r.habits & (TYPED | KEYED)), ("http://h/v1", TYPED | KEYED));
    let r = get("anthropic", "base_url = \"http://h/v1\"\n", "");
    assert_eq!(headers(&r), ["x-api-key: sk-1", "anthropic-version: 2023-06-01"]);
    // 目录里也没有的：地址要自己写。
    assert_eq!(get("没有这一家", "", "").lack(), "no base_url in config.toml for provider 我的");
    // 只有一个模型写了的，这一家还是自己填的：目录里没有它。
    let c = conf("route-twin", "models.chat = \"我的/m\"\n[providers.我的]\nbase_url = \"http://h/v1\"\nmodels.m.catalog = \"deepseek/x/y\"\n", "", ("", ""));
    assert_eq!((c.route.want, c.route.listed, c.bad.len()), (true, false, 0));
}

/// 引号、反斜杠写成转义的，发出去的是原来的字；解出换行来的，哪里都进不了请求头。
#[test]
fn escapes_are_undone_before_anything_is_sent_and_none_of_them_adds_a_header() {
    let text = |more: &str| ["models.chat = \"p/m\"\n[providers.p]\nbase_url = \"http://h/v1\"\n", more].concat();
    let c = conf("route-escapes", &text("key = { secret = \"go\" }\nheaders = [\"X-Two: \\\"a\\\\b\\\"\", 'X-Raw: C:\\q']"), "go = \"sk-\\\"引\\\"\"\ngo = \"sk-\\\"a\\\\b\\u0021\"", ("", ""));
    assert_eq!((c.bad.len(), c.route.lack().as_str(), headers(&c.route)), (0, "", vec!["Authorization: Bearer sk-\"a\\b!".into(), "X-Two: \"a\\b\"".into(), "X-Raw: C:\\q".into()]));
    // 整个列表又写在引号里的，里面不认的转义也不悄悄少一条。
    let c = conf("route-escapes", &text("headers = '[\"X-One: 1\", \"X-Two: 中\\q\"]'"), "", ("", ""));
    assert_eq!((&c.bad[0].why, headers(&c.route)), (&Why::Say(SAY_LIST), vec![]));
    // 密钥里解出换行的，和写错了一样用不了。
    for v in ["a\\nX-Key: b", "a\\r\\nX-Key: b", "a\\u000aX-Key: b"] {
        let c = conf("route-escapes", &text("key.secret = \"go\""), &["go = \"", v, "\""].concat(), ("", ""));
        assert_eq!((c.route.headers("S", (0, 0)), c.route.lack().contains("no valid key")), (None, true), "{v}");
        let c = conf("route-escapes", &text(&["headers = [\"X-One: 1\", \"X-Two: ", v, "\"]"].concat()), "", ("", ""));
        assert_eq!((&c.bad[0].why, headers(&c.route)), (&Why::Header(2), vec![]), "{v}");
        let c = conf("route-escapes", &["models.chat = \"p/m\"\nproviders.p.base_url = \"http://h/", v, "\""].concat(), "", ("", ""));
        assert_eq!((&c.bad[0].why, c.route.url.as_str()), (&Why::Ascii, ""), "{v}");
    }
}

/// 一次用了 1000 输入、100 输出要多少钱。
fn cost(r: &Route) -> (u64, [u8; 3]) {
    let c = price::charge(&r.prices, &super::super::log::Usage { input: 1000, output: 100, ..Default::default() }, 0);
    (c.n, c.unit)
}

/// 价格照配置，没有写的照模型资料；资料里没有、临时换了地址的没有价格。
#[test]
fn the_price_comes_from_the_config_then_the_catalog() {
    let text = |more: &str| format!("models.chat = \"p/m.1\"\nproviders.p.base_url = \"http://h/v1\"\n[providers.p.models.\"m.1\"]\n{more}\n[providers.p.models.m]\nprice.input = 9\n");
    let row = ("p", "m\topenai-chat\t\t0\t0\t\t\t0 0 9 9\nm.1\topenai-chat\t\t0\t0\t\tlow \t0 0 150000 600000 3000 \n");
    for (more, row, want) in [
        ("", row, (210_000_000, [0; 3])),
        ("price_multiplier = 0.5 # 半价", row, (105_000_000, [0; 3])),
        ("price.input = \"2\"\nprice.output = 8.0\nprice.currency = \"CNY\"", row, (2_800_000_000, *b"CNY")),
        ("price.input = 2", row, (0, [0; 3])),
        ("", ("p", "m.1\topenai-chat\t\t0\t0\t\tlow \n"), (0, [0; 3])),
        ("", ("p", "m.1\n"), (0, [0; 3])),
        ("", ("", ""), (0, [0; 3])),
        ("price.input = 1\nprice.output = 0", ("", ""), (1_000_000_000, [0; 3])),
    ] {
        let mut c = conf("route-price", &text(more), "", row);
        assert_eq!((cost(&c.route), c.bad.len()), (want, 0), "{more}");
        assert_eq!(c.route.levels(), if row.1.contains("low ") { "low " } else { "" });
        c.aim("http://192.0.2.1/v1", "p/m.1", "");
        assert_eq!(cost(&c.route), (0, [0; 3]));
    }
}

#[test]
fn deepseek_wants_thinking_on_every_reply_and_the_limit_written() {
    let text = |more: &str| format!("models.chat = \"deepseek/v4\"\n[providers.deepseek]\nkey.secret = \"d\"\n{more}");
    let row = ("deepseek", "v4\tanthropic\thttps://api.deepseek.com/anthropic\t1000000\t384000\t\toff high max \n");
    let r = conf("route-ds", &text(""), "d = \"x\"", row).route;
    assert_eq!((r.lack().as_str(), r.url.as_str(), r.always(), r.max_tokens(), r.window), ("", "https://api.deepseek.com", true, 384_000, 1_000_000), "只有一种接口的不照目录换");
    let r = conf("route-ds", &text("always_reasoning = false\nsend_max_output = false"), "d = \"x\"", row).route;
    assert_eq!((r.always(), r.max_tokens()), (false, 0));
    // 照主机名认：临时换的地址、自己起的编号也一样；写在配置里的照配置。
    for (url, want) in [
        ("https://api.deepseek.com", true),
        ("https://API.DeepSeek.com:443/v1/chat/completions?a=1", true),
        ("https://eu.api.deepseek.com/v1", true),
        ("https://myapi.deepseek.com", false),
        ("https://api.deepseek.com.example/v1", false),
        ("https://deepseek.com/v1", false),
        ("http://127.0.0.1:1/api.deepseek.com", false),
        ("http://d/v1", false),
    ] {
        let mut c = conf("route-host", "", "", ("", ""));
        c.aim(url, "m", "");
        assert_eq!((c.route.always(), c.route.habits & SEND_MAX != 0), (want, want), "{url}");
        let text = |more: &str| format!("models.chat = \"我的/m\"\nproviders.我的.base_url = \"{url}\"\nproviders.我的.models.m.max_output = 9\n{more}");
        let r = conf("route-host", &text(""), "", ("", "")).route;
        assert_eq!((r.always(), r.max_tokens()), (want, if want { 9 } else { 0 }), "{url}");
        let r = conf("route-host", &text("providers.我的.always_reasoning = false\nproviders.我的.send_max_output = true"), "", ("", "")).route;
        assert_eq!((r.always(), r.max_tokens()), (false, 9), "{url}");
    }
}

/// 过渡的话要写明的只有 Meta；中转给它的可以自己写上。别的两种接口没有这一格。
#[test]
fn commentary_is_marked_for_meta_and_whoever_says_so() {
    let mark = |model: &str, more: &str| conf("route-mark", &format!("models.chat = \"{model}\"\n{more}"), "", ("", "")).route.how().commentary;
    let relay = |driver: &str| mark("p/m", &format!("providers.p.base_url = \"http://h/v1\"\nproviders.p.mark_commentary = true\nproviders.p.driver = \"{driver}\""));
    assert!(mark("meta/muse-ember-1.1", "") && relay("openai-responses"));
    assert!(!mark("meta/muse-ember-1.1", "providers.meta.mark_commentary = false") && !mark("openai/gpt-6-luna", ""));
    let own = |url: &str| mark("p/m", &format!("providers.p.base_url = \"{url}\"\nproviders.p.driver = \"openai-responses\""));
    assert!(own("https://api.meta.ai/v1") && !own("https://api.meta.ai.example/v1"), "自己起的编号也照主机名认");
    assert!(!relay("openai-chat") && !relay("anthropic"));
}

/// Anthropic 的头：`key` 写的密钥放进 `x-api-key`，版本号总带着；`headers` 里自己写了的照自己写的。最大输出总要发。
#[test]
fn anthropic_takes_the_key_in_its_own_header() {
    let version = "anthropic-version: 2023-06-01";
    let given = |name: &str, more: &str| {
        let text = format!("models.chat = \"p/m\"\nproviders.p.base_url = \"http://h/v1\"\nproviders.p.driver = \"{name}\"\n{more}");
        conf("route-ant", &text, "k = \"sk-1\"", ("", "")).route
    };
    let key = "providers.p.key.secret = \"k\"\n";
    for (more, want) in [
        (String::new(), vec![version]),
        (key.into(), vec!["x-api-key: sk-1", version]),
        ([key, "providers.p.headers = [\"X-Api-Key: own-{secret:k}\", \"Anthropic-Version: 2099-01-01\"]"].concat(), vec!["X-Api-Key: own-sk-1", "Anthropic-Version: 2099-01-01"]),
        ([key, "providers.p.headers = [\"Anthropic-Version: 2099-01-01\", \"anthropic-beta: b\"]"].concat(), vec!["x-api-key: sk-1", "Anthropic-Version: 2099-01-01", "anthropic-beta: b"]),
        ("providers.p.headers = [\"authorization: Bearer {secret:k}\"]".into(), vec!["authorization: Bearer sk-1", version]),
    ] {
        let mut got = headers(&given("anthropic", &more));
        got.sort_unstable();
        let mut want: Vec<String> = want.into_iter().map(String::from).collect();
        want.sort_unstable();
        assert_eq!(got, want, "{more}");
    }
    // 官方的用新的一版；要发温度的、别家的用旧的；自己写了的照自己写的。
    for (url, more, want) in [
        ("https://api.anthropic.com/v1", "", "anthropic-version: 2026-10-21"),
        ("https://api.anthropic.com/v1", "providers.p.models.m.temperature = 0.5", version),
        ("https://api.anthropic.com/v1", "effort = \"high\"\nproviders.p.models.m.temperature = 0.5", "anthropic-version: 2026-10-21"),
        ("https://api.anthropic.com/v1", "providers.p.headers = [\"Anthropic-Version: 2099-01-01\"]", "Anthropic-Version: 2099-01-01"),
        ("https://anthropic.example.com/v1", "", version),
        ("https://api.minimax.io/anthropic/v1", "", version),
    ] {
        let text = format!("{more}\nmodels.chat = \"p/m\"\nproviders.p.base_url = \"{url}\"\nproviders.p.driver = \"anthropic\"\n");
        let r = conf("route-ant", &text, "", ("", "")).route;
        assert_eq!((headers(&r), r.temperature > 0), (vec![want.to_owned()], more.starts_with("providers.p.models")), "{url} {more}");
    }
    let chat = given("openai-chat", key);
    assert_eq!((headers(&chat), chat.max_tokens()), (vec!["Authorization: Bearer sk-1".to_owned()], 0));
    assert_eq!(given("anthropic", "").max_tokens(), 32000);
    assert_eq!(given("anthropic", "providers.p.models.m.max_output = 64000\nproviders.p.send_max_output = false").max_tokens(), 64000);
}

/// 还没有说过话的会话 `s` 的请求体。
fn body(r: &Route) -> String {
    let log = Log::nowhere().unwrap();
    let mut plan = Plan::new(&log, 0, None, r, r.max_tokens(), &"".into(), true, 0, None, "s", &mut [0; 64]);
    let (mut all, mut io) = (Vec::with_capacity(8192), [0; 8192]);
    assert!(!Body::new(&mut plan, &log).fill(&mut io, &mut all), "一次就给完");
    String::from_utf8(all).unwrap()
}

/// 开关思考各家写法不同，从资料、配置一直走到请求体的末尾。
#[test]
fn thinking_is_turned_on_and_off_the_way_the_provider_writes_it() {
    let chat = r#""stream_options":{"include_usage":true}"#;
    let reply = r#""store":false,"stream":true"#;
    let key = r#","prompt_cache_key":"s"}"#;
    let summary = r#","reasoning":{"summary":"auto"},"include":["reasoning.encrypted_content"]"#;
    for (url, driver, cells, effort, want) in [
        // 只有开关的。没有写的，目录说平常不思考才打开。
        ("https://api.moonshot.ai/v1", "openai-chat", "\toff on ", "", [chat, key]),
        ("https://api.moonshot.ai/v1", "openai-chat", "0\toff on ", "", [chat, r#","thinking":{"type":"enabled"},"prompt_cache_key":"s"}"#]),
        ("https://api.moonshot.ai/v1", "openai-chat", "1\toff on ", "", [chat, key]),
        ("https://api.moonshot.ai/v1", "openai-chat", "1\toff on ", "off", [chat, r#","thinking":{"type":"disabled"},"prompt_cache_key":"s"}"#]),
        ("https://api.moonshot.cn/v1", "openai-chat", "0\toff on ", "high", [chat, r#","thinking":{"type":"enabled"},"prompt_cache_key":"s"}"#]),
        ("https://api.kimi.com/coding/v1", "openai-chat", "2\tlow high max ", "max", [chat, r#","prompt_cache_key":"s","reasoning_effort":"max"}"#]),
        ("https://api.kimi.com/coding/v1", "openai-chat", "2\toff low high max ", "off", [chat, r#","reasoning_effort":"none","prompt_cache_key":"s"}"#]),
        // 智谱：会思考的，叫它留着以前几轮的思考；关掉的、不知道会不会思考的不写。
        ("https://api.z.ai/api/paas/v4", "openai-chat", "\toff on ", "", [chat, r#","thinking":{"clear_thinking":false}}"#]),
        ("https://api.z.ai/api/coding/paas/v4", "openai-chat", "\toff on ", "on", [chat, r#","thinking":{"type":"enabled","clear_thinking":false}}"#]),
        ("https://open.bigmodel.cn/api/paas/v4", "openai-chat", "\t", "", [chat, "}"]),
        ("https://api.z.ai/api/paas/v4", "openai-chat", "\toff high max ", "off", [chat, r#","thinking":{"type":"disabled"}}"#]),
        ("https://api.z.ai/api/paas/v4", "openai-chat", "\toff high max ", "max", [chat, r#","thinking":{"clear_thinking":false},"reasoning_effort":"max"}"#]),
        ("https://open.bigmodel.cn/api/paas/v4", "openai-chat", "\toff on ", "none", [chat, r#","thinking":{"type":"disabled"}}"#]),
        ("https://dashscope.aliyuncs.com/compatible-mode/v1", "openai-chat", "\toff on ", "off", [chat, r#","enable_thinking":false}"#]),
        ("https://dashscope-intl.aliyuncs.com/compatible-mode/v1", "openai-chat", "0\toff on ", "", [chat, r#","enable_thinking":true}"#]),
        ("https://openrouter.ai/api/v1", "openai-chat", "0\toff on ", "", [chat, r#","reasoning":{"enabled":true}}"#]),
        ("https://openrouter.ai/api/v1", "openai-chat", "\toff on ", "off", [chat, r#","reasoning_effort":"none"}"#]),
        ("https://h/v1", "openai-chat", "\toff low high max ", "off", [chat, r#","reasoning_effort":"none"}"#]),
        ("https://h/v1", "openai-chat", "0\toff on ", "", [chat, "}"]),
        ("https://h/v1", "openai-responses", "0\toff on ", "", [reply, &*[summary, key].concat()]),
        ("https://h/v1", "openai-responses", "\toff on ", "off", [reply, &*[r#","reasoning":{"effort":"none"}"#, key].concat()]),
        ("https://h/v1", "anthropic", "0\toff on ", "", [r#""stream":true"#, r#","thinking":{"type":"adaptive"},"max_tokens":32000}"#]),
        ("https://h/v1", "anthropic", "0\toff on ", "off", [r#""stream":true"#, r#","thinking":{"type":"disabled"},"max_tokens":32000}"#]),
        ("https://h/v1", "anthropic", "\toff on ", "", [r#""stream":true"#, r#","max_tokens":32000}"#]),
        // `off` 是照目录里的开关写的：知道怎么关的几家才有，走 Messages 的都知道。
        ("https://api.deepseek.com", "openai-chat", "s1\toff high max ", "off", [chat, r#","thinking":{"type":"disabled"}}"#]),
        ("https://api.deepseek.com", "openai-chat", "s1\toff high max ", "max", [chat, r#","reasoning_effort":"max"}"#]),
        ("https://dashscope.aliyuncs.com/compatible-mode/v1", "openai-chat", "s0\toff on ", "", [chat, r#","enable_thinking":true}"#]),
        ("https://DashScope.aliyuncs.com/compatible-mode/v1", "openai-chat", "s1\toff on ", "off", [chat, r#","enable_thinking":false}"#]),
        ("https://openrouter.ai/api/v1", "openai-chat", "s\toff low ", "off", [chat, r#","reasoning_effort":"none"}"#]),
        ("https://h/v1", "anthropic", "s\toff on ", "off", [r#""stream":true"#, r#","thinking":{"type":"disabled"},"max_tokens":32000}"#]),
        ("https://h/v1", "openai-chat", "s0\toff on ", "", [chat, "}"]),
        // 关不掉的不发。
        ("https://api.moonshot.ai/v1", "openai-chat", "2\tlow high max ", "off", [chat, key]),
        ("https://h/v1", "anthropic", "w\t", "off", [r#""stream":true"#, r#","max_tokens":32000}"#]),
    ] {
        let mut text = format!("models.chat = \"p/m\"\nproviders.p.base_url = \"{url}\"\n");
        for key in ["effort", "providers.p.models.m.effort"] {
            if !effort.is_empty() {
                text = format!("{key} = \"{effort}\"\n{text}");
            }
            let r = conf("route-switch", &text, "", ("p", &format!("m\t{driver}\t\t0\t0\t{cells}\n"))).route;
            let all = body(&r);
            if key == "effort" || effort != "high" {
                assert!(all.ends_with(&want.concat()), "{url} {driver} {cells:?} {key}={effort}: {all}");
            }
        }
    }
}

/// 人要关掉思考，照资料关不掉的，说一次；资料里没有说的、本来就不思考的不说。
#[test]
fn a_model_that_cannot_stop_thinking_says_so_once() {
    let text = |more: &str| format!("{more}models.chat = \"p/m\"\nproviders.p.base_url = \"http://h/v1\"\n");
    let own = "providers.p.models.m.effort = \"off\"\n";
    for (cells, more, picked, stuck) in [
        ("\tlow high ", "effort = \"off\"\n", "", true),
        ("\tlow high ", "effort = \"none\"\n", "", true),
        ("\tlow high ", own, "", true),
        ("\tlow high ", "", "off", true),
        ("w\t", own, "", true),
        // 会话里选的盖过配置里的；它没有这一档，照配置里的。
        ("\tlow high ", own, "low", false),
        ("\tlow high ", own, "max", true),
        ("\toff low ", own, "", false),
        ("\t", own, "", false),
        ("\tlow high ", "", "", false),
        ("\tlow high ", "effort = \"max\"\n", "", false),
    ] {
        let c = conf("route-stuck", &text(more), "", ("p", &format!("m\topenai-chat\t\t0\t0\t{cells}\n")));
        let r = c.open("p/m", picked);
        assert_eq!((r.still_thinks.take(), r.still_thinks.take(), is_off(&r.effort)), (stuck, false, cells.contains("off") || cells == "\t"), "{cells:?} {more} {picked}");
    }
    // 照目录里的开关写的 `off`，官方文档写明了怎么关的几家留着。
    for host in ["api.deepseek.com", "api.moonshot.ai", "api.moonshot.cn", "api.z.ai", "open.bigmodel.cn", "DashScope-intl.aliyuncs.com", "openrouter.ai"] {
        for (cells, levels) in [("s\toff low ", "off low "), ("s0\toff on ", "off on ")] {
            let text = format!("models.chat = \"p/m\"\nproviders.p.base_url = \"https://{host}/v1\"\n");
            assert_eq!(conf("route-switch-off", &text, "", ("p", &format!("m\topenai-chat\t\t0\t0\t{cells}\n"))).route.levels(), levels, "{host}");
        }
    }
    // 不知道这一家怎么关的去掉；人给这个模型写了关掉的留着，照 OpenAI 的写法发。顶层的管所有的模型，不算。
    let open = |cells: &str, more: &str, picked: &str| conf("route-switch-off", &text(more), "", ("p", &format!("m\topenai-chat\t\t0\t0\t{cells}\n"))).open("p/m", picked);
    for (cells, levels) in [("s\toff low high ", "low high "), ("rs2\toff low high ", "low high "), ("s\toff on ", "")] {
        for (more, picked) in [(own, ""), (own, "off"), ("providers.p.models.m.effort = \"none\"\n", "")] {
            let r = open(cells, more, picked);
            assert_eq!((r.still_thinks.take(), r.levels()), (false, cells.split('\t').nth(1).unwrap()), "{cells:?} {more} {picked}");
            assert!(body(&r).ends_with(",\"reasoning_effort\":\"none\"}"), "{}", body(&r));
        }
        for (more, picked, stuck) in [("effort = \"off\"\n", "", true), ("", "off", true), ("", "", false)] {
            let r = open(cells, more, picked);
            let usual = if cells.contains('2') { "high" } else { "" };
            assert_eq!((r.still_thinks.take(), r.effort.as_str(), r.levels(), r.usual()), (stuck, "", levels, usual), "{cells:?} {more} {picked}");
        }
        // 自己写了有哪几档的，照写的。
        let r = open(cells, "effort = \"off\"\nproviders.p.models.m.reasoning = [\"off\", \"max\"]\n", "");
        assert_eq!((r.still_thinks.take(), r.effort.as_str(), r.levels()), (false, "off", "off max "), "{cells:?}");
    }
    let r = conf("route-stuck", &text(own), "", ("p", "m\n")).route;
    assert_eq!((r.still_thinks.take(), r.effort.as_str()), (false, "off"), "不知道有哪几档的照发");
}

/// OpenRouter 的 Claude 走 Messages，密钥照旧写在 `Authorization` 里；别的模型、写了接口的不变。每个请求都带会话编号。
#[test]
fn claude_on_openrouter_goes_through_messages() {
    let row = |m: &str| format!("{m}\topenai-chat\thttps://openrouter.ai/api/v1\t0\t0\t\toff low medium \n");
    let own = "providers.openrouter.driver = \"openai-chat\"\n";
    for (model, more, rows, want) in [
        ("anthropic/claude-opus-5-5", "", true, Api::Anthropic),
        ("~anthropic/claude-haiku-latest", "", true, Api::Anthropic),
        ("anthropic/claude-opus-5-5", "", false, Api::Anthropic),
        ("anthropic/claude-opus-5-5", own, true, Api::Chat),
        ("qwen/qwen3.8-flash", "", true, Api::Chat),
        ("not-anthropic/m", "", false, Api::Chat),
    ] {
        let text = format!("models.chat = \"openrouter/{model}\"\nproviders.openrouter.key.secret = \"k\"\n{more}");
        let row = if rows { row(model) } else { String::new() };
        let r = conf("route-router", &text, "k = \"sk-1\"", (if rows { "openrouter" } else { "" }, &row)).route;
        assert!(r.api() == want, "{model} {more}");
        let mut all = headers(&r);
        assert!(all.contains(&"x-session-id: S".into()), "{all:?}");
        all.retain(|h| !h.starts_with("x-session-id") && !h.starts_with("anthropic-version"));
        assert_eq!((r.url.as_str(), all), ("https://openrouter.ai/api/v1", vec!["Authorization: Bearer sk-1".to_owned()]), "{model}");
    }
    // 自己起的编号、临时换的地址也一样；别家的 `anthropic/` 不算。
    for (url, want) in [("https://openrouter.ai/api/v1", Api::Anthropic), ("https://h/v1", Api::Chat)] {
        let mut c = conf("route-router", &format!("models.chat = \"我的/anthropic/m\"\nproviders.我的.base_url = \"{url}\""), "", ("", ""));
        assert!(c.route.api() == want, "{url}");
        c.aim(url, "anthropic/m", "");
        assert!(c.route.api() == want, "{url}");
    }
}

/// OpenDesign 只写密钥就能用，目录里没有它：接口照模型的名字，写了 `driver` 的照写的。同一家的第二个、自己起的编号也一样，别家的不算。
#[test]
fn opendesign_picks_the_interface_by_the_name_of_the_model() {
    let url = "https://amr-link.open-design.ai/v1";
    let key = |id: &str| format!("providers.{id}.key.secret = \"k\"\n");
    let twin = [key("two"), "providers.two.catalog = \"opendesign\"\n".into()].concat();
    let own = |at: &str| [key("我的"), format!("providers.我的.base_url = \"{at}\"\n")].concat();
    let forced = [key("opendesign"), "providers.opendesign.driver = \"openai-chat\"\n".into()].concat();
    for (id, more, at) in [("opendesign", key("opendesign"), url), ("two", twin, url), ("我的", own(url), url), ("opendesign", forced.clone(), url), ("我的", own("https://notopen-design.ai/v1"), "https://notopen-design.ai/v1")] {
        for (model, want) in [("claude-opus-5.6", Api::Anthropic), ("gpt-6.3-astra", Api::Responses), ("deepseek-v4.1-flash", Api::Chat), ("glm-5.4", Api::Chat), ("", Api::Chat)] {
            let r = conf("route-od", &format!("models.chat = \"{id}/{model}\"\n{more}"), "k = \"sk-1\"", ("", "")).route;
            let want = if more == forced || at != url { Api::Chat } else { want };
            assert!(r.api() == want && r.url == at && !r.listed, "{id} {model} {more}");
            let sent = headers(&r);
            assert!(sent.contains(&if want == Api::Anthropic { "x-api-key: sk-1" } else { "Authorization: Bearer sk-1" }.to_owned()), "{sent:?}");
        }
    }
}

/// 临时换地址时写明了接口的照写的走，不照模型的名字改；没有写的才照名字。
#[test]
fn an_interface_given_for_one_run_is_kept() {
    for (url, model, named) in [
        ("https://amr-link.open-design.ai/v1", "claude-opus-5.6", Api::Anthropic),
        ("https://amr-link.open-design.ai/v1", "gpt-6.3-astra", Api::Responses),
        ("https://openrouter.ai/api/v1", "anthropic/claude-opus-5.6", Api::Anthropic),
    ] {
        for (given, want) in [(None, named), (Some(0), Api::Chat), (Some(1), Api::Responses), (Some(2), Api::Anthropic)] {
            let mut c = conf("route-given", "", "", ("", ""));
            c.api = given;
            c.aim(url, model, "");
            assert!(c.route.api() == want, "{url} {model} {given:?}");
        }
    }
}

/// 目录里没有、只有供应商写明接口的模型：走那种接口，别的都当不知道，写了强度的照发。
#[test]
fn a_model_with_only_an_interface_is_otherwise_unknown() {
    let text = "models.chat = \"commandcode/claude-opus-5-6\"\nproviders.commandcode.key.secret = \"k\"\neffort = \"high\"";
    let r = conf("route-ways", text, "k = \"sk-1\"", ("commandcode", "claude-opus-5-6\tanthropic\t\t0\t0\tu\t?\nm\t\t\t0\t0\tu\t?\n")).route;
    assert_eq!((r.api() == Api::Anthropic, r.url.as_str(), r.effort.as_str(), r.window, r.max_tokens()), (true, "https://api.commandcode.ai/provider/v1", "high", 0, 32_000));
    let c = conf("route-ways", &text.replace("effort = \"high\"", ""), "k = \"sk-1\"", ("commandcode", "claude-opus-5-6\tanthropic\t\t0\t0\tu\t?\n"));
    assert_eq!((c.route.effort.as_str(), c.route.levels.is_none(), c.route.want), ("", true, false));
}

/// 目录里写着三档强度的 Opus 4.5，从资料一直走到请求：不带它不认的 `adaptive`。
#[test]
fn an_older_claude_is_not_sent_a_thinking_setting_it_rejects() {
    for (model, thinks) in [("claude-opus-4-5", false), ("claude-opus-4-6", true)] {
        let row = format!("{model}\tanthropic\thttps://h/v1\t200000\t64000\ti\tlow medium high \n");
        let text = format!("models.chat = \"anthropic/{model}\"\nproviders.anthropic.key.secret = \"k\"");
        let all = body(&conf("route-old", &text, "k = \"sk-1\"", ("anthropic", &row)).route);
        assert_eq!((all.contains(r#""output_config":{"effort":"medium"},"max_tokens":64000}"#), all.contains("adaptive")), (true, thinks), "{all}");
    }
}

/// 发哪一档：资料里的几档（`None` 是没有资料）、顶层写的、这个模型写的。
#[test]
fn the_effort_sent_is_one_the_model_takes() {
    for (levels, top, own, sent) in [
        // 都没有写：资料里有 `medium` 才发。
        (Some("low medium high "), "", "", "medium"),
        (Some("low high "), "", "", ""),
        (Some(""), "", "", ""),
        (None, "", "", ""),
        // 顶层写的：资料里没有的不发，不知道的照发。
        (Some("off low high "), "high", "", "high"),
        (Some("off low high "), "off", "", "off"),
        (Some("low medium "), "xhigh", "", ""),
        (Some("low medium "), "med", "", ""),
        (Some(""), "high", "", ""),
        (None, "自己的一档", "", "自己的一档"),
        // 这个模型自己写的照发。
        (Some("low medium "), "low", "max", "max"),
        (Some(""), "", "high", "high"),
        // `on` 是不发，用对方的默认值。
        (Some("low medium "), "on", "", ""),
        (Some("low medium "), "low", "on", ""),
        (None, "on", "", ""),
        // 只有开关的。
        (Some("off on "), "", "", ""),
        (Some("off on "), "on", "", "on"),
        (Some("off on "), "", "on", "on"),
        (Some("off low "), "none", "", "off"),
        (None, "none", "", "off"),
    ] {
        let mut text = String::from("models.chat = \"p/m\"\nproviders.p.base_url = \"http://h/v1\"\n");
        for (key, v) in [("effort", top), ("providers.p.models.m.effort", own)] {
            if !v.is_empty() {
                text += &format!("{key} = \"{v}\"\n");
            }
        }
        let row = levels.map_or("m\n".into(), |l| format!("m\topenai-chat\t\t0\t0\t\t{l}\n"));
        let c = conf("route-effort", &text, "", ("p", &row));
        assert_eq!((c.route.effort.as_str(), c.bad.len()), (sent, 0), "{levels:?} {top} {own}");
    }
}

/// 会话原来就用着的那一档（`=` 后面的）：顶层的、这个模型写的都不看，关掉思考的也是；原来没有指定的还是不指定。现在没有那一档了的，照配置。前面写着人选的
/// 哪一档，这个模型有它就用它。
#[test]
fn the_config_does_not_replace_the_effort_a_session_was_using() {
    for (levels, held, sent) in [
        (Some("off low high "), "=off", "off"),
        (Some("off low high "), "=low", "low"),
        (Some("off low high "), "=", ""),
        (Some("off on "), "=", ""),
        (Some("off low high "), "=max", "high"),
        (Some("low high "), "=off", "high"),
        (None, "=off", "off"),
        (None, "=自己的一档", "自己的一档"),
        (Some("off low high "), "medium=low", "low"),
        (Some("off low high "), "medium=", ""),
        (Some("off low high "), "medium=max", "high"),
        (Some("off low medium high "), "medium=low", "medium"),
        (Some("off low high "), "off=low", "off"),
        (None, "medium=low", "low"),
    ] {
        let text = "effort = \"low\"\nmodels.chat = \"p/m\"\nproviders.p.base_url = \"http://h/v1\"\nproviders.p.models.m.effort = \"high\"\n";
        let row = levels.map_or("m\n".into(), |l| format!("m\topenai-chat\t\t0\t0\t\t{l}\n"));
        let r = conf("route-held", text, "", ("p", &row)).open("p/m", held);
        assert_eq!((r.effort.as_str(), r.still_thinks.take()), (sent, false), "{levels:?} {held}");
        // 人要关掉、关不掉的，照样说。
        let r = conf("route-held", text, "", ("p", "m\topenai-chat\t\t0\t0\t\tlow high \n")).open("p/m", "off=low");
        assert_eq!((r.effort.as_str(), r.still_thinks.take()), ("low", true));
    }
}

/// 温度：没有写的、资料里写着不收的不发；Anthropic 大于 1 的、开着思考的也不发。
#[test]
fn a_temperature_is_only_sent_where_it_is_taken() {
    for (marks, driver, effort, set, sent) in [
        ("", "", "", "", 0),
        ("", "", "high", "0", 1),
        ("ir", "", "high", "2.0", 2_000_001),
        ("rt", "", "", "0.5", 0),
        ("t", "", "", "", 0),
        ("", "openai-responses", "high", "1.5", 1_500_001),
        ("", "anthropic", "off", "1", 1_000_001),
        ("", "anthropic", "off", "1.1", 0),
        ("", "anthropic", "high", "0.5", 0),
        ("", "anthropic", "on", "0.5", 0),
    ] {
        let mut text = String::from("models.chat = \"p/m\"\nproviders.p.base_url = \"http://h/v1\"\n");
        for (key, v) in [("driver", driver), ("models.m.effort", effort), ("models.m.temperature", set)] {
            if !v.is_empty() {
                text += &format!("providers.p.{key} = {}\n", if key.ends_with("temperature") { v.into() } else { format!("\"{v}\"") });
            }
        }
        let c = conf("route-warm", &text, "", ("p", &format!("m\topenai-chat\t\t0\t0\t{marks}\toff high \n")));
        assert_eq!((c.route.temperature, c.bad.len()), (sent, 0), "{marks} {driver} {effort} {set}");
    }
}

#[test]
fn a_header_that_cannot_be_sent_is_refused_without_its_value() {
    let ok = r#"["A: 1", "b-C_1: {session} {env:PATH}", "D:", "e: x:y", " F :{model}{context_window}{max_output}"]"#;
    let set = |v: &str| Route::default().set(true, "p.headers", v);
    assert_eq!(set(ok), Ok(()));
    for bad in [
        "没有冒号", ": 没有名字", "A B: 1", "名字: 1", "A: 值😀", "A: a\tb", "A: a\rX: b", "A: \u{7f}",
        "Host: h", "content-LENGTH: 1", "Transfer-Encoding: chunked", "Connection: x", "Content-Type: x", "Accept: x",
        "A B : 1", "Host: {models}",
        // 从这里起是占位写错了。
        "A: {models}", "A: {model:}", "A: {secret:}", "A: {secret:a b}", "A: {env:A=B}", "A: {secret:a", "A: {}", "A: {session", "A: {SESSION}", "A: {session} {\"a\":1}",
    ] {
        let list = format!("[\"X: 1\", '{bad}', \"也不对\"]");
        let why = if bad.starts_with("A: ") && bad.contains('{') { Why::Mark(2) } else { Why::Header(2) };
        assert_eq!(set(&list), Err(why), "{bad}");
        let mut r = Route::default();
        r.set(false, ".headers", "['A: 1']").unwrap();
        assert!(r.set(false, ".headers", &list).is_err() && r.headers("S", (0, 0)).as_deref() == Some("A: 1\r\n"), "有一条不对的，整项不算");
    }
    // 整项不算的，里面写着的环境变量也不交给命令。
    let mut r = Route::default();
    assert_eq!(r.set(true, "p.headers", r#"["没有冒号", "A: {oops}", "B: {env:MY_KEY}"]"#), Err(Why::Header(1)));
    assert_eq!(r.hidden, " =MY_KEY");
    for (key, v, why) in [
        ("p.headers", "\"X: 1\"", Why::Say(SAY_LIST)),
        ("p.headers", "", Why::Say(SAY_LIST)),
        ("p.models.m.inputs", "text", Why::Say(SAY_LIST)),
        ("p.models.m.reasoning", "high", Why::Say(SAY_LIST)),
        ("p.driver", "openai", Why::Say(SAY_DRIVER)),
        // 密钥直接写在这里的：说该怎么写，不照用。
        ("p.key", "sk-0123456789", Why::Say(SAY_KEY)),
        ("p.key.secret", "", Why::Say(SAY_KEY)),
        ("p.key.secret", "a b", Why::Say(SAY_KEY)),
        ("p.key.file", "a", Why::Unknown),
        ("p.models.m.window", "1m", Why::Value(Kind::Num(0, 100_000_000))),
        ("p.models.m.temperature", "2.1", Why::Say(SAY_TEMPERATURE)),
        ("p.models.m.catalog", "deepseek", Why::Say(SAY_TWIN)),
        ("p.models.m.catalog", "deepseek/", Why::Say(SAY_TWIN)),
        ("p.models.m.temperature", "-0.5", Why::Say(SAY_TEMPERATURE)),
        ("p.models.m.temperature", "热😀", Why::Say(SAY_TEMPERATURE)),
        ("p.models.m", "1", Why::Unknown),
        ("p.models", "1", Why::Unknown),
        ("p.models.m.price", "1", Why::Unknown),
        ("p.models.m.price.input", "一元😀", Why::Say(SAY_RATE)),
        ("p.models.m.price.currency", "rmb", Why::Say(SAY_UNIT)),
        ("p.models.m.price_multiplier", "1001", Why::Say(SAY_TIMES)),
        ("p.models.m.price.reasoning", "1", Why::Unknown),
        ("p.base_url.x", "1", Why::Unknown),
        ("p", "1", Why::Unknown),
        ("p.temperature", "1", Why::Unknown),
    ] {
        assert_eq!(Route::default().set(true, key, v), Err(why), "{key} = {v}");
    }
}

#[test]
fn what_is_missing_is_said_without_naming_the_key() {
    let p = "providers.p.base_url = \"http://h/v1\"\n";
    for (text, secrets, lack) in [
        ("", "", "no model is set; in config.toml, set models.chat"),
        ("models.chat = \"没有斜杠😀\"", "", "the model must be <provider id>/<model>"),
        ("models.chat = \"p/m\"", "", "no base_url in config.toml for provider p"),
        (&[p, "models.chat = \"p/m\""].concat(), "", ""),
        (&[p, "models.chat = \"p/m\"\nproviders.p.key.secret = \"sk-0123456789abc\""].concat(), "别的 = \"x\"", "no valid key in secrets.toml or the environment for provider p"),
        (&[p, "models.chat = \"p/m\"\nproviders.p.key.secret = \"a\""].concat(), "a = \"  \"", "no valid key in secrets.toml or the environment for provider p"),
        (&[p, "models.chat = \"p/m\"\nproviders.p.key.secret = \"a\""].concat(), "a.旧的 = \"x\"\n[a]\nb = \"y\"", "no valid key in secrets.toml or the environment for provider p"),
        // 密钥里有不能写进请求头的字：不发，也不把后面的当成另一条头。
        (&[p, "models.chat = \"p/m\"\nproviders.p.key.secret = \"a\""].concat(), "a = \"sk-中文😀\"", "no valid key in secrets.toml or the environment for provider p"),
        (&[p, "models.chat = \"p/m\"\nproviders.p.key.secret = \"a\""].concat(), "a = \"b\rX-Evil: 1\"", "no valid key in secrets.toml or the environment for provider p"),
        (&[p, "models.chat = \"p/m\"\nproviders.p.key.env = \"TESTHOST_NOT_THERE\""].concat(), "", "no valid key in environment variable TESTHOST_NOT_THERE"),
        ("models.chat = \"anthropic/claude\"\nproviders.anthropic.key.env = \"TESTHOST_NOT_THERE\"", "", "no valid key in environment variable TESTHOST_NOT_THERE"),
        (&[p, "models.chat = \"p/m\"\nproviders.p.headers = [\"A: b\", \"X-K: {env:TESTHOST_NOT_THERE}\", \"B: c\"]"].concat(), "", "no valid key in environment variable TESTHOST_NOT_THERE"),
        // 密钥误填在变量名的位置：不写出来。
        (&[p, "models.chat = \"p/m\"\nproviders.p.key.env = \"sk-live-0123456789abcdef\""].concat(), "", "no valid key in secrets.toml or the environment for provider p"),
        (&[p, "models.chat = \"p/m\"\nproviders.p.key.env = \"gsk_0123456789abcdef\""].concat(), "", "no valid key in secrets.toml or the environment for provider p"),
        // 出厂认识的几家，走 Responses、Anthropic Messages。
        ("models.chat = \"openai/gpt\"", "", ""),
        ("models.chat = \"anthropic/claude\"", "", ""),
    ] {
        assert_eq!(conf("route-lack", text, secrets, ("", "")).route.lack(), lack, "{text}");
    }
    // 环境变量里的密钥：哪一家写着的都不交给命令。
    let c = conf("route-lack", &[p, "models.chat = \"p/m\"\nproviders.p.key.env = \"PATH\"\ntool.hidden_env = \"ID\"\nproviders.q.headers = [\"A: {env:OTHER_1} {env:X}\"]"].concat(), "", ("", ""));
    assert_eq!((c.route.lack().as_str(), c.hidden_env.as_str(), c.bad.len()), ("", "ID =PATH =OTHER_1 =X", 0));
    assert_eq!(headers(&c.route), [["Authorization: Bearer ", std::env::var("PATH").unwrap().trim()].concat()]);
}

#[test]
fn the_provider_is_shown_by_its_id_and_only_without_one_by_the_host() {
    let r = conf("route-via", "models.chat = \"p/m/x😀\"\nproviders.p.base_url = \"http://h:1/v1\"\nproviders.p.name = \"显示名\"", "", ("", "")).route;
    assert_eq!((r.name(), r.via()), ("m/x😀", "p"));
    let r = Route::to("http://192.0.2.1:80/v1".into(), "p/m/x😀", "", "");
    assert_eq!((r.name(), r.via()), ("p/m/x😀", "192.0.2.1"));
    // 临时用的密钥写不进请求头：没有供应商，写主机名。
    let r = Route { locked: true, ..r };
    assert_eq!((r.lack().as_str(), r.headers("S", (0, 0))), ("no valid key in secrets.toml or the environment for provider 192.0.2.1", None));
}

/// 应急模式给了地址的，配置里的几家、它们的密钥都不管，模型的名字原样发。没有给的照配置找，没有取过模型资料的不去取，当场说缺什么。
#[test]
fn a_provider_given_on_the_side_never_gets_the_key_in_the_config() {
    let text = "models.chat = \"p/m\"\n[providers.p]\nbase_url = \"http://h/v1\"\nkey = { secret = \"a\" }";
    let mut c = conf("route-aim", text, "a = \"sk-0123456789\"", ("", ""));
    // 换的地址用说好的那一种接口，配置里那一家自己写的不管；密钥照样不发过去。
    for (api, want) in [(None, Api::Chat), (Some(0), Api::Chat), (Some(1), Api::Responses), (Some(2), Api::Anthropic)] {
        c.api = api;
        c.aim("http://192.0.2.1/v1", "p/m", "");
        assert!(c.route.api() == want, "{api:?}");
        assert_eq!((&*c.route.url, c.route.headers.contains("sk-")), ("http://192.0.2.1/v1", false), "{:?}", c.route.headers);
    }
    c.api = None;
    c.aim("http://192.0.2.1/v1", "p/别的模型😀", "");
    let r = &c.route;
    assert_eq!((r.name(), r.via(), r.url.as_str(), r.want, r.lack().as_str()), ("p/别的模型😀", "192.0.2.1", "http://192.0.2.1/v1", false, ""));
    assert_eq!(headers(r), [""; 0]);
    // 人在 `/model` 里打的名字也发到那里去；别的名字还是配置里的那一家，用它自己的密钥。
    c.lent.push_str("另一个😀\np/m\n@cf/厂/m\n");
    for (model, url, key) in [("p/别的模型😀", "http://192.0.2.1/v1", None), ("另一个😀", "http://192.0.2.1/v1", None), ("@cf/厂/m", "http://192.0.2.1/v1", None), ("p/m", "http://192.0.2.1/v1", None), ("p/另一个😀", "http://h/v1", Some("Authorization: Bearer sk-0123456789"))] {
        let r = c.open(model, "");
        assert_eq!((r.url.as_str(), headers(&r).first().map(String::as_str)), (url, key), "{model}");
    }
    let mut c = Conf::at(c.dir.as_ref().unwrap());
    // 目录里可能有、还没有取过的一家：平常等取来再说，应急模式当场说缺什么。
    assert!(c.open("groq/m", "").want);
    c.aim("", "p/别的模型😀", "");
    let r = &c.route;
    assert_eq!((r.name(), r.via(), r.url.as_str(), r.want, r.lack().as_str()), ("别的模型😀", "p", "http://h/v1", false, ""));
    assert_eq!(headers(r), ["Authorization: Bearer sk-0123456789"]);
    c.aim("", "groq/m", "");
    assert_eq!((c.route.want, c.route.lack().as_str()), (false, "no base_url in config.toml for provider groq"));
}

/// 主机是 opencode.ai 的都带会话的编号，不论这一家叫什么、地址从哪来：没有它的请求，对方一概退回来。自己写了的照自己写的，别的主机不带。
#[test]
fn every_request_to_opencode_says_which_session_it_is() {
    let at = |url: &str, more: &str| conf("route-oc", &format!("models.chat = \"我的/m\"\n[providers.我的]\nbase_url = \"{url}\"\n{more}"), "", ("", "")).route;
    let ours = ["x-opencode-session: S".to_owned()];
    for url in ["https://opencode.ai/zen/go/v1", "https://opencode.ai/inference/go/openai/v1", "https://OpenCode.AI:443/zen/v1", "https://eu.opencode.ai/v1"] {
        assert_eq!(headers(&at(url, "")), ours, "{url}");
        let (mut c, long) = (conf("route-oc", "", "", ("", "")), "长".repeat(9));
        c.aim(url, &long, "");
        assert_eq!(headers(&c.route), ours, "临时换的地址 {url}");
    }
    for url in ["https://xopencode.ai/v1", "https://opencode.ai.example.com/v1", "https://example.com/opencode.ai/v1", "http://h/v1"] {
        assert!(headers(&at(url, "")).is_empty(), "{url}");
    }
    for own in ["x-opencode-session: 1-{session}", "X-OpenCode-Session: 1-{session}"] {
        assert_eq!(headers(&at("https://opencode.ai/zen/go/v1", &format!("headers = [\"A: b\", \"{own}\"]"))), ["A: b", &own.replace("{session}", "S")]);
    }
    // 两个接口另外带的头都还在，只多这一条。
    let r = at("https://opencode.ai/zen/go/v1", "driver = \"openai-responses\"");
    assert_eq!(headers(&r), ["x-opencode-session: S", "session-id: S", "thread-id: S"]);
}

#[test]
fn every_key_that_was_sent_is_wiped_from_what_comes_back() {
    let text = "models.chat = \"p/m\"\n[providers.p]\nbase_url = \"http://h/v1\"\nkey = { secret = \"a\" }\nheaders = [\"X: {secret:b} {secret:c}\"]";
    let r = conf("route-hide", text, "a = \"sk-0123456789\"\nb = \"token-二\"\nc = \"ok\"", ("", "")).route;
    assert_eq!(r.lack(), "no valid key in secrets.toml or the environment for provider p", "不能写进请求头的不发");
    let r = conf("route-hide", text, "a = \"sk-0123456789\"\nb = \"token-abcdef\"\nc = \"short\"\nd = \"别家的-12345678\"", ("", "")).route;
    let mut why = String::from("X: token-abcdef short，Bearer sk-0123456789😀 sk-0123…");
    r.hide(&mut why);
    assert_eq!(why, "X: *** short，Bearer ***😀 sk-0123…");
}

/// `docs/配置.md` 里选供应商和模型的几段例子，照抄就能用。
#[test]
fn the_examples_in_the_docs_can_be_copied() {
    let docs = include_str!("../../../docs/配置.md");
    let ours = docs.split_once("## 选择供应商和模型\n").and_then(|d| d.1.split_once("\n## 配置项\n")).unwrap().0;
    let blocks: Vec<&str> = ours.split("\n```toml\n").skip(1).map(|b| b.split("```").next().unwrap()).collect();
    let [one, secret, sight, tiers, relay, heads, model, price] = blocks[..] else { panic!("{} 段", blocks.len()) };
    let r = conf("route-docs", one, &secret.replace("你的密钥", "0123456789"), ("", "")).route;
    assert_eq!((r.lack().as_str(), headers(&r)), ("", vec!["x-opencode-session: S".into(), "Authorization: Bearer sk-0123456789".into()]));
    let c = conf("route-docs", sight, "", ("", ""));
    assert_eq!((c.bad.len(), c.sight.as_str()), (0, "供应商编号/模型"));
    let (c, mut all) = (conf("route-docs", tiers, "", ("", "")), 0);
    tier::filled(&c, &mut |name, _| {
        all += 1;
        let zh = tier::name(all, 0);
        assert!(ours.contains(&["| `", zh, "`、`@", name, "` | `models.", name, "` |"].concat()), "{name}");
    });
    assert_eq!((c.bad.len(), all), (0, tier::COUNT));
    let c = conf("route-docs", &[relay, model, price].concat(), "relay = \"a\"\nrelay-token = \"b\"", ("", ""));
    assert_eq!((c.bad.len(), c.route.lack().as_str(), headers(&c.route)), (0, "", vec!["Authorization: Bearer a".into(), "X-Relay-Token: b".into()]));
    assert_eq!((c.route.window, c.route.sees(), c.route.effort.as_str(), c.route.listed), (128_000, true, "high", false));
    assert_eq!(cost(&c.route), (2_800_000_000, *b"CNY"));
    let c = conf("route-docs", &[heads, "[models]\nchat = \"relay/qwen3.8:27b\"\n", model].concat(), "relay = \"a\"\nrelay-token = \"b\"", ("", ""));
    let want = ["Authorization: Bearer a", "X-Relay-Token: b", "X-Session: S", "X-Model: qwen3.8:27b", "X-Context-Window: 128000"];
    assert_eq!((c.bad.len(), headers(&c.route)), (0, want.map(String::from).to_vec()), "资料里没有写最大输出，那一条不发");
    // 内置的几家、一家的几项，表里都写了，也没有多写。
    let named = |text: &str| text.lines().filter_map(|l| Some(l.strip_prefix("| `")?.split_once('`')?.0.to_owned())).collect::<Vec<_>>();
    let known: Vec<_> = KNOWN.lines().filter_map(|l| Some(l.strip_prefix("[providers.")?.strip_suffix(']')?.to_owned())).collect();
    let table = |from: &str, to: &str| named(ours.split_once(from).unwrap().1.split_once(to).unwrap().0);
    assert_eq!(table("### 供应商\n", "没有收录的供应商"), known);
    let sorted = |mut v: Vec<String>| (v.sort(), v).1;
    let items: Vec<_> = ITEMS.lines().filter(|l| !l.starts_with("key.")).map(String::from).collect();
    assert_eq!(sorted(table("里可以写下面几项", "### 密钥\n")), sorted(items));
    assert_eq!(sorted(named(ours.split_once("### 模型的资料\n").unwrap().1)), sorted(OF_MODEL.lines().map(String::from).collect()));
}

#[test]
fn a_row_is_found_wherever_it_lies_in_the_file() {
    let path = test_dir("route-row").join("p.tsv");
    let all: Vec<String> = (0..400).map(|i| format!("模型{i}\t{}😀", "x".repeat(i % 90))).collect();
    std::fs::write(&path, all.join("\n") + "\n").unwrap();
    for (i, l) in all.iter().enumerate() {
        assert_eq!(row(&path, &format!("模型{i}")).as_ref(), Some(l));
    }
    assert_eq!((row(&path, "模型400"), row(&path, "模型"), row(&path, "")), (Some("".into()), Some("".into()), Some("".into())));
    assert_eq!(row(&path.with_file_name("没有"), "模型1"), None);
    // 只有名字的一行；末尾没有换行的不算写完。
    std::fs::write(&path, "只有名字\n没写完\ta").unwrap();
    assert_eq!((row(&path, "只有名字"), row(&path, "没写完")), (Some("只有名字".into()), Some("".into())));
}

/// 三档，三家：旗舰是 `p` 的，轻量是 `q` 的，普通没有填。
const TIERS: &str = "models.chat = \"@旗舰\"\nmodels.flagship = \"p/大😀\"\nmodels.lite = \"q/m/小\"\nproviders.p.base_url = \"http://p/v1\"\nproviders.q.base_url = \"http://q/v1\"\n";

#[test]
fn a_tier_is_the_model_it_is_set_to_and_an_empty_one_stays_empty() {
    let c = conf("route-tier", TIERS, "", ("", ""));
    assert_eq!((c.bad.len(), c.route.tier, c.route.model.as_str(), c.route.url.as_str()), (0, 1, "p/大😀", "http://p/v1"));
    let unset = "no model is set; in config.toml, set models.normal";
    for (name, reference, model, lack) in [
        ("@旗舰", "@flagship", "p/大😀", ""),
        ("@flagship", "@flagship", "p/大😀", ""),
        ("@轻量", "@lite", "q/m/小", ""),
        ("@lite", "@lite", "q/m/小", ""),
        ("@普通", "@normal", "", unset),
        ("@normal", "@normal", "", unset),
        ("p/大😀", "p/大😀", "p/大😀", ""),
        // 写得一样的才是一档。
        ("@Lite", "@Lite", "@Lite", "the model must be <provider id>/<model>"),
        ("@lite/x", "@lite/x", "@lite/x", "no base_url in config.toml for provider @lite"),
        ("lite", "lite", "lite", "the model must be <provider id>/<model>"),
    ] {
        let r = c.open(name, "");
        assert_eq!((r.reference(), r.model.as_str(), r.lack().as_str()), (reference, model, lack), "{name}");
    }
    let filled = |c: &Conf| {
        let mut all = Vec::new();
        tier::filled(c, &mut |name, model| all.push([name, "=", model].concat()));
        all
    };
    assert_eq!(filled(&c), ["flagship=p/大😀", "lite=q/m/小"]);
    // 又填成一档的、只有一截的，当作没有填；写在分组里、写了几遍的照配置的规矩。
    for (text, want) in [
        ("", &[][..]),
        ("[models]\nflagship = \"@lite\"\nnormal = \"没有斜杠😀\"\nlite = \"/x\"", &[]),
        ("[models]\nnormal = \"p/\"\nlite = ''", &[]),
        ("[models]\nlite = \"a/一\"\nnormal = 'a/二' # 尾注\nlite = \"b/三😀\"", &["normal=a/二", "lite=b/三😀"]),
    ] {
        let c = conf("route-tier-as", text, "", ("", ""));
        assert_eq!((filled(&c), c.bad.len()), (want.iter().map(|s| s.to_string()).collect::<Vec<_>>(), 0), "{text}");
    }
    assert_eq!(conf("route-tier-as", "models.旗舰 = \"a/b\"\nmodels.fast = \"a/b\"", "", ("", "")).bad.len(), 2);
}

/// 临时的密钥给的是起来时那一档填着的模型：换了填的，它不能发到另一家去。
#[test]
fn a_key_for_this_run_does_not_follow_a_tier_to_another_provider() {
    let c = conf("route-tier-key", TIERS, "", ("", ""));
    let named = |c: &Conf| c.pin().into_string().unwrap()["TESTHOST_PIN=".len()..].to_owned();
    assert_eq!(named(&c), "p/大😀");
    // 只要是一家的就给；测试里拿一定有的环境变量当密钥。
    let once = |given: &str| Conf { given: String::from(given).into(), key: "PATH", ..Conf::at(c.dir.as_ref().unwrap()) };
    let keyed = |given: &str, model: &str| !headers(&once(given).open(model, "")).is_empty();
    assert!(keyed("p/大😀", "@flagship") && keyed("p/大😀", "p/别的"));
    assert!(!keyed("p/大😀", "@lite") && !keyed("p/大😀", "q/m/小"));
    // 重新读配置：说好的还是起来时的那一个。命令行上写一档的也一样，中文的写法也认。
    let text = TIERS.replace("p/大😀", "q/换了的");
    std::fs::write(c.dir.as_ref().unwrap().join("config.toml"), text).unwrap();
    let mut new = Conf::at(c.dir.as_ref().unwrap());
    assert_eq!((named(&new).as_str(), new.route.model.as_str()), ("q/换了的", "q/换了的"));
    new = Conf { given: named(&c).into(), key: "PATH", ..new };
    new.reroute();
    assert_eq!((named(&new).as_str(), new.route.reference(), new.route.model.as_str(), headers(&new.route).len()), ("p/大😀", "@flagship", "q/换了的", 0));
    // 换了默认的，说好的不跟着变；名字以 `@` 开头的也是。
    for given in ["p/大😀", "@cf/m"] {
        let mut c = Conf { given: String::from(given).into(), ..Conf::at(c.dir.as_ref().unwrap()) };
        for chat in ["@lite", "q/x"] {
            c.chat = chat.into();
            c.reroute();
            assert_eq!(named(&c), given);
        }
    }
    // 给了地址的，配置里的几家都不管：一档也没有填。
    let mut c = Conf::at(c.dir.as_ref().unwrap());
    c.aim("http://192.0.2.1/v1", "@flagship", "");
    assert_eq!((c.route.tier, c.route.model.as_str(), c.route.lack().as_str()), (1, "", "no model is set; in config.toml, set models.flagship"));
    let mut c = Conf::at(c.dir.as_ref().unwrap());
    c.aim("", "@轻量", "");
    assert_eq!((c.route.reference(), c.route.model.as_str(), named(&c).as_str()), ("@lite", "q/m/小", "q/m/小"));
}

/// 说不清临时的密钥是给谁的：哪一家都不发，说出来；重新读配置也还是这样。两个模型是不是一家的，一档照它现在填着的算。
#[test]
fn a_key_that_may_be_for_another_provider_is_not_sent_at_all() {
    let mut c = conf("route-tier-unsure", TIERS, "", ("", ""));
    let said = "cannot tell whose TESTHOST_KEY is";
    for given in ["p/大😀", "?"] {
        c = Conf { given: String::from(given).into(), key: "PATH", ..Conf::at(c.dir.as_ref().unwrap()) };
        c.reroute();
        for model in ["p/大😀", "@flagship", "@lite", "q/m/小", ""] {
            let r = c.open(model, "");
            assert_eq!((r.locked, r.lack() == said, r.headers("S", (0, 0)).is_none()), (given == "?", given == "?", given == "?"), "{given} {model:?}");
        }
    }
    assert_eq!((c.pin().to_str().unwrap(), c.agreed().as_str()), ("TESTHOST_PIN=?", "?"));
    for (a, b, same) in [
        ("p/一", "p/二😀", true),
        ("p/一", "q/一", false),
        ("@flagship", "p/别的", true),
        ("@旗舰", "@flagship", true),
        ("@flagship", "@lite", false),
        ("没有斜杠", "没有斜杠", true),
        ("没有斜杠", "也没有😀", false),
        // 还没有填的一档，看不出是哪一家。
        ("@normal", "@normal", true),
        ("@normal", "p/一", false),
        ("@cf/m", "@cf/别的", true),
    ] {
        assert_eq!((tier::same(a, b, TIERS), tier::same(b, a, TIERS)), (same, same), "{a} {b}");
    }
}

/// 说好的那一档起来时还没有填：密钥谁也不给，另起的程序也知道是给这一档的，不会改给配置里默认的那一家。头一次看到它填了模型，从此就是那一个；
/// 不管是谁看到的，再换成别家的不给。
#[test]
fn a_key_for_a_tier_that_is_not_set_waits_for_its_first_model() {
    let write = |c: &Conf, text: &str| std::fs::write(c.dir.as_ref().unwrap().join("config.toml"), [TIERS, text].concat()).unwrap();
    for given in ["@normal", "@普通"] {
        let mut c = conf("route-tier-wait", TIERS, "", ("", ""));
        (c.key, c.chat) = ("PATH", given.into());
        c.agree(given.into());
        c.reroute();
        let keyed = |c: &Conf, model: &str| !headers(&c.open(model, "")).is_empty();
        assert_eq!((c.route.reference(), c.route.model.as_str(), c.chat.as_str()), ("@normal", "", "@normal"));
        for other in ["p/大😀", "@flagship", "@lite", "q/x"] {
            assert!(!keyed(&c, other), "{other}");
        }
        assert_eq!(c.pin().to_str().unwrap(), "TESTHOST_PIN=@normal");
        // 默认的换成了别的也一样。
        c.chat = "p/大😀".into();
        c.reroute();
        write(&c, "models.normal = \"q/甲\"\n");
        assert!(keyed(&c, "@normal") && keyed(&c, "@普通"));
        assert_eq!(c.pin().to_str().unwrap(), "TESTHOST_PIN=q/甲");
        write(&c, "models.normal = \"p/乙\"\n");
        assert!(!keyed(&c, "@normal") && !keyed(&c, "p/大😀") && keyed(&c, "q/x"));
    }
}

/// 百炼的 429 说超出当前额度的是每分钟限速，照平常的 429 重试；它套餐的额度用完了、别家说同样的话，不重试。
#[test]
fn a_provider_may_call_the_limit_of_a_minute_a_spent_quota() {
    use crate::core::fault;
    let said = |why: &str| format!(r#"{{"error":{{"message":"{why}😀","type":"insufficient_quota","code":"insufficient_quota"}}}}"#);
    let current = said("You exceeded your current quota, please check your plan and billing details.");
    let allocated = said("Allocated quota exceeded, please increase your quota limit.");
    let hour = said("hour allocated quota exceeded");
    for (url, status, why, again) in [
        ("https://dashscope.aliyuncs.com/compatible-mode/v1", 429, &current, true),
        ("https://dashscope-intl.aliyuncs.com/compatible-mode/v1", 429, &allocated, true),
        ("https://dashscope.aliyuncs.com/compatible-mode/v1", 403, &current, false),
        ("https://coding.dashscope.aliyuncs.com/v1", 429, &hour, false),
        ("https://api.openai.com/v1", 429, &current, false),
        ("https://aliyuncs.com.example/v1", 429, &current, false),
    ] {
        let r = conf("route-paced", &format!("models.chat = \"p/m\"\nproviders.p.base_url = \"{url}\"\n"), "", ("p", "")).route;
        let (most, long, after) = fault::sort(status, r.plain(status, why), false);
        assert_eq!((most > 0, long, after), (again, false, None), "{url} {status} {why}");
    }
}
