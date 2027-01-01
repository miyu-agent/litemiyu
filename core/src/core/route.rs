//! 用哪一家的哪个模型：地址、请求头、密钥和模型的资料从哪来。
//!
//! 三处的资料照先后读，后面的盖过前面的：出厂认识的几家（[`KNOWN`]）、模型目录（见 [`super::models`]）、`config.toml` 里的
//! `[providers.*]`。头一处的写法和 `config.toml` 一样，读的是同一段代码。这里只留现在用的那一家、那个模型。

use crate::base::split::lean;
use std::cell::Cell;
use std::fs::File;
use std::path::Path;

use super::api::{Api, How};
use super::conf::{self, Conf, list};
use super::price::{self, Tier};
use super::{common, learned, opt, prompt::word, tier};
use super::tools::join;
use crate::base::opt::{Kind, Why, index, nth, split, value};
use crate::base::split::{apart, boot};
use crate::base::{fmt, fsx};
use crate::net::http::parse_url;

/// 认识的几家，只写密钥就能用。没有写 `driver` 的，每个模型的接口和地址照模型目录。
pub const KNOWN: &str = apart!(
    "boot",
    r#"[providers.opencode-go]
base_url="https://opencode.ai/inference/go/openai/v1"
headers=["x-opencode-session: {session}"]
[providers.opencode]
base_url="https://opencode.ai/inference/openai/v1"
headers=["x-opencode-session: {session}"]
[providers.commandcode]
base_url="https://api.commandcode.ai/provider/v1"
headers=["CommandCode-Session-Id: {session}"]
[providers.deepseek]
base_url="https://api.deepseek.com"
driver="openai-chat"
[providers.openai]
base_url="https://api.openai.com/v1"
driver="openai-responses"
[providers.anthropic]
base_url="https://api.anthropic.com/v1"
driver="anthropic"
[providers.meta]
base_url="https://api.meta.ai/v1"
driver="openai-responses"
[providers.openrouter]
base_url="https://openrouter.ai/api/v1"
headers=["x-session-id: {session}"]
[providers.opendesign]
base_url="https://amr-link.open-design.ai/v1"
"#
);
/// 认识的几家里，模型目录没有收录的：资料像自己填的一家那样找。
const ABSENT: &str = "opendesign";

/// 几家自己的规矩：接口的主机名（下一级的也算），制表符后面每个字母是 [`Route::habits`] 的一位。照主机名认，临时换的地址、自己起的编号也用得上。
const HABITS: &str = apart!("boot", "api.deepseek.com\tabd\napi.meta.ai\tc\nmoonshot.ai\tdg\nmoonshot.cn\tdg\nkimi.com\tg\nkimi.ai\tg\nz.ai\tdh\nbigmodel.cn\tdh\naliyuncs.com\tej\nqwencloudapi.com\tej\nqianwenaiapi.com\tej\nopenrouter.ai\tf\napi.anthropic.com\ti\n");
/// 每条回答都带上 `reasoning_content` 那一格，即 `always_reasoning`。
const ALWAYS: u16 = 1 << 0;
/// 请求里写上最大输出，即 `send_max_output`。
const SEND_MAX: u16 = 1 << 1;
/// 调用前面的话标上 `commentary`，即 `mark_commentary`，见 [`How::commentary`]。
const COMMENTARY: u16 = 1 << 2;
/// chat 接口里思考的开关怎么写：`thinking.type`、`enable_thinking`、打开时写 `reasoning.enabled`。别家的，关写成强度 `none`，打开不写。
///
/// 只有这几家的模型照目录里的开关列 `off`：官方文档写明了怎么关。别家认不认 `none` 说不准，列出来选了，可能整个请求都被拒。都是 2026-12-24 看的：
/// - DeepSeek https://api-docs.deepseek.com/api/create-chat-completion `thinking.type`「If set to `disabled`, then use non-thinking model」；
/// - Kimi https://platform.kimi.ai/docs/api/chat `thinking.type`「Enable or disable thinking capability」；
/// - 智谱 https://docs.bigmodel.cn/cn/guide/capabilities/thinking `thinking.type`「禁用思考，直接给出回答」，国外的
///   https://docs.z.ai/api-reference/llm/chat-completion 一样；
/// - 百炼 https://www.alibabacloud.com/help/en/model-studio/qwen-api-via-openai-chat-completions `enable_thinking`「Whether to enable
///   thinking mode when using hybrid thinking models」；
/// - OpenRouter https://openrouter.ai/docs/api/reference/parameters `reasoning_effort`「enum (xhigh, high, medium, low, minimal, none)」。
pub const TYPED: u16 = 1 << 3;
pub const ENABLE: u16 = 1 << 4;
pub const ROUTED: u16 = 1 << 5;
/// chat 接口也带 `prompt_cache_key`；叫对方留着以前几轮的思考（平常会丢掉，缓存跟着断）。
pub const KEYED: u16 = 1 << 6;
pub const CLEARED: u16 = 1 << 7;
/// Messages 接口认新的一版。
const NEWER: u16 = 1 << 8;
/// 每分钟用得太多也说成额度用完，见 [`Route::plain`]。
const PACED: u16 = 1 << 9;
/// 不是照主机名来的：chat 接口的收尾有自己的写法，见 [`chat::special`](super::api::chat::special)。平常的看这一位就够。
pub const ODD: u16 = 1 << 10;
/// 不是照主机名来的：总是思考、没有档位的模型，见 [`super::models`]。
const WISE: u16 = 1 << 11;
/// 接口是写出来的，不是照资料来的。
const CHOSEN: u16 = 1 << 12;
/// [`Route::usual`] 里的一位，读完就去掉：有 `off` 这一档，是照目录里的开关写的。
const SWITCH: u8 = 1 << 7;
/// 头三样配置里写了的照配置，记在最高的三位。
const OWN: u32 = 13;

