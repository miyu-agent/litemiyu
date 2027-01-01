//! 模型分级：旗舰、普通、轻量三档各填一个模型（`models.flagship`、`models.normal`、`models.lite`），写模型的地方都可以写一档（`@flagship`）。
//! 会话记的是哪一档，发请求时才换成它这时填着的模型（见 [`Route::open`]）。填了什么不留在内存里，用到了才读配置。

use crate::base::split::lean;
use super::conf::Conf;
use super::edit;
use super::route::Route;
use super::tools::join;
use crate::base::opt::{index, nth, split};
use crate::base::split::{apart, boot};

/// 三档的写法，从最强的起；一种语言三个，先后同 `ui.language`。
const NAMES: &str = apart!("cold", "@旗舰\n@普通\n@轻量\n@flagship\n@normal\n@lite\n");
/// 有几档。
pub const COUNT: u8 = 3;
/// 日志、配置里用哪一种写法。
pub const OWN: usize = 1;

/// 第 `n` 档（从 1 起）在第 `lang` 种语言里的写法。
#[lean]
pub fn name(n: u8, lang: usize) -> &'static str {
    nth(NAMES, '\n', lang * COUNT as usize + n as usize - 1)
}

/// `name` 是第几档，0 是它说的不是一档。写得一样的才算：真的模型名也有 `@` 开头的。
#[lean]
pub fn of(name: &str) -> u8 {
    index(NAMES, b'\n', name).map_or(0, |i| i as u8 % COUNT + 1)
}

/// 配置项 `key` 是不是三档里的一档。读配置时才走，名字另写一遍，不为它载入上面少用的那几个。
#[boot]
#[inline(never)]
pub fn takes(key: &str) -> bool {
    matches!(key, "models.flagship" | "models.normal" | "models.lite")
}

/// 第 `n` 档填的模型；没有填的、写得不是 `供应商/模型` 的（又填成了一档也是）是空的。
#[lean]
pub fn model(text: &str, n: u8) -> String {
    let whole = |m: &String| split(m, '/').is_some_and(|x| !x.0.is_empty() && !x.1.is_empty());
    edit::get(text, &join(&["models.", &name(n, OWN)[1..]])).filter(whole).unwrap_or_default()
}

/// 这两个（可以是一档，照现在填的算）是不是同一家的模型。看不出是哪一家的，写得一样才算。
#[lean]
pub fn same(a: &str, b: &str, text: &str) -> bool {
    let whose = #[cold] |m: &str| {
        let n = if m.starts_with('@') { of(m) } else { 0 };
        let m = if n > 0 { model(text, n) } else { m.into() };
        split(&m, '/').map_or(String::new(), |x| x.0.into())
    };
    let id = whose(a);
    a == b || !id.is_empty() && id == whose(b)
}

/// 要的是一档的，换成它填着的模型，记下是哪一档；没有填的，模型是空的。临时换了地址的当作都没有填：那里没有配置里的几家；和它一起
/// 给的名字（[`Conf::told`]）碰巧写得像一档的，原样发。
/// 交回换成的是不是说好的那一个（见 [`Conf::given`]）。说好的就是这一档、头一次看到它填了模型，从此说好的是那个模型：以后换了填的，临时的
/// 密钥不能跟过去。
#[lean]
pub fn turn(r: &mut Route, c: &Conf, text: &str) -> bool {
    r.tier = if !c.url.is_empty() && r.model == c.told { 0 } else { of(&r.model) };
    if r.tier > 0 {
        r.model = if c.url.is_empty() { model(text, r.tier) } else { String::new() };
        if !r.model.is_empty() && c.wait == r.tier {
            // 定过的不再变。
            let _ = c.given.set(r.model.clone());
        }
    }
    r.model == c.given()
}

/// 现在填了模型的几档，从最强的起交给 `f`：名字（`flagship`）、填的模型。一档换成能发请求的样子用 [`Conf::open`]：没有填的 `model` 是空的，
/// 填了但用不上的看 [`Route::unready`]。
#[lean]
pub fn filled(c: &Conf, f: &mut dyn FnMut(&str, &str)) {
    let text = if c.url.is_empty() { c.whole() } else { String::new() };
    for n in 1..=COUNT {
        let m = model(&text, n);
        if !m.is_empty() {
            f(&name(n, OWN)[1..], &m);
        }
    }
}
