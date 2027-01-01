//! 提示符后面的 `Ctrl+V`（脚本里的 `__mi_agent_paste`）：读剪贴板，图、文件、长的字收成块，块上写的插进命令行。属于 head 层。
//!
//! 块的内容由脚本记在 shell 自己的一个变量里，这里不写文件：关掉终端就没有了，磁盘写不了的时候也贴得了字。说话的时候，记着的每一块从标准输入交回来
//! （见 [`super::heard`]），话里还写着的换回内容；再贴的时候只交开头的一截。图片本身和全屏界面的一样存着（`core/pics.rs`），
//! 记着的只是它在日志里的那一项。
//!
//! 一块记成一行：[`MARK`]、哪一种、块上写的、[`MARK`]、内容的散列、[`MARK`]、内容。内容里的换行写成 [`BREAK`]；放进来以前都洗过，没有别的控制字符。

use crate::base::split::lean;
use super::super::clip::{self, Clip};
use super::super::env;
use super::super::line::leave;
use super::super::tui::input::{lines, long, tidy};
use super::super::tui::{keys, opt, screen, term, tx, words};
use super::{FISH, heard, quote};
use crate::base::ev::{self, Loop};
use crate::base::fmt::Arg::{N, S};
use crate::base::opt::split;
use crate::base::split::apart;
use crate::base::{fmt, json, sys};
use crate::core::Core;
use crate::core::acp::{self, Said};

const MARK: char = '\u{1e}';
const BREAK: char = '\u{1f}';
/// 哪一种：贴的图、长的字、复制的文件。内容是日志里 `images` 的那一项、原文、路径。
const IMAGE: &str = "i";
const TEXT: &str = "t";
const FILE: &str = "f";

/// 记着的一块：哪一种、块上写的、内容的散列、内容。
#[lean]
fn open(kept: &str) -> Option<(&str, &str, &str, &str)> {
    let (kind, rest) = kept.strip_prefix(MARK)?.split_at_checked(1)?;
    let (tag, rest) = split(rest, MARK)?;
    let (sum, body) = split(rest, MARK)?;
    Some((kind, tag, sum, body))
}

