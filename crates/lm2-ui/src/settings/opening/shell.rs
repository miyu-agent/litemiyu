//! 开头的「shell 集成」那一步（2026-11-30 项目主人定，帮手一百零五）：最后一步，选择预设后面、完成前面。说明下面两个选项：
//! 「安装到 <shell>」「跳过」，光标默认停在「跳过」上（这一步是开头里唯一会改程序自己的目录以外的文件的，一路回车的人不改 shell
//! 的配置）。选安装的当场装（命令行 `shellhook install` 同一条路，[`ShellStep::install`]）：装成了状态行照它的原话说装到了哪个
//! 文件，两个选项换成「下一步 →」；没装成的照它的原话说原因，留在这一步。选跳过的什么都不写。
//!
//! 这一步只在命令行那一边交了 [`ShellStep`]、问下来现在用的 shell 能装又还没装的时候出现（进开头时问一次）：已经装过的、
//! shell 集成请来的配置引导、认不出的 shell、bash 低于 4.4 的都不出现，进度那一行也没有这一步。
//!
//! Miyu 终端只做了底下列 shell、装、删的几个函数（`shellhook/setup.rs`，2026-10-23 项目主人要的「是否无缝集成至终端」），引导里
//! 那一步没有接上；它打算列出这台机器上找得到的每一种 shell、勾选着装。LiteMiyu 照项目主人这次定的：只问现在用的这一种，两个选项。
//!
//! Miyu 的 shell 集成也装在这种 shell 里、`miyu` 又还在的（2026-12-01 帮手一百二十九）：两份都接管回车，一句话会被发送两遍，原来
//! 选「安装到 zsh」只换来状态行里一大段「没有安装」和两条命令。现在那一项写明「停用 Miyu 的集成，安装到 zsh」，下面一句说为什么，
//! 选它照 `shellhook install --replace` 的路走；光标照旧默认停在「跳过」上。

use crate::term::event::{KeyCode, KeyEvent};

use super::super::{Settings, Tone};
use super::nav::{self, Nav};
use super::{Move, Opening};
use crate::config::texts;

/// 命令行那一边交过来的两件（`crates/lm2/src/cli/shellhook/opening.rs`）：全屏界面不认得命令行那一套，起全屏时交进来。
#[derive(Debug, Clone, Copy)]
pub struct ShellStep {
    /// 现在用的 shell 能装、还没装的：它的名字和要改的文件；不出现这一步的是 `None`。
    pub offer: fn() -> Option<ShellOffer>,
    /// 装进那一种 shell（第二个是要不要先停用 Miyu 的集成，同 `--replace`）：成了交回说的话，没成交回原因（一句一行）。
    pub install: fn(&str, bool) -> Result<String, String>,
}

/// 能装的那一种。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ShellOffer {
    /// shell 的名字：`fish`、`bash`、`zsh`。
    pub shell: String,
    /// 要改的文件，家目录写成 `~`。
    pub file: String,
    /// Miyu 的 shell 集成也装在这种 shell 里、`miyu` 又还在时，它在哪个文件（家目录写成 `~`）：安装那一项改成「停用 Miyu 的
    /// 集成，安装到 …」，下面说为什么（2026-12-01 帮手一百二十九）。没有的是 `None`，这一步和原来一样。
    pub other: Option<String>,
}

/// 这一步的样子。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ShellPick {
    /// 能装的那一种。
    pub offer: ShellOffer,
    /// 光标在第几行：0 安装、1 跳过。
    pub selected: usize,
    /// 装好了：只剩「下一步 →」。
    pub installed: bool,
}

texts! {
    /// 「shell 集成」那一步的字。
    #[derive(Debug, Clone)]
    pub struct ShellStepTexts {
        /// 标题。
        pub title: String,
        /// 说明：`{file}` 是要改的文件。
        pub sub: String,
        /// 「安装到 {shell}」。
        pub install: String,
        /// Miyu 的集成也在时那一项：「停用 Miyu 的集成，安装到 {shell}」。
        pub replace: String,
        /// Miyu 的集成也在时下面那一句：为什么要先停用它，`{file}` 是它在的文件。
        pub other: String,
        /// 跳过。
        pub skip: String,
    }
}

impl Settings {
    /// 进开头时问一次这一步出不出现。
    #[optimize(size)]
    pub(in crate::settings) fn shell_pick(&self) -> Option<ShellPick> {
        let offer = (self.shell_step?.offer)()?;
        Some(ShellPick {
            offer,
            selected: 1,
            installed: false,
        })
    }

    /// 这一步的按键：上下挪，回车办光标那一行，`Esc` 上一步。
    #[optimize(size)]
    pub(in crate::settings) fn shell_step_key(
        &mut self,
        opening: &mut Opening,
        key: KeyEvent,
    ) -> Move {
        let Some(pick) = &mut opening.shell else {
            return Move::Next;
        };
        match (nav::plain(key), key.code) {
            (Some(Nav::Up), _) if !pick.installed => pick.selected = 0,
            (Some(Nav::Down), _) if !pick.installed => pick.selected = 1,
            (None, KeyCode::Esc) => return Move::Back,
            (None, KeyCode::Enter) if pick.installed || pick.selected == 1 => return Move::Next,
            (None, KeyCode::Enter) => {
                let Some(step) = self.shell_step else {
                    return Move::Next;
                };
                let replace = pick.offer.other.is_some();
                match (step.install)(&pick.offer.shell, replace) {
                    Ok(said) => {
                        pick.installed = true;
                        self.status = Some((said, Tone::Good));
                    }
                    Err(why) => self.status = Some((why, Tone::Bad)),
                }
            }
            _ => {}
        }
        Move::Stay
    }
}
