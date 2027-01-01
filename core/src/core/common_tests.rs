//! 几个程序共用的配置接到自己的配置前面以后：读到了什么，每一种来路的密钥发到哪里。怎样合的在 `agent_tests.rs`。

use std::cell::RefCell;
use std::path::PathBuf;

use super::super::conf::{Conf, Extra, UNSURE, read};
use super::super::models;
use crate::base::fsx;
use crate::base::opt::Why;

thread_local! { static AT: RefCell<PathBuf> = RefCell::default(); }

/// 一个空的目录：`own`、`user`、`etc`，各放一份配置。
struct Dir(PathBuf);

/// 没有写过的环境变量，都当成没有设；这两个是临时的密钥。
fn env(name: &str) -> Option<std::ffi::OsString> {
    matches!(name, "TEMP" | "OWN_ENV").then(|| if name == "TEMP" { "k-temp" } else { "k-env" }.into())
}

impl Dir {
    fn new(name: &str) -> Dir {
        let at = fsx::test_dir(&["common-", name].concat());
        for sub in ["own", "user", "etc"] {
            std::fs::create_dir(at.join(sub)).unwrap();
        }
        AT.set(at.clone());
        Dir(at)
    }

    /// 写几份；空的是删掉。
    fn put(&self, files: &[(&str, &str)]) -> &Dir {
        for (file, text) in files {
            let at = self.0.join(file);
            if text.is_empty() { drop(std::fs::remove_file(at)) } else { std::fs::write(at, text).unwrap() }
        }
        self
    }

    fn read(&self, extra: Extra, told: &str) -> Conf {
        let mut extra = Some(extra);
        read(
            &mut || {
                let c = Conf {
                    env: Some(env),
                    told: told.into(),
                    shared: Some((|| AT.with_borrow(|d| [Some(d.join("user")), Some(d.join("etc"))]), Conf::join)),
                    ..Conf::place(&self.0.join("own")).0
                };
                (c, extra.take().unwrap_or_default())
            },
            String::new(),
            None,
            &mut |_, _, _| Err(Why::Unknown),
        )
    }

    fn conf(&self) -> Conf {
        self.read(Extra::default(), "")
    }
}

/// 发到哪里、带着哪个密钥；发不出去的是为什么。
fn way(c: &Conf, model: &str) -> String {
    let r = c.open(model, "");
    let head = r.headers("1", (0, 0)).unwrap_or_default();
    // 还要去取资料的，缺的是地址，这里照样要看得见。
    if !r.lack().is_empty() {
        assert!(!head.contains("k-") || r.url.is_empty(), "{head}");
        return r.lack();
    }
    let key = head.split("\r\n").filter_map(|l| l.split_once("k-")).map(|x| x.1).collect::<Vec<_>>().join("+");
    [&r.url, " ", &key].concat()
}

const RELAY: &str = "[providers.relay]\nbase_url = \"http://127.0.0.1:1/shared\"\n";
const TEMP: Extra = Extra { update: String::new(), model: String::new(), pinned: false, key: "TEMP" };

/// 只有共用的也能说话；自己的盖过去；自己写了地址、密钥的那一家，共用的就一项都不收。
#[test]
fn the_shared_files_stand_under_our_own() {
    let d = Dir::new("under");
    d.put(&[("etc/config.toml", &[RELAY, "driver = \"anthropic\"\n"].concat()), ("user/secrets.toml", "relay = \"k-user\"\n"), ("user/config.toml", "effort = \"low\"\nmodels.chat = \"relay/甲😀\"\nmodels.lite = \"relay/小\"\n")]);
    let c = d.conf();
    assert_eq!((c.chat.as_str(), c.effort.as_str(), c.no_file, c.fresh, c.bad.len(), c.odd.len()), ("relay/甲😀", "low", true, false, 0, 0));
    assert_eq!([&c.route.url, c.route.name()], ["http://127.0.0.1:1/shared", "甲😀"]);
    assert_eq!(way(&c, &c.chat), "http://127.0.0.1:1/shared user");
    assert!(c.route.headers("1", (0, 0)).unwrap().contains("x-api-key: k-user"), "接口也照共用的");
    assert_eq!(way(&c, "@lite"), "http://127.0.0.1:1/shared user");
    // 自己的：开头的 BOM 不碍事；选了别的模型，强度没有写的照共用的。
    d.put(&[("own/config.toml", "\u{feff}models.chat = \"relay/乙\"\n错的一行\n")]);
    let c = d.conf();
    assert_eq!((c.chat.as_str(), c.effort.as_str(), c.no_file, c.bad[0].line), ("relay/乙", "low", false, 2), "行号还是自己那一份的");
    assert_eq!(way(&c, "relay/乙"), "http://127.0.0.1:1/shared user");
    d.put(&[("own/config.toml", "\u{feff}providers.relay.base_url = \"http://127.0.0.1:2/own\"\neffort = \"high\"\n")]);
    let c = d.conf();
    assert_eq!((c.effort.as_str(), way(&c, "relay/乙").as_str()), ("high", "http://127.0.0.1:2/own "));
    d.put(&[("own/config.toml", "providers.relay.key.secret = \"mine\"\n"), ("own/secrets.toml", "mine = \"k-mine\"\n")]);
    assert_eq!(way(&d.conf(), "relay/乙"), "no base_url in config.toml for provider relay", "自己的密钥不发到共用的地址");
}

