//! 主题：把角色换成 SGR 参数。每种角色的颜色是配置项（opt.rs）；没有写的照终端自己的颜色算，或者用内置的深色、浅色，终端显示不了的换成它有的。
//! 读完配置、终端答了它的颜色时各算一次（[`wear`]），画的时候不用再管。属于 head 层。

use core::sync::atomic::AtomicU32;

use super::opt::{self, Opt, TABLE};
use super::style::{BOLD, Bg, ITALIC, REVERSE, Role, STRIKE, Sty, UNDER};
use crate::base::opt::{self as table, Kind, NO_COLOR};
use crate::head::env;
use crate::base::{disk, fmt, fsx, split::{apart, boot, section}};

/// 每种角色用哪一项，照 `Role` 的先后。
const FG: [Opt; 27] = [
    opt::TEXT, opt::DIM, opt::FAINT, opt::ACCENT, opt::HEADING, opt::CODE, opt::LINK, opt::QUOTE, opt::THOUGHT, opt::ERROR, opt::USER_BAR,
    opt::BORDER, opt::MODEL, opt::PROMPT, opt::CHIP, opt::TABLE_HEAD, opt::STRONG, opt::EMPHASIS, opt::GOOD, opt::PICKED_TEXT, opt::WARN,
    opt::HOVER, opt::THOUGHT_HOVER,
    opt::CODE_NUMBER, opt::CODE_TYPE, opt::CODE_PROPERTY, opt::CODE_OPERATOR,
];
/// 每种底色用哪一项，照 `Bg` 的先后（`Bg::None` 不算）。
const BG: [Opt; 3] = [opt::SHADE, opt::PICKED, opt::CHIP_GROUND];

/// 颜色的值里有这一位的，低 8 位是终端自己的第几种颜色，不是 RGB。
pub const NTH: u32 = 1 << 29;

/// 真彩色有多少种颜色。
pub const FULL: u32 = 1 << 24;

/// 不知道终端的颜色、它只显示得了 16 种时，每种颜色（照表里的先后）用它自己的第几种；`none` 是不设，`-` 是照旧（跟着别的，或者本来就不设）。
/// 前一份给深色的底，后一份给浅色的，照旧版的 `TERMINAL`、`TERMINAL_LIGHT`。不把默认的颜色换成最近的：16 种里最近的多半是同一种灰，
/// 出错、完成、注意就分不出来了。选中的那一条不设底色，就用反色：它跟着强调色的话是 4 号蓝，黑字压在上面看不清。
const OWN: [&str; 2] = [
    apart!("boot", "- 8 8 7 4 - 5 12 - 4 none - 6 14 1 2 3 - - - - 5 237 0 none 236 3 6 6 14"),
    apart!("boot", "- 8 8 0 4 - 5 4 - 4 none - 6 none 1 2 3 - - - - 5 253 15 none 254 3 6 6 6"),
];

/// 终端的八种颜色：底色、它的 1 到 6 号、字色。
type Eight = [u32; 8];

/// 没有终端的颜色可以照的时候用的：Tokyo Night 的深色、浅色。
#[section(".rodata.boot")]
static BUILT_IN: [Eight; 2] = [
    [0x1a1b26, 0xf7768e, 0x9ece6a, 0xe0af68, 0x7aa2f7, 0xbb9af7, 0x7dcfff, 0xc0caf5],
    [0xe1e2e7, 0xf52a65, 0x587539, 0x8c6c3e, 0x2e7de9, 0x9854f1, 0x007197, 0x343b58],
];

/// 每种颜色（照表里的先后）怎么从终端的八种算：十六进制的两位是从第几种往第几种走，后面是走六十四分之几、和底色的对比度至少几倍（乘 10，底色不看）。
/// 走 0 步的不算，照默认的：跟着别的，或者不设。默认的那一套是旧版照 Tokyo Night 挑的，这里的数照着它配：在它上面算出来几乎一样。
///
/// [`light`] 在深色的底上算得偏高，写 49 的实际是 4.5 上下。次要的字留在 45：它要和正文分得出主次，Catppuccin Latte 上写成 49 就从 5.3 变成 5.9，正文才
/// 7.1。输入框里「粘贴」小块的字写 62：它压在小块自己的底上，那个底离它比终端的底近。
#[section(".rodata.boot")]
static MADE: [[u8; 3]; 30] = [
    [0, 0, 0], [0x07, 42, 45], [0x07, 27, 30], [0x07, 54, 49], [0x04, 64, 49], [0, 0, 0], [0x06, 64, 49], [0x04, 54, 40], [0, 0, 0], [0x13, 38, 49],
    [0x07, 54, 49], [0, 0, 0], [0x06, 46, 40], [0x06, 56, 49], [0x01, 64, 49], [0x02, 64, 40], [0x03, 64, 40], [0, 0, 0], [0, 0, 0], [0, 0, 0],
    [0, 0, 0], [0x05, 64, 62], [0x05, 13, 0], [0x00, 64, 0], [0, 0, 0], [0x07, 6, 0], [0x13, 32, 49], [0x06, 64, 49], [0x26, 32, 49], [0x67, 24, 49],
];

/// 终端答的八种颜色，答了的带着 [`FULL`] 那一位：头一份是现在用着的，后一份是正在答的这一轮。
static SEEN: [[AtomicU32; 8]; 2] = [const { [const { AtomicU32::new(0) }; 8] }; 2];
/// 终端答过没有：0 还没有，1 答完了、没有说自己的颜色，2 说了。
static TOLD: AtomicU32 = AtomicU32::new(0);
/// 1 是这一轮答完了，还没有办；2 是上一轮只答了别的、没有说底色。
static DONE: AtomicU32 = AtomicU32::new(0);
/// 显示得了几种颜色；写在配置里的是哪几种颜色，一种一位；接在提示符下面画的是 1。
static DEPTH: AtomicU32 = AtomicU32::new(0);
static WRITTEN: AtomicU32 = AtomicU32::new(0);
static INLINE: AtomicU32 = AtomicU32::new(0);
/// 整个界面铺的底色、上面没有颜色的字用的颜色。存的是和 [`NO_COLOR`] 异或过的，不铺的是 0：不占要从文件里读出来的一段。
static GROUND: [AtomicU32; 2] = [const { AtomicU32::new(0) }; 2];

/// 终端显示得了几种颜色，0 是不上色。先后、认哪些照旧版的 `theme/depth.rs`。
#[boot]
fn depth(var: &dyn Fn(&str) -> String) -> u32 {
    let among = |names: &str, name: &str| table::index(names, b' ', name.trim());
    if !var(apart!("boot", "NO_COLOR")).is_empty() {
        return 0;
    }
    let (told, term) = (var(apart!("boot", own!("COLOR"))), var(apart!("boot", "TERM")));
    if !told.is_empty() {
        return among(apart!("boot", "none 16 truecolor 24bit "), &told).map_or(256, |i| match i {
            0 => 0,
            1 => 16,
            _ => FULL,
        });
    }
    if among(apart!("boot", "truecolor 24bit "), &var(apart!("boot", "COLORTERM"))).is_some() {
        return FULL;
    }
    if term.is_empty() || term == "dumb" {
        return 0;
    }
    if has(&term, apart!("boot", "kitty wezterm alacritty ghostty foot"))
        || among(apart!("boot", "iTerm.app WezTerm ghostty vscode "), &var(apart!("boot", "TERM_PROGRAM"))).is_some()
    {
        return FULL;
    }
    if has(&term, apart!("boot", "256color")) { 256 } else { 16 }
}

