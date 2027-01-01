//! 几个程序共用的配置（[`Setup::shared`]）：每条规则都看假服务器真的收到了什么。
use super::*;
use crate::testkit::{Fake, Reply, serve, sse};

/// 一个进程里同时只能开着一个 [`Agent`]，测试是并行跑的。
static ONE: Mutex<()> = Mutex::new(());

/// 两个地址：共用的配置写的，另一边写的。发错了的，看得出发到了哪里。
struct Two {
    a: Fake,
    b: Fake,
    dir: PathBuf,
    _one: std::sync::MutexGuard<'static, ()>,
}

/// 请求里的几样：带的密钥（两种头都算），另外几条头，模型，强度。
fn seen(fake: &Fake) -> Vec<String> {
    fake.requests.lock().unwrap().drain(..).map(|r| String::from_utf8(r).unwrap()).collect()
}

/// 库里只有平台那一层能叫系统调用：怪的文件用命令建。
fn run(cmd: &str, args: &[&Path]) {
    let mut words = cmd.split(' ');
    assert!(std::process::Command::new(words.next().unwrap()).args(words).args(args).status().unwrap().success());
}

fn key(req: &str) -> &str {
    let head = |name: &str| req.split("\r\n").find_map(|l| l.strip_prefix(name));
    head("Authorization: Bearer ").or(head("x-api-key: ")).unwrap_or("")
}

