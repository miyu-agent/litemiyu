//! `mi mcp`：列出几个服务登录了没有，`login`、`logout`。给人在终端里用，字照界面的语言（[`say`]）。办完就退出，不经过帮手。
//!
//! 配置程序的 MCP 页也用这一套：`--rows` 是它要的几行，见 [`rows`]；`--said` 写在 `login`、`logout` 前面，最后说的一句写进标准错误（配置程序接着的管道），
//! 不管成没成，不印在终端里。
//!
//! 登录：在 `127.0.0.1` 上等浏览器转回来，同一个时候也从标准输入收人贴进来的网址，先到的算。没有时限，`Ctrl+C` 就是不登了：这以前什么都没有存。
use std::io::{BufRead, Read, Write};
use std::net::{Ipv4Addr, TcpListener, TcpStream};
use std::path::PathBuf;
use std::sync::{Arc, Condvar, Mutex, PoisonError};

use super::conf::{self, Spec};
use super::oauth::{self, Client, Login, Web, one, put};
use super::{book, clean, renew, say, serve};
use crate::base::fmt::{self, Arg::{N, S}, fill};
use crate::base::opt::{nth, store};
use crate::base::split::lean;
use crate::base::sys;
use crate::core::written;
use crate::head::{env, line, tui};

/// 登录服务转回来的路径，说明文件里登记的就是它。
const BACK: &str = "/callback";
/// 浏览器的一个请求最多看多少个字节。
const ASK: u64 = 64 << 10;
/// 交给配置程序的一句最多多少个字。
const SAID: usize = 4000;
/// 另几条线程的栈。
const STACK: usize = 128 << 10;

