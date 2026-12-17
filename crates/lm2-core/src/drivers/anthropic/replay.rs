//! 哪几条回答的思考块回传（CT-7a1，[`Replay`]），`encode.rs` 照它写。

use lm2_json::raw::fields;

use crate::drivers::Frame;

/// 哪几条回答的思考块回传（CT-7a1）。签名绑着产生它时的 `system`、`tools` 和前面的消息，这几样变了的回传了整个请求被拒；
/// 官方允许从最前面连续去掉一段，或者全部去掉，不能只去掉中间的。所以照带思考块的回答的先后（编出来的先后）数，去掉最前面
/// 的 `below` 条的思考块，别的照原样回传。
///
/// 一条回答「过期」：它记的指纹（`bound`）和这一次的不一样，或者没有记（以前的程序写的，当成未知）；或者它是压缩以前产生的
/// （[`Frame::stale_upto`]）。过期的照理是最前面连续的一段（换了系统提示、工具以后产生的回答都记着新的指纹）；`below` 是
/// 最后一条过期的再加一，所以万一不连续，夹在中间没过期的也一起去掉，仍旧是最前面连续的一段（夹在中间的那几条产生时，它
/// 前面过期的那几条已经去掉了，之后要留的那几条产生时同样，前后一致）。一条回答记着 `alone`（产生它的请求一个思考块都没带，
/// 签名对不上被拒以后重发的）：它前面的全部去掉。[`Frame::drop_thinking`] 的一个都不回传。
#[derive(Clone, Debug)]
pub(super) struct Replay<'b> {
    /// 这一次的指纹（带引号，同记录里的原文）。
    bound: &'b [u8],
    stale_upto: Option<u64>,
    /// 定下的去掉前几条；`None` 是头一遍还没定：过期的去掉、没过期的留。
    below: Option<usize>,
    /// 走过了几条带思考块的回答。
    n: usize,
    /// 照走过的算，该去掉前几条。
    want: usize,
    /// 这一遍留下的头一条是第几条。
    first_kept: Option<usize>,
}

impl<'b> Replay<'b> {
    pub(super) fn new(frame: &Frame<'_>, bound: &'b [u8]) -> Replay<'b> {
        Replay {
            bound,
            stale_upto: frame.stale_upto,
            below: frame.drop_thinking.then_some(usize::MAX),
            n: 0,
            want: 0,
            first_kept: None,
        }
    }

    /// 头一遍走完以后定下的：从头去掉 `want` 条。
    pub(super) fn settled(&self, walked: &Replay<'_>) -> Replay<'b> {
        Replay {
            below: Some(self.below.unwrap_or(walked.want)),
            ..self.clone()
        }
    }

    /// 这一遍做的和定下的不一样：留下了定下要去掉的。
    pub(super) fn differs(&self, settled: &Replay<'_>) -> bool {
        self.first_kept
            .is_some_and(|k| k < settled.below.unwrap_or_default())
    }

    /// `bound`、`seen`、`alone` 是这条回答记的那几格（原文）。
    fn stale(&self, bound: Option<&[u8]>, seen: Option<&[u8]>) -> bool {
        if bound != Some(self.bound) {
            return true;
        }
        let Some(upto) = self.stale_upto else {
            return false;
        };
        seen.and_then(|v| std::str::from_utf8(v).ok()?.parse::<u64>().ok())
            .is_none_or(|seen| seen <= upto)
    }

    /// 走到一条回答（`raw` 是日志里那一行）：`thinks` 是它有要回传的思考块。交回它的思考块回传不回传。
    pub(super) fn keep(&mut self, raw: &[u8], thinks: bool) -> bool {
        let (mut bound, mut seen, mut alone) = (None, None, false);
        // 编码前已经认过这一行（`common::line`），这里读不懂的当没记。
        let _ = fields(raw, &mut |key, v| {
            match key {
                "bound" => bound = Some(v),
                "seen" => seen = Some(v),
                "alone" => alone = v == b"true",
                _ => {}
            }
            Ok(())
        });
        if alone {
            self.want = self.want.max(self.n);
        }
        if !thinks {
            return true;
        }
        let (i, stale) = (self.n, self.stale(bound, seen));
        self.n += 1;
        if stale {
            self.want = self.want.max(i + 1);
        }
        let keep = match self.below {
            Some(below) => i >= below,
            None => !stale,
        };
        if keep {
            self.first_kept.get_or_insert(i);
        }
        keep
    }
}
