//! shell 起来时现印的脚本（`shellhook script`）：装进 shell 的只有调它的一行，升级以后新开的 shell 自动用新的（坑 A1）。
//!
//! 已经开着的 shell 留着起来时印的那一份：升级以后旧脚本调新程序。脚本调程序时头上带 `--hook <记号>`（[`stamp`]），
//! 程序看记号对不上的就是脚本变过了，说一声重开终端（坑 A2，`mod.rs`）。

use std::path::Path;

use super::shells::Shell;

/// 三份脚本：去掉了整行注释和空行、再压成 gzip 的那一份（`build.rs`，ZT-2），印的时候只解要印的那一份。
const FISH: &[u8] = include_bytes!(concat!(env!("OUT_DIR"), "/shellhook/hook.fish.gz"));
const BASH: &[u8] = include_bytes!(concat!(env!("OUT_DIR"), "/shellhook/hook.bash.gz"));
const ZSH: &[u8] = include_bytes!(concat!(env!("OUT_DIR"), "/shellhook/hook.zsh.gz"));

/// 这一版脚本的记号：去过注释的三份脚本（fish、bash、zsh 接起来）的 FNV-1a，哪一份改了都变（只看程序版本的话，脚本没变的升级也要人
/// 重开终端）。构建时算好（`build.rs`），`shellhook` 的每条命令核对记号都不用解脚本。
pub const STAMP: &str = include_str!(concat!(env!("OUT_DIR"), "/shellhook/stamp"));

/// 这种 shell 的脚本，调 `program`（装的时候记下的那个）。
pub fn render(shell: Shell, program: &Path) -> String {
    let source = lm2_core::packed::unpack(match shell {
        Shell::Fish => FISH,
        Shell::Bash => BASH,
        Shell::Zsh => ZSH,
    });
    let (listens, unlistens) = listens(shell);
    let text = source
        .replace("@PROGRAM@", &shell.quote(program))
        .replace("@HOOK@", STAMP);
    // 记号那两行各占一整行：换成空的（Linux）就连行一起去掉，不留空行。
    text.lines()
        .filter_map(|line| match line.trim() {
            "@LISTENS@" => (!listens.is_empty()).then(|| line.replace("@LISTENS@", &listens)),
            "@UNLISTENS@" => {
                (!unlistens.is_empty()).then(|| line.replace("@UNLISTENS@", &unlistens))
            }
            _ => Some(line.to_string()),
        })
        .flat_map(|line| [line, "\n".to_string()])
        .collect()
}

/// 脚本里接着 `SIGUSR1` 的记号那两行：装好 `trap … USR1` 以后写、卸下钩子时删（`lm2-ui/src/shellhook/listens.rs` 开头第 2 条）。
/// 只有 `ps` 问不出接着哪些信号的系统上要（macOS）；Linux、Android 照 `/proc` 读，两行都是空的。记号放在状态目录的 `shellhook/` 里，
/// 名字是 `<终端的记号>.listens`，内容是 shell 自己的进程号。目录在这里建（只有自己进得去）；找不到数据目录、建不了的也是空的
/// （同原来：不发回报的信号）。
fn listens(shell: Shell) -> (String, String) {
    if cfg!(any(target_os = "linux", target_os = "android")) {
        return (String::new(), String::new());
    }
    let Some(dir) = lm2_core::setup::Paths::from_env()
        .ok()
        .map(|paths| paths.state.join("shellhook"))
        .filter(|dir| lm2_core::private::dirs(dir).is_ok())
    else {
        return (String::new(), String::new());
    };
    let dir = shell.quote(&dir);
    match shell {
        Shell::Fish => (
            format!(
                "set -g __litemiyu_listens {dir}/$__litemiyu_terminal.listens; \
                 printf '%s\\n' $fish_pid > $__litemiyu_listens 2>/dev/null"
            ),
            "command rm -f -- $__litemiyu_listens 2>/dev/null".to_string(),
        ),
        Shell::Bash | Shell::Zsh => (
            format!(
                "__litemiyu_listens={dir}/$__litemiyu_terminal.listens; \
                 printf '%s\\n' \"$$\" >| \"$__litemiyu_listens\" 2>/dev/null"
            ),
            "command rm -f -- \"$__litemiyu_listens\" 2>/dev/null".to_string(),
        ),
    }
}

#[cfg(test)]
mod tests {
    /// 去掉整行的注释和空行（同 `build.rs` 的抄法，这里另写一遍：比的是原文，不是构建脚本自己的输出）。
    fn kept(text: &str) -> String {
        text.lines()
            .filter(|line| !line.trim_start().is_empty() && !line.trim_start().starts_with('#'))
            .flat_map(|line| [line, "\n"])
            .collect()
    }

    /// ZT-2：压起来的三份解开以后，和照原文去掉注释、空行的那一份逐字节一样（印出来的和压以前的一字不差）；构建时算好的记号就是
    /// 照原来的算法（三份接起来的 FNV-1a）算出来的那一个，开着的 shell 里旧版脚本带的记号照样对得上。
    #[test]
    fn the_packed_scripts_unpack_to_the_originals_and_the_stamp_is_unchanged() {
        let originals = [
            (
                super::FISH,
                include_str!("../../../../../resources/shellhook/hook.fish"),
            ),
            (
                super::BASH,
                include_str!("../../../../../resources/shellhook/hook.bash"),
            ),
            (
                super::ZSH,
                include_str!("../../../../../resources/shellhook/hook.zsh"),
            ),
        ];
        let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
        for (packed, original) in originals {
            let want = kept(original);
            assert_eq!(lm2_core::packed::unpack(packed), want);
            assert!(
                packed.len() * 3 < want.len(),
                "压小了：{} → {}",
                want.len(),
                packed.len()
            );
            for byte in want.bytes() {
                hash = (hash ^ u64::from(byte)).wrapping_mul(0x0100_0000_01b3);
            }
        }
        assert_eq!(super::STAMP, format!("{hash:016x}"));
    }
}
