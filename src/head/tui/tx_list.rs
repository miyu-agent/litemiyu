// 一张文案清单怎么写、字怎么存、怎么取。用 `include!` 引进来：主程序和配置程序各有各的清单，配置程序的字不进主程序。
// 标着 `dead_code` 的几样，配置程序用不到；整个文件不标，清单里哪一句没有人用，编译的时候会说。

/// 一句字，照现在用的语言取。
#[derive(Clone, Copy, PartialEq)]
pub struct T(u16);

/// 连着的几句：从第几句起、有几句。
#[derive(Clone, Copy)]
#[allow(dead_code)]
pub struct Few(u16, u16);

/// 列出有哪几种语言、哪几句。哪种语言少了一句，编不过，并且说是哪一句；多了一句，编译时说它没有用到。
/// 两组里 `;` 后面的是平常的会话不显示的，和报的错一起放在别处，不占内存（见 `split::apart`）；放错了只是多载入几 kB。
macro_rules! words {
    (@row $lang:ident { $($one:ident)* $(; $($far:ident)*)? } { $($few:ident { $($n:ident)* })* $(; $($rare:ident { $($m:ident)* })*)? } { $($fault:ident = $own:tt)* }) => {
        [$($lang::$one,)* $($($lang::$n,)*)* $($($lang::$far,)*)? $($($($lang::$m,)*)*)? $($lang::$fault,)*]
    };
    (@names { $($one:ident)* $(; $($far:ident)*)? } { $($few:ident { $($n:ident)* })* $(; $($rare:ident { $($m:ident)* })*)? } { $($fault:ident = $own:tt)* }) => {
        words!(@ids { $($one)* $($($far)*)? } { $($few { $($n)* })* $($($rare { $($m)* })*)? } { $($fault = $own)* } [$($one)* $($($n)*)* $($($far)*)? $($($($m)*)*)? $($fault)*]);
        /// 平常用的有几句，都排在前面。
        const USUAL: usize = [$(stringify!($one),)* $($(stringify!($n),)*)*].len();
    };
    (@ids { $($one:ident)* } { $($few:ident { $($n:ident)* })* } { $($fault:ident = $own:tt)* } [$($all:ident)*]) => {
        #[allow(non_camel_case_types, clippy::upper_case_acronyms)]
        #[repr(u16)]
        enum Id { $($all,)* End }
        $(pub const $one: T = T(Id::$one as u16);)*
        $(pub const $few: Few = { let all = [$(Id::$n as u16),*]; Few(all[0], all.len() as u16) };)*
        words!(@faults $($fault = $own)*);
        #[cfg(test)]
        pub const OWN: &[&str] = &[$($own),*];
        /// 每一句的名字，测试说错在哪一句用。
        #[cfg(test)]
        const NAMES: &[&str] = &[$(stringify!($all)),*];
        /// 编译时说错在哪一句用。
        const NO_ROOM: &[&str] = &[$(words!(@long $all)),*];
    };
    (@faults) => {};
    (@faults $($fault:ident = $own:tt)*) => {
        /// 程序自己报的错：英文原文（开头这一截）算出来的数，和给人看时换成的字。后面接着的（模型服务、系统的原话）照旧，见 `words::told`。
        pub const FAULTS: (&[u32], Few) = { let all = [$(Id::$fault as u16),*]; (&[$(words::key($own)),*], Few(all[0], all.len() as u16)) };
    };
    (@long $name:ident) => { concat!(stringify!($name), " 有一种语言的字超过 255 字节，或者里面有 `@`") };
    ({ $($lang:ident $locale:literal)* } $ones:tt $fews:tt $faults:tt) => {
        $(mod $lang;)*
        #[allow(non_camel_case_types, dead_code)]
        enum Lang { $($lang),* }
        /// 配置里怎么写，先后和 [`Lang`] 一样；写错了的时候说能写哪几个。
        const LANGS: &str = concat!($(stringify!($lang), "\n"),*);
        #[allow(dead_code)]
        pub const CHOICES: &str = concat!("\"auto\"" $(, " \"", stringify!($lang), "\"")*);
        #[allow(dead_code)]
        const LOCALES: &[&str] = &[$($locale),*];
        const WORDS: &[[&str; N]] = &[$(words!(@row $lang $ones $fews $faults)),*];
        words!(@names $ones $fews $faults);
    };
}

