//! 提示词（2026-11-30 项目主人：「自始至终都在编辑同一个提示词」）：程序里内置一份（`resources/core/prompt.md`，现在是空的），
//! 配置目录里的 `prompt.md` 是改过的人自己的那一份。生效的只有一份，不叠加、不拼接：
//!
//! - 没有 `prompt.md` 的照内置的那一份（以后内置的那一份更新了，没改过的人跟着用新的）；
//! - 有 `prompt.md` 的照它（改过的人用自己改的，内置的更新不影响它；以前就有这个文件的人照旧）；
//! - 存的时候和内置的那一份一样（末尾的空白不算）的不留 `prompt.md`，算没改过，重新跟着内置的走；
//! - 「恢复成内置的」就是去掉 `prompt.md`。
//!
//! 读不了的（不是「没有」，是权限不够、不是 UTF-8 这类）照以前什么都不加。

use std::io;
use std::path::Path;

/// 配置目录里那一份的文件名。
pub const FILE: &str = "prompt.md";

/// 内置的那一份（`resources/core/prompt.md`）。
pub const BUILTIN: &str = include_str!(concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/../../resources/core/prompt.md"
));

/// 首次引导开始时写进 `prompt.md` 的那一句（`resources/core/prompt-starter.md`，末尾没有换行；2026-12-13 项目主人：「prompt.md
/// 生成时默认写上这一句，这样 oobe 的时候用户可以自己修改这一句，他们会看到这一句」，SY-2）。内置的那一份照旧是空的：没走过
/// 首次引导的（以前就配好的人）不受影响。CT-22、CT-24 在后面接过的两段（等后台结果、找工具）2026-12-17 起挪进了预设「注入环境
/// 信息」里的「工具使用教学」（EG-1，`resources/core/facts/tool-guide.txt`），这里恢复成一句。
pub const STARTER: &str = include_str!(concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/../../resources/core/prompt-starter.md"
));

/// 首次引导开始时（SY-2）：还没有 `prompt.md` 的（从来没改过，或者恢复成了内置的）写上 [`STARTER`]；已经有的（连空文件）
/// 一个字不动。交回写了没有。
pub fn seed(config: &Path) -> io::Result<bool> {
    if changed(config) {
        return Ok(false);
    }
    save(config, STARTER)?;
    Ok(true)
}

/// 现在生效的全文（`config` 是配置目录）：有 `prompt.md` 的照它，没有的照内置的，读不了的是空的。
pub fn current(config: &Path) -> String {
    current_against(config, BUILTIN)
}

fn current_against(config: &Path, builtin: &str) -> String {
    match std::fs::read_to_string(config.join(FILE)) {
        Ok(text) => text,
        Err(error) if error.kind() == io::ErrorKind::NotFound => builtin.to_string(),
        Err(_) => String::new(),
    }
}

/// 改过没有：配置目录里有 `prompt.md`（指到别处的链接也算）。
pub fn changed(config: &Path) -> bool {
    std::fs::symlink_metadata(config.join(FILE)).is_ok()
}

/// 把 `text` 存成以后生效的全文（末尾的空白去掉）：和内置的那一份一样的去掉 `prompt.md`（跟着内置的走），不一样的写进去。
/// `prompt.md` 是指到别处的链接的，写进它指的那一份文件，链接留着。
///
/// # Errors
///
/// 配置目录建不了、文件写不进、去不掉。
pub fn save(config: &Path, text: &str) -> io::Result<()> {
    save_against(config, text, BUILTIN)
}

fn save_against(config: &Path, text: &str, builtin: &str) -> io::Result<()> {
    let text = text.trim_end();
    if text == builtin.trim_end() {
        return reset(config);
    }
    crate::private::dirs(config)?;
    // 配置目录这一段换成真实位置：用户给的数据目录路上可以有链接（Android 应用的 `/data/user/0` 指到 `/data/data`），同写配置、
    // 写密钥（`conf::write`）顺着路上的链接走；下面整份换上的那一步路上一层链接都不许（`fs::replace`），不换会报 `ELOOP`。
    // 文件名那一段照旧：是链接的写进它指的那一份。
    let file = std::fs::canonicalize(config)?.join(FILE);
    let real = match std::fs::symlink_metadata(&file) {
        Ok(meta) if meta.file_type().is_symlink() => std::fs::canonicalize(&file)?,
        Ok(_) => file,
        // 新建的照私有的权限位建（同以前用编辑器开时先建的那一份），再整份换上。
        Err(_) => {
            crate::private::write(&file, b"")?;
            file
        }
    };
    crate::fs::replace(&real, text.as_bytes())
}

