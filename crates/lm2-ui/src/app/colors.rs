//! 终端回了它的颜色（`theme/answer.rs`）：一轮答完了换成照它们挑的那一套，记下来，下次起来第一帧就照它画。

use super::App;
use crate::theme::{self, Rgb, Which};

impl App {
    /// 终端回了一句颜色。一轮答完了（底色到了）、和原来的不一样，换色、重画（换代数变了，缓存的行照新颜色重排），记进
    /// 状态目录；记不下来的弹一句提示，颜色照换。
    ///
    /// 回话本身不算屏幕上变了（`quiet.rs`）：颜色真的换了（换代数变了）才记下要重画（[`super::recolor::Recolor::take_repaint`]，
    /// 照平常的节拍画，不当按键那样急着画）；重问（`recolor.rs`）答的和现在一样的不重画。`/color` 那一轮答完了在正文里写一行。
    pub fn terminal_color(&mut self, which: Which, rgb: Rgb) {
        let before = theme::generation();
        let answered = theme::answered(which, rgb);
        if theme::generation() != before {
            self.recolor.repaint = true;
        }
        if let Some(outcome) = self.recolor.heard(which, answered.is_some()) {
            self.color_outcome(outcome);
        }
        let Some(recorded) = answered else {
            return;
        };
        // 应急模式换色、不记（什么都不写盘）。
        if self.rescue.is_some() {
            return;
        }
        let Some(path) = theme::record::path() else {
            return;
        };
        match theme::record::write(&path, recorded) {
            // 颜色记下了：照它现算的那一套也记下（TM-1），只在颜色真的变了时走到这里，一次。
            Ok(()) => theme::keep_generated(),
            Err(error) => {
                let texts = self.config.text();
                let text = texts
                    .colors_not_recorded
                    .replace("{error}", &texts.why(&error.to_string()));
                self.hint(text, false);
            }
        }
    }
}
