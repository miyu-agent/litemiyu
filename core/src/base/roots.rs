//! macOS 信任的根证书：系统把它们记在信任设置里，要经 Security 框架问。在对话的进程里问一次，会留下 3.9 MB 还不回去（旧版量过），所以另起一份本程序
//! 去问，问完就退。框架用到时才打开：链接时写上的，进程一起来就多占 0.5 MB。
//!
//! 问一次平常不到 100 毫秒，系统管证书的服务不答话时要很久，所以主线程不等它：起好了交给一条用完就退的线程看着，问好了叫醒事件循环
//! （[`ev::LANDED`]，同解析域名的）。起不来、说了一半的（程序开着时被更新，旧的文件没有了），那条线程就在本进程里问：照样认人的设置，
//! 只是那 3.9 MB 会留下。怎样都不改信别的来源：人不信任的又算数了，还看不出来。
//!
//! 问来的证书一张一张挨着放：四个字节的长度，后面跟着它（DER），长度是 0 的收尾；服务不答话的，整份只有四个 0xff。起来的那一份写到标准输出，
//! 接着的是一份没有名字的文件，不占内存；在本进程里问来的放在内存里：多半是盘满了，写不成文件。

#[cfg(target_os = "macos")]
use std::ffi::{CStr, c_char, c_void};
use std::fs::File;
use std::io::{BufReader, Read};
use std::os::unix::fs::FileExt;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering::Relaxed};
use std::sync::{Arc, OnceLock};

#[cfg(target_os = "macos")]
use super::mac as libc;
#[cfg(target_os = "macos")]
use super::split::boot;
#[cfg(target_os = "macos")]
use super::names;
use super::split::lean;
use super::{door, ev, fmt, sys};

/// 起来的那一份的第二个参数。
#[cfg(target_os = "macos")]
const ASK: &CStr = c"roots";
/// 等它至多多少毫秒：再慢就是系统管证书的服务不答话了。
#[cfg(target_os = "macos")]
const WAIT_MS: i32 = 10_000;
/// 它自己至多活多少秒：等它的没了，也不会一直留着。
#[cfg(target_os = "macos")]
const LIFE_S: u32 = 15;
/// 看着它的那条线程的栈。在本进程里问的时候，苹果的框架在这里跑，照系统给别的线程的大小；没碰到的页不占内存。
const STACK: usize = 512 * 1024;
/// 问好了多少毫秒以后，新的连接另问：界面常常开着好几天，人新标的「永不信任」不能等到重新启动才认。
const FRESH_MS: u64 = 10 * 60_000;

/// 程序的 `main` 认得的那个参数；没有的是别的程序，再起一份不知道会做什么，就在这个进程里问。
#[cfg(target_os = "macos")]
static WORD: OnceLock<&'static CStr> = OnceLock::new();

/// [`super::guard::attend`] 的一部分：[`again`] 起的（没有环境变量，参数是 `word`、问什么）去问，问完交回真，该退出了；别的记下 `word`。
#[cfg(target_os = "macos")]
#[boot]
pub fn attend(word: &'static CStr) -> bool {
    // SAFETY: 参数和环境变量是系统起它的时候放好的，一直在。
    let args: Vec<&CStr> = unsafe {
        let all = core::slice::from_raw_parts(*libc::_NSGetArgv(), *libc::_NSGetArgc() as usize);
        if (*sys::environ).is_null() { all.iter().skip(1).map(|&a| CStr::from_ptr(a)).collect() } else { Vec::new() }
    };
    let all = match wanted(&args, word) {
        Some(Want::Roots) => {
            // 框架自己往标准错误上写的不要。
            // SAFETY: 都是自己这个进程的描述符。
            unsafe { libc::dup2(sys::STDIN, sys::STDERR) };
            sys::alarm(LIFE_S);
            gather(on::trusted).unwrap_or_else(|silent| if silent { SILENT.to_vec() } else { Vec::new() })
        }
        Some(Want::Names(host)) => names::answer(host),
        None => {
            _ = WORD.set(word);
            return false;
        }
    };
    sys::write_all(sys::STDOUT, &all);
    true
}

/// 起来的那一份去问什么：信任哪些根证书，或者一个名字的地址。
#[cfg(target_os = "macos")]
#[cfg_attr(test, derive(Debug, PartialEq))]
enum Want<'a> {
    Roots,
    Names(&'a CStr),
}