/// 能写哪几种接口。
pub const DRIVERS: &str = apart!("boot", "openai-chat\nopenai-responses\nanthropic\n");

/// 一家的几项（最后的 `key` 是把密钥直接写在这里的），和它的一个模型的几项。
const ITEMS: &str = apart!("boot", "base_url\ndriver\nheaders\nkey.secret\nkey.env\nkey\nalways_reasoning\nsend_max_output\nmark_commentary\nname\ncatalog\n");
const OF_MODEL: &str = apart!("boot", "window\nmax_output\ninputs\nreasoning\neffort\nadded\nprice.input\nprice.output\nprice.cache_read\nprice.cache_write\nprice.currency\nprice_multiplier\ntemperature\ncatalog\n");

/// 这几个头由程序自己写。
const RESERVED: &str = apart!("boot", "host content-length transfer-encoding connection content-type accept ");

/// 发请求的时候才知道的几种占位。填好了的头里它们是 0 到 3 这几个字节：头里不会有。`session_digest` 是旧版的写法，和头一种一样。
const LATER: &str = apart!("boot", "session\nmodel\ncontext_window\nmax_output\nsession_digest\n");

// 写错了的怎么说：`tx::BAD_SAY` 里的第几句。
pub const SAY_URL: u8 = 0;
pub const SAY_KEY_MOVED: u8 = 1;
pub const SAY_MODEL: u8 = 2;
const SAY_DRIVER: u8 = 3;
pub const SAY_KEY: u8 = 4;
pub const SAY_LIST: u8 = 5;
pub const SAY_PRESET: u8 = 6;
pub const SAY_RATE: u8 = 7;
pub const SAY_UNIT: u8 = 8;
pub const SAY_TIMES: u8 = 9;
pub const SAY_OUTSIDE: u8 = 10;
const SAY_TEMPERATURE: u8 = 11;
pub const SAY_CATALOG: u8 = 12;
const SAY_TWIN: u8 = 13;

/// 温度至多是多少，百万分之一为单位。
pub const HOTTEST: u64 = 2_000_000;
/// 资料里写着不收温度的模型。
const REFUSED: u32 = u32::MAX;

/// 列表里没有密钥的一家；发请求时说得更细，见 [`Route::lack`]。
pub const NO_KEY: &str = "no API key";

/// 看不看得了图。
#[derive(Clone, Copy, Default, PartialEq)]
#[cfg_attr(any(test, feature = "testing"), derive(Debug))]
pub enum Image {
    #[default]
    No,
    Yes,
    /// 哪里都没有写：当成看得了，带着图的请求被退回来，去掉图再试一次（[`super::Core::strip`]）。
    Unsure,
    /// 哪里都没有写，试过不收。
    Refused,
}

#[derive(Default)]
#[cfg_attr(any(test, feature = "testing"), derive(Clone))]
pub struct Route {
    /// `供应商/模型`：真正用的那一个，记进日志的回答里。
    pub model: String,
    /// 它是模型分级的第几档填的，0 是没有用一档。给人看的、会话记的是那一档，见 [`Route::reference`]。
    pub tier: u8,
    /// 发给对方的名字从 `model` 的第几个字节起。
    at: usize,
    pub url: String,
    /// [`DRIVERS`] 里的第几种；没有写的当头一种。
    driver: Option<u8>,
    /// 一条条 `名字: 值`，各以 `\r\n` 收尾。
    headers: String,
    /// 里面的 `Authorization` 是 `key` 这一项变来的，不是人自己写的头：叫什么名字照接口定。
    keyed: bool,
    /// `headers` 里用上的密钥，一行一个：报错里有它们的要抹掉。
    secrets: String,
    /// 有一个密钥取不到。
    pub locked: bool,
    /// 配置里从哪几个环境变量取密钥（每个前面有空格和等号，见 `tool.hidden_env`），哪一家的都算。
    pub(crate) hidden: String,
    /// 思考强度；空的是不发。
    pub effort: String,
    /// 有哪几档思考强度，每一档后面一个空格；不知道的是 `None`。
    levels: Option<Box<str>>,
    /// 价格，便宜的几档在前；不知道的是空的。读配置的时候先放着配置里写的，见 [`price::settle`]。
    pub(crate) prices: Box<[Tier]>,
    pub window: u32,
    /// 对方报太长时写的窗口有多大（见 [`super::fault::limit`]），只在这一次运行里算数；没有报过的是 0。
    pub limit: Cell<u32>,
    /// 写着的最大输出太大，对方因此报太长以后，至多写多少；没有报过的是 0。
    pub most: Cell<u32>,
    max_output: u32,
    /// 温度，百万分之一为单位，多记一；0 是不发。
    pub temperature: u32,
    pub image: Cell<Image>,
    /// 这一家自己的规矩，见 [`HABITS`]。
    pub(crate) habits: u16,
    /// 没有指定强度时，对方用的是 [`Route::levels`] 里的第几档，多记一；0 是不知道。
    usual: u8,
    /// 人要关掉思考，这个模型关不掉，还没有说，见 [`super::Core::still_thinks`]。
    pub still_thinks: Cell<bool>,
    /// 模型目录里可能有这一家。
    pub listed: bool,
    /// 模型的资料还没有取过，或者没有取全。
    pub want: bool,
}

/// 每个会话、每次请求拿着的是同一份，连着两个引用计数一起分配。分配器（mallocng）的一格放得下 236 字节，再大就要占 288 字节的一格。
#[cfg(target_pointer_width = "64")]
const _: () = assert!(size_of::<Route>() + 16 <= 236);

