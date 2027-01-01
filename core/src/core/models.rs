//! 模型目录：一家有哪些模型，每个走哪种接口、窗口多大、看不看得了图、有哪几档思考强度。
//!
//! 由主程序起的 `--models <编号>` 这个短命的进程取（[`fetch`]），主程序不解析它，内存也就不涨。存成缓存目录里的 `models/<编号>.tsv`，
//! 一行一个模型，几格用制表符隔开：名字、接口（[`super::route::DRIVERS`] 里的）、地址、窗口、最大输出、记号（`i` 看得了图，`u` 不知道看不
//! 看得了，`r` 每条回答都带思考那一格，`t` 不收温度，`w` 总是思考、没有档位，`s` 有 `off` 是照开关写的（不是每一家都知道怎么关，
//! 见 [`route::TYPED`]），数字是没有指定时对方用第几档，`m` 对方没有列、照配置里写着的名字存的，`?` 还没有在整份目录里找过）、思考强度的几档
//! （每一档后面一个空格；只有开关的是 `off`、`on`；不知道的是 `?`）、价格（写法见 [`super::price`]，不知道的没有这一格）。
//!
//! 一家在目录里的，照目录里这一家的。自己填的一家、目录里没有收录的模型，照对方的列表里写着的（[`claims`]），还不知道的几格照名字在整份目录里
//! 找（[`borrow`]）：这时没有接口和地址，那两样是别家的，密钥不能跟着去。以前存下的只有名字的，要重新取。
//!
//! 再取的时候，取到了的才换：哪一样这一次没有取到，用上一次存下的。

use crate::base::split::lean;
use super::conf::{Conf, Host};
use super::route::{self, DRIVERS, NO_KEY, Route, pick, seg};
use super::tools::join;
use super::api::{anthropic, chat, responses, Api};
use super::{common, conf, opt, price, prompt, tier};
use crate::base::ev::{self, Loop};
use crate::base::json::{self, Raw, Scan, Tok};
use crate::base::opt::{index, nth, split};
use crate::base::split::{apart, settled};
use crate::base::{fmt, fsx, sys};
use crate::net::http::{self, BodySource, Conn, Step};

/// 目录从哪取，配置里的 [`URL`] 换得掉，[`URL_ENV`] 指着的环境变量又盖过它。
const CATALOG: &str = "https://models.dev";
pub const URL: &str = "models.catalog.url";
pub const URL_ENV: &str = "models.catalog.url.env";

/// 目录里三种接口的写法，照 [`DRIVERS`] 的先后，一共两套：先是一家一份的，再是整份的（写的是包名）。
const APIS: &str = "chat-completions\nresponses\nmessages\n@ai-sdk/openai-compatible\n@ai-sdk/openai\n@ai-sdk/anthropic\n@openrouter/ai-sdk-provider\n";

/// 对方的列表里三种接口的写法，也照 [`DRIVERS`] 的先后。
const WAYS: &str = apart!("cold", "/chat/completions\n/responses\n/messages\n");
/// 对方的列表里，一个模型的几样写在哪，写法见 [`price::find`]：窗口、最大输出、收哪几种输入、思考强度的几档。常见的网关、OpenRouter、Anthropic
/// 的都在这里；写了几处的，数字用小的。
const WINDOWS: &str = apart!("cold", "context_length context_window max_input_tokens top_provider.context_length");
const OUTPUTS: &str = apart!("cold", "max_output_tokens max_tokens top_provider.max_completion_tokens");
const INPUTS: &str = apart!("cold", "modalities.input architecture.input_modalities");
const LEVELS: &str = apart!("cold", "reasoning_levels supported_reasoning_levels reasoning.supported_efforts");
/// 思考强度从低到高：对方的先后各写各的。
const ORDER: &str = apart!("cold", "off minimal low medium high xhigh max ");

/// 一种模型的原厂在目录里的编号，一行一种，常用的在前。种类照目录里写的 `family`，没有的照名字。
const MAKERS: &str = apart!("cold", "claude\tanthropic \ngpt\topenai \no\topenai \ngemini\tgoogle \ngemma\tgoogle \ngrok\txai \nqwen\talibaba alibaba-cn \nglm\tzhipuai zai \nkimi\tmoonshotai moonshotai-cn \ndeepseek\tdeepseek \nmistral\tmistral \nminimax\tminimax minimax-cn \nmimo\txiaomi \n");

/// 名字后面的几格都不知道的；后一个是整份目录也没有取到的，下次还要找。
const UNKNOWN: &str = "\t\t\t0\t0\tu\t?";
const MISSED: &str = "\t\t\t0\t0\tu?\t?";
/// 对方没有列、只在配置里写着的。
const MENTIONED: &str = "\t\t\t0\t0\tm\t?";

/// 这一家名字这样收尾的模型只给它自己的客户端用，别的一律回 403：不列。
const NOT_OURS: (&str, &str) = ("opencode", "-free");

/// 一份回应至多留多少字节：最大的一家不到 1 MB。
const MOST: usize = 16 << 20;

/// 整份的目录在哪。
const WHOLE: &str = "/api.json";

const NONE: &str = "the provider is not in the model catalog";
const BROKEN: &str = "the model catalog is not valid";
/// 目录没有取到，后面接着原因。
pub const AWAY: &str = "cannot download the model catalog: ";
/// 目录读完了，里面没有这一家：再取也是这样。`--models` 用这个退出码告诉主程序。
pub const NO_SUCH: i32 = 4;
/// 目录里的资料存下了，它自己的列表没有取到，密钥不对就是在这里看出来的。说话用不着，主程序不提；测试连接的要说。
pub const NO_OWN_LIST: i32 = 5;
/// `--vendors` 说的两样：这一家没有认识的接口；配置里关掉了目录。
pub const UNFIT: i32 = 6;
pub const OFF: i32 = 7;
/// 用不了的几家。密钥要先换成临时令牌，不会换：Google Cloud 的 OAuth、IBM Cloud 的 IAM、SAP AI Core 的 OAuth。GitLab Duo 的地址是目录写错的：
/// 那里的 `/chat/completions` 收的不是这种格式，只给 GitLab 自己用（docs.gitlab.com/api/chat，2026-12-25）。
const SEALED: &str = apart!("cold", "google-vertex\nwatsonx\nsap-ai-core\ngitlab\n");
const EMPTY: &str = "the provider returned an empty list";
/// 地址少写了 `/v1` 的，回来的是网页。
const NOT_LIST: &str = "the reply is not a model list; check the address";

