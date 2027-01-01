//! 供应商和模型的头一个子页：三栏，添加、编辑、删除、测试都在上面盖一个小窗。默认模型、模型分级也用它来挑。写的是 `config.toml` 和
//! `secrets.toml`；模型的资料由 `mi --models` 取，和主程序用同一份缓存，所以测试的就是存下来的样子，密钥不另抄一份。属于 config 层。

use crate::base::split::lean;
use super::*;
use crate::core::common;
use crate::core::models::{self, NO_OWN_LIST, OFF, UNFIT};
use crate::core::route::{self, DRIVERS, HOTTEST, Route, pick, seg};
use crate::head::tui::term::ALT;

pub mod rpc;

/// 添加的时候列出来的几家，照旧版的先后，OpenDesign 是新加的；名字在 [`NAMES`] 和 [`say::VENDORS`] 里，先后一样。
pub const VENDORS: &str = "opencode\nopencode-go\ncline-pass\ndeepseek\nanthropic\nopenai\nopenrouter\nopendesign\nmoonshotai\nmoonshotai-cn\nzhipuai\nzai\nalibaba\nalibaba-cn\nminimax\nminimax-cn\ncommandcode\nmeta\n";
/// 前面几家的名字，哪种语言都一样；后面几家的分语言写。
const NAMES: &str = "OpenCode Zen\nOpenCode Go\nClinePass\nDeepSeek\nAnthropic\nOpenAI\nOpenRouter\nOpenDesign\n";
/// 接受哪几种输入的几种写法。
const TEXT: &str = r#"["text"]"#;
const IMAGE: &str = r#"["text", "image"]"#;
const ONLY_IMAGE: &str = r#"["image"]"#;
/// 目录里的地址有这个的，后面一段要换成自己的，例如 `https://${AZURE_RESOURCE_NAME}.openai.azure.com/openai/v1`。
const HOLE: &str = "${";
const TOKENS: Kind = Kind::Num(0, 100_000_000);
/// 剪贴板、出错的原因至多留多少字节。
const MOST: usize = 64 << 10;

// 供应商的表单里，「地址」「接口」「认证」和跟着认证换的两行是第几行。
pub const URL: usize = 2;
const API: usize = 3;
pub const AUTH: usize = 4;
pub const KEY: usize = 5;
pub const ENV: usize = 6;
/// 引导里才有的一行：取不到列表的，自己填模型名称。
pub const MODEL: usize = 7;

/// 旁边跑着的一个程序在做什么。
#[derive(Clone, Copy, PartialEq)]
pub enum Work {
    /// 读剪贴板。
    Paste,
    /// 测试一家：取它的模型列表。
    Test,
    /// 取供应商的名单；看名单里的一家用哪种接口、在哪个地址。
    List,
    Look,
    /// 问几个 MCP 服务的样子，见 [`App::open_servers`]。
    Rows,
}

/// 旁边跑着的一个程序；`id` 是哪一家，[`Work::Look`] 的是名单里的那一行。
pub struct Job {
    work: Work,
    id: String,
    child: sys::Child,
    pipe: sys::Pipe,
    said: Vec<u8>,
}

#[derive(Default)]
pub struct Page {
    /// 在给这一项挑模型：别的都不能改，只能测试（一家的模型是这时候取的）。
    pub picking: Option<&'static Item>,
    /// 停在哪一栏，每一栏停在第几行。
    col: usize,
    pub at: [usize; 3],
    /// 几家的编号、名字，和各有几个模型。
    pub ids: Vec<(String, String, usize)>,
    /// 几个程序共用的配置里的几家也列，排在自己的 `ours` 家后面。
    wide: bool,
    ours: usize,
    /// 这一家的模型，一行一个，写法同缓存里的（见 `core/models.rs`）；头 `own` 个是自己加的。
    pub list: String,
    own: usize,
    /// 模型名里斜杠前面的那一截有哪几种；有不带的，头一个是空的。
    orgs: Vec<(String, usize)>,
    /// 选中的组织里、对得上搜的字的几个，各从 `list` 的哪里起。
    pub rows: Vec<u32>,
    /// 这一家的地址、密钥、接口：看用得了用不了。
    pub route: Route,
    pub find: Input,
    pub typing: bool,
    pub over: Option<Over>,
    /// 引导里测试通过了，说的那一句。
    pub met: String,
}

pub enum Over {
    /// 选一家来添加，停在第几个；最后两个是「更多供应商…」和自己填。
    Vendors(usize),
    More(More),
    Form(Form),
    /// 问要不要删掉停着的这一个：停在「删除」上，它有存下的密钥，指着它的是哪几项。
    Drop(bool, bool, String),
}

/// 「更多供应商…」：模型目录里的每一家，每次打开现取，关掉就放掉。
#[derive(Default)]
pub struct More {
    /// 引导里开的：没有「自定义…」那一行，它就在后面的列表里。
    guide: bool,
    /// 一行一家：名字、编号、放密钥的环境变量，见 `core/models.rs` 的 `offered`。
    list: String,
    /// 对得上搜的字的几家，各从 `list` 的哪里起。
    rows: Vec<u32>,
    at: usize,
    find: Input,
    typing: bool,
    /// 人按过上下：名单来以前只有「自定义…」可停，来了也留在它上面。没有碰过的落在第一家（同旧版）。引导里没有那一行，不算。
    stay: bool,
    /// 正在下载，或者为什么没有成；后一样是不是。
    said: (String, bool),
}

/// 一行怎么改。
pub enum Cell {
    Fixed,
    Text,
    /// 密钥：只露最后几个字。
    Key,
    /// 从几种写法里挑，每种后面跟一个换行；空的是默认。
    Pick(String),
    /// 接受哪几种输入，一种一格：左右键走到一格上，空格勾上、去掉。空的是照资料。
    Ticks,
}

pub struct Field {
    name: T,
    /// 写在配置里叫什么；空的不直接写。
    key: &'static str,
    pub cell: Cell,
    pub val: String,
    was: String,
    /// 没有填的时候显示什么；是不是目录里来的。
    pub other: String,
    known: bool,
}

impl Field {
    /// 没有自己写的时候，要勾选的一行（[`Cell::Ticks`]）是哪几样。资料里没有的，图片照常发送，所以都勾着。
    fn given(&self) -> &str {
        if self.known { &self.other } else { IMAGE }
    }

    /// 要勾选的一行勾着哪几样：文字、图像。
    #[lean]
    fn ticks(&self) -> [bool; 2] {
        let now = if self.val.is_empty() { self.given() } else { &self.val };
        ["text", "image"].map(|one| now.contains(one))
    }
}

#[derive(Default)]
pub struct Form {
    title: String,
    /// 哪一家；自己填的还是空的。
    pub id: String,
    /// 改的是它的哪个模型：`None` 是改这一家，空的是新加一个。
    model: Option<String>,
    fresh: bool,
    /// 密钥直接写在 `config.toml` 里，用不了。
    plain: bool,
    pub fields: Vec<Field>,
    pub at: usize,
    /// 停在要勾选的一行上时，停在它的第几格。
    pick: usize,
    pub edit: Option<Input>,
    pub wrong: String,
    /// 引导里的表单，下面还有哪几行可以按；别处是空的。
    pub acts: &'static [T],
    /// 引导里取不到列表的，多一行模型名称。
    pub asks: bool,
    /// 从「更多供应商…」里选的：是目录里的哪一家。
    pub twin: String,
    /// 它的地址要人填。
    pub place: bool,
    /// 引导里，地址是共用的配置里写着的：看得见，也改得了。
    lent: bool,
    /// 引导里，环境变量里有这一家的密钥：变量叫什么。
    pub found: Option<String>,
    /// 地址、密钥用的是共用的配置里的，见 [`Page::opened`]。
    shared: bool,
    /// 打开时共用的配置给 `id` 这一家写的几项（见 [`common::lent`]），要抄的时候抄它：存的时候再读，那里可能又改过，密钥就发到人没有看见的地址去了。
    pub copy: Vec<(String, String)>,
}

/// 这几家里有没有 `id`。
#[lean]
fn has(ids: &[(String, String, usize)], id: &str) -> bool {
    ids.iter().any(|x| x.0 == id)
}

/// 配置里写着的几家：编号、名字；有几个模型还没有数，先写 0。
#[lean]
fn all(text: &str) -> Vec<(String, String, usize)> {
    let mut ids: Vec<(String, String, usize)> = Vec::new();
    conf::each(text, &mut Vec::new(), &mut |_, key, v| {
        if let ("providers", rest) = seg(key) {
            let (id, item) = seg(rest);
            // `providers.x = …` 不是一家：列表写坏了，里面的一段（可能是密钥）落在这里。
            if item.is_empty() {
                return Ok(());
            }
            let k = ids.iter().position(|x| x.0 == id).unwrap_or(ids.len());
            if k == ids.len() {
                ids.push((id.into(), text::one_line(vendor(id), &mut String::new()).into(), 0));
            }
            if item == "name" && !v.is_empty() {
                ids[k].1 = text::one_line(v, &mut String::new()).into();
            }
        }
        Ok(())
    });
    ids.retain(|x| !common::bare(text, &x.0));
    ids
}

/// 列出内置的几家，最后是「更多供应商…」和自己填一家，交回一共几行。停在第 `at` 行，放得下 `room` 行。行末写明已经加过的（`added`；引导里没有，写找到密钥的）。
#[lean]
pub fn vendors(b: &mut Block, at: usize, room: usize, added: Option<&[(String, String, usize)]>) -> usize {
    let ids = if added.is_some() { VENDORS } else { guide::LISTED };
    let all = ids.lines().count() + 2;
    for i in (mouse::first(at, room, all)..all).take(room) {
        let id = table::nth(ids, '\n', i);
        if id.is_empty() {
            b.row(i == at, (if i + 1 < all { say::MORE_VENDORS } else { say::CUSTOM_VENDOR }.get(), theme::TEXT), 0, "");
            continue;
        }
        b.row(i == at, (vendor(id), theme::TEXT), 0, "");
        let note = if added.is_some_and(|all| has(all, id)) {
            say::ADDED
        } else if added.is_none() && guide::found(id).is_some() {
            say::FOUND
        } else {
            continue;
        };
        b.tail(note.get(), theme::DIM);
    }
    all
}

/// 内置的名字；不认识的是编号。
#[lean]
pub fn vendor(id: &str) -> &str {
    let Some(i) = table::index(VENDORS, b'\n', id) else { return id };
    let same = NAMES.lines().count();
    if i < same { table::nth(NAMES, '\n', i) } else { table::nth(say::VENDORS.get(), '\n', i - same) }
}

/// 一行资料里的模型名。
#[lean]
pub fn model(row: &str) -> &str {
    let row = row.lines().next().unwrap_or("");
    table::split(row, '\t').map_or(row, |x| x.0)
}

/// 一百万分之 `n` 元写成小数，末尾的 0 不写。
#[lean]
fn coin(n: u64) -> String {
    let (mut s, part) = (decimal((n / 1_000_000) as usize), decimal((1_000_000 + n % 1_000_000) as usize));
    let part = part[1..].trim_end_matches('0');
    if !part.is_empty() {
        fmt::put(&mut s, &[".", part]);
    }
    s
}

fn org(model: &str) -> &str {
    table::split(model, '/').map_or("", |x| x.0)
}

/// 配置里管这一家、这个模型的那一段键名。名字里两种引号都有的写不出来。
#[lean]
pub fn prefix(id: &str, model: Option<&str>) -> Option<String> {
    let id = ["providers.", &edit::word(id)?].concat();
    Some(match model {
        Some(m) => [&id, ".models.", &edit::word(m)?].concat(),
        None => id,
    })
}

/// 几种写法给人看的字；配置里自己写的照原样。
#[lean]
fn label(code: &str) -> &str {
    match code {
        "" => say::BY_DEFAULT,
        "secret" => say::BY_KEY,
        "env" => say::BY_ENV,
        "none" => say::BY_NONE,
        "openai-chat" => say::API_CHAT,
        "openai-responses" => return "OpenAI Responses",
        "anthropic" => return "Anthropic",
        "off" => say::OFF,
        "on" => say::ON,
        _ => return code,
    }
    .get()
}

/// 密钥给人看的样子。短的一个字都不露。
#[lean]
fn mask(key: &str) -> String {
    const DOT: &str = "••••••••••••";
    let all = key.chars().count();
    let tail = if all > 12 { key.char_indices().nth(all - 4).map_or("", |x| &key[x.0..]) } else { "" };
    [&DOT[..all.min(12) * 3], tail].concat()
}

/// 里面的空白都换成 `joint`，头尾的不要。
#[lean]
fn squeeze(s: &str, joint: &str) -> String {
    let mut out = String::new();
    for w in s.split_whitespace() {
        if !out.is_empty() {
            out.push_str(joint);
        }
        out.push_str(w);
    }
    out
}

/// 配置里 `head` 下面的 `key`；没有写的是空的。
#[lean]
pub fn written(text: &str, head: &str, key: &str) -> String {
    edit::get(text, &[head, ".", key].concat()).unwrap_or_default()
}

/// 配置里写着 `id` 这一家是目录里的哪一家；不是从目录里选的是空的。
#[cold]
pub fn twin(c: &Conf, id: &str) -> String {
    route::twin(&c.file("config.toml").unwrap_or_default(), id)
}

/// 共用的配置选了模型的那一家，是列表里没有的，地址也写好了：引导里自己填的一家先填上它。没有的是空的。
#[lean]
pub fn chosen(c: &Conf) -> String {
    let chat = edit::get(&c.whole(), MODELS[0].key).unwrap_or_default();
    let id = table::split(&chat, '/').map_or("", |x| x.0);
    if guide::own(id) && c.lent(id).iter().any(|x| x.0 == "base_url") { id.into() } else { String::new() }
}

/// `id` 这一家的地址、密钥用的是共用的配置里的。自己的那一份里可以有它的别的几项。
#[lean]
fn borrowed(c: &Conf, id: &str) -> bool {
    !common::parted(&c.file("config.toml").unwrap_or_default(), id) && has(&all(&c.over(String::new())), id)
}