/// 键名最前面的一截，和点后面剩下的。名字里有点的写在引号里；点的两边可以有空格。引号后面紧跟着别的字的，不算写在引号里。
#[boot]
pub fn seg(key: &str) -> (&str, &str) {
    let key = unpad(key);
    if let q @ Some(b'"' | b'\'') = key.as_bytes().first().copied()
        && let Some((name, rest)) = split(&key[1..], q.unwrap_or(0) as char)
        && let rest = unpad(rest)
        && (rest.is_empty() || rest.starts_with('.'))
    {
        return (name, rest.strip_prefix('.').unwrap_or(""));
    }
    let (mut name, rest) = split(key, '.').unwrap_or((key, ""));
    while let Some(s) = name.strip_suffix(' ') {
        name = s;
    }
    (name, rest)
}

/// 去掉开头的空格。`trim` 认全部空白，展开一处就是三百字节。
#[boot]
pub fn unpad(mut s: &str) -> &str {
    while let Some(rest) = s.strip_prefix(' ') {
        s = rest;
    }
    s
}

/// 把 `text` 里的占位换掉，接到 `out` 后面。`get` 拿到 `secret` 或者 `env`、名字，接上值；取不到的、认不出的交回 false。
#[boot]
fn fill(mut text: &str, out: &mut String, get: &mut dyn FnMut(&str, &str, &mut String) -> bool) -> bool {
    while let Some((before, rest)) = split(text, '{') {
        let Some((inside, after)) = split(rest, '}') else { return false };
        out.push_str(before);
        let ok = match split(inside, ':') {
            Some((kind @ ("secret" | "env"), name)) => !name.is_empty() && name.bytes().all(|b| b.is_ascii_alphanumeric() || b"_-.".contains(&b)) && get(kind, name, out),
            None => index(LATER, b'\n', inside).map(|i| out.push((i as u8 & 3) as char)).is_some(),
            _ => false,
        };
        if !ok {
            return false;
        }
        text = after;
    }
    out.push_str(text);
    true
}

/// 不思考的那一档：资料里写成 `off`，人写 `none` 的也认。
#[boot]
fn is_off(level: &str) -> bool {
    matches!(level, "off" | "none")
}

/// 都是看得见的 ASCII 字符和空格：别的写进请求头，夹着换行就能多塞一行。
#[boot]
fn plain(v: &str) -> bool {
    v.bytes().all(|b| matches!(b, b' '..=b'~'))
}

/// 几行资料里 `name` 的那一行。
#[boot]
pub fn pick<'a>(rows: &'a [u8], name: &str) -> Option<&'a [u8]> {
    rows.split(|&b| b == b'\n').find(|l| l.strip_prefix(name.as_bytes()).is_some_and(|rest| matches!(rest, [] | [b'\t', ..])))
}

/// 模型资料的文件里 `name` 的那一行；没有这一行是空的，没有这个文件、里面一整行都没有（断电以后）是 `None`。有的一家有几百个模型，所以一次只看一块。
#[boot]
fn row(path: &Path, name: &str) -> Option<String> {
    let f = File::open(path).ok()?;
    let (mut buf, mut off) = ([0; 4096], 0);
    while let Ok(n) = fsx::read_some(&f, &mut buf, off, true, true)
        && let Some(end) = buf[..n].iter().rposition(|&b| b == b'\n')
    {
        if let Some(l) = pick(&buf[..end], name) {
            return Some(core::str::from_utf8(l).unwrap_or("").into());
        }
        off += end as u64 + 1;
    }
    (off > 0).then(String::new)
}

/// 配置里写着 `id` 这一家对应目录里的哪一家（`catalog`）；没有写的是空的。
#[boot]
pub fn twin(text: &str, id: &str) -> String {
    let mut out = String::new();
    if fmt::find(text.as_bytes(), b"catalog").is_some() {
        conf::each(text, &mut Vec::new(), &mut #[cold] |_, key, v| {
            if let ("providers", key) = seg(key)
                && seg(key) == (id, "catalog")
            {
                out = v.into();
            }
            Ok(())
        });
    }
    out
}

/// `headers` 里叫 `name` 的那一条（不分大小写）从哪到哪。
#[boot]
#[inline(never)]
fn spot(headers: &str, name: &str) -> Option<core::ops::Range<usize>> {
    let mut at = 0;
    while let Some((l, _)) = split(&headers[at..], '\n') {
        let all = at..at + l.len() + 1;
        if split(l, ':').is_some_and(|x| x.0.eq_ignore_ascii_case(name)) {
            return Some(all);
        }
        at = all.end;
    }
    None
}