/// 自己的密钥，每一种来路都不跟着共用的地址走。
#[test]
fn no_key_of_ours_goes_to_a_shared_address() {
    let d = Dir::new("keys");
    let relay = RELAY.replace("relay", "deepseek");
    d.put(&[("etc/config.toml", &[RELAY, &relay, "[models]\nchat = \"relay/m\"\nlite = \"relay/小\"\n"].concat()), ("user/secrets.toml", "relay = \"k-user\"\ndeepseek = \"k-user\"\n")]);
    // 同名的一把，配置里没有用它。
    d.put(&[("own/secrets.toml", "relay = \"k-own\"\nshared-relay = \"k-own\"\n")]);
    assert_eq!(way(&d.conf(), "relay/m"), "http://127.0.0.1:1/shared user");
    for own in ["key.secret = \"relay\"", "key.env = \"OWN_ENV\"", "headers = [\"Authorization: Bearer {secret:relay}\"]", "headers = [\"X-Token: {env:OWN_ENV}\"]", "headers = [\"X-Token: sk-direct\"]"] {
        d.put(&[("own/config.toml", &["providers.relay.", own, "\nproviders.deepseek.", own, "\n"].concat())]);
        let c = d.conf();
        assert_eq!(way(&c, "relay/m"), "no base_url in config.toml for provider relay", "{own}");
        assert!(way(&c, "deepseek/m").starts_with("https://api.deepseek.com "), "{own}");
    }
    d.put(&[("own/config.toml", "")]);
    // 临时的密钥给说好的那一家：正是共用的配置选的，也不发过去；别的几家照用共用的。
    let lent = "no base_url in config.toml to use with the temporary key for provider relay";
    let c = d.read(TEMP, "");
    assert_eq!((c.route.lack().as_str(), way(&c, "relay/别的").as_str(), way(&c, "deepseek/m").as_str()), (lent, lent, "http://127.0.0.1:1/shared user"));
    // 环境变量里另外选了模型；选的是内置的一家，退到它自己的地址。
    let c = d.read(Extra { model: "deepseek/m".into(), ..TEMP }, "deepseek/m");
    assert_eq!((way(&c, "deepseek/m").as_str(), way(&c, "relay/m").as_str()), ("https://api.deepseek.com temp", "http://127.0.0.1:1/shared user"));
    // 选的是一档，读到它填了什么才知道是哪一家。
    let c = d.read(Extra { model: "@lite".into(), ..TEMP }, "");
    assert_eq!((c.given(), c.route.lack().as_str(), way(&c, "relay/m").as_str()), ("relay/小", lent, lent));
    // 说不清给谁的，谁也不给。
    let c = d.read(Extra { model: "deepseek/m".into(), ..TEMP }, "relay/m");
    assert_eq!(c.given(), UNSURE);
    assert!(way(&c, "deepseek/m").starts_with("cannot tell whose") && way(&c, "relay/m").starts_with("cannot tell whose"));
    // 应急模式的密钥来得更晚。
    let mut c = d.conf();
    c.aim("", "relay/m", "TEMP");
    assert_eq!(c.route.lack(), lent);
    c.aim("http://127.0.0.1:3/v1", "m", "TEMP");
    assert_eq!([&c.route.url, ""], ["http://127.0.0.1:3/v1", ""]);
    assert!(c.route.headers("1", (0, 0)).unwrap().contains("k-temp"), "给了地址的，只发到那里");
    // 临时换了地址的，共用的几家、它们的密钥都不用。
    let c = read(&mut || (Conf { url: "http://127.0.0.1:3/v1".into(), ..host(&d) }, Extra { model: "relay/m".into(), ..Extra::default() }), String::new(), None, &mut |_, _, _| Ok(()));
    assert_eq!(way(&c, "relay/m"), "http://127.0.0.1:3/v1 ");
}