/// 照参数（不算程序名）认。多一个、少一个、不认得的都不是：往下当平常的命令行，那里也不认得 `word`，说一句就退出，退出码不是 0，起它的那边当作没有问到。
#[cfg(target_os = "macos")]
fn wanted<'a>(args: &[&'a CStr], word: &CStr) -> Option<Want<'a>> {
    match *args {
        [w, ask] if w == word && ask == ASK => Some(Want::Roots),
        [w, ask, host] if w == word && ask == names::ASK => Some(Want::Names(host)),
        _ => None,
    }
}

/// 起它的时候给的参数，[`wanted`] 认的就是它。
#[cfg(target_os = "macos")]
fn call<'a>(word: &'a CStr, ask: &[&'a CStr]) -> Vec<&'a CStr> {
    [&[word], ask].concat()
}

/// 再起一份本程序去问系统：参数是程序认得的那个和 `ask`，环境是空的，标准流接 `to` 里的三个。哪条线程上都能叫。
#[cfg(target_os = "macos")]
#[lean]
pub fn again(ask: &[&CStr], to: [sys::Fd; 3]) -> Option<sys::Child> {
    sys::spawn_with(&sys::own_exe(), &call(WORD.get()?, ask), &[], Some((c"/", to))).ok()
}

/// 起来的那一份写它，说的是服务不答话：再在本进程里问一次也一样。
const SILENT: [u8; 4] = [0xff; 4];

/// 系统答成什么样。
#[derive(PartialEq, Eq, Debug)]
pub enum Got {
    /// 说完了。
    All,
    /// 管证书的服务不答话。
    Silent,
    /// 问不出来，或者一张都没有。
    None,
}

/// 问来的。
enum Said {
    File(File),
    Here(Vec<u8>),
    /// 过了时限还没有问完。
    Late,
    /// 问不出来，或者一张都没有。
    Nothing,
}

/// 问一次系统信任哪些根证书。
#[derive(Default)]
pub struct Asked {
    said: OnceLock<Said>,
    /// 什么时候问好的（[`fmt::mono_ms`]）；先写它，再写 `said`。
    at: AtomicU64,
    /// 有一张证书照这一份验不过，见 [`Asked::doubt`]。
    doubt: AtomicBool,
}

/// 问得怎么样了。
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Now {
    On,
    Done,
    Late,
    Nothing,
}

impl Asked {
    pub fn now(&self) -> Now {
        match self.said.get() {
            None => Now::On,
            Some(Said::File(_) | Said::Here(_)) => Now::Done,
            Some(Said::Late) => Now::Late,
            Some(Said::Nothing) => Now::Nothing,
        }
    }

    /// 信任的根证书，一张一张交给 `f`；没有问到的、读到一半出错的交回假。
    #[lean]
    pub fn each(&self, f: &mut dyn FnMut(&[u8])) -> bool {
        match self.said.get() {
            Some(Said::File(file)) => whole(file, f),
            Some(Said::Here(all)) => hear(&mut &all[..], f).is_some(),
            _ => false,
        }
    }

    /// 有一张证书照这一份验不过：人可能正要去改信任设置，下一次另问。
    #[cold]
    pub fn doubt(&self) {
        self.doubt.store(true, Relaxed);
    }

    /// 还能给下一条连接用：正在问的，和问到了、没有起疑、也没有放得太久的。
    pub fn good(&self) -> bool {
        match self.now() {
            Now::On => true,
            Now::Done => !self.doubt.load(Relaxed) && fmt::mono_ms().wrapping_sub(self.at.load(Relaxed)) < FRESH_MS,
            Now::Late | Now::Nothing => false,
        }
    }

    fn tell(&self, said: Said) {
        self.at.store(fmt::mono_ms(), Relaxed);
        _ = self.said.set(said);
    }
}

/// 开始问。好了会叫醒事件循环（[`ev::LANDED`]）。
#[cfg(target_os = "macos")]
#[cold]
pub fn ask() -> Arc<Asked> {
    use std::os::fd::AsRawFd;
    let file = super::fsx::nameless(std::path::Path::new("")).ok();
    let child = file.as_ref().and_then(|file| again(&[ASK], [0, file.as_raw_fd(), file.as_raw_fd()]));
    begin(child.zip(file), WAIT_MS, on::trusted)
}

/// 怎么问系统：一张一张交给它。没有说完的，已经说了的也不作数。
type Here = fn(&mut dyn FnMut(&[u8])) -> Got;

/// 交给线程的。
struct Job {
    asked: Arc<Asked>,
    child: Option<(sys::Child, File)>,
    ms: i32,
    here: Here,
}

/// 看着 `child`，它写的在旁边的文件里；它起不来的、没有说完的，用 `here` 问。等它至多 `ms` 毫秒。
#[lean]
fn begin(child: Option<(sys::Child, File)>, ms: i32, here: Here) -> Arc<Asked> {
    let asked = Arc::new(Asked::default());
    let job = Box::into_raw(Box::new(Job { asked: asked.clone(), child, ms, here })).cast();
    if !sys::thread(run, job, STACK) {
        // 起不了线程：就地等。
        run(job);
    }
    asked
}

extern "C" fn run(job: *mut core::ffi::c_void) -> *mut core::ffi::c_void {
    // SAFETY: [`begin`] 交来的那一份，只收这一次。
    let Job { asked, child, ms, here } = *unsafe { Box::from_raw(job.cast::<Job>()) };
    asked.tell(wait(child, ms).unwrap_or_else(|| match gather(here) {
        Ok(all) => Said::Here(all),
        Err(true) => Said::Late,
        Err(false) => Said::Nothing,
    }));
    drop(asked);
    ev::poke();
    core::ptr::null_mut()
}

/// 等它问完；没有起来的、没有说完的是 `None`。到了时限的，丢掉它就是结束它。
#[lean]
fn wait(child: Option<(sys::Child, File)>, ms: i32) -> Option<Said> {
    let (mut child, file) = child?;
    if sys::ready(sys::raw(&door::farewell(child.id())?), false, ms) == 0 {
        return Some(Said::Late);
    }
    child.wait(0);
    let mut head = [0; 5];
    if matches!(file.read_at(&mut head, 0), Ok(4)) && head.starts_with(&SILENT) {
        return Some(Said::Late);
    }
    whole(&file, &mut #[cold] |_| ()).then_some(Said::File(file))
}

/// 问来的接成一串，写法见文件开头；没有问到的，交回是不是服务不答话。
#[lean]
fn gather(from: Here) -> Result<Vec<u8>, bool> {
    let mut all = Vec::new();
    let got = from(&mut |der| {
        all.extend_from_slice(&(der.len() as u32).to_le_bytes());
        all.extend_from_slice(der);
    });
    match got {
        Got::All => Ok([&all[..], &[0; 4]].concat()),
        Got::Silent => Err(true),
        Got::None => Err(false),
    }
}

/// 从头读一份文件，几条连接共用它，各读各的；没有收尾的交回假。
#[lean]
fn whole(file: &File, f: &mut dyn FnMut(&[u8])) -> bool {
    struct At<'a>(&'a File, u64);
    impl Read for At<'_> {
        fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
            self.0.read_at(buf, self.1).inspect(|&n| self.1 += n as u64)
        }
    }
    hear(&mut BufReader::with_capacity(4096, At(file, 0)), f).is_some()
}