impl Route {
    /// 照配置 `c` 找 `model`（`供应商/模型`；只要那一家的，模型空着），`text` 是 `config.toml` 的原文，`effort` 是人在会话里选的强度，
    /// 带着 `=` 的见 [`Conf::open`]。
    /// 临时换的地址、密钥（[`Conf::url`]、[`Conf::key`]）只给起来时说好的那个模型用：换到别家以后，那个密钥不能发过去。
    #[boot]
    pub fn open(c: &Conf, text: &str, model: &str, effort: &str) -> Route {
        let mut r = Route { model: model.into(), image: Cell::new(Image::Unsure), ..Route::default() };
        let _ = r.header(&join(&["User-Agent: ", if c.user_agent.is_empty() { word(word::AGENT) } else { &c.user_agent }]), 0);
        let given = if model.starts_with('@') { tier::turn(&mut r, c, text) } else { model == c.given() } || c.lent.lines().any(|l| l == model);
        if given {
            r.url.clone_from(&c.url);
            r.driver = c.api;
            r.habits |= if c.api.is_some() { CHOSEN } else { 0 };
        }
        // 写了地址的是临时用一下：模型的名字原样发，配置里的供应商不管，它们的密钥也就不会发到这个地址去。
        if r.url.is_empty() {
            r.at = split(&r.model, '/').map_or(0, |x| x.0.len() + 1);
            let twin = twin(text, r.id());
            r.read(KNOWN, &twin);
            r.listed = (!r.url.is_empty() || !twin.is_empty()) && ABSENT != if twin.is_empty() { r.id() } else { &twin };
            let line = row(&c.models(r.id(), ".tsv"), r.name());
            r.told(line.as_deref().unwrap_or(""));
            if !twin.is_empty() {
                // 现在的地址还是那一家的：它的规矩也跟着来，自己写了的照自己写的。新的一版接口只有官方认。
                r.known();
                r.habits &= !NEWER;
            }
            let (size, blind) = learned::known(c, &r.model);
            if size > 0 {
                r.window = size;
            }
            r.read(text, "");
            if r.image.get() == Image::Unsure && blind == learned::place(&r.url) {
                r.image.set(Image::Refused);
            }
            price::settle(&mut r.prices, nth(line.as_deref().unwrap_or(""), '\t', 7));
            r.listed |= r.url.is_empty();
            // 只有名字的是以前的版本存的；记着 `?` 的，整份目录那时没有取到。人关掉了目录的，只去问自己填的一家。
            let whole = opt::CATALOG_UPDATE.get() > 0;
            r.want = r.at > 1 && !c.rescue && match line.as_deref().unwrap_or("\n") {
                "" => false,
                l if split(l, '\t').is_some() => whole && nth(l, '\t', 5).as_bytes().contains(&b'?'),
                _ => whole || !r.listed,
            };
        }
        let same = r.id() == split(c.given(), '/').map_or("", |x| x.0);
        if (given || same && c.url.is_empty()) && !c.key.is_empty() {
            r.key("env:", c.key);
        }
        if c.given() == conf::UNSURE && c.url.is_empty() {
            // 填不出来的一处，请求就发不出去；放在最前面，好认出是为了什么。
            r.headers.insert_str(0, "\0{?}");
        }
        r.settle(c, text, effort);
        if r.url.is_empty() && common::apart(text, r.id()) {
            // 发不出去了，头用不到：说得出是为了什么，见 [`Route::missing`]。
            r.headers.insert(0, '!');
        }
        r
    }

    /// 要的是哪个：模型分级的一档（`@flagship`），或者 `供应商/模型`。
    #[cold]
    pub fn reference(&self) -> &str {
        if self.tier > 0 { tier::name(self.tier, tier::OWN) } else { &self.model }
    }

    /// 带着图的请求里，图照发。
    pub fn sees(&self) -> bool {
        matches!(self.image.get(), Image::Yes | Image::Unsure)
    }

    #[inline(never)]
    pub fn id(&self) -> &str {
        &self.model[..self.at.saturating_sub(1)]
    }

    /// 给人看的供应商：编号；临时换了地址的没有供应商，写主机名。
    pub fn via(&self) -> &str {
        if self.id().is_empty() { parse_url(&self.url).map_or("", |u| u.host) } else { self.id() }
    }

    /// 发给对方的模型名。
    pub fn name(&self) -> &str {
        &self.model[self.at..]
    }

    /// 读 `text` 里自己这一家的；写了 `twin` 的，读那一家的。
    #[boot]
    fn read(&mut self, text: &str, twin: &str) {
        conf::each(text, &mut Vec::new(), &mut |_, key, v| match seg(key) {
            ("providers", key) => {
                let (id, key) = seg(key);
                self.take(false, id == if twin.is_empty() { self.id() } else { twin }, key, v)
            }
            _ => Ok(()),
        });
    }

    /// 收下 `providers.` 下面的一项；不是现在用的这一家、这个模型的跳过。`any` 是哪一家的都收：只为看写得对不对、从哪几个环境变量取密钥，
    /// 收下的值不用。
    #[boot]
    pub fn set(&mut self, any: bool, key: &str, v: &str) -> Result<(), Why> {
        let (id, key) = seg(key);
        self.take(any, id == self.id(), key, v)
    }

    #[boot]
    fn take(&mut self, any: bool, mut mine: bool, key: &str, v: &str) -> Result<(), Why> {
        let mut item = index(ITEMS, b'\n', key);
        if let ("models", rest) = seg(key) {
            let (name, field) = seg(rest);
            mine &= name == self.name();
            item = index(OF_MODEL, b'\n', field).map(|i| i + 11);
        }
        if any || mine { self.item(item, v) } else { Ok(()) }
    }

    /// `item` 是 [`ITEMS`] 接着 [`OF_MODEL`] 里的第几项。
    #[boot]
    fn item(&mut self, item: Option<usize>, v: &str) -> Result<(), Why> {
        let list = |f: &mut dyn FnMut(&str)| list(v, f).filter(|l| l.1).ok_or(Why::Say(SAY_LIST));
        match item.ok_or(Why::Unknown)? {
            // 路径写进请求的头一行，夹着换行就能多塞一条头。
            0 if v.bytes().any(|b| b < b' ') => return Err(Why::Ascii),
            0 => self.url = v.into(),
            1 => {
                self.driver = Some(index(DRIVERS, b'\n', v).ok_or(Why::Say(SAY_DRIVER))? as u8);
                self.habits |= CHOSEN;
            }
            2 => {
                // 有一条不对，整项不算。
                let (before, mut n, mut wrong) = (self.headers.clone(), 0, Ok(()));
                let read = list(&mut |h| {
                    n += 1;
                    // 前面有不对的，后面的也要读：里面写着的环境变量不能交给命令。
                    let read = self.header(h, n);
                    if wrong.is_ok() {
                        wrong = read;
                    }
                });
                if let Err(why) = read.and(wrong) {
                    self.headers = before;
                    return Err(why);
                }
            }
            // 密钥就是一条头。
            i @ (3 | 4) if self.key(["secret:", "env:"][i - 3], v) => {}
            3..=5 => return Err(Why::Say(SAY_KEY)),
            i @ 6..=8 => {
                let (bit, on) = (1 << (i - 6), value(Kind::Flag, v)? != 0);
                self.habits &= !bit;
                self.habits |= bit << OWN | if on { bit } else { 0 };
            }
            i @ (11 | 12) => *[&mut self.window, &mut self.max_output][i - 11] = value(Kind::Num(0, 100_000_000), v)?,
            13 => {
                let mut image = false;
                list(&mut |w| image |= w == "image")?;
                self.image = if image { Image::Yes } else { Image::No }.into();
            }
            14 => {
                let mut all = String::new();
                list(&mut |w| fmt::put(&mut all, &[w, " "]))?;
                (self.levels, self.usual) = (Some(all.into()), 0);
            }
            15 => self.effort = v.into(),
            i @ 17..=22 => price::take(&mut self.prices, i - 17, v)?,
            23 => {
                let n = fmt::micro(v).filter(|n| *n <= HOTTEST).ok_or(Why::Say(SAY_TEMPERATURE))?;
                if self.temperature != REFUSED {
                    self.temperature = n as u32 + 1;
                }
            }
            24 if split(v, '/').is_none_or(|x| x.0.is_empty() || x.1.is_empty()) => return Err(Why::Say(SAY_TWIN)),
            // `name`、`added` 选模型的列表用；`catalog` 一家的见 [`twin`]，一个模型的见 `core/models.rs`。
            _ => {}
        }
        Ok(())
    }

