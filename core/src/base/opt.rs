//! 能在 `config.toml` 里改的数、开关、颜色、按键和字：表怎么写（[`opts`]），一段字怎么读成值，照键名找到是哪一项。属于 base 层，
//! 不认识任何一个具体的键；哪些键、默认是多少，写在用它们的那一层自己的表里（核心的是 `core/opt.rs`）。

use core::sync::atomic::{AtomicPtr, AtomicU32, AtomicUsize, Ordering::Relaxed};

use super::{fmt, keys, split::boot};

/// 一项是哪一种。值都存成一个 `u32`。
#[derive(Clone, Copy)]
#[cfg_attr(any(test, feature = "testing"), derive(Debug, PartialEq))]
pub enum Kind {
    /// 整数：最小、最大。最小的都不大，用 `u16`：这样表里一项少四个字节。
    Num(u16, u32),
    /// 时长，存的是秒：最长多少秒，最短是 0。写法见 [`fmt::secs`]。
    Time(u32),
    /// `true` 存 1，`false` 存 0。
    Flag,
    /// `"#7aa2f7"` 存 0x7aa2f7，`"none"` 存 [`NO_COLOR`]。
    Color,
    /// 一到三个按键，怎么写、怎么存见 [`keys`]。带着的几个记号除了 [`keys::MUST`]、[`keys::BARE`] 都归用表的那一层定。
    Key(u8),
    /// 一段字。能写什么由带着的记号说，怎么读、怎么存都归用表的那一层定（界面的见 `head/tui/words.rs`）。
    Text(u8),
}

/// 「没有设」的颜色。不用 0：那是黑色。
pub const NO_COLOR: u32 = 1 << 31;

/// 一处为什么没有收下。
#[cfg_attr(any(test, feature = "testing"), derive(Debug, PartialEq))]
pub enum Why {
    /// 没有这一项。
    Unknown,
    /// 值不对；这一种该怎么写，看种类就知道。
    Value(Kind),
    /// 要写成用空格隔开的几个词，词里只有字母、数字、下划线。
    Words,
    /// 只能写看得见的 ASCII 字符和空格。
    Ascii,
    /// 找不到这个程序。
    Program,
    /// 这个按键用来打字，或者有固定的作用。
    Fixed,
    /// 能用单独的字的项（见 [`keys::BARE`]）写了 Shift 加数字或者符号，这样的按键按不出来。
    Shift,
    /// 没有一个按键是在所有终端里都按得出来的（见 [`keys::MUST`]）。
    Rare,
    /// 和表里第几项用了同一个按键。
    Same(u32),
    /// 引号没有收尾，或者收尾以后还有别的字。
    Quote,
    /// 双引号里有不认的转义，照着解会读成别的字。
    Escape,
    /// 别的一种写错，说界面文字里的第几句（见 `core/route.rs` 的 `SAY_…`）。
    Say(u8),
    /// 几条请求头里的第几条不对。
    Header(u32),
    /// 同上，占位写得不对。
    Mark(u32),
    /// 这一行不是「键 = 值」，也不是「[分组]」。
    Line,
    /// 整个文件读不出来：系统的错误号；0 是读出来了，但不是 UTF-8。
    File(i32),
}

/// 配置文件里写错的一处。写的值不留：写错了位置的可能是密钥。
#[cfg_attr(any(test, feature = "testing"), derive(Debug, PartialEq))]
pub struct Bad {
    /// 第几行，从 1 数。
    pub line: u32,
    /// 键名（带分组）；[`Why::File`] 的是文件名。整行就不对的（[`Why::Line`]）是空的。
    pub key: String,
    pub why: Why,
}

/// 一张表。由 [`opts`] 写出来，别处不手写。
pub struct Table {
    /// 键名，一行一个。接成一整串，不一项一个 `&str`：程序装在哪个地址启动时才定，每个指针都要一条 24 字节的重定位。
    pub names: &'static str,
    /// 每一项的种类、默认值，先后和 `names` 一样。它在起来时用的一段里（见 [`boot`]），平常走的代码不看它：看一次就载入一片。
    pub spec: &'static [(Kind, u32)],
    /// 每一项现在的值，先后也一样。
    pub now: &'static [AtomicU32],
}

