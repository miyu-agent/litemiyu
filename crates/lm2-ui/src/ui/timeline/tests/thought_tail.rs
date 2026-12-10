//! 思考的预览只展开、折最后那几行（`step.rs` 的 `thought_tail`）：和整段展开制表符以后再取最后几行（原来的写法）一样，
//! 带制表符、控制字符、图格字、很长的一行、空行。

use super::super::step::thought_tail;
use crate::input::tail_pieces;

#[test]
fn the_thought_preview_folds_only_its_last_lines_the_same_way() {
    let texts = [
        "一\n二\n三\n四\n五\n六\n七",
        "a\tb\tc\n\tindented\n\n\nlast\twith\ttabs",
        &"很长的一行".repeat(60),
        "x\n\u{1}control\u{7f}\n末行",
        "前\u{10EEEE}\u{0301}\n吃掉换行？\n后",
        "\n\n只有空行\n\n",
        "🏴\u{E0067}\u{E0062}\u{E007F}旗\n一\n二",
        "",
    ];
    for text in texts {
        for (width, rows) in [(10u16, 3usize), (40, 5), (3, 8), (80, 1)] {
            let want = tail_pieces(&crate::tabs::expand(text, 4), width, rows);
            assert_eq!(
                thought_tail(text, 4, width, rows),
                want,
                "{text:?} 宽 {width} 留 {rows} 行"
            );
        }
    }
}