/// 没有正文。
impl BodySource for () {
    fn fill(&mut self, _: &mut [u8], _: &mut Vec<u8>) -> bool {
        false
    }
}

/// 接口地址里几种接口共用的那一截。
#[lean]
fn stem(url: &str) -> &str {
    url.strip_suffix(chat::PATH).or_else(|| url.strip_suffix(responses::PATH)).or_else(|| url.strip_suffix(anthropic::PATH)).or_else(|| url.strip_suffix(WHOLE)).unwrap_or(url)
}

/// 取 `url` 下面的 `tail`，正文来一段交一段给 `on`。
#[lean]
fn get(url: &str, tail: &str, headers: &str, on: &mut dyn FnMut(&[u8])) -> Result<(), String> {
    let url = http::parse_url(url)?;
    let path = join(&[stem(url.path), tail, url.query]);
    let mut conn = Conn::open(&url, 1, Default::default()).map_err(|(why, _)| why)?;
    // 取一样就走，连接不留。
    conn.request(&path, &join(&["Connection: close\r\n", headers]), 0, opt::ERROR_BYTES.get());
    let (mut lp, mut events, mut io) = (Loop::new(), Vec::new(), [0; 16384]);
    // 域名解析好了，写的是接信号的那根管道：一种信号都不接也要开着，不然叫不醒。
    lp.signals(&[]);
    // 要它的主程序被强制结束了，对方又一直不回：没有这一样，它会一直留着。
    lp.set(sys::STDERR, 1, ev::GONE);
    loop {
        match conn.drive(&mut io, &mut (), on) {
            Step::Pending => {}
            Step::Done => return Ok(()),
            Step::Failed => return Err(conn.error().into()),
        }
        // 还在解析域名的没有 fd，等的是 `ev::LANDED`。
        if conn.fd() >= 0 {
            lp.set(conn.fd(), 0, conn.interest());
        }
        lp.wait(&mut events);
        if events.drain(..).any(|e| e.token == 1) {
            // 没有人看了，不用说为什么。
            return Err(String::new());
        }
    }
}

fn at<'a>(v: Raw<'a>, path: &[&str]) -> Option<Raw<'a>> {
    path.iter().try_fold(v, |v, k| v.child(k))
}

/// 从 `v` 起照一串键往里找一段字；没有的是 `other`。
#[cold]
fn word<'a>(v: Raw<'a>, path: &[&str], other: &'a str) -> &'a str {
    at(v, path).and_then(|v| v.as_str_raw()).unwrap_or(other)
}

/// 一个模型的名字接到 `out` 后面。没有名字的、里面有不该上屏的字的（换行也是：存的时候一行一个）不要，交回 false。
#[lean]
fn name(m: Raw, out: &mut String) -> bool {
    let from = out.len();
    m.child("id").map(|v| v.unescape_into(out));
    let ok = out.len() > from && !out[from..].contains(fmt::barred);
    if !ok {
        out.truncate(from);
    }
    ok
}

/// 目录里一家的资料接到 `out` 后面，写法就是存的那样。目录的两种写法都认。
#[lean]
fn rows(root: Raw, out: &mut String) {
    let Some(models) = root.child("models") else { return };
    models.fields(&mut |_, m| {
        let from = out.len();
        if name(m, out) {
            row(root, m, out);
            // 地址、强度照目录里的原文写，也不许有。整行不要：只留名字的意思是用不了。
            if out[from..].contains(|c: char| c != '\t' && fmt::barred(c)) {
                out.truncate(from);
            } else {
                out.push('\n');
            }
        }
    });
}

/// 整份 `root` 里的模型 `m`，名字后面的几格；用不了的（不会用工具、只有别的接口）什么都不写。
#[lean]
fn row(root: Raw, m: Raw, out: &mut String) {
    // 走哪种接口：推荐的那一种，它不认识就头一个认识的。
    let mut api = index(APIS, b'\n', word(m, &["provider", "npm"], word(root, &["npm"], ""))).map(|i| (i, m));
    if let Some(kinds) = m.child("api") {
        kinds.fields(&mut |kind, v| {
            if let Some(i) = index(APIS, b'\n', kind).filter(|_| api.is_none() || kind == word(m, &["recommended_api"], "")) {
                api = Some((i, v));
            }
        });
    }
    if let Some((kind, api)) = api
        && at(m, &["capabilities", "tools", "supported"]).or(m.child("tool_call")).is_some_and(|v| v.0 == "true")
    {
        // 一家一份的写在这种接口下面；整份的写在模型或者整家那里。
        let base = word(api, &["base_url"], word(m, &["provider", "api"], word(root, &["api"], "")));
        fmt::put(out, &["\t", nth(DRIVERS, '\n', kind % 3), "\t", base]);
        facts(m, kind % 3, word(api, &["compatibility", "reasoning_field"], field(m)), out);
        price::write(m, out);
    }
}

/// 整份的里面，思考内容写在哪一格里交回去。
#[cold]
fn field(m: Raw<'_>) -> &str {
    word(m, &["interleaved", "field"], "")
}