/// 读问来的一串；没有收尾的是 `None`。
#[lean]
fn hear(from: &mut dyn Read, f: &mut dyn FnMut(&[u8])) -> Option<()> {
    let mut der = Vec::new();
    loop {
        let mut len = [0; 4];
        from.read_exact(&mut len).ok()?;
        // 一张证书没有这么大。
        let len = Some(u32::from_le_bytes(len)).filter(|&n| n <= 1 << 20)?;
        if len == 0 {
            return Some(());
        }
        der.resize(len as usize, 0);
        from.read_exact(&mut der).ok()?;
        f(&der);
    }
}

/// 信任设置里的一条，和连网站有关的几样。
struct Rule {
    /// 管网站：写明是网站的，或者没有写用处的。
    web: bool,
    /// 只对一个主机名、一个程序、一种用法说的，看得出来，但不知道是不是说的这一次。
    narrow: bool,
    /// `kSecTrustSettingsResult`：没有写的是 [`ROOT`]。
    how: i64,
}

// 说信它（自己签的、别人签的）、不信它。还有一种 4 是没有说，只用来写允许哪种错误。
const ROOT: i64 = 1;
const AS_ROOT: i64 = 2;
const DENY: i64 = 3;

/// 一处信任设置里给一张证书写的几条，说的是信不信它当网站的根证书；没有说到的是 `None`，要看下一处。
///
/// 照苹果的判法（`SecTrustSettings.h`，`TrustSettings.cpp` 的 `evaluateCert`）：一条都没有写的是总是信任；有写的，从上往下头一条对得上、又说了信不信的算；
/// 都对不上的，这一处当没有说。限定了范围的不去核对范围：说信它的不算，说不信的照算。
#[lean]
fn verdict(rules: &[Rule]) -> Option<bool> {
    if rules.is_empty() {
        return Some(true);
    }
    rules.iter().filter(|r| r.web).find_map(|r| match r.how {
        ROOT | AS_ROOT if !r.narrow => Some(true),
        DENY => Some(false),
        _ => None,
    })
}