/// 恢复成内置的：去掉 `prompt.md`（是链接的只去掉链接）。本来就没有的什么都不做。
///
/// # Errors
///
/// 去不掉（目录只读、没有权限）。
pub fn reset(config: &Path) -> io::Result<()> {
    match std::fs::remove_file(config.join(FILE)) {
        Err(error) if error.kind() != io::ErrorKind::NotFound => Err(error),
        _ => Ok(()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn scratch(name: &str) -> std::path::PathBuf {
        let dir = std::path::PathBuf::from(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../target/lm2-test/prompt-own"
        ))
        .join(name);
        drop(std::fs::remove_dir_all(&dir));
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    /// 首次引导开始时（SY-2）：没有 `prompt.md` 的写上那一句（末尾没有换行），以后照它；已经有的（写过字的、空文件）一个字不动；
    /// 写上的那一句和内置的（空的）不一样，存下来不会被当成「没改过」去掉。
    #[test]
    fn the_opening_seeds_the_starter_only_when_there_is_no_prompt_md() {
        assert_eq!(STARTER, "You are a helpful software engineer.");
        let dir = scratch("seed");
        assert!(seed(&dir).unwrap());
        assert_eq!(std::fs::read_to_string(dir.join(FILE)).unwrap(), STARTER);
        assert_eq!(current(&dir), STARTER);
        assert!(!seed(&dir).unwrap(), "有了就不再写");
        save(&dir, "我自己写的😀").unwrap();
        assert!(!seed(&dir).unwrap());
        assert_eq!(current(&dir), "我自己写的😀");
        std::fs::write(dir.join(FILE), "").unwrap();
        assert!(!seed(&dir).unwrap(), "空文件也算写过");
        assert_eq!(current(&dir), "");
    }

    /// 没改过的跟着内置的那一份（内置的换了也跟着换）；存一份不一样的才有 `prompt.md`，以后内置的再换也照它；改回和内置的一样
    /// （末尾多了空行也算一样）就去掉文件、重新跟着内置的走。
    #[test]
    fn one_prompt_follows_the_builtin_until_it_is_changed() {
        let dir = scratch("follow");
        assert_eq!(current_against(&dir, "出厂的。\n"), "出厂的。\n");
        assert_eq!(
            current_against(&dir, "新版的。😀"),
            "新版的。😀",
            "跟着内置的走"
        );
        assert!(!changed(&dir));
        save_against(&dir, "我自己写的，结尾是表情😀\n\n", "出厂的。").unwrap();
        assert!(changed(&dir));
        assert_eq!(
            std::fs::read_to_string(dir.join(FILE)).unwrap(),
            "我自己写的，结尾是表情😀",
            "末尾的空白去掉"
        );
        assert_eq!(
            current_against(&dir, "又一版。"),
            "我自己写的，结尾是表情😀",
            "改过的不跟着内置的换"
        );
        save_against(&dir, "出厂的。\n", "出厂的。").unwrap();
        assert!(!changed(&dir), "改回一样的算没改过");
        assert_eq!(current_against(&dir, "又一版。"), "又一版。");
    }

    /// 内置的是空的时：存空的不留文件；以前就有的 `prompt.md`（空的也算）照它；恢复成内置的就是去掉它，没有的也不报错。
    #[test]
    fn an_old_prompt_md_counts_as_changed_and_reset_removes_it() {
        let dir = scratch("old");
        std::fs::write(dir.join(FILE), "以前写的中文").unwrap();
        assert_eq!(current_against(&dir, ""), "以前写的中文");
        reset(&dir).unwrap();
        assert!(!changed(&dir));
        reset(&dir).unwrap();
        save_against(&dir, "  \n", "").unwrap();
        assert!(!changed(&dir), "空的就是内置的那一份");
        // 内置的不是空的时，人存一份空的是他自己的选择：留着空文件。
        save_against(&dir, "", "出厂的。").unwrap();
        assert!(changed(&dir));
        assert_eq!(current_against(&dir, "出厂的。"), "");
    }

    /// `prompt.md` 是指到别处的链接（放在自己的配置仓库里）：写进它指的那一份，链接留着；恢复只去掉链接。
    #[test]
    fn a_linked_prompt_md_is_written_through() {
        let dir = scratch("link");
        let elsewhere = dir.join("dotfiles-prompt.md");
        std::fs::write(&elsewhere, "旧的").unwrap();
        std::os::unix::fs::symlink(&elsewhere, dir.join(FILE)).unwrap();
        save_against(&dir, "新的🙂", "").unwrap();
        assert!(
            std::fs::symlink_metadata(dir.join(FILE))
                .unwrap()
                .file_type()
                .is_symlink()
        );
        assert_eq!(std::fs::read_to_string(&elsewhere).unwrap(), "新的🙂");
        reset(&dir).unwrap();
        assert!(elsewhere.exists(), "指到的那一份留着");
    }

    /// 配置目录的路上有链接（Android 的应用数据目录 `/data/user/0/<包>` 是指到 `/data/data/<包>` 的链接；电脑上 `/home` 是链接、
    /// 数据目录放在链过去的盘上的也一样）：照样存得下、读得回、恢复得了（2026-12-03 帮手九在模拟器上查到存不了：
    /// 「Too many symbolic links encountered」）。
    #[test]
    fn a_config_dir_reached_through_a_link_still_saves() {
        let dir = scratch("dir-link");
        let real = dir.join("真的数据目录");
        std::fs::create_dir_all(real.join("config")).unwrap();
        let linked = dir.join("user0");
        std::os::unix::fs::symlink(&real, &linked).unwrap();
        let config = linked.join("config");
        save_against(&config, "存得下，结尾是表情🐱", "出厂的。").unwrap();
        assert_eq!(
            std::fs::read_to_string(real.join("config").join(FILE)).unwrap(),
            "存得下，结尾是表情🐱"
        );
        assert!(changed(&config));
        assert_eq!(current_against(&config, "出厂的。"), "存得下，结尾是表情🐱");
        save_against(&config, "再改一次😀", "出厂的。").unwrap();
        assert_eq!(current_against(&config, "出厂的。"), "再改一次😀");
        reset(&config).unwrap();
        assert!(!changed(&config));
    }
}
