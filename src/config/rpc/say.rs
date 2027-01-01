//! 从 ACP 改配置时，配置程序里没有现成的几句话。写法同 `config/say.rs`。属于 config 层。

use crate::base::fmt::{self, Arg};
use crate::head::tui::{opt, words};

include!("../../head/tui/tx_list.rs");

words! {
    // 和主程序的清单一样。
    {
        zh "zh"
        en "en"
    }
    {
        // 界面语言那一项的说明。
        LANGUAGE_IS
        // 不收的：不在名单里的一项，没有的预设，不该有控制字符的字，写提示词的两格。
        NO_SETTING NO_PRESET BAD_TEXT BAD_PROMPT
        // 没有的供应商、模型；接口、输入类型、思考强度应为哪几种；密钥和环境变量只能给一个；看不了图的模型；连接成功了的是哪一家；没有接口地址；共用的配置里的一家删不了。
        NO_VENDOR NO_MODEL BAD_DRIVER BAD_INPUTS BAD_LEVEL ONE_KEY LONG_NAME NOT_LISTED WORKS NO_ADDRESS SHARED
        // 模型分级：一档里又填了一档；用一档时，那一档没有填模型，它的模型看不了图。
        NOT_TIER TIER_UNSET TIER_BLIND
        // 预设的窗：参数不对，基于无功能新建时的标题，在工具页关闭了的一样后面写的，全开全关的按钮。
        BAD_VALUE NEW_BARE TOOL_OFF TOGGLE_ALL
        // 没有的技能、工具。
        NO_SKILL NO_TOOL
    }
    {}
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
