//! 几个按位的标记（修饰键、键的状态），照 crossterm 用的 `bitflags` 的那几样写法：`|`、`-`、`contains`、`intersects`……
//! 不为它另加依赖。

/// 造一个按位标记的类型：`flags!(名字 { 常量 = 位; … })`。
macro_rules! flags {
    ($(#[$meta:meta])* $name:ident { $($(#[$doc:meta])* $flag:ident = $bits:expr;)* }) => {
        $(#[$meta])*
        #[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Hash)]
        pub struct $name(u8);

        // 一套写法每种标记都给全，不是每种都用到每一样。
        #[allow(dead_code)]
        impl $name {
            $($(#[$doc])* pub const $flag: Self = Self($bits);)*

            /// 一样都没有。
            pub const fn empty() -> Self {
                Self(0)
            }

            /// 按位的值。
            pub const fn bits(self) -> u8 {
                self.0
            }

            /// 一样都没有。
            pub const fn is_empty(self) -> bool {
                self.0 == 0
            }

            /// `other` 的每一样都有。
            pub const fn contains(self, other: Self) -> bool {
                self.0 & other.0 == other.0
            }

            /// `other` 里有一样有。
            pub const fn intersects(self, other: Self) -> bool {
                self.0 & other.0 != 0
            }

            /// 加上 `other`。
            pub fn insert(&mut self, other: Self) {
                self.0 |= other.0;
            }

            /// 去掉 `other`。
            pub fn remove(&mut self, other: Self) {
                self.0 &= !other.0;
            }

            /// `on` 是真的加上 `other`，假的去掉。
            pub fn set(&mut self, other: Self, on: bool) {
                if on {
                    self.insert(other);
                } else {
                    self.remove(other);
                }
            }
        }

        impl std::ops::BitOr for $name {
            type Output = Self;
            fn bitor(self, other: Self) -> Self {
                Self(self.0 | other.0)
            }
        }

        impl std::ops::BitOrAssign for $name {
            fn bitor_assign(&mut self, other: Self) {
                self.0 |= other.0;
            }
        }

        impl std::ops::BitAnd for $name {
            type Output = Self;
            fn bitand(self, other: Self) -> Self {
                Self(self.0 & other.0)
            }
        }

        /// 去掉 `other` 的那几样（同 `bitflags` 的 `-`）。
        impl std::ops::Sub for $name {
            type Output = Self;
            fn sub(self, other: Self) -> Self {
                Self(self.0 & !other.0)
            }
        }

        /// 同 `bitflags` 的写法：`名字(A | B)`，空的 `名字(0x0)`。
        impl std::fmt::Debug for $name {
            fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                write!(f, "{}(", stringify!($name))?;
                let mut first = true;
                $(
                    if $bits != 0 && self.contains(Self::$flag) {
                        if !first {
                            f.write_str(" | ")?;
                        }
                        first = false;
                        f.write_str(stringify!($flag))?;
                    }
                )*
                if first {
                    write!(f, "{:#x}", self.0)?;
                }
                f.write_str(")")
            }
        }
    };
}

pub(super) use flags;
