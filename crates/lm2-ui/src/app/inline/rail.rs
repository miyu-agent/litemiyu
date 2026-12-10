//! 印在 shell 里时另外办的两样（SH-5，2026-12-04 项目主人让和 Miyu 终端互通）：时间线里点开的一步左边画竖线，链接记下位置
//! （`shellhook/osc8.rs` 照它把标题标成可点）。全屏界面不走这里。

use ratatui::text::{Line, Span};

use crate::ui::rows::{Ctx, Row};

/// 排好的几行，和前几行已经定下来。
pub struct Laid {
    /// 行，从上到下。
    pub lines: Vec<Line<'static>>,
    /// 前几行不会再变：可以印进终端的滚动历史。后面的还会变（进行中的时间线、还在写的那一段的末尾、末尾转着的），
    /// 留在活动区里（坑 P3、P17）。
    pub settled: usize,
    /// 每一行里的链接（[`Links`]，和 `lines` 一一对应）：印的时候标题标成可点（SH-5）。
    pub links: Vec<Links>,
}

/// 这一行只有空白。
pub(super) fn blank(line: &Line<'_>) -> bool {
    line.spans.iter().all(|span| span.content.trim().is_empty())
}

/// 一行里的链接：从这一行左边第几列起、到第几列（不含）、地址。
pub type Links = Vec<(u16, u16, String)>;

/// 一行里的链接，列从这一行的左边算（[`Row::links`] 从内容开头算）。
pub fn links(row: &Row) -> Links {
    row.links
        .iter()
        .map(|(from, to, url)| {
            (
                row.content_x.saturating_add(*from),
                row.content_x.saturating_add(*to),
                url.clone(),
            )
        })
        .collect()
}

/// 时间线里点开的一步（设置里思考照展开、点开的工具）：全屏界面整块铺底色，shell 里不铺（`shellhook/paint.rs`），左边没有
/// 线、上下各空一行，看着和前后断开（同 Miyu 终端 `shellhook/say/view.rs` 的 `railed`）。铺底色的那几行里，内容前面那两格
/// 缩进画成和预览一样的暗色竖线（预览的竖线也在这一列，内容照旧从同一列起）；只为铺底色垫的上下空行（一块铺底色的行里
/// 头一个空行、末尾的空行）不要，内容里的空行留着、照样画竖线。
pub fn railed(rows: Vec<Row>, ctx: &Ctx) -> Vec<Row> {
    let mut out: Vec<Row> = Vec::with_capacity(rows.len());
    // 这一块铺底色的行里见过空行没有（头一个是垫在上面的）。
    let mut padded = false;
    let count = rows.len();
    let shaded: Vec<bool> = rows.iter().map(|row| row.shade).collect();
    for (k, mut row) in rows.into_iter().enumerate() {
        if !row.shade {
            padded = false;
            out.push(row);
            continue;
        }
        let empty = row.line.spans.iter().all(|s| s.content.trim().is_empty());
        let last = k + 1 == count || !shaded[k + 1];
        if empty && (!padded || last) {
            padded = true;
            continue;
        }
        // 点开的内容：缩进两格（`ui/timeline` 的 `block`），在两格槽后面。
        if row.content_x > ctx.content_x()
            && let Some(lead) = row.line.spans.get_mut(2)
            && lead.content == "  "
        {
            *lead = Span::styled(
                format!("{} ", ctx.config.timeline.line),
                crate::theme::dim(),
            );
        }
        out.push(row);
    }
    out
}
