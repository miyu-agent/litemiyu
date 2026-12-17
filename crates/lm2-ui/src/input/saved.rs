//! 输入历史记在文件里（Miyu 蓝图「输入历史列表」第 8 条：所有会话一起、重启以后还在）：每发一句追加一行 JSON，粘贴块
//! 原样记，图片块记的是文件的路径（不记图片的字节）；写不进、读不懂的不管，照常用。搬自 Miyu 终端的 `input/saved.rs`。LiteMiyu 起来时不读（红线 4：启动只做画第一屏要
//! 的事），第一次翻历史（`↑`、`Ctrl+R`）时才读回来（`InputBox::recall_saved`）；附件、文件块、搬旧位置那几样没搬。

use std::cell::RefCell;
use std::io::Seek;
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use crate::json::{Error, Fields, FromJson, Value};

mod rewrite;
mod whole;

pub(super) use rewrite::Read;

use super::past::Spot;
use super::pasted::Block;
use super::{Draft, Sent};

/// 读回最近几条（Miyu `layout.json` 的 `history_keep`）。
pub const KEEP: usize = 1000;

/// 一块粘贴的原文最多记进文件多少字节（LM-14，2026-11-28 帮手八十七）：原来整份记、没有上限，贴过几十次构建日志以后
/// 文件几十 MB，第一次翻历史在主线程整份读、`Ctrl+R` 开列表时整份读进内存。超过的只记开头这么多（切在字的边界上），
/// 块的标签照旧在话里；从文件读回的那一句，这一块只有开头这一截。内存里最近的几句（`past.rs`）照旧是整份。
pub const BLOCK_KEEP: usize = 64 * 1024;

/// `text` 的前 [`BLOCK_KEEP`] 个字节以内，切在字的边界上。
fn kept(text: &str) -> &str {
    if text.len() <= BLOCK_KEEP {
        return text;
    }
    let mut end = BLOCK_KEEP;
    while !text.is_char_boundary(end) {
        end -= 1;
    }
    &text[..end]
}

/// 记输入历史的那个文件；没有的（单元测试、找不到数据根）什么都不记。
///
/// 记进去、读回来过的那几份文件开着留在 `files` 里（`past.rs`：内存里只留最近几句，更早的照位置从这里读回）：别的会话
/// 把文件重写了（[`Saved::load`] 行数多过两倍时换一份新的）也不要紧，留着的还是原来那一份，里面的字不会变。
#[derive(Debug, Default)]
pub struct Saved {
    pub(super) path: Option<PathBuf>,
    pub(super) files: RefCell<Vec<std::fs::File>>,
}

/// 文件里的一行。格式同旧程序 serde 派生的一字不差（[`Line::write`]、[`FromJson`]）。
#[derive(Debug)]
pub(super) struct Line {
    /// 什么时候发的：毫秒。
    at: u64,
    /// 输入框里的样子。
    text: String,
    /// 粘贴块、附件、文件块。没有的不写、缺了当空的。
    blocks: Vec<SavedBlock>,
    /// `!` 打头的是话（[`Sent::words`]）：只这样的写 `"words":true`，缺了的（旧文件）照命令认。
    words: bool,
}

/// 一块。
#[derive(Debug)]
struct SavedBlock {
    start: usize,
    end: usize,
    text: String,
    /// 文件块的文件（Miyu 终端 `input/saved.rs` 同名的那一项）。没有的不写。
    path: Option<PathBuf>,
    /// 图片块（LM-28）：`path` 那个文件当图片发。别的块不写这一格。
    image: bool,
}

impl Saved {
    /// 记在 `path`。
    pub fn at(path: Option<PathBuf>) -> Self {
        Self {
            path,
            files: RefCell::default(),
        }
    }

    /// 读回最近的 `keep` 条，旧的在前；连着一样的只留一条（单元测试照它查读法，界面用 [`Saved::spots`]）。
    #[cfg(test)]
    pub fn load(&self, keep: usize) -> Vec<Sent> {
        let (spots, _) = self.spots(keep, None);
        spots.iter().filter_map(|spot| self.read(*spot)).collect()
    }