fn host(d: &Dir) -> Conf {
    Conf { env: Some(env), shared: Some((|| AT.with_borrow(|d| [Some(d.join("user")), Some(d.join("etc"))]), Conf::join)), ..Conf::place(&d.0.join("own")).0 }
}

/// 反过来，共用的配置写什么名字，都取不到自己的密钥；共用的密钥也不发到自己写的地址，刚写下、还没有重新读配置的也是。
#[test]
fn the_two_sides_do_not_reach_each_others_keys() {
    let d = Dir::new("sides");
    let names = ["own", "shared-own", "shared--own", "shared-", "own-2"];
    let mine: String = names.iter().map(|n| format!("{n} = \"k-own\"\n")).collect();
    for own in ["", "# shared-\n", "providers.x.key.secret = \"shared-own\"\n", "providers.x.headers = [\"A: {secret:shared--own}\"]\n"] {
        d.put(&[("own/secrets.toml", &mine), ("own/config.toml", own)]);
        for name in names {
            for how in ["key.secret = \"$\"", "headers = [\"X-A: {secret:$}\"]", "headers = [\"X-A: {secret:other}{secret:$}\"]"] {
                d.put(&[("etc/config.toml", &[RELAY, &how.replace('$', name), "\n"].concat()), ("user/secrets.toml", "other = \"k-user\"\n")]);
                assert_eq!(way(&d.conf(), "relay/m"), "no valid key in secrets.toml or the environment for provider relay", "{own} {name} {how}");
            }
        }
    }
    d.put(&[("etc/config.toml", RELAY), ("user/secrets.toml", "relay = \"k-user\"\n"), ("own/config.toml", "")]);
    let c = d.conf();
    assert_eq!(way(&c, "relay/m"), "http://127.0.0.1:1/shared user");
    d.put(&[("own/config.toml", "providers.relay.base_url = \"http://127.0.0.1:2/own\"\n")]);
    assert_eq!(way(&c, "relay/m"), "http://127.0.0.1:2/own ");
    // 自己写了共用的那个名字的，也取不到。
    for name in ["shared-relay", "shared--relay", "relay"] {
        d.put(&[("own/secrets.toml", "x = \"k-x\"\n"), ("own/config.toml", &format!("providers.relay.base_url = \"http://127.0.0.1:2/own\"\nproviders.relay.key.secret = \"{name}\"\n"))]);
        assert!(way(&d.conf(), "relay/m").starts_with("no valid key"), "{name}");
    }
}

/// 写错了的：那一家停用，记在另外的一处，自己的配置不算坏了；改好了、多了一份、少了一份都看得出来。
#[test]
fn what_is_wrong_in_a_shared_file_is_kept_apart() {
    let d = Dir::new("wrong");
    let mut was = d.conf().stamp();
    let mut moved = |d: &Dir| {
        let now = d.conf().stamp();
        assert!(core::mem::replace(&mut was, now) != now, "看不出改过了");
    };
    d.put(&[("etc/config.toml", &[RELAY, "bace_url = \"x\"\n"].concat())]);
    moved(&d);
    d.put(&[("user/config.toml", "tui.icons = \"nerd\"\nproviders.deepseek.key.env = \"X\"\n")]);
    moved(&d);
    d.put(&[("user/secrets.toml", "relay = \"k-user\"\nsk-secret\n")]);
    moved(&d);
    let c = d.conf();
    let odd: Vec<_> = c.odd.iter().map(|(p, b)| (p.strip_prefix(&d.0).unwrap().to_str().unwrap(), b.line, b.key.as_str())).collect();
    assert_eq!(odd, [("user/secrets.toml", 2, ""), ("user/config.toml", 1, "tui.icons"), ("user/config.toml", 2, "providers.deepseek.key.env"), ("etc/config.toml", 3, "providers.relay.bace_url")]);
    assert_eq!((c.bad.len(), c.preset.as_str()), (0, ""));
    assert_eq!(way(&c, "relay/m"), "http://127.0.0.1:1/shared user", "同一份里写着地址的，不用停");
    assert!(way(&c, "deepseek/m").starts_with("no base_url"));
    d.put(&[("user/secrets.toml", ""), ("user/config.toml", ""), ("etc/config.toml", "")]);
    moved(&d);
    assert_eq!(d.conf().odd.len(), 0);
    // 读不出来的、指着的没有了的，也说。
    fsx::link(&d.0.join("gone"), &d.0.join("user/config.toml")).unwrap();
    std::fs::remove_dir(d.0.join("gone")).unwrap();
    assert_eq!(d.conf().odd.iter().map(|x| &x.1.why).collect::<Vec<_>>(), [&Why::File(2)]);
}

