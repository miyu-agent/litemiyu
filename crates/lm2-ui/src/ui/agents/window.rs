//! 子代理状态行的窗口（2026-11-28，项目主人：派了十几个子代理，焦点 `↓` 到列出来的最后一个就下不去了）：子代理多于
//! `layout.agent_rows` 时这一块能滚。主会话那一行钉在最上面不滚（它是回主会话的入口）；子代理和两行提示（「上面还有
//! N 个」「还有 N 个」）一共占 `agent_rows + 1` 行，同原来「列满再收一行」占的一样多：只有下面没画的时候画满
//! `agent_rows` 个、下面写「还有 N 个」；滚到最底下画满 `agent_rows` 个、上面写「上面还有 N 个」；在中间两行提示都写，
//! 子代理少画一个。`agent_rows` 是 1、在中间时放不下两行提示：只写下面那一行（上面那几个靠主会话那一行下面接着往上走）。
//!
//! 只是算：给一共几个、最多画几个、上一帧从第几个画起、要摆进窗口里的是第几个，交回这一帧画哪一段。

/// 这一帧画哪一段子代理（照列着的先后，从 0 数）。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Window {
    /// 画的第一个。
    pub start: usize,
    /// 画到这一个为止（不含）。
    pub end: usize,
    /// 写不写「上面还有 N 个」那一行（N 是 `start`）。
    pub above_row: bool,
    /// 下面没画的有几个，大于 0 时写「还有 N 个」那一行。
    pub below: usize,
}

#[cfg(test)]
impl Window {
    /// 画了几个子代理。
    pub fn shown(&self) -> usize {
        self.end - self.start
    }
}

/// 从第 `start` 个画起（超了的限到最后一屏）：画几个、写不写两行提示。
fn from(total: usize, most: usize, start: usize) -> Window {
    if total <= most {
        return Window {
            start: 0,
            end: total,
            above_row: false,
            below: 0,
        };
    }
    // 一个都画不下（`agent_rows` 配成 0）：只写「还有 N 个」，同原来。
    if most == 0 {
        return Window {
            start: 0,
            end: 0,
            above_row: false,
            below: total,
        };
    }
    // `total > most >= 1`：最后一屏从 `total - most` 画起。
    let start = start.min(total - most);
    let (above_row, shown) = if start == 0 || start == total - most {
        // 只有一行提示：画满 `most` 个。
        (start > 0, most)
    } else if most >= 2 {
        // 两行提示都写：少画一个。
        (true, most - 1)
    } else {
        // 只能画一行（`most` 是 1）：只写下面那一行提示。
        (false, 1)
    };
    let end = (start + shown).min(total);
    Window {
        start,
        end,
        above_row,
        below: total - end,
    }
}

/// 这一帧画哪一段：照上一帧的 `top` 画；`aim` 是要摆进窗口里的那一个（焦点所在的、正在看的；只在它换了的那一帧给），
/// 在上面就滚到它在第一个，在下面就滚到它在最后一个，在窗口里不动。越界的 `aim` 不管。
pub fn window(total: usize, most: usize, top: usize, aim: Option<usize>) -> Window {
    let mut w = from(total, most, top);
    let Some(aim) = aim.filter(|a| *a < total) else {
        return w;
    };
    if most == 0 {
        return w;
    }
    if aim < w.start {
        w = from(total, most, aim);
    }
    // 往下一个一个挪（窗口里画几个跟着从哪画起变，不能一步算出来）；挪到最后一屏为止，最多挪 `total` 次。
    let last = total.saturating_sub(most);
    while aim >= w.end && w.start < last {
        w = from(total, most, w.start + 1);
    }
    w
}

#[cfg(test)]
mod tests {
    use super::{Window, window};

    fn w(start: usize, end: usize, above_row: bool, below: usize) -> Window {
        Window {
            start,
            end,
            above_row,
            below,
        }
    }

    #[test]
    fn no_more_than_fits_draws_them_all_without_hints() {
        assert_eq!(window(0, 5, 0, None), w(0, 0, false, 0), "一个都没有");
        assert_eq!(window(1, 5, 3, Some(0)), w(0, 1, false, 0), "只有一个");
        assert_eq!(window(5, 5, 9, Some(4)), w(0, 5, false, 0), "正好放满");
    }

    #[test]
    fn at_the_top_draws_the_limit_and_says_how_many_more_below() {
        // 同原来：列满 5 个，下面「还有 N 个」。
        assert_eq!(window(6, 5, 0, None), w(0, 5, false, 1));
        assert_eq!(window(20, 5, 0, Some(4)), w(0, 5, false, 15));
    }

    #[test]
    fn moving_down_past_the_window_scrolls_one_at_a_time_and_stops_at_the_last() {
        let total = 20;
        let mut top = 0;
        let mut seen = Vec::new();
        for aim in 0..total {
            let got = window(total, 5, top, Some(aim));
            assert!(
                got.start <= aim && aim < got.end,
                "第 {aim} 个在窗口里：{got:?}"
            );
            // 占的行数不变：子代理加上提示行一共 6 行。
            let rows = got.shown() + usize::from(got.above_row) + usize::from(got.below > 0);
            assert_eq!(rows, 6, "第 {aim} 个：{got:?}");
            top = got.start;
            seen.push(got);
        }
        assert_eq!(seen[5], w(2, 6, true, 14), "过了第一屏：两行提示，画 4 个");
        assert_eq!(
            seen[19],
            w(15, 20, true, 0),
            "最后一屏：画满 5 个，只有上面的提示"
        );
        // 往回一路走到第一个。
        for aim in (0..total).rev() {
            let got = window(total, 5, top, Some(aim));
            assert!(
                got.start <= aim && aim < got.end,
                "往回第 {aim} 个：{got:?}"
            );
            top = got.start;
        }
        assert_eq!(top, 0);
    }

    #[test]
    fn an_aim_inside_the_window_does_not_move_it() {
        let got = window(20, 5, 7, Some(9));
        assert_eq!(got, w(7, 11, true, 9));
    }

    #[test]
    fn a_top_past_the_end_is_held_to_the_last_screen() {
        assert_eq!(window(8, 5, 99, None), w(3, 8, true, 0));
        // 列表变短了：从原来那一个画起会越过头，限到最后一屏。
        assert_eq!(window(6, 5, 4, Some(5)), w(1, 6, true, 0));
        assert_eq!(window(2, 5, 4, None), w(0, 2, false, 0), "变得放得下了");
    }

    #[test]
    fn an_aim_out_of_range_is_ignored() {
        assert_eq!(window(7, 5, 1, Some(7)), w(1, 5, true, 2));
        assert_eq!(window(0, 5, 3, Some(0)), w(0, 0, false, 0));
    }

    #[test]
    fn tiny_limits_still_reach_every_one() {
        // `agent_rows` 是 0：同原来，只写「还有 N 个」。
        assert_eq!(window(3, 0, 2, Some(2)), w(0, 0, false, 3));
        // `agent_rows` 是 1：一次画一个，在中间只写下面的提示。
        for aim in 0..4 {
            let got = window(4, 1, 0, Some(aim));
            assert_eq!((got.start, got.end), (aim, aim + 1), "{got:?}");
            let rows = got.shown() + usize::from(got.above_row) + usize::from(got.below > 0);
            assert_eq!(rows, 2, "{got:?}");
        }
        // `agent_rows` 是 2：中间画一个、两行提示。
        assert_eq!(window(5, 2, 0, Some(2)), w(2, 3, true, 2));
    }
}