/// 写一张表，一行一项：`名字 = "键", 默认值, 种类;`。例如只有这一行的表
///
/// ```text
/// opts! { TAB = "tui.tab", 4, Num(1, 16); }
/// ```
///
/// 展开成：
///
/// ```text
/// pub enum Opt { TAB }                                      // 名字就是「第几项」
/// pub use Opt::*;
/// static NOW: [AtomicU32; 1] = [AtomicU32::new(4)];         // 现在的值
/// pub const SPEC: [(Kind, u32); 1] = [(Num(1, 16), 4)];     // 编译时要看的用它
/// pub static TABLE: Table = Table { names: "tui.tab\n", spec: &[(Num(1, 16), 4)], now: &NOW };
/// impl Opt { pub fn get(self) -> u32 { NOW 里的第 self 个 } }
/// ```
///
/// 用的地方写 `opt::TAB.get()`，编译出来是从固定的地址取一个数。一个模块里只写一张表。键名只在读配置时查的，最前面写一行 `"boot";`
/// （见 [`apart`](crate::base::split::apart)）。
#[doc(hidden)]
#[macro_export]
macro_rules! __opts {
    ($($part:literal;)? $($(#[$note:meta])* $id:ident = $key:literal, $def:expr, $kind:expr;)*) => {
        #[derive(Clone, Copy)]
        #[allow(non_camel_case_types, clippy::upper_case_acronyms)] // 名字当常量用，照常量的写法
        pub enum Opt { $($(#[$note])* $id),* }
        pub use Opt::*;
        #[allow(dead_code)] // 不是每张表都要照先后找，下面的 `nth` 也是
        pub const COUNT: usize = [$($key),*].len();
        static NOW: [core::sync::atomic::AtomicU32; [$($key),*].len()] = [$(core::sync::atomic::AtomicU32::new($def)),*];
        pub const SPEC: [($crate::front::base::opt::Kind, u32); COUNT] = [$(($kind, $def)),*];
        #[$crate::front::base::split::section(".rodata.boot")]
        static KINDS: [($crate::front::base::opt::Kind, u32); COUNT] = SPEC;
        pub static TABLE: $crate::front::base::opt::Table =
            $crate::front::base::opt::Table { names: $crate::front::base::split::apart!($($part,)? concat!($($key, "\n"),*)), spec: &KINDS, now: &NOW };
        impl Opt {
            /// 第 `i` 项。一项一项比，编译出来只剩一次「在不在范围里」；放一个数组的话每一项多占一个字节。
            #[allow(dead_code)]
            pub fn nth(i: usize) -> Option<Opt> {
                $(if i == $id as usize {
                    return Some($id);
                })*
                None
            }
            pub fn get(self) -> u32 {
                $crate::front::base::opt::load(&NOW[self as usize])
            }
            $crate::__testing! {
                pub fn set(self, v: u32) {
                    $crate::front::base::opt::store(&NOW[self as usize], v)
                }
            }
        }
    };
}
pub use __opts as opts;

/// [`opts`] 里只给测试的一段。宏展开在用它的那个包里，那里的 `cfg` 看不到这个库的特性，所以由这里决定留不留。
#[cfg(any(test, feature = "testing"))]
#[doc(hidden)]
#[macro_export]
macro_rules! __testing { ($($t:tt)*) => { $($t)* }; }
#[cfg(not(any(test, feature = "testing")))]
#[doc(hidden)]
#[macro_export]
macro_rules! __testing { ($($t:tt)*) => {}; }

/// 从头一个 `c` 切成前后两截，都不带它。就是标准库的 `split_once`；不内联，因为它每用一处都把查找抄一遍，最小构建里一处约
/// 120 字节，读配置要用五处。
#[inline(never)]
pub fn split(s: &str, c: char) -> Option<(&str, &str)> {
    s.split_once(c)
}

/// 一段一直在的字，整个进程一份，换得了。和配置项一样，换它和用它的是同一个线程。
pub struct Text(AtomicPtr<u8>, AtomicUsize);

impl Text {
    pub const fn new(s: &'static str) -> Text {
        Text(AtomicPtr::new(s.as_ptr().cast_mut()), AtomicUsize::new(s.len()))
    }

    pub fn set(&self, s: &'static str) {
        self.1.store(0, Relaxed);
        self.0.store(s.as_ptr().cast_mut(), Relaxed);
        self.1.store(s.len(), Relaxed);
    }

    pub fn get(&self) -> &'static str {
        // SAFETY: 两个数都是从同一段一直在的字里来的，见上面。
        unsafe { core::str::from_utf8_unchecked(core::slice::from_raw_parts(self.0.load(Relaxed), self.1.load(Relaxed))) }
    }
}

/// 一串名字（每个后面跟一个 `sep`）里第几个是 `name`。用空格隔开的是人写的词，不分大小写；配置项的名字要写得一样。
/// 自己走一遍，不用标准库的切分和不分大小写的比较：那样在最小构建里是 487 字节，这样是 159。
#[inline(never)]
pub fn index(names: &str, sep: u8, name: &str) -> Option<usize> {
    // `same` 是和 `name` 对上了开头几个字节；对不上以后一直是最大的数。
    let (name, mut at, mut same) = (name.as_bytes(), 0, 0);
    for &b in names.as_bytes() {
        if b == sep {
            if same == name.len() {
                return Some(at);
            }
            (at, same) = (at + 1, 0);
        } else if name.get(same).is_some_and(|&c| c == b || sep == b' ' && c.eq_ignore_ascii_case(&b)) {
            same += 1;
        } else {
            same = usize::MAX;
        }
    }
    None
}

/// 一串名字（写法同 [`index`]，最后一个后面没有 `sep` 也行）里的第 `i` 个；没有那么多就是空的，`i` 再大也走到末尾为止。
#[inline(never)]
pub fn nth(names: &str, sep: char, i: usize) -> &str {
    let (mut name, mut rest) = ("", names);
    for _ in 0..=i {
        if rest.is_empty() {
            return "";
        }
        (name, rest) = split(rest, sep).unwrap_or((rest, ""));
    }
    name
}

/// 照 `kind` 读一个值。
#[boot]
pub fn value(kind: Kind, val: &str) -> Result<u32, Why> {
    let v = match kind {
        Kind::Num(lo, hi) => fmt::parse_u64(val).filter(|n| (lo as u64..=hi as u64).contains(n)).map(|n| n as u32),
        Kind::Time(hi) => fmt::secs(val).filter(|&n| n <= hi as u64).map(|n| n as u32),
        Kind::Flag => match val {
            "true" => Some(1),
            "false" => Some(0),
            _ => None,
        },
        Kind::Color if val == "none" => Some(NO_COLOR),
        Kind::Color => val.strip_prefix('#').filter(|h| h.len() == 6).and_then(|h| h.chars().try_fold(0, |n, c| Some(n << 4 | c.to_digit(16)?))),
        Kind::Key(f) => Some(keys::read(val, f)?),
        Kind::Text(_) => None,
    };
    v.ok_or(Why::Value(kind))
}

/// 照配置里写的改一项，交回它是第几项。没有收下的，这一项的值不变。
#[boot]
pub fn set(t: &Table, key: &str, val: &str) -> Result<usize, Why> {
    let i = index(t.names, b'\n', key).ok_or(Why::Unknown)?;
    store(&t.now[i], value(t.spec[i].0, val)?);
    Ok(i)
}

/// 整张表回到默认值。
pub fn reset(t: &Table) {
    for (now, spec) in t.now.iter().zip(t.spec) {
        store(now, spec.1);
    }
}

// 只有主线程读写它们（写盘线程不碰）：Relaxed 的读写就是平常的读写。
#[cfg(not(any(test, feature = "testing")))]
pub fn load(now: &AtomicU32) -> u32 {
    now.load(Relaxed)
}

#[cfg(not(any(test, feature = "testing")))]
pub fn store(now: &AtomicU32, v: u32) {
    now.store(v, Relaxed);
}

// 测试是并行跑的：每个线程只看得见自己改的，全局的那一份一直是默认值。
#[cfg(any(test, feature = "testing"))]
thread_local! {
    static MINE: core::cell::RefCell<Vec<(*const AtomicU32, u32)>> = const { core::cell::RefCell::new(Vec::new()) };
}

#[cfg(any(test, feature = "testing"))]
pub fn load(now: &AtomicU32) -> u32 {
    MINE.with_borrow(|m| m.iter().find(|x| core::ptr::eq(x.0, now)).map_or(now.load(Relaxed), |x| x.1))
}

#[cfg(any(test, feature = "testing"))]
pub fn store(now: &AtomicU32, v: u32) {
    MINE.with_borrow_mut(|m| match m.iter_mut().find(|x| core::ptr::eq(x.0, now)) {
        Some(x) => x.1 = v,
        None => m.push((now, v)),
    });
}

/// 测试里改过几项的，拿着它：测试完了（崩了也一样）这个线程回到默认值。几条测试可能先后在同一个线程上跑。
#[cfg(any(test, feature = "testing"))]
pub struct Back;

#[cfg(any(test, feature = "testing"))]
impl Drop for Back {
    fn drop(&mut self) {
        MINE.with_borrow_mut(Vec::clear);
    }
}

/// `docs/配置.md` 里每一项占表格的一行：`| 键 | 是什么 | 能写什么 | 默认 |`（颜色、按键、字怎么写在表格外面说，没有第三格）。
/// 核对 `mine` 认的那些行：表里每个分了组的项都要写，范围和默认值都一样。交回表里没有的几行的键。`say` 说第几项的默认值
/// （颜色、字）在文档里怎么写。
#[cfg(any(test, feature = "testing"))]
pub fn against_docs(t: &Table, mine: impl Fn(&str) -> bool, say: impl Fn(usize) -> String) -> Vec<&'static str> {
    let mut told: Vec<(&str, String, String)> = Vec::new();
    for l in include_str!("../../../docs/配置.md").lines().filter(|l| l.starts_with("| `")) {
        let cells: Vec<&str> = l.trim_matches('|').split(" | ").map(str::trim).collect();
        let key = cells[0].trim_matches('`');
        if key.contains('.') && mine(key) {
            let short = index(t.names, b'\n', key).is_some_and(|i| matches!(t.spec[i].0, Kind::Color | Kind::Key(_) | Kind::Text(_)));
            assert_eq!(cells.len(), if short { 3 } else { 4 }, "{l}");
            // 表格里的 `|` 要写成 `\|`。
            told.push((key, if short { String::new() } else { cells[2].replace('`', "") }, cells[cells.len() - 1].replace('`', "").replace("\\|", "|")));
        }
    }
    for (i, (name, &(kind, def))) in t.names.lines().zip(t.spec).enumerate().filter(|(_, (name, _))| name.contains('.')) {
        let want = match kind {
            Kind::Num(lo, hi) => (name, format!("{lo} 到 {hi}"), def.to_string()),
            Kind::Time(hi) => (name, format!("0 到 {}", fmt::span_text(hi)), fmt::span_text(def)),
            Kind::Flag => (name, "true 或 false".into(), (def != 0).to_string()),
            Kind::Color | Kind::Text(_) => (name, String::new(), say(i)),
            Kind::Key(_) => (name, String::new(), keys::each(def).map(|k| {
                let mut out = String::new();
                keys::name(k, &mut out);
                out.to_lowercase()
            }).collect::<Vec<_>>().join(" ")),
        };
        let at = told.iter().position(|x| *x == want);
        told.remove(at.unwrap_or_else(|| panic!("docs/配置.md 里没有这一行，或者和表里不一样：{want:?}")));
    }
    told.into_iter().map(|x| x.0).collect()
}

#[cfg(test)]
mod tests {
    use super::Kind::*;
    use super::*;

    opts! {
        MAX_ROWS = "a.rows", 8, Num(1, 50);
        BIG = "big", 7, Num(0, u32::MAX);
        LONG = "a.long", 1800, Time(7200);
        SHOW = "a.show", 1, Flag;
        TINT = "color.tint", 0x7aa2f7, Color;
    }

    #[test]
    fn a_value_is_read_by_its_kind_and_a_wrong_one_changes_nothing() {
        assert_eq!([MAX_ROWS.get(), BIG.get(), LONG.get(), SHOW.get(), TINT.get()], [8, 7, 1800, 1, 0x7aa2f7]);
        for (key, id, good) in [
            ("a.rows", MAX_ROWS, &[("1", 1), ("50", 50), ("007", 7)][..]),
            ("big", BIG, &[("0", 0), ("4294967295", u32::MAX)]),
            ("a.long", LONG, &[("0", 0), ("90", 90), ("45s", 45), ("30m", 1800), ("2h", 7200), ("120m", 7200), ("0h", 0)]),
            ("a.show", SHOW, &[("false", 0), ("true", 1)]),
            ("color.tint", TINT, &[("#000000", 0), ("#FFffFF", 0xffffff), ("none", NO_COLOR), ("#7aa2f7", 0x7aa2f7)]),
        ] {
            for &(val, want) in good {
                assert_eq!((set(&TABLE, key, val), id.get()), (Ok(id as usize), want), "{key} = {val}");
            }
        }
        let was = [MAX_ROWS.get(), BIG.get(), LONG.get(), SHOW.get(), TINT.get()];
        for (key, kind, wrong) in [
            ("a.rows", Num(1, 50), &["0", "51", "", "-3", "+3", "8k", "8.0", "99999999999999999999999", "八", "8😀"][..]),
            ("big", Num(0, u32::MAX), &["4294967296", "18446744073709551615", "18446744073709551616"]),
            ("a.long", Time(7200), &["", "s", "2h1s", "121m", "7201", "7201s", "3h", "1.5h", "2 h", "2H", "1d", "-1s", "99999999999999999999h", "两小时", "2小时😀"]),
            ("a.show", Flag, &["True", "1", "", "yes", "真"]),
            // 两个汉字正好六个字节；`+` 是标准库的读法会放过去的。
            ("color.tint", Color, &["", "#", "7aa2f7", "#7aa2f", "#7aa2f7a", "#7aa2fg", "#+aa2f7", "#中文", "蓝色", "None"]),
        ] {
            for val in wrong {
                assert_eq!(set(&TABLE, key, val), Err(Why::Value(kind)), "{key} = {val}");
            }
        }
        assert_eq!([MAX_ROWS.get(), BIG.get(), LONG.get(), SHOW.get(), TINT.get()], was);
        reset(&TABLE);
        assert_eq!([MAX_ROWS.get(), BIG.get(), LONG.get(), SHOW.get(), TINT.get()], [8, 7, 1800, 1, 0x7aa2f7]);
    }

    #[test]
    fn only_a_whole_name_is_a_name() {
        for key in ["", "a", "a.row", "a.rowss", "rows", "A.rows", "a.rows\nbig", "a.rows\n", "\n", "键😀"] {
            assert_eq!(set(&TABLE, key, "3"), Err(Why::Unknown), "{key:?}");
        }
    }

    /// 没有那么多的交回空的；第几个是算出来的，减过了头（绕成最大的数）也停得下来。
    #[test]
    fn a_name_past_the_end_is_empty_and_is_found_at_once() {
        for (names, want) in [("甲 乙 ", ["甲", "乙", ""]), ("甲 乙", ["甲", "乙", ""]), ("甲  乙", ["甲", "", "乙"]), ("", ["", "", ""])] {
            assert_eq!([0, 1, 2].map(|i| nth(names, ' ', i)), want, "{names:?}");
            assert_eq!([3, usize::MAX].map(|i| nth(names, ' ', i)), [""; 2], "{names:?}");
        }
    }

    #[test]
    fn a_test_only_sees_the_values_it_set_itself() {
        MAX_ROWS.set(30);
        std::thread::spawn(|| {
            assert_eq!(MAX_ROWS.get(), 8);
            MAX_ROWS.set(40);
        })
        .join()
        .unwrap();
        assert_eq!(MAX_ROWS.get(), 30);
    }
}