/// 是不是在 tmux、GNU screen 里；该不该问 1 到 6 号颜色。
///
/// tmux 3.6 把这几句转问外面的终端，那边的回答断成两截到时，它把后一截当成人打的字交进来（3.7 修好了）。隔着 `ssh` 看不出版本的也当它有这个毛病。
/// 底色和字色是它自己答的，照问。
#[boot]
pub fn mux(var: &dyn Fn(&str) -> String) -> (bool, bool) {
    let (term, own) = (var(apart!("boot.again", "TERM")), var(apart!("boot.again", "TERM_PROGRAM")) == apart!("boot.again", "tmux"));
    let version = if own { var(apart!("boot.again", "TERM_PROGRAM_VERSION")) } else { String::new() };
    let inside = own || term.starts_with(apart!("boot.again", "tmux")) || term.starts_with(apart!("boot.again", "screen"));
    (inside, !inside || !version.is_empty() && fmt::find(version.as_bytes(), apart!("boot.again", "3.6").as_bytes()).is_none())
}

/// `term` 里有没有 `names` 里的一个。
#[boot]
fn has(term: &str, names: &str) -> bool {
    let mut i = 0;
    loop {
        match table::nth(names, ' ', i) {
            "" => return false,
            name if fmt::find(term.as_bytes(), name.as_bytes()).is_some() => return true,
            _ => i += 1,
        }
    }
}

/// 一个环境变量，没有的是空的。
#[boot]
pub fn var(name: &str) -> String {
    std::env::var_os(name).unwrap_or_default().to_string_lossy().into_owned()
}

/// 表里是颜色的几项，各在第几项。
fn colours() -> impl Iterator<Item = (usize, usize)> {
    (0..TABLE.spec.len()).filter(|&i| matches!(TABLE.spec[i].0, Kind::Color)).enumerate()
}

/// 读完配置以后。`line` 是每一项写在配置的第几行，0 是没有写。
#[boot]
pub fn settle(line: &[u32]) {
    // 测试不看是在哪种终端里跑的，也不看上一次记下的颜色。
    if !cfg!(test) {
        if let Some(text) = record().and_then(|path| std::fs::read_to_string(path).ok()) {
            recall(&text);
        }
        fit(depth(&var), line);
    }
}

#[boot]
pub fn fit(depth: u32, line: &[u32]) {
    table::store(&DEPTH, depth);
    table::store(&WRITTEN, colours().fold(0, |all, (n, i)| all | ((line[i] != 0) as u32) << n));
    dress();
}

/// 接在提示符下面画的：不铺底色，也不照别的明暗换，前后都是终端自己的字。读配置以前叫。
#[cold]
pub fn inline() {
    table::store(&INLINE, 1);
}

/// 照配置里的明暗、铺不铺底色换（见 [`wear`]）。
#[boot]
pub fn dress() {
    wear(opt::THEME.get(), opt::FILL.get());
}

/// 没有写在配置里的颜色，换成现在该用的一套。先定深色还是浅色（`mode` 见 [`opt::THEME`]）：跟随终端的照它的底色，不知道的当深色。
/// - 和终端的底一样，或者跟随终端、还不知道它的颜色：知道颜色的照它的八种算（256 色的再取最近的一种：很多配色的 8 号几乎就是底色，当次要的字
///   看不清），不知道的、只有 16 种的用它自己的那几种（[`OWN`]），底和平常的字都用终端自己的；
/// - 和终端的底相反，或者它不说：内置的一套，铺上它的底色。`fill` 是 0 的不铺，用终端自己的那几种。
///
/// `fill` 是 2 的一直铺：和终端的底一样的，颜色照旧照它的算，铺的是它自己的底色。铺的都不正好是终端的底色，差一点点：正好一样的，kitty 这样的终端当成没有铺，照样透明。
///
/// 写在配置里的，终端显示不了才换成最近的。
#[boot]
pub fn wear(mode: u32, fill: u32) {
    let (depth, told, inline) = (table::load(&DEPTH), table::load(&TOLD), table::load(&INLINE) != 0);
    let mode = if inline { 0 } else { mode };
    let seen = SEEN[0].each_ref().map(|c| table::load(c) % FULL);
    // 终端的底是不是浅色的。
    let is = (told == 2).then(|| bright(&seen));
    let day = if mode == 0 { is == Some(true) } else { mode == 2 };
    let same = is == Some(day);
    let paint = fill != 0 && !inline && depth != 0 && (fill == 2 || !same && (mode != 0 || told != 0 && depth == FULL));
    let alien = paint && !same;
    let eight = if alien { BUILT_IN[day as usize] } else { seen };
    let own = (!paint && !same || depth == 16).then_some(OWN[day as usize]);
    for (n, i) in colours() {
        let (now, usual) = (&TABLE.now[i], TABLE.spec[i].1);
        let c = match own.map(|all| table::nth(all, ' ', n)) {
            _ if table::load(&WRITTEN) >> n & 1 != 0 => table::load(now),
            Some("-") => usual,
            // 底色用的是 256 种里的灰，只有 16 种的用最近的一种。
            Some(c) => fmt::parse_u64(c).map_or(NO_COLOR, |c| NTH | if c < 16 || depth != 16 { c as u32 } else { 8 - day as u32 }),
            None if alien && !day => usual,
            None => made(MADE[n], &eight).unwrap_or(usual),
        };
        table::store(now, nearest(c, depth));
    }
    // 16 种里离浅底上的字色最近的是亮蓝：字用黑的，深底上用白的。
    let text = if depth == 16 { NTH | if day { 0 } else { 7 } } else { eight[7] };
    let base = match (nearest(eight[0], depth), depth) {
        (c, _) if fill != 2 => c,
        (c, FULL) => c ^ 1,
        // 终端的底多半离 8 号最近，次要的字用的也是 8 号，会看不见。
        (_, 16) => NTH | if day { 15 } else { 0 },
        _ => NTH | beside(eight[0], day),
    };
    for (ground, c) in GROUND.iter().zip([base, nearest(text, depth)]) {
        table::store(ground, if paint { c ^ NO_COLOR } else { 0 });
    }
}

/// 只显示得了 `depth` 种颜色的终端里，最近的一种。
#[boot]
fn nearest(c: u32, depth: u32) -> u32 {
    match depth {
        0 => NO_COLOR,
        // 不是一种 RGB 的：不设、跟着别的、已经是终端自己的。
        _ if c >= FULL || depth == FULL => c,
        16 => NTH | near16(c),
        _ => NTH | near256(c),
    }
}

/// 照 [`MADE`] 的一行算出来的颜色。不够清楚的，每次往黑（深色的底往白）走十六分之一：步子大了会走过头，次要的字和正文分不出来。要的对比度不超过字色自己的五分之四，不然 Solarized 这样
/// 柔和的配色会推成黑白。
#[boot]
fn made([way, part, least]: [u8; 3], v: &Eight) -> Option<u32> {
    if part == 0 {
        return None;
    }
    let mut c = mix(v[way as usize >> 4], v[way as usize & 7], part as u32);
    let least = (least as u32 * 10).min(contrast(v[7], v[0]) * 8 / 10);
    let end = if bright(v) { 0 } else { 0xffffff };
    for _ in 0..32 {
        if contrast(c, v[0]) >= least {
            break;
        }
        c = mix(c, end, 4);
    }
    Some(c)
}

/// 从 `a` 往 `b` 走六十四分之 `part`。
#[boot]
fn mix(a: u32, b: u32, part: u32) -> u32 {
    (0..3).map(|k| 8 * k).fold(0, |c, k| c | ((a >> k & 255) * (64 - part) + (b >> k & 255) * part + 32) / 64 << k)
}

/// 有多亮，0 到 65025。照 WCAG 的式子，只是 2.4 次方用平方代替：全用整数算。
#[boot]
fn light(c: u32) -> u32 {
    let [r, g, b] = [16, 8, 0].map(|k| (c >> k & 255).pow(2));
    (r * 54 + g * 183 + b * 19) >> 8
}

