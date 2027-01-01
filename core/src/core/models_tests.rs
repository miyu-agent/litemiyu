use super::*;
use crate::testkit::{Fake, Reply, serve};

fn page(code: &str, body: &str) -> Reply {
    Reply::pieces(format!("HTTP/1.1 {code}\r\nContent-Length: {}\r\n\r\n{body}", body.len()).as_bytes(), 700)
}

fn site(f: &Fake) -> String {
    format!("http://127.0.0.1:{}", f.port)
}

/// 每个请求的头一行。
fn asked(f: &Fake) -> Vec<String> {
    f.requests.lock().unwrap().iter().map(|r| String::from_utf8_lossy(r).lines().next().unwrap().to_owned()).collect()
}

/// 目录里的几种模型，照 models.dev 的写法（只留用得上的几格）。一家一份的、整份里的各一遍。
const ONE: &str = r#"{"id":"go","name":"一家😀","models":{
"a":{"id":"a","type":"chat","modalities":{"input":["text"]},"capabilities":{"tools":{"supported":true},"reasoning":{"supported":true,"effort":["none","low","high"]},"temperature":true},"limit":{"context":1000000,"output":384000},"api":{"chat-completions":{"base_url":"https://h/v1","compatibility":{"reasoning_field":"reasoning_content"}}},"recommended_api":"chat-completions","cost":{"text":{"input":{"price":0.15,"cache":{"read":0.003}},"output":{"price":0.6}}}},
"b/x":{"id":"b\/x","modalities":{"input":["text","image/png"]},"capabilities":{"tools":{"supported":true},"reasoning":{"supported":true,"toggle":true}},"limit":{"context":200000,"input":160000},"api":{"chat-completions":{"base_url":"https://h/v1"},"messages":{"base_url":"https://h/anthropic"}},"recommended_api":"messages"},
"c":{"id":"c","capabilities":{"tools":{"supported":true},"temperature":false},"api":{"interactions":{"base_url":"https://h/g"},"responses":{"base_url":"https://h/r"},"chat-completions":{}},"recommended_api":"interactions"},
"没有工具":{"id":"没有工具","capabilities":{"tools":{"supported":false}},"api":{"chat-completions":{}}},
"google":{"id":"google","capabilities":{"tools":{"supported":true}},"api":{"generate-content":{}},"recommended_api":"generate-content"}}}"#;

const OLD: &str = r#"{"id":"go","npm":"@ai-sdk/openai-compatible","api":"https://h/v1","models":{
"a":{"id":"a","tool_call":true,"temperature":true,"reasoning_options":[{"type":"toggle"},{"type":"effort","values":["none","low","high"]}],"interleaved":{"field":"reasoning_content"},"modalities":{"input":["text"]},"limit":{"context":1000000,"output":384000},"cost":{"input":0.15,"output":0.6,"cache_read":0.003}},
"b/x":{"id":"b/x","tool_call":true,"interleaved":true,"reasoning":true,"reasoning_options":[{"type":"toggle"}],"modalities":{"input":["text","image"]},"limit":{"context":200000,"input":160000},"provider":{"npm":"@ai-sdk/anthropic","api":"https://h/anthropic"}},
"c":{"id":"c","tool_call":true,"temperature":false,"provider":{"npm":"@ai-sdk/openai","api":"https://h/r"}},
"没有工具":{"id":"没有工具","tool_call":false},
"google":{"id":"google","tool_call":true,"provider":{"npm":"@ai-sdk/google"}}}}"#;

const WANT: &str = "a\topenai-chat\thttps://h/v1\t1000000\t384000\tr\toff low high \t0 0 150000 600000 3000 \n\
b/x\tanthropic\thttps://h/anthropic\t160000\t0\ti\toff on \n\
c\topenai-responses\thttps://h/r\t0\t0\tt\t\n\
没有工具\n\
google\n";

fn read(src: &str) -> String {
    let mut out = String::new();
    json::root(src).into_iter().for_each(|v| rows(v, &mut out));
    out
}

/// 交回一段字的那种函数，失败的是原因。它们要接信号。
fn all(f: impl FnOnce(&mut String) -> Result<(), String>) -> Result<String, String> {
    let _one = crate::base::ev::ONE.lock().unwrap_or_else(|e| e.into_inner());
    let mut out = String::new();
    f(&mut out).map(|_| out)
}