    /// 追加一句；记进去了的交回它在文件里的位置（[`Saved::read`] 照它读回），没有文件、写不进的是 `None`。
    pub fn append(&self, sent: &Sent) -> Option<Spot> {
        let path = self.path.as_ref()?;
        let mut line = Line::of(sent).write()?;
        line.push('\n');
        // 别的窗口重写这个文件时（[`Saved::rewrite`]）等它换完再写，免得写进它正要换掉的那一份（清单丁 6）。
        let shared = rewrite::shared(path);
        let mut file = open(path, true).ok()?;
        // 写不进（满了、没权限）：这一句不记，照常用。一次写完整行（原来分两次写字和换行，文件里一个字节都不变）。
        whole::whole(&mut file, line.as_bytes())?;
        // 等不到锁、不拿锁写的：写的时候文件被换掉了的照现在那一份再记一次（`rewrite.rs` 的 `unlocked`）。
        if shared.is_none() {
            file = rewrite::unlocked(path, file, line.as_bytes())?;
        }
        // 接在后面写的：写完以后的位置就是这一行的末尾。
        let end = usize::try_from(file.stream_position().ok()?).ok()?;
        let offset = end.checked_sub(line.len())?;
        let index = self.keep_open(file);
        Some(Spot::new(index, offset, &line.as_bytes()[..line.len() - 1]))
    }
}

/// 把这几句写成文件里的样子（一句一行）。
fn body(sent: &[Sent]) -> String {
    sent.iter()
        .filter_map(|s| Line::of(s).write())
        .map(|l| l + "\n")
        .collect()
}

/// 打开（没有的建上，连目录）：只给自己读写。`append` 是接在后面，不然从头写。
pub(super) fn open(path: &Path, append: bool) -> std::io::Result<std::fs::File> {
    if let Some(dir) = path.parent() {
        lm2_core::private::dirs(dir)?;
    }
    let mut options = std::fs::OpenOptions::new();
    options.create(true).write(true);
    if append {
        // 留着读回（`Saved::read`）。
        options.append(true).read(true);
    } else {
        options.truncate(true);
    }
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    options.open(path)
}

/// 一行读成发过的一句；读不懂的是 `None`。
pub(super) fn parse(line: &str) -> Option<Sent> {
    crate::json::from_str::<Line>(line)
        .ok()
        .map(Line::into_sent)
}

impl Line {
    fn of(sent: &Sent) -> Self {
        let at = sent
            .at
            .duration_since(UNIX_EPOCH)
            .map_or(0, |d| u64::try_from(d.as_millis()).unwrap_or(u64::MAX));
        let blocks = sent
            .draft
            .blocks
            .iter()
            .map(|b| SavedBlock {
                start: b.start,
                end: b.end,
                // 粘贴块的原文只记开头一截；文件块、图片块的字是路径、块上的字，照原样。
                text: match b.path.is_none() && !b.image {
                    true => kept(&b.text).to_string(),
                    false => b.text.to_string(),
                },
                path: b.path.clone(),
                image: b.image,
            })
            .collect();
        Self {
            at,
            text: sent.draft.text.clone(),
            blocks,
            words: sent.words,
        }
    }

    /// 读成发过的一句；块的位置对不上字的（手改坏了）不要块，字照留。块要一块接一块往后排、互不压着（`Draft::expand`
    /// 照这个顺序切）。
    pub(super) fn into_sent(self) -> Sent {
        let text = self.text;
        let fits = |b: &SavedBlock| {
            b.start <= b.end
                && b.end <= text.len()
                && text.is_char_boundary(b.start)
                && text.is_char_boundary(b.end)
        };
        let in_order = self.blocks.windows(2).all(|w| w[0].end <= w[1].start);
        let blocks = if in_order && self.blocks.iter().all(fits) {
            self.blocks
                .into_iter()
                .map(|b| Block {
                    start: b.start,
                    end: b.end,
                    text: b.text.into(),
                    path: b.path,
                    image: b.image,
                })
                .collect()
        } else {
            Vec::new()
        };
        Sent {
            draft: Draft { text, blocks },
            at: UNIX_EPOCH + Duration::from_millis(self.at),
            words: self.words,
        }
    }
}