/// 对比度，乘 100。
#[boot]
fn contrast(a: u32, b: u32) -> u32 {
    let (a, b) = (light(a), light(b));
    (a.max(b) + 3251) * 100 / (a.min(b) + 3251)
}

/// 是不是浅色的底。
#[boot]
fn bright(v: &Eight) -> bool {
    light(v[0]) > light(v[7])
}

/// 上一次问来的记在哪里：八种颜色一行一种，不说自己颜色的终端是一行 `none`。
#[boot]
fn record() -> Option<std::path::PathBuf> {
    env::state_dir().map(|dir| dir.join(apart!("boot", "colors")))
}

/// 照上一次问来的画第一帧，回答到了再换：换过配色的只闪那一下。读不懂的当没有。
#[boot]
fn recall(text: &str) {
    let (mut n, mut eight) = (0, [0; 8]);
    for line in text.lines() {
        match table::value(Kind::Color, line) {
            Ok(c) if n < 8 => eight[n] = c,
            _ => return,
        }
        n += 1;
    }
    if n == 8 || n == 1 && eight[0] == NO_COLOR {
        keep(&eight, 1 + (n == 8) as u32);
    }
}

#[boot]
fn keep(eight: &Eight, told: u32) {
    (0..8).for_each(|i| table::store(&SEEN[0][i], eight[i]));
    table::store(&TOLD, told);
}

/// 又问了终端一遍：从头听起。
#[boot]
pub fn listen() {
    SEEN[1].iter().for_each(|c| table::store(c, 0));
}

/// 终端答的一句，`said` 是 `ESC ]` 和结尾中间的：`4;1;rgb:f7f7/7676/8e8e`、`11;rgb:1a/1b/26`。不是问的那几种、读不懂的不理会。
#[boot]
#[inline(never)]
pub fn hear(said: &[u8]) {
    let which = match *said {
        [b'1', b'1', b';', ..] => 0,
        [b'1', b'0', b';', ..] => 7,
        [b'4', b';', n @ b'1'..=b'6', b';', ..] => (n - b'0') as usize,
        _ => return,
    };
    let Some(at) = fmt::find(said, b":") else { return };
    // 三格，一格一位到四位十六进制，照位数折成 255 份；后面还有一格的（`rgba:`）是透明度，不看。
    let (mut c, mut n, mut v, mut long) = (0, 0, 0, 0);
    for &b in said[at + 1..].iter().chain(b"/") {
        match (b as char).to_digit(16) {
            Some(x) if long < 4 => (v, long) = (v << 4 | x, long + 1),
            None if b == b'/' && long > 0 => {
                let most = (1 << (4 * long)) - 1;
                if n < 3 {
                    (c, n) = (c << 8 | (v * 255 + most / 2) / most, n + 1);
                }
                (v, long) = (0, 0);
            }
            _ => return,
        }
    }
    if n == 3 {
        table::store(&SEEN[1][which], FULL | c);
    }
}

/// 这一轮答完了。
#[boot]
pub fn heard() {
    table::store(&DONE, table::load(&DONE) | 1);
}

/// 有没有答完了、还没有办的一轮。有的交回真，接着叫 [`change`]。
pub fn answered() -> bool {
    table::load(&DONE) & 1 != 0
}

/// 终端答完了一轮：和现在用着的不一样就换，记下来（`write` 是假的不记）。交回换没换，还有终端说没说自己的颜色：2 是说了，1 是没有，
/// 0 是只说了别的、没有说底色，等一会儿该再问一遍（tmux 刚起来时还不知道外面那个终端的底色，就是这样答的）。
///
/// 只说了别的、在 tmux 里什么都没有说的，不铺底：头一次，原来知道颜色的照旧用着；又是这样的改用终端自己的那几种，记的也清掉，不再催着问。
#[boot]
pub fn change(write: bool) -> (u32, bool) {
    let again = table::load(&DONE) & 2 != 0;
    let mut eight = SEEN[1].each_ref().map(|c| table::load(c));
    let told = eight[0] != 0;
    let part = !told && (eight.iter().any(|&c| c != 0) || !cfg!(test) && mux(&var).0);
    table::store(&DONE, 2 * part as u32);
    if part && !again && table::load(&TOLD) == 2 {
        return (0, false);
    }
    // 底色答了、别的没有答全的，缺的用原来知道的，底色换了的用内置的。
    let was = SEEN[0].each_ref().map(|c| table::load(c));
    let other = if table::load(&TOLD) == 2 && was[0] == eight[0] % FULL { &was } else { &BUILT_IN[(light(eight[0] % FULL) > 1 << 14) as usize] };
    (0..8).for_each(|i| eight[i] = if !told { 0 } else if eight[i] == 0 { other[i] } else { eight[i] % FULL });
    let told = if part { 0 } else { 1 + told as u32 };
    let same = table::load(&TOLD) == told && (told < 2 || was == eight);
    if !same {
        keep(&eight, told);
        dress();
        if let Some(path) = record().filter(|_| write) {
            let mut text = String::new();
            for c in &eight[..if told == 2 { 8 } else { 0 }] {
                text.push('#');
                (0..6).rev().for_each(|k| text.push(char::from_digit(c >> (4 * k) & 15, 16).unwrap_or('0')));
                text.push('\n');
            }
            if told == 1 {
                text.push_str("none\n");
            }
            // 目录还没有的，写盘线程写不进去。
            if fsx::mkdir_p(path.parent().unwrap_or(&path)).is_ok() {
                disk::replace(path, text.into_bytes(), false);
            }
        }
    }
    (if part && again { 1 } else { told }, !same)
}

/// 两种颜色差多远。
#[boot]
fn far(a: u32, b: u32) -> u32 {
    (0..3).map(|k| (a >> (8 * k) & 255).abs_diff(b >> (8 * k) & 255).pow(2)).sum()
}

/// 16 种里最近的一种。照 VGA 的那一套，Linux 的文字界面用的就是它。
#[boot]
fn near16(c: u32) -> u32 {
    let rgb = |i: u32| {
        let part = |bit: u32| (i >> bit & 1) * 170 + (i >> 3) * 85;
        let green = if i == 3 { 85 } else { part(1) };
        part(0) << 16 | green << 8 | part(2)
    };
    (0..16).min_by_key(|&i| far(c, rgb(i))).unwrap_or(7)
}

/// 256 种里最近的一种：6×6×6 的色块、24 级灰里各找一个，取更近的。算法照 tmux 的 `colour_find_rgb`。
#[boot]
fn near256(c: u32) -> u32 {
    let (mut nth, mut block, mut sum) = (0, 0, 0);
    for k in (0..3).rev() {
        let v = c >> (8 * k) & 255;
        let level = if v < 48 { 0 } else if v < 115 { 1 } else { (v - 35) / 40 };
        nth = nth * 6 + level;
        block = block << 8 | if level > 0 { 55 + 40 * level } else { 0 };
        sum += v;
    }
    let gray = ((sum / 3).saturating_sub(3) / 10).min(23);
    if far(c, (8 + 10 * gray) * 0x010101) < far(c, block) { 232 + gray } else { 16 + nth }
}

/// 256 种里离底色 `c` 最近、又不正好是它的一种：正好是灰的往字色挪一级，正好在色块里的换成灰的。
#[boot]
fn beside(c: u32, day: bool) -> u32 {
    let (n, v) = (near256(c), c & 255);
    let level = |k: u32| matches!(c >> k & 255, 0 | 95 | 135 | 175 | 215 | 255);
    if n >= 232 {
        if c == v * 0x010101 && v % 10 == 8 { if day { n - 1 } else { n + 1 } } else { n }
    } else if level(16) && level(8) && level(0) {
        232 + (((c >> 16) + (c >> 8 & 255) + v) / 3).saturating_sub(3).min(230) / 10
    } else {
        n
    }
}

