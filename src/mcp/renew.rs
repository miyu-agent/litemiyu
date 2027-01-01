//! 续登录。两头：
//! - **帮手那一头**（[`Held`]、[`look`]）：手上的登录是哪一次的，什么时候该续；续是另起一份自己去办的，网络慢也不挡别的服务，办完它的 TLS、栈都还掉。
//! - **去办的那一头**（[`run`]）：拿着锁，重读一遍存着的：别的 `mi` 已经续过的就用它的；没有的才去续，**存好了才交回去**：
//!   续期令牌多半用一次就换，旧的再用，登录服务会当成被人偷了，把整个登录作废。帮手没了它也接着办完、存好。
//!
//! 登录服务可以一直不答，这里没有时限，靠人重新登录、退出登录来脱身：两头都隔一会儿看一眼存着的，换了、没了就不再等。锁是一个服务的一次登录一把（[`lock`]），
//! 不答的那一份拿着的是旧的，新的一次过期以后照样续得了。等锁的那几份，等着它们的帮手没了就退出，只有真的去续了的留下。
//!
//! 两头之间：参数是数据目录、服务的名称、手上的登录是照存着的哪一次来的；登录写进它的标准输入，不进参数、不进环境。回答在标准输出：头一行是
//! 怎么样了（[`SAVED`] 几种），第二行是为什么，后面是登录。
use std::ffi::CString;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::sync::Mutex;

use super::conf;
use super::oauth::{self, Login, Web};
use crate::base::fmt::{self, Arg::{N, S}, fill};
use crate::base::split::lean;
use crate::base::{ev, fsx, sys};
use crate::head::tui;

/// 续好了，存下了；存不下；登录作废了，要人重新登录；登录服务不认我们这个客户端，改好了配置还能续；这一次没有办成。
const SAVED: &str = "saved";
const LOOSE: &str = "loose";
const DEAD: &str = "dead";
const CLIENT: &str = "client";
const FAILED: &str = "failed";
/// 离过期还有多久就续，毫秒。刚续来不到这么久的不续：有的服务给的令牌本来就只有几十秒。
const EARLY: u64 = 30_000;
/// 等着的时候，隔多久看一眼存着的，毫秒。
pub const LOOK: u64 = 300;
/// 命令行上头一个词。
pub const WORD: &str = "renew";

/// 续来了、存不下的，和它们是照存着的哪一次来的：在帮手没了以前一直试着存。
static LOOSE_ONES: Mutex<Vec<(PathBuf, Login, String)>> = Mutex::new(Vec::new());

/// 存着登录的文件，在数据目录里的哪里。
pub const FILE: &str = "state/mcp/login.json";

#[cold]
pub fn file(root: &Path) -> PathBuf {
    root.join(FILE)
}

/// 续名叫 `name`、在 `round` 换来的那一次时拿着的锁，和 `at` 放在一起。照手上那一份起名，不照它是从存着的哪一次来的：以前存不下的，这中间存好了，
/// 别的 `mi` 就会拿同一个令牌来续，两边要拿同一把。那一次换掉以后再也不会回来，所以换掉它的人就删掉这个文件，不管还有没有人拿着。
#[cold]
pub fn lock(at: &Path, name: &str, round: &str) -> PathBuf {
    let round: String = round.chars().filter(char::is_ascii_digit).collect();
    at.with_file_name([name, ".", &round, ".lock"].concat())
}