#[test]
fn both_ways_the_catalog_is_written_give_the_same_rows() {
    assert_eq!(read(ONE), WANT);
    assert_eq!(read(OLD), WANT);
    // 名字里有换行的、没有名字的：没有那一行。
    assert_eq!(read(&ONE.replace("\"id\":\"a\"", "\"id\":\"a\\nb\"").replace("\"id\":\"c\",", "")), WANT.lines().filter(|l| !l.starts_with(['a', 'c'])).map(|l| format!("{l}\n")).collect::<String>());
    // 名字、强度、地址里有控制字符、改方向的字的（目录里没有转义的也算）：没有那一行，别的照旧。列表照这几行画。
    let less = WANT.replace("a\topenai-chat\thttps://h/v1\t1000000\t384000\tr\toff low high \t0 0 150000 600000 3000 \n", "");
    for (good, bad) in [("\"id\":\"a\"", "\"id\":\"a%\""), ("\"low\"", "\"lo%w\""), ("https://h/v1", "https://h/%v1")] {
        for c in ["\x1b]0;x\x07", "\u{9d}0;x", "\u{9b}2J", "\u{202e}", "\u{2066}", "\x7f"] {
            assert_eq!(read(&ONE.replacen(good, &bad.replace('%', c), 1)), less, "{bad} {c:?}");
        }
    }
    // 没有说会不会用工具的当不会，只有名字。
    let names: String = WANT.lines().map(|l| [l.split('\t').next().unwrap(), "\n"].concat()).collect();
    assert_eq!(read(&ONE.replace("\"tools\"", "\"别的\"")), names);
    assert_eq!(read(&OLD.replace("\"tool_call\"", "\"别的\"")), names);
    for not in ["", "[]", "{}", "{\"models\":3}", "<html>没有😀</html>", &ONE[..500]] {
        assert_eq!(read(not), "", "{not}");
    }
}