/// 引导还要不要出来；`/model` 列哪几家。
#[test]
fn a_shared_choice_without_a_key_still_asks_for_one() {
    let d = Dir::new("fresh");
    assert!(d.conf().fresh);
    d.put(&[("etc/config.toml", RELAY)]);
    assert!(d.conf().fresh, "只有地址，没有选模型");
    d.put(&[("etc/config.toml", "models.chat = \"deepseek/m\"\n")]);
    assert!(d.conf().fresh, "选了模型，没有密钥");
    assert!(!d.read(Extra { model: "deepseek/m".into(), ..Extra::default() }, "").fresh, "环境变量选的，照旧");
    assert!(d.read(Extra { model: "deepseek/m".into(), pinned: true, ..Extra::default() }, "").fresh, "界面另起的配置程序，也要走引导");
    // 另外写了地址的：没有写要密钥的，就当它不要。
    for (key, want) in [("", false), ("key.secret = \"relay\"\n", true)] {
        d.put(&[("etc/config.toml", &[RELAY, key, "[models]\nchat = \"relay/m\"\n"].concat())]);
        assert_eq!(d.conf().fresh, want, "{key}");
    }
    d.put(&[("etc/config.toml", "models.chat = \"deepseek/m\"\n")]);
    d.put(&[("user/secrets.toml", "deepseek = \"k-user\"\n\"tavily\" = \"k-user\"\nmistral = \"k-user\"\n")]);
    assert!(!d.conf().fresh);
    d.put(&[("own/config.toml", "models.lite = \"mistral/x\"\nproviders.mine.name = \"我的\"\n")]);
    let c = d.conf();
    let ids = |c: &Conf| models::ids(c, &c.whole()).lines().map(String::from).collect::<Vec<_>>();
    assert_eq!(ids(&c), ["deepseek", "mistral", "mine"], "只有密钥的不列");
    assert_eq!(c.lent("deepseek"), []);
    // 自己写的几家，只有密钥的照旧列。
    d.put(&[("own/config.toml", "providers.tavily.key.secret = \"tavily\"\n")]);
    assert_eq!(ids(&d.conf()), ["deepseek", "tavily"]);
}

/// 抄给自己的几项：几份都写了的照盖过去的那一份；停用的一家没有地址可抄，不能把下面一层的交出去。
#[test]
fn what_is_lent_is_what_is_in_use() {
    let d = Dir::new("lent");
    d.put(&[("etc/config.toml", &[RELAY, "driver = \"openai-chat\"\nmodels.m.window = 1000\n"].concat()), ("user/config.toml", "[providers.relay]\ndriver = \"anthropic\"\nmodels.m.window = 2000\n")]);
    let lent = |d: &Dir| d.conf().lent("relay").into_iter().map(|(k, v)| [k, v].join(" ")).collect::<Vec<_>>();
    assert_eq!(lent(&d), ["base_url \"http://127.0.0.1:1/shared\"", "driver \"anthropic\"", "models.m.window \"2000\""]);
    // 名字写没写在引号里都是同一项。
    d.put(&[("user/config.toml", "[providers.relay]\nmodels.'m'.window = 3000\n")]);
    assert_eq!(lent(&d), ["base_url \"http://127.0.0.1:1/shared\"", "driver \"openai-chat\"", "models.m.window \"3000\""]);
    d.put(&[("user/config.toml", "[providers.relay]\nbace_url = \"http://127.0.0.1:1/user\"\n")]);
    assert_eq!(lent(&d), ["driver \"openai-chat\"", "models.m.window \"1000\""]);
}

/// 共用的几份一份都没有的，读到的就是自己的那一份，一个字节都不多。
#[test]
fn without_shared_files_nothing_is_different() {
    let d = Dir::new("none");
    let own = "\u{feff}models.chat = \"p/甲\"\n# 尾巴😀";
    d.put(&[("own/config.toml", own)]);
    let c = d.conf();
    assert_eq!((c.whole().as_str(), c.over("改过的😀".into()).as_str()), (own, "改过的😀"));
    assert!(!super::bare(own, "p") && c.lent("p").is_empty() && c.odd.is_empty());
}
