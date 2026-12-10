//! 列表里打字筛的结果记着（2026-11-28 帮手八十七，S2）：输入历史、`/jump`、`/sessions`、`/model` 的列表原来每画一帧、每个
//! 鼠标事件（悬停的移动也算）都对全部条目重算一遍模糊匹配（`fuzzy.rs`）；`/jump` 的列表里有几十句贴过构建日志的话时，打一个字
//! 停一秒，鼠标划过去停几十秒。这里照「筛选词 + 列表里参加匹配的字」记住上一次的结果，两样都没变就直接用记着的。
//!
//! 键是逐字节比的原文（不是哈希）：列表的条目都是公开的字段，别处随时能改，没有一个可靠的版本号；逐字节比一遍是线性的，
//! 比重算便宜得多，并且不会认错。
//!
//! 筛选词加长一个字时不在上一次的结果里接着筛：照先后对不上的一段还能切成几截各自找（`fuzzy.rs` 的 `pieces`，每截至少两个
//! 字），短的对不上、长的反而对得上的情况是有的（`abcd` 切成 `ab`、`cd` 对得上 `cdab`，`abc` 对不上），接着筛会漏掉。
//!
//! 每一条只拿前 [`HEAD`] 个字参加匹配：列表里一条只露第一行，选中的那一条在预览里露前几行（出厂上下排 5 行、放右边时最多
//! 20 行左右），露出来的字远少于这个数，看得到的字都搜得到；一句贴了几十 kB 日志的话，后面看不到的部分不再参加匹配。

/// 每一条参加匹配的最多前多少个字（Unicode 标量，不是字节）：出厂的版式下预览最多露 20 行，每行四百列也只有八千个字。
pub const HEAD: usize = 8192;

/// `text` 参加匹配的那一截：前 [`HEAD`] 个字，切在字的边界上。
pub fn head(text: &str) -> &str {
    match text.char_indices().nth(HEAD) {
        Some((at, _)) => &text[..at],
        None => text,
    }
}

/// 键里每段的长度占几个字节。
const WORD: usize = std::mem::size_of::<usize>();

/// 记着的一次筛选：键（逐段的原文，每段前面写长度）和结果（对得上的是第几条，照排好的先后）。
#[derive(Debug, Default)]
pub struct Memo {
    key: Vec<u8>,
    found: Vec<usize>,
    filled: bool,
    /// 重算过几次（测试看）。
    pub runs: usize,
}

impl Memo {
    /// `parts` 交回这一次的键：同一个列表每次交的段的意思要一样（前面是筛选词这类，后面每一条一样几段）。和记着的
    /// 一字不差就交回记着的结果；不一样的照 `compute` 重算、记住。
    pub fn get<'k, I>(
        &mut self,
        parts: impl Fn() -> I,
        compute: impl FnOnce() -> Vec<usize>,
    ) -> &[usize]
    where
        I: Iterator<Item = &'k str>,
    {
        if !(self.filled && self.same(parts())) {
            self.key.clear();
            for part in parts() {
                self.key.extend_from_slice(&part.len().to_le_bytes());
                self.key.extend_from_slice(part.as_bytes());
            }
            self.found = compute();
            self.filled = true;
            self.runs += 1;
        }
        &self.found
    }

    /// 这一次的键和记着的一样。
    fn same<'k>(&self, parts: impl Iterator<Item = &'k str>) -> bool {
        let mut rest = self.key.as_slice();
        for part in parts {
            let Some((len, after)) = rest.split_first_chunk::<WORD>() else {
                return false;
            };
            if usize::from_le_bytes(*len) != part.len() {
                return false;
            }
            let Some((bytes, after)) = after.split_at_checked(part.len()) else {
                return false;
            };
            if bytes != part.as_bytes() {
                return false;
            }
            rest = after;
        }
        rest.is_empty()
    }

    /// 放掉记着的（列表关了）。
    pub fn clear(&mut self) {
        *self = Self {
            runs: self.runs,
            ..Self::default()
        };
    }
}

#[cfg(test)]
mod tests {
    use super::{HEAD, Memo, head};

    #[test]
    fn the_same_key_is_not_computed_again_and_any_change_is() {
        let mut memo = Memo::default();
        let mut list = vec!["跑一下测试 🧪".to_string(), "看看 README".to_string()];
        let run = |memo: &mut Memo, query: &str, list: &[String]| {
            memo.get(
                || std::iter::once(query).chain(list.iter().map(String::as_str)),
                || vec![list.len()],
            )
            .to_vec()
        };
        assert_eq!(run(&mut memo, "测", &list), vec![2]);
        assert_eq!(run(&mut memo, "测", &list), vec![2]);
        assert_eq!(memo.runs, 1, "一样的不重算");
        run(&mut memo, "测试", &list);
        assert_eq!(memo.runs, 2, "筛选词变了重算");
        list[1].push('😀');
        run(&mut memo, "测试", &list);
        assert_eq!(memo.runs, 3, "一条的字变了重算");
        list.push(String::new());
        run(&mut memo, "测试", &list);
        assert_eq!(memo.runs, 4, "多了一条空的也重算");
        // 段的边界挪了、拼起来一样的不算一样。
        let mut memo = Memo::default();
        memo.get(|| ["ab", "c"].into_iter(), Vec::new);
        memo.get(|| ["a", "bc"].into_iter(), Vec::new);
        assert_eq!(memo.runs, 2);
    }

    #[test]
    fn the_head_is_cut_on_a_character_boundary() {
        let short = "中文结尾的一句😀";
        assert_eq!(head(short), short);
        let long = "日".repeat(HEAD) + "志😀";
        assert_eq!(head(&long).chars().count(), HEAD);
        assert!(long.starts_with(head(&long)));
        let exact = "😀".repeat(HEAD);
        assert_eq!(head(&exact), exact);
    }
}
