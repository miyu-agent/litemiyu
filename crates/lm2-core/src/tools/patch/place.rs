//! 经命令调 `apply_patch` 时补丁里写的路径落在哪（CT-9d）：相对路径照调用时 shell 所在的目录算（CT-9b2，内层调用的记录里记着那个
//! 目录），给人看的照会话的工作目录写：在它下面的写相对的，外面的写绝对的。

use std::borrow::Cow;
use std::path::{Component, Path, PathBuf};

/// 补丁里写的 `written` 给人看的写法：相对的照调用时的目录 `dir` 算出绝对路径，在会话的工作目录 `base` 下面的写相对的、外面的写
/// 绝对的。`dir` 没有（CT-9d 以前的记录、没交目录的命令）、不是绝对路径、就是 `base` 的，`written` 本来是绝对路径的，照原样。
pub fn shown<'a>(written: &'a str, dir: Option<&Path>, base: &Path) -> Cow<'a, str> {
    let Some(dir) = dir.filter(|d| d.is_absolute() && *d != base) else {
        return Cow::Borrowed(written);
    };
    if Path::new(written).is_absolute() {
        return Cow::Borrowed(written);
    }
    let whole = tidy(&dir.join(written));
    match whole.strip_prefix(tidy(base)) {
        Ok(rest) if !rest.as_os_str().is_empty() => Cow::Owned(rest.to_string_lossy().into_owned()),
        _ => Cow::Owned(whole.to_string_lossy().into_owned()),
    }
}

/// 补丁里写的 `written` 的绝对路径：相对的照 `dir`（调用时的目录，没记的是会话的工作目录）补全，照字面去掉 `.`、`..`；本来是
/// 绝对路径的照原样。
pub fn whole(written: &str, dir: &Path) -> PathBuf {
    let path = Path::new(written);
    match path.is_absolute() {
        true => path.to_path_buf(),
        false => tidy(&dir.join(path)),
    }
}

/// 照字面去掉路径里的 `.`、`..`（不问文件系统）：`/w/sub/../a.txt` 写成 `/w/a.txt`。
fn tidy(path: &Path) -> PathBuf {
    let mut out = PathBuf::new();
    for part in path.components() {
        match part {
            Component::CurDir => {}
            Component::ParentDir => {
                out.pop();
            }
            other => out.push(other),
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::{shown, whole};
    use std::path::Path;

    #[test]
    fn a_relative_path_is_completed_from_the_directory_of_the_call() {
        let sub = Path::new("/w/sub/中 文");
        assert_eq!(whole("新😀.txt", sub), Path::new("/w/sub/中 文/新😀.txt"));
        assert_eq!(whole("../上.txt", sub), Path::new("/w/sub/上.txt"));
        assert_eq!(whole("/etc/x", sub), Path::new("/etc/x"));
    }

    #[test]
    fn a_path_written_after_cd_is_shown_from_the_working_directory() {
        let base = Path::new("/w/项目");
        let sub = Path::new("/w/项目/sub/中文 目录");
        assert_eq!(
            shown("笔记😀.txt", Some(sub), base),
            "sub/中文 目录/笔记😀.txt"
        );
        assert_eq!(shown("../a.txt", Some(sub), base), "sub/a.txt");
        assert_eq!(
            shown("./x/../b.txt", Some(sub), base),
            "sub/中文 目录/b.txt"
        );
        // 出了工作目录的写绝对的。
        assert_eq!(shown("../../../外面.txt", Some(sub), base), "/w/外面.txt");
        assert_eq!(
            shown("c.txt", Some(Path::new("/tmp/x")), base),
            "/tmp/x/c.txt"
        );
        // 照原样：没记目录的、就在工作目录里的、本来写绝对路径的。
        assert_eq!(shown("./a.txt", None, base), "./a.txt");
        assert_eq!(
            shown("./a.txt", Some(Path::new("/w/项目/")), base),
            "./a.txt"
        );
        assert_eq!(shown("/etc/x", Some(sub), base), "/etc/x");
        assert_eq!(shown("a.txt", Some(Path::new("rel")), base), "a.txt");
    }
}