/// 流光的底色：强调色。它不是 RGB 的，没有数可以算。
pub fn accent() -> Option<u32> {
    Some(opt::ACCENT.color()).filter(|&c| c < FULL)
}

fn num(n: u8, out: &mut Vec<u8>) {
    if n >= 100 {
        out.push(b'0' + n / 100);
    }
    if n >= 10 {
        out.push(b'0' + n / 10 % 10);
    }
    out.push(b'0' + n % 10);
}

/// `;38;…`、`;48;…`（`lead` 是 38 或 48）；不设颜色的不写。终端自己的头 16 种用老的写法，只认得它们的终端也行。
pub fn put(lead: u8, c: u32, out: &mut Vec<u8>) {
    let [_, r, g, b] = c.to_be_bytes();
    let (all, n) = match c {
        NO_COLOR => return,
        _ if c & NTH == 0 => ([lead, 2, r, g, b], 5),
        _ if b < 16 => ([lead - 8 + b + (b > 7) as u8 * 52, 0, 0, 0, 0], 1),
        _ => ([lead, 5, b, 0, 0], 3),
    };
    for &n in &all[..n] {
        out.push(b';');
        num(n, out);
    }
}

/// 整个界面铺的底色（`text` 是上面没有颜色的字的颜色）；不铺的是 [`NO_COLOR`]。
fn ground(text: bool) -> u32 {
    table::load(&GROUND[text as usize]) ^ NO_COLOR
}

/// 没有颜色的字画出来是不是浅的：铺了底的看那一套的字色，没有铺的看终端说的。不知道的交回假。
#[allow(dead_code)] // 只有配置程序用
pub fn pale() -> bool {
    let c = match ground(true) {
        NO_COLOR if table::load(&TOLD) == 2 => table::load(&SEEN[0][7]),
        c => c,
    };
    c < FULL && light(c) > 1 << 14
}

/// 自己写转义序列的，在里面接上铺的底色。
pub fn under(out: &mut Vec<u8>) {
    put(48, ground(false), out);
}

/// 换到铺着的底色，至多 [`LAY`] 个字节；不铺的不写。
pub fn lay(out: &mut Vec<u8>) {
    if ground(false) != NO_COLOR {
        out.extend_from_slice(b"\x1b[0");
        under(out);
        out.push(b'm');
    }
}

/// `ESC [ 0 ; 48 ; 2 ; 255 ; 255 ; 255 m`。
pub const LAY: usize = 21;

/// 换到这种样式的整条转义序列（从清零开始，不依赖前一段）。
pub fn sgr(s: Sty, out: &mut Vec<u8>) {
    out.extend_from_slice(b"\x1b[0");
    for (bit, code) in [(BOLD, b'1'), (ITALIC, b'3'), (UNDER, b'4'), (REVERSE, b'7'), (STRIKE, b'9')] {
        if s.attr & bit != 0 {
            out.extend_from_slice(&[b';', code]);
        }
    }
    let mut fg = FG[s.role as usize].color();
    let bg = if s.bg == Bg::None { NO_COLOR } else { BG[s.bg as usize - 1].color() };
    // 换成十几种以后，字和底可能落到同一种，字就看不见了。
    if fg == bg && fg & NTH != 0 {
        fg = NO_COLOR;
    }
    if s.bg == Bg::Picked && bg == NO_COLOR {
        // 选中的那一条没有底色可铺：用反色，不然看不出选了哪一条。
        out.extend_from_slice(b";7");
        fg = NO_COLOR;
    }
    // 没有颜色的，铺了底色时用那一套的，不铺的是终端自己的。
    put(38, if fg == NO_COLOR { ground(true) } else { fg }, out);
    put(48, if bg == NO_COLOR { ground(false) } else { bg }, out);
    out.push(b'm');
}

pub const DIM: Sty = Sty::of(Role::Dim);
pub const TEXT: Sty = Sty::of(Role::Text);
pub const ERROR: Sty = Sty::of(Role::Error);

#[cfg(test)]
mod tests {
    use super::*;

    const ROLES: [Role; 27] = [
        Role::Text, Role::Dim, Role::Faint, Role::Accent, Role::Heading, Role::Code, Role::Link, Role::Quote, Role::Thought, Role::Error, Role::UserBar,
        Role::Border, Role::Model, Role::Level, Role::Chip, Role::TableHead, Role::Strong, Role::Emph, Role::Good, Role::OnAccent, Role::Warn,
        Role::Hover, Role::ThoughtHover,
        Role::CodeNumber, Role::CodeType, Role::CodeProperty, Role::CodeOperator,
    ];
    const GROUNDS: [Bg; 4] = [Bg::None, Bg::Shade, Bg::Picked, Bg::Chip];

    fn seq(s: Sty) -> String {
        let mut out = Vec::new();
        sgr(s, &mut out);
        String::from_utf8(out).unwrap()
    }

    /// 没写配置的时候，每一种样式写出的字节和颜色还写死在这个文件里的时候一样（`""` 是不设）。
    #[test]
    fn every_style_writes_the_same_bytes_as_before_colours_could_be_set() {
        let fg = [
            "", "130;139;184", "86;95;137", "122;162;247", "", "125;207;255", "106;143;216", "130;139;184", "65;166;181", "247;118;142", "122;162;247",
            "130;139;184", "", "122;162;247", "187;154;247", "122;162;247", "229;160;122", "169;177;214", "158;206;106", "26;27;38", "224;175;104",
            "169;177;214", "109;179;203",
            "255;158;100", "42;195;222", "115;218;202", "137;221;255",
        ];
        let bg = ["", "41;46;66", "122;162;247", "58;52;80"];
        for (r, &role) in ROLES.iter().enumerate() {
            for (b, &ground) in GROUNDS.iter().enumerate() {
                assert_eq!((role as usize, ground as usize), (r, b));
                for attr in 0..32u8 {
                    let mut want = String::from("\x1b[0");
                    for (bit, code) in [(1, ";1"), (2, ";3"), (4, ";4"), (16, ";7"), (8, ";9")] {
                        want += if attr & bit != 0 { code } else { "" };
                    }
                    for (lead, c) in [("38", fg[r]), ("48", bg[b])] {
                        if !c.is_empty() {
                            want += &format!(";{lead};2;{c}");
                        }
                    }
                    assert_eq!(seq(Sty { bg: ground, ..Sty::of(role).with(attr) }), want + "m");
                }
            }
        }
    }