    /// 密钥在哪：环境变量，或者 `secrets.toml` 里的一项。
    #[boot]
    fn key(&mut self, kind: &str, name: &str) -> bool {
        self.keyed = self.header(&join(&["Authorization: Bearer {", kind, name, "}"]), 0).is_ok();
        self.keyed
    }

    /// 走 Anthropic 接口的：密钥是一条它自己的头，人写了的用他的；最大输出一定要写。OpenRouter 的密钥照旧写在 `Authorization` 里。
    #[boot]
    #[inline(never)]
    fn messages(&mut self) {
        if let Some(l) = spot(&self.headers, "Authorization").filter(|_| self.keyed && self.habits & ROUTED == 0) {
            if spot(&self.headers, "x-api-key").is_some() {
                self.headers.replace_range(l, "");
            } else {
                self.headers.replace_range(l.start..l.start + "Authorization: Bearer ".len(), "x-api-key: ");
            }
        }
        self.habits |= SEND_MAX;
        if self.max_output == 0 {
            self.max_output = 32_000;
        }
    }

    /// Messages 接口的版本。新的一版带着温度就回 400，要发温度的留在旧的。别家的文档都写旧的，新的认不认没有说，只给 Anthropic 官方。
    #[boot]
    #[inline(never)]
    fn version(&mut self) {
        let new = self.habits & NEWER != 0 && self.temperature == 0;
        self.supply(if new { "anthropic-version: 2026-10-21\r\n" } else { "anthropic-version: 2023-06-01\r\n" });
    }

    /// 走 Responses 接口的：会话编号另外写在两个头里，和请求体里的 `prompt_cache_key` 一样。Codex 总是这样发，有的服务照它们把一个会话交给同一台
    /// 机器，缓存才命中。以后有了分叉出来的会话，这三处要写来源会话的编号，不然用不上来源的缓存。
    #[boot]
    #[inline(never)]
    fn sessions(&mut self) {
        self.supply("session-id: \0\r\n");
        self.supply("thread-id: \0\r\n");
    }

    /// 加上写好的一行 `line`；人写了同名的，用他的。
    #[boot]
    #[inline(never)]
    fn supply(&mut self, line: &str) {
        if spot(&self.headers, split(line, ':').map_or("", |x| x.0)).is_none() {
            self.headers.push_str(line);
        }
    }

    /// 加一条 `名字: 值`，同名的（不分大小写）换掉。写得不对的不加，交回哪里不对，`n` 是第几条。
    #[boot]
    fn header(&mut self, line: &str, n: u32) -> Result<(), Why> {
        let (name, v) = split(line, ':').ok_or(Why::Header(n))?;
        let [name, v] = [name, v].map(str::trim);
        let Route { headers, hidden, keyed, .. } = self;
        let mut note = |kind: &str, name: &str, _: &mut String| {
            if kind == "env" {
                fmt::put(hidden, &[" =", name]);
            }
            true
        };
        let token = |b: u8| b.is_ascii_alphanumeric() || b"!#$%&'*+-.^_`|~".contains(&b);
        if name.is_empty() || !name.bytes().all(token) || index(RESERVED, b' ', name).is_some() || !plain(v) {
            return Err(Why::Header(n));
        }
        if !fill(v, &mut String::new(), &mut note) {
            return Err(Why::Mark(n));
        }
        if let Some(l) = spot(headers, name) {
            headers.replace_range(l, "");
            *keyed &= !name.eq_ignore_ascii_case("Authorization");
        }
        fmt::put(headers, &[name, ": ", v, "\r\n"]);
        Ok(())
    }

    /// 模型目录里的一行（几格是什么见 [`super::models`]）；空的是没有。
    #[boot]
    fn told(&mut self, line: &str) {
        let cell = |i| nth(line, '\t', i);
        let number = |i| fmt::parse_u64(cell(i)).unwrap_or(0) as u32;
        if let Some(i) = index(DRIVERS, b'\n', cell(1)).filter(|_| self.driver.is_none()) {
            self.driver = Some(i as u8);
            self.reach(cell(2));
        }
        (self.window, self.max_output) = (number(3), number(4));
        let marks = cell(5).as_bytes();
        // 只有名字的、连这一行都没有的，也是不知道。
        self.image = match marks.contains(&b'i') {
            true => Image::Yes,
            _ if marks.contains(&b'u') || split(line, '\t').is_none() => Image::Unsure,
            _ => Image::No,
        }
        .into();
        if marks.contains(&b't') {
            self.temperature = REFUSED;
        }
        for (mark, bit) in [(b'r', ALWAYS), (b'w', WISE)] {
            self.habits |= if marks.contains(&mark) { bit } else { 0 };
        }
        self.usual = marks.iter().find(|b| b.is_ascii_digit()).map_or(0, |b| b - b'0' + 1) | if marks.contains(&b's') { SWITCH } else { 0 };
        // 只有名字的，不知道有哪几档。
        self.levels = split(line, '\t').map(|_| cell(6)).filter(|l| *l != "?").map(Box::from);
    }

