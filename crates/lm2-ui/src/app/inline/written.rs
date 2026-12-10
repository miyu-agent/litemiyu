//! 还在写的那一段回答，原文里已经写完的那几块到哪（`inline.rs` 的 `settled_rows` 照它认前几行定下来了；行数满了从
//! `inline.rs` 挪出来）。

/// Markdown 原文里已经写完的那几块到第几个字节：最后一个完整的空行为止。围栏代码（三个反引号、三个波浪号起头的）里面的
/// 空行不算：代码还没写完，它的下边框要等围栏关上才定。一块都没写完的是 0。
pub(super) fn written(text: &str) -> usize {
    let mut done = 0;
    // 开着的围栏用的什么记号：围栏里面的空行不算。
    let mut fence: Option<char> = None;
    let mut at = 0;
    for line in text.split_inclusive('\n') {
        at += line.len();
        // 最后一行还没写完（没有换行）：不看。
        if !line.ends_with('\n') {
            break;
        }
        let trimmed = line.trim_start();
        let marker = ['`', '~']
            .into_iter()
            .find(|mark| trimmed.starts_with(&mark.to_string().repeat(3)));
        match (fence, marker) {
            (None, Some(mark)) => fence = Some(mark),
            (Some(open), Some(mark)) if open == mark => fence = None,
            (None, None) if trimmed.trim().is_empty() => done = at,
            _ => {}
        }
    }
    done
}