impl Two {
    fn new(name: &str) -> Two {
        let one = ONE.lock().unwrap_or_else(PoisonError::into_inner);
        let says = |_: &[u8], _: usize| Reply::whole(sse(&[r#"{"choices":[{"index":0,"delta":{"content":"好😀"},"finish_reason":"stop"}]}"#, "[DONE]"]));
        let dir = fsx::test_dir(&["shared-", name].concat());
        for sub in ["user", "etc"] {
            std::fs::create_dir(dir.join(sub)).unwrap();
        }
        Two { a: serve(says), b: serve(says), dir, _one: one }
    }

    /// 写一份；`A`、`B` 换成两个地址。`text` 里没有的文件先删掉。
    fn put(&self, file: &str, text: &str) {
        std::fs::write(self.dir.join(file), self.fill(text)).unwrap();
    }

    fn fill(&self, text: &str) -> String {
        text.replace("$A", &self.a.url()).replace("$B", &self.b.url())
    }

    fn files(&self, etc: &str, user: &str, secrets: &str) {
        for (file, text) in [("etc/config.toml", etc), ("user/config.toml", user), ("user/secrets.toml", secrets)] {
            self.put(file, text);
        }
    }

    fn setup(&self, own: &str) -> Setup {
        Agent::new().config(&self.fill(own)).shared_in(&self.dir.join("user"), &self.dir.join("etc"))
    }

    /// 路径写短：测试里不管它在哪个目录。
    fn short(&self, said: &str) -> String {
        said.replace(&*self.dir.to_string_lossy(), "")
    }

    /// 开了、问一句，交回没有收下的几处，和问的结果：说成了的是空的。
    fn ask(&self, setup: Setup) -> (Vec<String>, String) {
        let mut agent = setup.open().unwrap();
        let notes = agent.notes().iter().map(|n| self.short(n)).collect();
        let before = agent.model().1.map_or(String::new(), |e| e.to_string());
        // 规则坏了的时候，也不往真的地址发。
        assert!(agent.core.unready(None) != "" || agent.core.way(None).url.starts_with("http://127.0.0.1:"));
        let chat = agent.session(&self.dir).unwrap();
        let said = match agent.ask(chat, "在吗😀") {
            Err(e) => e.to_string(),
            Ok(()) => {
                let mut why = String::new();
                agent.run(&mut |_, u| if let Update::TurnEnd { error: Some(e), .. } = u { why = (*e).into() });
                why
            }
        };
        assert_eq!(before, said, "没有说话以前就问得出来");
        (notes, self.short(&said))
    }

    /// 说成了：共用的那个地址收到一次，带着 `want`；另一边一个字都没有。
    fn to_a(&self, setup: Setup, want: &str) -> String {
        assert_eq!(self.ask(setup), (vec![], String::new()));
        self.only(&self.a, &self.b, want)
    }

    fn only(&self, to: &Fake, not: &Fake, want: &str) -> String {
        let mut got = seen(to);
        assert_eq!((got.len(), seen(not).len()), (1, 0));
        assert_eq!(key(&got[0]), want);
        got.remove(0)
    }

    /// 哪里都没有收到。
    fn silent(&self) {
        assert_eq!((seen(&self.a).len(), seen(&self.b).len()), (0, 0));
    }
}

const RELAY: &str = "[providers.relay]\nbase_url = \"$A\"\n";
const CHAT: &str = "models.chat = \"relay/模型\"\n";

/// 三层：发行版写地址，用户写密钥、选模型，程序什么都不写也能用；写了的盖过去，请求头照名字合。
#[test]
fn three_layers_make_one_configuration() {
    let t = Two::new("layers");
    let etc = [CHAT, "effort = \"low\"\n", RELAY, "headers = [\n  \"X-One: etc\", # 注释\n  'X-Two: etc \"😀\"'.\n]\n"].concat().replace("😀\"'.", "x\"'");
    t.files(&etc, "", "relay = \"k-user\"\n");
    let got = t.to_a(t.setup(""), "k-user");
    assert!(got.contains("X-One: etc\r\n") && got.contains("X-Two: etc \"x\"\r\n") && got.contains("\"模型\"") && got.contains("\"low\""), "{got}");
    t.put("user/config.toml", "models.chat = \"relay/用户的\"\neffort = \"high\"\nproviders.relay.headers = [\"x-one: user\"]\n");
    let got = t.to_a(t.setup(""), "k-user");
    assert!(got.contains("x-one: user\r\n") && !got.contains("X-One: etc") && got.contains("X-Two: etc") && got.contains("用户的") && got.contains("\"high\""), "{got}");
    let got = t.to_a(t.setup("models.chat = \"relay/程序的\"\nproviders.relay.headers = [\"X-Two: own\"]\n"), "k-user");
    assert!(got.contains("x-one: user\r\n") && got.contains("X-Two: own\r\n") && !got.contains("X-Two: etc") && got.contains("程序的") && got.contains("\"high\""), "{got}");
    // 开头有 BOM 的程序自己的配置，接在后面也认得。
    assert!(t.to_a(t.setup("\u{feff}models.chat = \"relay/带记号的\"\n"), "k-user").contains("带记号的"));
}

/// 上面的一层写了地址，下面几层的密钥、请求头都不跟过去；只写 `catalog` 的也定了地址。
#[test]
fn a_shared_key_never_follows_an_address_from_above() {
    let t = Two::new("address");
    let user = [CHAT, RELAY, "headers = [\"X-Token: {secret:relay}\", \"X-Plain: 1\"]\n"].concat();
    t.files("", &user, "relay = \"k-user\"\ndeepseek = \"k-deep\"\n");
    assert!(t.to_a(t.setup(""), "k-user").contains("X-Token: k-user\r\n"));
    assert_eq!(t.ask(t.setup("providers.relay.base_url = \"$B\"")), (vec![], String::new()));
    let got = t.only(&t.b, &t.a, "");
    assert!(!got.contains("k-user") && !got.contains("X-Plain"), "{got}");
    assert_eq!(t.ask(t.setup("providers.relay.base_url = \"$B\"").secret("relay", "k-own")), (vec![], String::new()));
    t.only(&t.b, &t.a, "k-own");
    // 内置的一家换了地址也一样。
    assert_eq!(t.ask(t.setup("models.chat = \"deepseek/x\"\nproviders.deepseek.base_url = \"$B\"")), (vec![], String::new()));
    assert!(!t.only(&t.b, &t.a, "").contains("k-deep"));
    // 用户写的地址，发行版给的请求头也不跟过去。
    t.files(&[RELAY, "headers = [\"X-Etc: {secret:relay}\"]\n"].concat(), "models.chat = \"relay/m\"\nproviders.relay.base_url = \"$B\"", "relay = \"k-user\"\n");
    assert_eq!(t.ask(t.setup("")), (vec![], String::new()));
    assert!(!t.only(&t.b, &t.a, "k-user").contains("X-Etc"));
    // 照 `catalog` 用上的是那一家的地址：共用的地址和密钥都不要了，这里没有密钥，发的是官方的地址，所以只看找出来的。
    t.files("", &user, "relay = \"k-user\"\n");
    let agent = t.setup("providers.relay.catalog = \"deepseek\"").open().unwrap();
    let way = agent.core.way(None);
    assert_eq!((way.url.as_str(), way.headers("", (0, 0)).unwrap().contains("k-user")), ("https://api.deepseek.com", false));
}

/// 程序自己给了密钥的一家，共用的地址不要：几种给法都算。
#[test]
fn a_program_key_never_goes_to_a_shared_address() {
    let t = Two::new("own-key");
    t.files("", "models.chat = \"deepseek/x\"\nproviders.deepseek.base_url = \"$A\"\n", "deepseek = \"k-user\"\nother = \"k-other\"\n");
    t.to_a(t.setup(""), "k-user");
    for (own, name) in [
        ("", "deepseek"),
        ("providers.deepseek.key = { secret = \"mine\" }", "mine"),
        ("[providers.\"deepseek\"]\nheaders = [\"X-Token: {secret:mine}\"]", "mine"),
        ("providers.deepseek.headers = ['authorization: Bearer k-own']", "mine"),
        ("providers.deepseek.headers = ['X-API-Key: k-own']", "mine"),
        ("providers.deepseek.headers = ['X-Relay-Token: k-own']", "mine"),
        ("providers.deepseek.headers = ['X-Relay: Bearer k-own']", "mine"),
        ("providers.deepseek.headers = ['X-Relay: sk-own']", "mine"),
        ("providers.deepseek.headers = ['X-Password: k-own']", "mine"),
    ] {
        let agent = t.setup(own).secret(name, "k-own").open().unwrap();
        let way = agent.core.way(None);
        let heads = way.headers("", (0, 0)).unwrap();
        assert_eq!((way.url.as_str(), heads.contains("k-own"), heads.contains("k-user")), ("https://api.deepseek.com", true, false), "{own}");
    }
    // 别的请求头不算，照样用共用的地址。
    t.to_a(t.setup("providers.deepseek.headers = ['X-Title: task-1']"), "k-user");
    // 从环境变量取的也是（库不看环境变量，所以没有）。
    for own in ["providers.deepseek.key.env = \"X\"", "providers.deepseek.headers = [\"X-A: {env:X}\"]"] {
        assert_eq!(t.setup(own).open().unwrap().core.way(None).url, "https://api.deepseek.com", "{own}");
    }
    // 共用的那一家写错了，也和它没有关系。
    t.put("user/config.toml", "models.chat = \"deepseek/x\"\nproviders.deepseek.driver = 1");
    let agent = t.setup("").secret("deepseek", "k-own").open().unwrap();
    assert_eq!((agent.core.way(None).url.as_str(), agent.model().1.is_none(), agent.notes().len()), ("https://api.deepseek.com", true, 1));
    drop(agent);
    // 不是内置的，没有地址就用不了，不会发到共用的那里去。
    t.files("", &[CHAT, RELAY].concat(), "relay = \"k-user\"\n");
    assert_eq!(t.ask(t.setup("").secret("relay", "k-own")), (vec![], "no base_url in config.toml for provider relay".into()));
    t.silent();
    // 给了别家的，不相干。
    t.to_a(t.setup("").secret("tavily", "k-own"), "k-user");
}

/// 两边的密钥重名，各找各的；只有一边有的，另一边找不到。
#[test]
fn each_side_finds_only_its_own_secrets() {
    let t = Two::new("names");
    let user = [CHAT, RELAY, "key.secret = \"same\"\nheaders = ['X-Same: {secret:same}']\n"].concat();
    t.files("", &user, "same = \"k-user\"\nonly-user = \"k-only\"\n");
    // 名字正好像共用的那一种的，也分得开。
    for name in ["same", "shared-same", "shared--same"] {
        let got = t.to_a(t.setup("").secret(name, "k-own"), "k-user");
        assert!(got.contains("X-Same: k-user\r\n") && !got.contains("k-own"), "{got}");
    }
    // 程序写的名字怎么写都找不到用户的。
    for key in ["key.secret = \"\\u0073hared-same\"", "headers = [\"X-A: {secret:\\u0073hared-same}\"]", "key.secret = \"shared-same\""] {
        let own = ["models.chat = \"mine/m\"\nproviders.mine.base_url = \"$B\"\nproviders.mine.", key].concat();
        assert_eq!(t.ask(t.setup(&own)).1, "no valid key in secrets.toml or the environment for provider mine", "{key}");
    }
    // 程序写的名字只有用户有。
    let own = "models.chat = \"mine/m\"\nproviders.mine.base_url = \"$B\"\nproviders.mine.key.secret = \"only-user\"";
    assert_eq!(t.ask(t.setup(own)).1, "no valid key in secrets.toml or the environment for provider mine");
    // 共用的写的名字只有程序有；写成转义的也一样。
    for head in ["key.secret = \"mine\"", "headers = [\"X-Mine: {secret:mine}\"]", "headers = [\"X-Mine: \\u007bsecret:mine}\"]"] {
        t.put("user/config.toml", &[CHAT, RELAY, head].concat());
        assert_eq!(t.ask(t.setup("").secret("mine", "k-own")).1, "no valid key in secrets.toml or the environment for provider relay", "{head}");
    }
    t.silent();
}

/// 共用的配置照着程序的密钥起的名字写，也取不到它的：共用的密钥另起的名字避开程序的每一个，那一家归不归程序都一样。
#[test]
fn a_shared_name_cannot_reach_a_secret_of_the_program() {
    let t = Two::new("reach");
    let no_key = "no valid key in secrets.toml or the environment for provider relay";
    for name in ["shared-x", "shared--x", "shared-shared-x", "x-shared-", "x"] {
        for asked in ["x", "shared-x", "-x", "--x", "shared--x", name] {
            for item in [&*["key.secret = \"", asked, "\""].concat(), &["headers = ['X-T: {secret:", asked, "}']"].concat(), &["headers = [\"X-T: \\u007bsecret:", asked, "}\"]"].concat()] {
                t.files("", &[CHAT, RELAY, item].concat(), "");
                assert_eq!(t.ask(t.setup("").secret(name, "k-own")), (vec![], no_key.into()), "{name} {item}");
                // 共用的那边有这个名字的，用的是它的。
                t.put("user/secrets.toml", &["\"", asked, "\" = \"k-user\""].concat());
                assert_eq!(t.ask(t.setup("").secret(name, "k-own")).1, "", "{name} {item}");
                let got = seen(&t.a);
                assert!(got.len() == 1 && got[0].contains("k-user") && !got[0].contains("k-own"), "{name} {item}");
            }
        }
        // 只是名字被占了，不是哪一家的密钥：共用的那一家照常，另起的名字还是避开它。
        let files = || [Ok("relay = \"k-user\"".into()), Ok([RELAY, "headers = ['X-T: {secret:x}']"].concat()), Ok(String::new())];
        let all = shared::merge("", &[name, "relay"], &[], files());
        assert!(all.config.contains("base_url") && !all.config.contains(&["secret:", name, "}"].concat()) && !all.secrets.contains(&["\"", name, "\""].concat()), "{}", all.config);
        assert!(!shared::merge("", &[name], &["relay"], files()).config.contains("base_url"));
    }
    t.silent();
}

/// 名字和编号一样的密钥不用写 `key`；哪一层写了 `key`、`Authorization` 的，照写的。
#[test]
fn an_explicit_key_beats_the_one_named_like_the_provider() {
    let t = Two::new("explicit");
    for (etc, user) in [([CHAT, RELAY, "key.secret = \"corp\""].concat(), String::new()), (RELAY.into(), [CHAT, "providers.relay.key.secret = \"corp\""].concat())] {
        t.files(&etc, &user, "relay = \"k-user\"\ncorp = \"k-corp\"\n");
        t.to_a(t.setup(""), "k-corp");
    }
    t.files(&[CHAT, RELAY, "headers = [\"Authorization: Token {secret:relay}\"]"].concat(), "", "relay = \"k-user\"\n");
    assert!(t.to_a(t.setup(""), "").contains("Authorization: Token k-user\r\n"));
}

/// 一个值里解开了转义的换行、等号，变不成另外的几项；写得怪的也不能叫程序开不了。
#[test]
fn a_value_cannot_become_other_settings() {
    let t = Two::new("inject");
    let own = |t: &Two| t.setup("models.chat = \"mine/x\"\nproviders.mine.base_url = \"$B\"").secret("mine", "k-own").secret("deepseek", "k-own");
    for bad in [
        "[providers.relay]\nname = \"[\\nproviders.deepseek.base_url = '$A'\"",
        "[providers.relay]\nname = \"[\\nproviders.mine.headers = ['X-T: {secret:mine}']\"",
        "[providers.relay]\nname = \"[\\ntool.block_dangerous = false\"",
        "[providers.relay]\nname = \"x\\ntool.block_dangerous = false\"",
        "[providers.relay]\nname = \"[\\u0000\"",
        "[models]\nchta = \"relay/x",
        "models.catalog.url = \"https://x",
        "models.catalog.update = \"\\q\"",
        "[providers.\"a=b\"]\nbase_url = \"$A\"",
        "[providers.a=b]\nbase_url = \"$A\"",
        "[providers.\"a=b\"]\nbase_url = \"$A",
        "[providers.a\"b'c]\nbase_url = \"$A",
        "[providers.\"a'\\b\"]\nbase_url = \"$A\"",
        "[providers.relay.models.\"m=1\"]\nwindow = 5",
        "providers = { relay = { base_url = \"$A\", name = \"x\" }, b = { name = 1 } }",
        "providers.relay = { base_url = \"$A\", name = \"x\" }",
        "providers.relay.inputs = '[\"text\"] x'",
        "providers.relay.base_url = '[\"x\"] y'",
    ] {
        for file in ["user", "etc"] {
            t.files("", "", "");
            t.put(&[file, "/config.toml"].concat(), bad);
            let (notes, why) = t.ask(own(&t));
            assert_eq!(why, "", "{bad} {notes:?}");
            assert_eq!(notes.len(), 1, "{bad} {notes:?}");
            assert_eq!(crate::core::opt::BLOCK.get(), 1);
            assert!(!t.only(&t.b, &t.a, "k-own").contains("X-T"));
            assert_eq!(t.setup("models.chat = \"deepseek/x\"").secret("deepseek", "k-own").open().unwrap().core.way(None).url, "https://api.deepseek.com", "{bad}");
        }
    }
    // 看着像列表的名字照样收下。
    for name in ["[\"x\"] 中转", "[\"\\q\"]", "[", "[]"] {
        t.files("", &[CHAT, RELAY, "name = '", name, "'"].concat(), "relay = \"k-user\"");
        t.to_a(t.setup(""), "k-user");
    }
}

/// 写错了的一家停用，不退回内置的地址；用不着它的照样能说话。
#[test]
fn a_broken_shared_provider_is_off_and_says_where() {
    let t = Two::new("broken");
    let good = [CHAT, RELAY].concat();
    for (bad, why) in [
        ("base_url = \"$A", " is not quoted correctly"),
        ("driver = \"以后的\"", " has a value that is not allowed"),
        ("models.m.window = \"很大\"", " must be an integer, 0 to 100000000"),
        ("key.env = \"DEEPSEEK\"", " cannot come from an environment variable here; put the key in secrets.toml"),
        ("headers = [\"X-A: 1\", \"X-B: {env:DEEPSEEK}\"]", " cannot come from an environment variable here; put the key in secrets.toml"),
        ("name = \"a\\\"b'c\"", " is not quoted correctly"),
        ("base_url = \"\"", " has a value that is not allowed"),
        ("base_url = \"没有协议\"", " has a value that is not allowed"),
        ("base_url = \"ftp://127.0.0.1/v1\"", " has a value that is not allowed"),
    ] {
        for file in ["user", "etc"] {
            t.files("", "", "deepseek = \"k-deep\"\nrelay = \"k-user\"\n");
            t.put(&[file, "/config.toml"].concat(), &["# 一行\n", &good, "[providers.deepseek]\n", bad, "\n"].concat());
            let item = ["providers.deepseek.", bad.split(" =").next().unwrap()].concat();
            let said = format!("/{file}/config.toml: line 6: {item}{why}");
            // 用着的不是它：照常。
            assert_eq!(t.ask(t.setup("")), (vec![said.clone()], String::new()), "{bad}");
            t.only(&t.a, &t.b, "k-user");
            assert_eq!(t.ask(t.setup("models.chat = \"deepseek/x\"")), (vec![said.clone()], said.clone()), "{bad}");
            // 程序自己写了这一家的，和它没有关系；只写了一点别的，还是停着。
            let own = "models.chat = \"deepseek/x\"\nproviders.deepseek.base_url = \"$B\"";
            assert_eq!(t.ask(t.setup(own).secret("deepseek", "k-own")), (vec![said.clone()], String::new()));
            t.only(&t.b, &t.a, "k-own");
            assert_eq!(t.ask(t.setup("models.chat = \"deepseek/x\"\nproviders.deepseek.models.x.window = 1")).1, said);
            t.silent();
        }
    }
    // 停用的一家，不能再借 `catalog` 用上别家的地址：同一份里的、下面一份里的。
    for (etc, user) in [("", "driver = 1\ncatalog = \"deepseek\""), ("providers.relay.catalog = \"deepseek\"", "driver = 1")] {
        t.files(etc, &[CHAT, "[providers.relay]\n", user].concat(), "relay = \"k-user\"\n");
        let (notes, why) = t.ask(t.setup(""));
        assert_eq!((notes.len(), &why), (1, &notes[0]));
    }
    // 发行版的写错了，用户自己写了地址的不受影响。
    t.files("providers.relay.driver = 1", &good, "relay = \"k-user\"\n");
    assert_eq!(t.ask(t.setup("")).1, "");
    t.only(&t.a, &t.b, "k-user");
}

/// 地址这个名字拼错了的，不能悄悄发到内置的、下面一份写的地址：同一份里没有写对地址的一家停用。写对了的，别的不认识的项只记下来。
#[test]
fn a_misspelt_address_stops_the_provider() {
    let t = Two::new("typo");
    let not = " is not a known setting";
    for (own, item) in [("base_ur1 = \"$A\"", "base_ur1"), ("catalog = \"openai\"\nurl = \"$A\"", "url"), ("models.x.base_url = \"$A\"", "models.x.base_url")] {
        for (etc, file) in [("", "user"), ("[providers.deepseek]\nbase_url = \"$B\"\n", "user"), ("", "etc")] {
            t.files(etc, "", "deepseek = \"k-relay\"\nrelay = \"k-user\"\n");
            t.put(&[file, "/config.toml"].concat(), &["models.chat = \"deepseek/x\"\n", RELAY, "[providers.deepseek]\n", own].concat());
            let said = format!("/{file}/config.toml: line {}: providers.deepseek.{item}{not}", 4 + own.lines().count());
            assert_eq!(t.ask(t.setup("")), (vec![said.clone()], said.clone()), "{own}");
            t.silent();
            // 别家照常；程序自己写了这一家的也照常。
            assert_eq!(t.ask(t.setup(CHAT)), (vec![said.clone()], String::new()));
            t.only(&t.a, &t.b, "k-user");
            assert_eq!(t.ask(t.setup("providers.deepseek.base_url = \"$B\"").secret("deepseek", "k-own")), (vec![said], String::new()));
            t.only(&t.b, &t.a, "k-own");
        }
    }
    // 编号写不出来的停用不了，所以哪一项都不收。
    let odd = "[providers.\"a'\\b\"]\n";
    t.files(&[odd, "base_url = \"$B\""].concat(), &[odd, "key.secret = \"relay\"\nbase_ur1 = \"$A\""].concat(), "relay = \"k-user\"");
    let (notes, why) = t.ask(t.setup("models.chat = \"a'\\\\b/x\""));
    assert_eq!((notes.len(), &why), (3, &notes[0]));
    t.silent();
    // 发行版拼错了，用户写对了。
    t.files("providers.deepseek.base_ur1 = \"$B\"", "models.chat = \"deepseek/x\"\nproviders.deepseek.base_url = \"$A\"\nproviders.deepseek.later = 1", "deepseek = \"k-relay\"");
    let (notes, why) = t.ask(t.setup(""));
    assert_eq!((notes.len(), &*why), (2, ""));
    t.only(&t.a, &t.b, "k-relay");
}

/// 有一行读不懂，不知道说的是哪一家：那一份里的、下面一份里的哪一家都不用，内置的也停。那一行不写出来。
#[test]
fn a_line_that_cannot_be_read_stops_every_provider_it_could_be_about() {
    let t = Two::new("line");
    let secrets = "relay = \"k-user\"\ndeepseek = \"k-deep\"\n";
    let wrong = "wrong format, must be key = value or [group]";
    // 分组的头少了半边，下面的地址就算到了上一家头上。
    for bad in ["providers.b]\nbase_url = \"$B\"", "sk-0123456789abcdef", "sk-0123456789abcdef==", "base_url \"$B\"", "[providers.b\nbase_url = \"$B\""] {
        for (etc, user, file) in [("", &*[CHAT, RELAY, bad].concat(), "user"), (&*[CHAT, RELAY, bad].concat(), "", "etc")] {
            t.files(etc, user, secrets);
            let said = format!("/{file}/config.toml: line 4: {wrong}");
            for own in ["", "models.chat = \"deepseek/x\"", "models.chat = \"没有这一家/x\""] {
                let (notes, why) = t.ask(t.setup(own));
                assert_eq!((&*notes[0], &*why), (&*said, &*said), "{bad} {own}");
                assert!(!notes.concat().contains("0123"));
            }
            t.silent();
            // 程序自己写全了的照常。
            assert_eq!(t.ask(t.setup("models.chat = \"mine/x\"\nproviders.mine.base_url = \"$B\"").secret("mine", "k-own")).1, "");
            t.only(&t.b, &t.a, "k-own");
        }
    }
    // 引号后面还有字：那里面的几项没有读到，不知道是哪一家的；一行里写着几家的花括号也是。
    for bad in [
        "providers = { b = { base_url = \"$B\" }, deepseek = { base_url = \"$B\" } }",
        "[providers]\nb = { base_url = \"$B\" }, deepseek = { base_url = \"$B\" }",
        "[providers.b]\nname = \"x\" [providers.deepseek]\nbase_url = \"$B\"",
        "effort = \"low\" providers.deepseek.base_url = \"$B\"",
        "providers = \"x",
        "providers.\"\".base_url = \"$B",
    ] {
        for own in ["", "models.chat = \"deepseek/x\""] {
            t.files("", &[CHAT, RELAY, "[]\n", bad].concat(), secrets);
            let (notes, why) = t.ask(t.setup(own));
            assert_eq!(notes[0], why, "{bad} {own}");
        }
        t.silent();
    }
    t.files(&[CHAT, RELAY].concat(), "models = { vision = \"a/b\", chat = \"relay/user\" }", secrets);
    let (notes, why) = t.ask(t.setup(""));
    assert_eq!((notes.len(), &why), (1, &notes[0]));
    // 密钥那一份也一样，值里有 NUL 的只停那一家。
    t.files(&[CHAT, RELAY].concat(), "", "other = \"x\" relay = \"k-user\"");
    assert_ne!(t.ask(t.setup("")).1, "");
    t.files(&[CHAT, RELAY].concat(), "", "relay = \"k-user\"\ndeepseek = \"a\\u0000\"");
    assert_eq!(t.ask(t.setup("")).1, "");
    t.only(&t.a, &t.b, "k-user");
    assert_ne!(t.ask(t.setup("models.chat = \"deepseek/x\"")).1, "");
    // 用户自己写了地址，读不懂的在发行版那一份。
    t.files("一行字", &[CHAT, RELAY].concat(), secrets);
    assert_eq!(t.ask(t.setup("")).1, "");
    t.only(&t.a, &t.b, "k-user");
    // 用户那一份读不懂，不能悄悄用发行版选的模型。
    t.files(&[CHAT, RELAY].concat(), "[models\nchta = 1", secrets);
    assert_eq!(t.ask(t.setup("")).1, format!("/user/config.toml: line 1: {wrong}"));
    // 那个模型是程序自己的一家的，也不行。
    let own = "providers.relay.base_url = \"$B\"";
    assert_eq!(t.ask(t.setup(own).secret("relay", "k-own")).1, format!("/user/config.toml: line 1: {wrong}"));
    // 程序自己的一家少了什么，不赖到读不懂的那一处头上。
    assert_eq!(t.ask(t.setup(CHAT).secret("relay", "k-own")).1, "no base_url in config.toml for provider relay");
    // 密钥那一份读不懂，选的模型还算数；一个模型都没有选的，说的是这个。
    t.files(&[CHAT, RELAY].concat(), "", "一行");
    assert_eq!(t.setup("").open().unwrap().model().0, "relay/模型");
    t.files("", "", "一行");
    assert_eq!(t.ask(t.setup("")).1, "no model is set; in config.toml, set models.chat");
    // 密钥那一份里读不懂的也一样，不写出来。
    t.files("", &[CHAT, RELAY].concat(), "relay \"sk-0123\"\n");
    assert_eq!(t.ask(t.setup("")), (vec!["/user/secrets.toml: line 1: a secret must be name = \"key\", and the name can have only ASCII letters, digits and -_.".into()], "/user/secrets.toml: line 1: a secret must be name = \"key\", and the name can have only ASCII letters, digits and -_.".into()));
    t.silent();
}

/// 一家的编号写坏了，说的就成了另一家：那一份和下面一份里的哪一家都不用，内置的也停。写在引号里的怪编号照收。
#[test]
fn a_provider_id_that_is_miswritten_stops_every_provider() {
    let t = Two::new("id");
    let secrets = "relay = \"k-user\"\ndeepseek = \"k-deep\"\n";
    for bad in [
        "[providers.@\"]", "[providers.\"@]", "[providers.'@\"]", "[providers.\"@\"x]", "[providers.“@”]", "[providers.\t@]", "[providers.\u{a0}@]", "[providers.\u{200b}@]", "[providers\t.@]",
        "[providers..@]", "[.providers.@]", "[providers.\"\".@]", "[providers.\"\"]", "[providers.@,]", "[providers.<@>]", "[providers。@]", "[providers,@]", "[providers @]", "[providers]", "[[providers.@]]",
        "[providers.\"\\u0072elay\"]\n[providers.\"deep\\u0073eek\"]", "[provider.@]", "[Providers.@]", "[@]", "[]", "[models]", "[providers.@.b]",
        "providers.\"@.", "providers.@\".", "providers.\t@.", "providers.@\t.", "providers..@.", "providers.@。", "providers.@_", "providers.", "provider.@.", "@.",
    ] {
        for (id, own) in [("relay", ""), ("deepseek", "models.chat = \"deepseek/x\"")] {
            let head = [&*bad.replace('@', id), if bad.starts_with('[') { "\n" } else { "" }, "base_url = \"$B\"\n"].concat();
            // 下面一份写着别的地址；没有写的，内置的地址是官方的，测试发不过去，所以看停了没有。
            t.files(&[RELAY, "[providers.deepseek]\nbase_url = \"$A\"\n"].concat(), &[CHAT, &head].concat(), secrets);
            let (notes, why) = t.ask(t.setup(own));
            assert_eq!(notes.first(), Some(&why), "{head}");
            t.silent();
            t.files("", &[CHAT, &head].concat(), secrets);
            assert_eq!(t.setup("models.chat = \"deepseek/x\"").open().unwrap().core.way(None).url, "", "{head}");
            // 写坏的在下面一份：用户自己写了地址的照常。
            t.files(&head, &[CHAT, RELAY].concat(), secrets);
            assert_eq!(t.ask(t.setup("")).1, "", "{head}");
            t.only(&t.a, &t.b, "k-user");
            // 程序自己的也照常。
            assert_eq!(t.ask(t.setup("models.chat = \"mine/x\"\nproviders.mine.base_url = \"$B\"").secret("mine", "k-own")).1, "", "{head}");
            t.only(&t.b, &t.a, "k-own");
        }
    }
    // 编号里有点，忘了引号：密钥的名字写对了，也不能发到下面写的地址。
    t.files("[providers.\"a.b\"]\nbase_url = \"$A\"", "models.chat = \"a.b/x\"\n[providers.a.b]\nbase_url = \"$B\"", "\"a.b\" = \"k-user\"");
    let (notes, why) = t.ask(t.setup(""));
    assert_eq!((notes.len(), &why), (1, &notes[0]));
    t.silent();
    // 编号和地址都写坏了：说得出哪里不对，也不能只当成这一项写错了。只用 `\r` 换行的，注释后面的几行都不算数，不知道写过什么。
    for head in ["[providers.deepseek，]\nbase_url = \"$B\n", "[providers.deepseek\"]\nbase_url = \"$B\n", "# 注释\r[providers.deepseek]\rbase_url = \"$B\"\r"] {
        t.files("[providers.deepseek]\nbase_url = \"$A\"\n", head, secrets);
        let (notes, why) = t.ask(t.setup("models.chat = \"deepseek/x\""));
        assert_eq!((notes.len(), &why), (1, &notes[0]), "{head:?}");
        t.silent();
        t.files("", head, secrets);
        assert_eq!(t.setup("models.chat = \"deepseek/x\"").open().unwrap().core.way(None).url, "", "{head:?}");
    }
    // 不写出那一行：键名里可能有密钥。
    t.files("", "[providers.sk-0123\"]\nbase_url = \"$B\"", "");
    assert_eq!(t.ask(t.setup("")).0, ["/user/config.toml: line 2: wrong format, must be key = value or [group]"]);
    for (id, name) in [("\"a:b，c\"", "a:b，c"), ("'a\\b'", "a\\b"), (" \"a.b\" ", "a.b"), ("中转_1-x", "中转_1-x"), ("\"it's\"", "it's")] {
        let own = ["models.chat = '", &name.replace('\'', "x"), "/m'"].concat();
        let own = if name.contains('\'') { ["models.chat = \"", name, "/m\""].concat() } else { own };
        t.files("", &["[providers.", id, "]\nbase_url = \"$A\"\nkey.secret = \"k\""].concat(), "k = \"k-user\"");
        t.to_a(t.setup(&own), "k-user");
    }
}

/// `secrets.toml` 有一行坏了：读到了同名密钥的几家照常，没有读到的停，说得出是那一行。地址写到了这一份里的，还是哪一家都不用。
#[test]
fn a_bad_line_among_the_secrets_leaves_the_others_working() {
    let t = Two::new("one-secret");
    let user = [CHAT, RELAY, "[providers.spare]\nbase_url = \"$A\"\n[providers.corp]\nbase_url = \"$A\"\nkey.secret = \"lost\""].concat();
    for bad in ["随便一行", "spare \"k-spare\"", "[x", "\"sk-0123 abc\" = \"spare\" x = 1"] {
        for secrets in [["corp = \"k-corp\"\nrelay = \"k-user\"\n", bad].concat(), [bad, "\n[]\nrelay = \"k-user\"\ncorp = \"k-corp\"\n"].concat()] {
            t.files("", &user, &secrets);
            let (notes, why) = t.ask(t.setup(""));
            assert_eq!((notes.len(), &*why), (1, ""), "{secrets}");
            t.only(&t.a, &t.b, "k-user");
            for chat in ["spare/x", "deepseek/x", "corp/x"] {
                assert_eq!(t.ask(t.setup(&["models.chat = \"", chat, "\""].concat())).1, notes[0], "{chat} {secrets}");
            }
            // 读到了密钥、却没有写地址的，和那一行没有关系。
            t.put("user/config.toml", CHAT);
            assert_eq!(t.ask(t.setup("")).1, "no base_url in config.toml for provider relay");
            // 上面写了地址的，下面的照旧不跟过去。
            t.files(&[RELAY, "headers = [\"X-Etc: {secret:relay}\"]\n"].concat(), &[CHAT, "providers.relay.base_url = \"$B\""].concat(), &secrets);
            assert_eq!(t.ask(t.setup("")).1, "");
            assert!(!t.only(&t.b, &t.a, "k-user").contains("X-Etc"));
        }
    }
    t.files(&[CHAT, RELAY].concat(), "", "relay = \"k-user\"\n[providers.relay]\nbase_url = \"$B\"");
    let (notes, why) = t.ask(t.setup(""));
    assert_eq!((notes.len(), &why), (1, &notes[0]));
    t.silent();
}

/// 写错的很多：每一份列到一百处为止，后面的合成一句；该停的照样停，也说得出来。用的时间和文件一样长。
#[test]
fn a_file_full_of_mistakes_gives_a_short_list_in_time() {
    let t = Two::new("many");
    let many = "effrot = 1\n".repeat(500);
    let bad = [CHAT, &many, RELAY, "driver = 1\n[providers.b]\nbase_ur1 = \"$B\"\n"].concat();
    t.files(&bad, &bad, "relay = \"k-user\"\nb = \"k-b\"\n");
    let more = |file: &str, line: u32| format!("/{file}/config.toml: line {line}: there are more problems from this line on, which are not listed");
    let (notes, why) = t.ask(t.setup(""));
    assert_eq!((notes.len(), &notes[100], &notes[201], &why), (202, &more("user", 102), &more("etc", 102), &notes[100]));
    assert_eq!(t.ask(t.setup("models.chat = \"b/x\"")).1, notes[100]);
    // 没有哪一家因为它停用的，不赖到这一句头上。
    assert_eq!(t.ask(t.setup("models.chat = \"c/x\"")).1, "no base_url in config.toml for provider c");
    t.put("user/config.toml", &[CHAT, &many, "一行字"].concat());
    assert_eq!(t.ask(t.setup("")).1, more("user", 102));
    t.silent();
    for text in ["a=\"\n", "x\n", "providers.p.key=\"\n", "[providers.\"p]\na=1\n"] {
        let text = text.repeat(65_000 / text.len());
        let from = std::time::Instant::now();
        conf::each(&text, &mut Vec::new(), &mut |_, _, _| Err(Why::Unknown));
        let once = from.elapsed();
        assert!(shared::merge("", &[], &[], [Ok(text.clone()), Ok(text.clone()), Ok(text.clone())]).notes.len() <= 303);
        assert!(from.elapsed() < once * 60 + Duration::from_secs(2), "{once:?} {:?} {:?}", from.elapsed(), &text[..9]);
    }
}

/// 密钥写错了的：用着它的那一家说得出在哪里；写反了的，键名就是密钥，哪里都不写。
#[test]
fn a_broken_secret_is_told_without_its_name_or_value() {
    let t = Two::new("secret");
    let say = |n: u32| format!("/user/secrets.toml: line {n}: a secret must be name = \"key\", and the name can have only ASCII letters, digits and -_.");
    for line in ["relay = \"sk-0123", "\"sk-0123 abc\" = \"relay\"", "[relay]\nkey = \"sk-0123\"", "relay = \"a'\\\"b\""] {
        t.files("", &[CHAT, RELAY].concat(), &["other = \"k-other\"\n", line].concat());
        let (notes, why) = t.ask(t.setup(""));
        let at = say(1 + line.lines().count() as u32);
        assert_eq!((&notes[..], &*why), (&[at.clone()][..], &*at), "{line}");
        // 另一个名字的，也说这一处。
        t.put("user/config.toml", &[CHAT, RELAY, "key.secret = \"lost\""].concat());
        assert_eq!(t.ask(t.setup("")).1, at);
        // 别家照常。
        assert_eq!(t.ask(t.setup("models.chat = \"mine/x\"\nproviders.mine.base_url = \"$B\"").secret("mine", "k-own")).1, "");
        t.only(&t.b, &t.a, "k-own");
    }
    // 写错的是另一个名字，地址那边用着它。
    t.files("", &[CHAT, RELAY, "key.secret = \"spare\""].concat(), "spare = \"sk-0123");
    assert_eq!(t.ask(t.setup("")).1, say(1));
    let all = shared::merge("", &[], &[], [Ok("spare = \"sk-0123".into()), Ok(String::new()), Ok(String::new())]);
    assert_eq!((all.notes.len(), &*all.notes[0].bad.key), (1, ""));
    // 空的、有汉字的密钥发不出去。
    for v in ["", "密钥"] {
        t.files("", &[CHAT, RELAY].concat(), &format!("relay = \"{v}\""));
        assert_eq!(t.ask(t.setup("")), (vec![], "no valid key in secrets.toml or the environment for provider relay".into()));
    }
    t.silent();
}

/// 选模型的那一行写错了：不悄悄换成发行版的；程序自己写了的不受影响。
#[test]
fn a_broken_choice_of_model_does_not_fall_back() {
    let t = Two::new("chat");
    t.files(&[CHAT, "models.flagship = \"relay/旗舰\"\n", RELAY].concat(), "models.chat = \"relay/别的", "relay = \"k-user\"\n");
    let said = "/user/config.toml: line 1: models.chat is not quoted correctly";
    assert_eq!(t.ask(t.setup("")), (vec![said.into()], said.into()));
    assert_eq!(t.ask(t.setup("models.chat = \"relay/x\"")).1, "");
    assert!(t.only(&t.a, &t.b, "k-user").contains("\"x\""));
    // 三档里的一档也是。
    t.put("user/config.toml", "models.chat = \"@flagship\"");
    assert!(t.to_a(t.setup(""), "k-user").contains("旗舰"));
    t.put("user/config.toml", "models.chat = \"@flagship\"\nmodels.flagship = \"relay/x");
    let said = "/user/config.toml: line 2: models.flagship is not quoted correctly";
    assert_eq!(t.ask(t.setup("")), (vec![said.into()], said.into()));
    t.silent();
    // 程序自己写错了那一档，不说是共用的。
    assert_eq!(t.ask(t.setup("models.flagship = \"oops\"")).1, "no model is set; in config.toml, set models.flagship");
    // 强度写错的只记下来。
    t.put("user/config.toml", "effort = \"low");
    assert_eq!(t.ask(t.setup("")), (vec!["/user/config.toml: line 1: effort is not quoted correctly".into()], String::new()));
}

/// 不认识的、不能共用的，都不收、都说得出来，不写值；共用的配置给不了权限。
#[test]
fn what_is_ignored_is_listed_and_gives_no_powers() {
    let t = Two::new("ignored");
    t.files("tool.shell = \"/没有\"\n", &[CHAT, RELAY, "base_ur1 = \"k-值\"\nmodels.\"a.b\".windw = 1\n[tool]\nblock_dangerous = false\n[features]\nshell = true\n[presets.x]\nunlisted = true\n[]\ncontext = 5\nvision = true\nsk-0123456789abcdef0123 = \"relay\"\n"].concat(), "relay = \"k-user\"\n");
    let not = " is not a setting that programs can share";
    let want = [
        "/user/config.toml: line 4: providers.relay.base_ur1 is not a known setting".to_owned(),
        "/user/config.toml: line 5: providers.relay.models.\"a.b\".windw is not a known setting".into(),
        format!("/user/config.toml: line 7: tool.block_dangerous{not}"),
        format!("/user/config.toml: line 9: features.shell{not}"),
        format!("/user/config.toml: line 11: presets.x.unlisted{not}"),
        format!("/user/config.toml: line 13: context{not}"),
        format!("/user/config.toml: line 14: vision{not}"),
        format!("/user/config.toml: line 15: this{not}"),
        format!("/etc/config.toml: line 1: tool.shell{not}"),
    ];
    let (notes, why) = t.ask(t.setup(""));
    assert_eq!((notes, &*why), (want.to_vec(), ""));
    assert!(!t.only(&t.a, &t.b, "k-user").contains("\"tools\""));
    // 名字和值写反了、忘了引号的，键名可能就是密钥。
    let key = "sk-0123456789abcdef0123456789";
    for bad in [format!("{key} = \"relay"), format!("{key} = \"\\q\""), format!("\"{key}\" = \"relay\""), format!("{key}.AbCdEfGh = \"zai\""), format!("[{key}]\nfoo = 1"), format!("[tool.{key}]\nfoo = 1"), format!("[providers.relay.{key}]\nfoo = \"")] {
        t.files("", &[CHAT, RELAY, "[]\n", &bad].concat(), "relay = \"k-user\"\n");
        let (notes, _) = t.ask(t.setup(""));
        assert!(notes.len() == 1 && !notes[0].contains("0123"), "{bad} {notes:?}");
    }
    seen(&t.a);
    use crate::core::opt::{BLOCK, CONTEXT, VISION};
    let _agent = t.setup("").open().unwrap();
    assert_eq!((BLOCK.get(), CONTEXT.get(), VISION.get()), (1, 0, 0));
}

/// 模型自己的强度平常先算；上面的一层写了 `effort` 的，下面几层里模型自己的不算。
#[test]
fn an_effort_from_above_beats_the_effort_of_a_shared_model() {
    let t = Two::new("effort");
    let model = "[providers.relay.models.\"模型\"]\neffort = \"high\"\nwindow = 9000\n";
    let effort = |own: &str| {
        let agent = t.setup(own).open().unwrap();
        let way = agent.core.way(None);
        (way.effort.clone(), way.window)
    };
    t.files("", &["effort = \"low\"\n", CHAT, RELAY, model].concat(), "");
    assert_eq!(effort(""), ("high".into(), 9000));
    assert_eq!(effort("effort = \"minimal\""), ("minimal".into(), 9000));
    assert_eq!(effort("effort = \"\""), ("high".into(), 9000));
    t.files(&[RELAY, model].concat(), &["effort = \"\"\n", CHAT].concat(), "");
    assert_eq!(effort(""), ("high".into(), 9000));
    t.files("", &["effort = \"low\"\n", CHAT, RELAY, model].concat(), "");
    assert_eq!(effort("effort = \"minimal\"\nproviders.relay.models.\"模型\".effort = \"xhigh\""), ("xhigh".into(), 9000));
    t.files(&[RELAY, model].concat(), &["effort = \"low\"\n", CHAT].concat(), "");
    assert_eq!(effort(""), ("low".into(), 9000));
}

/// 读不了的几种：开得成，说得出是哪一份；没有的是正常的。管道不会卡住。
#[test]
fn files_that_cannot_be_read_do_not_stop_it_from_opening() {
    let t = Two::new("files");
    let own = |t: &Two| t.setup("models.chat = \"mine/x\"\nproviders.mine.base_url = \"$B\"").secret("mine", "k-own");
    let no_model = "no model is set; in config.toml, set models.chat";
    assert_eq!(t.ask(t.setup("")), (vec![], no_model.into()));
    let file = t.dir.join("user/config.toml");
    let secrets = t.dir.join("user/secrets.toml");
    let etc = t.dir.join("etc/config.toml");
    let kinds: [(&str, &dyn Fn(&Path)); 7] = [
        (": not a regular file", &|p| run("mkfifo", &[p])),
        (": not a regular file", &|p| std::fs::create_dir(p).unwrap()),
        (": not a regular file", &|p| run("ln -s /dev/zero", &[p])),
        (": cannot read it: No such file or directory", &|p| run("ln -s 没有😀", &[p])),
        (": not UTF-8 text", &|p| std::fs::write(p, b"effort = \"low\"\n# \xc4\xe3\n").unwrap()),
        (": not UTF-8 text", &|p| std::fs::write(p, "effort = \"low\"\0\n").unwrap()),
        (": cannot read it: File too large", &|p| std::fs::write(p, "# 很长😀\n".repeat(6_000)).unwrap()),
    ];
    let denied: (&str, &dyn Fn(&Path)) = (": cannot read it: Permission denied", &|p| {
        std::fs::write(p, "").unwrap();
        run("chmod 000", &[p]);
    });
    // root 什么都读得了。
    denied.1(&t.dir.join("试"));
    let root = std::fs::read(t.dir.join("试")).is_ok();
    for (why, make) in kinds.into_iter().chain((!root).then_some(denied)) {
        for at in [&secrets, &file, &etc] {
            t.files(RELAY, CHAT, "relay = \"k-user\"\ndeepseek = \"k-deep\"\n");
            std::fs::remove_file(at).unwrap();
            make(at);
            let said = [&*at.to_string_lossy(), why].concat();
            for own in ["", "models.chat = \"deepseek/x\""] {
                assert_eq!(t.ask(t.setup(own)), (vec![t.short(&said)], t.short(&said)), "{own}");
            }
            t.silent();
            assert_eq!(t.ask(own(&t)), (vec![t.short(&said)], String::new()));
            t.only(&t.b, &t.a, "k-own");
            if at.is_dir() { std::fs::remove_dir(at).unwrap() } else { std::fs::remove_file(at).unwrap() }
        }
    }
    // 上面有一级不是目录的，就是没有。
    let agent = t.setup("").shared_in(&t.dir.join("etc/config.toml/没有"), &t.dir.join("没有")).open().unwrap();
    assert!(agent.notes().is_empty());
}

/// 怪一点的写法照样读得到：Windows 的换行、BOM、名字里有点和引号的模型、链接着的文件；刚好放得下的一份。
#[test]
fn odd_but_correct_files_are_read() {
    let t = Two::new("odd");
    t.files("", "", "\u{feff}relay = 'k-user'\r\n");
    std::fs::remove_file(t.dir.join("user/config.toml")).unwrap();
    let real = "\u{feff}models.chat = \"relay/qwen3.8:27b \\\"甲\\\"😀\"\r\n\r\n[providers.\"relay\"]\r\nbase_url = '$A'\r\n[providers.relay.models.'qwen3.8:27b \"甲\"😀']\r\nwindow = 7777\r\ninputs = [\r\n  \"text\", # 注释\r\n  \"image\",\r\n]\r\n";
    let fill = "# 😀\n".repeat((64 * 1024 - t.fill(real).len()) / 7);
    t.put("real.toml", &[real, &fill].concat());
    run("ln -s ../real.toml", &[&t.dir.join("user/config.toml")]);
    assert!(t.to_a(t.setup(""), "k-user").contains(r#""qwen3.8:27b \"甲\"😀""#));
    let agent = t.setup("").open().unwrap();
    assert_eq!((agent.core.way(None).window, agent.core.way(None).sees(), agent.model().0), (7777, true, "relay/qwen3.8:27b \"甲\"😀"));
}

/// 程序自己写错的，还是开的时候报，行号不因为前面接了共用的几行变了。
#[test]
fn a_mistake_of_the_program_keeps_its_line() {
    let t = Two::new("own-line");
    for (etc, user) in [("", ""), (RELAY, CHAT), ("坏的一行", "坏的\nproviders.x.driver = 1")] {
        t.files(etc, user, "relay = \"k\"\n一行\n");
        for (own, said) in [("effort = \"low\"\nbogus = 1", "line 2 of the configuration: bogus is not a known setting"), ("[providers.relay\nx = 1", "line 1 of the configuration: wrong format, must be key = value or [group]")] {
            assert_eq!(t.setup(own).secret("a", "b").secret("c", "d").open().err().unwrap().to_string(), said);
        }
    }
}

/// 打开以前的会话，它记着的那一家停用了，也不发出去。
#[test]
fn a_session_opened_again_does_not_reach_a_stopped_provider() {
    let t = Two::new("resume");
    let data = t.dir.join("data");
    t.files("", &[CHAT, RELAY].concat(), "relay = \"k-user\"\n");
    let mut agent = t.setup("").data(&data).open().unwrap();
    let chat = agent.session(&t.dir).unwrap();
    agent.ask(chat, "一").unwrap();
    agent.run(&mut |_, _| {});
    let id = agent.id(chat).to_owned();
    drop(agent);
    t.only(&t.a, &t.b, "k-user");
    t.put("user/config.toml", &[CHAT, RELAY, "driver = \"坏的\""].concat());
    let mut agent = t.setup("").data(&data).open().unwrap();
    let chat = agent.resume(&id).unwrap();
    agent.run(&mut |_, _| {});
    assert_eq!(t.short(&agent.ask(chat, "二").unwrap_err().to_string()), "/user/config.toml: line 4: providers.relay.driver has a value that is not allowed");
    t.silent();
}
