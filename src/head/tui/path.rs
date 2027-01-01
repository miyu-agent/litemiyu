//! 正文里写的本机路径：鼠标底下的那一个词像不像路径，和它在不在。排版的时候不认，鼠标移上去才看。

use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use super::text;
use crate::base::{ev, fsx, sys};

/// 线程的栈。`realpath` 用 12 kB，没碰到的页不占内存。
const STACK: usize = 64 * 1024;

/// 断开路径的字：空白、括号、引号、中文标点，照旧版；`:`、`#` 后面的是行号（`a.rs:12:3`、`a.md#L12`），`=` 前面的是参数的名字。
#[rustfmt::skip]
pub fn cut(c: char) -> bool {
    matches!(c, '\0'..=' ' | '"' | '#' | '\'' | '(' | ')' | ':' | '<' | '=' | '>' | '[' | ']' | '`' | '\u{a0}' | '‘' | '’' | '“' | '”'
        | '\u{3000}'..='\u{3002}' | '〈'..='】' | '（' | '）' | '，' | '：' | '；' | '！' | '？')
}

/// 两个断开的字之间的一截像不像路径：带 `/` 或者 `.`，又不全是数字和记号（`1.2`、`3/4`）；`//` 开头的是地址去了协议剩下的。真不真看它在不在。
#[cold]
pub fn like(s: &str) -> bool {
    let has = |f: fn(u8) -> bool| s.bytes().any(f);
    has(|b| b == b'/' || b == b'.') && has(|b| b.is_ascii_alphabetic() || b >= 0x80) && !s.starts_with("//")
}

/// 问一次 `said` 在不在。网络盘断开时一问要等很久：在一条用完就退的线程上问，画面和按键都不等它。
pub struct Look {
    /// 正文里的一截，或者链接写的地址。
    pub said: String,
    cwd: PathBuf,
    to: Mutex<String>,
}

impl Look {
    /// 开始问，相对的路径接在 `cwd` 后面。好了会叫醒事件循环（[`ev::LANDED`]）。
    #[cold]
    #[inline(never)]
    pub fn new(cwd: &Path, said: &str) -> Arc<Look> {
        let l = Arc::new(Look { said: said.into(), cwd: cwd.into(), to: Mutex::default() });
        let mine = Arc::into_raw(l.clone()).cast_mut().cast();
        if !sys::thread(run, mine, STACK) {
            // SAFETY: 线程没有起，刚才交出去的那一份还在手里。
            drop(unsafe { Arc::from_raw(mine.cast_const().cast::<Look>()) });
        }
        l
    }

    /// 点了打开什么，不在的是空的；还没有问完的是 `None`。
    pub fn found(self: &Arc<Self>) -> Option<MutexGuard<'_, String>> {
        // 线程放好了才松手。
        (Arc::strong_count(self) == 1).then(|| self.to.lock().unwrap_or_else(PoisonError::into_inner))
    }
}

#[cold]
#[inline(never)]
extern "C" fn run(mine: *mut core::ffi::c_void) -> *mut core::ffi::c_void {
    // SAFETY: [`Look::new`] 交来的那一份，只收这一次。
    let l = unsafe { Arc::from_raw(mine.cast_const().cast::<Look>()) };
    #[cfg(test)]
    drop(tests::HOLD.lock());
    let to = target(&l.cwd, &l.said).unwrap_or_default();
    *l.to.lock().unwrap_or_else(PoisonError::into_inner) = to;
    drop(l);
    ev::poke();
    core::ptr::null_mut()
}

/// `said` 该打开什么，见 [`fsx::to_open`]。链接里可以写 `file://`，`:`、`#` 后面的是第几行、哪一节。
#[cold]
#[inline(never)]
fn target(cwd: &Path, said: &str) -> Option<String> {
    let said = said.strip_prefix("file://").unwrap_or(said);
    let end = said.bytes().position(|b| b == b':' || b == b'#').unwrap_or(said.len());
    // 名字里真有 `:`、`#` 的（人拖进来的文件）先认。名字里有控制字符的不往终端写。
    let open = |s: &&str| if s.is_empty() { None } else { fsx::to_open(&fsx::resolve(cwd, s, Some(crate::head::env::var_os))) };
    [said, &said[..end]].iter().find_map(open).filter(|to| !text::dirty(to))
}

#[cfg(test)]
pub mod tests {
    use super::*;

    /// 拿着的时候一个都问不完，和网络盘断开了一样。
    pub static HOLD: Mutex<()> = Mutex::new(());

    #[test]
    fn only_words_written_like_paths_are_looked_up() {
        for (s, want) in [
            ("改好了（src/主.rs），另见 docs/、./run.sh。", &["src/主.rs", "docs/", "./run.sh"][..]),
            ("src/a.rs:12:3: error `~/b.txt`", &["src/a.rs", "~/b.txt"]),
            ("src/a.rs:12:fn main() --out=dist/app.js", &["src/a.rs", "dist/app.js"]),
            ("a.md#L12 “表情😀.md” [x](/某处/b.md)", &["a.md", "表情😀.md", "/某处/b.md"]),
            ("Cargo.toml 2026-12-23.md .gitignore", &["Cargo.toml", "2026-12-23.md", ".gitignore"]),
            ("一个词 word 1.2 3/4 / // ... .. ../.. src -", &[]),
            ("https://a.example/x.rs 结尾是中文", &[]),
        ] {
            assert_eq!(s.split(cut).filter(|w| like(w)).collect::<Vec<_>>(), want, "{s}");
        }
    }

    /// 行号、哪一节、`file://` 都不算名字；不在的、名字里有控制字符的不认。
    #[test]
    fn what_a_word_names_leaves_out_the_line_and_the_scheme() {
        let dir = fsx::test_dir("path-target").canonicalize().unwrap();
        let at = |name: &str| Some(dir.join(name).to_str().unwrap().to_string());
        for name in ["字😀.md", "坏\x1b[31m.md"] {
            std::fs::write(dir.join(name), "x").unwrap();
        }
        std::fs::write(dir.join("是程序.md"), "MZ").unwrap();
        for (name, want) in [
            ("字😀.md", at("字😀.md")),
            ("字😀.md#L3", at("字😀.md")),
            ("字😀.md:3:1", at("字😀.md")),
            ("../path-target-没有/", None),
            ("坏\x1b[31m.md", None),
            ("mailto:字😀.md", None),
            ("#顶上", None),
            ("", None),
            ("file:///", Some("/".into())),
            ("是程序.md#L3", at("")),
        ] {
            assert_eq!(target(&dir, name), want.map(|w| if w.len() > 1 { w.trim_end_matches('/').into() } else { w }), "{name}");
        }
        // 写成 `file://` 的走的是同一道检查：能运行的只给它所在的文件夹。
        let link = |name: &str| target(Path::new("/"), &format!("file://{}/{name}", dir.to_str().unwrap()));
        assert_eq!((link("字😀.md"), link("是程序.md").as_deref()), (at("字😀.md"), dir.to_str()));
    }
}
