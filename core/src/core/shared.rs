//! 这台电脑上几个程序共用的配置，怎样和一个程序自己的合成一份。只管合：文件由叫它的读好，写错了的怎么说也归它。
//!
//! 三层，后面的盖过前面的：发行版的、用户的、程序自己的。合好的是一段 `config.toml`，放在程序自己的前面，照平常的读法读，盖过去的那一步就是「同一项
//! 写了几遍，后面的算数」。所以这里要做的只有一件：**不该合的不交出去**，叫密钥只发到它那一边写的地址。
//!
//! - 上面的一层写了一家的地址，下面几层关于这一家的都不要；程序自己给了密钥的也一样。
//! - 共用的那几份里写错了的一家停用：地址写成空的，内置的也就用不上了。有不认识的项、同一份里又没有写地址的也算：那一项可能就是拼错了的地址。整行读不懂的，下面的几项可能算到了别家头上；写了地址，却看不出是哪一家的也一样：那一份就一家都不能信。
//! - 两边的密钥各用各的名字：共用的都带上一个程序没有写过的开头。

use super::conf;
use super::route::{KNOWN, Route, seg, unpad};
use super::{edit, tier};
use crate::base::opt::{Bad, Why};
use crate::base::split::lean;
use crate::net::http::parse_url;

/// 共用的三个文件里第 `i` 个叫什么，先后同 [`merge`] 收的。这里和下面都不写成常量的数组：一段字在里面占一个指针，程序起来时要改写，见 `DESIGN.md`
/// 「构建」里的 `GNU_RELRO`。
pub fn file(i: usize) -> &'static str {
    if i == 0 { "secrets.toml" } else { "config.toml" }
}
/// 一个文件的原文；没有的是空的，读不出来的是错误号（0 是读出来了，但不是字）。
pub type Text = Result<String, i32>;

/// [`Why::Say`] 的一种，只有这里用：密钥写成了从环境变量取。
pub const ENV: u8 = u8::MAX;
/// 同上：这一份里写错的太多，从这一行起不再一处一处地列。
pub const MORE: u8 = ENV - 1;
/// 一份里最多列几处。
const MOST: usize = 100;

/// 共用的几份里没有收下的一处。
pub struct Note {
    /// 第几个，见 [`file`]。
    pub file: usize,
    /// 可能是密钥的键名不留。
    pub bad: Bad,
    /// 因为它用不了的，一行一个：`providers.<编号>`、`models.<哪一项>`，[`ALL`] 是哪一家都不能信，[`REST`] 是没有读到密钥的几家；空的是只不收这一项。
    stops: String,
    /// [`Shared::shut`] 里的前几个不归它管：上面的一层已经自己写了。
    except: usize,
}
const ALL: &str = "*";
const REST: &str = "?";

#[derive(Default)]
pub struct Shared {
    /// 放在程序自己的两份前面。
    pub config: String,
    pub secrets: String,
    pub notes: Vec<Note>,
    /// 共用的密钥另起的名字以什么开头。
    pub tag: String,
    /// 自己写了地址（程序的还有密钥）的几家，程序自己选了的几项模型（`models.chat`），上面的一层在前。
    shut: Vec<String>,
    /// `secrets.toml` 里读到了同名密钥的几家。
    named: Vec<String>,
}