    /// 每一项改了，用它的那种字、那种底色就变，别的不变；没有单独写的跟着强调色、次要的文字变，单独写了就不跟。
    #[test]
    fn every_colour_can_be_set_and_some_follow_another() {
        // 照 `Role`、再照 `Bg` 的先后：一项一种样式。
        let keys = [
            "text", "dim", "faint", "accent", "heading", "code", "link", "quote", "thought", "error", "user_bar",
            "border", "model", "prompt", "chip", "table_head", "strong", "emphasis", "good", "picked_text", "warn", "hover", "thought_hover",
            "code_number", "code_type", "code_property", "code_operator", "shade", "picked", "chip_ground",
        ];
        let all = || -> Vec<String> {
            let fg = ROLES.map(|r| seq(Sty::of(r)));
            let bg = [Bg::Shade, Bg::Picked, Bg::Chip].map(|bg| seq(Sty { bg, ..TEXT }));
            fg.into_iter().chain(bg).collect()
        };
        let set = |key: &str, c: &str| opt::item(&format!("color.{key}"), c).unwrap();
        let was = all();
        for (i, key) in keys.iter().enumerate() {
            let _back = opt::Back;
            let follow: &[&str] = match *key {
                "accent" => &["user_bar", "prompt", "table_head", "picked"],
                "dim" => &["border", "quote"],
                _ => &[],
            };
            let (own, lead) = (follow.last().unwrap_or(key), if i < ROLES.len() { 38 } else { 48 });
            // 黑色是一种颜色，不是「没有设」。
            for c in ["#010203", "#000000"] {
                set(key, c);
                let want = if c == "#000000" { "0;0;0" } else { "1;2;3" };
                for (j, now) in all().iter().enumerate() {
                    if *key == "text" && j >= ROLES.len() {
                        continue; // 看底色时上面的字就是普通文字
                    }
                    let follows = follow.contains(&keys[j]);
                    let lead = if follows && j >= ROLES.len() { 48 } else { lead };
                    assert_eq!(*now, if i == j || follows { format!("\x1b[0;{lead};2;{want}m") } else { was[j].clone() }, "改 {key} 看 {}", keys[j]);
                }
            }
            // 用终端自己的颜色：什么都不写。
            set(key, "none");
            assert_eq!(all()[i], if *key == "picked" { "\x1b[0;7m" } else { "\x1b[0m" }, "{key}");
            // 单独写了的不跟。
            if own != key {
                set(own, "#040506");
                set(key, "#010203");
                assert!(all()[keys.iter().position(|k| k == own).unwrap()].ends_with(";2;4;5;6m"));
            }
        }
        // 选中的那一条没有底色可铺：反色，字也用终端自己的颜色，别的样子留着。
        let _back = opt::Back;
        set("accent", "none");
        assert_eq!(seq(Sty { bg: Bg::Picked, ..Sty::of(Role::OnAccent).with(BOLD) }), "\x1b[0;1;7m");
    }

    /// 终端显示得了几种颜色：先看不要颜色的，再看人指定的，最后才认终端。
    #[test]
    fn what_the_terminal_can_show_is_told_by_the_environment() {
        for (vars, want) in [
            // 什么都没有说的、说自己什么都不会的。
            ("", 0), ("TERM=dumb", 0), ("TERM=dumb TERM_PROGRAM=vscode", 0),
            // 终端说自己会真彩色；写了别的不算。
            ("TERM=xterm-256color COLORTERM=truecolor", FULL), ("TERM=linux COLORTERM=24BIT", FULL), ("COLORTERM=truecolor", FULL),
            ("TERM=xterm-256color COLORTERM=1", 256), ("TERM=xterm COLORTERM=true", 16),
            // 照名字认得的几种。
            ("TERM=xterm-kitty", FULL), ("TERM=foot", FULL), ("TERM=foot-extra", FULL), ("TERM=alacritty", FULL), ("TERM=xterm-ghostty", FULL), ("TERM=wezterm", FULL),
            ("TERM=xterm-256color TERM_PROGRAM=iTerm.app", FULL), ("TERM=xterm-256color TERM_PROGRAM=vscode", FULL),
            ("TERM=xterm-256color TERM_PROGRAM=WezTerm", FULL), ("TERM=xterm-256color TERM_PROGRAM=ghostty", FULL),
            ("TERM=xterm-256color TERM_PROGRAM=Apple_Terminal", 256), ("TERM=tmux-256color TERM_PROGRAM=tmux", 256), ("TERM=screen-256color", 256),
            ("TERM=linux", 16), ("TERM=xterm", 16), ("TERM=screen", 16), ("TERM=vt100", 16),
            // 人指定的盖过认出来的；写了不认识的当 256 色。
            ("MI_AGENT_COLOR=none COLORTERM=truecolor TERM=xterm-kitty", 0), ("MI_AGENT_COLOR=16 COLORTERM=truecolor", 16), ("MI_AGENT_COLOR=256 COLORTERM=truecolor", 256),
            ("MI_AGENT_COLOR=TrueColor TERM=dumb", FULL), ("MI_AGENT_COLOR=24bit TERM=linux", FULL), ("MI_AGENT_COLOR=彩色😀 TERM=linux", 256),
            // `NO_COLOR` 写了什么都算，空的不算；它在最前面。
            ("NO_COLOR=1 MI_AGENT_COLOR=truecolor COLORTERM=truecolor", 0), ("NO_COLOR=0 TERM=xterm-kitty", 0), ("NO_COLOR= TERM=xterm-kitty", FULL),
        ] {
            let var = |name: &str| vars.split(' ').find_map(|v| v.strip_prefix(name)?.strip_prefix('=')).unwrap_or("").to_owned();
            assert_eq!(depth(&var), want, "{vars}");
        }
    }

    /// 没有一项写在配置里：终端显示得了几种颜色、说没说自己的颜色。
    fn on(depth: u32, told: u32, eight: Eight) {
        keep(&eight, told);
        fit(depth, &[0; opt::COUNT]);
    }

    fn all() -> [[String; 27]; 4] {
        GROUNDS.map(|bg| ROLES.map(|role| seq(Sty { bg, ..Sty::of(role) })))
    }

    /// 每种样式在四种终端里写出的颜色。只有 16 种的、不知道终端颜色又不让铺底的，用终端自己的；不上色的什么颜色都不写。
    #[test]
    fn the_default_colours_become_the_ones_the_terminal_has() {
        let night = [
            "", "90", "90", "34", "", "35", "94", "90", "36", "31", "34", "90", "", "34", "35", "34", "34", "", "32", "30", "33", "37", "96", "33", "36", "36", "96",
        ];
        let day = [
            "", "90", "90", "34", "", "35", "34", "90", "36", "31", "34", "90", "", "34", "35", "34", "34", "", "32", "97", "33", "30", "", "33", "36", "36", "36",
        ];
        for (n, (fg, eight)) in [(night, BUILT_IN[0]), (day, BUILT_IN[1])].into_iter().enumerate() {
            let grays = (["48;5;236", "48;5;254"], ["48;5;237", "48;5;253"]);
            for (depth, (shades, chips)) in [(256, grays), (16, (["100", "47"], ["100", "47"])), (0, ([""; 2], [""; 2])), (FULL, grays)] {
                let _back = opt::Back;
                (opt::THEME.set(1 + n as u32), opt::FILL.set(0));
                // 不说自己颜色的和还不知道的一样；只有 16 种的，说了的也一样。
                let answers = if depth > 16 { 2 } else { 3 };
                for told in 0..answers {
                    on(depth, told, eight);
                    for ((i, c), role) in fg.into_iter().enumerate().zip(ROLES) {
                        let c = if depth == 0 { "" } else { c };
                        let put = |c: &str| if c.is_empty() { String::new() } else { format!(";{c}") };
                        assert_eq!(seq(Sty::of(role)), format!("\x1b[0{}m", put(c)), "{depth} 第 {i} 种字");
                        for (bg, ground) in [(Bg::Shade, shades[n]), (Bg::Chip, chips[n])] {
                            // 灰字落在灰底上：字用终端自己的颜色。
                            let c = if ground == "100" && c == "90" || ground == "47" && c == "37" { "" } else { c };
                            assert_eq!(seq(Sty { bg, ..Sty::of(role) }), format!("\x1b[0{}{}m", put(c), put(ground)), "{depth} 第 {i} 种字");
                        }
                        // 选中的那一条总是反色。
                        assert_eq!(seq(Sty { bg: Bg::Picked, ..Sty::of(role).with(BOLD) }), "\x1b[0;1;7m");
                    }
                }
            }
        }
        let n = colours().count();
        assert_eq!((OWN.map(|o| o.split(' ').count()), MADE.len()), ([n; 2], n), "加了颜色，`OWN`、`MADE` 也要加");
    }