/// 自己的配置里写着 `id` 这一家的模型 `name`；共用的配置里的删不了。
#[lean]
fn written_here(c: &Conf, id: &str, name: &str) -> bool {
    let mut own = false;
    conf::each(&c.file("config.toml").unwrap_or_default(), &mut Vec::new(), &mut #[cold] |_, k, _| {
        own |= models::own(k, id).is_some_and(|x| x.0 == name);
        Ok(())
    });
    own
}

/// 从自己的配置里删掉 `at`（剩下 `new`）以后，共用的配置里还有它：指着它的几项照样能用，不用清空。
#[lean]
fn stays(c: &Conf, new: &str, at: (&str, Option<&str>)) -> bool {
    let text = c.over(new.into());
    let Some(name) = at.1 else { return has(&all(&text), at.0) };
    let mut names = Vec::new();
    let own = listed(c, &text, at.0, false, &mut |l| names.push(String::from(model(l))));
    names[..own].iter().any(|x| x == name)
}

/// 去掉写在文件里时加上的引号。
#[cold]
fn unquoted(v: &str) -> String {
    v.get(1..v.len().max(1) - 1).unwrap_or("").into()
}

/// 能不能当密钥的名字：只能有这几种字，见 `route` 里的占位。
fn plain(name: &str) -> bool {
    !name.is_empty() && name.bytes().all(|b| b.is_ascii_alphanumeric() || b"_-.".contains(&b))
}

/// `id` 这一家用着的、`secrets.toml` 里真的有的密钥。
#[lean]
fn stored(c: &Conf, id: &str) -> Option<String> {
    let name = written(&c.file("config.toml").unwrap_or_default(), &prefix(id, None).unwrap_or_default(), "key.secret");
    edit::get(&c.file("secrets.toml")?, &edit::word(&name).filter(|_| plain(&name))?).filter(|key| !key.is_empty())
}

/// `id` 以外的几家有没有用着叫 `name` 的密钥；`id` 是空的就全都算。
#[lean]
fn used(text: &str, id: &str, name: &str) -> bool {
    let (mark, mut used) = (["{secret:", name, "}"].concat(), false);
    conf::each(text, &mut Vec::new(), &mut #[cold] |_, k, v| {
        used |= seg(seg(k).1).0 != id && (k.ends_with(".key.secret") && v == name || fmt::find(v.as_bytes(), mark.as_bytes()).is_some());
        Ok(())
    });
    used
}

/// `stem`；已经有了的（`taken`）后面接上 `-2`、`-3`……
#[lean]
fn free(stem: &str, taken: &dyn Fn(&str) -> bool) -> String {
    let (mut name, mut n) = (String::from(stem), 1);
    while taken(&name) {
        n += 1;
        name = [stem, "-", &decimal(n)].concat();
    }
    name
}

