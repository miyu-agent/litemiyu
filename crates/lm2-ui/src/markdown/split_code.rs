//! 流式切口切在没收尾的围栏代码块中间（`split.rs` 的一部分，拆出来免得那一份超过 500 行）。

use super::{Renderer, Resume, Spot, Watch, line_start};

/// 最后一块是顶层一个没收尾的围栏代码块时，在它里面能切的最后一处（2026-11-28 帮手八十七，S3）：切在一行代码的开头，
/// 这一行以前的代码行定下来。拿得准的理由：围栏里不认任何行内语法，一行代码排成什么样只看这一行自己和着色器走到这一行开头
/// 时的状态（着色器只往前走）；后面来的字能改的只有「围栏在哪一行收尾」，收尾那一行和它以后的行，改不到前面。不定的：
/// 最后一行（可能还没写完；代码块排的时候去掉末尾的换行，末尾的空行要等后面来了字才画）。代码块开头时排版的状态不干净的
/// （在引用、列表、`<details>` 里，有开着的标签）不切。
pub(super) fn code_spot(r: &Renderer, watch: &Watch, text: &str, seeded: usize) -> Option<Spot> {
    let open = watch.code.filter(|open| open.clean)?;
    let block = &text[open.line..];
    let fence = &block[..line_start(block, 1)?];
    (1..r.code_ends.len()).rev().find_map(|k| {
        // 定下来的最后一行不是空行：代码块排的时候去掉末尾的空行，后面要是只来了空行（或者收尾的围栏），整段排时这一行
        // 也会被去掉。
        let (end, state, empty) = r.code_ends[k - 1];
        let lines = end.checked_sub(seeded).filter(|&n| n > 0)?;
        if empty || r.out.get(end - 1)?.is_blank() {
            return None;
        }
        Some(Spot {
            at: open.line + line_start(block, 1 + k)?,
            lines,
            details_seen: r.details_seen,
            style_seq: r.style_seq,
            resume: Some(Resume {
                fence: fence.to_string(),
                state,
            }),
        })
    })
}

/// 顶层一个开着的围栏代码块：开头那一行从第几个字节起，开头时排版的状态干不干净。
#[derive(Debug, Clone, Copy)]
pub(super) struct Open {
    pub(super) line: usize,
    pub(super) clean: bool,
}
