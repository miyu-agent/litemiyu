//! `mi mcp` 的文案：有哪几句。写法和主程序的一样（`head/tui/tx.rs`），每一种语言的字在 `say/` 里各占一个文件。属于 mcp 层。给模型看的那些不在这里，它们不随界面的语言变。

use crate::base::fmt::{self, Arg};
use crate::head::tui::{opt, words};

include!("../head/tui/tx_list.rs");

words! {
    // 和主程序的清单一样。
    {
        zh "zh"
        en "en"
    }
    {
        // 列表：登录了没有；一个也没有；写错了的（`%` 是第几行、为什么）；怎样登录。
        IN OUT
        ;
        // 配置程序里写的：在本机运行、有几件工具、还没有列过。
        HERE HOLDS UNREAD
        NONE LOCAL TOKEN EXPIRED OFF BAD HOW
        // 还没有开始就知道登录不了的，`%` 是服务的名称；`WRONG` 的后两个是第几行、为什么。
        NO_SUCH IS_LOCAL HAS_TOKEN PLAIN WRONG
        // 登录：在问；令牌管的不只是这个服务；打开浏览器（`%` 是登录服务、网址）；怎样贴；贴的不对；好了；没有成（名称、为什么）。
        ASKING WIDER OPEN PASTE NOT_THIS DONE FAILED
        // 浏览器里的一页。
        PAGE_DONE PAGE_FAILED PAGE_OTHER
        // 为什么没有成。
        NO_LOGIN NO_ABOUT BAD_RESOURCE UNSAFE NO_SERVER OTHER_ISSUER LACKS NO_PKCE NO_CLIENT NO_SECRET NOT_REGISTERED NEW_ISSUER BAD_ISS DENIED NO_CODE BAD_REPLY MOVED NO_PORT NO_RANDOM NO_TLS NOT_SAVED NOT_READ BROKEN
        // 退出登录。
        LEFT NOT_IN NOT_TOLD
    }
    {
        ;
        USAGE { USE USE_LIST USE_LOGIN USE_LOGOUT }
    }
    {}
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 语言和主程序的一样，先后也一样；每一种语言的占位一样多，分单数、复数的每一种写法里都一样。
    #[test]
    fn every_language_has_the_same_places_to_fill() {
        assert_eq!(CHOICES, crate::head::tui::tx::CHOICES);
        for (i, name) in NAMES.iter().enumerate() {
            let places = |s: &str| s.matches('%').count();
            assert!(WORDS.iter().flat_map(|w| w[i].split('|')).all(|s| places(s) == places(WORDS[0][i]) && !s.is_empty()), "{name}");
        }
    }
}
