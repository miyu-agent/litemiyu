//! 读、写配置文件（阶段 2 块五 T2，照 litemiyu `lm-engine/src/store/config_file.rs`、`secrets.rs` 的行为）：`config.toml`、
//! `secrets.toml` 都照它读、写；在字上怎么改一项在 [`crate::toml::edit`]，密钥文件的字在 [`crate::secrets`]。
//!
//! 读（[`read`]）：没有这个文件的是空的；超过 1 MiB 的不读（读到上限多一个字节就停）；开头的 UTF-8 BOM 去掉，记下有没有（写回
//! 时照样加回）；不是 UTF-8 的报错。
//!
//! 写（[`write`]）：
//!
//! 1. 顺着链接写：一层层找到它指向的本体（相对的照链接所在的目录接，最多 40 层，绕圈的报错），写本体，链接本身不动。
//! 2. 先写临时文件再改名：临时文件建在本体旁边，`.<文件名>.<进程号>-<计数>.tmp`，只许新建；写完、同步，权限照 [`Mode`]，再改名
//!    盖上本体，再同步目录。写到一半断电，磁盘上还是原来那一份。
//! 3. 改名之前再读一次本体：和调的一方上一次读到的字节不一样（这一瞬间有人手改），放弃这一次（[`WriteError::Changed`]），由它
//!    重读再来（[`update`] 最多三次）。旧程序比的是整份的 SHA-256，这里直接比字节，一样的。

use std::collections::BTreeSet;
use std::fmt;
use std::fs::{self, File, OpenOptions};
use std::io::{self, Read, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};

/// 一份配置文件最多多大：1 MiB。
pub const LIMIT: u64 = 1024 * 1024;

/// 开头的 UTF-8 BOM。
const BOM: &str = "\u{FEFF}";

/// 替换前发现手改了，最多重来几次。
const TRIES: usize = 3;

/// 顺着链接最多找几层。
const LINKS: usize = 40;

/// 读好的一份。
#[derive(Clone, PartialEq, Eq)]
pub struct Text {
    /// 字，开头的 BOM 去掉了。
    pub text: String,
    /// 开头有没有 BOM：写回时照样加回。
    pub bom: bool,
    /// 读到的原样字节（替换前照它比，看有没有人手改过）。
    raw: Vec<u8>,
}

/// 字里可能是密钥：`Debug` 不印字。
impl fmt::Debug for Text {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Text")
            .field("bytes", &self.raw.len())
            .field("bom", &self.bom)
            .finish_non_exhaustive()
    }
}

/// 读不成。
#[derive(Debug)]
pub enum ReadError {
    /// 读不了：没有权限、是个目录……系统的原话。
    Unreadable(io::Error),
    /// 超过 1 MiB。
    TooBig,
    /// 不是 UTF-8。
    NotUtf8,
}

impl fmt::Display for ReadError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            ReadError::Unreadable(error) => write!(f, "{error}"),
            ReadError::TooBig => write!(f, "over {LIMIT} bytes"),
            ReadError::NotUtf8 => write!(f, "not UTF-8"),
        }
    }
}

impl std::error::Error for ReadError {}

/// 读 `path`。没有这个文件的是 `None`。
///
/// # Errors
///
/// 读不了、太大、不是 UTF-8。
pub fn read(path: &Path) -> Result<Option<Text>, ReadError> {
    let file = match File::open(path) {
        Ok(file) => file,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(None),
        Err(error) => return Err(ReadError::Unreadable(error)),
    };
    let mut raw = Vec::new();
    file.take(LIMIT + 1)
        .read_to_end(&mut raw)
        .map_err(ReadError::Unreadable)?;
    if raw.len() as u64 > LIMIT {
        return Err(ReadError::TooBig);
    }
    let text = std::str::from_utf8(&raw).map_err(|_| ReadError::NotUtf8)?;
    let stripped = text.strip_prefix(BOM);
    Ok(Some(Text {
        text: stripped.unwrap_or(text).to_owned(),
        bom: stripped.is_some(),
        raw,
    }))
}

