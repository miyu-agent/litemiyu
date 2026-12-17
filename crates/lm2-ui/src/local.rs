//! 回答里写的本机地址指到哪个文件（蓝图 `tui.md`「她的回答：Markdown」第 10、12 条）：
//! `file://` 去掉头，`~/` 换成家目录，别的相对路径照工作目录找。点链接和画图片用同一套认法。

use std::path::{Path, PathBuf};

/// 家目录里的路径写成 `~/…`（照 `miyu ask`）：时间线的对象、侧边栏的工作目录都照它写。
pub fn home_short(value: &str) -> String {
    match std::env::home_dir().and_then(|home| {
        Path::new(value)
            .strip_prefix(home)
            .ok()
            .map(|r| r.display().to_string())
    }) {
        Some(rest) if rest.is_empty() => "~".into(),
        Some(rest) => format!("~/{rest}"),
        None => value.to_string(),
    }
}

/// 照给定的家目录、工作目录认。
pub fn path(url: &str, home: Option<&Path>, cwd: &Path) -> PathBuf {
    let url = url.strip_prefix("file://").unwrap_or(url);
    if let (Some(rest), Some(home)) = (url.strip_prefix("~/"), home) {
        // `~//a` 照 shell 是家目录下的 `a`：剩下的斜杠都去掉，不然接上去是绝对路径，家目录丢了（同 Miyu AU-009）。
        return home.join(rest.trim_start_matches('/'));
    }
    let path = Path::new(url);
    if path.is_absolute() {
        path.to_path_buf()
    } else {
        cwd.join(path)
    }
}

/// 照这个进程的家目录（`HOME`）、工作目录认；工作目录读不出来时交回 `None`。
pub fn resolve(url: &str) -> Option<PathBuf> {
    let home = std::env::var_os("HOME").map(PathBuf::from);
    let cwd = std::env::current_dir().ok()?;
    Some(path(url, home.as_deref(), &cwd))
}

/// 字里写的本机路径，文件（或目录）真在的交回打开时用的绝对路径：步骤标题的对象、回答里的路径点了能开（2026-10-22 项目主人：
/// 「pi 的文件链接也是可以点击打开的」）。末尾的 `:行号`、`:行号:列号` 不算进路径。
///
/// 界面每帧都调它：文件系统在别的线程里问，问过的记住，界面最多等两毫秒（`probe.rs`，审计第一批第 5 条：原来在界面线程上
/// 同步 `stat`，路径落在挂死的网络盘上时界面卡死）。
pub fn existing(text: &str) -> Option<String> {
    let bare = strip_line(text);
    if bare.is_empty() || bare.contains("://") || bare.len() > 4096 {
        return None;
    }
    // 测试里要确定的答案的（问一次就断言的）：在这条线程上同步问（[`sync::here`]）。
    #[cfg(test)]
    if sync::on() {
        return look(bare);
    }
    probe::ask(bare)
}

/// 在问的线程里：照家目录、工作目录认出 `bare`，问文件系统它在不在。
fn look(bare: &str) -> Option<String> {
    #[cfg(test)]
    if let Some(found) = hung::look(bare) {
        return found;
    }
    let file = resolve(bare)?;
    file.exists().then(|| file.display().to_string())
}

mod probe;
pub use probe::{changed, generation, wake_with};

#[cfg(test)]
pub(crate) mod hung;

/// 只给测试用：问一次就要断言结果的测试，在自己的线程上同步问文件系统，不靠 [`probe::ask`] 那两秒里赶得上（机器忙时
/// 问的线程可能排不上，头一次照「还不知道」交回空的；程序里下一帧再问就有，测试只问一次）。走后台的那条路由
/// `probe.rs` 自己的测试问到有答案为止。
#[cfg(test)]
pub(crate) mod sync {
    use std::cell::Cell;

    thread_local! {
        static ON: Cell<bool> = const { Cell::new(false) };
    }

    /// 这条线程上在同步问。
    pub fn on() -> bool {
        ON.with(Cell::get)
    }

    /// 放下以前，这条线程上问文件在不在都同步问。
    pub struct Here(bool);

    pub fn here() -> Here {
        Here(ON.with(|on| on.replace(true)))
    }

    impl Drop for Here {
        fn drop(&mut self) {
            let before = self.0;
            ON.with(|on| on.set(before));
        }
    }
}

/// 去掉末尾的 `:12`、`:12:3`。
fn strip_line(text: &str) -> &str {
    let mut rest = text;
    for _ in 0..2 {
        match rest.rsplit_once(':') {
            Some((head, n)) if !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit()) => {
                rest = head
            }
            _ => break,
        }
    }
    rest
}

#[cfg(test)]
mod tests {
    use std::path::{Path, PathBuf};

    use super::path;

    #[test]
    fn addresses_resolve_to_files() {
        let home = Path::new("/home/me");
        let cwd = Path::new("/work");
        assert_eq!(
            path("~/a.png", Some(home), cwd),
            PathBuf::from("/home/me/a.png")
        );
        assert_eq!(
            path("file:///tmp/b.png", Some(home), cwd),
            PathBuf::from("/tmp/b.png")
        );
        assert_eq!(path("/x/c.png", Some(home), cwd), PathBuf::from("/x/c.png"));
        // `~//` 照 shell 还是家目录（LM-37，同 Miyu AU-009）：原来剩下的 `/x/e.png` 接上去成了绝对路径。
        assert_eq!(
            path("~//x/e.png", Some(home), cwd),
            PathBuf::from("/home/me/x/e.png")
        );
        assert_eq!(
            path("img/d.png", Some(home), cwd),
            PathBuf::from("/work/img/d.png")
        );
    }

    #[test]
    fn a_written_path_counts_only_when_the_file_is_there() {
        let _sync = super::sync::here();
        let dir = std::env::temp_dir().join(format!("miyu-tui-existing-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join("a.rs");
        std::fs::write(&file, "x").unwrap();
        let file = file.canonicalize().unwrap();
        let shown = file.display().to_string();
        assert_eq!(super::existing(&shown).as_deref(), Some(shown.as_str()));
        assert_eq!(
            super::existing(&format!("{shown}:12")).as_deref(),
            Some(shown.as_str())
        );
        assert_eq!(
            super::existing(&format!("{shown}:12:3")).as_deref(),
            Some(shown.as_str())
        );
        assert_eq!(super::existing(&format!("{shown}.gone")), None);
        assert_eq!(
            super::existing(&format!("file://{shown}")).as_deref(),
            None,
            "地址不当路径"
        );
        std::fs::remove_dir_all(&dir).unwrap();
    }

    /// 审计第一批第 5 条：路径落在挂死的盘上时，问的一方不跟着卡。五个这样的路径各问三遍（同流式时每帧重排），原来每次都等
    /// 那个「盘」（3 秒），一共 45 秒；现在只有头一次等（测试里最多等 2 秒），同一处的盘卡着时别的不再等。
    #[test]
    fn a_hung_disk_does_not_hold_up_the_asker() {
        let _one = super::hung::one_at_a_time();
        let t = std::time::Instant::now();
        for _ in 0..3 {
            for k in 0..5 {
                let text = format!("{}/a/{k}/文件👍🏽e\u{301}.rs:12", super::hung::PREFIX);
                let _ = super::existing(&text);
            }
        }
        let took = t.elapsed();
        assert!(took < std::time::Duration::from_secs(4), "问了 {took:?}");
    }
}
