//! 复制的、拖进终端的文件。复制的在剪贴板里是一行一个地址，拖进来的由终端把路径当成一次粘贴送来：这里认是不是，收成图、文件。都在读剪贴板的那个线程里
//! 做（见 [`super::start`]），界面不等硬盘。

use std::fs::File;
use std::path::{Path, PathBuf};

use super::{Clip, Into, NAME, PATHS, env};
use crate::base::fsx;
use crate::core::acp;

/// `said` 里的几个文件。有的终端一行一个、照原样写，有的隔着空格，加引号、反斜杠，有的写成 `file://` 的地址。要整段都是现成的文件、文件夹
/// （绝对路径，或者 `~/` 开头的）才算，不然一样都不交回：那是平常的字。
#[cold]
#[inline(never)]
pub(super) fn dropped(said: &str, into: &Into) -> Vec<Clip> {
    let mut all = Vec::new();
    let there = #[cold] |word: &str| {
        let path = if word.starts_with("file:///") || word.starts_with("file://localhost/") {
            address(word)
        } else if word.starts_with('/') || word.starts_with("~/") {
            fsx::resolve(Path::new("/"), word, Some(env::var_os))
        } else {
            return None;
        };
        kind(&path).map(#[cold] |kind| (path, kind))
    };
    for l in said.split(['\n', '\r']).filter(#[cold] |l| !l.trim().is_empty()) {
        // 整行就是一个：名字里可以有空格、引号，头尾的空格也可能是名字里的。
        if let Some(one) = there(l).or_else(#[cold] || there(l.trim())) {
            all.push(one);
            continue;
        }
        for word in cut(l) {
            let Some(one) = there(&word) else { return Vec::new() };
            all.push(one);
        }
    }
    let mut got = Vec::with_capacity(all.len());
    for (path, kind) in all {
        if !(into.on)() {
            break;
        }
        into.take(&path, kind, &mut got);
    }
    got
}

/// 一行照 shell 的写法切成几个词：空白隔开，单引号、双引号里的照原样，反斜杠后面的一个字也是（单引号里的反斜杠就是它自己）。
#[cold]
#[inline(never)]
fn cut(l: &str) -> Vec<String> {
    let (mut all, mut word, mut on, mut any) = (Vec::new(), String::new(), '\0', false);
    let mut chars = l.chars();
    while let Some(c) = chars.next() {
        match c {
            '\\' if on != '\'' => {
                if let Some(c) = chars.next() {
                    word.push(c);
                }
            }
            '\'' | '"' if on == '\0' => (on, any) = (c, true),
            _ if on == c => on = '\0',
            _ if on == '\0' && c.is_whitespace() => {
                if any || !word.is_empty() {
                    all.push(core::mem::take(&mut word));
                }
                any = false;
            }
            _ => word.push(c),
        }
    }
    // 引号没有收尾的不是。
    if on != '\0' {
        return vec![on.into()];
    }
    if any || !word.is_empty() {
        all.push(word);
    }
    all
}