/// 写成的文件是什么权限。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Mode {
    /// 带上原文件的权限位，新文件只给自己读写（配置文件；2026-11-28 帮手八十四改，原来照系统默认）。临时文件建的时候就照原来的，写完以前不比原来的宽。
    Keep,
    /// 一律 0600，临时文件建的时候就是（密钥文件）：写一次就把手改松了的权限收回来。
    Private,
}

/// 写不成。什么都没变。
#[derive(Debug)]
pub enum WriteError {
    /// 替换之前再读一次，和上一次读到的不一样：这一瞬间有人手改了。
    Changed,
    /// 顺着链接找不到本体（绕圈、太深），写不进、同步不了、改不了名：系统的原话。
    Io(io::Error),
}

impl fmt::Display for WriteError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            WriteError::Changed => write!(f, "changed while writing"),
            WriteError::Io(error) => write!(f, "{error}"),
        }
    }
}

impl std::error::Error for WriteError {}

impl From<io::Error> for WriteError {
    fn from(error: io::Error) -> WriteError {
        WriteError::Io(error)
    }
}

/// 把 `path` 整份写成 `text`（原来开头有 BOM 的照 `bom` 加回）。`read` 是调的一方上一次读到的那一份，那时还没有文件的是空的：
/// 替换之前本体和它对不上，放弃。没有的目录建上。
///
/// # Errors
///
/// 这一瞬间有人手改了（[`WriteError::Changed`]）；链接绕圈、太深；写不进、同步不了、改不了名。
pub fn write(path: &Path, text: &str, read: Option<&Text>, mode: Mode) -> Result<(), WriteError> {
    write_with(path, text, read, mode, &mut |_| Ok(()))
}

/// 同 [`write`]；改名之前先叫一声 `before_rename`（交给它临时文件在哪）：测试照它在那一瞬间手改文件、装作崩了。
pub(crate) fn write_with(
    path: &Path,
    text: &str,
    read: Option<&Text>,
    mode: Mode,
    before_rename: &mut dyn FnMut(&Path) -> io::Result<()>,
) -> Result<(), WriteError> {
    let target = real(path)?;
    let (Some(dir), Some(name)) = (target.parent(), target.file_name()) else {
        return Err(WriteError::Io(io::Error::new(
            io::ErrorKind::InvalidInput,
            format!("{} is not a file in a directory", target.display()),
        )));
    };
    crate::private::dirs(dir)?;
    let bits = match mode {
        Mode::Private => Some(0o600),
        Mode::Keep => {
            use std::os::unix::fs::PermissionsExt;
            // 还没有的（新建的配置文件）只给自己读写（2026-11-28 帮手八十四，丙 1）；已经有的照原样。
            Some(fs::metadata(&target).map_or(crate::private::FILE, |meta| {
                meta.permissions().mode() & 0o777
            }))
        }
    };
    let (temp, mut file) = create_temp(dir, &name.to_string_lossy(), bits)?;
    let written = (|| -> Result<(), WriteError> {
        if read.is_some_and(|read| read.bom) {
            file.write_all(BOM.as_bytes())?;
        }
        file.write_all(text.as_bytes())?;
        file.sync_data()?;
        // 建的时候的权限位要扣掉 umask：原来的照原样补上。
        if mode == Mode::Keep
            && let Ok(meta) = fs::metadata(&target)
        {
            file.set_permissions(meta.permissions())?;
        }
        drop(file);
        before_rename(&temp)?;
        let now = match fs::read(&target) {
            Ok(bytes) => Some(bytes),
            Err(error) if error.kind() == io::ErrorKind::NotFound => None,
            Err(error) => return Err(error.into()),
        };
        if now.as_deref() != read.map(|read| read.raw.as_slice()) {
            return Err(WriteError::Changed);
        }
        Ok(fs::rename(&temp, &target)?)
    })();
    if written.is_err() {
        // 删不掉的临时文件留着也不碍事：名字认得出，下次写的时候另起一个。
        let _ = fs::remove_file(&temp);
    }
    written?;
    File::open(dir)?.sync_all()?;
    Ok(())
}