    /// 终端不说自己的颜色：默认的一套，一个不变，底下铺上它的底色，没有颜色的字用它的字色；清屏、清行尾以前先换到这个底色。
    /// 接在提示符下面画的不铺，用终端自己的那几种。
    #[test]
    fn a_terminal_that_does_not_tell_its_colours_gets_the_built_in_ones() {
        let _back = opt::Back;
        let was = all();
        let laid = || {
            let mut out = Vec::new();
            lay(&mut out);
            assert!(out.len() <= LAY);
            String::from_utf8(out).unwrap()
        };
        assert_eq!(laid(), "");
        on(FULL, 1, [0; 8]);
        assert_eq!(laid(), "\x1b[0;48;2;26;27;38m");
        for (now, was) in all().iter().flatten().zip(was.iter().flatten()) {
            let (body, ground) = (was.trim_end_matches('m'), if was.contains(";48;") { "" } else { ";48;2;26;27;38" });
            let (body, back) = body.split_at(body.find(";48;").unwrap_or(body.len()));
            let text = if body.contains(";38;") { "" } else { ";38;2;192;202;245" };
            assert_eq!(*now, format!("{body}{text}{back}{ground}m"));
        }
        // 选中的那一条没有底色可铺的，反过来的也是这一套，不是终端的。
        table::store(&TABLE.now[opt::PICKED as usize], NO_COLOR);
        assert_eq!(seq(Sty { bg: Bg::Picked, ..Sty::of(Role::OnAccent) }), "\x1b[0;7;38;2;192;202;245;48;2;26;27;38m");
        inline();
        on(FULL, 1, [0; 8]);
        assert_eq!((laid().as_str(), seq(Sty::of(Role::Accent)).as_str()), ("", "\x1b[0;34m"));
    }

    /// 知道终端的颜色：照它的八种算。Tokyo Night 上和默认的几乎一样；浅色的、柔和的配色上，每一种字都看得清，也没有褪成黑白。
    #[test]
    fn the_colours_are_made_from_the_terminal_s_own() {
        let _back = opt::Back;
        let now = || -> Vec<u32> { colours().map(|(_, i)| table::load(&TABLE.now[i])).collect() };
        let part = |c: u32, k: u32| c >> (8 * k) & 255;
        let usual: Vec<_> = colours().map(|(_, i)| TABLE.spec[i].1).collect();
        on(FULL, 2, BUILT_IN[0]);
        for (n, (&c, &was)) in now().iter().zip(&usual).enumerate() {
            let off = if (c | was) >= FULL { (c != was) as u32 * 255 } else { (0..3).map(|k| part(c, k).abs_diff(part(was, k))).max().unwrap() };
            // 思考的两种往青里多走了一些；代码的四种在 Tokyo Night 里不是那八种里的。
            assert!(off <= [12, 32, 90][(12..14).contains(&n) as usize + 2 * (n >= 26) as usize], "第 {n} 种：{c:06x} {was:06x}");
        }
        // 256 色的是同一套，换成最近的；不知道终端颜色的才用它自己的那几种。
        for (eight, dim, accent) in [(BUILT_IN[0], 103, 111), ([0x002b36, 0xdc322f, 0x859900, 0xb58900, 0x268bd2, 0xd33682, 0x2aa198, 0x839496], 102, 32)] {
            on(FULL, 2, eight);
            let full = now();
            on(256, 2, eight);
            assert_eq!(now(), full.iter().map(|&c| if c < FULL { NTH | near256(c) } else { c }).collect::<Vec<_>>());
            assert_eq!((now()[1], now()[4]), (NTH | dim, NTH | accent));
            assert_eq!(seq(Sty { bg: Bg::Picked, ..Sty::of(Role::OnAccent) }), format!("\x1b[0;38;5;{};48;5;{accent}m", near256(eight[0])));
        }
        on(FULL, 2, BUILT_IN[0]);
        // 底和平常的字用终端自己的。
        assert_eq!((seq(TEXT).as_str(), seq(Sty::of(Role::Accent)).as_str()), ("\x1b[0m", "\x1b[0;38;2;122;162;247m"));
        let mut out = Vec::new();
        (under(&mut out), lay(&mut out));
        assert_eq!(out, b"");
        // Solarized 浅色、Catppuccin Latte、Gruvbox 深色、内置的浅色。
        for (eight, accent) in [
            ([0xfdf6e3, 0xdc322f, 0x859900, 0xb58900, 0x268bd2, 0xd33682, 0x2aa198, 0x657b83], 0x268bd2),
            ([0xeff1f5, 0xd20f39, 0x40a02b, 0xdf8e1d, 0x1e66f5, 0xea76cb, 0x179299, 0x4c4f69], 0x1854cb),
            ([0x282828, 0xcc241d, 0x98971a, 0xd79921, 0x458588, 0xb16286, 0x689d6a, 0xebdbb2], 0x669b9d),
            (BUILT_IN[1], 0x20559e),
        ] {
            on(FULL, 2, eight);
            let (most, now) = (contrast(eight[7], eight[0]) * 8 / 10, now());
            assert_eq!(format!("{:06x}", now[4]), format!("{accent:06x}"));
            for (n, &c) in now.iter().enumerate().filter(|x| MADE[x.0][1] > 0 && MADE[x.0][2] > 0) {
                assert!(contrast(c, eight[0]) >= most.min(MADE[n][2] as u32 * 10), "{:06x} 上的第 {n} 种 {c:06x}", eight[0]);
                let vivid = |c: u32| (0..3).map(|k| part(c, k)).max().unwrap() - (0..3).map(|k| part(c, k)).min().unwrap();
                assert!(MADE[n][1] < 64 || vivid(c) > 40, "第 {n} 种褪成了 {c:06x}");
            }
        }
    }

    /// 真的算一遍（WCAG 的式子）：几种常见的底上，写着至少 4.9 倍的、次要的字、小块的字压在小块上，都有 4.5 倍；次要的字和正文分得出主次。
    #[test]
    fn what_has_to_be_read_is_clear_enough() {
        let _back = opt::Back;
        let bright = |c: u32| {
            let part = |k: u32| {
                let v = (c >> k & 255) as f64 / 255.0;
                if v <= 0.04045 { v / 12.92 } else { ((v + 0.055) / 1.055).powf(2.4) }
            };
            0.2126 * part(16) + 0.7152 * part(8) + 0.0722 * part(0) + 0.05
        };
        let ratio = |a: u32, b: u32| (bright(a) / bright(b)).max(bright(b) / bright(a));
        // kitty 默认、xterm 黑底、GNOME 浅色、Catppuccin Latte、内置的两套。
        for eight in [
            [0x000000, 0xcc0403, 0x19cb00, 0xcecb00, 0x0d73cc, 0xcb1ed1, 0x0dcdcd, 0xdddddd],
            [0x000000, 0xcd0000, 0x00cd00, 0xcdcd00, 0x0000ee, 0xcd00cd, 0x00cdcd, 0xe5e5e5],
            [0xffffff, 0xc01c28, 0x26a269, 0xa2734c, 0x12488b, 0xa347ba, 0x2aa1b3, 0x171421],
            [0xeff1f5, 0xd20f39, 0x40a02b, 0xdf8e1d, 0x1e66f5, 0xea76cb, 0x179299, 0x4c4f69],
            BUILT_IN[0],
            BUILT_IN[1],
        ] {
            on(FULL, 2, eight);
            let now: Vec<_> = colours().map(|(_, i)| table::load(&TABLE.now[i])).collect();
            for (n, &c) in now.iter().enumerate().filter(|x| MADE[x.0][2] >= 45) {
                assert!(ratio(c, eight[0]) >= 4.5, "{:06x} 上的第 {n} 种 {c:06x}：{}", eight[0], ratio(c, eight[0]));
            }
            assert!(ratio(now[21], now[22]) >= 4.5, "{:06x} 上小块的字：{}", eight[0], ratio(now[21], now[22]));
            assert!(ratio(eight[7], eight[0]) / ratio(now[1], eight[0]) > 1.3, "{:06x} 上次要的字太重", eight[0]);
        }
    }

