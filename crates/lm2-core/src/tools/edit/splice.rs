//! 把找到的几处换成新的（LM-39，2026-11-28 帮手八十九）：一遍拼完，耗时和文件长度成正比。
//!
//! 原来倒着一处一处 `replace_range`：新旧串长短不同时，每换一处都要把这一处后面整段挪一遍，`replace_all` 改几万处就是「处数 ×
//! 文件长度」（4 MB、9.3 万处 3.8 秒，16 MB、37 万处两分钟以上），这一轮停不下。这里在原来那块内存里挪：都变短或者一样长的从前往后
//! 拼（写的位置不会追上读的位置），都变长的先把这块内存加长到最后的长度、从后往前拼；两种都有、中途会追上的另写一份。原文的那块
//! 内存照旧拿来用，不多一份整文件（帮手五十三 TS-2 省下的那几份不加回来），改出来的字节和原来一处一处换的一样。

use super::Place;

#[cfg(test)]
thread_local! {
    /// 拼的时候挪动、拷进去的字节一共多少（只在测试里编；审计 v9 的数法，LM-39）。
    pub(super) static SHIFTED: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

/// 记下挪动、拷进去了 `n` 个字节（只在测试里数）。
#[cfg_attr(not(test), allow(unused_variables))]
fn moved(n: usize) {
    #[cfg(test)]
    SHIFTED.with(|c| c.set(c.get() + n));
}

/// `text` 里照原文先后排好、不重叠的几处（[`super::locate`]）换成各自的 `new`。
pub(super) fn splice(text: String, places: &[Place]) -> String {
    // 只换一处的（最常见）照原来的 `replace_range`：挪一遍尾巴本来就是线性的，不用再核一遍 UTF-8。
    if let [place] = places {
        let mut text = text;
        moved(text.len() - place.range.end + place.new.len());
        text.replace_range(place.range.clone(), &place.new);
        return text;
    }
    // 每一处换完以后长短的差，从前往后累计（这一处以前的几处一共变长了多少，就是这一处以后的字节在新内容里往后挪多少）：一直不大于 0
    // 的，从前往后拼，写的位置不会追上没读的字节；一直不小于 0 的，从后往前拼，写的位置不会落到没读的字节上。
    let mut sum: isize = 0;
    let mut forward = true;
    let mut backward = true;
    for place in places {
        sum += place.new.len() as isize - place.range.len() as isize;
        forward &= sum <= 0;
        backward &= sum >= 0;
    }
    let bytes = text.into_bytes();
    let bytes = if forward {
        shrink(bytes, places)
    } else if backward {
        grow(bytes, places)
    } else {
        fresh(&bytes, places)
    };
    // 换上的都是整个的字、切在字的边界上（`locate` 找出来的段落在字的边界上），拼出来的一定是 UTF-8；万一不是，照不严格的解。
    String::from_utf8(bytes).unwrap_or_else(|e| String::from_utf8_lossy(e.as_bytes()).into_owned())
}

/// 从前往后拼（写的位置不超过读的位置），最后截短。
fn shrink(mut bytes: Vec<u8>, places: &[Place]) -> Vec<u8> {
    let (mut write, mut read) = (0, 0);
    for place in places {
        let keep = place.range.start - read;
        bytes.copy_within(read..place.range.start, write);
        write += keep;
        bytes[write..write + place.new.len()].copy_from_slice(place.new.as_bytes());
        write += place.new.len();
        moved(keep + place.new.len());
        read = place.range.end;
    }
    let end = bytes.len();
    bytes.copy_within(read..end, write);
    write += end - read;
    moved(end - read);
    bytes.truncate(write);
    bytes
}

/// 先加长到最后的长度，从后往前拼（写的位置不低于读的位置）。
fn grow(mut bytes: Vec<u8>, places: &[Place]) -> Vec<u8> {
    let old = bytes.len();
    let added: usize = places.iter().map(|p| p.new.len()).sum();
    let removed: usize = places.iter().map(|p| p.range.len()).sum();
    let total = old - removed + added;
    bytes.resize(total, 0);
    moved(total - old);
    let (mut write, mut read) = (total, old);
    for place in places.iter().rev() {
        let keep = read - place.range.end;
        bytes.copy_within(place.range.end..read, write - keep);
        write -= keep;
        write -= place.new.len();
        bytes[write..write + place.new.len()].copy_from_slice(place.new.as_bytes());
        moved(keep + place.new.len());
        read = place.range.start;
    }
    // 第一处前面的那一段原样在原处（这时 `write == read`）。
    bytes
}

/// 两种都有、中途会追上的：另写一份。
fn fresh(bytes: &[u8], places: &[Place]) -> Vec<u8> {
    let added: usize = places.iter().map(|p| p.new.len()).sum();
    let removed: usize = places.iter().map(|p| p.range.len()).sum();
    let mut out = Vec::with_capacity(bytes.len() - removed + added);
    let mut read = 0;
    for place in places {
        out.extend_from_slice(&bytes[read..place.range.start]);
        out.extend_from_slice(place.new.as_bytes());
        moved(place.range.start - read + place.new.len());
        read = place.range.end;
    }
    out.extend_from_slice(&bytes[read..]);
    moved(bytes.len() - read);
    out
}

#[cfg(test)]
mod tests;