/// 读到的字是什么：几个文件的地址，或者就是一段字。
#[cold]
#[inline(never)]
pub(super) fn sort(bytes: Vec<u8>, text: u64, into: &Into) -> Vec<Clip> {
    if bytes.len() as u64 > text {
        return vec![Clip::Long];
    }
    if bytes.is_empty() || bytes.contains(&0) {
        return vec![Clip::Nothing];
    }
    let said = String::from_utf8(bytes).unwrap_or_else(#[cold] |e| String::from_utf8_lossy(e.as_bytes()).into_owned());
    let mut files = Vec::new();
    for l in said.split('\n') {
        let l = l.strip_suffix("\r").unwrap_or(l);
        if l.starts_with("file://") {
            files.push(l);
        } else if !matches!(l.as_bytes().first(), None | Some(b'#')) {
            files.clear();
            break;
        }
    }
    if files.is_empty() {
        return vec![Clip::Text(said)];
    }
    let mut got = Vec::with_capacity(files.len());
    for l in files {
        let path = address(l);
        let kind = kind(&path).unwrap_or(acp::WORDS);
        into.take(&path, kind, &mut got);
    }
    got
}

/// `file://` 开头的一个地址说的路径。
#[cold]
#[inline(never)]
fn address(line: &str) -> PathBuf {
    // 两道斜杠和路径之间可以写着电脑的名字。
    let (mut path, rest) = (Vec::new(), &line.as_bytes()[7..]);
    let mut rest = &rest[rest.iter().position(|&b| b == b'/').unwrap_or(0)..];
    let hex = |b: u8| (b as char).to_digit(16);
    while let Some((&b, tail)) = rest.split_first() {
        let code = if let (b'%', [a, z, ..]) = (b, tail) { hex(*a).zip(hex(*z)) } else { None };
        path.push(code.map_or(b, |(a, z)| (a * 16 + z) as u8));
        rest = &tail[2 * code.is_some() as usize..];
    }
    PathBuf::from(String::from_utf8_lossy(&path).into_owned())
}

/// 是文件还是文件夹；不在的、名字里有控制字符的（屏幕上看不出是哪个，换行还会把它断成两句）没有。
#[cold]
fn kind(path: &Path) -> Option<u8> {
    let m = path.metadata().ok()?;
    let clean = !path.to_str()?.chars().any(char::is_control);
    clean.then_some(if m.is_dir() { acp::FOLDER } else { acp::FILE })
}

impl Into<'_> {
    /// 复制的、拖进来的一个文件，`kind` 是 [`kind`] 说的：是图的存一份，别的只要路径。
    #[cold]
    #[inline(never)]
    fn take(&self, path: &Path, kind: u8, got: &mut Vec<Clip>) {
        let whole = path.to_string_lossy();
        if self.how & PATHS != 0 {
            return got.push(Clip::Text(word(&whole)));
        }
        // 里面有空白的加引号，一眼看得出是一个。
        let said = quoted(&whole);
        // 管道一类的，打开了就要一直等。
        if let Some(mut file) = Some(path).filter(|p| p.is_file()).and_then(|p| File::open(p).ok()) {
            let named = self.how & NAME != 0;
            match self.keeper.keep(&mut file, path, false, self.on).into() {
                Clip::Nothing => {}
                // 太大的图照样收成文件，AI 拿得到路径，没有少了什么要说。
                Clip::Big(..) if named => {}
                one => {
                    let kept = matches!(one, Clip::Image(_));
                    got.push(one);
                    if kept || !named {
                        return;
                    }
                }
            }
        }
        got.push(Clip::File(said, kind));
    }
}

/// 写进消息里的一条路径：里面有空白的加引号，一眼看得出是一个。
#[cold]
pub fn quoted(path: &str) -> String {
    let quote = if !path.contains(char::is_whitespace) { "" } else if path.contains('\'') { "\"" } else { "'" };
    [quote, path, quote].concat()
}

/// 写进命令里的一条路径：shell 读出来一字不差。没有特别的字的照原样。控制字符写成 `?`：命令里留不下它们，去掉时会连着收尾的引号一起去掉。
#[cold]
#[inline(never)]
pub fn word(path: &str) -> String {
    let plain = path.chars().all(#[cold] |c| c.is_alphanumeric() || matches!(c, '/' | '.' | '-' | '_' | '+' | ',' | ':' | '@' | '%'));
    if plain {
        return path.into();
    }
    let mut out = String::from("'");
    for c in path.chars().map(#[cold] |c| if c.is_control() { '?' } else { c }) {
        // 反斜杠也写在引号外面：fish 的单引号里它不是它自己。
        let odd = matches!(c, '\'' | '\\');
        out.push_str(if odd { "'\\" } else { "" });
        out.push(c);
        out.push_str(if odd { "'" } else { "" });
    }
    out.push('\'');
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 平常的路径不加引号；别的由 shell 读出来一字不差，一个字也不会执行。
    #[test]
    fn a_path_in_a_command_is_one_word() {
        let odd = ["/甲/报告(1).pdf", "/a/$(exit 3)`x`;&|<>*?[a]{b,c}~#!\\", "/a/it's \"一\" 😀", "-x=~", "'"];
        for shell in ["sh", "bash", "zsh", "fish"] {
            for path in odd {
                let Ok(out) = std::process::Command::new(shell).args(["-c", &format!("printf '%s|' a {} b", word(path))]).output() else { break };
                assert_eq!(String::from_utf8_lossy(&out.stdout), format!("a|{path}|b|"), "{shell}");
            }
        }
        assert_eq!(["/a/b-1.2_c.rs", "/甲/图.png", "x\x1b]0;t", "\x1b[", "a\nb"].map(word), ["/a/b-1.2_c.rs", "/甲/图.png", "'x?]0;t'", "'?['", "'a?b'"]);
    }

    #[test]
    fn a_path_with_blanks_is_quoted() {
        for (path, want) in [("/甲/乙😀", "/甲/乙😀"), ("/甲 乙", "'/甲 乙'"), ("/it's", "/it's"), ("/it's 😀", "\"/it's 😀\""), ("/全角\u{3000}空格", "'/全角\u{3000}空格'")] {
            assert_eq!(quoted(path), want);
        }
    }
}