    /// 人选了深色、浅色：和终端一样的照它的颜色算，不铺底；相反的、不知道的用内置的一套，铺上底色，每一种字在上面都看得清。不让铺的用终端自己的
    /// 那几种。接在提示符下面画的不照它。
    #[test]
    fn dark_and_light_can_be_chosen_whatever_the_terminal_has() {
        let _back = opt::Back;
        let laid = || {
            let mut out = Vec::new();
            lay(&mut out);
            String::from_utf8(out).unwrap().replace("\x1b[0;", "").replace('m', "")
        };
        let accent = || seq(Sty::of(Role::Accent)).replace("\x1b[0;", "").replace('m', "");
        let (night, day) = ((2, BUILT_IN[0]), (2, BUILT_IN[1]));
        let (dark, light) = ((1, 1), (2, 1));
        let mocha = (2, [0x1e1e2e, 0xf38ba8, 0xa6e3a1, 0xf9e2af, 0x89b4fa, 0xf5c2e7, 0x94e2d5, 0xcdd6f4]);
        for ((mode, fill), depth, (told, eight), ground, blue) in [
            // 和终端一样的：照它的算；相反的铺底。
            (dark, FULL, night, "", "38;2;122;162;247"), (light, FULL, day, "", "38;2;32;85;158"),
            (dark, FULL, day, "48;2;26;27;38", "38;2;122;162;247"), (light, FULL, night, "48;2;225;226;231", "38;2;32;85;158"),
            // 还不知道的、不说的也铺。
            (light, FULL, (0, [0; 8]), "48;2;225;226;231", "38;2;32;85;158"), (dark, FULL, (1, [0; 8]), "48;2;26;27;38", "38;2;122;162;247"),
            // 不让铺：终端自己的那几种，知道颜色、明暗也一样的照它的算。
            ((2, 0), FULL, night, "", "34"), ((0, 0), FULL, (1, [0; 8]), "", "34"), ((1, 0), FULL, night, "", "38;2;122;162;247"),
            // 显示不了真彩色的也能选。
            (light, 256, night, "48;5;254", "38;5;25"), (dark, 256, (0, [0; 8]), "48;5;234", "38;5;111"), (dark, 256, night, "", "38;5;111"),
            ((0, 1), 256, (1, [0; 8]), "", "34"),
            // 一直铺：和终端一样的，颜色照它的算，铺它自己的底色，但是不正好一样；还不知道的先铺内置的。
            ((0, 2), FULL, night, "48;2;26;27;39", "38;2;122;162;247"), ((1, 2), FULL, night, "48;2;26;27;39", "38;2;122;162;247"),
            ((0, 2), FULL, day, "48;2;225;226;230", "38;2;32;85;158"), ((2, 2), FULL, night, "48;2;225;226;230", "38;2;32;85;158"),
            ((0, 2), FULL, (0, [0; 8]), "48;2;26;27;39", "38;2;122;162;247"), ((0, 2), FULL, (1, [0; 8]), "48;2;26;27;39", "38;2;122;162;247"),
            ((0, 2), 256, night, "48;5;234", "38;5;111"), ((0, 2), 16, night, "40", "34"), ((0, 2), 16, day, "107", "34"),
            // Catppuccin Mocha：256 种里小窗的底和铺的不是同一种，16 种里次要的字看得见。
            ((0, 2), 256, mocha, "48;5;235", "38;5;111"), ((0, 2), 16, mocha, "40", "34"), ((0, 2), 0, night, "", "\x1b[0"),
            (light, 16, night, "107", "34"), (dark, 16, day, "40", "34"), (light, 0, night, "", "\x1b[0"),
        ] {
            opt::THEME.set(mode);
            opt::FILL.set(fill);
            on(depth, told, eight);
            let want = if ground.is_empty() { blue.to_owned() } else { format!("{blue};{ground}") };
            assert_eq!((laid().as_str(), accent()), (ground, want), "{mode} {fill} {depth} {told}");
            // 铺了底色的，每一种样式都有底色，字和底不是同一种。
            // 选中的那一条上的字不单独用在别的底上。
            let on_accent = Role::OnAccent as usize;
            for (_, s) in all().iter().flat_map(|all| all.iter().enumerate()).filter(|x| !ground.is_empty() && x.0 != on_accent) {
                let body = s.trim_end_matches('m');
                let (fg, bg) = match depth {
                    16 => body.rsplit_once(';').map(|(a, b)| (a.rsplit(';').next().unwrap().parse::<u32>().unwrap() + 10, b.parse().unwrap())).unwrap(),
                    _ => (body.find(";38;").unwrap() as u32, body.find(";48;").unwrap() as u32),
                };
                assert!(fg != bg, "{s:?}");
            }
        }
        // 浅色的一套，每一种字和底都分得清：要的几倍，至多是它自己字色的五分之四，见 `made`。
        opt::THEME.set(2);
        on(FULL, 0, [0; 8]);
        let most = contrast(BUILT_IN[1][7], BUILT_IN[1][0]) * 8 / 10;
        for (n, i) in colours().filter(|x| MADE[x.0][1] > 0 && MADE[x.0][2] > 0) {
            assert!(contrast(table::load(&TABLE.now[i]), BUILT_IN[1][0]) >= most.min(MADE[n][2] as u32 * 10), "第 {n} 种");
        }
        // 一直铺的，不管终端的底是什么，都不正好是它：256 种自己的颜色，每一种都试。
        opt::FILL.set(2);
        opt::THEME.set(0);
        let level = |i: u32| if i > 0 { 55 + 40 * i } else { 0 };
        let all: Vec<u32> = (0..216).map(|i| level(i / 36) << 16 | level(i / 6 % 6) << 8 | level(i % 6)).chain((0..24).map(|i| (8 + 10 * i) * 0x010101)).collect();
        for (i, &c) in all.iter().enumerate() {
            let text = if super::light(c) > 1 << 14 { 0x202020 } else { 0xe0e0e0 };
            on(256, 2, [c, 0xf7768e, 0x9ece6a, 0xe0af68, 0x7aa2f7, 0xbb9af7, 0x7dcfff, text]);
            let n = ground(false) ^ NTH;
            assert!((232..256).contains(&n) && n != 16 + i as u32, "{c:06x} {n}");
        }
        inline();
        on(FULL, 2, BUILT_IN[0]);
        assert_eq!((laid().as_str(), accent().as_str()), ("", "38;2;122;162;247"));
    }

