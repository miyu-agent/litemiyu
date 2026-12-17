//! 把找到的几处换成新的（LM-39，2026-11-28 帮手八十九）：一遍拼完，耗时和文件长度成正比。
//!
//! 原来倒着一处一处 `replace_range`：新旧串长短不同时，每换一处都要把这一处后面整段挪一遍，`replace_all` 改几万处就是「处数 ×
//! 文件长度」（4 MB、9.3 万处 3.8 秒，16 MB、37 万处两分钟以上），这一轮停不下。这里在原来那块内存里挪：都变短或者一样长的从前往后
//! 拼（写的位置不会追上读的位置），都变长的先把这块内存加长到最后的长度、从后往前拼；两种都有、中途会追上的另写一份。原文的那块
//! 内存照旧拿来用，不多一份整文件（帮手五十三 TS-2 省下的那几份不加回来），改出来的字节和原来一处一处换的一样。

use std::collections::BinaryHeap;
use std::ops::Range;

/// 一处要改的对上的几段（ED-2：原来每对上一段一项，每一项各抄一份新串）：换成什么（换行已经照文件的，几段共用这一份），对上的
/// 几段（原文里的位置，照先后）。补丁的一块拆成的每一段是一条（CT-2）；原来是 `edit` 的一处，另记着第几处、是不是不管行首空白
/// 才对上的（`edit` 报给模型用，CT-3b 删了 `edit`）。几条里的先后就是编号（[`Order`] 起点一样的照它排）。
pub(in crate::tools) struct Rule {
    pub(in crate::tools) new: String,
    pub(in crate::tools) ranges: Vec<Range<usize>>,
}

#[cfg(test)]
thread_local! {
    /// 拼的时候挪动、拷进去的字节一共多少（只在测试里编；审计 v9 的数法，LM-39）。
    pub(in crate::tools) static SHIFTED: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

/// 记下挪动、拷进去了 `n` 个字节（只在测试里数）。
#[cfg_attr(not(test), allow(unused_variables))]
fn moved(n: usize) {
    #[cfg(test)]
    SHIFTED.with(|c| c.set(c.get() + n));
}

/// 几处对上的段照在原文里的先后（`back` 的从后往前）一段一段交出来：(那一段, 它是哪一处的)。起点一样的，编号小的那一处在前、
/// 同一处里照先后：和原来把每一段放进一张表、照起点稳定地排序的一样（ED-2：不另建这张表，每一处的段本来就照先后排好，
/// 这里只是把几处归并起来；堆里每一处最多一项）。
pub(super) struct Order<'a> {
    rules: &'a [Rule],
    /// 每一处下一段是第几段（从后往前的：还剩几段）。
    at: Vec<usize>,
    back: bool,
    /// (排序用的键, 第几处)：大的先出。从前往后的键是起点和第几处各自取反，起点小的、靠前的那一处先出。
    heap: BinaryHeap<((usize, usize), usize)>,
}

impl<'a> Order<'a> {
    pub(super) fn new(rules: &'a [Rule], back: bool) -> Order<'a> {
        let mut order = Order {
            rules,
            at: rules
                .iter()
                .map(|rule| if back { rule.ranges.len() } else { 0 })
                .collect(),
            back,
            heap: BinaryHeap::with_capacity(rules.len()),
        };
        for which in 0..rules.len() {
            order.queue(which);
        }
        order
    }

    /// 第 `which` 处还有下一段的，放进堆里。
    fn queue(&mut self, which: usize) {
        let ranges = &self.rules[which].ranges;
        let next = match self.back {
            true => self.at[which].checked_sub(1),
            false => Some(self.at[which]),
        };
        if let Some(range) = next.and_then(|i| ranges.get(i)) {
            let key = match self.back {
                true => (range.start, which),
                false => (usize::MAX - range.start, usize::MAX - which),
            };
            self.heap.push((key, which));
        }
    }
}

impl<'a> Iterator for Order<'a> {
    type Item = (&'a Range<usize>, &'a Rule);

