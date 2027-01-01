//! 配置里的 MCP 服务，写法照旧版：一个服务一张 `[mcp.<名字>]`，要么是在本机运行的一条命令（`command`，可以带 `env`），要么是一个网址（`url`，可以带
//! `bearer`、`headers`、`transport`、`client_id`、`client_secret`），都可以写 `timeout_ms`。写错了的只有那一个不能用，说是第几行、为什么。
//!
//! 编辑器开会话时带来的也换成同一种（[`given`]）。它们的环境变量、请求头里可能有密钥，只在内存里。
use crate::base::fmt::{self, Arg::{N, S}, fill};
use crate::base::json::Raw;
use crate::base::split::lean;
use crate::core::conf::{each, list, table, tables};
use crate::core::route::seg;
use crate::head::env;
use super::book::text;

/// 服务名最多几个字符。
const NAME: usize = 32;
/// `timeout_ms` 最少、最多写多少。没有写的不限。
const LEAST: u64 = 1000;
const MOST: u64 = 3_600_000;
/// 值是一整张表的，键的最后一截，见 [`crate::core::conf::TABLE_MARK`]。
const BRACE: &str = "{";
/// 归本程序自己写的几个头。
const OURS: &str = "authorization\naccept\ncontent-type\ncontent-length\nhost\nconnection\ntransfer-encoding\nmcp-session-id\nmcp-protocol-version\nmcp-method\nmcp-name\nlast-event-id\n";
const VALUES: &str = "must be a table, each value text or { secret = \"...\" } or { env = \"...\" }";

/// 一个值：写着的字，或者用到时才取的（`secrets.toml` 里的、环境变量）。
#[derive(Clone, Debug, PartialEq)]
pub enum Val {
    Text(String),
    Secret(String),
    Env(String),
}

#[derive(Default, Debug)]
pub struct Spec {
    pub name: String,
    pub command: Vec<String>,
    pub env: Vec<(String, Val)>,
    pub url: String,
    pub bearer: Vec<(String, Val)>,
    pub headers: Vec<(String, Val)>,
    pub sse: bool,
    /// 在登录服务那里登记好的，见 [`super::oauth`]。
    pub client: String,
    pub secret: Vec<(String, Val)>,
    /// 一次调用最多多少毫秒；0 是不限。
    pub limit: u64,
    /// 编辑器带来的：存工具的目录用的数，不含环境变量、请求头的值。配置里的是 0。
    pub given: u64,
    /// 写错了的：第几行、为什么。
    pub bad: Option<(u32, String)>,
    /// `features.mcp-<名字>` 没有关。
    pub on: bool,
    /// 名字头一次出现在第几行；写了哪几样，一样一位。
    line: u32,
    has: u32,
}

// 头两样归命令，末一样都能写，中间的归网址。
const KEYS: [&str; 9] = ["command", "env", "url", "bearer", "headers", "transport", "client_id", "client_secret", "timeout_ms"];

impl Spec {
    /// 头一处写错的算数。
    #[cold]
    fn wrong(&mut self, line: u32, key: &str, why: &str) {
        let at = [".", key].concat();
        self.bad.get_or_insert((line, fill("mcp.%% %", &[S(&self.name), S(if key.is_empty() { "" } else { &at }), S(why)])));
    }