/// 目录里的模型 `m` 的窗口到思考强度几格；`kind` 是走哪种接口，照 [`DRIVERS`] 的先后。
#[lean]
fn facts<'a>(m: Raw<'a>, kind: usize, field: &str, out: &mut String) {
    let limit = #[cold] |k| at(m, &["limit", k]).and_then(|v| v.as_u64()).unwrap_or(0);
    // 有的另外限制一次最多输入多少，比窗口小：压缩、占了百分之几都照它。
    let (most, input) = (limit("context"), limit("input"));
    let window = if input > 0 && (input < most || most == 0) { input } else { most };
    for n in [window, limit("output")] {
        out.push('\t');
        fmt::num(n, out);
    }
    let mut image = "\t";
    if let Some(v) = at(m, &["modalities", "input"]) {
        v.each(&mut |v| if v.0.starts_with("\"image") { image = "\ti" });
    }
    let cool = at(m, &["capabilities", "temperature"]).or(m.child("temperature")).is_some_and(|v| v.0 == "false");
    let named = #[cold] |v: Raw<'a>| if v.0 == "\"none\"" { "off" } else { v.as_str_raw().unwrap_or("") };
    let (mut all, mut switch, mut budget, mut old) = (String::new(), false, false, false);
    let mut each = #[cold] |v: Option<Raw<'a>>| {
        if let Some(v) = v {
            v.each(&mut |v| fmt::put(&mut all, &[named(v), " "]));
        }
    };
    let (thinks, mut on, mut usual) = (at(m, &["capabilities", "reasoning"]), m.child("reasoning"), None);
    if let Some(r) = thinks {
        on = r.child("supported").or(on);
        each(r.child("effort"));
        switch = r.child("toggle").is_some_and(|v| v.0 == "true");
        (budget, old) = (r.child("budget").is_some(), at(r, &["budget", "min"]).is_some());
    } else if let Some(v) = m.child("reasoning_options") {
        // 开关、预算两种没有 `values`。
        v.each(&mut #[cold] |o| {
            each(o.child("values"));
            let kind = word(o, &["type"], "");
            (switch, budget, old) = (switch || kind == "toggle", budget || kind == "budget_tokens", old || o.child("min").is_some());
        });
    }
    // 有开关的能关，没有档位的还能开。较早的 Claude 打开时要写好思考的预算，不会写，不列。
    let first = match (switch && index(&all, b' ', "off").is_none(), all.is_empty()) {
        (true, false) => "off ",
        (true, true) if !old || kind != 2 => "off on ",
        _ => "",
    };
    let all = join(&[first, &all]);
    // 没有指定的时候对方用的是第几档。
    if let Some(r) = thinks
        && let Some(v) = at(r, &["default", "value"])
    {
        usual = index(&all, b' ', match v.0 {
            "false" => "off",
            "true" => "on",
            _ => named(v),
        });
    }
    let always = all.is_empty() && !budget && on.is_some_and(|v| v.0 == "true");
    fmt::put(out, &[image, if field == "reasoning_content" { "r" } else { "" }, if cool { "t" } else { "" }, if always { "w" } else if !first.is_empty() && kind != 2 { "s" } else { "" }]);
    if let Some(i @ 0..=9) = usual {
        fmt::num(i as u64, out);
    }
    fmt::put(out, &["\t", &all]);
}

/// `m` 里照 `paths`（用空格隔开，写法见 [`price::find`]）找得着的，一样一样交给 `f`。
#[cold]
fn seek<'a>(m: Raw<'a>, paths: &str, f: &mut dyn FnMut(Raw<'a>)) {
    let mut i = 0;
    while let path = nth(paths, ' ', i)
        && !path.is_empty()
    {
        price::find(m, path).into_iter().for_each(&mut *f);
        i += 1;
    }
}

/// 对方的列表里，模型 `m` 自己写着的几样，写法同 [`rows`]，总是写满八格。不知道看不看得了图的，记号是空的，看不了的是 `-`；价格见
/// [`price::quote`]。
#[lean]
fn claims(m: Raw, out: &mut String) {
    let list = #[cold] |v: &Raw| v.0.starts_with('[');
    // 写明了走不了 chat 的，走它写的那一种。
    let mut can = 0u32;
    if let Some(ways) = m.child("supported_endpoints").filter(list) {
        ways.each(&mut #[cold] |w| can |= index(WAYS, b'\n', w.as_str_raw().unwrap_or("")).map_or(0, |i| 1 << i));
    }
    fmt::put(out, &["\t", if can & 1 == 0 { nth(DRIVERS, '\n', can.trailing_zeros() as usize) } else { "" }, "\t"]);
    for paths in [WINDOWS, OUTPUTS] {
        let mut least = 0;
        seek(m, paths, &mut #[cold] |v| {
            if let Some(n @ 1..) = v.as_u64()
                && (least == 0 || n < least)
            {
                least = n;
            }
        });
        out.push('\t');
        fmt::num(least, out);
    }
    let yes = #[cold] |v: Raw, path: &[&str]| at(v, path).map(|v| v.0 == "true");
    let mut image = yes(m, &["capabilities", "image_input", "supported"]);
    seek(m, INPUTS, &mut #[cold] |v| {
        if list(&v) {
            let mut any = false;
            v.each(&mut #[cold] |v| any |= v.0.starts_with("\"image"));
            image = Some(any);
        }
    });
    fmt::put(out, &["\t", match image {
        Some(true) => "i",
        Some(false) => "-",
        None => "",
    }, "\t"]);
    let (mut known, mut all) = (false, String::new());
    seek(m, LEVELS, &mut #[cold] |v| {
        if list(&v) {
            known = true;
            v.each(&mut #[cold] |v| {
                let name = v.child("effort").unwrap_or(v).as_str_raw().unwrap_or("");
                // 写进资料的一格、请求，还要上屏：只收平常的写法。
                if !name.is_empty() && name.bytes().all(#[cold] |b| b.is_ascii_alphanumeric() || b == b'-') {
                    fmt::put(&mut all, &[if matches!(name, "none" | "disabled") { "off" } else { name }, " "]);
                }
            });
        }
    });
    if let Some(v) = at(m, &["capabilities", "effort"]).filter(#[cold] |v| v.is_object()) {
        known = true;
        ORDER.split_terminator(' ').for_each(#[cold] |n| if yes(v, &[n, "supported"]) == Some(true) { fmt::put(&mut all, &[n, " "]) });
    }
    let from = out.len();
    for names in [ORDER, &all] {
        for name in names.split_terminator(' ') {
            if index(&all, b' ', name).is_some() && index(&out[from..], b' ', name).is_none() {
                fmt::put(out, &[name, " "]);
            }
        }
    }
    out.push_str(if known { "\t" } else { "?\t" });
    price::quote(m, out);
}