/// 照名字起的编号：小写，不能用的字换成 `-`；后面留着接数字的地方。
#[lean]
fn stem(name: &str) -> String {
    let mut stem: String = name.to_ascii_lowercase().chars().map(#[cold] |c| if matches!(c, 'a'..='z' | '0'..='9' | '-' | '_') { c } else { '-' }).collect();
    if !stem.starts_with(#[cold] |c: char| c.is_ascii_lowercase()) {
        stem.insert_str(0, "p-");
    }
    stem.truncate(29);
    stem
}

/// 新填的密钥 `key` 存成什么名字：写着的那个；没有写的用编号。别处用着的不行：换掉它，那边的密钥就没了。`kept`（正式的 `secrets.toml`）里
/// 已经有的也不行，除非就是这一个；在引导里（`guide`），写着的那个是草稿里的，一样要看。
#[lean]
pub fn secret_name(text: &str, head: &str, id: &str, key: &str, kept: &str, guide: bool) -> String {
    let taken = |name: &str| edit::get(kept, &edit::word(name).unwrap_or_default()).is_some_and(|was| !was.is_empty() && was != key);
    let was = written(text, head, "key.secret");
    if plain(&was) && !(guide && taken(&was)) {
        return was;
    }
    free(if plain(id) { id } else { "key" }, &|name| taken(name) || used(text, "", name))
}

/// `secrets.toml` 里的 `at` 写成 `key`。
#[lean]
pub fn keep_secret(file: &std::path::Path, at: &str, key: &str) -> Result<()> {
    fsx::private(file);
    edit::quote(key).map_or(Ok(()), |key| swap(file, &[(at, &key)]).map(|_| ()))
}

/// 配置 `text` 里指着 `id` 这一家（它的 `name` 这个模型）的几项，一项一项交给 `f`。写成一档的不算：那一档指着它的，另有一项。
#[lean]
fn users(text: &str, (id, name): (&str, Option<&str>), f: &mut dyn FnMut(&'static Item)) {
    for i in &MODELS {
        let val = edit::get(text, i.key).unwrap_or_default();
        if table::split(&val, '/').is_some_and(|x| x.0 == id && name.is_none_or(|name| x.1 == name)) {
            f(i);
        }
    }
}

/// 从配置里删掉这一家，或者它的这个模型；指着它的几项一起清空，记在 `cleared` 里。密钥留着：别的几家也可能写着它。
#[lean]
fn drop_from(c: &Conf, at: (&str, Option<&str>), cleared: &mut Vec<&'static Item>) -> Result<()> {
    let head = prefix(at.0, at.1).unwrap_or_default();
    fsx::rewrite(&file(c, "config.toml")?, &mut |was| {
        let mut new = edit::remove(was, &head);
        cleared.clear();
        if stays(c, &new, at) {
            return Some(new);
        }
        users(was, at, &mut |i| {
            new = edit::set(&new, i.key, "");
            cleared.push(i);
        });
        Some(new)
    })
}

/// 填好、看过（[`Form::check`]）的表单写进文件：先密钥，再配置。没有写成的，交回的头一样是哪个文件。`real` 是引导里正式的配置目录（`c` 的是草稿的）：
/// 那时只留这一家，别的是改主意以前填的。
#[lean]
fn put_form(c: &Conf, f: &Form, (id, name): (&str, Option<&str>), real: Option<&PathBuf>) -> (&'static str, Result<()>) {
    let head = prefix(id, name).unwrap_or_default();
    let text = c.file("config.toml").unwrap_or_default();
    let key = Some(&f.fields[KEY.min(f.fields.len() - 1)].val).filter(|k| f.model.is_none() && f.has(KEY) && !k.is_empty());
    let secret = if let Some(key) = key {
        let kept = real.or(c.dir.as_ref());
        let kept = kept.and_then(|dir| std::fs::read_to_string(dir.join("secrets.toml")).ok()).unwrap_or_default();
        secret_name(&text, &head, id, key, &kept, real.is_some())
    } else {
        written(&text, &head, "key.secret")
    };
    // 共用的配置里的一家，自己写了地址或者密钥，那里的就都不用了：表单里显示着的地址、接口也要写下，不然密钥没有地方发。新添加的照填的，没有显示。
    // 编号换掉了的，填的是另一家。
    let lent = if name.is_none() && (real.is_some() || !f.fresh) && f.id == id { &f.copy[..] } else { &[] };
    let (mut at, mut wrote) = ("secrets.toml", Ok(()));
    if let (Some(key), Some(name)) = (key, edit::word(&secret)) {
        wrote = file(c, at).and_then(|s| keep_secret(&s, &name, key));
    }
    if wrote.is_ok() {
        at = "config.toml";
        wrote = file(c, at).and_then(|c| {
            fsx::rewrite(&c, &mut |was| {
                let base = real.map(|_| edit::set(&edit::remove(was, "providers"), "models.chat", ""));
                let mut new = f.write(base.as_deref().unwrap_or(was), &head, &secret);
                if !lent.is_empty() && common::parted(&new, id) {
                    for (key, val) in lent {
                        let at = [&head, ".", key].concat();
                        // 人改过的照他改的；引导里先填好了给他看的，去掉了就是不要。
                        if edit::get(&new, &at).is_none() && !f.fields.iter().any(|x| x.key == key && (f.lent || x.val != x.was)) {
                            new = edit::set(&new, &at, val);
                        }
                    }
                }
                Some(new).filter(|new| new != was)
            })
        });
    }
    (at, wrote)
}

/// 表单里加一行；`other` 是没有填时显示的，`known` 是它从目录里来。
#[lean]
fn field(all: &mut Vec<Field>, name: T, key: &'static str, cell: Cell, val: String, other: &str, known: bool) {
    all.push(Field { name, key, cell, was: val.clone(), val, other: other.into(), known });
}

/// `id` 这一家的模型，一行一个交给 `add`；交回自己加的有几个，它们在前。对方不再列的只有自己加的才列出来，一次都没有取到过的，配置里写着的都列。
/// `sight` 是只要看得了图的：配置里写了的照它，没有写的照资料，资料也没有写的当成看得了（同 [`Route::sees`]）。不拼成一整份：别的几家只数个数。
#[lean]
fn listed(c: &Conf, text: &str, id: &str, sight: bool, add: &mut dyn FnMut(&str)) -> usize {
    let known = if id.is_empty() { String::new() } else { std::fs::read_to_string(c.models(id, ".tsv")).unwrap_or_default() };
    let (mut own, mut told): (Vec<String>, Vec<(String, bool)>) = Default::default();
    conf::each(text, &mut Vec::new(), &mut |_, key, v| {
        let Some((name, item)) = models::own(key, id) else { return Ok(()) };
        if sight && item == "inputs" {
            let mut image = false;
            conf::list(v, &mut |w| image |= w == "image");
            told.push((name.into(), image));
        }
        if (known.is_empty() || (item, v) == ("added", "true")) && !own.iter().any(|x| x == name) {
            own.push(name.into());
        }
        Ok(())
    });
    let sees = |row: &str| !sight || told.iter().rfind(|x| x.0 == model(row)).map_or(!row.contains('\t') || table::nth(row, '\t', 5).contains(['i', 'u']), |x| x.1);
    let mut mine = 0;
    for name in &own {
        let row = pick(known.as_bytes(), name).and_then(|r| core::str::from_utf8(r).ok()).unwrap_or(name);
        if sees(row) {
            add(row);
            mine += 1;
        }
    }
    let real = models::offers(&known);
    known.lines().filter(|l| sees(l) && !(real && models::unlisted(l) || own.iter().any(|x| x == model(l)))).for_each(add);
    mine
}

/// `id` 这一家给人看的名字：配置里写的，没有写的是内置的，都没有的是编号。
#[lean]
fn called(text: &str, id: &str) -> String {
    let name = written(text, &prefix(id, None).unwrap_or_default(), "name");
    text::one_line(if name.is_empty() { vendor(id) } else { &name }, &mut String::new()).into()
}

/// 填着的模型 `whole` 找不到了的，写哪一句：配置里没有这一家的，不存在；取来过这一家的模型、里面没有它的，不在列表里（列表可能来自目录，
/// 供应商还提不提供说不准）。还没有取来过的不说。
#[lean]
pub fn lost(c: &Conf, text: &str, whole: &str) -> Option<T> {
    if whole.is_empty() || tier::of(whole) > 0 {
        return None;
    }
    let (id, name) = table::split(whole, '/').unwrap_or_default();
    let (mut there, mut found) = (false, false);
    conf::each(text, &mut Vec::new(), &mut |_, key, _| {
        there |= matches!(seg(key), ("providers", rest) if seg(rest).0 == id);
        Ok(())
    });
    if !there {
        return Some(say::GONE);
    }
    listed(c, text, id, false, &mut |l| found |= model(l) == name);
    (!found && c.models(id, ".tsv").exists()).then_some(say::UNLISTED)
}

/// `id` 这一家的一个模型的几行，`row` 是它的资料（见 `core/models.rs`），自己写的照 `own` 里的。`text` 是配置的原文：有哪几档要看是哪一家。
#[lean]
fn settings(c: &Conf, text: &str, id: &str, row: &str, own: &str) -> Vec<Field> {
    let name = model(row);
    let head = prefix(id, Some(name)).unwrap_or_default();
    let got = |key: &str| written(own, &head, key);
    let words = |list: &str| {
        let mut out = String::new();
        conf::list(list, &mut |w| fmt::put(&mut out, &[w, "\n"]));
        out
    };
    // 有哪几档：自己写的、目录里的；都没有的给常见的几档。记着 `s` 的，`off` 留不留要看是哪一家。
    let (marks, mut levels) = (table::nth(row, '\t', 5), ["\n", &words(&got("reasoning"))].concat());
    if levels.len() == 1 {
        let r;
        let known = match table::nth(row, '\t', 6) {
            l if !row.contains('\t') || l == "?" => "off low medium high",
            _ if marks.contains('s') => {
                r = Route::open(c, text, &[id, "/", name].concat(), "");
                r.levels()
            }
            l => l,
        };
        known.split_ascii_whitespace().for_each(|w| fmt::put(&mut levels, &[w, "\n"]));
    }
    let effort = got("effort");
    if table::index(&levels, b'\n', &effort).is_none() {
        fmt::put(&mut levels, &[&effort, "\n"]);
    }
    let inputs = match words(&got("inputs")) {
        none if none.is_empty() => "",
        all => match ["text", "image"].map(|one| table::index(&all, b'\n', one).is_some()) {
            [true, true] => IMAGE,
            [false, true] => ONLY_IMAGE,
            _ => TEXT,
        },
    };
    let seen = if !row.contains('\t') || marks.contains('u') { "" } else if marks.contains('i') { IMAGE } else { TEXT };
    let mut fields = Vec::new();
    let mut add = |name, key, cell, val, known: &str, other: T| {
        let sure = !matches!(known, "" | "0");
        field(&mut fields, name, key, cell, val, if sure { known } else { other.get() }, sure);
    };
    add(say::MODEL, "", Cell::Fixed, name.into(), "", say::EMPTY);
    add(say::EFFORT, "effort", Cell::Pick(levels), effort, "", say::BY_DEFAULT);
    add(say::WINDOW, "window", Cell::Text, got("window"), table::nth(row, '\t', 3), say::UNKNOWN);
    add(say::MAX_OUTPUT, "max_output", Cell::Text, got("max_output"), table::nth(row, '\t', 4), say::UNKNOWN);
    add(say::INPUTS, "inputs", Cell::Ticks, inputs.into(), seen, say::UNKNOWN);
    add(say::TEMPERATURE, "temperature", Cell::Text, got("temperature"), if marks.contains('t') { say::NOT_TAKEN.get() } else { "" }, say::BY_DEFAULT);
    fields
}

impl Page {
    fn id(&self) -> &str {
        self.ids.get(self.at[0]).map_or("", |x| &x.0)
    }

    /// 停着的那个模型在 `list` 里的那一行起；没有的是空的。
    fn row(&self) -> &str {
        self.rows.get(self.at[2]).map_or("", |&at| &self.list[at as usize..])
    }

    /// 到右边一栏；没有画的跳过去。
    fn right(&mut self) {
        self.col = if self.orgs.is_empty() { 2 } else { (self.col + 1).min(2) };
    }

    /// 「更多供应商…」的名单换成 `list`，当作下载好了。
    #[cfg(test)]
    pub fn list_all(&mut self, list: &str) {
        let Some(Over::More(m)) = &mut self.over else { panic!() };
        m.said = (String::new(), true);
        m.fill(list);
    }

    /// 停在第几栏、第几家。
    #[cfg(test)]
    pub fn at(&self) -> (usize, usize) {
        (self.col, self.at[0])
    }

    fn len(&self, col: usize) -> usize {
        [self.ids.len(), self.orgs.len() + 1, self.rows.len()][col]
    }

    /// 重新读有哪几家，停在 `id` 那一家的 `name` 上；没有的停在原来那么远。选着的组织里有它的，还选着。
    #[lean]
    fn read(&mut self, c: &Conf, id: &str, name: &str) {
        let org = self.at[1].checked_sub(1).map(|i| core::mem::take(&mut self.orgs[i].0));
        let text = c.whole();
        self.ids = all(&c.file("config.toml").unwrap_or_default());
        self.ours = self.ids.len();
        if self.wide {
            // 先后照自己的那一份；名字可能是共用的配置里写的。
            let mut rest = all(&text);
            for one in &mut self.ids {
                if let Some(at) = rest.iter().position(|x| x.0 == one.0) {
                    *one = rest.remove(at);
                }
            }
            self.ids.append(&mut rest);
        }
        self.at[0] = self.ids.iter().position(|x| x.0 == id).unwrap_or(self.at[0].min(self.ids.len().saturating_sub(1)));
        self.look(c);
        // 停着的那一家，`look` 数过了。
        let sight = self.sight();
        for (_, (id, _, n)) in self.ids.iter_mut().enumerate().filter(|x| x.0 != self.at[0]) {
            listed(c, &text, id, sight, &mut |_| *n += 1);
        }
        for only in [org.and_then(|o| self.orgs.iter().position(|x| x.0 == o)).map_or(0, |i| i + 1), 0] {
            self.at[1] = only;
            self.sift();
            if let Some(at) = self.rows.iter().position(|&at| model(&self.list[at as usize..]) == name) {
                return self.at[2] = at;
            }
        }
    }

    /// 换了一家：读它的模型，数好一共几个、每个组织几个。画的时候不数：每按一个键都要画。
    #[lean]
    fn look(&mut self, c: &Conf) {
        let (id, text) = (self.id(), c.whole());
        let route = Route::open(c, &text, &[id, "/"].concat(), "");
        let (mut list, mut all) = (String::new(), 0);
        let own = listed(c, &text, id, self.sight(), &mut |l| fmt::put(&mut list, &[l, "\n"]));
        // 以前存下来的资料里什么字都可能有。画成一行的会洗（见 `Block::row`），小窗的标题不经过那里，所以存以前先洗。
        let mut clean = String::new();
        text::tidy(&list, &mut clean);
        (self.list, self.own, self.route) = (if clean.is_empty() { list } else { clean }, own, route);
        self.orgs.clear();
        for l in self.list.lines() {
            all += 1;
            match self.orgs.binary_search_by(|x| x.0.as_str().cmp(org(model(l)))) {
                Ok(at) => self.orgs[at].1 += 1,
                Err(at) => self.orgs.insert(at, (org(model(l)).into(), 1)),
            }
        }
        if let Some(one) = self.ids.get_mut(self.at[0]) {
            one.2 = all;
        }
        // 只有一种的，没有什么可挑，不画这一栏。
        if self.orgs.len() < 2 {
            self.orgs.clear();
            self.col += (self.col == 1) as usize;
        }
        (self.at[1], self.at[2], self.find) = (0, 0, Input::default());
        self.sift();
    }

    /// 在挑默认多模态模型。
    fn sight(&self) -> bool {
        self.picking.is_some_and(|i| i.key == "models.vision")
    }

    #[lean]
    fn sift(&mut self) {
        let (want, only) = (self.find.text().to_ascii_lowercase(), self.at[1].checked_sub(1).map(|i| self.orgs[i].0.as_str()));
        self.rows.clear();
        let mut at = 0;
        for l in self.list.split_inclusive('\n') {
            let name = model(l);
            if only.is_none_or(|o| o == org(name)) && (want.is_empty() || fmt::find(name.to_ascii_lowercase().as_bytes(), want.as_bytes()).is_some()) {
                self.rows.push(at);
            }
            at += l.len() as u32;
        }
        self.at[2] = 0;
    }

    fn go(&mut self, c: &Conf, down: bool) {
        let col = self.col;
        let at = App::step(self.at[col], down, self.len(col).max(1));
        if core::mem::replace(&mut self.at[col], at) != at {
            match col {
                0 => self.look(c),
                1 => self.sift(),
                _ => {}
            }
        }
    }

    /// 停着的那个模型用不了的，是为什么；写法和 `/model` 一样。
    #[cold]
    pub fn why(&self) -> Option<T> {
        (self.route.locked && self.col == 2 && !self.row().is_empty()).then_some(say::KEY_UNSET)
    }

    /// 停着的模型的资料，写成一行：窗口、看不看得了图片、价格、思考强度。不知道的不写，`w` 列里放不下的从后面去掉。
    #[lean]
    pub fn facts(&self, w: usize) -> String {
        let row = self.row().lines().next().unwrap_or("");
        let cell = #[cold]
        |i| table::nth(row, '\t', i);
        let (mut all, mut parts) = (String::new(), [const { String::new() }; 4]);
        let [size, sees, costs, levels] = &mut parts;
        if let Some(n) = fmt::parse_u64(cell(3)).filter(|&n| n > 0) {
            let mut said = String::new();
            meter::short(n, &mut said);
            say::HOLDS.put(&[S(&said)], size);
        }
        // 目录里没有的只有名字；`u` 是不知道看不看得了的。
        if row.contains('\t') && !cell(5).contains('u') {
            sees.push_str(if cell(5).contains('i') { say::SEES } else { say::BLIND }.get());
        }
        // 价格的头一档，见 `core/price.rs`。两样都是 0 的多半是包月的，不写。
        let tier = table::nth(cell(7), ';', 0);
        let price = |i| fmt::parse_u64(table::nth(tier, ' ', i));
        if let (Some(from), Some(to)) = (price(2), price(3))
            && from + to > 0
        {
            say::COSTS.put(&[S(&coin(from)), S(&coin(to))], costs);
        }
        let mut each = cell(6).split_ascii_whitespace().filter(|&l| l != "off");
        if let (Some(low), Some(high)) = (each.next(), each.last()) {
            say::LEVELS.put(&[S(low), S(high)], levels);
        }
        for part in parts.iter().filter(|p| !p.is_empty()) {
            let was = all.len();
            fmt::put(&mut all, &[if was > 0 { words::sep() } else { "" }, part]);
            if text::width(&all) > w {
                all.truncate(was);
                break;
            }
        }
        all
    }

    /// 停着的模型是自己加的。
    fn mine(&self) -> bool {
        self.rows.get(self.at[2]).is_some_and(|&at| self.list[..at as usize].lines().count() < self.own)
    }

    #[cold]
    pub fn keys(&self) -> T {
        if self.typing {
            // 这一页里不搜的时候写的是「移动」；引导里是「选择」，用 `FIND_KEYS`。
            say::SIFT_KEYS
        } else if self.picking.is_some() {
            say::CHOOSE_KEYS
        } else if self.foreign() {
            say::SHARED_KEYS
        } else {
            say::PROVIDER_KEYS
        }
    }

    /// 停着的一家只写在共用的配置里。
    fn foreign(&self) -> bool {
        self.at[0] >= self.ours && !self.ids.is_empty()
    }

    /// 共用的几家上面多出来的几行：和自己的隔开的空行，它们的标题。来挑模型的不分两组。
    fn gap(&self) -> usize {
        if self.ours == self.ids.len() || self.picking.is_some() { 0 } else { 1 + (self.ours > 0) as usize }
    }

    /// 停着的一栏停在第几个，一共几个。
    #[cold]
    pub fn count(&self) -> (usize, usize) {
        let all = self.len(self.col);
        ((self.at[self.col] + 1).min(all), all)
    }

    /// 三栏（没有组织可挑的两栏），正好 `room` 行，只排看得见的几行，左上角在屏幕的 `(x, y)`；`now` 是要写上记号的那个模型。交回光标（在搜的时候）。
    #[lean]
    pub fn columns(&mut self, w: usize, room: usize, (x, y): (usize, usize), now: &str, out: &mut Vec<Line>) -> Option<(u16, u16)> {
        out.resize(room, Line::new());
        let edge = [0, w * 35 / 100, w * if self.orgs.is_empty() { 35 } else { 58 } / 100, w + 2];
        // 哪一个模型后面写着什么：在挑的写现在填着的，不在挑的写默认的。
        let mark = if self.picking.is_some() { say::CURRENT } else { say::DEFAULT };
        for col in (0..3).filter(|&col| edge[col + 1] > edge[col]) {
            let mut b = Block { w: (edge[col + 1] - edge[col]).saturating_sub(2), mark: "┃ ", rows: Vec::new() };
            b.row(false, (table::nth(say::COLUMNS.get(), '\n', col), if col == self.col { Sty::of(Role::Accent).with(BOLD) } else { theme::DIM }), 0, "");
            mouse::none();
            b.rows.push(Line::new());
            let (at, all, shown) = (self.at[col], self.len(col), room.saturating_sub(2));
            // 第几个画在第几行：共用的几家往下让开标题。
            let (from, gap) = if col == 0 { (self.ours, self.gap()) } else { (all, 0) };
            let here = at + if at >= from { gap } else { 0 };
            let mut top = mouse::first(here, shown, all + gap);
            // 标题刚好在上边露不出来的，多露一行；停着的在最后一行的，下面的几家往上让。
            if gap > 0 && shown > 1 && top == from + gap {
                top = if here + 1 < top + shown { top - 1 } else { top + 1 };
            }
            for n in (top..all + gap).take(shown) {
                if (from..from + gap).contains(&n) {
                    let mut l = Line::new();
                    // 下面一家也看得见的才写。
                    if n + 1 == from + gap && (n + 1 < top + shown || shown < 2) {
                        l.push("  ", theme::DIM);
                        l.cut(say::SHARED_CONFIG.get(), b.w.saturating_sub(2), theme::DIM);
                    }
                    b.rows.push(l);
                    continue;
                }
                let i = if n < from { n } else { n - gap };
                let (here, only) = (i == at && col == self.col, self.at[1] > 0);
                let (mut tag, mut sty) = (String::new(), theme::TEXT);
                let name = match col {
                    0 => {
                        tag = decimal(self.ids[i].2);
                        &self.ids[i].1
                    }
                    1 if i == 0 => {
                        tag = decimal(self.ids[self.at[0]].2);
                        say::ALL.get()
                    }
                    1 => {
                        tag = decimal(self.orgs[i - 1].1);
                        Some(&*self.orgs[i - 1].0).filter(|o| !o.is_empty()).unwrap_or(say::OTHERS.get())
                    }
                    _ => {
                        let row = &self.list[self.rows[i] as usize..];
                        let name = model(row);
                        if self.route.locked {
                            sty = theme::DIM;
                        }
                        if table::split(now, '/') == Some((self.id(), name)) {
                            tag = mark.get().into();
                        }
                        // 选了组织的，不再写一遍。
                        table::split(name, '/').filter(|_| only).map_or(name, |x| x.1)
                    }
                };
                // 放不下的是名字让开；名字剩不下几列的，不写后面的。
                if b.w < text::width(&tag) + 9 {
                    tag.clear();
                }
                b.row(here, (name, sty), if tag.is_empty() { 0 } else { b.w.saturating_sub(text::width(&tag) + 3) }, "");
                // 别的几栏停在哪，淡一档。
                if i == at && !here {
                    mouse::pick();
                    b.ground(Bg::Shade);
                }
                b.tail(&tag, theme::DIM);
            }
            let none = match col {
                0 if all == 0 => Some(say::NO_PROVIDERS),
                2 if all == 0 && !self.ids.is_empty() => Some(if !self.list.is_empty() { say::NO_MATCH } else if self.sight() { say::NO_SIGHT } else { say::NO_MODELS }),
                _ => None,
            };
            if let Some(none) = none {
                // 一家都没有的，右边也是空的。
                b.w = if col == 0 { w } else { b.w };
                b.para(2, none.get(), theme::DIM);
            }
            // 没有组织可挑的，左右只有一步。
            let far = |n: usize| if self.orgs.is_empty() { n.min(1) } else { n };
            let side = if col < self.col { (Key::Left, far(self.col - col)) } else { (Key::Right, far(col - self.col)) };
            mouse::placed((x + edge[col], y), 0, room, Some(side));
            for (row, l) in out.iter_mut().zip(&b.rows) {
                lay(row, edge[col], l);
            }
        }
        if self.find.is_empty() && !self.typing {
            return None;
        }
        // 搜的字写在栏名后面；窄的窗口里盖住它。
        let (mut said, x) = (Line::new(), (edge[2] + 4 + text::width(table::nth(say::COLUMNS.get(), '\n', 2))).min(w.saturating_sub(8)));
        said.push("/ ", theme::DIM);
        let at = self.find.show((w.saturating_sub(x + 2)).max(1) as u16, 1, &mut |s| said.push(s, theme::TEXT));
        lay(&mut out[0], x, &said);
        self.typing.then_some(((x + 2) as u16 + at.0, 0))
    }

    /// 改 `id` 这一家的表单；空的是自己填一家，`fresh` 是还没有加过。
    #[lean]
    fn provider(&self, c: &Conf, id: &str, fresh: bool) -> Form {
        let own = c.file("config.toml").unwrap_or_default();
        let text = c.over(own.clone());
        let head = prefix(id, None).unwrap_or_default();
        let got = |key: &str| if fresh { String::new() } else { written(&text, &head, key) };
        // 内置的地址。
        let known = if id.is_empty() { Route::default() } else { Route::open(c, "", &[id, "/"].concat(), "") };
        let (secret, env, plain) = (got("key.secret"), got("key.env"), !got("key").is_empty());
        let auth = if fresh || plain || !secret.is_empty() { "secret" } else if !env.is_empty() { "env" } else { "none" };
        let (named, mut fields) = (vendor(id), Vec::new());
        let mut add = |name, key, cell, val, other: &str| field(&mut fields, name, key, cell, val, other, false);
        add(say::ID, "", if id.is_empty() { Cell::Text } else { Cell::Fixed }, id.into(), "");
        add(say::NAME, "name", Cell::Text, got("name"), if named == id { say::NO_NAME.get() } else { named });
        add(say::URL, "base_url", Cell::Text, got("base_url"), if known.url.is_empty() { say::NO_URL.get() } else { &known.url });
        add(say::API, "driver", Cell::Pick(["\n", DRIVERS].concat()), got("driver"), "");
        add(say::AUTH, "", Cell::Pick("secret\nenv\nnone\n".into()), auth.into(), "");
        let key = if fresh || stored(c, id).is_none() { say::EMPTY } else if used(&text, id, &secret) { say::SHARED } else { say::KEPT };
        add(say::KEY, "", Cell::Key, String::new(), key.get());
        add(say::ENV, "", Cell::Text, env, say::EMPTY.get());
        add(say::MODEL, "", Cell::Text, String::new(), say::EMPTY.get());
        let mut title = String::new();
        match id {
            "" => title.push_str(say::ADD_PROVIDER.get()),
            _ if fresh => fmt::put(&mut title, &[say::ADD_PROVIDER.get(), " · ", named]),
            _ => fmt::put(&mut title, &[say::EDIT_PROVIDER.get(), " · ", &self.ids[self.at[0]].1]),
        }
        // 新加的直接填：认识的一家只差密钥。
        Form { title, id: id.into(), fresh, plain, fields, copy: common::lent(&text, &own, id), at: if id.is_empty() { 0 } else if fresh { KEY } else { 1 }, edit: fresh.then(Input::default), ..Form::default() }
    }

    /// 同 [`Page::provider`]，在页面上打开的。用着共用的配置的，写明改了存到哪里；那里的密钥不显示。那里写着的接口、认证去不掉，
    /// 所以不给「默认」「不使用密钥」：自己的那一份里不写，用的还是那里的。
    #[lean]
    fn opened(&self, c: &Conf, id: &str, fresh: bool) -> Form {
        let mut f = self.provider(c, id, fresh);
        f.shared = !fresh && borrowed(c, id);
        if f.shared {
            let own = c.file("config.toml").unwrap_or_default();
            let head = prefix(id, None).unwrap_or_default();
            if !f.fields[API].val.is_empty() && written(&own, &head, "driver").is_empty() {
                f.fields[API].cell = Cell::Pick(DRIVERS.into());
            }
            if f.fields[AUTH].val == "secret" {
                f.fields[AUTH].cell = Cell::Pick("secret\nenv\n".into());
            }
            if f.fields[AUTH].val == "secret" && !Route::open(c, &c.whole(), &[id, "/"].concat(), "").locked {
                f.fields[KEY].other = say::SHARED_KEY.get().into();
            }
        }
        f
    }

    /// 引导里的表单：只要几行，存的时候整个重写，所以都算新填的。环境变量里有密钥的，用它。
    #[lean]
    pub fn guided(&self, c: &Conf, id: &str) -> Form {
        let old = has(&self.ids, id);
        let mut f = self.provider(c, id, !old);
        f.fields[KEY].val = stored(c, id).unwrap_or_default();
        // 共用的配置里写好了地址的，先填上：人只差密钥。
        for one in f.fields[1..AUTH].iter_mut().filter(|_| !old) {
            if let Some((_, val)) = f.copy.iter().find(|x| x.0 == one.key) {
                one.val = unquoted(val);
                f.lent |= one.key == "base_url";
            }
        }
        f.twin = twin(c, id);
        f.place = !(f.twin.is_empty() || f.fields[URL].val.is_empty());
        f.found = guide::found(id);
        f.guided(old);
        f
    }

    /// 添加「更多供应商…」里的一家：`one` 是名单里的那一行，`way` 是它用的接口和地址（见 `core/models.rs` 的 `vendors`），本来就认识的没有。
    /// 编号照目录里的，换掉不能用的字；已经有了的接上数字，照旧版。
    #[lean]
    fn from_catalog(&self, c: &Conf, one: &str, way: &str, guide: bool) -> Form {
        let [name, twin, key] = [0, 1, 2].map(|i| table::nth(one, '\t', i));
        let stem = stem(twin);
        let id = free(&stem, &|id| !guide && has(&self.ids, id));
        if guide && c.lent(&id).iter().any(#[cold] |x| x.0 == "base_url") {
            return self.guided(c, &id);
        }
        let mut f = self.provider(c, &id, true);
        if id == twin && table::index(VENDORS, b'\n', twin).is_some() {
            return f;
        }
        f.title = [say::ADD_PROVIDER.get(), " · ", name].concat();
        // 同一家的第二个，名字也分得开。
        f.fields[1].val = [name, id[stem.len()..].replace('-', " ").as_str()].concat();
        let (api, url) = table::split(way, '\t').unwrap_or_default();
        let home = Route::open(c, "", &[twin, "/"].concat(), "").url;
        let url = if way.is_empty() { &home } else { url };
        if !url.is_empty() {
            f.fields[URL].other = url.into();
        }
        f.place = !way.is_empty() && (url.is_empty() || url.contains(HOLE));
        if f.place {
            // 换掉的地址是所有模型一起用的，接口也只能是一种。
            (f.fields[URL].val, f.fields[API].val, f.at, f.edit) = (url.into(), api.into(), URL, None);
            f.fill();
        }
        f.twin = twin.into();
        if guide {
            f.found = Some(key.into()).filter(#[cold] |key: &String| guide::set(key));
            f.guided(false);
        }
        f
    }

    /// 改停着的那个模型的表单；`fresh` 是新加一个。
    #[lean]
    fn model(&self, c: &Conf, fresh: bool) -> Form {
        let text = c.whole();
        let row = if fresh { "" } else { self.row().lines().next().unwrap_or("") };
        let name = model(row);
        let mut fields = settings(c, &text, self.id(), row, if fresh { "" } else { &text });
        if fresh {
            fields[0].cell = Cell::Text;
        }
        let title = if fresh { say::ADD_MODEL.get() } else { name }.into();
        Form { title, id: self.id().into(), model: Some(name.into()), fresh, fields, at: if fresh { 0 } else { 1 }, edit: fresh.then(Input::default), ..Form::default() }
    }

    /// 盖着的小窗；交回光标在哪。
    #[lean]
    pub fn draw_over(&mut self, w: usize, rows: &mut [Line]) -> Option<(u16, u16)> {
        let mut b = Block { w: (w - 2).min(if matches!(&self.over, Some(Over::Form(f)) if f.model.is_some()) { OVER_W + 12 } else { OVER_W }) - 4, mark: "┃ ", rows: Vec::new() };
        let (mut title, mut side, mut at) = (String::new(), String::new(), None);
        let keys = match self.over.as_mut()? {
            Over::Vendors(at) => {
                let all = vendors(&mut b, *at, (rows.len() * 3 / 4).saturating_sub(7).max(1), Some(&self.ids));
                title.push_str(say::ADD_PROVIDER.get());
                side = [&decimal(*at + 1), "/", &decimal(all)].concat();
                say::PICK_KEYS
            }
            Over::More(m) => {
                at = m.draw(&mut b, (rows.len() * 3 / 4).saturating_sub(9).max(1), &self.ids);
                title.push_str(if m.guide { say::MORE_TITLE } else { say::ADD_PROVIDER }.get());
                if m.len() > 0 {
                    side = [&decimal(m.at + 1), "/", &decimal(m.len())].concat();
                }
                m.keys()
            }
            Over::Drop(yes, kept, users) => {
                let (ask, name) = if self.col == 0 { (say::DROP_PROVIDER, self.ids[self.at[0]].1.as_str()) } else { (say::DROP_MODEL, model(&self.list[self.rows[self.at[2]] as usize..])) };
                ask.put(&[S(name)], &mut title);
                let used = !users.is_empty();
                for (_, more) in [(used, say::DROP_TOO), (*kept, say::KEY_STAYS)].iter().filter(|x| x.0) {
                    let mut said = String::new();
                    more.put(&[S(users)], &mut said);
                    b.para(2, &said, theme::DIM);
                }
                if used || *kept {
                    b.rows.push(Line::new());
                }
                b.buttons(*yes, say::DROP);
                say::ASK_KEYS
            }
            Over::Form(f) => {
                if f.model.is_some() {
                    side.push_str(&self.ids[self.at[0]].1);
                }
                title.push_str(&f.title);
                at = f.draw(&mut b);
                match f.fields.get(f.at) {
                    _ if f.edit.is_some() => say::FIELD_KEYS,
                    Some(Field { cell: Cell::Ticks, .. }) => say::TICK_KEYS,
                    _ => say::FORM_KEYS,
                }
            }
        };
        window(b, &title, &side, keys.get(), w, at, rows)
    }

    /// 要删的是哪一家、它的哪个模型：停在头一栏的是整个一家。
    #[cold]
    fn aim(&self) -> (&str, Option<&str>) {
        (self.id(), (self.col > 0).then(|| model(self.row())))
    }
}

impl More {
    /// 一共几行，连着「自定义…」。
    fn len(&self) -> usize {
        self.rows.len() + !self.guide as usize
    }

    /// 停着的那一家在 `list` 里的那一行；停在「自定义…」上的是空的。
    #[cold]
    fn one(&self) -> &str {
        self.rows.get(self.at).and_then(|&at| self.list[at as usize..].lines().next()).unwrap_or("")
    }

    /// 只留名字、编号里有搜的字的。
    #[lean]
    fn sift(&mut self) {
        self.rows.clear();
        let mut at = 0;
        for l in self.list.split_inclusive('\n') {
            let name = &l[..l.rfind('\t').unwrap_or(0)];
            if fmt::find(name.as_bytes(), self.find.text().trim().as_bytes()).is_some() {
                self.rows.push(at);
            }
            at += l.len() as u32;
        }
        self.at = 0;
    }

    /// 名单来了。
    #[cold]
    fn fill(&mut self, list: &str) {
        self.list = list.into();
        self.sift();
        if self.stay && self.find.is_empty() {
            self.at = self.rows.len();
        }
    }

    /// 开始搜，或者不搜了：都从头来。
    #[cold]
    fn search(&mut self, typing: bool) {
        (self.typing, self.find) = (typing, Input::default());
        self.sift();
    }

    /// 引导里用方向键的，打开就在搜，照旧版。
    fn live(&self) -> bool {
        self.guide && opt::MODE.get() == 0
    }

    #[cold]
    fn keys(&self) -> T {
        if self.live() {
            say::PICK_KEYS
        } else if self.typing {
            say::FIND_KEYS
        } else {
            say::MORE_KEYS
        }
    }

    /// 头一行是搜的字，下面是几家，放得下 `room` 行：总是这么高，搜的时候不跳。交回光标。
    #[lean]
    fn draw(&mut self, b: &mut Block, room: usize, ids: &[(String, String, usize)]) -> Option<(u16, u16)> {
        let mut said = String::new();
        let x = self.find.show(b.w.saturating_sub(5) as u16, 1, &mut |s| said.push_str(s)).0;
        b.row(false, ("/", theme::DIM), 0, "");
        mouse::none();
        let (find, sty) = if said.is_empty() { (say::MORE_FIND.get(), theme::DIM) } else { (&*said, theme::TEXT) };
        b.put(4, find, sty);
        b.rows.push(Line::new());
        let end = b.rows.len() + room;
        if !self.said.0.is_empty() {
            b.para(2, &self.said.0, if self.said.1 { theme::DIM } else { theme::ERROR });
            b.rows.push(Line::new());
        } else if self.rows.is_empty() {
            b.para(2, say::NO_VENDOR.get(), theme::DIM);
        }
        let room = end.saturating_sub(b.rows.len()).max(1);
        for i in (mouse::first(self.at, room, self.len())..self.len()).take(room) {
            let one = self.rows.get(i).map_or("", |&at| &self.list[at as usize..]);
            b.row(i == self.at, (if one.is_empty() { say::CUSTOM_VENDOR.get() } else { table::nth(one, '\t', 0) }, theme::TEXT), 0, "");
            if has(ids, table::nth(one, '\t', 1)) {
                b.tail(say::ADDED.get(), theme::DIM);
            }
        }
        b.rows.resize(end.max(b.rows.len()), Line::new());
        self.typing.then_some((2 + x, 0))
    }
}

/// 能当环境变量的名字。
#[cold]
fn variable(s: &str) -> bool {
    !s.is_empty() && !s.as_bytes()[0].is_ascii_digit() && s.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_')
}

impl Form {
    /// 自己填的一家：不是列着的，也不是从目录里选的。
    #[cold]
    pub fn own(&self) -> bool {
        self.twin.is_empty() && guide::own(&self.id)
    }

    /// 换成引导里的样子，见 [`Page::guided`]；`old` 是上次填过的。
    #[lean]
    fn guided(&mut self, old: bool) {
        self.fields.iter_mut().for_each(|x| x.was.clear());
        (self.fresh, self.acts) = (true, &[say::TEST]);
        if self.own() {
            self.fields[0].cell = Cell::Text;
            (self.fields[0].other, self.fields[URL].other) = (say::ID_LIKE.get().into(), say::URL_LIKE.get().into());
            // 「默认」是照模型目录的，自己填的一家不在目录里。
            self.fields[API].cell = Cell::Pick(DRIVERS.into());
            if self.fields[API].val.is_empty() {
                self.fields[API].val = table::nth(DRIVERS, '\n', 0).into();
            }
            // 共用的配置里填好了的一家，只差密钥。停在编号上的话，按一下 Enter 就把填好的编号清掉了。
            self.at = if self.lent { KEY } else { 0 };
            return;
        }
        if let Some(name) = self.found.clone().filter(|_| !old) {
            (self.fields[AUTH].val, self.fields[ENV].val) = ("env".into(), name);
        }
        // 列表里的几家都要密钥。写着环境变量的，直接就能测试。
        self.fields[AUTH].cell = Cell::Pick("secret\nenv\n".into());
        let env = self.fields[AUTH].val == "env";
        // 地址还没有填好的，先填它。
        if !(self.place && !old) {
            self.at = if env { self.fields.len() } else { KEY };
            if env {
                self.edit = None;
            }
        }
    }

    /// 第 `i` 行现在有没有：密钥、变量名只有选了那种认证的才有。引导里只有要填的几行，不写认证的当成用密钥。
    #[lean]
    fn has(&self, i: usize) -> bool {
        let (auth, all) = (self.fields[AUTH].val.as_str(), self.acts.is_empty());
        self.model.is_some()
            || match i {
                KEY => auth == "secret" || !all && auth != "env",
                ENV => auth == "env",
                MODEL => self.asks,
                // 环境变量没有了的，也换得成自己填；换的时候停在这一行，不能就没了。
                AUTH => all || auth == "env" || self.at == AUTH || !self.own() && self.found.is_some(),
                URL if self.place || self.lent => true,
                _ => all || i > MODEL || self.own(),
            }
    }

    #[cold]
    pub fn step(&mut self, down: bool) {
        let mut at = self.at;
        while let Some(next) = if down { Some(at + 1) } else { at.checked_sub(1) }.filter(|&n| n < self.fields.len() + self.acts.len()) {
            at = next;
            if self.has(at) && !matches!(self.fields.get(at), Some(Field { cell: Cell::Fixed, .. })) {
                return (self.at, self.pick) = (at, 0);
            }
        }
    }

    /// 停着的一行挑下一种、上一种写法；要勾选的走到另一格，只有两格，两头接着。
    #[lean]
    fn turn(&mut self, down: bool) {
        let Some(one) = self.fields.get_mut(self.at) else { return };
        match &one.cell {
            Cell::Pick(all) => {
                let (at, n) = (table::index(all, b'\n', &one.val).unwrap_or(0), all.lines().count());
                one.val = table::nth(all, '\n', App::step(at, down, n)).into();
            }
            Cell::Ticks => self.pick ^= 1,
            _ => {}
        }
    }

    /// 停着的是要勾选的一行：勾上或者去掉停着的那一格。和资料里一样了就不另外写；一格都不勾的也是，照资料。
    #[lean]
    fn tick(&mut self) {
        if let Some(one) = self.fields.get_mut(self.at)
            && let Cell::Ticks = one.cell
        {
            let mut on = one.ticks();
            on[self.pick] ^= true;
            let new = match on {
                [true, true] => IMAGE,
                [true, false] => TEXT,
                [false, true] => ONLY_IMAGE,
                _ => "",
            };
            one.val = if new == one.given() { "" } else { new }.into();
        }
    }

    /// 开始填停着的一行；不是填字的交回 false。
    #[lean]
    pub fn fill(&mut self) -> bool {
        let Some(one) = self.fields.get(self.at) else { return false };
        let can = matches!(one.cell, Cell::Text | Cell::Key);
        if can && self.edit.is_none() {
            let mut f = Input::default();
            // 密钥看不见，不接在原来的后面填。
            if let Cell::Text = one.cell {
                f.replace(&one.val);
            }
            self.edit = Some(f);
        }
        can
    }

    /// 填进停着的一行的字。名字里的空白收成一个空格；别的里面都不会有空白，密钥常常在窗口边上折了行。
    #[cold]
    fn tidy(&self, s: &str) -> String {
        squeeze(s, if self.model.is_some() || self.fields[self.at].key == "name" { " " } else { "" })
    }

    /// 停着的一行填好了。密钥空着的是不改。
    #[cold]
    fn set(&mut self, s: &str) {
        let new = self.tidy(s);
        if !(new.is_empty() && matches!(self.fields[self.at].cell, Cell::Key)) {
            self.fields[self.at].val = new;
        }
    }

    /// 人填好了停着的一行，字是 `s`。比 [`Form::set`] 多认一种写法：密钥写成 `$变量名` 的，是从这个环境变量里读，和选了环境变量再填名字一样。
    /// `$` 后面不是变量名的，就是密钥；密钥本身恰好是这个样子的，前面多写一个 `$`。没有设置的变量说出来，照样能存。
    #[lean]
    fn took(&mut self, s: &str) {
        self.set(s);
        self.wrong.clear();
        if self.model.is_some() || !matches!(self.at, KEY | ENV) || s.trim().is_empty() {
            return;
        }
        if let Some(name) = self.fields[self.at].val.strip_prefix('$').map(String::from) {
            if self.at == ENV || variable(&name) {
                self.fields[KEY].val.clear();
                (self.fields[AUTH].val, self.fields[ENV].val, self.at) = ("env".into(), name, ENV);
            } else if name.starts_with('$') {
                self.fields[KEY].val = name;
            }
        }
        let name = &self.fields[ENV].val;
        if self.at == ENV && variable(name) && !guide::set(name) {
            say::NO_ENV.put(&[S(name)], &mut self.wrong);
        }
    }

    #[cold]
    fn paste(&mut self, s: &str) {
        if self.fill() {
            let s = self.tidy(s);
            self.wrong.clear();
            if let Some(f) = &mut self.edit {
                f.paste(s);
            }
        }
    }

    #[lean]
    pub fn draw(&mut self, b: &mut Block) -> Option<(u16, u16)> {
        let col = (0..self.fields.len()).filter(|&i| self.has(i)).map(|i| text::width(self.fields[i].name.get())).max().unwrap_or(0) + 2;
        let col = b.half(col);
        // 引导里的一行是一格，中间空一行；小窗里的和页面一样。
        let guided = !self.acts.is_empty();
        let (mut cursor, mut other) = (None, None);
        if self.shared {
            b.para(2, say::FROM_SHARED.get(), theme::DIM);
            b.rows.push(Line::new());
        }
        for i in 0..self.fields.len() {
            if !self.has(i) {
                continue;
            }
            let (one, here) = (&self.fields[i], i == self.at);
            let key = matches!(one.cell, Cell::Key);
            let mut seen = if key { mask(&one.val) } else { one.val.clone() };
            if let Some(f) = self.edit.as_mut().filter(|_| here) {
                let mut at = f.show(b.w.saturating_sub(col + 3).max(1) as u16, 1, &mut |s| seen = s.into()).0;
                if key {
                    seen = mask(f.text());
                    at = text::width(&seen) as u16;
                }
                cursor = Some((col as u16 + at, b.rows.len() as u16));
            }
            let filling = cursor.is_some() && here;
            let (val, sty) = match one.cell {
                // 引导里的提示，开始填了才让开；「空」不是提示。
                _ if seen.is_empty() && (!filling || guided && one.other != say::EMPTY.get()) => (&one.other, theme::DIM),
                Cell::Fixed => (&seen, theme::DIM),
                _ => (&seen, theme::TEXT),
            };
            let (pick, ticks) = (matches!(one.cell, Cell::Pick(_)), matches!(one.cell, Cell::Ticks));
            match (guided, pick) {
                (true, true) => b.label(here, one.name.get(), col),
                (true, false) => b.field(here, one.name.get(), col, (val, sty), if filling { "" } else { guide::cue(say::FILL_KEYS) }),
                _ => b.row(here, (one.name.get(), theme::TEXT.with(if here { BOLD } else { 0 })), col, ""),
            }
            if let Cell::Fixed = one.cell {
                mouse::none();
            }
            if pick {
                let (arrow, now) = (Sty::of(if here { Role::Accent } else { Role::Faint }), if one.val.is_empty() && !one.other.is_empty() { &one.other } else { label(&one.val) });
                b.put(2 + col, "‹", arrow);
                b.put(4 + col, now, theme::TEXT);
                b.put(5 + col + text::width(now), "›", arrow);
            } else if ticks {
                // 没有自己写的，照资料里的，暗色。
                let mut x = 2 + col;
                for (k, (on, name)) in one.ticks().into_iter().zip([say::IN_TEXT, say::IN_IMAGE]).enumerate() {
                    let (shown, stay) = ([if on { "[*] " } else { "[ ] " }, name.get()].concat(), here && k == self.pick);
                    b.put(x, &shown, if one.val.is_empty() { theme::DIM } else { theme::TEXT }.with(if stay { UNDER } else { 0 }));
                    let end = x + text::width(&shown);
                    // 另一格点得到：走过去，再勾上、去掉。
                    if here && !stay {
                        other = Some((b.rows.len() - 1, x..end));
                    }
                    x = end + 2;
                }
            } else if !guided {
                b.put(2 + col, val, sty);
            }
            // 模型的资料是哪来的。
            if self.model.is_some() && !one.key.is_empty() && !filling && (ticks || one.known || !one.val.is_empty()) {
                let (from, sty) = match one.val.is_empty() {
                    false => (say::CUSTOM, Sty::of(Role::Warn)),
                    true if one.known => (say::CATALOG, theme::DIM),
                    true => (say::UNKNOWN, theme::DIM),
                };
                b.tail(from.get(), sty);
            }
            if guided {
                b.rows.push(Line::new());
            }
        }
        // 记在几行后面：鼠标照先后数行。
        if let Some((y, x)) = other {
            mouse::button(y, x, Key::Right, 1);
        }
        for (i, &name) in self.acts.iter().enumerate() {
            if i > 0 {
                b.rows.push(Line::new());
            }
            b.action(self.at == self.fields.len() + i, name);
        }
        b.rows.push(Line::new());
        if self.plain {
            say::PLAIN_KEY.get().lines().for_each(|l| b.para(2, l, Sty::of(Role::Warn)));
            b.rows.push(Line::new());
        }
        if !self.wrong.is_empty() {
            b.para(2, &self.wrong, theme::ERROR);
            b.rows.push(Line::new());
        }
        if self.acts.is_empty() {
            let from = b.rows.len();
            b.para(2, say::BUTTONS.get(), theme::TEXT);
            for (y, l) in b.rows.iter_mut().enumerate().skip(from) {
                for (key, press) in [(" s ]", Key::Char('s')), (" Esc ]", Key::Esc)] {
                    if let Some(at) = l.text.find(key) {
                        let from = text::width(&l.text[..l.text[..at].rfind('[').unwrap_or(0)]);
                        mouse::button(y, from..text::width(&l.text[..at + key.len()]), press, 1);
                        let mut dim = Line::new();
                        dim.push(&key[1..key.len() - 2], theme::DIM);
                        lay(l, text::width(&l.text[..=at]), &dim);
                    }
                }
            }
        } else {
            b.rows.pop();
        }
        cursor
    }

    /// 填得对不对；不对的说哪里不对，停到那一行。
    #[lean]
    pub fn check(&mut self, p: &Page) -> bool {
        let ascii = |s: &str| s.bytes().all(|b| b.is_ascii_graphic());
        let mut wrong = String::new();
        let bad = (0..self.fields.len()).filter(|&i| self.has(i)).find(|&i| {
            let v = self.fields[i].val.as_str();
            let said = match (&self.model, i) {
                (Some(_), 0) if v.is_empty() => say::NEED_MODEL,
                (Some(_), 0) if self.fresh && p.list.lines().any(|l| model(l) == v) => say::TAKEN_MODEL,
                (Some(_), 2 | 3) if !v.is_empty() && table::value(TOKENS, v).is_err() => {
                    tx::BAD_NUM.put(&[N(0), N(100_000_000)], &mut wrong);
                    return true;
                }
                (Some(_), 5) if !v.is_empty() && fmt::micro(v).is_none_or(|n| n > HOTTEST) => say::BAD_TEMPERATURE,
                (None, 0) if self.fresh && !(v.len() <= 32 && v.starts_with(|c: char| c.is_ascii_lowercase()) && v.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b"-_".contains(&b))) => say::BAD_ID,
                // 引导里自己填的，不能叫列表里那几家的编号：以后选那一家填的密钥，会送到这里填的地址。
                (None, 0) if self.fresh && if self.acts.is_empty() { has(&p.ids, v) } else { !guide::own(v) } => say::TAKEN,
                (None, URL) if v.contains(HOLE) => say::FILL_URL,
                (None, URL) if v.is_empty() && self.place => say::NEED_ADDRESS,
                (None, URL) if !v.is_empty() && !(ascii(v) && ["http://", "https://"].iter().any(|h| v.len() > h.len() && v.starts_with(h))) => say::BAD_URL,
                (None, KEY) if v.is_empty() && self.fields[AUTH].val == "secret" && (self.fresh || self.fields[AUTH].val != self.fields[AUTH].was || self.shared && self.fields[URL].val != self.fields[URL].was) => say::NEED_KEY,
                (None, KEY) if !ascii(v) || edit::quote(v).is_none() => say::BAD_SECRET,
                (None, ENV) if !variable(v) => say::BAD_ENV,
                // 没有密钥的，总要写着地址，不然什么都没有写下。
                (None, AUTH) if v == "none" && self.fields[2].val.is_empty() => say::NEED_ADDRESS,
                _ if edit::quote(v).is_none() => say::BAD_QUOTES,
                _ => return false,
            };
            said.put(&[S(v)], &mut wrong);
            true
        });
        self.wrong = wrong.trim_start().into();
        self.at = bad.unwrap_or(self.at);
        bad.is_none()
    }

    /// 改过的几项写进 `text`。`secret` 是密钥存成的名字。
    #[lean]
    fn write(&self, text: &str, head: &str, secret: &str) -> String {
        let (mut text, at) = (String::from(text), |key: &str| [head, ".", key].concat());
        let quoted = |v: &str| if v.is_empty() { String::new() } else { edit::quote(v).unwrap_or_default() };
        for f in self.fields.iter().filter(|f| !f.key.is_empty() && f.val != f.was) {
            // 数和列表照原样写。
            let val = if matches!(f.key, "window" | "max_output" | "inputs" | "temperature") { f.val.clone() } else { quoted(&f.val) };
            text = edit::set(&text, &at(f.key), &val);
        }
        if self.model.is_some() {
            return if self.fresh { edit::set(&text, &at("added"), "true") } else { text };
        }
        if !self.twin.is_empty() {
            text = edit::set(&text, &at("catalog"), &quoted(&self.twin));
        }
        let auth = &self.fields[AUTH];
        let (kind, name) = if auth.val == "env" { ("env", self.fields[ENV].val.as_str()) } else { ("secret", secret) };
        if auth.val != auth.was || auth.val != "none" && written(&text, head, &["key.", kind].concat()) != name {
            text = edit::remove(&text, &at("key"));
            if auth.val != "none" {
                text = edit::set(&text, &at("key"), &["{ ", kind, " = ", &quoted(name), " }"].concat());
            }
        }
        text
    }
}

impl App {
    /// 打开三栏，停在第 `col` 栏。给 `picking` 这一项挑模型的，停在它现在填着的那一个上；不是来挑的，停在上次离开时的那一个、默认的那一个上。
    #[lean]
    pub fn open_providers(&mut self, picking: Option<&'static Item>, col: usize) {
        let mut p = self.seen.take_if(|_| picking.is_none()).unwrap_or_default();
        let now = match picking {
            Some(i) => i.model(self.from(i)),
            None if p.ids.is_empty() => MODELS[0].model(self.from(&MODELS[0])),
            None => [p.id(), "/", model(p.row())].concat(),
        };
        (p.picking, p.col, p.wide) = (picking, col, self.guide.is_none());
        let (id, name) = table::split(&now, '/').unwrap_or_default();
        p.read(&self.conf, id, name);
        self.prov = Some(p);
    }

    #[lean]
    pub fn provider_key(&mut self, k: Key, m: u8) {
        let Some(mut p) = self.prov.take() else { return };
        if p.typing {
            match k {
                // 单独的字母在这里是打字。
                Key::Up | Key::Down => p.go(&self.conf, k == Key::Down),
                Key::Char('j' | 'k') if m & CTRL != 0 => p.go(&self.conf, k == Key::Char('j')),
                Key::Enter => p.typing = false,
                Key::Esc => {
                    (p.typing, p.find) = (false, Input::default());
                    p.sift();
                }
                _ => {
                    typed(&mut p.find, k, m, OVER_W);
                    p.sift();
                }
            }
        } else if let Some(over) = p.over.take() {
            p.over = self.over_key(&mut p, over, k, m);
        } else if m & (CTRL | ALT) == 0 {
            if p.picking.is_none() && forth(k) && (p.col == 2 || !matches!(k, Key::Char('l') | Key::Right)) {
                self.said.0.clear();
                self.seen = Some(p);
                return self.turn(VENDOR_SUB + 1, 0);
            }
            if !self.list_key(&mut p, k) {
                // 挑好了回到子页的，正在测试的接着测。
                return if p.picking.is_none() { self.stop() };
            }
        }
        self.prov = Some(p);
    }

    /// 鼠标要到别处去了，交回去不去得了：按下的（`press`），搜的字、填着的一行先收下；只是经过的，正在填就不去。点的就是正在填的那一行
    /// （`there`），接着填。
    #[lean]
    pub fn leave(&mut self, there: bool, press: bool) -> bool {
        let Some(p) = &mut self.prov else { return true };
        let f = match &mut p.over {
            Some(Over::Form(f)) => f,
            Some(Over::More(m)) => {
                m.typing &= !press || m.live();
                return true;
            }
            _ => {
                p.typing &= !press;
                return true;
            }
        };
        let Some(i) = f.edit.take_if(|_| press && !there) else { return f.edit.is_none() };
        f.took(i.text());
        // 同按下 Enter：晚到的剪贴板不能落在别的一行里。
        if !self.testing() {
            self.stop();
        }
        true
    }

    /// 停在要勾选的一行上。
    #[cold]
    pub fn ticking(&self) -> bool {
        matches!(&self.prov, Some(Page { over: Some(Over::Form(f)), .. }) if matches!(f.fields.get(f.at), Some(Field { cell: Cell::Ticks, .. })))
    }

    /// 三栏里按下一个键；离开这一页的交回 false。
    #[lean]
    fn list_key(&mut self, p: &mut Page, k: Key) -> bool {
        self.said.0.clear();
        let some = p.len(p.col) > 0 && !p.ids.is_empty();
        match k {
            Key::Esc | Key::Char('q') if self.job.is_some() => self.stop(),
            Key::Esc | Key::Char('q') if !p.find.is_empty() => {
                p.find = Input::default();
                p.sift();
            }
            Key::Esc | Key::Char('q') => return false,
            Key::Char('h') | Key::Left if p.col == 0 => return false,
            Key::Char('h') | Key::Left => p.col = if p.orgs.is_empty() { 0 } else { p.col - 1 },
            Key::Char('l') | Key::Right => p.right(),
            Key::Char('j') | Key::Down => p.go(&self.conf, true),
            Key::Char('k') | Key::Up => p.go(&self.conf, false),
            // 再搜一次从头打，照旧版。
            Key::Char('/') => {
                (p.typing, p.col, p.find) = (true, 2, Input::default());
                p.sift();
            }
            Key::Enter if some && p.col == 2 && let Some(i) = p.picking => {
                let new = [p.id(), "/", model(p.row())].concat();
                if let Some(val) = edit::quote(&new).filter(|_| new != i.model(self.from(i))) {
                    self.save(i, &val);
                }
                return false;
            }
            Key::Enter if p.picking.is_some() || p.col == 1 => p.right(),
            Key::Char('r') if !p.ids.is_empty() => self.test(p.id(), ""),
            // 一家都没有的，没有什么可挑：在这里就能添加，取到了接着挑。
            _ if p.picking.is_some() && (k != Key::Char('a') || !p.ids.is_empty()) => {}
            Key::Char('a') => p.over = Some(Over::Vendors(0)),
            Key::Char('n') if !p.ids.is_empty() => p.over = Some(Over::Form(p.model(&self.conf, true))),
            Key::Enter if some => p.over = Some(Over::Form(if p.col == 0 { p.opened(&self.conf, p.id(), false) } else { p.model(&self.conf, false) })),
            Key::Char('d') if some && p.col == 0 && p.foreign() => self.said = (say::NOT_HERE.get().into(), false),
            Key::Char('d') if some && (p.col == 0 || p.col == 2 && p.mine() && written_here(&self.conf, p.id(), model(p.row()))) => {
                let (mut users, text, at) = (String::new(), self.conf.file("config.toml").unwrap_or_default(), p.aim());
                if !stays(&self.conf, &edit::remove(&text, &prefix(at.0, at.1).unwrap_or_default()), at) {
                    self::users(&text, at, &mut |i| name_too(&mut users, i));
                }
                p.over = Some(Over::Drop(false, p.col == 0 && stored(&self.conf, p.id()).is_some(), users));
            }
            Key::Char('d') if some && p.col == 2 => self.said = (say::NOT_OWN.get().into(), false),
            _ => {}
        }
        true
    }

    #[lean]
    pub fn over_key(&mut self, p: &mut Page, over: Over, k: Key, m: u8) -> Option<Over> {
        let (down, up) = (matches!(k, Key::Char('j') | Key::Down), matches!(k, Key::Char('k') | Key::Up));
        let mut f = match over {
            Over::Form(f) => f,
            Over::More(more) => return self.more_key(p, more, k, m),
            _ if m & (CTRL | ALT) != 0 => return Some(over),
            _ if matches!(k, Key::Esc | Key::Char('q')) => return None,
            Over::Vendors(at) if k == Key::Enter => {
                let id = table::nth(VENDORS, '\n', at);
                if at == VENDORS.lines().count() {
                    return Some(self.more());
                }
                let old = p.ids.iter().position(|x| x.0 == id);
                if let Some(old) = old.filter(|&old| old != p.at[0]) {
                    p.at[0] = old;
                    p.look(&self.conf);
                }
                return Some(Over::Form(p.opened(&self.conf, id, old.is_none())));
            }
            Over::Vendors(at) => {
                let ids = if self.guide.is_some() { guide::LISTED } else { VENDORS };
                return Some(Over::Vendors(if down || up { Self::step(at, down, ids.lines().count() + 2) } else { at }));
            }
            Over::Drop(yes, ..) if k == Key::Enter => {
                if yes {
                    self.drop_it(p);
                }
                return None;
            }
            Over::Drop(yes, kept, users) => return Some(Over::Drop(choice(yes, k), kept, users)),
        };
        let paste = m & (CTRL | ALT) != 0 && k == Key::Char('v');
        if paste && f.fill() {
            self.run(sys::SH, &[c"-c", c"{ wl-paste -n || xclip -o -selection clipboard || xsel -ob || pbpaste; } 2>&-"], Work::Paste, "");
        } else if let Some(mut i) = f.edit.take() {
            f.wrong.clear();
            // 离开这一行就不等剪贴板了：晚到的会落在别的一行里，密钥就露在屏幕上。
            if matches!(k, Key::Esc | Key::Enter) && !self.testing() {
                self.stop();
            }
            match k {
                Key::Esc => {}
                Key::Enter => {
                    let key = f.at == KEY;
                    f.took(i.text());
                    // 从目录里选的，填好地址接着填密钥。
                    if f.place && f.fresh && f.at == URL && f.acts.is_empty() {
                        f.at = KEY;
                        f.fill();
                        return Some(Over::Form(f));
                    }
                    // 认识的一家填好密钥就行了。
                    if f.fresh && key && f.wrong.is_empty() && f.acts.is_empty() && f.model.is_none() && !f.id.is_empty() {
                        return if self.keep_form(p, &mut f) { None } else { Some(Over::Form(f)) };
                    }
                }
                _ => {
                    typed(&mut i, k, m, OVER_W);
                    // 密钥看不见光标在哪个字上，总在末尾。
                    if let Cell::Key = f.fields[f.at].cell {
                        let all = String::from(i.text());
                        i.replace(&all);
                    }
                    f.edit = Some(i);
                }
            }
        } else if m & (CTRL | ALT) == 0 {
            match k {
                Key::Esc | Key::Char('q') => return None,
                Key::Char('s') if f.acts.is_empty() => return if self.keep_form(p, &mut f) { None } else { Some(Over::Form(f)) },
                Key::Char('h') | Key::Left => f.turn(false),
                Key::Char('l') | Key::Right => f.turn(true),
                Key::Char(' ') => f.tick(),
                Key::Enter if !f.fill() => f.tick(),
                Key::Enter => {}
                _ if down || up || k == Key::Tab => f.step(!up),
                _ => {}
            }
        }
        Some(Over::Form(f))
    }

    /// 打开「更多供应商…」，去取名单。
    #[lean]
    pub fn more(&mut self) -> Over {
        let mut m = More { guide: self.guide.is_some(), ..More::default() };
        m.typing = m.live();
        self.look_up(&mut m, Work::List, "");
        Over::More(m)
    }

    /// 叫旁边的 `mi` 去看目录：取名单，或者看 `one` 这一家（名单里的一行）。
    #[lean]
    fn look_up(&mut self, m: &mut More, work: Work, one: &str) {
        self.said.0.clear();
        let id = CString::new(table::nth(one, '\t', 1)).unwrap_or_default();
        self.beside(&[c"--vendors", &id], work, one);
        m.said = (core::mem::take(&mut self.said.0), self.job.is_some());
        if m.said.1 {
            (if work == Work::List { say::GETTING_LIST } else { say::GETTING_ONE }).put(&[S(table::nth(one, '\t', 0))], &mut m.said.0);
        }
    }

    /// 「更多供应商…」里按下一个键；关掉的交回 `None`。
    #[lean]
    fn more_key(&mut self, p: &mut Page, mut m: More, k: Key, mods: u8) -> Option<Over> {
        let ctrl = mods & CTRL != 0;
        let (down, up) = (k == Key::Down || k == Key::Char('j') && (ctrl || !m.typing), k == Key::Up || k == Key::Char('k') && (ctrl || !m.typing));
        // 正在看选中的一家，只能停下。
        if self.job.as_ref().is_some_and(|j| j.work == Work::Look) {
            if k == Key::Esc {
                self.stop();
                m.said.0.clear();
            }
            return Some(Over::More(m));
        }
        match k {
            _ if down || up => (m.at, m.stay) = (Self::step(m.at, down, m.len().max(1)), !m.guide),
            Key::Enter if m.typing && !m.live() => m.typing = false,
            Key::Esc if m.typing && !m.live() || !m.typing && !m.find.is_empty() => m.search(false),
            Key::Esc => {
                self.stop();
                return None;
            }
            Key::Enter => {
                let one = String::from(m.one());
                let id = table::nth(&one, '\t', 1);
                if one.is_empty() {
                    if m.guide {
                        return Some(Over::More(m));
                    }
                    self.stop();
                    return Some(Over::Form(p.provider(&self.conf, "", true)));
                }
                // 引导里上次就填过它的，接着填。
                if m.guide && let Some(old) = p.ids.iter().find(|x| twin(&self.conf, &x.0) == id) {
                    return Some(Over::Form(p.guided(&self.conf, &old.0)));
                }
                if table::index(if m.guide { guide::LISTED } else { VENDORS }, b'\n', id).is_some() {
                    return Some(Over::Form(if m.guide { p.guided(&self.conf, id) } else { p.from_catalog(&self.conf, &one, "", false) }));
                }
                self.look_up(&mut m, Work::Look, &one);
            }
            _ if m.typing => {
                typed(&mut m.find, k, mods, OVER_W);
                m.sift();
            }
            Key::Char('/') => m.search(true),
            _ => {}
        }
        Some(Over::More(m))
    }

    /// 存下表单（见 [`put_form`]）。存不下、填得不对的留着。连得上连不上的几样改过了，接着测试一次：新加的一家，它的模型就是这时候取的。
    #[lean]
    pub fn keep_form(&mut self, p: &mut Page, f: &mut Form) -> bool {
        if !f.check(p) {
            return false;
        }
        let first = f.fields[0].val.clone();
        let (id, name) = if f.model.is_some() { (f.id.as_str(), Some(first.as_str())) } else { (first.as_str(), None) };
        let changed = |i: usize| f.has(i) && f.fields[i].val != f.fields[i].was;
        let (file, wrote) = put_form(&self.conf, f, (id, name), self.guide.as_ref().map(|g| &g.real));
        let test = self.guide.is_none() && f.model.is_none() && (f.fresh || (2..f.fields.len()).any(changed));
        let any = f.fresh || (0..f.fields.len()).any(changed);
        let why = wrote.as_ref().err().map(cause);
        if !self.wrote(wrote) {
            self.said.0.clear();
            say::NOT_SAVED_TO.put(&[S(file), S(&why.unwrap_or_default())], &mut f.wrong);
            return false;
        }
        if !any {
            self.said.0.clear();
        }
        p.read(&self.conf, id, name.unwrap_or(""));
        if test {
            self.test(id, "");
        }
        true
    }

    /// 删掉停着的这一家，或者这个模型，见 [`drop_from`]。
    #[lean]
    fn drop_it(&mut self, p: &mut Page) {
        // 正在测试的会把它的模型又存下来。
        self.stop();
        let mut cleared = Vec::new();
        let wrote = drop_from(&self.conf, p.aim(), &mut cleared);
        let id = String::from(p.id());
        if self.wrote(wrote) {
            let mut names = String::new();
            cleared.iter().for_each(|i| name_too(&mut names, i));
            self.said.0.clear();
            let done = if names.is_empty() { say::DROPPED } else { say::DROPPED_TOO };
            done.put(&[S(&names)], &mut self.said.0);
            if p.col == 0 {
                let _ = std::fs::remove_file(self.conf.models(&id, ".tsv"));
            }
        }
        p.read(&self.conf, &id, "");
    }

    /// 起一个程序，它说的话由 [`App::job_step`] 收；原来那个不要了。
    #[lean]
    pub fn run(&mut self, prog: &CStr, args: &[&CStr], work: Work, id: &str) {
        self.stop();
        // 引导里填的还在草稿目录。
        let (pin, home) = (self.conf.pin(), self.guide.as_ref().and_then(|g| g.home(&self.conf.cache)));
        // 引导里测试的是表单里填的那一个：选过默认模型、或者带着 `--model` 的时候，临时的密钥算这一家的，人为别家设的就发到这里来了。
        let keep = |name: &[u8]| self.guide.is_none() || name != own!("KEY").as_bytes() && name != own!("URL").as_bytes();
        match sys::spawn_piped(prog, args, &keep, &[&pin, home.as_deref().unwrap_or(&pin)], c".") {
            Ok((child, pipe)) => {
                self.lp.set(sys::raw(&pipe), T_JOB, ev::READ);
                self.job = Some(Job { work, id: id.into(), child, pipe, said: Vec::new() });
            }
            Err(e) => self.said = (words::os(&fsx::strerror(e)).into(), false),
        }
    }

    #[cold]
    pub fn stop(&mut self) {
        self.lp.timer_del(T_SPIN);
        if let Some(j) = self.job.take() {
            self.lp.del(sys::raw(&j.pipe));
        }
    }

    /// 测试 `id` 这一家：取一次它的模型，用的是主程序的那一段，存进同一份缓存。给了 `name` 的（引导里没有列表的一家）用这个模型说一句：
    /// 要花一点钱，人按了才做。
    #[lean]
    pub fn test(&mut self, id: &str, name: &str) {
        let Ok(whom) = CString::new([id, if name.is_empty() { "" } else { "/" }, name].concat()) else { return };
        let args: [&CStr; 6] = [c"ask", c"--bare", c"--ephemeral", c"Hi", if name.is_empty() { c"--models" } else { c"--model" }, &whom];
        self.beside(&args[if name.is_empty() { 4 } else { 0 }..], Work::Test, id);
        self.spin();
    }

    /// 起旁边的 `mi`；没有它的说一声。
    #[lean]
    fn beside(&mut self, args: &[&CStr], work: Work, id: &str) {
        // 单元测试里当作没有：测试程序旁边可能正好放着一份，起了它就会真的上网。
        let main = Some(env::sibling(own!())).filter(|f| !cfg!(test) && f.is_file());
        match main.and_then(|f| CString::new(f.into_os_string().into_encoded_bytes()).ok()) {
            Some(main) => self.run(&main, args, work, id),
            None => {
                self.stop();
                self.said = (say::NO_PROGRAM.get().into(), false);
            }
        }
    }

    /// 正在测试的，过一会儿再画一帧。
    pub fn spin(&mut self) {
        if self.testing() {
            self.lp.timer(opt::TICK_MS.get() as u64, T_SPIN);
        }
    }

    pub fn testing(&self) -> bool {
        self.job.as_ref().is_some_and(|j| j.work == Work::Test)
    }

    /// 旁边那个程序说了话，或者结束了。
    #[lean]
    pub fn job_step(&mut self) {
        let Some(j) = &mut self.job else { return };
        let (done, fd, mut buf) = (j.child.try_wait(), sys::raw(&j.pipe), [0; 4096]);
        // 一根管道里至多有这么多次。
        for _ in 0..16 {
            match sys::read(fd, &mut buf) {
                n if n > 0 => fmt::keep(&mut j.said, &buf[..n as usize], MOST),
                0 => {
                    self.lp.del(fd);
                    break;
                }
                _ => break,
            }
        }
        let Some(done) = done else { return };
        let (work, id, said) = (j.work, core::mem::take(&mut j.id), String::from_utf8_lossy(&core::mem::take(&mut j.said)).into_owned());
        self.stop();
        if work == Work::Rows {
            return self.rows_came(Some(&*said).filter(#[cold] |_| done.success()));
        }
        // 换到了别的子页的，没有三栏要改，取到了几个照样说。
        let mut p = self.prov.take();
        let ok = done.code() == Some(0);
        // 它自己的列表没有取到，目录里的资料还是存下了。
        let kept = ok || done.code() == Some(NO_OWN_LIST);
        if matches!(work, Work::List | Work::Look) {
            if let Some(p) = &mut p
                && let Some(Over::More(mut m)) = p.over.take_if(|o| matches!(o, Over::More(_)))
            {
                let (list, name) = (work == Work::List, table::nth(&id, '\t', 0));
                m.said = (String::new(), false);
                match done.code() {
                    Some(0) if list => {
                        m.fill(&said);
                    }
                    Some(0) => {}
                    Some(OFF) => m.said.0.push_str(say::NO_CATALOG.get()),
                    Some(UNFIT) => say::UNFIT_VENDOR.put(&[S(name)], &mut m.said.0),
                    _ => {
                        (if list { say::NOT_LISTED } else { say::NOT_LOOKED }).put(&[S(name)], &mut m.said.0);
                        let why = said.trim();
                        m.said.0.push_str(text::one_line(why.strip_prefix(concat!(own!(), ": ")).unwrap_or(why), &mut String::new()));
                    }
                }
                p.over = Some(if ok && !list { Over::Form(p.from_catalog(&self.conf, &id, &said, m.guide)) } else { Over::More(m) });
            }
        } else if work == Work::Paste {
            match &mut p {
                Some(p) if ok && !said.trim().is_empty() => p.paste(&said),
                Some(Page { over: Some(Over::Form(f)), .. }) => f.wrong = say::NO_CLIPBOARD.get().into(),
                _ => {}
            }
        } else {
            // 能换到别的子页去，写明是哪一家的；引导里只有这一家。
            let from = if self.guide.is_some() { String::new() } else { called(&self.conf.whole(), &id) };
            // 已经换到别家的，等换回来再读。
            if let Some(p) = p.as_mut().filter(|p| kept && p.id() == id) {
                let name = String::from(model(p.row()));
                p.read(&self.conf, &id, &name);
            }
            self.check();
            self.said = (reported(&self.conf, &id, ok, &said, &from), ok);
            if self.guide.is_some()
                && let Some(p) = &mut p
            {
                self.tested(p, ok);
                // 已经走到下一步。
                if self.page.is_some() {
                    return;
                }
            }
        }
        self.prov = p;
    }
}

/// 测试过 `id` 这一家，怎么说：`said` 是 `--models` 说的，`from` 是这一家的名字，空的不写。
#[lean]
fn reported(c: &Conf, id: &str, ok: bool, said: &str, from: &str) -> String {
    let mut out = String::new();
    if ok {
        let all = std::fs::read_to_string(c.models(id, ".tsv")).map_or(0, |s| s.lines().filter(|l| !models::unlisted(l)).count());
        if from.is_empty() {
            say::FETCHED.num(all as u64, &mut out);
        } else {
            fmt::put(&mut out, &["✓ ", from]);
            say::REACHED.num(all as u64, &mut out);
        }
    } else {
        let why = said.trim();
        let mut why = why.strip_prefix(concat!(own!(), ": ")).unwrap_or(why);
        if !from.is_empty() {
            say::NOT_FETCHED.put(&[S(from)], &mut out);
            why = why.strip_prefix(tx::NO_MODELS.get()).unwrap_or(why);
        }
        // 连不上的，前面不用再说一遍没有取到列表。
        let why = why.strip_prefix(tx::NO_MODELS.get()).filter(|w| ["cannot connect to the provider: ", models::AWAY, "cannot resolve "].iter().any(|e| w.starts_with(&words::told(e)))).unwrap_or(why);
        out.push_str(text::one_line(why, &mut String::new()));
    }
    out
}

/// 几项的名字写成一串。
#[cold]
fn name_too(all: &mut String, i: &Item) {
    fmt::put(all, &[if all.is_empty() { "" } else { say::AND.get() }, i.name.get()]);
}

impl Page {
    /// 粘贴：在搜的、在填的收下。
    #[lean]
    pub fn paste(&mut self, s: &str) {
        if self.typing {
            self.find.paste(squeeze(s, ""));
            self.sift();
        } else {
            match &mut self.over {
                Some(Over::Form(f)) => f.paste(s),
                // 没有在搜的，当作按了 `/`，照旧版。
                Some(Over::More(m)) => {
                    if !m.typing {
                        m.search(true);
                    }
                    m.find.paste(squeeze(s, " "));
                    m.sift();
                }
                _ => {}
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 两种语言里都是一家一个名字，先后对得上；不认识的写编号。
    #[test]
    fn every_vendor_has_a_name() {
        for l in ["zh", "en"] {
            opt::LANGUAGE.set(tx::language(l).unwrap());
            assert_eq!(VENDORS.lines().count(), NAMES.lines().count() + say::VENDORS.get().lines().count(), "{l}");
            assert_eq!(["openrouter", "opendesign", "meta", "没有的"].map(vendor), ["OpenRouter", "OpenDesign", "Meta", "没有的"], "{l}");
            assert!(vendor("moonshotai").starts_with("Moonshot ") && vendor("commandcode") == "Command Code", "{l}");
            assert_eq!(["opencode-go", "deepseek", "meta", "我的😀"].map(vendor), ["OpenCode Go", "DeepSeek", "Meta", "我的😀"]);
        }
    }

    /// 停着的模型的资料：不知道的不写，放不下的从后面去掉；两样价格都是 0 的、只有一档的不写。
    #[test]
    fn what_is_known_of_a_model_fits_in_a_line() {
        let _back = table::Back;
        opt::LANGUAGE.set(tx::language("zh").unwrap());
        opt::ICON_SEPARATOR.set(0);
        let row = "甲/一😀\tanthropic\t\t1000000\t64000\ti\toff low medium max \t0 0 3000000 15000000 300000 3750000;200000 0 6000000 22500000";
        let whole = "上下文 1M · 支持图片 · 输入 $3，输出 $15 · 强度 low 到 max";
        for (row, w, want) in [
            (row, 60, whole),
            (row, text::width(whole), whole),
            (row, text::width(whole) - 1, "上下文 1M · 支持图片 · 输入 $3，输出 $15"),
            (row, 19, "上下文 1M"),
            (row, 8, ""),
            ("只有名字😀", 60, ""),
            ("乙\topenai-chat\t\t\t\t\t", 60, "不支持图片"),
            // 不知道看不看得了的（`u`），和整份目录也没有取到的。
            ("戊😀\t\t\t0\t0\tu\t?", 60, ""),
            ("己\t\t\t0\t0\tu?\t?", 60, ""),
            ("庚\topenai-chat\t\t128000\t0\tu?\t?", 60, "上下文 128k"),
            ("丙\topenai-chat\t\t262144\t\t\thigh \t0 0 37500 1250000  ", 60, "上下文 262.1k · 不支持图片 · 输入 $0.0375，输出 $1.25"),
            ("丁\topenai-chat\t\t128000\t\tir\toff \t0 0 0 0  ", 60, "上下文 128k · 支持图片"),
        ] {
            let p = Page { list: [row, "\n下一个\topenai-chat\t\t5\t\t\t\t0 0 1 1  \n"].concat(), rows: vec![0], ..Page::default() };
            assert_eq!(p.facts(w), want, "{row} {w}");
        }
        opt::LANGUAGE.set(tx::language("en").unwrap());
        let p = Page { list: row.into(), rows: vec![0], ..Page::default() };
        assert_eq!(p.facts(60), "1M context · images · $3 in, $15 out · effort low to max");
        assert_eq!(Page::default().facts(60), "");
    }

    /// 请求头的列表写坏了，里面的一段不当成一家供应商：它可能是密钥，列出来就露在画面上。
    #[test]
    fn a_line_of_a_broken_list_is_not_a_provider() {
        let dir = fsx::test_dir("prov-broken-list");
        for bad in ["  X-Token: sk-甲😀=,\n", "  \"X-Token: sk-甲😀\" = 1,\n", "sk-甲😀 = 1\n"] {
            let text = ["[providers]\na.base_url = \"http://h/v1\"\na.headers = [\n", bad, "]\nb.name = \"乙\"\n"].concat();
            std::fs::write(dir.join("config.toml"), &text).unwrap();
            let mut p = Page::default();
            p.read(&Conf::at(&dir), "b", "");
            let ids: Vec<_> = p.ids.iter().map(|x| (&*x.0, &*x.1)).collect();
            assert_eq!(ids, [("a", "a"), ("b", "乙")], "{text}");
            assert_eq!(p.id(), "b");
        }
    }

    /// 密钥那一行写明别家也用着它：在这里换掉，那一家的也跟着换。自己的请求头里用着的不算。
    #[test]
    fn a_key_used_by_another_provider_says_so() {
        let dir = fsx::test_dir("prov-shared");
        std::fs::write(dir.join("secrets.toml"), "a = \"密钥甲\"\nb = \"乙\"\nc = \"丙\"\n").unwrap();
        std::fs::write(
            dir.join("config.toml"),
            "[providers.one]\nkey = { secret = \"a\" }\n[providers.\"二😀\"]\nkey = { secret = \"a\" }\n[providers.\"three\"]\nkey.secret = \"b\"\nheaders = [\"X-Key: {secret:b}\", \"Y: {secret:c}\"]\n[providers.four]\nkey = { secret = \"c\" }\n[providers.three-more]\nkey = { secret = \"none\" }\n",
        )
        .unwrap();
        let c = Conf::at(&dir);
        let said = |id: &str| {
            let mut p = Page::default();
            p.read(&c, id, "");
            p.provider(&c, id, false).fields[KEY].other.clone()
        };
        for (id, want) in [("one", say::SHARED), ("二😀", say::SHARED), ("three", say::KEPT), ("four", say::SHARED), ("three-more", say::EMPTY)] {
            assert_eq!(said(id), want.get(), "{id}");
        }
    }

    /// 从目录里选的一家：编号照目录的，换掉不能用的字；已经有了的接上数字，名称也接上。写着它是目录里的哪一家；地址里要换掉一段的，先填地址，
    /// 接口也定下来；没有换掉的不收。
    #[test]
    fn a_provider_from_the_catalog_knows_where_it_is() {
        let dir = fsx::test_dir("prov-catalog");
        std::fs::write(dir.join("config.toml"), "[providers.deepseek]\nkey = { secret = \"a\" }\n[providers.xai]\nname = \"我的😀\"\n[providers.xai-2]\nname = \"x\"\n").unwrap();
        let c = Conf::at(&dir);
        let mut p = Page::default();
        p.read(&c, "", "");
        let own = "openai-chat\thttps://api.example/v1";
        for (one, way, guide, id, name, other) in [
            ("DeepSeek\tdeepseek\t", "", false, "deepseek-2", "DeepSeek 2", "https://api.deepseek.com"),
            ("xAI\txai\t", own, false, "xai-3", "xAI 3", "https://api.example/v1"),
            ("xAI\txai\t", own, true, "xai", "xAI", "https://api.example/v1"),
            ("302.AI\t302ai\t", own, false, "p-302ai", "302.AI", "https://api.example/v1"),
            ("Wafer\tWafer.ai\t", own, false, "wafer-ai", "Wafer", "https://api.example/v1"),
            ("Zhipu\tzhipuai\t", "", false, "zhipuai", "", ""),
        ] {
            let mut f = p.from_catalog(&c, one, way, guide);
            let val = |f: &Form, i: usize| f.fields[i].val.clone();
            assert_eq!((val(&f, 0).as_str(), val(&f, 1).as_str(), f.at, f.place), (id, name, KEY, false), "{one}");
            assert!(other.is_empty() || f.fields[URL].other == other, "{one}：{}", f.fields[URL].other);
            f.fields[KEY].val = "k".into();
            assert!(f.check(&p), "{one}：{}", f.wrong);
            let head = prefix(id, None).unwrap();
            let text = f.write("", &head, "s");
            let twin = if name.is_empty() { String::new() } else { ["catalog = \"", table::nth(one, '\t', 1), "\"\n"].concat() };
            assert_eq!(text.contains(&twin), true, "{text}");
            assert!(text.contains("catalog") != name.is_empty() && !text.contains("base_url") && !text.contains("driver"), "{text}");
        }
        // 很长的截短，还存得下。
        let mut f = p.from_catalog(&c, &["Long\t", &"long-".repeat(20), "\t"].concat(), own, false);
        f.fields[KEY].val = "k".into();
        assert!(f.check(&p) && f.fields[0].val == "long-".repeat(5) + "long", "{} {}", f.fields[0].val, f.wrong);
        for (way, url, api) in [("anthropic\thttps://${NAME}.example/v1", "https://${NAME}.example/v1", "anthropic"), ("openai-chat\t", "", "openai-chat")] {
            let mut f = p.from_catalog(&c, "Azure\tazure\tK", way, false);
            assert_eq!((f.at, f.edit.as_ref().unwrap().text(), f.fields[API].val.as_str(), f.place), (URL, url, api, true));
            f.edit = None;
            f.fields[KEY].val = "k".into();
            assert!(!f.check(&p) && f.at == URL, "{}", f.wrong);
            f.fields[URL].val = "https://mine.example/v1".into();
            assert!(f.check(&p));
            let text = f.write("", "providers.azure", "s");
            for s in ["base_url = \"https://mine.example/v1\"", &["driver = \"", api, "\""].concat(), "catalog = \"azure\"", "name = \"Azure\""] {
                assert!(text.contains(s), "{s}\n{text}");
            }
        }
    }

    /// 短的一个字都不露，长的只露最后四个；多字节的字从中间切也不坏。
    #[test]
    fn a_key_shows_only_its_end() {
        for (key, want) in [("", ""), ("123456789012", "••••••••••••"), ("1234567890123", "••••••••••••0123"), ("密钥", "••"), ("一二三四五六七八九十一二三四😀", "••••••••••••二三四😀")] {
            assert_eq!(mask(key), want);
        }
    }

    /// 新填的密钥不换掉 `secrets.toml` 里别的：编号被占了就接上数字，一样的就是它；别家写着这个名字、还没有存密钥的也算占了。写着的那个
    /// 换的是自己的；引导里写着的是草稿，也要看。
    #[test]
    fn a_new_key_takes_a_name_of_its_own() {
        let kept = "relay = \"旧的😀\"\nrelay-2 = 'b'\n空 = \"\"\nempty = \"\"\nmid-2 = \"丙\"\n";
        let mine = "[providers.relay]\nkey = { secret = \"relay\" }\n";
        let others = "[providers.\"别家😀\"]\nkey = { secret = \"mid\" }\n";
        for (text, id, key, guide, want) in [
            ("", "relay", "新的", false, "relay-3"),
            ("", "relay", "新的", true, "relay-3"),
            ("", "relay", "旧的😀", true, "relay"),
            ("", "relay", "b", true, "relay-2"),
            ("", "empty", "新的", false, "empty"),
            ("", "other", "新的", true, "other"),
            ("", "中转", "新的", false, "key"),
            (others, "mid", "新的", false, "mid-3"),
            (others, "mid", "新的", true, "mid-3"),
            (mine, "relay", "新的", false, "relay"),
            (mine, "relay", "新的", true, "relay-3"),
            (mine, "relay", "旧的😀", true, "relay"),
        ] {
            let head = prefix(id, None).unwrap();
            assert_eq!(secret_name(text, &head, id, key, kept, guide), want, "{text} {id} {key} {guide}");
        }
    }

    /// 不开界面也存得下、删得掉：别的行一个字节都不变，密钥不进 `config.toml`；写不成的说是哪个文件，密钥没有存下的，配置也不写。
    #[test]
    fn a_form_is_kept_and_a_provider_dropped_without_a_screen() {
        let dir = fsx::test_dir("prov-kept");
        let was = "# 手写的😀\n[models]\nchat = \"deepseek/甲\"\nlite = \"别家/乙\" # 留着\n\n[providers.\"别家\"]\nbase_url = \"http://b\"\n";
        std::fs::write(dir.join("config.toml"), was).unwrap();
        let read = |name: &str| std::fs::read_to_string(dir.join(name)).unwrap_or_default();
        let c = Conf::at(&dir);
        let mut p = Page::default();
        p.read(&c, "", "");
        let mut f = p.provider(&c, "deepseek", true);
        f.fields[KEY].val = "sk-假的".into();
        assert!(!f.check(&p));
        f.fields[KEY].val = "sk-fake".into();
        assert!(f.check(&p), "{}", f.wrong);
        std::fs::create_dir(dir.join("secrets.toml")).unwrap();
        let (file, wrote) = put_form(&c, &f, ("deepseek", None), None);
        assert!(file == "secrets.toml" && wrote.is_err() && read("config.toml") == was);
        std::fs::remove_dir(dir.join("secrets.toml")).unwrap();
        assert!(put_form(&c, &f, ("deepseek", None), None).1.is_ok());
        assert_eq!((read("config.toml"), read("secrets.toml")), ([was, "\n[providers.deepseek]\nkey = { secret = \"deepseek\" }\n"].concat(), "deepseek = \"sk-fake\"\n".into()));
        let mut gone = Vec::new();
        drop_from(&c, ("deepseek", None), &mut gone).unwrap();
        assert_eq!(gone.iter().map(|i| i.key).collect::<Vec<_>>(), ["models.chat"]);
        assert_eq!((read("config.toml"), read("secrets.toml")), (was.replace("chat = \"deepseek/甲\"\n", ""), "deepseek = \"sk-fake\"\n".into()));
    }

    /// 引导里给密钥取名，看的是正式的 `secrets.toml`：里面有重名的就换一个，草稿里已经写着那个名字也一样。
    #[test]
    fn the_guide_names_a_key_apart_from_the_real_ones() {
        let (real, dir) = (fsx::test_dir("prov-real"), fsx::test_dir("prov-draft"));
        std::fs::write(real.join("secrets.toml"), "deepseek = \"sk-旧的😀\"\n").unwrap();
        for was in ["", "[providers.deepseek]\nkey = { secret = \"deepseek\" }\n"] {
            std::fs::write(dir.join("config.toml"), was).unwrap();
            let c = Conf::at(&dir);
            let mut p = Page::default();
            p.read(&c, "", "");
            let mut f = p.provider(&c, "deepseek", true);
            f.fields[KEY].val = "sk-new".into();
            assert!(put_form(&c, &f, ("deepseek", None), Some(&real)).1.is_ok());
            let name = written(&std::fs::read_to_string(dir.join("config.toml")).unwrap(), "providers.deepseek", "key.secret");
            assert!(!name.is_empty() && name != "deepseek", "{was}{name}");
        }
    }

    /// 输入类型：左右键走到一格上，空格只换停着的那一格，停着的有下划线。和资料一样、一格都不勾的就不写了，照资料。资料里没有的图片照发，所以都勾着。
    #[test]
    fn the_inputs_are_ticked_one_by_one() {
        let all = [
            (TEXT, "", "l ", &[IMAGE, "", IMAGE]),
            (IMAGE, "", "l ", &[TEXT, "", TEXT]),
            (IMAGE, IMAGE, "l ", &[TEXT, "", TEXT]),
            ("", "", "h ", &[TEXT, "", TEXT]),
            ("", TEXT, "l ", &["", TEXT, ""]),
            ("", IMAGE, "l ", &[TEXT, "", TEXT]),
            (IMAGE, "", " ", &[ONLY_IMAGE, "", ONLY_IMAGE]),
            (TEXT, "", " ", &["", "", ""]),
            (TEXT, ONLY_IMAGE, " ", &[IMAGE, ONLY_IMAGE, IMAGE]),
            ("", ONLY_IMAGE, "l ", &["", TEXT, ""]),
            ("", "", " l ", &["", TEXT, ""]),
        ];
        for (known, was, keys, want) in all {
            let mut fields = Vec::new();
            // 表单里前几行的位置是定死的，这里都放成它。
            (0..=MODEL).for_each(|_| field(&mut fields, say::INPUTS, "inputs", Cell::Ticks, was.into(), if known.is_empty() { "未知" } else { known }, !known.is_empty()));
            let mut f = Form { fields, model: Some("看图的😀".into()), ..Form::default() };
            for (n, &want) in want.iter().enumerate() {
                for k in if n == 0 { keys } else { " " }.chars() {
                    match k {
                        ' ' => f.tick(),
                        _ => f.turn(k == 'l'),
                    }
                }
                assert_eq!(f.fields[0].val, want, "{known} {was} {keys:?} {n}");
                let mut b = Block { w: 60, mark: "┃ ", rows: Vec::new() };
                f.draw(&mut b);
                let row = b.rows[0].text.trim_end();
                let now = if !want.is_empty() { want } else if known.is_empty() { IMAGE } else { known };
                let from = if !want.is_empty() { say::CUSTOM } else if known.is_empty() { say::UNKNOWN } else { say::CATALOG }.get();
                let [words, image] = ["text", "image"].map(|one| if now.contains(one) { "[*] " } else { "[ ] " });
                let (words, image) = ([words, say::IN_TEXT.get()].concat(), [image, say::IN_IMAGE.get()].concat());
                assert!(row.contains(&[&*words, "  ", &image].concat()) && row.ends_with(from), "{row}");
                // 有下划线的正好是停着的那一格。
                let mut from = 0;
                let under: String = b.rows[0].spans.iter().map(|s| (core::mem::replace(&mut from, s.0 as usize), s)).filter(|s| s.1.1.attr & UNDER != 0).map(|(from, s)| &b.rows[0].text[from..s.0 as usize]).collect();
                assert_eq!(under, if f.pick == 0 { words } else { image });
            }
        }
    }

    /// 从每一种写法往下、往上走一步，到头不绕回去。
    #[test]
    fn choices_turn_one_step_at_a_time() {
        let mut fields = Vec::new();
        field(&mut fields, say::API, "driver", Cell::Pick(["\n", DRIVERS].concat()), String::new(), "", false);
        let mut f = Form { fields, ..Form::default() };
        for (down, want) in [(false, ""), (true, "openai-chat"), (true, "openai-responses"), (true, "anthropic"), (true, "anthropic"), (false, "openai-responses"), (false, "openai-chat"), (false, ""), (false, "")] {
            f.turn(down);
            assert_eq!(f.fields[0].val, want);
        }
    }
}