/// 办完交回退出码。
#[lean]
pub fn run(list: &[String]) -> i32 {
    // 令牌、密钥都在内存里。
    sys::no_dump();
    let conf = read("config.toml");
    tui::tx::follow_system();
    if let Some(lang) = written(&conf, "ui.language").and_then(#[cold] |v| tui::tx::language(&v)) {
        store(&tui::opt::TABLE.now[tui::opt::LANGUAGE as usize], lang);
    }
    let all = conf::read(&conf);
    let all_words: Vec<&str> = list.iter().map(#[cold] |w| &**w).collect();
    let (told, words) = if let ["--said", rest @ ..] = &all_words[..] { (true, rest) } else { (false, &all_words[..]) };
    let done = match *words {
        [] => Ok(show(&all)),
        ["--rows"] => Ok(rows(&all)),
        ["login", name] if !name.starts_with('-') => login(&all, name, &conf),
        ["logout", name] if !name.starts_with('-') => logout(&all, name),
        _ => {
            let page = (0..say::USAGE.len()).fold(String::new(), #[cold] |s, i| s + say::USAGE.at(i).get() + "\n");
            let help = words.iter().any(#[cold] |w| matches!(*w, "--help" | "-h"));
            sys::write_all(if help { sys::STDOUT } else { sys::STDERR }, page.as_bytes());
            return if help { 0 } else { 2 };
        }
    };
    if told {
        let (said, code) = match done {
            Ok(said) if said.is_empty() => (put(say::LEFT, &[S(words[1])]), 0),
            Ok(said) => (said, 0),
            Err(why) => (why, 1),
        };
        // 那边等它退出才来收：管道里放得下的才写。
        sys::write_all(sys::STDERR, book::head(&said, SAID).as_bytes());
        return code;
    }
    match done {
        Ok(said) => {
            tell(&said);
            0
        }
        Err(why) => {
            line::note(concat!(own!(), ": "), &[&why]);
            1
        }
    }
}

/// 配置目录里的一个文件；没有的是空的。
#[cold]
fn read(name: &str) -> String {
    env::beside(name).and_then(#[cold] |f| std::fs::read_to_string(f).ok()).unwrap_or_default()
}

/// 登录了的几个存在哪里。会话起的命令看不到数据目录在哪，照会话的目录数，同 [`env::beside`]。
#[cold]
fn kept() -> PathBuf {
    let state = env::session().and_then(#[cold] |d| super::place(&d, "state")).or_else(env::state_dir);
    state.unwrap_or_default().join("mcp/login.json")
}

/// 存过的工具清单不算数了：有的服务登录以后工具不一样。下一次用到时重新列。
#[cold]
fn relist(name: &str) {
    let _ = std::fs::remove_file(book::file(&cache(), name));
}

#[cold]
fn cache() -> PathBuf {
    env::session().and_then(#[cold] |d| super::place(&d, "cache")).or_else(env::cache_dir).unwrap_or_default()
}

#[cold]
fn logins() -> Result<Vec<Login>, String> {
    let at = kept();
    oauth::load(&at).map_err(#[cold] |e| oauth::odd(&at, &e, say::NOT_READ))
}

#[cold]
fn tell(said: &str) {
    if !said.is_empty() {
        sys::write_all(sys::STDOUT, [said, "\n"].concat().as_bytes());
    }
}

/// 替别的程序起头的几个：它们后面的头一个词是包名或者脚本。别的程序的参数是什么不知道，都不写。
const STARTS: &str = "npx\nbunx\npnpx\nuvx\npipx\nnpm\npnpm\nyarn\nuv\nbun\ndeno\ndocker\npodman\nnode\npython\npython3\nruby\nperl\nphp\nsh\nbash\n";
/// 包名、脚本前面可以有的：后面不跟着值，跳过去。别的选项后面可能是密钥，到那里就停。
const PLAIN: &str = "-y\n--yes\n-q\n--quiet\n-I\n-i\n--rm\n-m\n--\nrun\nexec\ndlx\nx\n";

/// 命令的头一个词怎么给人看：带着空格、`=` 的不是程序，是写成一个词的整条命令，或者 `名字=值`，里面可能有密钥。
#[cold]
pub fn shown(prog: &str) -> &str {
    if prog.contains([' ', '=']) { "…" } else { prog }
}

/// 服务 `s` 在哪里，给人看的：网址见 [`oauth::bare`]；命令只写程序，和 [`STARTS`] 的几个后面的包名或者脚本。别的参数里可能有密钥，写法认不完，
/// 所以不认，一律写成 `…`。
#[lean]
pub fn place(s: &Spec) -> String {
    if !s.url.is_empty() {
        return oauth::bare(&s.url);
    }
    let Some((prog, rest)) = s.command.split_first() else { return String::new() };
    let mut out = String::from(shown(prog));
    let listed = #[cold] |all: &str, one: &str| all.lines().any(#[cold] |l| l == one);
    let mut k = if listed(STARTS, prog.rsplit('/').next().unwrap_or("")) { 0 } else { rest.len() };
    while rest.get(k).is_some_and(#[cold] |w| listed(PLAIN, w)) {
        k += 1;
    }
    // 命令、`名字=值`、`名字:值`、网址都不是。
    let own = rest.get(k).filter(#[cold] |w| !w.starts_with('-') && w.chars().all(#[cold] |c| c.is_alphanumeric() || "@/._-+~".contains(c)));
    let used = own.map_or(0, #[cold] |_| k + 1);
    if let Some(own) = own {
        fmt::put(&mut out, &[if k > 0 { " … " } else { " " }, own]);
    }
    if used < rest.len() {
        out += " …";
    }
    out
}

/// 网址的服务 `s` 登录了没有，和能做什么：`1` 是可以登录，`2` 是可以退出登录，`0` 是都不能。
#[lean]
fn signed(s: &Spec, have: &[Login]) -> (say::T, char) {
    match have.iter().find(#[cold] |l| l.name == s.name && l.url == s.url) {
        _ if !s.bearer.is_empty() => (say::TOKEN, '0'),
        Some(l) if !l.stale() => (say::IN, '2'),
        Some(_) => (say::EXPIRED, '1'),
        None => (say::OUT, '1'),
    }
}

/// 给配置程序的几行，一行一个，几格用制表符隔开：能做什么（见 [`signed`]，写错了的是 `!`）、名字、开没开（`1`、`0`）、写在后面的一句。
#[lean]
fn rows(all: &[Spec]) -> String {
    let (cache, mut out) = (cache(), Vec::new());
    // 存着登录的文件读不了的，先说这个：下面写的“未登录”作不得数。
    let have = logins().unwrap_or_else(#[cold] |why| {
        out.push(["!\t\t\t", &one(&why)].concat());
        Vec::new()
    });
    for s in all {
        if let Some((line, why)) = &s.bad {
            out.push(["!\t\t\t", &one(&put(say::WRONG, &[S(&s.name), N(*line as u64), S(why)]))].concat());
            continue;
        }
        let (state, can) = if s.url.is_empty() { (say::HERE, '0') } else { signed(s, &have) };
        let mut n = 0;
        let whole = book::load(&cache, &s.name, s.key());
        book::each(whole.as_deref().unwrap_or(""), &mut #[cold] |_, _| n += 1);
        let mut tools = String::new();
        if whole.is_some() { say::HOLDS.num(n, &mut tools) } else { tools.push_str(say::UNREAD.get()) }
        out.push(fill("%\t%\t%\t% · % · %", &[S(can.encode_utf8(&mut [0; 4])), S(&s.name), S(if s.on { "1" } else { "0" }), S(state.get()), S(&tools), S(&one(&place(s)))]));
    }
    out.join("\n")
}

/// 一行一个：名字、登录了没有。
#[lean]
fn show(all: &[Spec]) -> String {
    let (have, why) = logins().map_or_else(#[cold] |e| (Vec::new(), e), #[cold] |all| (all, String::new()));
    let wide = all.iter().map(#[cold] |s| clean(&s.name).chars().count()).max().unwrap_or(0);
    let mut out = Vec::new();
    let mut lacks = false;
    for s in all {
        let state = match &s.bad {
            Some((line, why)) => put(say::BAD, &[N(*line as u64), S(&clean(why))]),
            _ if !s.on => say::OFF.get().into(),
            _ if s.url.is_empty() => say::LOCAL.get().into(),
            _ => {
                let (state, can) = signed(s, &have);
                lacks |= can == '1';
                state.get().into()
            }
        };
        let name = clean(&s.name);
        let gap = " ".repeat(wide - name.chars().count() + 2);
        out.push([name, gap, state].concat());
    }
    if all.is_empty() {
        return say::NONE.get().into();
    }
    // 登录的文件读不懂的，先说这个：上面的“未登录”作不得数。
    if !why.is_empty() || lacks {
        out.extend([String::new(), if why.is_empty() { say::HOW.get().into() } else { why }]);
    }
    out.join("\n")
}

/// 转回来的一次：里面的几格，和还等着我们写一页的浏览器；从终端贴进来的没有浏览器。
type Came = (Vec<(String, String)>, Option<TcpStream>);

/// 等着的这一次登录，几条线程共用。
struct Wait {
    name: String,
    state: String,
    /// 先到的那一次；收走以后也算到过。
    came: Mutex<(bool, Option<Came>)>,
    rung: Condvar,
}

impl Wait {
    #[cold]
    fn over(&self) -> bool {
        self.came.lock().unwrap_or_else(PoisonError::into_inner).0
    }

    /// 已经有过一次的，后来的原样交回。
    #[cold]
    fn put(&self, one: Came) -> Option<Came> {
        let mut came = self.came.lock().unwrap_or_else(PoisonError::into_inner);
        if came.0 {
            return Some(one);
        }
        *came = (true, Some(one));
        self.rung.notify_one();
        None
    }

    #[cold]
    fn take(&self) -> Came {
        let mut came = self.came.lock().unwrap_or_else(PoisonError::into_inner);
        loop {
            if let Some(one) = came.1.take() {
                return one;
            }
            came = self.rung.wait(came).unwrap_or_else(PoisonError::into_inner);
        }
    }
}

#[lean]
fn login(all: &[Spec], name: &str, conf: &str) -> Result<String, String> {
    let spec = all.iter().find(#[cold] |s| s.name == name).ok_or_else(#[cold] || put(say::NO_SUCH, &[S(&one(name))]))?;
    let secrets = read("secrets.toml");
    match &spec.bad {
        Some((line, why)) => return Err(put(say::WRONG, &[S(name), N(*line as u64), S(&clean(why))])),
        _ if spec.url.is_empty() => return Err(put(say::IS_LOCAL, &[S(name)])),
        _ if !spec.bearer.is_empty() => return Err(put(say::HAS_TOKEN, &[S(name)])),
        _ if !oauth::safe(spec.url.split('#').next().unwrap_or(""), true) => return Err(put(say::PLAIN, &[S(name)])),
        _ => {}
    }
    enter(spec, conf, &secrets).map_err(#[cold] |why| put(say::FAILED, &[S(name), S(&why)]))?;
    relist(name);
    Ok(put(say::DONE, &[S(name)]))
}

/// 从头到尾登一次，存下来。
#[lean]
fn enter(spec: &Spec, conf: &str, secrets: &str) -> Result<(), String> {
    let (name, mut web) = (&*spec.name, Web::new());
    // 存不进去的不去登。
    let before = logins()?;
    tell(&put(say::ASKING, &[S(name)]));
    let mut found = oauth::find(&mut web, spec, secrets)?;
    found.proves()?;
    let (page_at, token_at) = (found.at("authorization_endpoint")?, found.at("token_endpoint")?);
    // 配置里写的 `client_id` 是在哪个登录服务登记的，只有上一次登录知道：换了的不拿去用，里面的密钥会交给别人。
    if let Some(was) = before.into_iter().find(#[cold] |l| l.name == name && l.url == spec.url) {
        // 服务嫌原来的登录管得不够宽：原来的和它要的一起要，照规范的 “Step-Up Authorization Flow”。
        if !was.wanted.is_empty() {
            oauth::join(&mut found.scope, &was.scope);
            oauth::join(&mut found.scope, &was.wanted);
        }
        if was.client.id == spec.client && was.issuer != found.issuer {
            return Err(put(say::NEW_ISSUER, &[S(&one(&was.issuer)), S(&one(&found.issuer)), S(name)]));
        }
    }
    let (state, verifier) = (oauth::random()?, oauth::random()?);
    let challenge = oauth::challenge(&verifier).ok_or(say::NO_TLS.get())?;
    let (door, port) = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).and_then(#[cold] |d| d.local_addr().map(#[cold] |a| (d, a.port()))).map_err(#[cold] |e| put(say::NO_PORT, &[S(&line::cause(&e))]))?;
    let back = fill("http://127.0.0.1:%%", &[N(port as u64), S(BACK)]);
    let client = found.client(&mut web, spec, secrets, &back)?;
    let ask = oauth::form(&[("response_type", "code"), ("client_id", &client.id), ("redirect_uri", &back), ("state", &state), ("code_challenge", &challenge), ("code_challenge_method", "S256"), ("resource", &found.resource), ("scope", &found.scope),
        // 没有这一格，OpenID Connect 的登录服务不给续期令牌（OpenID Connect Core 第 11 节）。
        ("prompt", if found.scope.split(' ').any(#[cold] |s| s == oauth::OFFLINE) { "consent" } else { "" })]);
    let page = [&*page_at, if page_at.contains('?') { "&" } else { "?" }, &ask].concat();
    if found.wider(&spec.url) {
        tell(&put(say::WIDER, &[S(&one(&oauth::bare(&found.resource)))]));
    }
    tell(&put(say::OPEN, &[S(&one(&found.issuer)), S(&page)]));
    if sys::tty(sys::STDIN) {
        tell(&["\n", say::PASTE.get()].concat());
    }
    browse(conf, page);
    let all = Arc::new(Wait { name: name.into(), state, came: Mutex::default(), rung: Condvar::new() });
    paste(all.clone());
    listen(door, all.clone());
    let (got, browser) = all.take();
    // 收到了，马上不听了：叫醒等着的那条线程，它自己关掉。
    drop(TcpStream::connect((Ipv4Addr::LOCALHOST, port)));
    let done = finish(&mut web, &found, &client, &got, &verifier, &back, &token_at).and_then(#[cold] |mut l| {
        (l.name, l.url, l.round) = (name.into(), spec.url.clone(), fill("%", &[N(fmt::now_ms())]));
        if !spec.client.is_empty() {
            l.client.secret.clear();
        }
        swap(name, Some(&l))
    });
    if let Some(b) = &browser {
        reply(b, "200 OK", &if done.is_ok() { put(say::PAGE_DONE, &[S(name)]) } else { say::PAGE_FAILED.get().into() });
    }
    done
}

/// 浏览器转回来了：先认是谁说的，再拿验证码去换。
#[lean]
fn finish(web: &mut Web, found: &oauth::Found, client: &Client, got: &[(String, String)], verifier: &str, back: &str, token_at: &str) -> Result<Login, String> {
    let of = #[cold] |key: &str| got.iter().find(#[cold] |f| f.0 == key).map(#[cold] |f| &*f.1);
    // 规范的 “Authorization Response Validation”：不对的，连它报的错也不看。
    let must = found.doc.says("authorization_response_iss_parameter_supported");
    if of("iss").map_or(must, #[cold] |iss| iss != found.issuer) {
        return Err(put(say::BAD_ISS, &[S(&one(&found.issuer))]));
    }
    if let Some(error) = of("error") {
        return Err(put(say::DENIED, &[S(&one(&oauth::reason(error, of("error_description").unwrap_or(""))))]));
    }
    let code = of("code").filter(#[cold] |c| !c.is_empty()).ok_or(say::NO_CODE.get())?;
    let shy = [code, verifier];
    let ask = [("grant_type", "authorization_code"), ("code", code), ("redirect_uri", back), ("code_verifier", verifier), ("resource", &found.resource)];
    let said = oauth::send(web, token_at, client, &ask, &shy).map_err(#[cold] |why| put(say::DENIED, &[S(&why.1)]))?;
    let mut l = Login { resource: found.resource.clone(), issuer: found.issuer.clone(), token_at: token_at.into(), client: client.clone(), scope: found.scope.clone(), ..Login::default() };
    // 没有撤销的网址不碍事。
    l.revoke_at = found.at("revocation_endpoint").unwrap_or_default();
    oauth::fill_in(&mut l, &said, &shy)?;
    Ok(l)
}

/// 名叫 `name` 的登录换成 `new`，没有的只删掉。原来那一次的锁也不要了：还拿着它的那一份续来的不会存，新的一次用另一把。
#[lean]
fn swap(name: &str, new: Option<&Login>) -> Result<(), String> {
    let (at, mut gone) = (kept(), Vec::new());
    oauth::save(&at, &mut #[cold] |all| {
        gone.extend(all.iter().filter(#[cold] |x| x.name == name).map(#[cold] |x| x.round.clone()));
        all.retain(#[cold] |x| x.name != name);
        all.extend(new.cloned());
    })?;
    gone.iter().for_each(#[cold] |round| _ = std::fs::remove_file(renew::lock(&at, name, round)));
    Ok(())
}

#[lean]
fn logout(all: &[Spec], name: &str) -> Result<String, String> {
    let had: Vec<Login> = logins()?.into_iter().filter(#[cold] |l| l.name == name).collect();
    if had.is_empty() {
        return if all.iter().any(#[cold] |s| s.name == name) { Ok(put(say::NOT_IN, &[S(name)])) } else { Err(put(say::NO_SUCH, &[S(&one(name))])) };
    }
    // 先删本机的：后面一步可能一直等着，按了 `Ctrl+C` 也已经退出了。
    swap(name, None)?;
    relist(name);
    tell(&put(say::LEFT, &[S(name)]));
    let (mut web, secrets, mut why) = (Web::new(), read("secrets.toml"), None);
    for mut l in had.into_iter().filter(#[cold] |l| !l.revoke_at.is_empty()) {
        if let Some((_, val)) = all.iter().find(#[cold] |s| s.name == name && s.client == l.client.id).and_then(#[cold] |s| s.secret.first()) {
            l.client.secret = conf::value(val, &secrets).unwrap_or_default();
        }
        why = oauth::revoke(&mut web, &l, &l.client).or(why);
    }
    Ok(why.map_or(String::new(), #[cold] |why| put(say::NOT_TOLD, &[S(&why)])))
}

// ---- 等人登录 ----

/// 只在本机听。一条连接一条线程：浏览器会先开一条不说话的，不能让它挡住后面的。
#[cold]
fn listen(door: TcpListener, all: Arc<Wait>) {
    sys::aside(STACK, #[cold] move || {
        while !all.over() {
            // 对面不等接就断开了，也报错：接着听。
            let Ok((one, _)) = door.accept() else {
                std::thread::sleep(std::time::Duration::from_millis(50));
                continue;
            };
            let all = all.clone();
            sys::aside(STACK, #[cold] move || greet(one, &all));
        }
    });
}

/// 浏览器说的一句。不是这次登录的答一声，接着等。
#[lean]
fn greet(from: TcpStream, all: &Wait) {
    let mut head = Vec::new();
    let mut lines = std::io::BufReader::new(&from).take(ASK);
    while lines.read_until(b'\n', &mut head).is_ok_and(#[cold] |n| n > 0) && !head.ends_with(b"\n\r\n") && !head.ends_with(b"\n\n") {}
    let head = String::from_utf8_lossy(&head);
    let mut words = head.lines().next().unwrap_or("").split(' ');
    let (how, at) = (words.next().unwrap_or(""), words.next().unwrap_or(""));
    if how.is_empty() {
        return;
    }
    let (path, query) = at.split_once('?').unwrap_or((at, ""));
    let late = match ours(query, &all.state).filter(#[cold] |_| how == "GET" && path == BACK) {
        Some(got) => all.put((got, Some(from))).and_then(#[cold] |c| c.1),
        None => Some(from),
    };
    if let Some(from) = late {
        reply(&from, "404 Not Found", &put(say::PAGE_OTHER, &[S(&all.name)]));
    }
}

/// 转回来的网址里的几格；`state` 对不上的、一样写了两遍的不是。
#[cold]
fn ours(query: &str, state: &str) -> Option<Vec<(String, String)>> {
    let got = oauth::fields(query);
    let twice = got.iter().enumerate().any(#[cold] |(i, a)| got[..i].iter().any(#[cold] |b| a.0 == b.0));
    (!twice && got.iter().any(#[cold] |f| f.0 == "state" && f.1 == state)).then_some(got)
}

/// 给浏览器一页，只有一句话。
#[cold]
fn reply(mut to: &TcpStream, status: &str, said: &str) {
    let page = fill(concat!("<!DOCTYPE html><meta charset=\"utf-8\"><title>", title!(), "</title><p>%</p>\n"), &[S(said)]);
    let head = "HTTP/1.1 %\r\nContent-Type: text/html; charset=utf-8\r\nContent-Length: %\r\nCache-Control: no-store\r\nReferrer-Policy: no-referrer\r\nContent-Security-Policy: default-src 'none'\r\nConnection: close\r\n\r\n%";
    let _ = to.write_all(fill(head, &[S(status), N(page.len() as u64), S(&page)]).as_bytes());
}

/// 人贴进来的网址，一行一个；不对的说一声，接着等。
#[lean]
fn paste(all: Arc<Wait>) {
    sys::aside(STACK, #[cold] move || {
        let (mut input, mut one) = (std::io::BufReader::new(std::io::stdin()), Vec::new());
        while !all.over() && input.read_until(b'\n', &mut one).is_ok_and(#[cold] |n| n > 0) {
            let said = String::from_utf8_lossy(&core::mem::take(&mut one)).trim().to_owned();
            let query = said.split_once('?').map_or("", #[cold] |u| u.1).split('#').next().unwrap_or("");
            match ours(query, &all.state) {
                Some(got) => _ = all.put((got, None)),
                None if !said.is_empty() => tell(say::NOT_THIS.get()),
                None => {}
            }
        }
    });
}

/// 打开浏览器，办法同界面里点链接（`tui.opener`，没有写的依次试 [`OPENERS`](tui::app::OPENERS)）。打不开的不说：网址已经印出来了。
#[lean]
fn browse(conf: &str, page: String) {
    let own = written(conf, "tui.opener").filter(#[cold] |v| !v.trim().is_empty());
    let hidden = crate::core::conf::read(&mut env::alone, String::new(), None, &mut #[cold] |_, _, _| Ok(())).hidden_env;
    sys::aside(STACK, #[cold] move || {
        let all = own.as_deref().unwrap_or(tui::app::OPENERS);
        for line in (0..).map(#[cold] |k| nth(all, '\n', k)).take_while(#[cold] |l| !l.is_empty()) {
            let Some(at) = serve::which(line.split_whitespace().next().unwrap_or(""), &env::var("PATH")) else { continue };
            let child = sys::launch(at.to_string_lossy().into(), line, &page, &crate::core::passes(&hidden));
            if child.is_some_and(#[cold] |mut c| c.wait(0).is_some_and(#[cold] |st| st.success())) {
                return;
            }
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 只收浏览器 `GET /callback` 转回来的、`state` 对得上、每一格只写了一遍的；别的回 404，接着等。
    #[test]
    fn only_the_answer_to_this_login_is_taken() {
        let wait = |ask: &str| {
            let all = Wait { name: "a".into(), state: "s1".into(), came: Mutex::default(), rung: Condvar::new() };
            let door = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).unwrap();
            let mut near = TcpStream::connect(door.local_addr().unwrap()).unwrap();
            near.write_all(format!("{ask} HTTP/1.1\r\nHost: x\r\n\r\n").as_bytes()).unwrap();
            greet(door.accept().unwrap().0, &all);
            let took = all.over();
            drop(all);
            let mut said = String::new();
            near.read_to_string(&mut said).unwrap();
            assert_eq!(said.starts_with("HTTP/1.1 404 "), !took, "{ask}: {said}");
            took
        };
        assert!(wait("GET /callback?code=c&state=s1") && wait("GET /callback?state=s1&error=no"));
        for odd in ["POST /callback?code=c&state=s1", "HEAD /callback?code=c&state=s1", "GET /?code=c&state=s1", "GET /callback/?code=c&state=s1", "GET /x/callback?code=c&state=s1", "GET /callback?code=c&state=s2", "GET /callback?code=c", "GET /callback?code=c&state=s1&code=d", "GET /callback?code=c&state=s1&state=s1"] {
            assert!(!wait(odd), "{odd}");
        }
    }
}