impl Line {
    /// 写成一行（不带换行）：格的先后、哪几格空的不写，同旧程序 serde 派生的（`at`、`text`、`blocks`；块是 `start`、`end`、
    /// `text`、`path`、`image`）。不经 [`Value`]：它的对象照键的字典序排，先后就变了。路径不是 UTF-8 的整行不写（同 serde
    /// 写 `PathBuf` 出错，这一句不记）。
    fn write(&self) -> Option<String> {
        let mut out = String::new();
        out.push_str("{\"at\":");
        out.push_str(&self.at.to_string());
        out.push_str(",\"text\":");
        lm2_json::quote(&mut out, &self.text);
        if !self.blocks.is_empty() {
            out.push_str(",\"blocks\":[");
            for (i, block) in self.blocks.iter().enumerate() {
                if i > 0 {
                    out.push(',');
                }
                block.write(&mut out)?;
            }
            out.push(']');
        }
        if self.words {
            out.push_str(",\"words\":true");
        }
        out.push('}');
        Some(out)
    }
}

impl SavedBlock {
    /// 写一块，接在 `out` 后面；路径不是 UTF-8 的是 `None`。
    fn write(&self, out: &mut String) -> Option<()> {
        out.push_str("{\"start\":");
        out.push_str(&self.start.to_string());
        out.push_str(",\"end\":");
        out.push_str(&self.end.to_string());
        out.push_str(",\"text\":");
        lm2_json::quote(out, &self.text);
        if let Some(path) = &self.path {
            out.push_str(",\"path\":");
            lm2_json::quote(out, path.to_str()?);
        }
        if self.image {
            out.push_str(",\"image\":true");
        }
        out.push('}');
        Some(())
    }
}

/// 读一行：同旧程序 serde 派生的读法，`blocks` 缺了当空的，别的缺了报错，不认得的格不管。
impl FromJson for Line {
    fn from_json(value: Value) -> Result<Self, Error> {
        let mut f = Fields::of(value, "struct Line")?;
        Ok(Self {
            at: f.take("at")?,
            text: f.take("text")?,
            blocks: f.or_default("blocks")?,
            words: f.or_default("words")?,
        })
    }
}

/// 读一块：`path`、`image` 缺了当没有，别的缺了报错，不认得的格不管。
impl FromJson for SavedBlock {
    fn from_json(value: Value) -> Result<Self, Error> {
        let mut f = Fields::of(value, "struct SavedBlock")?;
        Ok(Self {
            start: f.take("start")?,
            end: f.take("end")?,
            text: f.take("text")?,
            path: f.or_default::<Option<String>>("path")?.map(PathBuf::from),
            image: f.or_default("image")?,
        })
    }
}