/// 存着的、归这个名称和网址的那一次。读不了的交回为什么，不当成退出了。
#[cold]
pub fn stored(root: &Path, name: &str, url: &str) -> Result<Option<Login>, String> {
    let at = file(root);
    match oauth::load(&at) {
        Ok(all) => Ok(all.into_iter().find(#[cold] |l| l.name == name && l.url == url)),
        Err(e) => Err(odd("cannot read %: %", &at, &e)),
    }
}

/// `at` 读不了、写不了的为什么，说给 AI 听。
#[cold]
fn odd(how: &str, at: &Path, e: &std::io::Error) -> String {
    fill(how, &[S(&at.to_string_lossy()), S(&e.raw_os_error().map_or("its content is not valid. The user can correct the file, or delete it and log in to all MCP servers again".into(), fsx::strerror))])
}

/// `l` 换掉存着的 `base` 那一次。交回换了没有：已经不是那一次的（退出了，重新登录了）不换。
#[lean]
fn store(root: &Path, l: &Login, base: &str) -> std::io::Result<bool> {
    let mut done = false;
    oauth::rewrite(&file(root), &mut #[cold] |all| {
        let old = all.iter_mut().find(#[cold] |x| x.name == l.name && x.url == l.url && x.round == base);
        done = old.is_some();
        if let Some(x) = old {
            let wanted = core::mem::take(&mut x.wanted);
            *x = Login { wanted, ended: String::new(), ..l.clone() };
        }
    })?;
    if done {
        let _ = std::fs::remove_file(lock(&file(root), &l.name, base));
    }
    Ok(done)
}

/// 现在的登录，和它是照存着的哪一次来的。存不下的几个再试着存一遍，还不行的先用着。
#[lean]
pub fn look(root: &Path, name: &str, url: &str) -> Result<Option<(Login, String)>, String> {
    if let Ok(mut all) = LOOSE_ONES.lock() {
        all.retain(#[cold] |(root, l, base)| store(root, l, base).is_err());
        if let Some((_, l, base)) = all.iter().find(#[cold] |x| x.0 == root && x.1.name == name && x.1.url == url) {
            return Ok(Some((l.clone(), base.clone())));
        }
    }
    Ok(stored(root, name, url)?.map(#[cold] |l| {
        let base = l.round.clone();
        (l, base)
    }))
}

/// 要退出了：还没有存下的最后试一遍。交回是不是都存下了。
#[cold]
pub fn leave() -> bool {
    LOOSE_ONES.lock().is_ok_and(#[cold] |mut all| {
        all.retain(#[cold] |(root, l, base)| store(root, l, base).is_err());
        all.is_empty()
    })
}

/// 帮手手上的一个登录。
pub struct Held {
    pub l: Login,
    /// 是照存着的哪一次来的：存不下的那一份，比它手上的早一次。
    pub base: String,
    /// 登录服务说它作废了的，为什么；存着的换了以前不再去续。
    pub dead: String,
    /// 作废的是客户端，不是登录：人改好了 `client_secret` 就能续，所以下一次调用再试一次。
    pub again: bool,
    /// 正在续的那一份的标准输出，和已经收到的。
    pub from: Option<sys::Pipe>,
    got: Vec<u8>,
}

/// 续完了怎么样。
pub enum End {
    /// 好了；存不下的，为什么。
    Good(String),
    /// 没有续成：为什么。
    Bad(String),
}

impl Held {
    #[cold]
    pub fn new((l, base): (Login, String)) -> Held {
        let dead = if l.over() { l.ended.clone() } else { String::new() };
        Held { l, base, dead, again: false, from: None, got: Vec::new() }
    }

    /// 快要过期了，该先续再用。
    #[cold]
    pub fn due(&self) -> bool {
        let (now, of) = (fmt::now_ms(), #[cold] |s: &str| fmt::parse_u64(s));
        self.renews() && of(&self.l.until).is_some_and(#[cold] |t| t <= now + EARLY) && of(&self.l.round).is_none_or(#[cold] |t| t + EARLY <= now)
    }

    /// 续得了。
    #[cold]
    pub fn renews(&self) -> bool {
        self.dead.is_empty() && !self.l.refresh.is_empty()
    }

    /// 起一份自己去续；起不来的交回为什么。
    #[lean]
    pub fn start(&mut self, root: &Path) -> Result<sys::Fd, String> {
        let c = #[cold] |s: &str| CString::new(s).unwrap_or_default();
        let ((their_in, to), (from, their_out)) = std::io::pipe().and_then(#[cold] |a| Ok((a, std::io::pipe()?))).map_err(#[cold] |e| fsx::strerror(e.raw_os_error().unwrap_or(0)))?;
        let [their_in, to, from, their_out] = [their_in.into(), to.into(), from.into(), their_out.into()].map(#[cold] |p: sys::Pipe| p);
        let args = [c(WORD), c(&root.to_string_lossy()), c(&self.l.name), c(&self.base)];
        let args: Vec<&core::ffi::CStr> = args.iter().map(#[cold] |a| &**a).collect();
        let child = sys::spawn(&sys::own_exe(), &args, &#[cold] |_| true, &[], Some((c"/", [sys::raw(&their_in), sys::raw(&their_out), 0]))).map_err(fsx::strerror)?;
        // 不跟着帮手一起结束：续到一半的要存好。
        child.loose(false);
        drop(their_in);
        sys::write_all(sys::raw(&to), oauth::write(&mut [self.l.clone()]).as_bytes());
        let fd = sys::raw(&from);
        ev::nonblock(fd);
        (self.from, self.got) = (Some(from), Vec::new());
        Ok(fd)
    }

    /// 它说话了；说完了的交回怎么样。
    #[lean]
    pub fn hear(&mut self, root: &Path) -> Option<End> {
        let fd = self.from.as_ref().map(sys::raw)?;
        let mut buf = [0; 4096];
        match sys::read(fd, &mut buf) {
            n @ 1.. => {
                self.got.extend_from_slice(&buf[..n as usize]);
                return None;
            }
            n if n < 0 && fsx::errno() == sys::EAGAIN => return None,
            _ => {}
        }
        self.from = None;
        let said = String::from_utf8(core::mem::take(&mut self.got)).unwrap_or_default();
        let mut parts = said.splitn(3, '\n');
        let (how, why) = (parts.next().unwrap_or(""), parts.next().unwrap_or("").to_owned());
        let new = oauth::read(parts.next().unwrap_or("")).and_then(#[cold] |mut all| all.pop());
        match (how, new) {
            (SAVED, Some(l)) => {
                (self.base, self.l) = (l.round.clone(), l);
                Some(End::Good(String::new()))
            }
            (LOOSE, Some(l)) => {
                self.l = l;
                if let Ok(mut all) = LOOSE_ONES.lock() {
                    all.retain(#[cold] |x| (&*x.0, &x.1.name, &x.1.url) != (root, &self.l.name, &self.l.url));
                    all.push((root.into(), self.l.clone(), self.base.clone()));
                }
                Some(End::Good(why))
            }
            (DEAD | CLIENT, _) => {
                self.again = how == CLIENT;
                self.dead.clone_from(&why);
                Some(End::Bad(why))
            }
            _ => Some(End::Bad(if why.is_empty() { "the renewal ended without an answer".into() } else { why })),
        }
    }
}

/// 去办的那一头，`list` 是 [`WORD`] 后面的几个。
#[lean]
pub fn run(list: &[String]) -> i32 {
    sys::no_dump();
    // 说给 AI 听的，不随界面的语言。
    if let Some(en) = tui::tx::language("en") {
        crate::base::opt::store(&tui::opt::TABLE.now[tui::opt::LANGUAGE as usize], en);
    }
    let [root, name, base] = list else { return 2 };
    let (root, mut said) = (Path::new(root), String::new());
    let _ = std::io::stdin().lock().take(1 << 22).read_to_string(&mut said);
    let Some(mut l) = oauth::read(&said).and_then(#[cold] |mut all| all.pop()).filter(#[cold] |l| l.name == *name) else { return 2 };
    // 拿着锁到存好为止。锁不了的（目录写不进去）照样续。拿到以后要再看一遍：拿着它的那一份可能刚存好。
    let round = l.round.clone();
    let at = lock(&file(root), name, &round);
    let turn = std::fs::OpenOptions::new().write(true).create(true).truncate(false).open(&at);
    let (how, why) = loop {
        let mine = !turn.as_ref().is_ok_and(#[cold] |f| matches!(f.try_lock(), Err(std::fs::TryLockError::WouldBlock)));
        if let Some(end) = settled(root, &mut l, base) {
            break end;
        }
        if mine {
            break renew(root, &mut l, base);
        }
        // 等一会儿。等着这一份的没了的，不等了：还什么都没有做。管道写的一头不会能读，有动静就是对面关了。
        if sys::ready(sys::STDOUT, false, LOOK as i32) > 0 {
            return 0;
        }
    };
    // 存着的已经不是那一次了，它的锁没有人再要。还是更早的一次的，手上这一份没有换掉，锁留着。
    if stored(root, name, &l.url).is_ok_and(#[cold] |now| now.is_none_or(#[cold] |now| now.round != round && (now.round != *base || how == LOOSE))) {
        let _ = std::fs::remove_file(&at);
    }
    let why = oauth::one(&why);
    sys::write_all(sys::STDOUT, [how, "\n", &why, "\n", &oauth::write(&mut [l])].concat().as_bytes());
    0
}

const LEFT: &str = "the user has logged out";

/// 不用续、不能续的：别处已经续过、重新登录过了，退出了，作废了，读不了存着的（续来的没有地方存）。
#[lean]
fn settled(root: &Path, l: &mut Login, base: &str) -> Option<(&'static str, String)> {
    match stored(root, &l.name, &l.url) {
        Err(why) => Some((FAILED, why)),
        Ok(None) => Some((DEAD, LEFT.into())),
        // 存着的就是交来的这一份：它以前存不下，这中间存好了。
        Ok(Some(now)) if now.round != base && now.round != l.round => {
            *l = now;
            Some((SAVED, String::new()))
        }
        Ok(Some(now)) if now.over() => Some((DEAD, now.ended)),
        _ => None,
    }
}

/// `l` 续一次，`base` 是它照存着的哪一次来的。交回怎么样了、为什么。
#[lean]
fn renew(root: &Path, l: &mut Login, base: &str) -> (&'static str, String) {
    let mut client = l.client.clone();
    let of = #[cold] |name: &str| std::fs::read_to_string(root.join("config").join(name)).unwrap_or_default();
    if let Some(spec) = conf::read(&of("config.toml")).iter().find(#[cold] |s| s.name == l.name && s.url == l.url && s.client == client.id)
        && let Some((_, val)) = spec.secret.first()
    {
        match conf::value(val, &of("secrets.toml")) {
            Some(v) => client.secret = v,
            None => return (FAILED, "the key named by client_secret does not exist".into()),
        }
    }
    let shy = [&*l.refresh, &l.access];
    let ask = [("grant_type", "refresh_token"), ("refresh_token", &*l.refresh), ("resource", &l.resource)];
    let mut web = Web::new();
    let mut new = l.clone();
    let got = oauth::send(&mut web, &l.token_at, &client, &ask, &shy).and_then(#[cold] |body| oauth::fill_in(&mut new, &body, &shy).map_err(#[cold] |e| (String::new(), e)));
    match got {
        // RFC 6749 第 5.2 节：续期令牌、客户端不算数了，再试也一样。
        Err((code, why)) if matches!(&*code, oauth::OVER | "invalid_client" | "unauthorized_client") => {
            // 记下来，列表里看得出要重新登录；记不下的，下一个还会再试一次。
            let _ = oauth::rewrite(&file(root), &mut #[cold] |all| {
                all.iter_mut().filter(#[cold] |x| x.name == l.name && x.url == l.url && (x.round == base || x.round == l.round)).for_each(#[cold] |x| x.ended.clone_from(&why));
            });
            return (if code == oauth::OVER { DEAD } else { CLIENT }, why);
        }
        Err((_, why)) => return (FAILED, why),
        Ok(()) => {}
    }
    new.round = fill("%", &[N(fmt::now_ms())]);
    new.ended.clear();
    // 换来的先存好。目录正被别人锁着的，多等几遍。
    let mut done = Ok(false);
    for _ in 0..3 {
        done = store(root, &new, base).and_then(#[cold] |ok| if ok { Ok(true) } else { store(root, &new, &l.round) });
        if done.as_ref().err().and_then(std::io::Error::raw_os_error) != Some(sys::EAGAIN) {
            break;
        }
    }
    match done {
        Ok(true) => *l = new,
        // 这中间有人重新登录了，用那一次的；退出了的，刚续来的也还回去。
        Ok(false) => match stored(root, &l.name, &l.url) {
            Ok(Some(now)) => *l = now,
            Ok(None) => {
                let _ = oauth::revoke(&mut web, &new, &client);
                return (DEAD, LEFT.into());
            }
            Err(why) => return (FAILED, why),
        },
        Err(e) => {
            *l = new;
            return (LOOSE, odd("cannot write %: %", &file(root), &e));
        }
    }
    (SAVED, String::new())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn held(until: u64, round: u64) -> Held {
        let of = |n: u64| if n == 0 { String::new() } else { n.to_string() };
        let l = Login { name: "a".into(), url: "https://a/".into(), access: "at".into(), refresh: "rt".into(), until: of(until), round: of(round), ..Login::default() };
        let base = l.round.clone();
        Held::new((l, base))
    }

    #[test]
    fn a_login_is_renewed_a_little_before_it_ends() {
        let now = fmt::now_ms();
        // 快过期了；早就过期了；存的时候还没有记是哪一次的。
        assert!(held(now + 5_000, now - 60_000).due() && held(1, now - 60_000).due() && held(now + 5_000, 0).due());
        // 还早；没有说什么时候过期；刚续来的，本来就只管这么久。
        assert!(!held(now + 60_000, now - 60_000).due() && !held(0, now - 60_000).due() && !held(now + 5_000, now - 1_000).due());
        // 作废了的、没有续期令牌的，不去续。
        let (mut dead, mut bare) = (held(1, 1), held(1, 1));
        dead.dead = "gone".into();
        bare.l.refresh.clear();
        assert!(!dead.due() && !bare.due() && !dead.renews() && !bare.renews());
    }

    /// 等到锁以后重看一遍存着的：换过的用新的，自己以前没有存下、这中间存好了的接着续，作废了的不再去问。
    #[test]
    fn what_is_stored_decides_whether_to_renew() {
        let root = std::env::temp_dir().join(format!("settled-{}", std::process::id()));
        std::fs::create_dir_all(root.join("state/mcp")).unwrap();
        let put = |round: u64, ended: &str| oauth::rewrite(&file(&root), &mut |all| *all = vec![Login { ended: ended.into(), access: "stored".into(), ..held(1, round).l }]).unwrap();
        let ask = |round: u64, base: &str| {
            let mut l = held(1, round).l;
            let how = settled(&root, &mut l, base).map(|e| e.0);
            (how, l.access)
        };
        put(100, "");
        assert_eq!(ask(100, "100"), (None, "at".into()));
        assert_eq!(ask(90, "90"), (Some(SAVED), "stored".into()));
        assert_eq!(ask(100, "90"), (None, "at".into()));
        put(100, "invalid_grant: gone");
        assert_eq!(ask(100, "100").0, Some(DEAD));
        assert!(Held::new(look(&root, "a", "https://a/").unwrap().unwrap()).dead.starts_with("invalid_grant") && stored(&root, "a", "https://a/").unwrap().unwrap().stale());
        put(100, "invalid_client");
        assert_eq!(ask(100, "100").0, None);
        assert!(Held::new(look(&root, "a", "https://a/").unwrap().unwrap()).renews());
        std::fs::remove_dir_all(&root).unwrap();
    }

    /// 一次登录一把锁：旧的一次有人拿着，不碍着新的一次。
    #[test]
    fn each_login_has_its_own_lock() {
        let root = std::env::temp_dir().join(format!("locks-{}", std::process::id()));
        std::fs::create_dir_all(&root).unwrap();
        let open = |name: &str, round: &str| std::fs::File::create(lock(&root.join("login.json"), name, round)).unwrap();
        let old = open("a", "100");
        old.lock().unwrap();
        assert!(open("a", "100").try_lock().is_err());
        assert!(open("a", "200").try_lock().is_ok() && open("b", "100").try_lock().is_ok());
        std::fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn a_renewed_login_replaces_only_the_one_it_came_from() {
        let root = std::env::temp_dir().join(format!("renew-{}", std::process::id()));
        std::fs::create_dir_all(root.join("state/mcp")).unwrap();
        let mut old = held(1, 100).l;
        old.wanted = "write".into();
        oauth::rewrite(&file(&root), &mut |all| all.push(old.clone())).unwrap();
        let new = Login { access: "at-2".into(), round: "200".into(), ..held(9, 0).l };
        assert!(store(&root, &new, "100").unwrap());
        let (l, base) = look(&root, "a", "https://a/").unwrap().unwrap();
        // 服务要过的范围留着，要重新登录才给得了。
        assert_eq!((&*l.access, &*base, &*l.wanted), ("at-2", "200", "write"));
        assert!(!store(&root, &old, "100").unwrap() && look(&root, "a", "https://a/").unwrap().unwrap().0.access == "at-2");
        assert!(look(&root, "a", "https://b/").unwrap().is_none() && look(&root, "b", "https://a/").unwrap().is_none());
        // 这中间重新登录过的，续来的不盖掉它；它的锁也留着。
        let (mine, gone) = (lock(&file(&root), "a", "200"), lock(&file(&root), "a", "100"));
        [&mine, &gone].into_iter().for_each(|f| std::fs::write(f, "").unwrap());
        let late = Login { access: "at-late".into(), round: "300".into(), ..held(9, 0).l };
        assert!(!store(&root, &late, "100").unwrap() && look(&root, "a", "https://a/").unwrap().unwrap().0.access == "at-2");
        assert!(mine.exists() && gone.exists());
        assert!(store(&root, &late, "200").unwrap() && !mine.exists() && gone.exists());
        // 读不懂的，不是退出了，也不写回去。
        std::fs::write(file(&root), "{\"logins\":[").unwrap();
        assert!(look(&root, "a", "https://a/").is_err_and(|e| e.contains("login.json: its content is not valid")) && store(&root, &new, "300").is_err());
        let mut l = late.clone();
        assert!(matches!(settled(&root, &mut l, "300"), Some((FAILED, _))));
        assert_eq!(std::fs::read_to_string(file(&root)).unwrap(), "{\"logins\":[");
        std::fs::remove_file(file(&root)).unwrap();
        assert!(!store(&root, &new, "200").unwrap() && look(&root, "a", "https://a/").unwrap().is_none());
    }
}
