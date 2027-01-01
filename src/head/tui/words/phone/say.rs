//! 只有手机应用和别的图形界面看得到的几句。写法同 `tui/tx.rs`。属于 head 层。

use crate::base::fmt::{self, Arg};
use crate::head::tui::{opt, words};

include!("../../tx_list.rs");

words! {
    // 和主程序的清单一样。
    {
        zh "zh"
        en "en"
    }
    {
        // 模型分级的一档没有填模型。
        NO_TIER
        // 会话的几种方法出的错。
        BAD_VALUE UNDONE_TURN FAR_TURN NO_JOB
        // 会话的上下文窗口能设多大：`%` 是最小、最大的。
        WINDOW_RANGE
        // `/loop` 每隔多久一次；没有在进行的一轮。
        EVERY NOT_RUNNING
        // 停下了的子代理。
        AGENT_OVER
        // 正忙的时候说的一句，要收回的时候已经发送、已经退回了。
        NOT_WAITING
        // 配置程序半路没了；它不是同一版，应当是哪一版。
        CONFIG_STOPPED OTHER_VERSION
    }
    {
        // 没有模型、地址、密钥，先后同 `words::LACKS`。
        LACKS { LACK_MODEL LACK_URL LACK_KEY }
    }
    {}
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_languages_are_the_same_as_in_the_main_program() {
        assert_eq!(CHOICES, crate::head::tui::tx::CHOICES);
        for (i, name) in NAMES.iter().enumerate() {
            let places = |s: &str| s.matches('%').count();
            assert!(WORDS.iter().all(|w| !w[i].is_empty() && places(w[i]) == places(WORDS[0][i])), "{name}");
        }
    }
}
