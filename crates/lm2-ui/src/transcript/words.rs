//! 旁白里的几句话怎么拼：收尾行后面的本轮用量，撤销点开以后停了几个任务。字在配置里，这里只管拼。

use crate::compat::event::Undid;

use crate::config::{Texts, UndoTexts};
use crate::core::Usage;

/// 撤销点开以后最后那一行：`已停止 1 个任务`。没有的是 `None`（Miyu 终端 `transcript/words.rs::undo_counts`）。
pub fn undo_counts(undid: &Undid, texts: &UndoTexts) -> Option<String> {
    (undid.jobs > 0).then(|| {
        texts
            .stopped_jobs
            .replace("{count}", &undid.jobs.to_string())
    })
}

/// 一轮做完的收尾行（打头的符号以后的字）：做完的时刻 `time`、端点、模型、用时 `took`，接着本轮用量那一截 `usage`
/// （[`turn_usage`]）、出字的速度（[`super::speed::rate`]）。终端的正文和 Android 上 ACP 报的这一轮的用量明细（`remote/usage.rs`）
/// 都照这一份写。
pub(crate) fn done_text(
    texts: &Texts,
    (time, endpoint, model, took): (&str, &str, &str, std::time::Duration),
    usage: &str,
    speed: &super::speed::Speed,
) -> String {
    let text = texts
        .done
        .replace("{endpoint}", endpoint)
        .replace("{model}", model)
        .replace("{elapsed}", &crate::meter::seconds(took))
        .replace("{time}", time);
    let rate = super::speed::rate(speed, texts);
    text + usage + &rate
}

/// 收尾行后面那一截：本轮用量（输入加输出）和命中率（命中 ÷ 输入）；这一轮一次模型都没调成的是空的
/// （`tui.md`「正文」第 4 条）。
pub(crate) fn turn_usage(usage: &Usage, texts: &Texts) -> String {
    let input = usage.input();
    if input == 0 {
        return String::new();
    }
    texts
        .done_usage
        .replace("{tokens}", &crate::meter::short(input + usage.output))
        .replace(
            "{percent}",
            &crate::meter::hit_rate(usage.cache_read, input),
        )
}