    /// 名字和地址都一样，说的是同一个模型。用着临时的地址的，名字里没有供应商；同一家的地址，在配置里也改得了。
    #[lean]
    pub fn same(&self, r: &Route) -> bool {
        self.model == r.model && self.url == r.url
    }

    /// 用上目录里写的地址。密钥跟着地址走，目录却可能写错、被改：内置的只认原来那台主机，换的只能是路径；别的只有目录知道在哪里，
    /// 至少要加密，本机的除外。不合的当成没有写。
    #[boot]
    pub fn reach(&mut self, url: &str) {
        let Ok(to) = parse_url(url) else { return };
        let safe = match parse_url(&self.url) {
            Ok(own) => to.host.eq_ignore_ascii_case(own.host) && (to.tls, to.port) == (own.tls, own.port),
            // 不认 `0.0.0.0` 之类：为它们把标准库读 IP 地址的那一段带进配置程序，要多一千七百字节。
            Err(_) => to.tls || to.host.eq_ignore_ascii_case("localhost") || to.host == "::1" || to.host.starts_with("127.") && to.host.bytes().all(|b| b == b'.' || b.is_ascii_digit()),
        };
        if safe {
            self.url = url.into();
        }
    }

    /// 照地址认出是哪一家，用上它的规矩、它要的头。
    #[boot]
    fn known(&mut self) {
        let mut host = String::from(parse_url(&self.url).map_or("", |u| u.host));
        host.make_ascii_lowercase();
        let mut name = Some(&host[..]);
        while let Some(n) = name {
            for b in pick(HABITS.as_bytes(), n).unwrap_or_default().iter().skip(n.len() + 1) {
                let bit = 1u16 << (b - b'a');
                self.habits |= if self.habits & bit << OWN == 0 { bit } else { 0 };
            }
            // 没有会话编号的请求它都退回来（HTTP 400）。自己起名字的一家、临时换的地址也走到这里。
            if n == "opencode.ai" {
                self.supply("x-opencode-session: \0\r\n");
            }
            // 目录没有收录，接口照模型的名字：Claude 走 Messages，GPT 走 Responses（在 chat 里带着工具就不能思考），别的走 chat。
            // https://router.open-design.ai/docs/md/en/text-models.md「OpenAI Chat / Responses … GPT, DeepSeek, GLM, Kimi」
            //「Anthropic Messages … Claude Opus / Sonnet / Haiku」（2026-12-31）。
            if n == "open-design.ai" && self.habits & CHOSEN == 0 {
                let name = self.name();
                self.driver = if name.starts_with("claude") { Some(2) } else if name.starts_with("gpt") { Some(1) } else { self.driver };
            }
            name = split(n, '.').map(|x| x.1);
        }
        if self.habits & (ROUTED | CHOSEN) == ROUTED && self.name().trim_start_matches('~').starts_with("anthropic/") {
            self.driver = Some(2);
        }
    }