    /// 终端答的几种写法；一轮答完了才换，和现在的一样就不换；底色答了、别的没有答全的，缺的用原来知道的，底色换了的用内置的。
    #[test]
    fn what_the_terminal_answers_is_taken_when_it_is_done() {
        let _back = opt::Back;
        fit(FULL, &[0; opt::COUNT]);
        let say = |all: &[&str]| {
            listen();
            all.iter().for_each(|s| hear(s.as_bytes()));
            assert!(!answered());
            heard();
            assert!(answered());
            let got = change(false);
            assert!(!answered());
            got
        };
        let seen = || SEEN[0].each_ref().map(table::load);
        let light = ["4;1;rgb:d2d2/0f0f/3939", "4;2;rgb:40/a0/2b", "4;3;rgba:dfdf/8e8e/1d1d/ffff", "4;4;rgb:1e1e/6666/f5f5", "4;5;rgb:eaea/7676/cbcb", "4;6;rgb:1717/9292/9999", "10;rgb:4c4c/4f4f/6969", "11;rgb:f/f/f"];
        assert_eq!(say(&light), (2, true));
        assert_eq!(seen(), [0xffffff, 0xd20f39, 0x40a02b, 0xdf8e1d, 0x1e66f5, 0xea76cb, 0x179299, 0x4c4f69]);
        assert_eq!(seq(Sty::of(Role::Accent)), "\x1b[0;38;2;28;96;230m");
        assert_eq!(say(&light), (2, false));
        // 底色没有变、别的没有问（tmux 3.6 里）：照原来知道的。
        assert_eq!(say(&light[6..]), (2, false));
        // 换成深色的，只答了底色；没有问的、写坏了的不算。
        assert_eq!(say(&["11;rgb:000/4000/ff", "4;0;rgb:1/1/1", "4;7;rgb:1/1/1", "12;rgb:1/1/1", "4;4;rgb:1/1", "4;5;rgb:12345/1/1", "4;6;rgb:g/1/1", "4;x", "", "4;1;?"]), (2, true));
        assert_eq!(seen(), [0x0040ff, BUILT_IN[0][1], BUILT_IN[0][2], BUILT_IN[0][3], BUILT_IN[0][4], BUILT_IN[0][5], BUILT_IN[0][6], BUILT_IN[0][7]]);
        // 说了别的、没有说底色的：头一次照旧，该再问；又是这样的用终端自己的那几种，不再催；说全了的接着照它算。
        let own = "\x1b[0;34m";
        for (told, accent) in [(2, "\x1b[0;38;2;28;96;230m"), (0, own), (1, own)] {
            assert_eq!(say(&light), (2, true));
            table::store(&TOLD, told);
            dress();
            assert_eq!((say(&light[..7]), seq(Sty::of(Role::Accent)).as_str()), ((0, told == 1), accent), "{told}");
            assert_eq!((say(&light[..1]), seq(Sty::of(Role::Accent)).as_str()), ((1, told == 2), own), "{told}");
            let mut out = Vec::new();
            lay(&mut out);
            assert!(out.is_empty() && say(&light[..7]) == (1, false));
        }
        // 什么都不说的才铺底。
        assert_eq!((say(&[]), seen(), say(&[])), ((1, true), [0; 8], (1, false)));
        let mut out = Vec::new();
        lay(&mut out);
        assert!(!out.is_empty());
    }

    /// 在 tmux、screen 里认得出来；3.6 和看不出版本的，不问 1 到 6 号。
    #[test]
    fn a_tmux_that_types_half_an_answer_is_not_asked_for_the_palette() {
        for (term, name, version, want) in [
            ("xterm-kitty", "", "", (false, true)), ("xterm-256color", "vscode", "3.6", (false, true)), ("", "", "", (false, true)),
            ("tmux-256color", "tmux", "3.8", (true, true)), ("xterm-256color", "tmux", "3.5a", (true, true)), ("tmux-256color", "tmux", "next-3.9", (true, true)),
            ("tmux-256color", "tmux", "3.6", (true, false)), ("screen-256color", "tmux", "3.6b", (true, false)), ("tmux-256color", "tmux", "", (true, false)),
            ("tmux-256color", "", "", (true, false)), ("screen.xterm-256color", "", "", (true, false)), ("tmux", "vscode", "1.90", (true, false)),
        ] {
            let var = |key: &str| if key == "TERM" { term } else if key == "TERM_PROGRAM" { name } else { version }.to_owned();
            assert_eq!(mux(&var), want, "{term} {name} {version}");
        }
    }

    /// 上一次记下的颜色：读得懂的照它，写坏了的、少几行的当没有。
    #[test]
    fn colours_written_down_are_used_until_the_terminal_answers() {
        for (text, want) in [
            ("#e1e2e7\n#f52a65\n#587539\n#8c6c3e\n#2e7de9\n#9854f1\n#007197\n#343b58\n", (2, BUILT_IN[1])),
            ("none\n", (1, [NO_COLOR, 0, 0, 0, 0, 0, 0, 0])),
            ("", (0, [0; 8])), ("#e1e2e7\n", (0, [0; 8])), ("none\nnone\n", (0, [0; 8])), ("颜色😀\n", (0, [0; 8])),
            ("#1\n#2\n#3\n#4\n#5\n#6\n#7\n#8\n", (0, [0; 8])),
            ("#e1e2e7\n#f52a65\n#587539\n#8c6c3e\n#2e7de9\n#9854f1\n#007197\n#343b58\n#343b58\n", (0, [0; 8])),
        ] {
            let _back = opt::Back;
            recall(text);
            assert_eq!((table::load(&TOLD), SEEN[0].each_ref().map(table::load)), want, "{text}");
        }
    }

    /// 人写的颜色换成最近的；跟着它的一起换；写了 `none` 的照旧不设；不要颜色的时候写了也不算。
    #[test]
    fn a_colour_someone_wrote_becomes_the_nearest_one() {
        let show = |depth, items: &[(&str, &str)], role| {
            let _back = opt::Back;
            let mut line = [0; opt::COUNT];
            for (key, c) in items {
                opt::item(key, c).unwrap();
                line[table::index(TABLE.names, b'\n', key).unwrap()] = 1;
            }
            fit(depth, &line);
            seq(Sty { bg: Bg::Picked, ..Sty::of(role) }).replace("\x1b[0", "") + &seq(Sty::of(role)).replace("\x1b[0", " ")
        };
        let mine = [("color.accent", "#ff9e64"), ("color.picked", "#1a1b26"), ("color.picked_text", "#c0caf5")];
        assert_eq!(show(256, &mine, Role::Accent), ";38;5;215;48;5;234m ;38;5;215m");
        assert_eq!(show(256, &mine, Role::TableHead), ";38;5;215;48;5;234m ;38;5;215m");
        assert_eq!(show(256, &mine, Role::OnAccent), ";38;5;153;48;5;234m ;38;5;153m");
        assert_eq!(show(16, &mine, Role::Accent), ";91;40m ;91m");
        assert_eq!(show(0, &mine, Role::Accent), ";7m m");
        assert_eq!(show(FULL, &mine, Role::Accent), ";38;2;255;158;100;48;2;26;27;38m ;38;2;255;158;100m");
        for depth in [16, 256] {
            assert_eq!(show(depth, &[("color.error", "none")], Role::Error), ";7m m");
            // 选中的那一条跟着强调色，也还是反色。
            assert_eq!(show(depth, &mine[..1], Role::Text), ";7m m");
        }
        // 终端自己有的颜色换来换去还是它；别的颜色换成的那一种，不比随便哪一级灰更远。
        let level = |i: u32| if i > 0 { 55 + 40 * i } else { 0 };
        for i in 0..216 {
            let c = level(i / 36) << 16 | level(i / 6 % 6) << 8 | level(i % 6);
            assert_eq!(near256(c), 16 + i, "{c:06x}");
        }
        for i in 0..24 {
            assert_eq!(near256((8 + 10 * i) * 0x010101), 232 + i);
        }
        let vga = [0x000000, 0xaa0000, 0x00aa00, 0xaa5500, 0x0000aa, 0xaa00aa, 0x00aaaa, 0xaaaaaa, 0x555555, 0xff5555, 0x55ff55, 0xffff55, 0x5555ff, 0xff55ff, 0x55ffff, 0xffffff];
        for (i, c) in vga.into_iter().enumerate() {
            assert_eq!(near16(c), i as u32, "{c:06x}");
        }
        // 散在整个颜色里的两千种。
        for c in (0..2000u32).map(|i| i.wrapping_mul(0x9e37_79b1) >> 8) {
            let n = near256(c);
            let got = if n >= 232 { (8 + 10 * (n - 232)) * 0x010101 } else { level((n - 16) / 36) << 16 | level((n - 16) / 6 % 6) << 8 | level((n - 16) % 6) };
            let grays = (0..24).map(|i| far(c, (8 + 10 * i) * 0x010101));
            assert!(far(c, got) <= grays.min().unwrap(), "{c:06x} 换成了 {got:06x}");
            assert!((0..16).all(|i| far(c, vga[near16(c) as usize]) <= far(c, vga[i])), "{c:06x}");
        }
    }
}