/// 用户、管理员、系统：信任设置的三处，照这个先后。
const PLACES: u32 = 3;
/// `errSecIO`：框架自己等了五秒，管证书的服务没有答话。
const NO_ANSWER: i32 = -36;

/// 三处合起来信哪些，交给 `f`：同一张证书，头一处说到它的算。`ask` 去问一处，每一张交来它的内容和 [`verdict`]，交回系统的错误号。
///
/// 服务不答话的，整次不算。别的错误都当那一处没有说，和苹果自己一样：一处坏了，别的几处照用；人在坏了的那一处写的「永不信任」这时
/// 看不到。圈起来的程序根本连不上那个服务的，macOS 26 上三处都是空的，系统自带的也问不到，要写 `SSL_CERT_FILE`。
///
/// 有一张交来的内容是空的，整次也不算：认不出是哪一张，说的要是不信它，后面几处就漏掉了。
#[lean]
fn merge(ask: &mut dyn FnMut(u32, &mut dyn FnMut(&[u8], Option<bool>)) -> i32, f: &mut dyn FnMut(&[u8])) -> Got {
    let (mut seen, mut any, mut lost): (Vec<Vec<u8>>, _, _) = (Vec::new(), false, false);
    for place in 0..PLACES {
        let rc = ask(place, &mut |der, said| {
            lost |= der.is_empty();
            let Some(trust) = said else { return };
            if seen.iter().any(|had| had == der) {
                return;
            }
            seen.push(der.to_vec());
            if trust {
                any = true;
                f(der);
            }
        });
        if rc == NO_ANSWER {
            return Got::Silent;
        }
    }
    if any && !lost { Got::All } else { Got::None }
}

#[cfg(target_os = "macos")]
mod on {
    use super::*;

    type Ref = *const c_void;

    /// Copy、Create 交来的一个对象，丢掉时放掉。
    struct Own(Ref, unsafe extern "C" fn(Ref));

    impl Drop for Own {
        fn drop(&mut self) {
            if !self.0.is_null() {
                // SAFETY: 归这里的一个引用，只放这一次。
                unsafe { (self.1)(self.0) };
            }
        }
    }

    /// 问系统三处的信任设置，见 [`merge`]。没有设过的一处交回 `errSecNoTrustSettings`，一张都没有。
    #[lean]
    pub fn trusted(f: &mut dyn FnMut(&[u8])) -> Got {
        const UTF8: u32 = 0x0800_0100;
        const INT64: isize = 4;
        macro_rules! from {
            ($lib:expr, $name:literal, fn($($arg:ty),*) $(-> $ret:ty)?) => {
                match libc::dlsym($lib, $name.as_ptr()) {
                    f if f.is_null() => return Got::None,
                    f => core::mem::transmute::<*mut c_void, unsafe extern "C" fn($($arg),*) $(-> $ret)?>(f),
                }
            };
        }
        // SAFETY: 签名照系统的头文件（Security/SecTrustSettings.h、SecCertificate.h，CoreFoundation）；对象都活到用完，Get 来的不放，别的由 `Own` 放。
        unsafe {
            let [security, core] = [c"/System/Library/Frameworks/Security.framework/Security", c"/System/Library/Frameworks/CoreFoundation.framework/CoreFoundation"].map(|path| libc::dlopen(path.as_ptr(), libc::RTLD_LAZY | libc::RTLD_LOCAL));
            let certificates = from!(security, c"SecTrustSettingsCopyCertificates", fn(u32, *mut Ref) -> i32);
            let settings = from!(security, c"SecTrustSettingsCopyTrustSettings", fn(Ref, u32, *mut Ref) -> i32);
            let data = from!(security, c"SecCertificateCopyData", fn(Ref) -> Ref);
            let count = from!(core, c"CFArrayGetCount", fn(Ref) -> isize);
            let at = from!(core, c"CFArrayGetValueAtIndex", fn(Ref, isize) -> Ref);
            let bytes = from!(core, c"CFDataGetBytePtr", fn(Ref) -> *const u8);
            let len = from!(core, c"CFDataGetLength", fn(Ref) -> isize);
            let get = from!(core, c"CFDictionaryGetValue", fn(Ref, Ref) -> Ref);
            let number = from!(core, c"CFNumberGetValue", fn(Ref, isize, *mut c_void) -> u8);
            let text = from!(core, c"CFStringCreateWithCString", fn(Ref, *const c_char, u32) -> Ref);
            let equal = from!(core, c"CFEqual", fn(Ref, Ref) -> u8);
            let release = from!(core, c"CFRelease", fn(Ref));
            let key = |s: &CStr| Own(text(core::ptr::null(), s.as_ptr(), UTF8), release);
            let [name, policy, result, ssl] = [c"kSecTrustSettingsPolicyName", c"kSecTrustSettingsPolicy", c"kSecTrustSettingsResult", c"sslServer"].map(key);
            let limits = [c"kSecTrustSettingsPolicyString", c"kSecTrustSettingsApplication", c"kSecTrustSettingsKeyUsage"].map(key);
            let copy = |ask: &dyn Fn(*mut Ref) -> i32| {
                let mut got = core::ptr::null();
                let rc = ask(&mut got);
                (Own(got, release), rc)
            };
            let items = |all: &Own| (0..if all.0.is_null() { 0 } else { count(all.0) }).map(|i| at(all.0, i)).collect::<Vec<Ref>>();
            let mut place = |place: u32, each: &mut dyn FnMut(&[u8], Option<bool>)| {
                let (all, rc) = copy(&|to| certificates(place, to));
                for one in items(&all) {
                    let (set, rc) = copy(&|to| settings(one, place, to));
                    let der = Own(data(one), release);
                    if der.0.is_null() {
                        each(&[], None);
                        continue;
                    }
                    let rule = |one: Ref| {
                        let has = |key: &Own| !get(one, key.0).is_null();
                        // 写了、但是读不出来的，当是不信。
                        let mut how = if has(&result) { DENY } else { ROOT };
                        if has(&result) {
                            number(get(one, result.0), INT64, (&raw mut how).cast());
                        }
                        // 写了用处、没有写它叫什么的，看不出是不是网站。
                        Rule { web: !has(&name) || equal(get(one, name.0), ssl.0) != 0, narrow: limits.iter().any(has) || has(&policy) && !has(&name), how }
                    };
                    // 这一张的设置读不出来的，当是不信它。
                    let said = if rc != 0 || set.0.is_null() { Some(false) } else { verdict(&items(&set).into_iter().map(rule).collect::<Vec<_>>()) };
                    each(core::slice::from_raw_parts(bytes(der.0), len(der.0) as usize), said);
                }
                rc
            };
            merge(&mut place, f)
        }
    }
}