    #[cold]
    fn has(&self, key: &str) -> bool {
        KEYS.iter().position(#[cold] |k| *k == key).is_some_and(#[cold] |i| self.has >> i & 1 == 1)
    }

    /// 收下一项，`key` 是名字后面的一截。
    #[lean]
    fn put(&mut self, line: u32, key: &str, v: &str) {
        // 几格一起写的：一格一格地收。
        if let Some(lead) = key.strip_suffix(BRACE).filter(#[cold] |l| l.is_empty() || l.ends_with('.')) {
            table(v, &mut #[cold] |k, v| self.put(line, &[lead, k].concat(), v));
            return;
        }
        let (first, rest) = seg(key);
        let Some(at) = KEYS.iter().position(#[cold] |k| *k == first) else {
            return self.wrong(line, first, "is not a known key");
        };
        self.has |= 1 << at;
        let ok = match (first, rest) {
            ("command", "") => {
                self.command.clear();
                let whole = list(v, &mut #[cold] |s| self.command.push(s.into())).is_some_and(#[cold] |(n, good)| good && v[n..].trim().is_empty());
                whole && !self.command.is_empty() && self.command.iter().all(#[cold] |s| !s.is_empty() && !s.contains('\0'))
            }
            ("url", "") => {
                self.url = v.into();
                v.split_once("://").is_some_and(#[cold] |(by, rest)| matches!(by, "http" | "https") && !rest.is_empty()) && !v.contains(#[cold] |c: char| c.is_whitespace() || c.is_control())
            }
            ("transport", "") => {
                self.sse = v == "sse";
                matches!(v, "http" | "sse")
            }
            ("client_id", "") => {
                self.client = v.into();
                !v.is_empty() && v.bytes().all(#[cold] |b| (b' '..=b'~').contains(&b))
            }
            ("client_secret", _) => add(&mut self.secret, "", rest, v),
            ("timeout_ms", "") => {
                self.limit = fmt::parse_u64(v).unwrap_or(0);
                (LEAST..=MOST).contains(&self.limit)
            }
            ("bearer", _) => add(&mut self.bearer, "", rest, v),
            // 一格也没有的表。
            ("env" | "headers", "") => v.trim_matches(['{', '}', ' ']).is_empty(),
            ("env", _) => {
                let (name, rest) = seg(rest);
                !name.is_empty() && !name.contains(['=', '\0']) && add(&mut self.env, name, rest, v)
            }
            ("headers", _) => {
                let (name, rest) = seg(rest);
                let fit = !name.is_empty() && name.bytes().all(#[cold] |b| b.is_ascii_alphanumeric() || b == b'-');
                fit && !OURS.lines().any(#[cold] |o| o.eq_ignore_ascii_case(name)) && add(&mut self.headers, name, rest, v)
            }
            _ => false,
        };
        if !ok {
            self.wrong(line, first, match first {
                "command" => "must be a list of words, the program first, none of them empty; or write url instead",
                "url" => "must start with https:// (or http:// for this machine), no spaces",
                "transport" => "must be \"http\" or \"sse\"",
                "timeout_ms" => "must be a whole number from 1000 to 3600000",
                "client_id" => "must be the id the login server gave, in plain letters",
                "bearer" | "client_secret" => "must be text or { secret = \"...\" } or { env = \"...\" }",
                _ => VALUES,
            });
        }
    }

    /// 都读完了：几样能不能放在一起。
    #[lean]
    fn settle(&mut self) {
        let fit = self.name.starts_with(#[cold] |c: char| c.is_ascii_lowercase()) && self.name.len() <= NAME && self.name.bytes().all(#[cold] |b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-');
        if !fit {
            let why = fill("is not a server name: start with a lowercase letter, use only lowercase letters, digits and -, at most %", &[N(NAME as u64)]);
            self.bad = None;
            return self.wrong(self.line, "", &why);
        }
        let url = self.has("url");
        let stray = if url { &KEYS[..2] } else { &KEYS[3..8] };
        for key in stray {
            if self.has(key) {
                self.wrong(self.line, key, if url { "goes with command, not url: write one of them" } else { "goes with url, not command" });
            }
        }
        if !url && !self.has("command") {
            self.wrong(self.line, "", "has neither command nor url");
        }
        if self.has("client_secret") && !self.has("client_id") {
            self.wrong(self.line, "client_secret", "needs client_id");
        }
    }

    /// 认同一个服务的数：怎么起它、怎么连它的几样混在一起；登录用的 `client_id` 不算，连着的不用为它换一个。写着的值也只留这个数，硬盘上看不到它。
    #[cold]
    pub fn key(&self) -> u64 {
        self.sum(true)
    }

    /// 存工具的目录用的数。编辑器带来的，密钥的数也不写到硬盘上。
    #[cold]
    pub fn mark(&self) -> u64 {
        if self.given == 0 { self.key() } else { self.given }
    }

    /// 写错了的，错在哪里。
    #[cold]
    pub fn fault(&self) -> Option<String> {
        let (line, why) = self.bad.as_ref()?;
        Some(if self.given == 0 { fill("config.toml line %: %", &[N(*line as u64), S(why)]) } else { fill("the settings of the editor: %", &[S(why)]) })
    }

    #[lean]
    fn sum(&self, values: bool) -> u64 {
        let mut all = String::new();
        for word in self.command.iter().chain([&self.url]) {
            fmt::put(&mut all, &[word, "\0"]);
        }
        for (name, val) in self.env.iter().chain(&self.bearer).chain(&self.headers) {
            let (kind, val) = match val {
                Val::Text(v) => ("=", v),
                Val::Secret(v) => ("secret", v),
                Val::Env(v) => ("env", v),
            };
            fmt::put(&mut all, &["\0", name, "\0", kind, "\0", if values { val } else { "" }]);
        }
        all.push(if self.sse { '1' } else { '0' });
        fmt::fnv(all.as_bytes())
    }
}

/// `name` 的值写在 `rest`（空的、`secret`、`env`）底下；写过的换掉。
#[lean]
fn add(all: &mut Vec<(String, Val)>, name: &str, rest: &str, v: &str) -> bool {
    let val = match seg(rest) {
        ("", _) if !v.contains('\0') => Val::Text(v.into()),
        ("secret", "") if !v.is_empty() => Val::Secret(v.into()),
        ("env", "") if !v.is_empty() => Val::Env(v.into()),
        _ => return false,
    };
    all.retain(#[cold] |x| x.0 != name);
    all.push((name.into(), val));
    true
}

/// 配置的原文里的几个服务，照写的先后。
#[cold]
pub fn read(text: &str) -> Vec<Spec> {
    parse(text).0
}

/// 同 [`read`]，还有关了的几个名字，一行一个：编辑器带来的也照它。
#[lean]
pub fn parse(text: &str) -> (Vec<Spec>, String) {
    let (mut all, mut off, mut bad) = (Vec::<Spec>::new(), String::new(), Vec::new());
    // 名字后面的一截；没有名字的不算。
    let mut at = #[cold] |line: u32, name: &str| {
        if let Some(i) = all.iter().position(#[cold] |s| s.name == name) {
            return i;
        }
        all.push(Spec { name: name.into(), line, on: true, ..Spec::default() });
        all.len() - 1
    };
    let mut got = Vec::new();
    tables(text, &mut bad, &mut #[cold] |line, key, v| {
        match seg(key) {
            ("mcp", rest) if rest != BRACE => got.push((line, rest.to_owned(), v.to_owned())),
            ("mcp", _) => _ = table(v, &mut #[cold] |k, v| got.push((line, k.into(), v.into()))),
            ("features", key) => {
                if let Some(name) = seg(key).0.strip_prefix("mcp-") && v != "true" {
                    fmt::put(&mut off, &[name, "\n"]);
                }
            }
            _ => {}
        }
        Ok(())
    });
    let mut each = Vec::new();
    for (line, key, v) in &got {
        let (name, rest) = seg(key);
        each.push((at(*line, name), *line, rest, v));
    }
    for b in &bad {
        if let ("mcp", rest) = seg(&b.key) {
            each.push((at(b.line, seg(rest).0), b.line, "\0", &b.key));
        }
    }
    for (i, line, rest, v) in each {
        match rest {
            "\0" => all[i].wrong(line, "", "is written wrong on this line"),
            "" => all[i].wrong(line, "", "is written as a table: [mcp.<name>]"),
            _ => all[i].put(line, rest, v),
        }
    }
    for s in &mut all {
        s.settle();
        s.on = !listed(&off, &s.name);
    }
    (all, off)
}

#[cold]
pub fn listed(off: &str, name: &str) -> bool {
    off.lines().any(#[cold] |o| o == name)
}

/// 编辑器带来的几个（ACP 的 `mcpServers`）接在配置里的 `all` 后面，`off` 是关了的。和配置里重名的不要。
/// <https://agentclientprotocol.com/protocol/v1/session-setup#mcp-servers>
#[lean]
pub fn given(raw: &str, off: &str, all: &mut Vec<Spec>) {
    let own = all.len();
    Raw(raw).each(&mut #[cold] |v| {
        let base = slug(&text(v.child("name")));
        if all[..own].iter().any(#[cold] |s| s.name == base) {
            return;
        }
        // 换过以后几个一样的，后面的加上数。
        let (mut name, mut n) = (base.clone(), 1);
        while all.iter().any(#[cold] |s| s.name == name) {
            n += 1;
            let tail = fill("-%", &[N(n)]);
            name = [&base[..base.len().min(NAME - tail.len())], &tail].concat();
        }
        let mut s = Spec { on: !listed(off, &name), name, ..Spec::default() };
        s.bad = s.bring(v).err().map(#[cold] |why| (0, why.into()));
        s.given = s.sum(false) | 1;
        all.push(s);
    });
}

/// 编辑器里的名字什么字都可能有，换成服务名：小写字母、数字以外的换成 `-`，开头不是字母的加上 `s-`。
#[cold]
fn slug(name: &str) -> String {
    let mut out: String = name.chars().map(#[cold] |c| if c.is_ascii_alphanumeric() { c.to_ascii_lowercase() } else { '-' }).collect();
    if !out.starts_with(#[cold] |c: char| c.is_ascii_lowercase()) {
        out.insert_str(0, "s-");
    }
    out.truncate(NAME);
    out
}

impl Spec {
    /// 编辑器带来的一个，写给命令那一头看的：不说怎么起它，环境变量、请求头也不说。
    #[cold]
    pub fn show(&self) -> String {
        let (flag, why) = (#[cold] |on: bool| S(if on { "true" } else { "false" }), self.bad.as_ref().map_or("", #[cold] |b| &b.1));
        fill("{\"name\":\"@\",\"mark\":\"%\",\"net\":%,\"on\":%,\"why\":\"@\"}", &[S(&self.name), N(self.given), flag(!self.url.is_empty()), flag(self.on), S(why)])
    }

    /// [`Spec::show`] 写的读回来。
    #[cold]
    pub fn shown(v: Raw) -> Spec {
        let is = #[cold] |key: &str| v.child(key).is_some_and(#[cold] |v| v.0 == "true");
        let of = #[cold] |key: &str| text(v.child(key));
        let bad = Some((0, of("why"))).filter(#[cold] |w| !w.1.is_empty());
        Spec { name: of("name"), given: fmt::parse_u64(&of("mark")).unwrap_or(1), url: if is("net") { "-".into() } else { String::new() }, on: is("on"), bad, ..Spec::default() }
    }

    /// 收下编辑器带来的一个；用不了的交回为什么，不带里面的值。
    #[lean]
    fn bring(&mut self, v: Raw) -> Result<(), &'static str> {
        let of = #[cold] |key: &str| text(v.child(key));
        match &*of("type") {
            "" | "stdio" => {
                self.command.push(of("command"));
                let mut ok = true;
                v.child("args").unwrap_or(Raw("[]")).each(&mut #[cold] |a| {
                    ok &= a.0.starts_with('"');
                    self.command.push(text(Some(a)));
                });
                if self.command[0].is_empty() || !ok || self.command.iter().any(#[cold] |w| w.contains('\0')) {
                    return Err("its command cannot be used");
                }
                pairs(v.child("env"), &mut #[cold] |name, val| !name.contains(['=', '\0']) && add(&mut self.env, name, "", val)).ok_or("one of its environment variables cannot be used")
            }
            "http" => {
                self.put(0, "url", &of("url"));
                if self.bad.is_some() {
                    return Err("its url must start with https:// or http://, no spaces");
                }
                let fit = #[cold] |name: &str| name.bytes().all(#[cold] |b| b.is_ascii_graphic() && b != b':') && (name.eq_ignore_ascii_case("authorization") || !OURS.lines().any(#[cold] |o| o.eq_ignore_ascii_case(name)));
                pairs(v.child("headers"), &mut #[cold] |name, val| fit(name) && super::net::fits(val) && add(&mut self.headers, name, "", val)).ok_or("one of its headers cannot be used")
            }
            _ => Err("its connection type is not supported"),
        }
    }
}

/// `[{"name":…,"value":…}]` 一对一对地交给 `add`；有一对用不了的是 `None`。
#[lean]
fn pairs(v: Option<Raw>, add: &mut dyn FnMut(&str, &str) -> bool) -> Option<()> {
    let mut ok = true;
    v.unwrap_or(Raw("[]")).each(&mut #[cold] |e| {
        let [name, val] = ["name", "value"].map(#[cold] |k| text(e.child(k)));
        ok &= !name.is_empty() && add(&name, &val);
    });
    ok.then_some(())
}

/// 这一刻的值：`secrets` 是 `secrets.toml` 的原文；取不到的、空的是 `None`。
#[lean]
pub fn value(val: &Val, secrets: &str) -> Option<String> {
    let mut got = String::new();
    match val {
        Val::Text(v) => return Some(v.clone()),
        Val::Env(name) => got = env::var(name),
        Val::Secret(name) => each(secrets, &mut Vec::new(), &mut #[cold] |_, key, v| {
            if seg(key) == (name, "") {
                got = v.into();
            }
            Ok(())
        }),
    }
    Some(got).filter(#[cold] |v| !v.is_empty())
}