/// 两份资料（名字后面的几格）合成一份，接到 `out` 后面：`own` 是对方自己写的（见 [`claims`]，也可以是以前存下的一行），不知道的几格照 `got`。
#[lean]
fn fill(own: &str, got: &str, out: &mut String) {
    for i in 1..=7 {
        let (a, b) = (nth(own, '\t', i), nth(got, '\t', i));
        let cell = match (i, a) {
            (5, _) => {
                // 写着看不看得了图的，照它；以前存下的一行里，不知道的、还没有找过的记号不算。
                let sure = a.bytes().any(#[cold] |c| matches!(c, b'i' | b'-'));
                // 总是思考、平常用第几档，说的是目录里的那几档。
                let same = matches!(nth(own, '\t', 6), l if l == "?" || l == nth(got, '\t', 6));
                out.push('\t');
                let from = out.len();
                for (own, cell) in [(true, a), (false, b)] {
                    for c in cell.bytes() {
                        let skip = match c {
                            b'-' => true,
                            b'u' if own => true,
                            b'i' | b'u' => sure && !own,
                            b'?' => own,
                            b'm' => !own,
                            b's' if !own => !same,
                            b'w' | b'0'..=b'9' if !own => !same || out.as_bytes()[from..].iter().any(u8::is_ascii_digit),
                            _ => false,
                        };
                        if !skip && !out.as_bytes()[from..].contains(&c) {
                            out.push(c as char);
                        }
                    }
                }
                ""
            }
            (7, "-") => "",
            (3 | 4, "0") | (6, "?") | (7, "") => b,
            _ => a,
        };
        if i < 5 || i == 6 || i == 7 && !cell.is_empty() {
            out.push('\t');
        }
        out.push_str(cell);
    }
}

/// 看过整份目录的一段 `b`：`id` 这一家的（空的是每一家的）先攒在 `raw` 里（`on` 是正在攒），攒齐了交给 `f`。
#[lean]
fn pluck(mut b: &[u8], id: &str, scan: &mut Scan, on: &mut bool, raw: &mut Vec<u8>, f: &mut dyn FnMut(Raw)) {
    while !b.is_empty() {
        let (n, tok) = scan.next(b);
        if *on {
            fmt::keep(raw, &b[..n], MOST);
        }
        b = &b[n..];
        match tok {
            // 它只留键的头几个字节：像的先抄下来，再看里面写的编号。
            Tok::Value if scan.depth() == 1 => {
                *on = id.is_empty() || id.as_bytes().starts_with(scan.key());
                raw.clear();
            }
            Tok::End if scan.depth() == 1 && *on => {
                *on = false;
                core::str::from_utf8(raw).ok().and_then(json::root).filter(|v| id.is_empty() || word(*v, &["id"], "") == id).into_iter().for_each(&mut *f);
            }
            Tok::Bad => return,
            _ => {}
        }
    }
}

/// 配置里写着的两样。目录从哪取：没有写的是 [`CATALOG`]，写着的环境变量里没有的是空的，不取。`id` 这一家的模型，一项一行；写着 `catalog` 的，
/// 后面两格是目录里的哪一家、哪一个。`other` 是代替写着的那份目录的，空的是没有。
#[lean]
fn written(c: &Conf, text: &str, id: &str, other: String) -> (String, String) {
    let (mut from, mut mine) = (String::from(CATALOG), String::new());
    conf::each(text, &mut Vec::new(), &mut #[cold] |_, k, v| {
        match k {
            URL if http::parse_url(v).is_ok() => from = v.into(),
            URL_ENV => from = c.var(v),
            _ => {}
        }
        if let Some((name, item)) = own(k, id) {
            mine.push_str(name);
            if item == "catalog"
                && !v.contains(fmt::barred)
                && let Some((whose, like)) = split(v, '/')
            {
                fmt::put(&mut mine, &["\t", whose, "\t", like]);
            }
            mine.push('\n');
        }
        Ok(())
    });
    (if other.is_empty() { from } else { other }, mine)
}