/// 一共几句。
const N: usize = Id::End as usize;
/// 每种语言从第 `from` 句到第 `to` 句，一共多少字节。
const fn room(from: usize, to: usize) -> usize {
    let (mut n, mut i) = (0, 0);
    while i < WORDS.len() * (to - from) {
        n += WORDS[i / (to - from)][from + i % (to - from)].len();
        i += 1;
    }
    n
}
/// 这几句接成一段，一种语言接着一种语言，和每一句有多长。不存指针：指针在起来的时候每一个都要改写，弄脏整页。
const fn pack<const LEN: usize, const COUNT: usize>(from: usize) -> ([u8; LEN], [u8; COUNT]) {
    let (mut all, mut lens, mut n, mut i) = ([0; LEN], [0; COUNT], 0, 0);
    while i < COUNT {
        let each = COUNT / WORDS.len();
        let (s, mut k) = (WORDS[i / each][from + i % each].as_bytes(), 0);
        while k < s.len() {
            // `@` 是 `fmt::fill` 的记号。
            if s.len() > 255 || s[k] == b'@' {
                panic!("{}", NO_ROOM[from + i % each]);
            }
            all[n] = s[k];
            (n, k) = (n + 1, k + 1);
        }
        lens[i] = s.len() as u8;
        i += 1;
    }
    (all, lens)
}
/// 一段字和里面每一句的长度。
type Pack<const LEN: usize, const COUNT: usize> = ([u8; LEN], [u8; COUNT]);
static NEAR: Pack<{ room(0, USUAL) }, { WORDS.len() * USUAL }> = pack(0);
#[crate::base::split::section(".rodata.cold")]
static FAR: Pack<{ room(USUAL, N) }, { WORDS.len() * (N - USUAL) }> = pack(USUAL);

/// `opt::LANGUAGE` 里存的：第几种语言乘二，跟着系统的再加这个。
#[allow(dead_code)]
const AUTO: u32 = 1;

impl T {
    /// 第 `lang` 种语言的这一句。
    #[inline(never)]
    fn of(self, lang: u32) -> &'static str {
        let i = self.0 as usize;
        let (all, lens, each, i): (&[u8], &[u8], _, _) = if i < USUAL { (&NEAR.0, &NEAR.1, USUAL, i) } else { (&FAR.0, &FAR.1, N - USUAL, i - USUAL) };
        let (mut at, mut end) = (0, 0);
        for &n in lens.iter().take(lang as usize * each + i + 1) {
            (at, end) = (end, end + n as usize);
        }
        // SAFETY: 长度是照每一句量的，切在两句中间；每一句都是 UTF-8。
        unsafe { core::str::from_utf8_unchecked(all.get(at..end).unwrap_or_default()) }
    }

    #[inline(never)]
    pub fn get(self) -> &'static str {
        self.of(opt::LANGUAGE.get() >> 1)
    }

    /// 里面的 `%` 依次换成 `args`，接在 `out` 后面。换进去的字里有 `%` 也照旧。
    #[inline(never)]
    pub fn put(self, args: &[Arg], out: &mut String) {
        self.fill(opt::LANGUAGE.get() >> 1, args, out);
    }

    /// 同 [`put`](T::put)，只有一个数。
    #[inline(never)]
    pub fn num(self, n: u64, out: &mut String) {
        self.put(&[Arg::N(n)], out);
    }

    /// 概要行的字（照旧版）：语言跟着系统的时候一律写英文，手动选了哪种照哪种。
    #[allow(dead_code)]
    #[inline(never)]
    pub fn brief(self, n: u64, out: &mut String) {
        let lang = opt::LANGUAGE.get();
        self.fill(if lang & AUTO != 0 { Lang::en as u32 } else { lang >> 1 }, &[Arg::N(n)], out);
    }

    #[inline(never)]
    fn fill(self, lang: u32, args: &[Arg], out: &mut String) {
        let mut form = self.of(lang);
        // 单数、复数只在这里挑：1 用头一段，别的用第二段；只有一段的取第几段都是它。有三种写法的语言在这里照 `lang` 分。
        if let [Arg::N(n), ..] = args {
            form = words::nth_part(form, (*n != 1) as usize);
        }
        out.push_str(&fmt::fill(form, args));
    }
}

#[allow(dead_code)]
impl Few {
    pub const fn at(self, i: usize) -> T {
        T(self.0 + i as u16)
    }

    pub const fn len(self) -> usize {
        self.1 as usize
    }
}