/// 记着的这一块在不在话里。
#[cold]
pub(super) fn within(said: &str, kept: &str) -> bool {
    open(kept).is_some_and(#[cold] |b| fmt::find(said.as_bytes(), b.1.as_bytes()).is_some())
}

/// 几张图的一串（`Said::images`）里加上一张；已经有的不加：同一张在话里可以写两遍。
#[cold]
fn also(all: &mut String, item: &str) {
    if fmt::find(all.as_bytes(), item.as_bytes()).is_none() {
        let sep = if all.is_empty() { "" } else { "," };
        fmt::put(all, &[sep, item]);
    }
}

/// 要说的话：`said` 是 [`heard`] 交来的，头一段是命令行里写的，后面是其中的块。
#[lean]
pub(super) fn unfold(mut said: Vec<String>) -> Said {
    let text = said.remove(0);
    if said.is_empty() {
        return Said { text, ..Said::default() };
    }
    let (mut out, mut rest) = (Said::default(), &*text);
    while let Some(c) = rest.chars().next() {
        let Some((kind, tag, _, body)) = said.iter().filter_map(#[cold] |s| open(s)).find(#[cold] |b| rest.starts_with(b.1)) else {
            out.text.push(c);
            rest = &rest[c.len_utf8()..];
            continue;
        };
        rest = &rest[tag.len()..];
        let from = out.text.len();
        if kind == IMAGE {
            out.text.push_str(tag);
            also(&mut out.images, body);
            continue;
        }
        out.text.push_str(&body.replace(BREAK, "\n"));
        if kind == TEXT {
            out.pasted.push((from, out.text.len(), acp::WORDS));
        }
    }
    out
}

/// 光标停在哪种引号里，`left` 是这条命令里光标前面的字：两种引号，都不在的是空格。`$(` 里面重新算起。说不准的是 `?`：反引号、`${`、`$'`、算术、
/// 注释、here 文档里面，一个反斜杠后面。那些地方加了引号也不一定管用。
#[lean]
fn quoted(left: &str, shell: usize) -> char {
    // `out` 里两个字一层：进去以前停在哪种引号里、是哪一种括号。
    let (mut on, mut out, mut was, mut it) = (' ', Vec::new(), ' ', left.chars());
    while let Some(c) = it.next() {
        let top = out.last().map_or(' ', #[cold] |l: &(char, char)| l.1);
        match (on, c) {
            ('\'', '\\') if shell != FISH => {}
            (_, '\\') if it.next().is_none() => return '?',
            ('\'', '\'') | ('"', '"') => on = ' ',
            (' ', '\'' | '[') if was == '$' && shell != FISH => return '?',
            (' ', '\'' | '"') => on = c,
            (' ' | '"', '`') if shell == FISH => {}
            (' ' | '"', '`') if top == c => on = out.pop().map_or(' ', #[cold] |l| l.0),
            // 里面有 `case` 的，括号数不清。
            (' ', ')') if fmt::find(left.as_bytes(), apart!("cold", "case ").as_bytes()).is_some() => return '?',
            (' ', ')') if matches!(top, '(' | ')') => on = out.pop().map_or(' ', #[cold] |l| l.0),
            (' ', '}') if top == '{' => on = out.pop().map_or(' ', #[cold] |l| l.0),
            (' ' | '"', '`' | '(' | '{') if c == '`' || was == '$' || (on == ' ' && c == '(') => {
                out.push((on, if c == '(' && was == '(' { ')' } else { c }));
                on = ' ';
            }
            (' ', '#') if was.is_ascii_whitespace() || matches!(was, ';' | '&' | '|' | '(') => {
                if !it.any(#[cold] |c| c == '\n') {
                    return '?';
                }
                was = '\n';
                continue;
            }
            // 三个的是一个词，不是文档。
            (' ', '<') if was == '<' && it.next() != Some('<') => return '?',
            _ => {}
        }
        was = c;
    }
    if out.iter().all(#[cold] |l| l.1 == '(') { on } else { '?' }
}

/// 读一次剪贴板，交给脚本的写在标准输出（见 [`answer`]）。一个读剪贴板的程序都没有的，什么都不写。`command` 是贴在一条命令里。
#[lean]
pub(super) fn run(command: bool, shell: usize) -> ! {
    let mut at = keys::Lines::default();
    let mut core = Core::open(&mut env::host, &mut at.taker());
    at.settle(core.bad_config_mut());
    let mut kept = heard(true);
    let left = kept.remove(0);
    // 图编到了第几号，照它们叫什么数。
    let mut held = String::new();
    for (_, tag, ..) in kept.iter().filter_map(#[cold] |s| open(s)).filter(#[cold] |b| b.0 == IMAGE) {
        also(&mut held, &["{\"name\":\"", tag.trim_matches(['[', ']']), "\"}"].concat());
    }
    let (mut lp, mut events) = (Loop::new(), Vec::new());
    term::signals(&mut lp);
    let mut clip = None;
    clip::start(&mut clip, &core, None, (opt::CLIP_S.get() * 1000, (opt::PASTE_MAX_MB.get() as u64) << 20), &held, String::new(), 0);
    let (got, last) = loop {
        if let Some(got) = clip::done(&mut clip) {
            break got;
        }
        // 等的时候按了 `Ctrl+C`：不贴了。
        if ev::stopping() != 0 {
            break (Vec::new(), 0);
        }
        events.clear();
        lp.wait(&mut events);
    };
    // 还在读的，这时结束它。
    drop((clip, core));
    if !matches!(got[..], [Clip::Missing]) {
        let spot = command.then(#[cold] || (quoted(&left, shell), shell != FISH && fmt::find(left.as_bytes(), b"\n").is_some()));
        sys::write_all(sys::STDOUT, answer(got, last, &mut kept, shell, spot).as_bytes());
    }
    leave(0, &[])
}

/// 剪贴板里读来的是 `got`，图编到了第 `last` 号；新的块接在 `kept` 后面。交给脚本的几段各以 NUL 结尾：要插进命令行的字，没有读成的原因（读成了的是空的），
/// 新的块。人看得见的字只有头一段，fish 靠这个认它。bash 的变量放不了 NUL，在 1 MB 的字里找一个换行又要好几秒，给它的头一行是下面几行各多少字节（不算换行）：
/// 原因，新的块；后面都是要插的字。
///
/// 看得见的字和这个 shell 自己的粘贴一样，一个不改：要执行什么，按回车的人看得见。看不见内容的（文件、图、收成块的）到了 shell 手里都不会变成命令。
///
/// 贴在命令里（`command`，光标停在哪种引号里、是不是没有写完的命令接着的一行）的字，再长也不收成块：命令照写着的执行，`git commit -m` 后面贴的说明会变成
/// `[已粘贴 12 行]` 这几个字。文件写它的路径，是一个参数，截图没有别的写法，照样收，块上写的也照 [`escape`] 写：方括号是通配符，`[w.txt]` 会变成目录里叫 `w`
/// 的文件。说不准停在哪里的（`?`），文件收成块。接着的一行里有 `!` 的也是：bash 的历史展开不记得前一行的双引号，加了引号也挡不住。
#[lean]
fn answer(got: Vec<Clip>, mut last: u64, kept: &mut Vec<String>, shell: usize, command: Option<(char, bool)>) -> String {
    let (had, [mut why, mut line]) = (kept.len(), [const { String::new() }; 2]);
    let put = #[cold] |tag: &str, line: &mut String| match command {
        Some((on, _)) => escape(tag, on, shell, line),
        None => line.push_str(tag),
    };
    for clip in got {
        if let Some(path) = copied(&clip)
            && let Some((on, more)) = command
            && on != '?'
            && !(more && fmt::find(path.as_bytes(), b"!").is_some())
        {
            line.push_str(if line.is_empty() { "" } else { " " });
            escape(&clean(&path), on, shell, &mut line);
            continue;
        }
        let file = matches!(clip, Clip::File(..));
        let (name, body) = match words::pasted(clip, &mut last) {
            Ok(one) => one,
            Err(bad) => {
                why = bad;
                continue;
            }
        };
        if !line.is_empty() {
            line.push(' ');
        }
        if !name.is_empty() {
            put(&fold(kept, IMAGE, ["[", &name, "]"].concat(), &["{\"name\":\"", &name, "\"", &body].concat()), &mut line);
            continue;
        }
        if !file && (command.is_some() || !long(&body)) {
            // 字总是单独的一样，后面没有别的了。
            line = clean(&body);
            if shell > 0 {
                line.push('\0');
                return line;
            }
            continue;
        }
        let body = tidy(body);
        if file {
            let path = fmt::unquoted(&body).trim_end_matches('/');
            let name = path.rsplit('/').next().filter(#[cold] |n| !n.is_empty()).unwrap_or("/");
            // 块上写的可能是一行的头一个词，shell 看得懂的几个字换掉：不然叫 `a;reboot;.txt` 的文件，一回车就执行了。
            let mut tag = String::from("[");
            tag.extend(name.trim().chars().map(#[cold] |c| if plain(c) || c == ' ' { c } else { '_' }));
            // 文件夹（同旧版）。
            tag.push_str(if std::path::Path::new(path).is_dir() { "/]" } else { "]" });
            put(&fold(kept, FILE, tag, &body), &mut line);
        } else {
            let mut tag = String::new();
            tx::PASTE.num(lines(&body) as u64, &mut tag);
            line.push_str(&fold(kept, TEXT, tag, &body));
        }
    }
    let [mut out, mut rest] = [const { String::new() }; 2];
    if shell > 0 {
        for s in [&line, &why].into_iter().chain(&kept[had..]) {
            fmt::put(&mut out, &[s, "\0"]);
        }
        return out;
    }
    for s in core::iter::once(&why).chain(&kept[had..]) {
        fmt::num(s.len() as u64, &mut out);
        out.push(' ');
        fmt::put(&mut rest, &["\n", s]);
    }
    fmt::put(&mut out, &[&rest, "\n", &line]);
    out
}

/// 复制的一个文件在哪；截图、别的不是文件。
#[lean]
fn copied(clip: &Clip) -> Option<String> {
    match clip {
        Clip::File(path, _) => Some(fmt::unquoted(path).into()),
        Clip::Image(item) => {
            let whole = ["{\"name\":\"\"", item].concat();
            let [path, blob] = ["path", "blob"].map(#[cold] |key| {
                let mut s = String::new();
                if let Some(v) = json::get(&whole, &[key]) {
                    v.unescape_into(&mut s);
                }
                s
            });
            // 截图的路径就是存下的那一份。
            Some(path).filter(#[cold] |path| !path.ends_with(&blob))
        }
        _ => None,
    }
}

/// 在三种 shell 里都没有别的意思的字。
#[cold]
fn plain(c: char) -> bool {
    !c.is_ascii() || c.is_ascii_alphanumeric() || fmt::find(apart!("cold", "/._-+,:@").as_bytes(), &[c as u8]).is_some()
}

/// 要写进命令行的字：同 [`tidy`]，只是制表符留着，不换成空格。
#[lean]
fn clean(mut s: &str) -> String {
    let mut out = String::new();
    while let Some((part, rest)) = split(s, '\t') {
        fmt::put(&mut out, &[&tidy(part.into()), "\t"]);
        s = rest;
    }
    out.push_str(&tidy(s.into()));
    out
}

/// `s` 写进命令里，光标停在引号 `on` 里：读出来是一个参数，或者引号里的一段，一个字不变，哪个字都没有别的意思。说不准的（`?`），shell 看得懂的字前面都加 `\`：
/// 这样写的在哪里都不会执行，只是在有的地方会多出反斜杠。
#[lean]
fn escape(s: &str, on: char, shell: usize, out: &mut String) {
    if on == '"' {
        for c in s.chars() {
            match c {
                // 历史展开，双引号里的反斜杠挡不住它，还会留下来。
                '!' if shell != FISH => {
                    out.push_str("\"'!'\"");
                    continue;
                }
                '`' if shell == FISH => {}
                '"' | '$' | '`' | '\\' => out.push('\\'),
                _ => {}
            }
            out.push(c);
        }
    } else if on == '?' {
        for c in s.chars() {
            out.push_str(if plain(c) { "" } else { "\\" });
            out.push(c);
        }
    } else if on == ' ' && s.chars().all(plain) {
        out.push_str(s);
    } else {
        let all = quote(shell, s);
        // 已经在单引号里的，不要两头的。
        let cut = (on != ' ') as usize;
        out.push_str(&all[cut..all.len() - cut]);
    }
}

/// 记下一块，交回块上写的。写的和记着的一样、内容不一样的（两段字都是一行，两个目录里同名的文件），后来的编上号：话里只有这几个字认得出是哪一块。
#[lean]
fn fold(kept: &mut Vec<String>, kind: &str, tag: String, body: &str) -> String {
    let (mut name, mut n, sum) = (tag.clone(), 1, screen::fnv(body.as_bytes()));
    while let Some(old) = kept.iter().filter_map(#[cold] |s| open(s)).find(#[cold] |b| b.1 == name) {
        if old.0 == kind && fmt::parse_u64(old.2) == Some(sum) {
            return name;
        }
        n += 1;
        name.clear();
        let stem = tag.strip_suffix(']');
        fmt::put(&mut name, &[stem.unwrap_or(&tag), " ("]);
        fmt::num(n, &mut name);
        name.push_str(if stem.is_some() { ")]" } else { ")" });
    }
    let body = body.replace('\n', BREAK.encode_utf8(&mut [0; 4]));
    kept.push(fmt::fill("\u{1e}%%\u{1e}%\u{1e}%", &[S(kind), S(&name), N(sum), S(&body)]));
    name
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 贴一次，脚本那样收下：新的块接在 `kept` 后面，交回没有读成的原因和插进命令行的字。
    fn paste(got: Vec<Clip>, kept: &mut Vec<String>) -> (String, String) {
        let had = kept.len();
        let last = kept.iter().filter(|s| open(s).unwrap().0 == IMAGE).count() as u64;
        let out = answer(got, last, kept, 0, None);
        let (sizes, mut rest) = out.split_once('\n').unwrap();
        let mut each = sizes.split_whitespace().map(|n| {
            let (one, tail) = rest.split_at(n.parse().unwrap());
            rest = tail.strip_prefix('\n').unwrap();
            one
        });
        let (why, blocks) = (each.next().unwrap(), each.collect::<Vec<_>>());
        assert!(!rest.contains(MARK));
        assert_eq!(blocks, kept[had..], "{out:?}");
        (why.into(), rest.into())
    }

    fn say(line: &str, kept: &[String]) -> (String, Vec<(usize, usize)>, String) {
        let inside = kept.iter().filter(|s| within(line, s)).cloned();
        let said = unfold(core::iter::once(line.to_owned()).chain(inside).collect());
        assert!(!said.bang);
        (said.text, said.pasted.iter().map(|p| (p.0, p.1)).collect(), said.images)
    }

    fn image(n: usize) -> Clip {
        Clip::Image(format!(",\"path\":\"/图/{n}\",\"blob\":\"{n}\"}}"))
    }

    fn text(s: &str) -> Clip {
        Clip::Text(s.into())
    }

    /// 贴的三种都收成块，短的字照原样；命令行里还写着的换回内容，前后有没有空格、几个连着、先后换了都一样，没有写着的不带。
    #[test]
    fn what_was_pasted_comes_back_where_it_is_still_written() {
        let (long, mut kept) = ("一\\n\t二\r\n".repeat(11), Vec::new());
        assert_eq!(paste(vec![text("短的 [图片 9]\r\n\t二\n\n")], &mut kept), (String::new(), "短的 [图片 9]\n\t二\n\n".into()));
        assert_eq!(paste(vec![text(&long)], &mut kept), (String::new(), "[已粘贴 11 行]".into()));
        assert_eq!(paste(vec![image(1), Clip::File("'/甲/说明 一😀.md'".into(), 1), image(2)], &mut kept), (String::new(), "[图片 1] [说明 一😀.md] [图片 2]".into()));
        assert_eq!(kept.len(), 4);
        assert!(kept.iter().all(|s| !s.contains('\n')), "{kept:?}");

        let plain = "一\\n    二\n".repeat(11);
        let items = [1, 2].map(|n| format!("{{\"name\":\"图片 {n}\",\"path\":\"/图/{n}\",\"blob\":\"{n}\"}}"));
        let got = say("[图片 2]看[已粘贴 11 行][图片 1]\n和[说明 一😀.md]，[图片 2] [图片 3] [已粘贴", &kept);
        let from = "[图片 2]看".len();
        assert_eq!(got, (format!("[图片 2]看{plain}[图片 1]\n和'/甲/说明 一😀.md'，[图片 2] [图片 3] [已粘贴"), vec![(from, from + plain.len())], format!("{},{}", items[1], items[0])));
        assert_eq!(say("只说这个😀", &kept), ("只说这个😀".into(), vec![], String::new()));
        assert!(!within("[图片 1", &kept[1]) && within("a[图片 1]", &kept[1]) && !within("[图片 1]", "[图片 1]"));
        // 再贴的时候交来的只有开头的一截，认得出是哪一块，编号也接得上。
        let mut short: Vec<String> = kept.iter().map(|s| s.chars().take(60).collect()).collect();
        assert_eq!(paste(vec![text(&long), image(3)], &mut short), (String::new(), "[已粘贴 11 行] [图片 3]".into()));
    }

    /// 块上写的一样、内容不一样的分得开；内容也一样的就是那一块。
    #[test]
    fn two_blocks_never_read_the_same() {
        let (mut kept, one, two) = (Vec::new(), "一".repeat(801), "二".repeat(801));
        let mut line = |s: Clip| paste(vec![s], &mut kept).1;
        let got = [text(&one), text(&two), text(&one), text(&two), text(&"三".repeat(801))].map(&mut line);
        assert_eq!(got, ["[已粘贴 1 行]", "[已粘贴 1 行 (2)]", "[已粘贴 1 行]", "[已粘贴 1 行 (2)]", "[已粘贴 1 行 (3)]"]);
        // 文件也叫这个名字的。
        assert_eq!(line(Clip::File("/甲/已粘贴 1 行".into(), 1)), "[已粘贴 1 行 (4)]");
        assert_eq!(kept.len(), 4);
        let got = say("[已粘贴 1 行 (2)][已粘贴 1 行][已粘贴 1 行 (4)]", &kept);
        assert_eq!(got, (format!("{two}{one}/甲/已粘贴 1 行"), vec![(0, two.len()), (two.len(), two.len() + one.len())], String::new()));
        // 换了界面语言的，不一定写在方括号里。
        let mut kept = Vec::new();
        assert_eq!(["甲", "乙"].map(|s| fold(&mut kept, TEXT, "贴的字".into(), s)), ["贴的字", "贴的字 (2)"]);
    }

    /// 文件写它的名字，不带引号；交给 AI 的是路径。
    #[test]
    fn a_file_is_written_by_its_name() {
        for (path, name) in [("/a/b.md", "[b.md]"), ("'/a b/'", "[a b]"), ("\"/a/it's 😀\"", "[it_s 😀]"), ("/a/o'", "[o_]"), ("/", "[/]"), ("'/甲/一\n二'", "[一_二]"), if cfg!(target_os = "macos") { ("/usr/bin", "[bin/]") } else { ("/sys/class", "[class/]") }] {
            let mut kept = Vec::new();
            assert_eq!(paste(vec![Clip::File(path.into(), 1)], &mut kept), (String::new(), name.into()));
            assert_eq!(say(&["看", name].concat(), &kept), (["看", path].concat(), vec![], String::new()));
        }
        assert_eq!(fmt::unquoted("'"), "");
    }

    /// 贴在命令里的文件只会是一个参数：叫什么、停在哪种引号里、哪一种 shell，读出来都一字不差，一个字也不会执行。截图照样收；字再长也照原样。
    #[test]
    fn a_command_gets_what_was_copied_itself() {
        let (mut kept, long) = (Vec::new(), "if x; then\n\tprintf '一\\n'\nfi\n".repeat(9));
        let mut line = |got, on, shell| {
            let out = answer(got, 0, &mut kept, shell, Some((on, false)));
            let line = if shell == 0 { out.strip_prefix("0 \n\n").unwrap() } else { out.split_once('\0').unwrap().0 };
            (line.to_owned(), kept.len())
        };
        assert_eq!(line(vec![Clip::File("'/a b/c'".into(), 1)], '"', 0).0, "/a b/c");
        for on in [' ', '\'', '"', '?'] {
            assert_eq!([0, 1, 2].map(|shell| line(vec![text(&long)], on, shell)), [0; 3].map(|_| (long.clone(), 0)), "{on}");
        }
        let odd = "/tmp/a'b\\ \tc$x`y`\"(1)&~*?[]{}<>|;#!^%+😀\n二\\'.png\\";
        for (i, name) in super::super::SHELLS.lines().enumerate() {
            for (on, end) in [(' ', ""), ('\'', "'"), ('"', "\"")] {
                let image = Clip::Image(fmt::fill(",\"path\":\"@\",\"blob\":\"ab12\"}", &[fmt::Arg::S(odd)]));
                let words = [Clip::File(format!("\"{odd}\""), 1), image, Clip::File("/$(exit 3)'$(exit 4)' -x".into(), 1)].map(|got| line(vec![got], on, i));
                assert!(words.iter().all(|w| w.1 == 0));
                let all = words.iter().fold(String::from("printf '%s\\n'"), |s, w| s + " " + end + &w.0 + end);
                let Ok(out) = std::process::Command::new(name).args(["-c", &all]).output() else { continue };
                let want = format!("{odd}\n{odd}\n/$(exit 3)'$(exit 4)' -x\n");
                assert_eq!(String::from_utf8(out.stdout).unwrap(), want, "{name} {on} {all}");
            }
        }
        // 说不准停在哪里的，收成块；一个接一个，各以 NUL 结尾。
        let file = |s: &str, spot| answer(vec![Clip::File(s.into(), 1)], 0, &mut Vec::new(), 1, Some(spot));
        assert!(file("/a/b;c", ('?', false)).starts_with("\\[b_c\\]\0\0\u{1e}f[b_c]\u{1e}"));
        assert!(file("/a/!a", ('"', true)).starts_with("[_a]\0\0\u{1e}f[_a]\u{1e}"));
        assert!(file("/a/!a", (' ', true)).starts_with("'[_a]'\0\0\u{1e}f[_a]\u{1e}"));
        assert_eq!(file("/a/$a", ('"', true)), "/a/\\$a\0\0");
        // 看得见的字只有一段。
        assert_eq!([1, 2].map(|shell| answer(vec![text("ls\n")], 0, &mut Vec::new(), shell, None)), ["ls\n\0"; 2]);
        let shot = ",\"path\":\"/数据/blobs/ab/ab12\",\"blob\":\"ab12\"}";
        let mut kept = Vec::new();
        assert_eq!(answer(vec![Clip::Image(shot.into())], 0, &mut kept, 0, Some((' ', false))), format!("0 {} \n\n{}\n'[图片 1]'", kept[0].len(), kept[0]));
        assert!(open(&kept[0]).unwrap().3 == format!("{{\"name\":\"图片 1\"{shot}"));
    }

    #[test]
    fn the_quote_the_cursor_is_in() {
        let known = [("", ' '), ("cat ", ' '), ("cat '", '\''), ("cat 'a' \"it's ", '"'), ("a \\\" ", ' '), ("\"a\\\" ", '"'), ("echo \"$(cat ", ' '), ("echo \"$(cat 'a') (", '"'), ("(a \"b\") '", '\''), ("😀'一", '\''), ("a <<<b ", ' '), ("echo \"\n", '"'), ("a#b ", ' '), ("# 'a\nls ", ' '), ("echo {a", ' ')];
        for (left, on) in known {
            assert_eq!([0, FISH].map(|shell| quoted(left, shell)), [on; 2], "{left}");
        }
        for left in ["echo \\", "# a", "ls # 'x' ", "# a\n# b ", "cat <<E\n", "echo `ls ", "echo \"`ls ", "echo $((1+", "((x=", "echo ${x:-", "echo \"${x:-", "echo $'a", "echo $[1+", "x=$(case a in a) echo "] {
            assert_eq!(quoted(left, 0), '?', "{left}");
        }
        for left in ["echo `ls` $((1+2)) ${x} \"$(ls)`ls \"a\"`\" ", "a && (ls; "] {
            assert_eq!(quoted(left, 0), ' ', "{left}");
        }
        assert_eq!([0, FISH].map(|shell| quoted("'a\\' ", shell)), [' ', '\'']);
    }

    /// 文件叫什么都行：块上写的留在一行的头一个词，三种 shell 都看不出别的意思。
    #[test]
    fn no_name_reads_as_a_command() {
        for (name, want) in [("a;reboot;.txt", "[a_reboot_.txt]"), ("报告(1).pdf", "[报告_1_.pdf]"), ("$(x) `y`", "[__x_ _y_]"), ("-rf=x", "[-rf_x]"), (" [ x", "[_ x]"), ("AT&T's 50%~!.md", "[AT_T_s 50___.md]")] {
            assert_eq!(paste(vec![Clip::File(format!("/a/{name}"), 1)], &mut Vec::new()).1, want);
        }
    }

    /// 几样里有收不成的：收成的照样插，说最后一样为什么。
    #[test]
    fn what_cannot_be_pasted_is_told() {
        let mut kept = Vec::new();
        assert_eq!(paste(vec![Clip::Big(5, 2000), image(1), Clip::Lost], &mut kept), (tx::CLIP_LOST.get().into(), "[图片 1]".into()));
        assert_eq!(paste(vec![Clip::Nothing], &mut kept), (tx::CLIP_EMPTY.get().into(), String::new()));
        assert_eq!(paste(vec![], &mut kept), (String::new(), String::new()));
        assert_eq!(kept.len(), 1);
    }
}
