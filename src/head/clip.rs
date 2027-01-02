//! 读剪贴板，认拖进终端的文件（[`files`]）；全屏界面和 shell 集成都用。属于 head 层。
//!
//! 终端自己的粘贴送不来图，所以由 `wl-paste`、`xclip` 去读；只有 `xsel` 的只读得到字。图直接写进核心存图的地方的一个临时文件，再大也不经过这里的内存，
//! 核心算完名字改个名就留下（见 [`Keeper::keep`]）；字从管道里来，不碰硬盘，磁盘满了、只读的也贴得了。整件事在一个短命的线程里做，屏幕、按键都不等。

mod files;

use std::ffi::CString;
use std::fs::File;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use super::env;
use crate::base::split::apart;
use crate::base::{ev, fmt, sys};
use crate::core::acp::Picture;
use crate::core::{Core, Keeper, SessionId, script};

pub use files::{quoted, word};

/// [`start`] 的 `how`：图留不下来的也交回它是哪个文件：超出限制的只交回这个，存不进去的连同 `Lost`。
pub const NAME: u8 = 1;
/// 只要路径，图也是：交回的是字，照 shell 的写法（[`word`]）。
pub const PATHS: u8 = 2;

/// 读来的一样东西。
pub enum Clip {
    /// 字；复制的、拖进来的一个文件（不是图）的路径，有空白的加了引号，和它是核心的 `FILE` 还是 `FOLDER`；不在了的、名字里有控制字符的是 `WORDS`。
    Text(String),
    File(String, u8),
    /// 下面四样和 [`Picture`] 里的一样；`Nothing` 也是没有认得的内容。
    Image(String),
    Big(u32, u32),
    Nothing,
    Lost,
    /// 字超出限制；读它的程序一个都没有；等到时候了还没读完。
    Long,
    Missing,
    Late,
}

impl From<Picture> for Clip {
    #[cold]
    fn from(p: Picture) -> Clip {
        match p {
            Picture::Kept(s) => Clip::Image(s),
            Picture::Big(mb, side) => Clip::Big(mb, side),
            Picture::Unknown => Clip::Nothing,
            Picture::Lost => Clip::Lost,
        }
    }
}

/// 正在读的，或者读好了还没取走的；线程放掉了它的那一份，就是读好了。还没读好就丢掉的（不要了，或者要退出了），结束那几个进程，删掉临时文件。
#[derive(Default)]
pub struct Reading(Arc<Mutex<State>>);

#[derive(Default)]
struct State {
    sh: Option<sys::Child>,
    /// 图写到哪个临时文件；空着的是不要读了，或者已经删掉、改了名。读的是字的话没有这个文件。
    tmp: PathBuf,
    got: Vec<Clip>,
    /// 这以前的图编到了第几号。
    last: u64,
}

fn lock(s: &Mutex<State>) -> MutexGuard<'_, State> {
    s.lock().unwrap_or_else(PoisonError::into_inner)
}

impl Reading {
    /// 不读了：结束那几个进程。交回还留着的临时文件；读的那个线程还在的话，它自己也会删。
    #[cold]
    #[inline(never)]
    fn stop(&self) -> PathBuf {
        let mut s = lock(&self.0);
        s.sh = None;
        core::mem::take(&mut s.tmp)
    }
}

impl Drop for Reading {
    #[cold]
    fn drop(&mut self) {
        let tmp = self.stop();
        if !tmp.as_os_str().is_empty() {
            let _ = std::fs::remove_file(tmp);
        }
    }
}