/// 测试里代替系统：问了几次、什么时候答、答什么都由测试定。一条测试一份，跟着它的线程。
#[cfg(test)]
pub mod fake {
    use super::*;
    use std::cell::{Cell, RefCell};

    #[derive(Clone, Copy)]
    pub enum What {
        Told(&'static [&'static [u8]]),
        Late,
        Nothing,
    }

    thread_local! {
        static ALL: RefCell<Vec<Arc<Asked>>> = const { RefCell::new(Vec::new()) };
        /// 有的话，问的当场就这样答了（起不了线程的，就地问）。
        static AT_ONCE: Cell<Option<What>> = const { Cell::new(None) };
    }

    /// 关着的门：[`Door::open`] 以前一直没有答。
    pub struct Door;

    pub fn shut() -> Door {
        ALL.take();
        AT_ONCE.take();
        Door
    }

    /// 从这里起，一问就有答案。
    pub fn at_once(what: What) {
        AT_ONCE.set(Some(what));
    }

    /// 最近问好的那一次，当成是 `ms` 毫秒以前问好的。
    pub fn older(ms: u64) {
        ALL.with_borrow(|all| all.last().unwrap().at.fetch_sub(ms, Relaxed));
    }

    pub fn ask() -> Arc<Asked> {
        let one = Arc::new(Asked::default());
        ALL.with_borrow_mut(|all| all.push(one.clone()));
        if let Some(what) = AT_ONCE.get() {
            Door.open(what);
        }
        one
    }

    /// 问过几次。
    pub fn asked() -> usize {
        ALL.with_borrow(Vec::len)
    }

    impl Door {
        /// 还没有答的都这样答，叫醒事件循环。
        pub fn open(&self, what: What) {
            ALL.with_borrow(|all| {
                for one in all.iter().filter(|a| a.now() == Now::On) {
                    one.tell(match what {
                        What::Told(ders) => {
                            let mut said: Vec<u8> = Vec::new();
                            ders.iter().for_each(|der| said.extend([&(der.len() as u32).to_le_bytes()[..], der].concat()));
                            said.extend([0; 4]);
                            Said::Here(said)
                        }
                        What::Late => Said::Late,
                        What::Nothing => Said::Nothing,
                    });
                }
            });
            ev::poke();
        }
    }
}

#[cfg(test)]
#[path = "roots_tests.rs"]
mod tests;
