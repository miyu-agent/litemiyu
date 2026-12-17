//! 旧日志里问过人的两样读回来以后正文里写什么（原来是提问的抽屉，蓝图 `tui.md`「确认和提问的抽屉」，设计 13 第四节）：模型问人的
//! 几道题答了的写「你回答了 N 个问题」那一块（[`report`]），问过人的确认不允许的写那一行（[`denied`]）。2026-12-14 起模型不再
//! 问人（CT-3b 删了 `ask_user`），抽屉的交互（选、勾、写、交）一起删了，旧会话里的问答只照原样显示、不能再答；确认的那一半
//! 2026-12-05 随「把别的 agent 当模型」一起去掉了（RM-1）。

mod asks;
mod event;
mod report;
mod texts;

pub use asks::Asks;
pub use event::{Answer, Answered, Asked, Decided, Decision};
pub use report::{Report, answer_lead, denied, report};
pub use texts::Texts;

#[cfg(test)]
mod tests;