    /// 都读完了：换上密钥，定下思考强度。`own` 是人选的，这个模型没有这一档的不算。
    #[boot]
    fn settle(&mut self, c: &Conf, text: &str, own: &str) {
        self.known();
        match self.api() {
            Api::Anthropic => self.messages(),
            // 没有模型的只问有哪些模型，不是哪个会话的请求。
            Api::Responses if !self.name().is_empty() => self.sessions(),
            _ => {}
        }
        let lines = core::mem::take(&mut self.headers);
        let Route { headers, secrets, .. } = self;
        self.locked = !fill(&lines, headers, &mut |kind, name, out| {
            let mut v = String::new();
            if kind == "env" {
                v = c.var(name);
            } else if let Some(text) = common::secrets(c, text, name) {
                conf::each(&text, &mut Vec::new(), &mut |_, key, s| {
                    if seg(key) == (name, "") {
                        v = s.into();
                    }
                    Ok(())
                });
            }
            let v = v.trim();
            out.push_str(v);
            fmt::put(secrets, &[v, "\n"]);
            let ok = !v.is_empty() && plain(v);
            if !ok && kind == "env" && !name.is_empty() && name.bytes().all(|b| b.is_ascii_uppercase() || b.is_ascii_digit() || b == b'_') {
                // 发不出去了，头用不到：记下是哪一个变量，见 [`Route::missing`]。头的名字里没有等号。有小写字母、别的符号的不记：
                // 多半是把密钥填在了这里（`sk-…`、`gsk_…`），写出来就进了屏幕和日志。
                out.clear();
                fmt::put(out, &["=", name]);
            }
            ok
        });
        if self.usual & SWITCH != 0 {
            self.usual &= !SWITCH;
            // 不知道这一家怎么关的，去掉 `off`；人给这个模型写了关掉的，照他写的。
            if self.habits & (TYPED | ENABLE | ROUTED) == 0 && self.driver != Some(2) && !is_off(&self.effort) {
                let rest: Box<str> = self.levels().strip_prefix("off ").filter(|l| *l != "on ").unwrap_or("").into();
                self.habits |= if rest.is_empty() { WISE } else { 0 };
                (self.levels, self.usual) = (Some(rest), self.usual.saturating_sub(1));
            }
        }
        let has = |r: &Route, level: &str| index(r.levels(), b' ', level).is_some();
        // 一直用着的那一档（见 [`Conf::open`]）：配置里后来怎么写都不看。不知道有哪几档的也照发，原来就是这样发的。人选的那一档有的，照人选的。
        let (own, held) = split(own, '=').map_or((own, None), |x| (x.0, Some(x.1)));
        let held = held.filter(#[cold] |w| !has(self, own) && (w.is_empty() || self.levels.is_none() || has(self, w)));
        // 人要的是关掉思考，照资料关不掉的：不发，对方会整个请求都不收；要说一声。
        let off = is_off(own);
        let own = held.unwrap_or(if has(self, own) || off { own } else { "" });
        let asked = [own, &self.effort, &c.effort].into_iter().find(|s| held.is_some() || !s.is_empty()).unwrap_or("");
        let quiet = off || is_off(asked);
        let stuck = quiet && !has(self, "off") && !has(self, "none") && (self.thinks() || self.habits & WISE != 0);
        self.still_thinks.set(stuck);
        if held.is_some() || has(self, own) {
            self.effort = own.into();
        }
        // 这个模型自己写的照发。顶层的管所有的模型：资料里没有这一档的不发，对方会整个请求都不收。都没有写的，资料里有 `medium` 才发。
        if self.effort.is_empty() && held.is_none() {
            let want = match &c.effort[..] {
                "" => "medium",
                "none" if !has(self, "none") => "off",
                level => level,
            };
            if self.levels.is_none() && !c.effort.is_empty() || has(self, want) {
                self.effort.push_str(want);
            } else if !quiet && is_off(self.usual()) && has(self, "on") {
                // 只有开关、对方平常又不思考的：不写就一直不思考。
                self.effort.push_str("on");
            }
        } else if stuck && is_off(&self.effort) {
            self.effort.clear();
        }
        // Anthropic 的至多是 1，开着思考的只收 1（不写也是 1）：不收的写了，整个请求都会被拒。
        let picky = self.driver == Some(2) && (self.temperature > 1_000_001 || !self.effort.is_empty() && !is_off(&self.effort));
        if picky || self.temperature == REFUSED {
            self.temperature = 0;
        }
        if self.driver == Some(2) && !self.locked {
            self.version();
        }
        if self.effort == "on" && !has(self, "on") {
            self.effort.clear();
        }
        self.odd();
        self.hidden = String::new();
    }

    /// 强度定了以后，记下 [`ODD`]。
    #[boot]
    fn odd(&mut self) {
        if self.habits & (CLEARED | KEYED) != 0 || is_off(&self.effort) || self.effort == "on" {
            self.habits |= ODD;
        }
    }

    /// 有哪几档思考强度，从低到高，每一档后面一个空格；不知道的是空的。
    pub fn levels(&self) -> &str {
        self.levels.as_deref().unwrap_or("")
    }

    /// 内置的一家，用着它自己的地址，却没有写密钥：发得出去，一定会被拒绝。自己起的一家不算，有的就是不用密钥。
    #[lean]
    pub(super) fn keyless(&self, c: &Conf) -> bool {
        let own = |name: &str| spot(&self.headers, name).is_some();
        !self.id().is_empty() && !own("Authorization") && !own("x-api-key") && Route::open(c, "", &join(&[self.id(), "/"]), "").url == self.url
    }

    /// 同 [`Route::lack`]；地址要等取来模型资料才知道的，不算少。
    #[cold]
    pub fn unready(&self) -> String {
        if self.want && self.url.is_empty() { String::new() } else { self.lack() }
    }

    /// 少了什么，发不了请求；都有的是空的。写出是哪一家：多半是名字打错了。整个没有斜杠的不写出来：可能是和临时的密钥写反了的。
    pub fn lack(&self) -> String {
        if self.model.is_empty() || self.url.is_empty() || self.locked { self.missing() } else { String::new() }
    }

    #[lean]
    fn missing(&self) -> String {
        let (what, whose) = if self.headers.starts_with('\0') {
            (word(word::WHOSE), "")
        } else if self.model.is_empty() {
            ("no model is set; in config.toml, set models.", if self.tier > 0 { &self.reference()[1..] } else { "chat" })
        } else if self.url.is_empty() && self.id().is_empty() {
            ("the model must be <provider id>/<model>", "")
        } else if self.url.is_empty() && self.headers.starts_with('!') {
            ("no base_url in config.toml to use with the temporary key for provider ", self.id())
        } else if self.url.is_empty() {
            ("no base_url in config.toml for provider ", self.id())
        } else if let Some(name) = self.headers.strip_prefix('=') {
            ("no valid key in environment variable ", name)
        } else {
            ("no valid key in secrets.toml or the environment for provider ", self.via())
        };
        join(&[what, whose])
    }

    /// 会话 `id` 的请求带的头，写法同 [`Route::headers`]；`most` 是请求里写的最大输出，`cap` 见 [`Route::size`]。密钥取不到的拼不出来，是 `None`：那一行停在半截，
    /// 后面的头、正文会接在它后面。
    pub(crate) fn headers(&self, id: &str, (most, cap): (u32, u32)) -> Option<String> {
        if self.locked {
            return None;
        }
        let (mut out, mut rest) = (String::new(), self.headers.as_str());
        while let Some((before, after)) = split(rest, '\0') {
            fmt::put(&mut out, &[before, id]);
            rest = after;
        }
        out.push_str(rest);
        Some(if out.bytes().any(|b| b < 4) { self.told_of(&out, most, cap) } else { out })
    }

    /// `lines` 里写着模型、窗口、最大输出的，照这一次的请求换上；不知道的、写不进请求头的，那一条不要。只问有哪些模型的没有模型，都不要。
    #[lean]
    fn told_of(&self, lines: &str, most: u32, cap: u32) -> String {
        let number = |n: u64| {
            let mut s = String::new();
            if n > 0 && !self.name().is_empty() {
                fmt::num(n, &mut s);
            }
            s
        };
        let name = if plain(self.name()) { self.name() } else { "" };
        let (window, most) = (number(self.size(cap)), number(if most > 0 { most } else { self.max_output } as u64));
        let mut out = String::new();
        'lines: for l in lines.split_inclusive('\n') {
            let from = out.len();
            for c in l.chars() {
                let v = match c {
                    '\x01' => name,
                    '\x02' => &window,
                    '\x03' => &most,
                    c => {
                        out.push(c);
                        continue;
                    }
                };
                if v.is_empty() {
                    out.truncate(from);
                    continue 'lines;
                }
                out.push_str(v);
            }
        }
        out
    }