/// 思考的几种写法变成的记号和档位：有开关的能关，没有档位的还能开，不是 Messages 接口的记下 `off` 是照开关写的；目录写着平常用哪一档的记下来。
#[test]
fn a_switch_in_the_catalog_becomes_levels() {
    let cells = |src: String| {
        let row = read(&src);
        let cells: Vec<&str> = row.trim_end_matches('\n').split('\t').collect();
        [cells[5], cells[6]].map(String::from)
    };
    for (api, reasoning, want) in [
        ("messages", r#"{"supported":true,"toggle":true,"default":{"type":"toggle","value":false}}"#, ["0", "off on "]),
        ("messages", r#"{"supported":true,"toggle":true,"default":{"type":"toggle","value":true}}"#, ["1", "off on "]),
        ("messages", r#"{"supported":true,"toggle":true,"budget":{"max":262144}}"#, ["", "off on "]),
        // 较早的 Claude：不会打开，档位照列。
        ("messages", r#"{"supported":true,"toggle":true,"budget":{"min":1024}}"#, ["", ""]),
        ("messages", r#"{"supported":true,"toggle":true,"effort":["low","medium"],"budget":{"min":1024}}"#, ["", "off low medium "]),
        ("chat-completions", r#"{"supported":true,"toggle":true,"budget":{"min":1024}}"#, ["s", "off on "]),
        ("chat-completions", r#"{"supported":true,"toggle":true,"effort":["low","high","max"],"default":{"type":"effort","value":"high"}}"#, ["s2", "off low high max "]),
        ("chat-completions", r#"{"supported":true,"toggle":true,"effort":["none","low"],"default":{"type":"effort","value":"none"}}"#, ["0", "off low "]),
        ("responses", r#"{"supported":true,"toggle":true,"default":{"type":"toggle","value":false}}"#, ["s0", "off on "]),
        // 关不掉的：有档位的，没有档位的，不清楚的。
        ("responses", r#"{"supported":true,"effort":["low","high","max"],"default":{"type":"effort","value":"max"}}"#, ["2", "low high max "]),
        ("responses", r#"{"supported":true}"#, ["w", ""]),
        ("responses", r#"{"supported":true,"budget":{}}"#, ["", ""]),
        ("responses", r#"{"supported":false}"#, ["", ""]),
        ("responses", r#"{"supported":true,"effort":["low"],"default":{"type":"effort","value":"没有这一档"}}"#, ["", "low "]),
        ("responses", r#"[1]"#, ["", ""]),
    ] {
        let src = format!(r#"{{"models":{{"m":{{"id":"m","capabilities":{{"tools":{{"supported":true}},"reasoning":{reasoning}}},"api":{{"{api}":{{}}}}}}}}}}"#);
        assert_eq!(cells(src), want, "{api} {reasoning}");
    }
    for (npm, reasoning, options, want) in [
        ("anthropic", true, r#"[{"type":"toggle"}]"#, ["", "off on "]),
        ("anthropic", true, r#"[{"type":"toggle"},{"type":"budget_tokens","min":1024}]"#, ["", ""]),
        ("anthropic", true, r#"[{"type":"toggle"},{"type":"effort","values":["low","max"]},{"type":"budget_tokens"}]"#, ["", "off low max "]),
        ("openai", true, "[]", ["w", ""]),
        ("openai", true, r#"[{"type":"budget_tokens"}]"#, ["", ""]),
        ("openai", false, "[]", ["", ""]),
    ] {
        let src = format!(r#"{{"npm":"@ai-sdk/{npm}","models":{{"m":{{"id":"m","tool_call":true,"reasoning":{reasoning},"reasoning_options":{options}}}}}}}"#);
        assert_eq!(cells(src), want, "{npm} {reasoning} {options}");
    }
}

#[test]
fn the_whole_catalog_is_only_read_when_the_small_one_is_gone_or_changed() {
    // 整份里：头几个字节一样的在前面（扫描器只留键的头几个字节），这一家在中间，后面还有很多。
    let filler: String = (0..3000).map(|i| format!(",\"p{i}\":{{\"id\":\"p{i}\",\"models\":{{\"没有😀\":{{\"id\":\"x\"}}}}}}")).collect();
    let whole = |id: &str| format!("{{\"g\":{OLD},\"{id}-再长一些的\":{OLD},\"{id}\":{}{filler}}}", OLD.replacen("\"go\"", &format!("\"{id}\""), 1));
    const LONG: &str = "tencent-token-plan-intl";
    for (id, small) in [("go", page("200 OK", ONE)), ("go", page("404 Not Found", "没有")), ("go", page("200 OK", "{\"models\":{}}")), (LONG, page("500 Oops", ""))] {
        let fine = small.parts.len() > 1;
        let (small, big) = (small.parts.concat(), whole(id));
        let f = serve(move |req, _| if req.starts_with(b"GET /api.json ") { page("200 OK", &big) } else { Reply::whole(small.clone()) });
        assert_eq!(all(|o| catalog(&site(&f), id, o)), Ok(WANT.into()), "{id}");
        let mut lines = vec![format!("GET /experimental/v2.0/providers/{id}.json HTTP/1.1")];
        if !fine {
            lines.push("GET /api.json HTTP/1.1".into());
        }
        assert_eq!(asked(&f), lines);
        let sent = f.requests.lock().unwrap().concat();
        assert!(!String::from_utf8(sent).unwrap().contains("Content-Length"), "没有正文的不写长度");
    }
    // 两份里都没有；两份都取不到的说头一个字节都没有的那种原因。编号不能写进网址的不去问。
    let f = serve(|_, _| page("200 OK", "{\"别的\":{\"id\":\"别的\"}}"));
    let none = Err("the provider is not in the model catalog".to_owned());
    assert_eq!((all(|o| catalog(&site(&f), "go", o)), asked(&f).len()), (none.clone(), 2));
    for id in ["我的中转站", "a b", "a?b", "a\r\nb"] {
        assert_eq!((all(|o| catalog(&site(&f), id, o)), asked(&f).len()), (none.clone(), 2), "{id}");
    }
    // 不完整的、不是目录的：不能说没有这一家（说了就不再取）。
    for not in ["{\"别的\":{\"id\":\"别的😀\"}", "<html>请先登录😀</html>", ""] {
        let f = serve(move |_, _| page("200 OK", not));
        assert_eq!(all(|o| catalog(&site(&f), "go", o)), Err("the model catalog is not valid".into()), "{not}");
    }
    let f = serve(|_, _| page("503 Busy", "{\"error\":{\"message\":\"在维护😀\"}}"));
    assert_eq!(all(|o| catalog(&site(&f), "go", o)), Err("cannot download the model catalog: HTTP 503: 在维护😀".into()));
    // 没有连上的也说是目录：不是模型服务的事。
    #[cfg(feature = "tls")]
    assert_eq!(all(|o| catalog("https://127.0.0.1:1", "go", o)), Err("cannot download the model catalog: Connection refused".into()));
}

#[test]
fn the_provider_is_asked_at_its_own_address_with_the_same_headers() {
    let f = serve(|_, _| page("200 OK", "{\"object\":\"list\",\"data\":[{\"id\":\"a\\/b:1\"},{\"id\":\"模型😀\"},{},{\"id\":\"换\\n行\"},{\"id\":\"改\\u009d标题\"},{\"id\":\"反\\u202e着\"},{\"id\":3}]}"));
    let head = "User-Agent: u\r\nAuthorization: Bearer sk-1\r\n";
    for url in ["/v1", "/v1/", "/v1/chat/completions", "/v1/responses"] {
        assert_eq!(all(|o| listed(&(site(&f) + url), "/models", head, o)), Ok("a/b:1\t\t\t0\t0\t\t?\t\n模型😀\t\t\t0\t0\t\t?\t\n".into()), "{url}");
    }
    assert_eq!(all(|o| listed(&(site(&f) + "/v1/chat/completions?v=2"), "/models", head, o)).map(|v| v.lines().count()), Ok(2));
    assert_eq!(all(|o| listed(&(site(&f) + "/v1/messages"), "/models?limit=1000", head, o)).map(|v| v.lines().count()), Ok(2));
    assert_eq!(asked(&f), [["GET /v1/models HTTP/1.1"; 4].as_slice(), &["GET /v1/models?v=2 HTTP/1.1", "GET /v1/models?limit=1000 HTTP/1.1"]].concat());
    let sent = String::from_utf8(f.requests.lock().unwrap()[0].clone()).unwrap();
    assert!(sent.contains("\r\nUser-Agent: u\r\nAuthorization: Bearer sk-1\r\n") && sent.ends_with("\r\n\r\n"), "{sent}");
    // 写明了接口的（照 Command Code 的样子）：走得了 chat 的不用写。
    let ways = [r#"["/messages"]"#, r#"["/responses","/messages"]"#, r#"["/messages","/chat/completions"]"#, r#"["/别的"]"#, "[]", "3"];
    let list: Vec<String> = ways.iter().enumerate().map(|(i, w)| format!(r#"{{"id":"m{i}😀","supported_endpoints":{w}}}"#)).collect();
    let f = serve(move |_, _| page("200 OK", &format!(r#"{{"data":[{}]}}"#, list.join(","))));
    let names = all(|o| listed(&site(&f), "/models", head, o)).unwrap();
    let ways: Vec<_> = names.lines().map(|l| l.split('\t').nth(1).unwrap()).collect();
    assert_eq!(ways, ["anthropic", "openai-responses", "", "", "", ""], "{names}");
    // 目录里有的用目录那一行，用不了的不要；没有的照名字去找。OpenCode Zen 的免费模型用不了，不列；Go 的能用。
    let rows = "a\topenai-chat\thttps://h\t1\t2\t\t\nb\nb-free\topenai-chat\t\t0\t0\t\t\n";
    let list = ["a", "b", "b-free", "c-free", "free", "x-free-1"].map(|n| [n, UNKNOWN, "\n"].concat()).concat();
    for (id, want) in [("opencode", "a free x-free-1"), ("opencode-go", "a b-free c-free free x-free-1")] {
        let mut sought = Vec::new();
        let out = merge(id, &list, rows, &mut |s| {
            s[0].got = "\t\t\t9\t9\t\t".into();
            sought.extend(s.iter().map(|s| s.name.to_string()));
        });
        assert_eq!(out.lines().map(|l| nth(l, '\t', 0)).collect::<Vec<_>>().join(" "), want);
        assert!(out.contains("a\topenai-chat\thttps://h\t1\t2\t\t\n") && out.contains(&format!("\n{}\t\t\t9\t9\t\t\n", sought[0])), "{out}");
        assert_eq!(sought, want.split(' ').filter(|n| !["a", "b-free"].contains(n)).collect::<Vec<_>>());
    }
    let f = serve(|_, _| page("404 Not Found", "没有这一页😀"));
    assert_eq!(all(|o| listed(&site(&f), "/models", head, o)), Err("HTTP 404: 没有这一页😀".into()));
    // 要转到别处的不跟过去：密钥只给这一家。
    let f = serve(|_, _| page("302 Found\r\nLocation: /v1/models?口令😀", ""));
    assert_eq!(all(|o| listed(&site(&f), "/models", head, o)), Err("HTTP 302: redirected to /v1/models".into()));
    assert_eq!(asked(&f).len(), 1);
    let no = if cfg!(feature = "tls") { "cannot connect to the provider: Connection refused" } else { "this build has no https support; the url must start with http://" };
    assert_eq!(all(|o| listed("https://127.0.0.1:1/v1", "/models", head, o)), Err(no.into()));
}

/// 名字写法不一样的也认得出是同一个：先找一字不差的，几行都像的取最前面的字母；只有名字的不算有资料。
#[test]
fn a_model_is_found_when_its_name_is_written_another_way() {
    for (name, want) in [("厂/Glm_5.2", "glm-5-2"), ("--Kimi  K3._-", "kimi-k3"), ("模型😀", "模型😀"), ("a/b/", ""), ("Q-W", "q-w"), ("x:FREE", "x:free")] {
        assert_eq!(loose(name), want, "{name}");
    }
    let all = "Glm.5.2\nz/glm-5-2\t后\na/GLM_5_2\t前\nkimi-k3\tk\n用不了\n";
    for (name, want) in [("z/glm-5-2", Some("z/glm-5-2\t后")), ("GLM-5.2", Some("a/GLM_5_2\t前")), ("Glm.5.2", Some("Glm.5.2")), ("厂/Kimi.K3", Some("kimi-k3\tk")), ("厂/用不了", None), ("kimi", None), ("", None)] {
        assert_eq!(find(all, name), want, "{name}");
    }
    let list = ["厂/Kimi.K3", "Glm.5.2", "厂/用不了", "新的"].map(|n| [n, UNKNOWN, "\n"].concat()).concat();
    let out = merge("p", &list, all, &mut |s| s.iter_mut().for_each(|s| s.got = "\t\t\t1\t0\ti\t".into()));
    assert_eq!(out, "厂/Kimi.K3\tk\n厂/用不了\t\t\t1\t0\ti\t\n新的\t\t\t1\t0\ti\t\n", "名字照对方写的");
}

/// 一种网关的回答的样子：在模型的资料以外，还写着窗口、几档强度、一个 token 的价格。名字、编号是造的。
const GATEWAY: &str = r#"{"context_length":1000000,"context_window":1000000,"created":0,"display_name":"Model A 😀","id":"shop-a/model-a-1","max_input_tokens":1000000,"max_output_tokens":384000,"modalities":{"input":["text","image"],"output":["text"]},"object":"model","owned_by":"shop-a","pricing":{"completion":"0.0000006","input_cache_read":"0.000000003","prompt":"0.00000015"},"reasoning":true,"reasoning_levels":["low","high","max"],"supported_reasoning_levels":[{"effort":"low"},{"effort":"high"},{"effort":"max"}],"tool_call":true,"type":"model"}
{"context_length":200000,"context_window":200000,"id":"shop-b/model-b-2","max_input_tokens":200000,"max_output_tokens":64000,"modalities":{"input":["text","image","pdf"],"output":["text"]},"pricing":{"completion":"0.000005","input_cache_read":"0.0000001","input_cache_write":"0.00000125","prompt":"0.000001"},"reasoning":true,"reasoning_levels":[],"supported_reasoning_levels":[],"tool_call":true}
{"context_length":983040,"id":"shop-a/model-c","max_output_tokens":65536,"modalities":{"input":["text","image"]},"pricing":{"completion":"0.000002501","input_cache_read":"0.000000042","prompt":"0.000000834"},"reasoning":true,"reasoning_levels":["none","high"],"supported_reasoning_levels":[{"effort":"none"},{"effort":"high"}]}
{"context_length":160000,"id":"shop-a/model-d","max_output_tokens":32000,"modalities":{"input":["text"]},"reasoning":true,"reasoning_levels":[]}"#;

#[test]
fn what_a_provider_says_about_its_own_models_is_kept() {
    let read = |m: &str| {
        let mut out = String::new();
        claims(json::root(m).unwrap_or_else(|| panic!("{m}")), &mut out);
        out
    };
    assert_eq!(GATEWAY.lines().map(read).collect::<Vec<_>>(), [
        "\t\t\t1000000\t384000\ti\tlow high max \t0 0 150000 600000 3000 ",
        "\t\t\t200000\t64000\ti\t\t0 0 1000000 5000000 100000 1250000",
        "\t\t\t983040\t65536\ti\toff high \t0 0 834000 2501000 42000 ",
        "\t\t\t160000\t32000\t-\t\t",
    ]);
    for (m, want) in [
        // OpenRouter：几档从高到低写；窗口照接它的那一家的，写着比模型的小。免费的写 0。
        (r#"{"id":"x","context_length":1048576,"architecture":{"input_modalities":["file","image","text"]},"pricing":{"prompt":"0","completion":"0"},"top_provider":{"context_length":262144,"max_completion_tokens":65536,"is_moderated":false},"reasoning":{"supported_efforts":["max","xhigh","high","medium","low","minimal"],"default_effort":"medium"}}"#,
            "\t\t\t262144\t65536\ti\tminimal low medium high xhigh max \t-"),
        // 不会思考的没有 `reasoning`：说不准，不是没有档位。
        (r#"{"id":"x","context_length":8192,"architecture":{"input_modalities":["text"]},"pricing":{"prompt":"-1","completion":"-1"},"top_provider":{"context_length":null,"max_completion_tokens":null}}"#, "\t\t\t8192\t0\t-\t?\t"),
        // Anthropic：一档一档写支不支持，先后照字母。
        (r#"{"type":"model","id":"claude-opus-5-5","max_input_tokens":1000000,"max_tokens":128000,"capabilities":{"image_input":{"supported":true},"effort":{"high":{"supported":true},"low":{"supported":true},"max":{"supported":true},"medium":{"supported":true},"supported":true,"xhigh":null}}}"#,
            "\t\t\t1000000\t128000\ti\tlow medium high max \t"),
        (r#"{"id":"旧😀","max_input_tokens":0,"max_tokens":null,"capabilities":{"image_input":{"supported":false},"effort":{"supported":false,"low":{"supported":false}}}}"#, "\t\t\t0\t0\t-\t\t"),
        // 只有名字的；没有见过的一档留着，写坏的不要。
        (r#"{"id":"qwen3.8:27b","object":"model"}"#, "\t\t\t0\t0\t\t?\t"),
        (r#"{"id":"x","reasoning_levels":["ultra","high","换😀行","a\tb","","high",3],"reasoning":false}"#, "\t\t\t0\t0\t\thigh ultra \t"),
    ] {
        assert_eq!(read(m), want, "{m}");
    }
}

/// 整份的目录，照 models.dev 的 `/api.json` 裁：同一个模型几家都有，写法、资料、价格各不一样。
const WHOLE: &str = r#"{
"aaa":{"id":"aaa","npm":"@ai-sdk/openai-compatible","api":"https://aaa.example/v1","models":{
 "deepseek-v4.1-flash":{"id":"deepseek-v4.1-flash","family":"deepseek-flash","tool_call":true,"interleaved":{"field":"reasoning_content"},"modalities":{"input":["text","image"]},"limit":{"context":1000,"output":10},"cost":{"input":9,"output":9}},
 "google/gemini-4-hydrogen":{"id":"google/gemini-4-hydrogen","family":"gemini","limit":{"context":2000,"output":20},"cost":{"input":9,"output":9}},
 "GLM_5.3":{"id":"GLM_5.3","limit":{"context":3000,"output":30},"cost":{"input":9,"output":9}},
 "claude":{"id":"claude","family":"claude","limit":{"context":4000,"output":40}}}},
"deepseek":{"id":"deepseek","npm":"@ai-sdk/openai-compatible","api":"https://api.deepseek.com","models":{
 "deepseek-v4-pro":{"id":"deepseek-v4-pro","family":"deepseek-pro","tool_call":true,"interleaved":{"field":"reasoning_content"},"reasoning_options":[{"type":"effort","values":["low","high","max"]}],"modalities":{"input":["text"]},"limit":{"context":1048576,"output":393216},"cost":{"input":0.66,"output":1.98,"reasoning":1.98,"cache_read":0.022}}}},
"google":{"id":"google","npm":"@ai-sdk/google","models":{
 "gemini-4-hydrogen":{"id":"gemini-4-hydrogen","family":"gemini","tool_call":true,"reasoning_options":[{"type":"effort","values":["low","high"]}],"modalities":{"input":["text","image"]},"limit":{"context":1048576,"output":65536},"cost":{"input":1,"output":2}}}},
"relay😀":{"id":"relay😀","npm":"@ai-sdk/anthropic","api":"https://Relay.example/v1/","models":{
 "x/Gemini 4 Hydrogen":{"id":"x/Gemini 4 Hydrogen","tool_call":false,"limit":{"context":5000,"output":50},"cost":{"input":3,"output":4}}}},
"zai":{"id":"zai","models":{"007":{"id":"007","limit":{"context":7,"output":7}},"glm-5.3":{"id":"glm-5.3","family":"glm","limit":{"context":6000,"output":60},"cost":{"input":5,"output":6}}}},
"zhipuai":{"id":"zhipuai","models":{"glm-5.3":{"id":"glm-5.3","family":"glm","limit":{"context":7000,"output":70},"cost":{"input":7,"output":8}}}}
}"#;

#[test]
fn a_model_is_looked_up_by_name_in_the_whole_catalog() {
    let f = serve(|_, _| page("200 OK", WHOLE));
    // 找来的几格：窗口、最大输出、记号、几档、价格。没有接口和地址。
    let find = |url: &str, names: &[&str]| {
        let mut seeks: Vec<_> = names.iter().map(|name| Seek { name, own: "", like: loose(name), rank: String::new(), got: UNKNOWN.into() }).collect();
        assert_eq!(all(|_| borrow(&site(&f), url, 0, &mut seeks)), Ok(String::new()));
        seeks.into_iter().map(|s| s.got.strip_prefix("\t\t\t").expect("没有接口和地址").replace('\t', "|")).collect::<Vec<_>>()
    };
    let gemini = "1048576|65536|i|low high |0 0 1000000 2000000  ";
    assert_eq!(find("http://gateway.example:8080/v1", &[
        // 前缀不算名字；原厂没有这个模型的，用编号排在最前的那一家，不要它的价格。
        "opencode-go/deepseek-v4.1-flash",
        // 几家都有的用原厂的，连价格；大小写、`.` 和 `_` 不分。
        "Google/Gemini_4.hydrogen", "glm-5-3",
        // 一字不差的在前，哪怕不是原厂。
        "google/gemini-4-hydrogen",
        // 去掉末尾几截再找，去得少的在前。
        "gemini-4-hydrogen-preview", "deepseek-v4-pro-0813-fast",
        // 只剩一截、没有数字的不算；正好叫这个名字的算。
        "claude-新的😀", "claude", "没有这个😀",
        // 整个是数字的，认不出是哪一种。
        "007",
    ]), [
        "1000|10|ir|", gemini, "7000|70|||0 0 7000000 8000000  ", "2000|20||", gemini, "1048576|393216|r|low high max |0 0 660000 1980000 22000 ", "0|0|u|?", "4000|40||", "0|0|u|?", "7|7||",
    ]);
    // 地址就是目录里的一家的，它自己的在前，名字的写法不一样也是；价格照它的。
    assert_eq!(find("https://relay.example/v1/chat/completions", &["google/gemini-4-hydrogen", "glm-5.3"]), ["5000|50|||0 0 3000000 4000000  ", "7000|70|||0 0 7000000 8000000  "]);
    // 本机的服务不花钱。
    assert_eq!(find("http://127.0.0.1:11434/v1", &["gemini-4-hydrogen"]), ["1048576|65536|i|low high "]);
    assert_eq!(asked(&f), ["GET /api.json HTTP/1.1"; 3]);
    // 不完整的一份：不能当成没有找到。
    let f = serve(|_, _| page("200 OK", &WHOLE[..WHOLE.len() - 40]));
    assert_eq!(all(|_| borrow(&site(&f), "", 0, &mut [])), Err("the model catalog is not valid".into()));
    // 一家都没有的也不是目录，不能当成找过了。
    for body in ["{}", r#"{"error":{"message":"稍后再试😀"}}"#] {
        let f = serve(move |_, _| page("200 OK", body));
        assert_eq!(all(|_| borrow(&site(&f), "", 0, &mut [])), Err("the model catalog is not valid".into()), "{body}");
    }
}

#[test]
fn only_providers_on_the_network_want_the_catalog() {
    for (url, want) in [
        ("http://127.0.0.1:8080/v1", true), ("http://LOCALHOST/v1", true), ("https://[::1]:1/", true),
        // 局域网里的另一台机器、别的主机名都要取。
        ("http://192.168.1.2:8080/v1", false), ("http://10.0.0.2/v1", false), ("http://gateway.lan/v1", false), ("http://127.0.0.2:1/", false),
        ("http://localhost.example/", false), ("https://api.deepseek.com", false), ("", false),
    ] {
        assert_eq!(local(url), want, "{url}");
    }
}

#[test]
fn what_the_provider_does_not_say_is_filled_in_from_the_catalog() {
    let fill = |own: &str, got: &str| {
        let mut out = String::new();
        super::fill(own, got, &mut out);
        out
    };
    let got = "\t\t\t1000\t10\tir\tlow high \t0 0 1 2  ";
    for (own, got, want) in [
        // 它自己写的先用，一格一格补；说了没有档位、看不了图、不要钱的，不照别家的改。
        ("\t\t\t7\t8\t-\t\t-", got, "\t\t\t7\t8\tr\t"),
        ("\t\t\t7\t0\t\t?\t", got, "\t\t\t7\t10\tir\tlow high \t0 0 1 2  "),
        ("\t\t\t0\t8\ti\tmax \t0 0 5 6  ", "\t\t\t1000\t10\t\t", "\t\t\t1000\t8\ti\tmax \t0 0 5 6  "),
        // 哪里都没有的，记下不知道；整份目录没有取到的，另外记下还要找。
        ("\t\t\t0\t0\t\t?\t", UNKNOWN, UNKNOWN),
        ("\t\t\t7\t0\t\t?\t", MISSED, "\t\t\t7\t0\tu?\t?"),
        ("\t\t\t7\t8\ti\tlow \t0 0 1 2  ", MISSED, "\t\t\t7\t8\ti?\tlow \t0 0 1 2  "),
        (UNKNOWN, got, got),
        // 只在配置里写着的，一直带着这个记号；以前存下的一行也可以拿来合，不越合越长。
        (MENTIONED, got, "\t\t\t1000\t10\tmir\tlow high \t0 0 1 2  "),
        (MENTIONED, MISSED, "\t\t\t0\t0\tmu?\t?"),
        ("\t\t\t7\t0\t\t?\t", "\t\t\t9\t10\tmur\tlow \t", "\t\t\t7\t10\tur\tlow "),
        (got, got, got),
        ("\t\t\t7\t0\tu?\t?", got, "\t\t\t7\t10\tir\tlow high \t0 0 1 2  "),
        ("\topenai-responses\t\t7\t8\ti?\tlow \t", UNKNOWN, "\topenai-responses\t\t7\t8\ti\tlow "),
        // 走哪种接口只照它自己写的。
        ("\tanthropic\t\t0\t0\t\t?\t", "\topenai-chat\thttps://h\t1000\t10\tir\tlow high ", "\tanthropic\t\t1000\t10\tir\tlow high "),
        // 总是思考、平常用第几档，说的是目录里的那几档：几档照它自己写的，就不算了。
        ("\t\t\t7\t8\ti\tlow \t", "\t\t\t1\t1\tirt1\tlow high ", "\t\t\t7\t8\tirt\tlow "),
        ("\t\t\t7\t8\t\t?\t", "\t\t\t1\t1\tirt1\tlow high ", "\t\t\t7\t8\tirt1\tlow high "),
        ("\t\t\t7\t8\t-\t\t", "\t\t\t1\t1\tiw\t", "\t\t\t7\t8\tw\t"),
        // `off` 是照开关写的，说的也是目录里的那几档。
        ("\t\t\t7\t8\t\t?\t", "\t\t\t1\t1\tis1\toff high ", "\t\t\t7\t8\tis1\toff high "),
        ("\t\t\t7\t8\ti\tlow \t", "\t\t\t1\t1\tis\toff high ", "\t\t\t7\t8\ti\tlow "),
        // 以前存下的一行自己带着的照用，档位没有变、目录里换了平常用的一档也不写两个。
        ("\t\t\t7\t8\tirt1\tlow high ", "\t\t\t1\t1\tirt0\tlow high ", "\t\t\t7\t8\tirt1\tlow high "),
    ] {
        assert_eq!(fill(own, got), want, "{own:?} + {got:?}");
    }
}

/// 供应商的名单：对话用不了的、编号写不进网址的不列，照名字排，不分大小写；有几个环境变量的说不准是哪一个。小的一份没有、坏了、一家都没有的，读整份。
#[test]
fn the_list_of_providers_comes_from_the_small_index_or_the_whole_catalog() {
    let index = r#"{"version":1,"providers":{
"z":{"id":"z","name":"alpha 甲😀","env":["Z_KEY"],"types":["image","chat"]},
"b.c":{"id":"b.c","name":"Beta","env":["A","B"],"types":["chat"]},
"歪":{"id":"歪/x","name":"Bad id","env":["X_KEY"],"types":["chat"]},
"pic":{"id":"pic","name":"Pictures","env":["P_KEY"],"types":["image"]},
"n":{"id":"n","name":"换\n行","env":["坏 的"],"types":["chat"]}}}"#;
    let want = ["alpha 甲😀\tz\tZ_KEY", "Beta\tb.c\t", "n\tn\t", ""].join("\n");
    let whole = r#"{"z":{"id":"z","name":"Zeta","env":["Z_KEY"],"models":{}},"a":{"id":"a","name":"Alpha","env":[],"models":{"x":{"id":"x"}}},"没有模型":{"id":"q"}}"#;
    let old = ["Alpha\ta\t", "Zeta\tz\tZ_KEY", ""].join("\n");
    let list = |f: &Fake, tail: &str| {
        let _one = crate::base::ev::ONE.lock().unwrap_or_else(|e| e.into_inner());
        offered(&[&site(f), tail].concat())
    };
    for tail in ["", "/", "/api.json"] {
        let f = serve(move |_, _| page("200 OK", index));
        assert_eq!(list(&f, tail), Ok(want.clone()), "{tail}");
        assert_eq!(asked(&f), ["GET /experimental/v2.0/index.json HTTP/1.1"]);
    }
    for (code, small) in [("404 Not Found", "没有"), ("200 OK", "<html>😀</html>"), ("200 OK", &index[..300]), ("200 OK", r#"{"providers":{}}"#)] {
        let small = small.to_owned();
        let f = serve(move |_, i| if i == 0 { page(code, &small) } else { page("200 OK", whole) });
        assert_eq!(list(&f, ""), Ok(old.clone()), "{code}");
        assert_eq!(asked(&f), ["GET /experimental/v2.0/index.json HTTP/1.1", "GET /api.json HTTP/1.1"]);
    }
    // 写着别的路径的，那里就是整份，只问它。
    let f = serve(move |_, _| page("200 OK", whole));
    assert_eq!((list(&f, "/mirror/all.json"), asked(&f)), (Ok(old), vec!["GET /mirror/all.json HTTP/1.1".into()]));
    for body in ["{}", "<html>没有😀</html>", &whole[..60], r#"{"error":{"message":"没有"}}"#] {
        let body = body.to_owned();
        let f = serve(move |_, _| page("200 OK", &body));
        assert_eq!(list(&f, ""), Err("the model catalog is not valid".into()));
    }
}
