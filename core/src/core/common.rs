//! 几个程序共用的几份配置，怎样接到这个程序读的配置前面（[`Conf::shared`]）；怎样合见 [`shared`]。手机上没有它，换成 `alone.rs`。

use std::path::PathBuf;

use super::conf::{self, Conf};
use super::route::{KNOWN, seg};
pub use super::shared::{ENV, MORE};
use super::shared::{self, Shared, moves, owns, picks};
use super::{edit, tier};
use crate::base::fsx;
use crate::base::opt::{Bad, split};
use crate::base::split::{boot, lean};

/// 几份合成的一段字，密钥写在最前面的几行注释里：谁拿着这一段，谁就取得到；放掉了，密钥也就没有了。头一行是 `tag`，后面接着 `apart`。
#[lean]
pub fn whole(got: &Shared, apart: &str) -> String {
    let mut out = [MARK, &got.tag, "\t", apart, "\n"].concat();
    got.secrets.lines().for_each(#[cold] |l| out += &[MARK, l, "\n"].concat());
    out + &got.config
}
/// [`whole`] 的那几行注释以它开头。别的文件里没有 NUL。
const MARK: &str = "#\0";

/// 名字是 `name` 的密钥在哪一份里找，写法都同 `secrets.toml`：是共用的，[`whole`] 合成的 `text` 里的那几个；不然是程序自己的文件。
#[boot]
pub fn secrets(c: &Conf, text: &str, name: &str) -> Option<String> {
    if text.starts_with(MARK)
        && let Some(all) = find(text, name)
    {
        return Some(all);
    }
    c.file("secrets.toml")
}

#[lean]
fn find(text: &str, name: &str) -> Option<String> {
    let mut rows = text.split('\n').map_while(#[cold] |l| l.strip_prefix(MARK));
    let tag = rows.next()?.split('\t').next()?;
    name.starts_with(tag).then(#[cold] || rows.flat_map(#[cold] |l| [l, "\n"]).collect())
}

/// `id` 这一家在共用的配置里有地址，因为临时的密钥没有收下。
#[cold]
pub fn apart(text: &str, id: &str) -> bool {
    let first = text.strip_prefix(MARK).and_then(#[cold] |t| t.split('\n').next()?.split_once('\t'));
    !id.is_empty() && first.is_some_and(#[cold] |x| x.1 == id)
}

/// `id` 这一家只有共用的密钥：没有别的项，也没有哪一项选它的模型，内置的几家里也没有它。共用的 `secrets.toml` 里不一定都是供应商的密钥。
#[lean]
pub fn bare(text: &str, id: &str) -> bool {
    if !text.starts_with(MARK) {
        return false;
    }
    let mut bare = true;
    for text in [text, KNOWN] {
        conf::each(text, &mut Vec::new(), &mut #[cold] |_, k, v| {
            bare &= match seg(k) {
                ("providers", item) => seg(item) == (id, "key.secret") && find(text, v).is_some() || seg(item).0 != id,
                _ => !(picks(k) && v.split('/').next() == Some(id)),
            };
            Ok(())
        });
    }
    bare
}

/// 自己的 `text` 里写了 `id` 这一家的地址或者密钥：共用的那几项一项都不收了。
#[lean]
pub fn parted(text: &str, id: &str) -> bool {
    let mut own = false;
    conf::each(text, &mut Vec::new(), &mut #[cold] |_, k, v| {
        own |= matches!(seg(k), ("providers", item) if seg(item).0 == id && owns(seg(item).1, v));
        Ok(())
    });
    own
}

/// 同 [`Conf::lent`]，照已经合好的 `whole`（见 [`Conf::over`]）；`own` 是它末尾的那一截，自己的那一份。要照着给人看的，和看的那些是同一次读的。
#[lean]
pub fn lent(whole: &str, own: &str, id: &str) -> Vec<(String, String)> {
    let own = own.strip_prefix('\u{feff}').unwrap_or(own);
    if whole.starts_with(MARK) { lend(&whole[..whole.len() - own.len()], id) } else { Vec::new() }
}

/// `text` 里 `id` 这一家的几项：键（没有前面的编号）和写在文件里的值。密钥、带着密钥的头不交。
#[lean]
fn lend(text: &str, id: &str) -> Vec<(String, String)> {
    let mut all = Vec::new();
    conf::each(text, &mut Vec::new(), &mut #[cold] |_, k, v| {
        if let ("providers", item) = seg(k)
            && let (whose, item) = seg(item)
            && whose == id
            && !(owns(item, v) && !moves(item))
        {
            let list = conf::list(v, &mut #[cold] |_| {}) == Some((v.len(), true));
            // 同一项写了几遍的，后面的算数；空的是停用，不抄。
            all.retain(#[cold] |x: &(String, String)| !edit::same(&x.0, item, false));
            if v.is_empty() {
                return Ok(());
            }
            all.extend(if list { Some(v.into()) } else { edit::quote(v) }.map(#[cold] |v| (item.into(), v)));
        }
        Ok(())
    });
    all
}

impl Conf {
    /// 现在用着的、共用的配置给 `id` 这一家写的几项，见 [`lend`]。自己写了它的地址、密钥以后（[`parted`]）就都不收了，要接着用的抄进自己的那一份。
    #[lean]
    pub fn lent(&self, id: &str) -> Vec<(String, String)> {
        let own = self.file("config.toml").unwrap_or_default();
        lent(&self.over(own.clone()), &own, id)
    }

    /// 共用的几份里第 `i` 个在哪。
    #[boot]
    pub(super) fn shelf(&self, i: usize) -> Option<PathBuf> {
        let [user, etc] = self.shared.map(|f| f.0()).unwrap_or_default();
        Some(if i < 2 { user } else { etc }?.join(shared::file(i)))
    }

    /// 共用的几份至少有一份。多数电脑上一份都没有：到这里为止，不载入合它们的代码。
    #[boot]
    pub(super) fn common(&self) -> bool {
        (0..3).any(|i| self.shelf(i).is_some_and(|p| fsx::placed(&p)))
    }

    /// 共用的几份放在自己的 `own` 前面；没有收下的几处记进 `odd`。
    #[lean]
    pub fn join(&self, own: &str, odd: &mut Vec<(PathBuf, Bad)>) -> String {
        // 开头的 BOM 接在后面就认不出了。
        let own = own.strip_prefix('\u{feff}').unwrap_or(own);
        let read = #[cold] |i| self.shelf(i).map_or(Ok(String::new()), #[cold] |p| fsx::text(&p));
        let files = [read(0), read(1), read(2)];
        // 自己的密钥叫什么都不要紧：共用的那几个名字只在这一段字里找，见 [`secrets`]。
        let mut got = shared::merge(own, &[], &[], files.clone());
        let mut apart = String::new();
        // 临时的密钥给哪一家，那一家就用自己的密钥。选模型的几项和它无关，所以看头一遍的。
        if !self.key.is_empty() && self.url.is_empty() {
            let whose = if self.wait > 0 && self.given().is_empty() { tier::model(&[&got.config, own].concat(), self.wait) } else { self.given().into() };
            if let Some((id, _)) = split(&whose, '/') {
                let at = [&["providers.", &edit::word(id).unwrap_or_default()].concat(), ".base_url"].concat();
                if edit::get(&got.config, &at).is_some_and(#[cold] |url| !url.is_empty()) {
                    apart = id.into();
                }
                got = shared::merge(own, &[], &[id], files);
            }
        }
        odd.extend(got.notes.drain(..).map(#[cold] |n| (self.shelf(n.file).unwrap_or_default(), n.bad)));
        whole(&got, &apart) + own
    }

    /// 读配置时合一遍，共用的几项先收下。自己的那一份另外读：说哪一行写错了的时候，行号照文件里的。
    #[lean]
    pub(super) fn learn(&mut self, join: fn(&Conf, &str, &mut Vec<(PathBuf, Bad)>) -> String, own: &str, other: conf::Other) -> String {
        let mut odd = Vec::new();
        let whole = join(self, own, &mut odd);
        let ours = whole.len() - own.strip_prefix('\u{feff}').unwrap_or(own).len();
        // 收得下的都看过了，不会有写错的。读完自己的那一份才说，见 [`conf::parse`]。
        let bad = core::mem::take(&mut self.bad);
        conf::parse(&whole[..ours], self, other);
        (self.bad, self.odd) = (bad, odd);
        whole
    }
}

#[cfg(test)]
#[path = "common_tests.rs"]
mod tests;