    /// 上下文窗口有多大（token）；0 是不知道。`cap` 是人在会话里设的（[`super::Core::set_window`]），0 是没有设。
    #[inline(never)]
    pub fn size(&self, cap: u32) -> u64 {
        let own = [cap, opt::CONTEXT.get()].into_iter().find(|&n| n > 0).unwrap_or(self.window);
        let said = self.limit.get();
        // 对方说过更小的，照它。
        (if said > 0 && (own == 0 || said < own) { said } else { own }) as u64
    }

    /// 走哪种接口；没有写的当 chat。
    pub fn api(&self) -> Api {
        match self.driver {
            Some(1) => Api::Responses,
            Some(2) => Api::Anthropic,
            _ => Api::Chat,
        }
    }

    /// 日志照谁数，见 [`How`]。
    pub fn how(&self) -> How {
        let api = self.api();
        let who = (api != Api::Chat).then(#[cold] || {
            // 没有供应商的（临时换了地址），只认同一个模型。
            let (who, end) = split(&self.model, '/').map_or((&self.model[..], "\""), |x| (x.0, "/"));
            join(&["\"", who, end]).into()
        });
        How { api, who, commentary: self.habits & COMMENTARY != 0 && api == Api::Responses, unsealed: false }
    }

    /// 每条回答都带上 `reasoning_content` 那一格，见 [`super::api::chat::always`]。
    pub fn always(&self) -> bool {
        self.habits & ALWAYS != 0
    }

    /// 没有指定强度，是因为还不知道有哪几档：资料没有取来，配置里也没有写。
    pub(crate) fn unsure(&self) -> bool {
        self.want && self.levels.is_none() && self.effort.is_empty()
    }

    /// 对方默认用的是哪一档；不知道的是空的。
    #[inline]
    pub fn usual(&self) -> &str {
        nth(self.levels(), ' ', (self.usual as usize).wrapping_sub(1))
    }

    /// 知道它会思考：资料里有哪几档。
    pub fn thinks(&self) -> bool {
        self.levels.as_ref().is_some_and(|l| !l.is_empty())
    }

    /// 请求里写的最大输出；0 是不写。
    pub(crate) fn max_tokens(&self) -> u32 {
        let most = self.most.get();
        if self.habits & SEND_MAX == 0 { 0 } else if most > 0 { self.max_output.min(most) } else { self.max_output }
    }

    /// 对方报错的原话，照它看该不该重试的那一份。百炼的 429 说超出当前额度的（`insufficient_quota`），文档写明是每分钟限速，过一会儿就好：
    /// 不给原话，只看状态码。套餐、免费的额度用完是另外的说法，照旧。
    #[cold]
    pub fn plain<'a>(&self, status: u16, said: &'a str) -> &'a [u8] {
        let says = |w: &str| fmt::find(said.as_bytes(), w.as_bytes()).is_some();
        let paced = status == 429 && self.habits & PACED != 0 && (says(apart!("cold", "exceeded your current quota")) || says(apart!("cold", "increase your quota limit")));
        if paced { b"" } else { said.as_bytes() }
    }

    /// 把 `why` 里的密钥抹掉。有的会把收到的头抄回来：密钥里连着 8 个字节以上的哪一截都不印（会截断，会转义其中几个字）。本机的服务常用
    /// 随手写的短密钥，不藏。
    #[lean]
    pub fn hide(&self, why: &mut String) {
        let mut i = 0;
        while i + 8 <= why.len() {
            let hit = |n: &usize| fmt::find(self.secrets.as_bytes(), &why.as_bytes()[i..i + n]).is_some();
            if let Some(n) = (8..=why.len() - i).take_while(hit).filter(|n| why.is_char_boundary(i) && why.is_char_boundary(i + n)).last() {
                why.replace_range(i..i + n, "***");
            }
            i += 1;
        }
    }

    /// 给测试：发到 `url`，不读配置。`key` 是空的就不带密钥。
    #[cfg(any(test, feature = "testing"))]
    pub fn to(url: String, model: &str, effort: &str, key: &str) -> Route {
        let mut r = Route { url, model: model.into(), effort: effort.into(), ..Route::default() };
        let _ = r.header(&join(&["User-Agent: ", word(word::AGENT)]), 0);
        r.headers.extend(["X-Session: ", "\0", "\r\n"]);
        if !key.is_empty() {
            r.headers.extend(["Authorization: Bearer ", key, "\r\n"]);
            r.secrets.extend([key, "\n"]);
        }
        r.odd();
        r
    }

    /// 给测试：走 Responses。`levels` 是知道它有哪几档思考强度。
    #[cfg(any(test, feature = "testing"))]
    pub fn responses(self, levels: Option<&str>) -> Route {
        Route { driver: Some(1), levels: levels.map(Into::into), ..self }
    }

    /// 给测试：走 Anthropic。
    #[cfg(any(test, feature = "testing"))]
    pub fn anthropic(self) -> Route {
        Route { driver: Some(2), habits: self.habits | SEND_MAX, max_output: 32_000, ..self }
    }
}

#[cfg(test)]
#[path = "route_tests.rs"]
mod tests;