/// 照 `edit` 改 `path` 那一份：读、交给它字（没有文件的是空的字），它交回 `None` 的不用写，交回改好的字的照 [`write`] 写。
/// 替换前发现有人手改了，在新的字上重来，最多三次。交回写了没有。
///
/// # Errors
///
/// 读不了（[`Failed::Read`]）、`edit` 不收（[`Failed::Edit`]）、写不进（[`Failed::Write`]）、一直有人在手改（[`Failed::Conflict`]）。
pub fn update<E>(
    path: &Path,
    mode: Mode,
    edit: &mut dyn FnMut(&str) -> Result<Option<String>, E>,
) -> Result<bool, Failed<E>> {
    for _ in 0..TRIES {
        let read = read(path).map_err(Failed::Read)?;
        let text = read.as_ref().map_or("", |read| read.text.as_str());
        let Some(edited) = edit(text).map_err(Failed::Edit)? else {
            return Ok(false);
        };
        match write(path, &edited, read.as_ref(), mode) {
            Ok(()) => return Ok(true),
            Err(WriteError::Changed) => continue,
            Err(WriteError::Io(error)) => return Err(Failed::Write(error)),
        }
    }
    Err(Failed::Conflict)
}

/// [`update`] 没写成。
#[derive(Debug)]
pub enum Failed<E> {
    Read(ReadError),
    Edit(E),
    Write(io::Error),
    Conflict,
}

impl<E: fmt::Display> fmt::Display for Failed<E> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Failed::Read(error) => write!(f, "{error}"),
            Failed::Edit(error) => write!(f, "{error}"),
            Failed::Write(error) => write!(f, "{error}"),
            Failed::Conflict => write!(f, "the file kept changing while saving"),
        }
    }
}

/// 在 `dir` 里新建临时文件（只许新建，`bits` 给了的建的时候就是这个权限）：撞了名字的换下一个计数。
fn create_temp(dir: &Path, name: &str, bits: Option<u32>) -> io::Result<(PathBuf, File)> {
    use std::os::unix::fs::OpenOptionsExt;
    static COUNT: AtomicUsize = AtomicUsize::new(0);
    loop {
        let n = COUNT.fetch_add(1, Ordering::Relaxed);
        let temp = dir.join(format!(".{name}.{}-{n}.tmp", std::process::id()));
        let mut options = OpenOptions::new();
        options.write(true).create_new(true);
        if let Some(bits) = bits {
            options.mode(bits);
        }
        match options.open(&temp) {
            Ok(file) => return Ok((temp, file)),
            Err(error) if error.kind() == io::ErrorKind::AlreadyExists => continue,
            Err(error) => return Err(error),
        }
    }
}

/// 顺着链接找到本体：相对的照链接所在的目录接，最多 40 层，绕圈的报错。本体还没有的，就是它该在的地方。
fn real(path: &Path) -> io::Result<PathBuf> {
    let mut at = path.to_path_buf();
    let mut seen = BTreeSet::new();
    for _ in 0..LINKS {
        let meta = match fs::symlink_metadata(&at) {
            Ok(meta) => meta,
            Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(at),
            Err(error) => return Err(error),
        };
        if !meta.file_type().is_symlink() {
            return Ok(at);
        }
        if !seen.insert(at.clone()) {
            break;
        }
        let pointed = fs::read_link(&at)?;
        at = match at.parent() {
            Some(parent) if pointed.is_relative() => parent.join(pointed),
            _ => pointed,
        };
    }
    Err(io::Error::other(format!(
        "{} links round in a circle or more than {LINKS} deep",
        path.display()
    )))
}

#[cfg(test)]
mod tests;
