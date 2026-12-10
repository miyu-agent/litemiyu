//! 一步里每次画都要现算的几样记下来（帮手四十）：
//!
//! - 调工具的参数收齐、读成值以后，原文那一份不再留着（读成的值里什么都有；行缓存的指纹照原文的长度，长度记下来）。
//! - 编辑、写入标题后面的 `+N -M`、收起那一行的合计：照读成的值比一次记下，不再每画一次都把整份参数哈希一遍查缓存。
//! - 思考标题后面估的 token 数：接着上一次估到的地方往后数，流式时不再每帧把整段思考从头数一遍。

use std::cell::{Cell, OnceCell};

use super::steps::{Step, StepKind, ToolState};

/// 记下的几样。`Step` 复制时跟着复制（都是算出来的，和那一步的内容对得上）。
#[derive(Debug, Clone, Default)]
pub struct Kept {
    /// 参数的原文放掉了：它原来多长。
    args_len: Option<usize>,
    /// 照读成的参数比出来的加减行数（[`crate::diff::tally`]）。
    counts: OnceCell<Option<(usize, usize)>>,
    /// 思考估到哪了。
    tokens: Cell<crate::meter::Running>,
}

impl Step {
    /// 参数的原文多长（放掉了的照放掉时的长度）：行缓存的指纹照它。
    pub fn args_len(&self) -> usize {
        match &self.kind {
            StepKind::Tool { args, .. } => self.kept.args_len.unwrap_or(args.len()),
            StepKind::Thought { .. } | StepKind::Report { .. } => 0,
        }
    }

    /// 参数收齐、读成了值（`blocks.rs` 的 `close`）：原文不再要，放掉，只记长度。
    pub(super) fn leave_args(&mut self) {
        if let StepKind::Tool { args, .. } = &mut self.kind
            && self.kept.args_len.is_none()
        {
            let text = std::mem::take(args);
            self.kept.args_len = Some(text.len());
        }
    }

    /// 编辑、写入照参数比出来的加减行数（不是编辑、写入的是 `None`）：参数收齐以后比一次记下；还在写参数的现比（还没读成值）。
    pub fn diff_counts(&self) -> Option<(usize, usize)> {
        let StepKind::Tool { parsed, state, .. } = &self.kind else {
            return None;
        };
        if *state == ToolState::Preparing {
            return crate::diff::tally(parsed);
        }
        *self.kept.counts.get_or_init(|| crate::diff::tally(parsed))
    }

    /// 思考估了多少 token（同 [`crate::meter::estimate_tokens`] 估去掉首尾空白的整段）：思考的字只往后接，接着上一次数到的
    /// 地方往后数。字比上一次数到的短了（不会有，防着）的从头数。
    pub fn thought_tokens(&self) -> u64 {
        let StepKind::Thought { text } = &self.kind else {
            return 0;
        };
        let mut running = self.kept.tokens.get();
        if running.seen() > text.len() || !text.is_char_boundary(running.seen()) {
            running = crate::meter::Running::default();
        }
        running.feed(&text[running.seen()..]);
        self.kept.tokens.set(running);
        running.total()
    }
}

#[cfg(test)]
#[path = "step_cache/tests.rs"]
mod tests;
