//! 系统信任哪些根证书，在握手以前问好（macOS，见 [`crate::base::roots`]）。连 https 的时候才开始问，和解析域名、连接一起走，问好以前不握手；
//! 一个核心只问一次，几条连接共用。别的系统到验证的那一刻才读文件，这里什么都没有。

#[cfg(not(any(target_os = "macos", test)))]
pub use off::{Held, Trust};
#[cfg(any(target_os = "macos", test))]
pub use on::{Held, Trust};

#[cfg(not(any(target_os = "macos", test)))]
mod off {
    #[derive(Clone, Default)]
    pub struct Trust;
    #[derive(Clone, Default, Debug)]
    pub struct Held;

    impl Trust {
        #[inline(always)]
        pub fn ask(&self, _: bool) -> Held {
            Held
        }
    }

    impl Held {
        #[inline(always)]
        pub fn waits(&self) -> bool {
            false
        }
        #[inline(always)]
        pub fn each(&self, f: &mut dyn FnMut(&[u8])) -> bool {
            crate::base::fsx::certificates(f)
        }
    }
}

#[cfg(any(target_os = "macos", test))]
mod on {
    use std::sync::{Arc, Mutex, PoisonError};

    use crate::base::fsx;
    use crate::base::roots::{Asked, Now};

    /// 一个核心一份。
    #[derive(Clone, Default)]
    pub struct Trust {
        now: Arc<Mutex<Option<Arc<Asked>>>>,
        /// 测试里怎么问；没有写的照别的系统读文件。
        #[cfg(test)]
        fake: Option<fn() -> Arc<Asked>>,
    }

    /// 一条连接用的那一次。
    #[derive(Clone, Default)]
    pub struct Held {
        /// 没有的是不用问：明文的，或者人另外指定了证书的。
        asked: Option<Arc<Asked>>,
        waits: bool,
    }

    impl core::fmt::Debug for Held {
        fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
            f.write_str("Held")
        }
    }

    #[cfg(test)]
    impl Trust {
        /// 照 [`crate::base::roots::fake`] 答的。
        pub fn fake() -> Trust {
            Trust { fake: Some(crate::base::roots::fake::ask), ..Trust::default() }
        }
    }

    impl Trust {
        /// 要开一条连接，`tls` 是要加密的。还没有问过的、上次没有问成的、验不过的、问好太久了的，从这里开始问。
        pub fn ask(&self, tls: bool) -> Held {
            #[cfg(test)]
            let (own, ask) = match self.fake {
                Some(ask) => (false, ask),
                None => return Held::default(),
            };
            #[cfg(not(test))]
            let (own, ask) = (fsx::chosen(), crate::base::roots::ask);
            if !tls || own {
                return Held::default();
            }
            let mut now = self.now.lock().unwrap_or_else(PoisonError::into_inner);
            if !now.as_ref().is_some_and(|a| a.good()) {
                *now = Some(ask());
            }
            // 已经问好的没有人再来叫醒，不等。别的都等一次：没有问成的也会叫醒，由 [`Held::look`] 说为什么，不去握手。
            Held { asked: now.clone(), waits: now.as_ref().is_some_and(|a| a.now() != Now::Done) }
        }
    }

    impl Held {
        /// 看一眼问好了没有（[`Held::waits`]）；没有问成的，交回为什么、再试是不是也没有用。
        pub fn look(&mut self) -> Result<(), (&'static str, bool)> {
            let Some(asked) = self.asked.as_ref().filter(|_| self.waits) else { return Ok(()) };
            match asked.now() {
                Now::On => {}
                Now::Done => self.waits = false,
                Now::Late => return Err((super::LATE, false)),
                Now::Nothing => return Err((super::NONE, true)),
            }
            Ok(())
        }

        /// 还在等：不许握手，也不用替它等套接字。
        pub fn waits(&self) -> bool {
            self.waits
        }

        /// 信任的根证书，一张一张交给 `f`；没有的交回假。
        pub fn each(&self, f: &mut dyn FnMut(&[u8])) -> bool {
            match &self.asked {
                Some(asked) => asked.each(f),
                None => fsx::certificates(f),
            }
        }

        /// 对面的证书不受信任，见 [`Asked::doubt`]。
        pub fn doubt(&self) {
            if let Some(asked) = &self.asked {
                asked.doubt();
            }
        }
    }
}

/// 过了时限还没有问完。只有 macOS 上会说。
#[allow(dead_code)]
pub const LATE: &str = "reading the system's certificates timed out";
/// 一张都没有。
pub const NONE: &str = "no trusted root certificates were found; set SSL_CERT_FILE";

#[cfg(test)]
#[path = "trust_tests.rs"]
mod tests;