/// 读剪贴板的脚本，由 [`sys::SH`] 运行。
/// 参数是图写到哪个文件、图至多写多少字节、字至多多少字节。复制的文件排在最前面（文件管理器给的图片往往只有路径），图在字前面。标准输出是一根管道，
/// 头一个字节说后面是什么：`t` 是字；`i` 是图，在那个文件里，没有写全的（磁盘满了）再跟一个 `0`；换行是一个程序都没有；什么都没有写就关上了，是没有认得的。
/// 标准输入是读写都行的空设备（见 [`script`]），别的输出都往那里扔。
#[cfg(not(target_os = "macos"))]
const CLIPBOARD: &str = r#"exec 3>&1 >&0 2>&0
umask 077
if [ "$WAYLAND_DISPLAY$WAYLAND_SOCKET" ] && command -v wl-paste; then
all() { wl-paste -l; }
get() { wl-paste -n -t "$1"; }
elif command -v xclip; then
all() { get TARGETS; }
get() { xclip -o -selection clipboard -t "$1"; }
elif command -v xsel; then
all() { echo STRING; }
get() { xsel -b -o; }
else
echo >&3
exit
fi
has="
$(all)
"
for t in text/uri-list image/png image/jpeg image/webp image/gif 'text/plain;charset=utf-8' UTF8_STRING text/plain STRING; do
case $has in *"
$t
"*) ;; *) continue;; esac
case $t in
text/uri-list)
got="
$(get $t | head -c "$3")"
case $got in *"
file://"*) printf 't%s' "${got#?}" >&3
exit;; esac;;
image/*)
printf i >&3
[ -d "${1%/*}" ] || mkdir -p "${1%/*}"
get $t | head -c "$2" >"$1" || printf 0 >&3
exit;;
*)
printf t >&3
get "$t" | head -c "$3" >&3
exit;;
esac
done"#;
/// macOS 的：问有哪几种、取图用 `osascript`，图是一串大写的十六进制，写在 `«data PNGf…»` 里；字用 `pbpaste`，它照区域设置写。复制的是文件的，另外附着一张图标，
/// 不当图；系统只肯说头一个文件的路径。
#[cfg(target_os = "macos")]
const CLIPBOARD: &str = r#"exec 3>&1 >&0 2>&0
umask 077
ask() { osascript -e "$1"; }
case $(ask 'clipboard info') in
*furl*)
printf 'tfile://%s' "$(ask 'POSIX path of (the clipboard as «class furl»)' | sed 's/%/%25/g')" >&3;;
*PNGf*|*picture*)
printf i >&3
[ -d "${1%/*}" ] || mkdir -p "${1%/*}"
ask 'the clipboard as «class PNGf»' | LC_ALL=C tr -cd 0-9A-F | xxd -r -p | head -c "$2" >"$1" || printf 0 >&3;;
?*)
printf t >&3
LC_ALL=en_US.UTF-8 pbpaste | head -c "$3" >&3;;
esac"#;

const SCRIPT: &str = apart!("cold", CLIPBOARD);

/// 开始读剪贴板，正在读的放进 `slot`，前一次还没读好的不要了；读好了叫一声事件循环（[`ev::LANDED`]），用 [`done`] 取。`ms` 毫秒还没有读完的不等了，字至多
/// `text` 个字节。贴到会话 `s` 里，没有的是还没有打开；`held` 是还没有说出去的几张图（`Said::images`），编号接在它们和会话里的后面。
/// `said` 不空的不读剪贴板，看它是不是拖进来的几个文件（见 [`files::dropped`]）：不是的一样都不交回。文件怎样交回看 `how`（[`NAME`]、[`PATHS`]）。
#[cold]
#[inline(never)]
pub fn start(slot: &mut Option<Reading>, core: &Core, s: Option<SessionId>, (ms, text): (u32, u64), held: &str, said: String, how: u8) {
    // 它的临时文件由它自己的线程删，这里不等硬盘。
    if let Some(old) = slot {
        old.stop();
    }
    let to = slot.insert(Reading::default()).0.clone();
    let (keeper, hide, held) = (core.keeper(s), core.hidden(), String::from(held));
    lock(&to).tmp = keeper.temp();
    sys::aside(64 << 10, #[cold] move || {
        let tmp = lock(&to).tmp.clone();
        let on = || Arc::strong_count(&to) > 1;
        let into = Into { keeper: &keeper, how, on: &on };
        let got = if said.is_empty() { read(&to, &tmp, &into, &hide, ms, text) } else { files::dropped(&said, &into) };
        let last = if got.iter().any(#[cold] |c| matches!(c, Clip::Image(_))) { keeper.last(&held) } else { 0 };
        *lock(&to) = State { got, last, ..State::default() };
        drop(to);
        ev::poke();
    });
}

/// 读好了的，照先后，剪贴板的至少一样；和这以前的图编到了第几号，没有图的不算它。
#[cold]
#[inline(never)]
pub fn done(slot: &mut Option<Reading>) -> Option<(Vec<Clip>, u64)> {
    let done = slot.take_if(|c| Arc::strong_count(&c.0) == 1)?;
    let mut s = lock(&done.0);
    Some((core::mem::take(&mut s.got), s.last))
}

/// 读到的文件怎样收：图由 `keeper` 存，`how` 见 [`start`]，`on` 说不用了的就停下。
struct Into<'a> {
    keeper: &'a Keeper,
    how: u8,
    on: &'a dyn Fn() -> bool,
}

/// 读一次，图先写进 `tmp`。至少交回一样。
#[cold]
#[inline(never)]
fn read(to: &Arc<Mutex<State>>, tmp: &Path, into: &Into, hide: &str, ms: u32, text: u64) -> Vec<Clip> {
    let [mut image, mut words] = [const { String::new() }; 2];
    fmt::num(into.keeper.limit() + 1, &mut image);
    fmt::num(text + 1, &mut words);
    let [code, at, image, words] = [SCRIPT.as_bytes(), tmp.as_os_str().as_encoded_bytes(), image.as_bytes(), words.as_bytes()].map(#[cold] |s| CString::new(s).unwrap_or_default());
    let args = [c"-c", &code, c"sh", &at, &image, &words];
    let mut s = lock(to);
    // 这以前就不要了的（按下以后马上退出），什么都不起；以后的由丢掉它的人结束。
    if s.tmp.as_os_str().is_empty() {
        return vec![Clip::Lost];
    }
    #[cfg(not(test))]
    let set = [];
    // 测试里不碰这台电脑真的剪贴板：程序都从数据目录的 `bin` 里找。
    #[cfg(test)]
    let set = [&*CString::new(format!("PATH={}/bin", tmp.ancestors().nth(2).unwrap().display())).unwrap(), c"WAYLAND_DISPLAY=none", c"DISPLAY="];
    let Ok((sh, pipe)) = script(hide, &args, &set) else { return vec![Clip::Missing] };
    s.sh = Some(sh);
    drop(s);
    let (mut got, mut b, until) = (Vec::new(), [0; 4096], fmt::mono_ms() + ms as u64);
    // 剪贴板里的东西要向复制它的那个程序要，它可能不回话。
    let late = loop {
        let left = until.saturating_sub(fmt::mono_ms());
        if left == 0 || sys::ready(sys::raw(&pipe), false, left as i32) <= 0 {
            break true;
        }
        let n = sys::read(sys::raw(&pipe), &mut b);
        if n <= 0 {
            break false;
        }
        got.extend_from_slice(&b[..n as usize]);
    };
    let sh = lock(to).sh.take();
    if late {
        // 整组结束，等它们都没了：不然刚要写的那个文件会在删掉以后才建出来。
        drop(sh);
        while sys::ready(sys::raw(&pipe), false, 1000) > 0 && sys::read(sys::raw(&pipe), &mut b) > 0 {}
    } else if let Some(mut sh) = sh {
        sh.wait(0);
    }
    // 就地去掉头一个字节，不另抄一份：字可能有好几 MB。
    let kind = if got.is_empty() { None } else { Some(got.remove(0)) };
    let all = match (late, kind) {
        (true, _) => vec![Clip::Late],
        (_, None) => vec![Clip::Nothing],
        (_, Some(b't')) => files::sort(got, text, into),
        (_, Some(b'i')) => vec![match File::open(tmp) {
            Ok(mut file) if got.is_empty() => into.keeper.keep(&mut file, tmp, true, into.on).into(),
            _ => Clip::Lost,
        }],
        _ => vec![Clip::Missing],
    };
    // 留下的图已经改了名。
    if late || kind == Some(b'i') {
        let _ = std::fs::remove_file(tmp);
    }
    all
}

#[cfg(test)]
#[path = "clip_tests.rs"]
mod tests;
