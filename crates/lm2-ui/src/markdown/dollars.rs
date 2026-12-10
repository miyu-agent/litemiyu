//! 别的公式写法换成 `$`（蓝图「她的回答：Markdown」第 5 条，2026-10-19 项目主人）：她常写 `\[…\]`、`\(…\)`，CommonMark
//! 把 `\[` 当转义的 `[`，原来照字写出来。解析以前换成 `$$…$$`、`$…$`；代码块、行内代码里的不动；没收尾的（回答还在流）
//! 不换，照字写到收尾那一刻。链接地址 `](…)` 里的 `$` 转义成 `\$`：不然和链接文字里的 `$` 凑成一对行内公式，链接拆坏
//! （2026-10-26 项目主人报：`[…-$0.11.html](/…-$0.11.html)` 照原样露出来）。

use std::borrow::Cow;

/// 开着的代码块的围栏（`` ` `` 或 `~`，几个）；不在代码块里是 `None`。照这里自己认的围栏（一行去掉开头的空白以后是三个以上的
/// 同一种记号），不照 CommonMark：缩进四格的 `` ``` `` 这里也算。
pub type Fence = Option<(char, usize)>;

/// 换好的字；没有这两种写法的原样交回。
pub fn dollars(text: &str) -> Cow<'_, str> {
    dollars_from(text, None)
}

/// 同 [`dollars`]，`text` 开头时围栏照 `fence`（回答流着时后一截接着前一截认，`split.rs`）。
pub fn dollars_from(text: &str, mut fence: Fence) -> Cow<'_, str> {
    let in_link = text.contains("](") && text.contains('$');
    if !text.contains("\\[") && !text.contains("\\(") && !in_link {
        return Cow::Borrowed(text);
    }
    let mut out = String::with_capacity(text.len());
    let mut prose = String::new();
    for line in text.split_inclusive('\n') {
        if prose_line(&mut fence, line) {
            prose.push_str(line);
        } else {
            out.push_str(&swap(&std::mem::take(&mut prose)));
            out.push_str(line);
        }
    }
    out.push_str(&swap(&prose));
    Cow::Owned(out)
}

/// 照先后走到 `line`（带着行尾的换行）：围栏开了、收了跟着改 `fence`；交回这一行是不是代码块外面的字（换写法只换这些行，
/// 围栏那一行自己不算）。
pub fn prose_line(fence: &mut Fence, line: &str) -> bool {
    match (*fence, fence_mark(line)) {
        (Some((c, n)), Some((m, k))) if m == c && k >= n && line.trim().len() == k => {
            *fence = None;
            false
        }
        (Some(_), _) => false,
        (None, Some(open)) => {
            *fence = Some(open);
            false
        }
        (None, None) => true,
    }
}

/// 这一行是代码块的围栏：（`` ` `` 或 `~`，几个）。
fn fence_mark(line: &str) -> Option<(char, usize)> {
    let t = line.trim_start();
    let c = t.chars().next().filter(|c| *c == '`' || *c == '~')?;
    let n = t.chars().take_while(|x| *x == c).count();
    (n >= 3).then_some((c, n))
}

/// 一段不在代码块里的字：行内代码照原样跳过，`\\` 是转义的反斜杠，`\[…\]` 换成 `$$…$$`、`\(…\)` 换成 `$…$`。
fn swap(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    // 后面已经找过、确定没有 `\]`、`\)` 的（2026-11-28 帮手八十七：上千个不收尾的 `\(` 每个都往后找到末尾，平方）：
    // `rest` 只往后走，这一处后面没有，再往后也没有，不再找。
    let mut unclosed = [false; 2];
    while let Some(c) = rest.chars().next() {
        if c == '`' {
            let run = rest.chars().take_while(|x| *x == '`').count();
            let ticks = &rest[..run];
            let end = rest[run..].find(ticks).map(|i| run + i + run);
            let take = end.unwrap_or(run);
            out.push_str(&rest[..take]);
            rest = &rest[take..];
            continue;
        }
        // 链接地址：到 `)` 或空白为止，`$` 转义（地址里转义照常认，打开的还是原来的路径）。
        if let Some(after) = rest.strip_prefix("](") {
            let end = after
                .find(|c: char| c == ')' || c.is_whitespace())
                .unwrap_or(after.len());
            out.push_str("](");
            out.push_str(&after[..end].replace('$', "\\$"));
            rest = &after[end..];
            continue;
        }
        if let Some(after) = rest.strip_prefix("\\\\") {
            out.push_str("\\\\");
            rest = after;
            continue;
        }
        let pair = [("\\[", "\\]", "$$"), ("\\(", "\\)", "$")]
            .into_iter()
            .enumerate()
            .find(|(_, (open, _, _))| rest.starts_with(open));
        let found = pair.and_then(|(k, (open, close, dollar))| {
            let at = (!unclosed[k])
                .then(|| rest[open.len()..].find(close))
                .flatten();
            unclosed[k] |= at.is_none();
            Some((open, close, dollar, at?))
        });
        if let Some((open, close, dollar, at)) = found {
            let inner = &rest[open.len()..open.len() + at];
            let inner = if dollar == "$" { inner.trim() } else { inner };
            out.push_str(dollar);
            out.push_str(inner);
            out.push_str(dollar);
            rest = &rest[open.len() + at + close.len()..];
            continue;
        }
        out.push(c);
        rest = &rest[c.len_utf8()..];
    }
    out
}

#[cfg(test)]
mod tests;