/// 问目录：同 [`get`]。没有连上的、它拒绝了的，说的是目录，不是模型服务，也不是密钥。
#[lean]
fn ask(from: &str, tail: &str, on: &mut dyn FnMut(&[u8])) -> Result<(), String> {
    get(from, tail, &join(&["User-Agent: ", prompt::word(prompt::word::AGENT), "\r\n"]), on)
        .map_err(#[cold] |w| w.strip_prefix("cannot connect to the provider: ").or(w.starts_with("HTTP ").then_some(&w)).map(#[cold] |why| join(&[AWAY, why])).unwrap_or(w))
}

/// 编号写进网址：里面有别的字的，目录里不会有。
#[cold]
fn plain(id: &str) -> bool {
    id.bytes().all(#[cold] |b| b.is_ascii_alphanumeric() || b"-_.".contains(&b))
}

/// 整份的目录在 `from` 后面的哪里：写着别的路径的，那里就是整份。
#[lean]
fn whole(from: &str) -> Result<&'static str, String> {
    let path = http::parse_url(from)?.path;
    Ok(if path.is_empty() || path.ends_with(WHOLE) { WHOLE } else { "" })
}

/// `from` 那里的目录里 `id` 这一家的模型，写法同 [`rows`]。`from` 只有主机名的、写着整份的（`/api.json`）的，先要一家一份的。
#[lean]
fn catalog(from: &str, id: &str, out: &mut String) -> Result<(), String> {
    if !plain(id) {
        return Err(NONE.into());
    }
    let mut raw = Vec::new();
    let whole = whole(from)?;
    if !whole.is_empty() && ask(from, &join(&["/experimental/v2.0/providers/", id, ".json"]), &mut |b| fmt::keep(&mut raw, b, MOST)).is_ok() {
        core::str::from_utf8(&raw).ok().and_then(json::root).into_iter().for_each(#[cold] |v| rows(v, out));
    }
    if !out.is_empty() {
        return Ok(());
    }
    // 那个地址写着「实验」：没了、变样了，从整份的里挑出这一家。整份有 7 MB，不攒。
    let (mut scan, mut on) = (Scan::default(), false);
    ask(from, whole, &mut |b| pluck(b, id, &mut scan, &mut on, &mut raw, &mut #[cold] |v| if out.is_empty() { rows(v, out) }))?;
    // 不是完整的一份（半路上谁插进来的网页）：不能说没有。
    if out.is_empty() { Err(if scan.end() { NONE } else { BROKEN }.into()) } else { Ok(()) }
}

/// 目录里的一家 `v` 照名字放进 `all`，写法见 [`offered`]。
#[lean]
fn offer(v: Raw, all: &mut Vec<String>) {
    let (id, mut one, mut keys) = (word(v, &["id"], ""), String::new(), Vec::new());
    // 整份的里面没有写用途，有模型的就列。
    let mut talks = v.child("types").is_none() && v.child("models").is_some();
    v.child("types").into_iter().for_each(#[cold] |v| v.each(&mut #[cold] |v| talks |= v.0 == "\"chat\""));
    if id.is_empty() || !plain(id) || !talks {
        return;
    }
    v.child("name").map(#[cold] |v| v.unescape_into(&mut one));
    if one.is_empty() || one.contains(fmt::barred) {
        one = id.into();
    }
    v.child("env").into_iter().for_each(#[cold] |v| v.each(&mut #[cold] |v| keys.push(v.as_str_raw().unwrap_or(""))));
    fmt::put(&mut one, &["\t", id, "\t", if let [key] = keys[..] && plain(key) { key } else { "" }]);
    let low = one.to_ascii_lowercase();
    all.insert(all.partition_point(#[cold] |x| x.to_ascii_lowercase() < low), one);
}

/// `from` 那里的目录里有哪几家，照名字排：一行一家，名字、编号、密钥常放在哪个环境变量里（有几个的说不准，是空的）。对话用不了的不列。先取
/// 只有几家说明的那一份（70 kB），取不到时才读整份，整份不攒。
#[lean]
fn offered(from: &str) -> Result<String, String> {
    let (whole, mut raw, mut all) = (whole(from)?, Vec::new(), Vec::new());
    if !whole.is_empty() && ask(from, "/experimental/v2.0/index.json", &mut #[cold] |b| fmt::keep(&mut raw, b, MOST)).is_ok() {
        let list = core::str::from_utf8(&raw).ok().and_then(json::root).and_then(#[cold] |v| v.child("providers"));
        list.into_iter().for_each(#[cold] |v| v.fields(&mut #[cold] |_, v| offer(v, &mut all)));
    }
    if all.is_empty() {
        let (mut scan, mut on) = (Scan::default(), false);
        ask(from, whole, &mut #[cold] |b| pluck(b, "", &mut scan, &mut on, &mut raw, &mut #[cold] |v| offer(v, &mut all)))?;
        if !scan.end() || all.is_empty() {
            return Err(BROKEN.into());
        }
    }
    // 标准库的 `join` 每多一种类型多几百字节，还落在平常走的那一段。
    let mut out = String::new();
    all.iter().for_each(#[cold] |l| fmt::put(&mut out, &[l, "\n"]));
    Ok(out)
}

/// `--vendors <编号>`：给配置程序看的，什么都不存。编号空着的是目录里的每一家（见 [`offered`]）；不空的是这一家多数模型走的接口
/// （[`DRIVERS`] 里的）和地址，中间一个制表符，地址里可能有 `${…}` 这样要人换掉的一段。
#[lean]
pub fn vendors(id: &str, host: Host, from: String, other: conf::Other) -> Result<String, (String, i32)> {
    let c = conf::read(host, String::new(), None, other);
    let from = written(&c, &c.file("config.toml").unwrap_or_default(), "", from).0;
    if opt::CATALOG_UPDATE.get() == 0 || from.is_empty() {
        return Err((String::new(), OFF));
    }
    if id.is_empty() {
        return offered(&from).map_err(#[cold] |w| (w, 2));
    }
    let mut rows = String::new();
    catalog(&from, id, &mut rows).map_err(#[cold] |w| (w, 2))?;
    let way = #[cold] |l| (nth(l, '\t', 1), nth(l, '\t', 2));
    let (mut most, mut best) = (0, ("", ""));
    for l in rows.lines().filter(#[cold] |l| l.contains('\t')) {
        let n = rows.lines().filter(#[cold] |r| way(r) == way(l)).count();
        if n > most {
            (most, best) = (n, way(l));
        }
    }
    if most == 0 || index(SEALED, b'\n', id).is_some() { Err((String::new(), UNFIT)) } else { Ok(join(&[best.0, "\t", best.1])) }
}

/// 比名字用的写法：取最后一个 `/` 后面的，小写（只管英文字母），空格、`_`、`.`、`-` 连成的一串当成一个 `-`，两头的不要。
#[lean]
fn loose(name: &str) -> String {
    let (mut out, mut gap) = (String::new(), false);
    for c in name[name.rfind('/').map_or(0, |i| i + 1)..].chars() {
        if matches!(c, ' ' | '_' | '.' | '-') {
            gap = !out.is_empty();
        } else {
            if core::mem::take(&mut gap) {
                out.push('-');
            }
            out.push(c.to_ascii_lowercase());
        }
    }
    out
}

/// 要在整份目录里照名字找资料的一个模型。
struct Seek<'a> {
    name: &'a str,
    /// 对方自己写的几格，见 [`claims`]。
    own: &'a str,
    like: String,
    /// 到这里为止最合适的那一条：排在第几（见 [`Seek::weigh`]，小的好），和它的几格。
    rank: String,
    got: String,
}

impl Seek<'_> {
    /// 目录里 `id` 这一家的模型 `m`（名字是 `name`，照 [`loose`] 写是 `like`）更合适的话，换成它。先后：
    ///
    /// 1. 就是这一家（`ours`，地址一样）的，名字一样；写法不一样的在后。
    /// 2. 随便哪一家的，名字一字不差。
    /// 3. 写法不一样的；再是去掉末尾几截以后一样的，去得少的在前。只剩一截、又没有数字的（`claude`）不算。
    ///
    /// 一样合适的有几家时，先用这一家自己的，再用原厂的，都没有的用编号排在最前的那一家，它的价格不算数。
    #[lean]
    fn weigh(&mut self, id: &str, ours: bool, name: &str, like: &str, m: Raw, (kind, free): (usize, bool)) {
        let rest = self.like.strip_prefix(like).unwrap_or("?");
        let far = rest.bytes().filter(|&b| b == b'-').count() as u8;
        let vague = far > 0 && !like.bytes().any(|b| b == b'-' || b.is_ascii_digit());
        if like.is_empty() || vague || !(rest.is_empty() || rest.starts_with('-')) {
            return;
        }
        let family = loose(word(m, &["family"], name));
        let mut brand = nth(&family, '-', 0);
        while let [.., b'0'..=b'9'] = brand.as_bytes() {
            brand = &brand[..brand.len() - 1];
        }
        let makers = pick(MAKERS.as_bytes(), brand).and_then(#[cold] |l| core::str::from_utf8(l.get(brand.len() + 1..)?).ok()).unwrap_or("");
        let whose = if ours { 0 } else { index(makers, b' ', id).map_or(9, |i| i as u8 + 1) };
        let near = match (ours && far == 0, name == self.name) {
            (true, same) => !same as u8,
            (_, true) => 2,
            _ => 3 + far.min(100),
        };
        let mut rank = String::new();
        rank.push(near as char);
        rank.push(whose as char);
        rank.push_str(id);
        rank.push('\0');
        rank.push_str(name);
        if self.rank.is_empty() || rank < self.rank {
            self.got.clear();
            self.got.push_str("\t\t");
            facts(m, kind, field(m), &mut self.got);
            if whose < 9 && !free {
                price::write(m, &mut self.got);
            }
            self.rank = rank;
        }
    }
}

/// 接口地址在本机：只有这三种写法，局域网里别的机器不算。
#[cold]
fn local(url: &str) -> bool {
    http::parse_url(url).is_ok_and(#[cold] |u| matches!(u.host, "127.0.0.1" | "::1") || u.host.eq_ignore_ascii_case("localhost"))
}

/// 要不要为 `ids` 里的几家连到目录那里去：它只记网上的服务，都在本机的用不着。编号本来就是目录里的一家的，换成了本机的地址也算要：
/// 资料就是照它来的。
#[lean]
fn abroad(c: &Conf, text: &str, ids: &str) -> bool {
    ids.lines().any(#[cold] |id| {
        let r = Route::open(c, text, &join(&[id, "/"]), "");
        r.listed || !local(&r.url)
    })
}

/// 从 `from` 那里的整份目录里，给 `all` 照名字找资料（见 [`Seek::weigh`]）。整份有 7 MB，一次只留着一家。`url` 是这一家的地址，`kind` 是
/// 走哪种接口，见 [`facts`]。
#[lean]
fn borrow(from: &str, url: &str, kind: usize, all: &mut [Seek]) -> Result<(), String> {
    let home = #[cold] |u: &str| {
        let u = stem(u);
        let u = u.strip_suffix('/').unwrap_or(u);
        // 就地改：`to_ascii_lowercase` 会在平常走的一段里另留一个函数。
        let mut u = String::from(u.strip_suffix("/v1").unwrap_or(u));
        u.make_ascii_lowercase();
        u
    };
    let (own, mut scan, mut on, mut raw) = (home(url), Scan::default(), false, Vec::new());
    // 本机的服务不花钱。
    let free = local(url);
    let mut any = false;
    let mut each = #[cold] |v: Raw| {
        let (id, ours) = (word(v, &["id"], ""), home(word(v, &["api"], "")) == own);
        if let Some(models) = v.child("models") {
            any = true;
            models.fields(&mut #[cold] |_, m| {
                let mut n = String::new();
                if name(m, &mut n) {
                    let like = loose(&n);
                    all.iter_mut().for_each(|s| s.weigh(id, ours, &n, &like, m, (kind, free)));
                }
            });
        }
    };
    ask(from, whole(from)?, &mut |b| pluck(b, "", &mut scan, &mut on, &mut raw, &mut each))?;
    // 一家都没有的不是目录：路上谁回的一句 `{"error":…}`。
    if scan.end() && any { Ok(()) } else { Err(BROKEN.into()) }
}

/// 对方自己列的模型，写法同 [`rows`]：名字，和它自己写着的几样（[`claims`]）。`tail` 是列模型的地址。
#[lean]
fn listed(url: &str, tail: &str, headers: &str, out: &mut String) -> Result<(), String> {
    let mut raw = Vec::new();
    get(url, tail, headers, &mut |b| fmt::keep(&mut raw, b, MOST))?;
    let list = core::str::from_utf8(&raw).ok().and_then(json::root).and_then(|v| v.child("data")).ok_or(NOT_LIST)?;
    list.each(&mut |m| {
        if name(m, out) {
            claims(m, out);
            out.push('\n');
        }
    });
    Ok(())
}

/// 对方列的几个 `old`，再加上配置里写着的 `id` 这一家的，写法同 [`listed`]。对方没有给列表的，`old` 是上一次存下的：给不出列表，也可能是它后面的
/// 服务正好没有起来，以前列过的不能丢。
#[lean]
fn mentioned(c: &Conf, text: &str, id: &str, old: &str) -> String {
    let (mut all, whole) = (String::new(), join(&[id, "/"]));
    for l in old.lines().filter(#[cold] |l| !unlisted(l)) {
        fmt::put(&mut all, &[l, if l.contains('\t') { "" } else { UNKNOWN }, "\n"]);
    }
    let mut add = #[cold] |name: &str| {
        if !name.is_empty() && !name.contains(fmt::barred) && pick(all.as_bytes(), name).is_none() {
            fmt::put(&mut all, &[name, MENTIONED, "\n"]);
        }
    };
    add(c.given().strip_prefix(&whole[..]).unwrap_or(""));
    conf::each(text, &mut Vec::new(), &mut #[cold] |_, k, v| {
        if k == "models.chat" || tier::takes(k) {
            add(v.strip_prefix(&whole[..]).unwrap_or(""));
        }
        add(own(k, id).map_or("", |x| x.0));
        Ok(())
    });
    all
}

/// 收下 `/model` 要列的一个模型：`供应商/模型`、供应商占几个字节、窗口有多大（0 是不知道）、为什么用不了（空的是还没有取来有哪些模型）。模型空着的
/// 说的是这一家。
pub type Each<'a> = dyn FnMut(&str, usize, u32, Option<&str>) + 'a;

/// 键 `k` 是不是 `id` 这一家的哪个模型的一项：是哪个模型、哪一项。
#[lean]
pub fn own<'a>(k: &'a str, id: &str) -> Option<(&'a str, &'a str)> {
    let ("providers", k) = seg(k) else { return None };
    let (whose, k) = seg(k);
    let ("models", k) = seg(k) else { return None };
    Some(seg(k)).filter(|x| whose == id && !x.1.is_empty() && !x.0.contains(fmt::barred))
}

/// 配置里写着的几家，加上默认的那一家；一行一个编号。
#[lean]
pub fn ids(c: &Conf, text: &str) -> String {
    let mut all = String::new();
    let mut add = |id: &str, own: bool| {
        // 列过的不再看：`bare` 每次都要读一遍整份，一家可能写着几百个模型。
        if !id.is_empty() && index(&all, b'\n', id).is_none() && !(own && common::bare(text, id)) {
            fmt::put(&mut all, &[id, "\n"]);
        }
    };
    conf::each(text, &mut Vec::new(), &mut #[cold] |_, k, _| {
        if let ("providers", k) = seg(k) {
            add(seg(k).0, true);
        }
        Ok(())
    });
    add(c.route.id(), false);
    all
}

/// `id` 这一家的资料还没有，或者是很久以前取的、有的模型只存了名字（以前的版本是这样存的）。没有密钥的不算：用不了。
#[lean]
pub fn stale(c: &Conf, text: &str, id: &str) -> bool {
    let r = Route::open(c, text, &join(&[id, "/"]), "");
    // 写成 `match`：`map_or` 会在平常走的一段里另留一个函数。
    let path = c.models(id, ".tsv");
    !r.locked && match (fsx::stat(&path), std::fs::read_to_string(&path)) {
        (Ok(at), Ok(all)) => fmt::now_ms().saturating_sub(at.ms()) >= opt::REFRESH_S.get() as u64 * 1000 || all.lines().any(#[cold] |l| split(l, '\t').is_none()),
        _ => true,
    }
}

/// `rows` 里有对方列的模型。全是照配置里的名字存的，说明它没有列模型的地方，那几个就是全部。
#[inline]
pub fn offers(rows: &str) -> bool {
    rows.lines().any(#[cold] |l| !unlisted(l))
}

/// 配置里的几家，每一个模型交给 `f`。取来过资料的照对方列的，另外加上人写了 `added` 的；没有取来过的照配置里写着的，另外说一声这一家怎么了，
/// `why` 交回它为什么没有取来（空的是还在取）。没有密钥的只说这一句。
#[lean]
pub fn each<'a>(c: &Conf, text: &str, why: &dyn Fn(&str) -> &'a str, f: &mut Each) {
    for id in ids(c, text).lines() {
        let whole = join(&[id, "/"]);
        let r = Route::open(c, text, &whole, "");
        if r.locked {
            f(&whole, id.len(), 0, Some(NO_KEY));
            continue;
        }
        let rows = std::fs::read_to_string(c.models(id, ".tsv")).unwrap_or_default();
        // 配置里写着的几个：名字、窗口、要不要另外加上。
        let mut mine: Vec<(String, u32, bool)> = Vec::new();
        conf::each(text, &mut Vec::new(), &mut |_, k, v| {
            if let Some((name, item)) = own(k, id) {
                let i = mine.iter().position(|m| m.0 == name).unwrap_or_else(|| {
                    mine.push((name.into(), 0, rows.is_empty()));
                    mine.len() - 1
                });
                match item {
                    "window" => mine[i].1 = fmt::parse_u64(v).unwrap_or(0) as u32,
                    "added" => mine[i].2 |= v == "true",
                    _ => {}
                }
            }
            Ok(())
        });
        // 名字里有双引号的，默认的模型写不进配置。
        let mut give = #[cold] |name: &str, window: u32| {
            if !name.contains('"') {
                f(&join(&[&whole, name]), id.len(), window, None);
            }
        };
        let real = offers(&rows);
        for l in rows.lines() {
            let name = nth(l, '\t', 0);
            let mut added = false;
            let own = mine.iter_mut().find(|m| m.0 == name).map_or(0, |m| {
                added = core::mem::take(&mut m.2);
                m.1
            });
            if real && !added && unlisted(l) {
                continue;
            }
            give(name, if own > 0 { own } else { fmt::parse_u64(nth(l, '\t', 3)).unwrap_or(0) as u32 });
        }
        mine.iter().filter(|m| m.2).for_each(|m| give(&m.0, m.1));
        if rows.is_empty() {
            f(&whole, id.len(), 0, Some(why(id)));
        }
    }
    settled();
}

/// 一行里头 `n` 格后面的，连着前面的制表符；没有的是空的。
#[cold]
fn tail(l: &str, mut n: usize) -> &str {
    let at = l.bytes().position(|b| {
        n -= (b == b'\t') as usize;
        n == 0
    });
    at.map_or("", |i| &l[i..])
}

/// `rows` 里 `name` 的那一行：先找一字不差的，再照 [`loose`] 找有资料的，几行都像的取最前面的字母。
#[lean]
fn find<'a>(rows: &'a str, name: &str) -> Option<&'a str> {
    if let Some(l @ [_, ..]) = pick(rows.as_bytes(), name) {
        return core::str::from_utf8(l).ok();
    }
    let (like, mut best) = (loose(name), None);
    for l in rows.lines() {
        if !tail(l, 1).is_empty() && loose(nth(l, '\t', 0)) == like && best.is_none_or(#[cold] |b| l < b) {
            best = Some(l);
        }
    }
    best
}

/// 一行资料说的模型，对方没有列、是照配置里写着的名字存的。
#[cold]
pub fn unlisted(l: &str) -> bool {
    nth(l, '\t', 5).as_bytes().contains(&b'm')
}

/// `id` 这一家的 `list` 里的每个模型：`all`（目录里这一家的）里有的用它的资料，没有的照名字去找（`look`），和它自己写的合成一行。
#[lean]
fn merge(id: &str, list: &str, all: &str, look: &mut dyn FnMut(&mut [Seek])) -> String {
    let ours = #[cold] |l: &&str| !(id == NOT_OURS.0 && nth(l, '\t', 0).ends_with(NOT_OURS.1));
    let mut seeks = Vec::new();
    for l in list.lines().filter(ours) {
        let name = nth(l, '\t', 0);
        if find(all, name).is_none() {
            seeks.push(Seek { name, own: &l[name.len()..], like: loose(name), rank: String::new(), got: UNKNOWN.into() });
        }
    }
    if !seeks.is_empty() {
        look(&mut seeks);
    }
    let (mut out, mut seeks) = (String::new(), seeks.iter());
    for l in list.lines().filter(ours) {
        let name = nth(l, '\t', 0);
        match find(all, name) {
            None => {
                out.push_str(name);
                if let Some(s) = seeks.next() {
                    fill(s.own, &s.got, &mut out);
                }
                out.push('\n');
            }
            Some(row) if !tail(row, 1).is_empty() => {
                let (all, marks) = (tail(row, 1), tail(row, 5));
                let more = if unlisted(l) && !unlisted(row) { "\tm" } else { "" };
                fmt::put(&mut out, &[name, &all[..all.len() - marks.len()], more, marks.get((more.len() > 0) as usize..).unwrap_or(""), "\n"]);
            }
            // 目录里有、又只有名字的是用不了的。
            _ => {}
        }
    }
    out
}

/// 配置里写了 `catalog` 的模型（`mine`，见 [`written`]），资料换成目录里那一个的，放进 `all`；目录里没有的不动。接口和地址还是 `whose`
/// 这一家的：地址照别家的写，密钥就发到别家去了。`away` 是它的地址只有目录知道。
#[lean]
fn lend(from: &str, whose: &str, mine: &str, away: bool, all: &mut String) -> Result<(), String> {
    let ours = all.clone();
    let spare = split(&ours, '\t').filter(|_| away).map_or("", |x| x.1);
    let mut read = Vec::new();
    if !ours.is_empty() {
        read.push((whose, ours.clone()));
    }
    for l in mine.lines().filter(|l| l.contains('\t')) {
        let [name, p, like] = [0, 1, 2].map(|i| nth(l, '\t', i));
        let i = read.iter().position(|x| x.0 == p).unwrap_or(read.len());
        if i == read.len() {
            let mut rows = String::new();
            match catalog(from, p, &mut rows) {
                Err(why) if why != NONE => return Err(why),
                _ => read.push((p, rows)),
            }
        }
        let Some((_, row)) = find(&read[i].1, like).and_then(|r| split(r, '\t')) else { continue };
        // 接口、地址两格：自己这一行的；没有的，照头一个用得了的。
        let own = find(&ours, name).and_then(|r| split(r, '\t')).map_or(spare, |x| x.1);
        let driver = nth(if own.is_empty() { row } else { own }, '\t', 0);
        let mut new = join(&[name, "\t", driver, "\t", nth(own, '\t', 1), tail(row, 2), "\n"]);
        for r in all.lines() {
            if nth(r, '\t', 0) != name {
                fmt::put(&mut new, &[r, "\n"]);
            }
        }
        *all = new;
    }
    Ok(())
}

/// 取 `id` 这一家的模型，存进缓存目录。先看目录，再问它自己：它列了的以它为准，目录只补资料。目录里应该有它、却取不到目录的，什么都不存：存下
/// 以后就不再取了，窗口、思考强度一直没有。它列了、目录里没有的，照它自己写的，再照名字在整份目录里找；这一次找不了的，用上一次找到的。人关掉了
/// 目录的，拿上一次存下的当目录。
/// `other` 见 [`conf::Other`]，`from` 见 [`written`]。
#[lean]
pub fn fetch(id: &str, host: Host, from: String, other: conf::Other) -> Result<(), (String, i32)> {
    let c = conf::read(host, String::new(), None, other);
    let text = c.whole();
    let mut r = Route::open(&c, &text, &join(&[id, "/"]), "");
    let old = std::fs::read_to_string(c.models(r.id(), ".tsv")).unwrap_or_default();
    let (mut all, mut names, mut failed) = (String::new(), String::new(), Ok(()));
    let (twin, (mut from, mine)) = (route::twin(&text, r.id()), written(&c, &text, r.id(), from));
    if opt::CATALOG_UPDATE.get() == 0 {
        from.clear();
    }
    let whose = if twin.is_empty() { String::from(r.id()) } else { twin };
    // 目录里没有的，没有接口那一格。
    for l in old.lines().filter(|l| from.is_empty() && !nth(l, '\t', 1).is_empty()) {
        if r.listed || mine.lines().any(#[cold] |m| m.contains('\t') && nth(m, '\t', 0) == nth(l, '\t', 0)) {
            fmt::put(&mut all, &[l, "\n"]);
        }
    }
    if r.listed && !from.is_empty() {
        failed = catalog(&from, &whose, &mut all);
    }
    let code = if failed.as_ref().is_err_and(|w| w == NONE) { NO_SUCH } else { 2 };
    // 只有目录知道地址的一家，照它头一个用得了的模型。
    let (away, alone) = (r.url.is_empty(), all.is_empty());
    if away {
        r.reach(nth(split(&all, '\t').map_or("", |x| x.1), '\t', 1));
    }
    if failed.is_ok() && !from.is_empty() {
        failed = lend(&from, &whose, &mine, away, &mut all);
    }
    // 缺了什么，问不了它自己。
    let headers = r.headers("models", (0, 0)).filter(|_| !(r.url.is_empty() || all.is_empty() && failed.is_ok() && !r.lack().is_empty()));
    let short = headers.is_none();
    // 不写的一次只给二十个。
    let tail = if r.api() == Api::Anthropic && !r.url.contains('?') { "/models?limit=1000" } else { "/models" };
    let own = headers.map_or_else(|| Err(r.lack()), |h| listed(&r.url, tail, &h, &mut names));
    let own = own.map_err(|mut why| {
        r.hide(&mut why);
        why
    });
    // 自己填的一家，没有列模型的地方的，或者列了、没有列正在用的那个：配置里写着的几个照样找资料，不然不知道它的窗口，不会自动压缩。别的原因取
    // 不到的不找：存下以后，`/model` 只照这几个列。
    let none = own.as_ref().is_err_and(#[cold] |w| w.starts_with("HTTP 404") || w.starts_with("HTTP 405"));
    if !r.listed && (none || !names.is_empty()) {
        names = mentioned(&c, &text, r.id(), if none { &old } else { &names });
    }
    // 有目录就够用。目录也没有的说它自己的错；没有问它的，说目录的。
    if all.is_empty() && names.is_empty() && own.is_err() && !(short && failed.is_err()) {
        failed.clone_from(&own);
    }
    failed.map_err(|w| (w, code))?;
    // 换了资料的，对方没有列它也留着，不然说话时没有资料。资料全是换来的、又不知道对方有哪些的，配置里写着的都留着：存下以后，`/model` 只照这一份列。
    let mut list = String::from(if names.is_empty() { &all } else { &names });
    for l in mine.lines() {
        let name = nth(l, '\t', 0);
        let keep = l.contains('\t') && pick(all.as_bytes(), name).is_some() || names.is_empty() && alone && !all.is_empty();
        if keep && pick(list.as_bytes(), name).is_none() {
            fmt::put(&mut list, &[name, MENTIONED, "\n"]);
        }
    }
    let out = merge(&whose, &list, &all, &mut #[cold] |all| {
        let near = !from.is_empty() && !abroad(&c, &text, &ids(&c, &text));
        if near || from.is_empty() || borrow(&from, &r.url, r.api() as usize, all).is_err() {
            for s in all {
                // 记着 `?` 的，上一次也没有找成。
                let had = pick(old.as_bytes(), s.name).map_or("", #[cold] |l| core::str::from_utf8(&l[s.name.len()..]).unwrap_or(""));
                s.got = if had.is_empty() || nth(had, '\t', 5).as_bytes().contains(&b'?') { if near { UNKNOWN } else { MISSED } } else { had }.into();
            }
        }
    });
    if out.is_empty() {
        return Err((EMPTY.into(), 2));
    }
    // 两个窗口可以同时在取：临时文件各写各的。
    let mut pid = String::from(".");
    fmt::num(std::process::id() as u64, &mut pid);
    let dir = c.models("", "");
    fsx::sweep(&dir);
    let wrote = fsx::mkdir_p(&dir).and_then(|_| fsx::write_atomic(&c.models(r.id(), ".tsv"), &c.models(r.id(), &pid), out.as_bytes()));
    wrote.map_err(|e| (fsx::strerror(e.raw_os_error().unwrap_or(0)), 2))?;
    if names.is_empty() { own.and(Err(EMPTY.into())) } else { own }.map_err(|why| (why, NO_OWN_LIST))
}

#[cfg(test)]
#[path = "models_tests.rs"]
mod tests;
