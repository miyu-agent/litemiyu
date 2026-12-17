//! 两种接口的测试共用的：几条记录交给编码器、只数字节的 `Write`、带图的记录、读一份流。

use std::io::{self, Write};
use std::path::{Path, PathBuf};

use crate::drivers::media::Image;
use crate::drivers::{Driver, Frame, Item, Items, Media};
use crate::openai::{Call, Piece, Reply};

/// 工具说明里只有 `read`（同旧测试的 `read_tool`）。
pub const READ_TOOL: &str = r#"[{"type":"function","function":{"name":"read","description":"Read a text file.","parameters":{"type":"object","properties":{"path":{"type":"string"}},"required":["path"]}}}]"#;

/// 请求里的一条（[`Item`] 的自己拿着字节的那一份）。
#[derive(Clone, Default)]
pub struct Owned {
    pub line: Option<Vec<u8>>,
    pub before: Option<Vec<u8>>,
    pub after: Option<Vec<u8>>,
}

/// 几条记录，照先后交给编码器。
pub struct Lines(pub Vec<Owned>);

impl Items for Lines {
    fn each(&mut self, each: &mut dyn FnMut(Item<'_>) -> io::Result<()>) -> io::Result<()> {
        for o in &self.0 {
            each(Item {
                line: o.line.as_deref(),
                before: o.before.as_deref(),
                after: o.after.as_deref(),
            })?;
        }
        Ok(())
    }
}

/// 只有记录的几条。
pub fn lines(records: Vec<Vec<u8>>) -> Lines {
    Lines(
        records
            .into_iter()
            .map(|line| Owned {
                line: Some(line),
                ..Owned::default()
            })
            .collect(),
    )
}

/// 只数字节的 `Write`。
pub struct Count(pub u64);

impl Write for Count {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        self.0 += buf.len() as u64;
        Ok(buf.len())
    }
    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

/// 没有图的请求用的。
pub fn media(sees: bool) -> Media<'static> {
    Media {
        sees,
        blobs: Path::new("/nonexistent-lm2-blobs"),
        counting: false,
        replay: crate::models::Replay::Echo,
    }
}

/// 照 `driver` 写一份请求；另拿只数字节的写一遍（图只数大小），核对两遍一样长。
pub fn encode(
    driver: Driver,
    frame: &Frame<'_>,
    media: &Media<'_>,
    items: &mut dyn Items,
) -> String {
    let mut out = Vec::new();
    crate::drivers::write(driver, frame, media, items, &mut out).expect("编得出");
    let counting = Media {
        counting: true,
        ..*media
    };
    let mut count = Count(0);
    crate::drivers::write(driver, frame, &counting, items, &mut count).expect("数得出");
    assert_eq!(count.0, out.len() as u64, "先数的长度和真写的一样");
    String::from_utf8(out).expect("请求是 UTF-8")
}

/// 一条回答记录记上 `frame` 的指纹（CT-7a1）：带签名的思考块照它判还能不能回传，记着这一次的才回传。
pub fn bound_to(record: Vec<u8>, frame: &Frame<'_>) -> Vec<u8> {
    let mut line = record;
    assert_eq!(line.pop(), Some(b'}'));
    line.extend_from_slice(format!(r#","bound":"{}"}}"#, super::fingerprint(frame)).as_bytes());
    line
}

/// 一条带图的 `user` 记录：`images` 接在后面。
pub fn with_images(record: Vec<u8>, images: &[Image]) -> Vec<u8> {
    let mut line = record;
    assert_eq!(line.pop(), Some(b'}'));
    line.extend_from_slice(br#","images":["#);
    for (i, image) in images.iter().enumerate() {
        if i > 0 {
            line.push(b',');
        }
        let mut w = lm2_json::Writer::new(&mut line);
        image.write(&mut w).expect("写进 Vec");
    }
    line.extend_from_slice(b"]}");
    line
}

/// 一个测试自己的 blob 目录（先清空）。
pub fn blob_dir(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("lm2-drivers-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    dir
}

/// 旧测试里的那张「图」：PNG 的头 16 个字节，base64 是 `iVBORw0KGgoAAAANSUhEUg==`。
pub const PNG: &[u8] = b"\x89PNG\r\n\x1a\n\0\0\0\rIHDR";

/// 一次回答：正文、思考、调用（编号、名字、参数）、`kept`。
pub fn reply(text: &str, reasoning: &str, calls: &[(&str, &str, &str)], kept: &str) -> Reply {
    Reply {
        text: text.into(),
        reasoning: reasoning.into(),
        calls: calls
            .iter()
            .map(|&(id, name, args)| Call {
                id: id.into(),
                name: name.into(),
                arguments: args.into(),
            })
            .collect(),
        kept: kept.as_bytes().to_vec(),
        ..Reply::default()
    }
}

/// 交给界面的几段，写成一行一行的字（`text …`、`reasoning …`、`call <k> <名字>`、`args <k> …`）。
pub fn pieces(p: Piece<'_>) -> String {
    match p {
        Piece::Text(t) => format!("text {t}"),
        Piece::Reasoning(t) => format!("reasoning {t}"),
        Piece::Call { index, name } => format!("call {index} {name}"),
        Piece::CallArgs { index, text } => format!("args {index} {text}"),
    }
}

/// 解码器交回的。
pub type Got = Result<Reply, Box<(Reply, String)>>;

/// 一种接口的解码器（`stream`）。
pub type Decoder = fn(&mut dyn io::BufRead, &mut dyn FnMut(Piece<'_>)) -> Got;

/// 读一份流，交回结果和交给界面的几段。
pub fn read(stream: Decoder, sse: &str) -> (Got, Vec<String>) {
    let mut seen = Vec::new();
    let mut src = sse.as_bytes();
    let got = stream(&mut src, &mut |p| seen.push(pieces(p)));
    (got, seen)
}