/// 程序自己写的一家的一项，说明地址或者密钥归它管。请求头里直接写着的密钥照名字和值的样子认。
#[lean]
pub(super) fn owns(key: &str, v: &str) -> bool {
    let mut secret = false;
    if key == "headers" {
        conf::list(v, &mut #[cold] |h| {
            let all = h.to_ascii_lowercase();
            let (name, val) = all.split_once(':').unwrap_or((&all, ""));
            secret |= val.trim().starts_with("sk-")
                || "{secret:\n{env:\nbearer \nbasic ".split('\n').any(#[cold] |w| all.contains(w))
                || "auth key token secret cookie cred pass sign".split(' ').any(#[cold] |w| name.contains(w));
        });
    }
    secret || moves(key) || matches!(key, "key" | "key.secret" | "key.env")
}

/// 定下一家的地址。没有写地址、写了 `catalog` 的，用的是那一家的。
pub(super) fn moves(key: &str) -> bool {
    matches!(key, "base_url" | "catalog")
}

/// `models.` 下面选模型的一项。
pub(super) fn picks(key: &str) -> bool {
    matches!(key, "models.chat" | "models.vision") || tier::takes(key)
}

/// 共用的一项写成交出去的一行；`tag` 是共用的密钥名字的开头。
#[lean]
fn line(key: &str, v: &str, tag: &str, any: &mut Route) -> Result<String, Why> {
    let mut own = String::new();
    if let ("providers", item) = seg(key) {
        // 写不出来的编号停用不了（见 [`stop`]），所以一项都不交。
        name(seg(item).0).ok_or(Why::Quote)?;
        any.set(true, item, v)?;
        match seg(item).1 {
            "key.env" => return Err(Why::Say(ENV)),
            "key.secret" => own = [tag, v].concat(),
            // 发请求时才知道的，说不出是哪一行。
            "base_url" if parse_url(v).is_err() => return Err(Why::Ascii),
            "headers" => {
                let mut wrong = Ok(());
                own.push('[');
                conf::list(v, &mut #[cold] |h| match edit::quote(&h.replace("{secret:", &["{secret:", tag].concat())) {
                    Some(_) if h.contains("{env:") => wrong = Err(Why::Say(ENV)),
                    Some(one) => own += &(one + ","),
                    None => wrong = Err(Why::Quote),
                });
                wrong?;
                own.push(']');
            }
            _ => {}
        }
    } else if key != "effort" && !picks(key) {
        return Err(Why::Unknown);
    }
    let v = if own.is_empty() { v } else { &own };
    // 列表照原文，别的加上引号。
    let whole = conf::list(v, &mut #[cold] |_| {}) == Some((v.len(), true));
    let val = if whole { v.into() } else { edit::quote(v).ok_or(Why::Quote)? };
    let one = [key, " = ", &val, "\n"].concat();
    // 再读一遍正好还是这一项，才交出去：转义解开以后，里面的换行、等号能变成另外的几项。
    let (mut bad, mut same) = (Vec::new(), 0);
    conf::each(&one, &mut bad, &mut #[cold] |_, k, w| Ok(same += if (k, w) == (key, v) { 1 } else { 2 }));
    if bad.is_empty() && same == 1 && !one.contains('\0') { Ok(one) } else { Err(Why::Quote) }
}

/// 键名（照原样，见 [`conf::raw`]）里一家的编号认得准。少了半边引号的、点旁边有制表符的，平常的读法当成编号里的字，说的就成了另一家；双引号里的转义
/// 也不解。没有写在引号里的只能有字母（汉字也算）、数字、`-`、`_`。
#[lean]
fn sure(key: &str) -> bool {
    let ("providers", item) = seg(key) else { return true };
    let id = seg(item).0;
    // 写在引号里的，切下来的名字和原来的开头不一样。
    match unpad(item).as_bytes().first() {
        q @ Some(b'"' | b'\'') if q != id.as_bytes().first() => !id.is_empty() && !(q == Some(&b'"') && id.contains('\\')),
        _ => !id.is_empty() && id.chars().all(#[cold] |c| c.is_alphanumeric() || matches!(c, '-' | '_')),
    }
}

/// 引号后面还有字的一行，那些字里可能是别的几项（一行里写着的花括号也是这样）：没有读到，也说不出是哪一家的。
#[cold]
fn more(line: &str) -> bool {
    let v = line.split_once('=').map_or("", #[cold] |(_, v)| v.trim());
    v.contains('=') || v.get(1..).is_some_and(#[cold] |v| v.contains('['))
}

/// 一家的编号写在键名里的样子；写不出来的没有。
fn name(id: &str) -> Option<String> {
    edit::word(id).filter(#[cold] |w| !w.contains('='))
}

/// 停用一家：地址是空的，发不出去。写不出来的编号，[`line`] 一项都没有交出去。
#[lean]
fn stop(id: &str, shut: &[String], out: &mut String) {
    if !shut.iter().any(#[cold] |s| s == id)
        && let Some(word) = name(id)
    {
        *out += &["providers.", &word, ".base_url = \"\"\n"].concat();
    }
}

/// `own` 是程序自己的配置。`held` 是它自己的几个密钥的名字，共用的密钥另起的名字要避开它们，不然共用的配置写上那个名字就能取到。`mine` 是不看
/// `own` 就知道用自己的密钥的几家：共用的地址不能收。
#[lean]
pub fn merge(own: &str, held: &[&str], mine: &[&str], files: [Text; 3]) -> Shared {
    let mut out = Shared { shut: mine.iter().map(#[cold] |n| (*n).into()).collect(), ..Shared::default() };
    let mut tag = String::from("shared-");
    // 上面的几层有没有写 `effort`；有没有一份不能信的；它是不是配置，那时下面选的模型也不算数；密钥是不是没有读全。
    let (mut effort, mut lost, mut blur, mut blind) = (false, false, false, false);
    conf::each(own, &mut Vec::new(), &mut #[cold] |_, key, v| {
        // 名字怎么写都照解开了的比。
        let mut longer = #[cold] |s: &str| while s.contains(&tag) { tag.push('-') };
        longer(v);
        conf::list(v, &mut longer);
        match seg(key) {
            ("effort", "") => effort = !v.is_empty(),
            ("providers", item) if owns(seg(item).1, v) => out.shut.push(seg(item).0.into()),
            _ if picks(key) => out.shut.push(key.into()),
            _ => {}
        }
        Ok(())
    });
    held.iter().for_each(#[cold] |n| while n.contains(&tag) { tag.push('-') });
    // 名字和编号一样的密钥，不用写 `key` 就用上，写了的照写的：所以在最前面。
    let (mut keyed, mut broken) = (String::new(), Vec::new());
    for (file, text) in files.into_iter().enumerate() {
        let (mut bad, mut any) = (Vec::new(), Route::default());
        // 一家的编号，交出去的一行，是不是一个模型自己的强度。
        let mut kept: Vec<(String, String, bool)> = Vec::new();
        let (mut moved, mut based, mut sets) = (Vec::new(), Vec::new(), false);
        let text = text.unwrap_or_else(#[cold] |e| {
            bad.push(Bad { line: 0, key: String::new(), why: Why::File(e) });
            String::new()
        });
        let (mut odd, mut torn) = (Vec::new(), Vec::new());
        conf::raw(&text, &mut torn, &mut #[cold] |at, key, _| Ok(if !sure(key) { odd.push(at) }));
        // 值也写错了的，没有交给上面那一段。
        odd.extend(torn.iter().filter(#[cold] |b| !sure(&b.key)).map(#[cold] |b| b.line));
        odd.sort_unstable();
        // 一行中间的 `\r`：只用它换行的，后面的都算到了注释、这一行的值里。
        let mac = (1..).zip(text.lines()).find(#[cold] |l| l.1.trim().contains('\r'));
        bad.extend(mac.map(#[cold] |l| Bad { line: l.0, key: String::new(), why: Why::Line }));
        conf::each(&text, &mut bad, &mut #[cold] |at, key, v| {
            if odd.binary_search(&at).is_ok() {
                return Err(Why::Line);
            }
            if file == 0 {
                let (name, rest) = seg(key);
                let word = edit::word(name).filter(#[cold] |_| rest.is_empty()).ok_or(Why::Quote)?;
                let one = line(&["providers.", &word, ".key.secret"].concat(), name, &tag, &mut any)?;
                let val = edit::quote(v).filter(#[cold] |v| !v.contains('\0')).ok_or(Why::Quote)?;
                out.secrets += &["\"", &tag, name, "\" = ", &val, "\n"].concat();
                if !out.shut.iter().any(#[cold] |s| s == name) {
                    keyed += &one;
                    out.named.push(name.into());
                }
                return Ok(());
            }
            let one = line(key, v, &tag, &mut any)?;
            let (id, item) = if let ("providers", item) = seg(key) { seg(item) } else { ("", "") };
            sets |= key == "effort" && !v.is_empty();
            if moves(item) {
                moved.push(String::from(id));
            }
            if item == "base_url" {
                based.push(String::from(id));
            }
            kept.push((id.into(), one, seg(item).0 == "models" && seg(seg(item).1).1 == "effort"));
            Ok(())
        });
        let (dim, mut all) = (blur, String::new());
        let mut none = String::new();
        // 记下来的几处照行的先后，所以各行也只要往下看一遍。
        let (mut lines, first) = ((1..).zip(text.lines()), out.notes.len());
        for mut b in bad {
            let (head, item) = seg(&b.key);
            let (id, field) = seg(item);
            // 写了地址，却看不出是哪一家的：分组的名字拼错了，编号里有点却没有写在引号里，或者写到了密钥那一份里。
            let astray = (b.key.ends_with("base_url") || b.key.ends_with("catalog")) && (file == 0 || head != "providers" || !moves(field) && seg(field).0 != "models");
            let stops = match (&b.why, head) {
                (why, _) if astray || matches!(why, Why::Line) || odd.binary_search(&b.line).is_ok() => ALL.into(),
                // 编号没有写，或者和后面的连在了一起。
                (_, "providers") if file > 0 && (id.is_empty() || field.is_empty()) => ALL.into(),
                // 照这一份看，不看下面的：上面拼错了，密钥就会发到下面写的地址。
                (Why::Unknown, "providers") if !based.iter().any(#[cold] |s| s == id) => ["providers.", id].concat(),
                (Why::Unknown, _) => String::new(),
                (Why::Quote, _) if lines.find(#[cold] |l| l.0 == b.line).is_some_and(#[cold] |l| more(l.1)) => ALL.into(),
                (_, "") => ALL.into(),
                (_, id) if file == 0 => ["providers.", id].concat(),
                (_, "providers") => ["providers.", id].concat(),
                _ if picks(&b.key) => {
                    none += &[&b.key, " = \"\"\n"].concat();
                    b.key.clone()
                }
                _ => String::new(),
            };
            // 密钥那一份里读不懂的一行，丢的只是密钥：读到了的照它写着的名字用，发到哪里由另外两份说了算。
            let stops = if file == 0 && stops == ALL && !astray { REST.into() } else { stops };
            if stops == ALL {
                (lost, blur) = (true, blur || file > 0);
            } else if stops == REST {
                blind = true;
            } else if let Some(id) = stops.strip_prefix("providers.") {
                broken.push(String::from(id));
            }
            if out.notes.len() > first + MOST {
                if let Some(last) = out.notes.last_mut().filter(#[cold] |_| !stops.is_empty()) {
                    last.stops += &["\n", &stops].concat();
                }
                continue;
            }
            if out.notes.len() == first + MOST {
                b.why = Why::Say(MORE);
            }
            if file == 0 || matches!(b.why, Why::Line | Why::Say(MORE)) || long(&b.key) {
                b.key.clear();
            }
            out.notes.push(Note { file, bad: b, stops, except: out.shut.len() });
        }
        if file == 0 {
            continue;
        }
        for (id, one, strong) in kept {
            let off = if id.is_empty() { dim } else { lost || blind && !out.named.contains(&id) || strong && effort || out.shut.contains(&id) };
            if !off {
                all += &one;
            }
        }
        all += &none;
        // 停用的写在后面，盖过这一份里写了的地址；它的别的几项留着，没有地址就发不出去。
        broken.iter().for_each(#[cold] |id| stop(id, &out.shut, &mut all));
        // 一家都不能信的，内置的几家也停；密钥没有读全的，停没有读到的。
        if lost || blind {
            conf::each(KNOWN, &mut Vec::new(), &mut #[cold] |_, key, _| {
                if let (id, "base_url") = seg(seg(key).1)
                    && (lost || !out.named.iter().any(#[cold] |s| s == id))
                {
                    stop(id, &out.shut, &mut all);
                }
                Ok(())
            });
        }
        out.config.insert_str(0, &all);
        out.shut.append(&mut moved);
        effort |= sets;
    }
    out.config.insert_str(0, &keyed);
    out.tag = tag;
    out
}

/// 键名里有很长的一截：名字和值写反了的，键名就是密钥。认识的几项都没有这么长；几家的编号、模型的名字是人起的，不看。
#[lean]
fn long(key: &str) -> bool {
    let (mut rest, mut n, mut mine) = (key, 0, false);
    while !rest.is_empty() {
        let (name, after) = seg(rest);
        mine |= n == 0 && name == "providers";
        if name.len() > 20 && !(mine && (n == 1 || n == 3)) {
            return true;
        }
        (rest, n) = (after, n + 1);
    }
    false
}

impl Shared {
    /// 照 `r` 说话少了什么时，多半是第几处（[`Shared::notes`]）造成的。
    #[lean]
    pub fn blame(&self, r: &Route) -> Option<usize> {
        let id = r.id();
        let what = if !r.model.is_empty() { ["providers.", id].concat() } else if r.tier > 0 { ["models.", &r.reference()[1..]].concat() } else { "models.chat".into() };
        self.notes.iter().position(#[cold] |n| {
            let mine = r.locked && n.file == 0
                || n.stops.split('\n').any(#[cold] |s| s == what || s == ALL && (n.file > 0 || !r.model.is_empty()) || s == REST && !r.model.is_empty() && !self.named.iter().any(|s| s == id));
            mine && !self.shut[..n.except].iter().any(|s| s == id || *s == what)
        })
    }
}