/// 现在的时刻（发一句时记），截到毫秒：和记进文件、读回来的一样，读回来时认得出这一次发过的哪几句已经在文件里。
pub fn now() -> SystemTime {
    let millis = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| u64::try_from(d.as_millis()).unwrap_or(u64::MAX));
    UNIX_EPOCH + Duration::from_millis(millis)
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;

    use super::{Line, Saved, now};
    use crate::input::pasted::Block;
    use crate::input::{Draft, Sent};

    /// 测试的临时目录：放在仓库的 `target/` 下，不放 `/tmp`。
    fn scratch(name: &str) -> PathBuf {
        std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../target/lm2-ui-tests")
            .join(format!("{name}-{}", std::process::id()))
    }

    fn sent(text: &str) -> Sent {
        Sent {
            draft: Draft::plain(text),
            at: now(),
            words: false,
        }
    }

    /// LM-14 的红测试：贴了一大段（几百 kB 的中文日志、表情结尾）的那一句记进文件时，粘贴块只记开头一截；读回来块的
    /// 标签、位置照旧，原文是开头那一截。
    #[test]
    fn a_huge_pasted_block_is_kept_to_its_head_in_the_file() {
        let dir = scratch("huge");
        let path = dir.join("history.jsonl");
        let saved = Saved::at(Some(path.clone()));
        let full = "编译日志：链接器报错，未定义的符号😀\n".repeat(8000);
        let mut pasted = sent("看看 [粘贴 8000 行]");
        pasted.draft.blocks.push(Block {
            start: 7,
            end: 24,
            text: full.as_str().into(),
            path: None,
            image: false,
        });
        saved.append(&pasted);
        let size = std::fs::metadata(&path).unwrap().len();
        assert!(size < 200 * 1024, "文件 {size} 字节");
        let back = Saved::at(Some(path.clone())).load(10);
        assert_eq!(back[0].draft.text, "看看 [粘贴 8000 行]");
        let block = &back[0].draft.blocks[0];
        assert_eq!((block.start, block.end), (7, 24));
        assert!(block.text.len() <= 64 * 1024 && block.text.len() > 60 * 1024);
        assert!(
            full.starts_with(&*block.text),
            "是开头那一截，切在字的边界上"
        );
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn sent_lines_come_back_after_a_restart_with_their_blocks() {
        let dir = scratch("saved");
        let path = dir.join("history.jsonl");
        let saved = Saved::at(Some(path.clone()));
        saved.append(&sent("第一句"));
        let mut pasted = sent("看看 [粘贴 3 行]");
        pasted.draft.blocks.push(Block {
            start: 7,
            end: 21,
            text: "a\nb\nc".into(),
            path: None,
            image: false,
        });
        saved.append(&pasted);
        saved.append(&sent("看看 [粘贴 3 行]"));
        std::fs::write(
            &path,
            std::fs::read_to_string(&path).unwrap() + "坏的一行\n",
        )
        .unwrap();
        let back = Saved::at(Some(path.clone())).load(10);
        let texts: Vec<&str> = back.iter().map(|s| s.draft.text.as_str()).collect();
        assert_eq!(
            texts,
            ["第一句", "看看 [粘贴 3 行]", "看看 [粘贴 3 行]"],
            "读不懂的行不管"
        );
        assert_eq!(back[1].draft.blocks.len(), 1, "粘贴块原样回来");
        assert_eq!(&*back[1].draft.blocks[0].text, "a\nb\nc");
        assert!(back[2].draft.blocks.is_empty());
        use std::os::unix::fs::PermissionsExt;
        let mode = std::fs::metadata(&path).unwrap().permissions().mode();
        assert_eq!(mode & 0o777, 0o600, "只给自己读写");
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn only_the_latest_are_kept_and_a_long_file_is_rewritten() {
        let dir = scratch("keep");
        let path = dir.join("history.jsonl");
        let saved = Saved::at(Some(path.clone()));
        for i in 0..7 {
            saved.append(&sent(&format!("第 {i} 句")));
        }
        let back = saved.load(3);
        let texts: Vec<&str> = back.iter().map(|s| s.draft.text.as_str()).collect();
        assert_eq!(texts, ["第 4 句", "第 5 句", "第 6 句"]);
        let lines = std::fs::read_to_string(&path).unwrap().lines().count();
        assert_eq!(lines, 3, "多过两倍：重写成只留这几条");
        assert!(Saved::default().load(3).is_empty(), "没有文件的什么都不记");
        std::fs::remove_dir_all(&dir).unwrap();
    }

    /// 审计 2026-11-18 #059：手改坏了（或者别的版本写的）`history.jsonl` 里两块倒着排、互相压着，每块单看都在字的范围里、
    /// 落在字的边界上。原来只查每一块自己，读回来照留；翻到这一句回车发出去、复制时换回原文（`Draft::expand`）切片倒着切，
    /// 当场崩（`byte range starts at 11 but ends at 0`）。块的位置对不上的照「不要块、字照留」。
    #[test]
    fn blocks_out_of_order_are_dropped_instead_of_crashing() {
        let dir = scratch("saved-order");
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("history.jsonl");
        std::fs::write(
            &path,
            concat!(
                r#"{"at":1,"text":"hello world","blocks":[{"start":6,"end":11,"text":"B"},{"start":0,"end":5,"text":"A"}]}"#,
                "\n",
                r#"{"at":2,"text":"hello there","blocks":[{"start":0,"end":8,"text":"A"},{"start":6,"end":11,"text":"B"}]}"#,
                "\n",
            ),
        )
        .unwrap();
        let back = Saved::at(Some(path)).load(10);
        std::fs::remove_dir_all(&dir).unwrap();
        assert_eq!(back.len(), 2);
        for sent in &back {
            assert_eq!(
                sent.draft.expand(),
                sent.draft.text,
                "位置对不上的块不要，字照留"
            );
        }
    }

    /// 旧程序照 serde 派生写出来的几行：拿旧 `input/saved.rs` 的两个结构（字段、`#[serde(...)]` 一字不差）配 serde 1.0.229、
    /// serde_json 1.0.154（旧程序锁的版本）真写出来的，原样抄来。没有块的、空字、`u64` 最大的时刻、粘贴块、图片块（带
    /// `path`、`image`）、文件块（只带 `path`）、各种要转义的字（引号、反斜杠、`\b`、`\f`、别的控制字符写 `\u00XX`，DEL、
    /// U+2028、`/` 照原样）。
    const OLD_LINES: [&str; 5] = [
        r#"{"at":1764000000000,"text":"第一句"}"#,
        r#"{"at":0,"text":""}"#,
        r#"{"at":18446744073709551615,"text":"看看 [粘贴 3 行]","blocks":[{"start":7,"end":21,"text":"a\nb\nc"}]}"#,
        r#"{"at":2,"text":"[图片 1] 和 [文件 a.txt]","blocks":[{"start":0,"end":10,"text":"[图片 1]","path":"/home/u/图 片.png","image":true},{"start":15,"end":29,"text":"[文件 a.txt]","path":"/srv/a.txt"}]}"#,
        "{\"at\":3,\"text\":\"引号\\\" 反斜杠\\\\ 制表\\t 回车\\r 退格\\b 换页\\f 控制\\u0001\\u001b[31m 删\u{7f} 行分隔\u{2028} 斜杠/ 表情😀 \\u0000\",\"blocks\":[{\"start\":0,\"end\":3,\"text\":\"x\\u001fy\",\"path\":\"C:\\\\路径\\\\\\\"q\\\"\"}]}",
    ];

    /// 换掉 serde 以后（七之四）`history.jsonl` 一个字节都不变：旧程序写的行读得进，读进来再写出去、经过发过的一句再写出去，
    /// 都和原来一字不差。
    #[test]
    fn old_lines_read_back_and_write_out_byte_for_byte() {
        for old in OLD_LINES {
            let line: Line = crate::json::from_str(old).expect(old);
            assert_eq!(line.write().as_deref(), Some(old), "读进来再写出去");
            let sent = line.into_sent();
            assert_eq!(
                Line::of(&sent).write().as_deref(),
                Some(old),
                "经过发过的一句再写出去"
            );
        }
    }

    /// 读法同 serde 派生的：缺了 `blocks`、块缺了 `path`、`image` 的当没有，多了不认得的格不管；缺了别的格、类型不对的整行
    /// 不要。路径不是 UTF-8 的整行不写（serde 写 `PathBuf` 出错）。
    #[test]
    fn lines_read_like_serde_and_a_non_utf8_path_is_not_written() {
        for good in [
            r#"{"text":"a","at":5,"extra":[1,{"x":null}]}"#,
            r#"{"at":5,"text":"ab","blocks":[{"start":0,"end":1,"text":"a","path":null,"more":1}]}"#,
            r#" {"at":5,"text":"a","blocks":[]} "#,
        ] {
            assert!(crate::json::from_str::<Line>(good).is_ok(), "{good}");
        }
        for bad in [
            r#"{"text":"a"}"#,
            r#"{"at":5}"#,
            r#"{"at":-1,"text":"a"}"#,
            r#"{"at":1.0,"text":"a"}"#,
            r#"{"at":"5","text":"a"}"#,
            r#"{"at":5,"text":null}"#,
            r#"{"at":5,"text":"a","blocks":null}"#,
            r#"{"at":5,"text":"a","blocks":[{"start":0,"text":"a"}]}"#,
            r#"{"at":5,"text":"a","blocks":[{"start":0,"end":1,"text":"a","image":1}]}"#,
            r#"{"at":5,"text":"a","blocks":[{"start":0,"end":1,"text":"a","path":3}]}"#,
            r#"{"at":5,"text":"a"} x"#,
            "坏的一行",
        ] {
            assert!(crate::json::from_str::<Line>(bad).is_err(), "{bad}");
        }
        use std::os::unix::ffi::OsStrExt;
        let mut sent = sent("ab");
        sent.draft.blocks.push(Block {
            start: 0,
            end: 1,
            text: "a".into(),
            path: Some(PathBuf::from(std::ffi::OsStr::from_bytes(b"/x/\xff"))),
            image: false,
        });
        assert_eq!(Line::of(&sent).write(), None);
    }
}