    fn next(&mut self) -> Option<Self::Item> {
        let (_, which) = self.heap.pop()?;
        let rules = self.rules;
        let rule = &rules[which];
        let i = match self.back {
            true => {
                self.at[which] -= 1;
                self.at[which]
            }
            false => {
                self.at[which] += 1;
                self.at[which] - 1
            }
        };
        self.queue(which);
        Some((&rule.ranges[i], rule))
    }
}

/// `text` 里几处对上的段（不重叠）换成各自的 `new`。
pub(in crate::tools) fn splice(text: String, rules: &[Rule]) -> String {
    // 只换一段的（最常见）照原来的 `replace_range`：挪一遍尾巴本来就是线性的，不用再核一遍 UTF-8。
    let total: usize = rules.iter().map(|rule| rule.ranges.len()).sum();
    if total == 1
        && let Some((range, rule)) = Order::new(rules, false).next()
    {
        let mut text = text;
        moved(text.len() - range.end + rule.new.len());
        text.replace_range(range.clone(), &rule.new);
        return text;
    }
    // 每一段换完以后长短的差，从前往后累计（这一段以前的几段一共变长了多少，就是这一段以后的字节在新内容里往后挪多少）：一直不大于 0
    // 的，从前往后拼，写的位置不会追上没读的字节；一直不小于 0 的，从后往前拼，写的位置不会落到没读的字节上。
    let mut sum: isize = 0;
    let mut forward = true;
    let mut backward = true;
    for (range, rule) in Order::new(rules, false) {
        sum += rule.new.len() as isize - range.len() as isize;
        forward &= sum <= 0;
        backward &= sum >= 0;
    }
    let bytes = text.into_bytes();
    let bytes = if forward {
        shrink(bytes, rules)
    } else if backward {
        grow(bytes, rules)
    } else {
        fresh(&bytes, rules)
    };
    // 换上的都是整个的字、切在字的边界上（`locate` 找出来的段落在字的边界上），拼出来的一定是 UTF-8；万一不是，照不严格的解。
    String::from_utf8(bytes).unwrap_or_else(|e| String::from_utf8_lossy(e.as_bytes()).into_owned())
}

/// 几段换上去一共加了多少字节、去掉了多少字节。
fn sizes(rules: &[Rule]) -> (usize, usize) {
    let added = rules
        .iter()
        .map(|rule| rule.new.len() * rule.ranges.len())
        .sum();
    let removed = rules
        .iter()
        .flat_map(|rule| rule.ranges.iter().map(Range::len))
        .sum();
    (added, removed)
}

/// 从前往后拼（写的位置不超过读的位置），最后截短。
fn shrink(mut bytes: Vec<u8>, rules: &[Rule]) -> Vec<u8> {
    let (mut write, mut read) = (0, 0);
    for (range, rule) in Order::new(rules, false) {
        let keep = range.start - read;
        bytes.copy_within(read..range.start, write);
        write += keep;
        bytes[write..write + rule.new.len()].copy_from_slice(rule.new.as_bytes());
        write += rule.new.len();
        moved(keep + rule.new.len());
        read = range.end;
    }
    let end = bytes.len();
    bytes.copy_within(read..end, write);
    write += end - read;
    moved(end - read);
    bytes.truncate(write);
    bytes
}

/// 先加长到最后的长度，从后往前拼（写的位置不低于读的位置）。
fn grow(mut bytes: Vec<u8>, rules: &[Rule]) -> Vec<u8> {
    let old = bytes.len();
    let (added, removed) = sizes(rules);
    let total = old - removed + added;
    bytes.resize(total, 0);
    moved(total - old);
    let (mut write, mut read) = (total, old);
    for (range, rule) in Order::new(rules, true) {
        let keep = read - range.end;
        bytes.copy_within(range.end..read, write - keep);
        write -= keep;
        write -= rule.new.len();
        bytes[write..write + rule.new.len()].copy_from_slice(rule.new.as_bytes());
        moved(keep + rule.new.len());
        read = range.start;
    }
    // 第一段前面的那一截原样在原处（这时 `write == read`）。
    bytes
}

/// 两种都有、中途会追上的：另写一份。
fn fresh(bytes: &[u8], rules: &[Rule]) -> Vec<u8> {
    let (added, removed) = sizes(rules);
    let mut out = Vec::with_capacity(bytes.len() - removed + added);
    let mut read = 0;
    for (range, rule) in Order::new(rules, false) {
        out.extend_from_slice(&bytes[read..range.start]);
        out.extend_from_slice(rule.new.as_bytes());
        moved(range.start - read + rule.new.len());
        read = range.end;
    }
    out.extend_from_slice(&bytes[read..]);
    moved(bytes.len() - read);
    out
}

#[cfg(test)]
mod tests;
