//! HTTPS 信哪些根证书（从 `setup.rs` 拆出来；2026-11-28 帮手九十三补 `SSL_CERT_DIR` 和各系统的证书库，C-404）。
//!
//! 旧程序（litemiyu `lm-engine/src/http/tls.rs` 的 `roots`）把 webpki 自带的一份根证书编进程序，再加 `rustls-native-certs` 读到
//! 的系统的。这里不把根证书编进程序（程序要小），只读系统的，读的地方照 `rustls-native-certs`、`openssl-probe` 认的那几处：
//!
//! 1. 环境变量：`SSL_CERT_FILE`（一份证书文件）、`SSL_CERT_DIR`（几个目录，`:` 隔开，目录里一张张的证书）。
//! 2. 系统的：[`SYSTEM_BUNDLES`] 里第一份在的整份证书库；一份都没有的，读 [`SYSTEM_DIRS`] 里在的目录（只装了一张张证书、没有
//!    整份的系统，例如只装了 `ca-certificates` 的 OpenWrt、Android）。
//!
//! Android 上（RL-1，见 [`android_system`]）：系统的那一处照系统自己（Conscrypt）的规矩，Android 14 起可以单独更新的
//! [`ANDROID_APEX`] 里有证书的只读它，别的读 [`ANDROID_SYSTEM`]；在 Termux 里运行的另读 Termux 自己的证书库（`$PREFIX/etc/tls`
//! 下的 `cert.pem` 和 `certs/`）。另加程序里带的一份 Mozilla 根证书（`webpki-roots`，AD-12，见 [`parse`] 的 Android 那一支）：
//! 老系统自带的偏旧。
//!
//! 写了环境变量的只信那里（同 `rustls-native-certs`、OpenSSL），没写的信系统的。旧程序另外一直信 webpki 自带的那一批，所以
//! `SSL_CERT_FILE` 只指着公司自己的 CA 时它连公网也通，这里不通（要把公司的 CA 和系统的放进同一个文件，或者不设这个变量、把
//! 公司的 CA 装进系统的证书库）。一处都找不到的报「找不到系统的证书库」（界面说成找不到根证书、怎么办）。

use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, PoisonError, Weak};

#[cfg(any(test, target_os = "macos"))]
mod keychain;

#[cfg(target_os = "macos")]
pub use keychain::{SUB as KEYCHAIN_SUB, entry as keychain_entry};

/// 会连网的入口起来时调（KC-1）：macOS 上要读钥匙串的，在后台先起读钥匙串的子进程（`keychain.rs` 的 `prefetch`）；别的系统上
/// 什么都不做。
pub fn keychain_prefetch() {
    #[cfg(target_os = "macos")]
    keychain::prefetch();
}

/// 各系统放整份证书库的地方，有哪个用哪个（同 `openssl-probe` 的那张表）。
const SYSTEM_BUNDLES: [&str; 9] = [
    // Debian、Ubuntu、Arch、Gentoo、Alpine、OpenWrt（`ca-bundle`）。
    "/etc/ssl/certs/ca-certificates.crt",
    // Fedora、RHEL、CentOS。
    "/etc/pki/tls/certs/ca-bundle.crt",
    // Fedora、RHEL 7 以后由 `update-ca-trust` 拼出来的那一份。
    "/etc/pki/ca-trust/extracted/pem/tls-ca-bundle.pem",
    // openSUSE。
    "/etc/ssl/ca-bundle.pem",
    // OpenELEC。
    "/etc/pki/tls/cacert.pem",
    // macOS、Alpine、OpenBSD、FreeBSD 的基本系统。
    "/etc/ssl/cert.pem",
    // FreeBSD 的 `ca_root_nss`。
    "/usr/local/etc/ssl/cert.pem",
    "/usr/local/share/certs/ca-root-nss.crt",
    // NetBSD。
    "/etc/openssl/certs/ca-certificates.crt",
];

/// 只有一张张证书的目录（整份的证书库一份都没有时才读）：OpenWrt 只装 `ca-certificates`、精简的 Debian 类系统、Android（Android
/// 上的那一处照系统的规矩换，见 [`android_system`]）。
const SYSTEM_DIRS: [&str; 3] = [
    "/etc/ssl/certs",
    "/system/etc/security/cacerts",
    "/etc/openssl/certs",
];

/// Android 14 起系统信的根证书（RL-1）：Conscrypt 模块（APEX）里的一份，随 Google Play 的系统更新换新。AOSP
/// `external/conscrypt` 的 `TrustedCertificateStore`（`PreloadHolder.shouldUseApex`）和 `frameworks/base` 的
/// `SystemCertificateSource.getDirectory`：API 级别不低于 34、这个目录在而且里面有文件的只用它，[`ANDROID_SYSTEM`] 那一处不再读
/// （它留在系统分区里、不再更新，里面可能还有已经被撤下的根证书）；不然用 [`ANDROID_SYSTEM`]。两处的文件都照 OpenSSL 旧的主体
/// 哈希起名（`<哈希>.<序号>`），同名的是同一个根，APEX 里的是更新过的那一套。
#[cfg(any(test, target_os = "android"))]
const ANDROID_APEX: &str = "/apex/com.android.conscrypt/cacerts";

/// Android 系统分区里的根证书（Android 14 以前只有这一处，见 [`ANDROID_APEX`]）。
#[cfg(any(test, target_os = "android"))]
const ANDROID_SYSTEM: &str = "/system/etc/security/cacerts";

/// Conscrypt 从哪个 API 级别（Android 14）起读 [`ANDROID_APEX`]：旧系统上 Conscrypt 模块更新以后也可能带着这个目录，但系统
/// 照旧只信 [`ANDROID_SYSTEM`]。
#[cfg(any(test, target_os = "android"))]
const APEX_SDK: u32 = 34;

/// 一个证书目录里最多读多少个文件：放错了的大目录不至于读到天亮（系统的目录几百个）。
const DIR_FILES: usize = 4096;

/// 正在用的那一份 HTTPS 配置（证书库解好的）和它照哪几处解的：几个会话同时开着（换走的留在后台、刚打开的）共用一份，
/// 都放下了就跟着放掉（阶段 2 块二）。
static SHARED: Mutex<Option<(Vec<Source>, Weak<rustls::ClientConfig>)>> = Mutex::new(None);

/// 读根证书的一处。
#[derive(Debug, Clone, PartialEq, Eq)]
enum Source {
    /// 一份证书文件（PEM，可以有很多张）。
    File(PathBuf),
    /// 一个目录，里面一张张的证书。
    Dir(PathBuf),
}

impl Source {
    fn path(&self) -> &Path {
        match self {
            Source::File(path) | Source::Dir(path) => path,
        }
    }
}

/// HTTPS 的配置：信环境变量给的和系统的根证书（见模块的说明）。还有会话拿着同一几处解好的那一份的，共用它。
///
/// # Errors
///
/// 一处都找不到、`SSL_CERT_FILE` 给的读不了、一张能用的都没有：原话（界面照 `why` 换成句子）。
pub fn tls() -> Result<Arc<rustls::ClientConfig>, String> {
    let sources = sources(
        std::env::var_os("SSL_CERT_FILE"),
        std::env::var_os("SSL_CERT_DIR"),
        &|path| path.is_file(),
        &|path| path.is_dir(),
    )?;
    let mut shared = SHARED.lock().unwrap_or_else(PoisonError::into_inner);
    if let Some((held, weak)) = shared.as_ref()
        && *held == sources
        && let Some(config) = weak.upgrade()
    {
        return Ok(config);
    }
    let config = parse(&sources)?;
    *shared = Some((sources, Arc::downgrade(&config)));
    Ok(config)
}

/// 要联网的照 [`tls`]（出错同它），不联网的（用不上的模型）照 [`tls_unused`]，不读证书库。
///
/// # Errors
///
/// 同 [`tls`]。
pub fn tls_unless(offline: bool) -> Result<Arc<rustls::ClientConfig>, String> {
    match offline {
        true => Ok(tls_unused()),
        false => tls(),
    }
}

/// 会话连模型用的客户端（`turn/conn.rs`）：不联网的照 [`tls_unused`]；地址是 HTTPS 的照 [`tls`]，开会话时就读根证书，读不了的
/// 当场报（同原来）；HTTP 明文的不读、不留根证书，被跳到 HTTPS 的那一次才照 [`tls`] 读（2026-12-04 帮手一百三十九：只连 HTTP 的人
/// 原来也一直留着解好的根证书，约 62 kB）。
///
/// # Errors
///
/// 同 [`tls`]。
///
/// 两次读到字节之间不设时限（U-3，`turn/quiet.rs`）：模型不出字就一直等，连接真的断了由 TCP 保活探出来（`lm2-net` 的 `dial.rs`）。
pub fn client_for(base: &lm2_net::Url, offline: bool) -> Result<lm2_net::Client, String> {
    let proxies = lm2_net::Proxies::from_env();
    let client = match offline || base.https {
        true => lm2_net::Client::new(tls_unless(offline)?, proxies),
        false => lm2_net::Client::later(tls, proxies),
    };
    Ok(client.read_timeout(std::time::Duration::ZERO))
}

/// 不信任何证书的 HTTPS 配置：用不上的模型（`setup/usable.rs`）不联网，`Conn` 里的客户端用不到，不为它解证书库。
pub fn tls_unused() -> Arc<rustls::ClientConfig> {
    let provider = lm2_net::provider();
    let config = rustls::ClientConfig::builder_with_provider(provider)
        .with_safe_default_protocol_versions()
        .expect("ring 的默认那一套认得默认的协议版本")
        .with_root_certificates(rustls::RootCertStore::empty())
        .with_no_client_auth();
    Arc::new(lm2_net::resuming(config))
}

/// 读哪几处：`file`、`dirs` 是两个环境变量的值（设成空的当没设）；都没给的照系统的（见模块的说明）。`is_file`、`is_dir` 查一处在不在
/// （测试换成假的）。`SSL_CERT_FILE` 给了的不查在不在：读不了的照实报（同以前）。
fn sources(
    file: Option<std::ffi::OsString>,
    dirs: Option<std::ffi::OsString>,
    is_file: &dyn Fn(&Path) -> bool,
    is_dir: &dyn Fn(&Path) -> bool,
) -> Result<Vec<Source>, String> {
    let mut found = Vec::new();
    if let Some(file) = file.filter(|f| !f.is_empty()) {
        found.push(Source::File(PathBuf::from(file)));
    }
    if let Some(dirs) = dirs {
        found.extend(
            std::env::split_paths(&dirs)
                .filter(|dir| !dir.as_os_str().is_empty() && is_dir(dir))
                .map(Source::Dir),
        );
    }
    // 环境变量给了的只读那里（同 `rustls-native-certs`、OpenSSL：写了就是要换掉系统的）；给的目录一个都不在的照系统的。
    if !found.is_empty() {
        return Ok(found);
    }
    #[cfg(not(target_os = "android"))]
    found.extend(system(is_file, is_dir, SYSTEM_DIRS.iter().map(Path::new)));
    #[cfg(target_os = "android")]
    found.extend(android_system(
        is_file,
        is_dir,
        &|p| is_dir(p) && std::fs::read_dir(p).is_ok_and(|mut d| d.next().is_some()),
        android_sdk(),
        std::env::var_os("PREFIX").as_deref(),
    ));
    if found.is_empty() {
        return Err("找不到系统的证书库".to_owned());
    }
    Ok(found)
}

/// 系统的证书库：[`SYSTEM_BUNDLES`] 里第一份在的整份；一份都没有的，`dirs` 里在的目录。
fn system<'a>(
    is_file: &dyn Fn(&Path) -> bool,
    is_dir: &dyn Fn(&Path) -> bool,
    dirs: impl Iterator<Item = &'a Path>,
) -> Vec<Source> {
    match SYSTEM_BUNDLES.iter().map(Path::new).find(|p| is_file(p)) {
        Some(bundle) => vec![Source::File(bundle.to_path_buf())],
        None => dirs
            .filter(|p| is_dir(p))
            .map(|p| Source::Dir(p.to_path_buf()))
            .collect(),
    }
}

/// Android 上系统的证书库（RL-1）：照 [`system`]，只是 [`SYSTEM_DIRS`] 里 Android 的那一处换成系统自己（Conscrypt）用的那一处：
/// `sdk` 不低于 [`APEX_SDK`]、[`ANDROID_APEX`] 里有文件（`filled`）的是它，不然是 [`ANDROID_SYSTEM`]；`sdk` 读不出来的同
/// Conscrypt 当旧系统。
///
/// `prefix` 是 Termux 的 `$PREFIX`（Termux 的终端会话里都有，例如 `/data/data/com.termux/files/usr`）：在的另读 Termux 自己的
/// 证书库，即 Termux 的 OpenSSL 默认读的两处（`termux-packages` 的 `openssl` 包编进去的 `--openssldir=$PREFIX/etc/tls`）：
/// `ca-certificates` 包装的整份 `cert.pem`（curl 的那一份 Mozilla 根证书），和 `certs/` 目录（Termux 的
/// `add-trusted-certificate` 把人自己加的证书放在这里；Termux 的 curl 也读这两处）。这里只多信、不少信：系统的照旧读。
#[cfg(any(test, target_os = "android"))]
fn android_system(
    is_file: &dyn Fn(&Path) -> bool,
    is_dir: &dyn Fn(&Path) -> bool,
    filled: &dyn Fn(&Path) -> bool,
    sdk: Option<u32>,
    prefix: Option<&std::ffi::OsStr>,
) -> Vec<Source> {
    let apex = Path::new(ANDROID_APEX);
    let conscrypt = match sdk.is_some_and(|sdk| sdk >= APEX_SDK) && filled(apex) {
        true => apex,
        false => Path::new(ANDROID_SYSTEM),
    };
    let dirs =
        SYSTEM_DIRS
            .iter()
            .map(Path::new)
            .map(|dir| match dir == Path::new(ANDROID_SYSTEM) {
                true => conscrypt,
                false => dir,
            });
    let mut found = system(is_file, is_dir, dirs);
    if let Some(tls) = prefix
        .map(Path::new)
        .filter(|prefix| prefix.is_absolute())
        .map(|prefix| prefix.join("etc/tls"))
    {
        let file = tls.join("cert.pem");
        if is_file(&file) {
            found.push(Source::File(file));
        }
        let dir = tls.join("certs");
        if is_dir(&dir) {
            found.push(Source::Dir(dir));
        }
    }
    found
}

/// 系统的 API 级别（系统属性 `ro.build.version.sdk`，AOSP `system/sepolicy` 的 `private/property_contexts` 里归 `build_prop`）。读不出来的是
/// `None`。
#[cfg(target_os = "android")]
fn android_sdk() -> Option<u32> {
    crate::clock::system_property("ro.build.version.sdk", &["u:object_r:build_prop:s0"])?
        .parse()
        .ok()
}

/// 照 `sources` 读根证书：文件里读不懂的那一张跳过；目录里读不了、读不懂的文件跳过（同 `rustls-native-certs`）。`SSL_CERT_FILE`
/// 给的文件读不了的照实报。一张能用的都没有的报第一处。
fn roots(sources: &[Source]) -> Result<rustls::RootCertStore, String> {
    use rustls_pki_types::CertificateDer;
    use rustls_pki_types::pem::PemObject;
    let mut ders: Vec<CertificateDer<'static>> = Vec::new();
    for source in sources {
        match source {
            Source::File(file) => {
                let certs = CertificateDer::pem_file_iter(file)
                    .map_err(|e| format!("读不了证书库 {}：{e}", file.display()))?;
                ders.extend(certs.filter_map(Result::ok));
            }
            Source::Dir(dir) => {
                let Ok(entries) = std::fs::read_dir(dir) else {
                    continue;
                };
                let mut seen = Vec::new();
                for entry in entries.flatten().take(DIR_FILES) {
                    // 顺着链接（`/etc/ssl/certs` 里照哈希起名的链接指着同一张）：同一个本体只读一次。
                    let Ok(real) = std::fs::canonicalize(entry.path()) else {
                        continue;
                    };
                    if !real.is_file() || seen.contains(&real) {
                        continue;
                    }
                    if let Ok(certs) = CertificateDer::pem_file_iter(&real) {
                        ders.extend(certs.filter_map(Result::ok));
                    }
                    seen.push(real);
                }
            }
        }
    }
    // 几处里同一张证书（系统的整份和 `SSL_CERT_DIR` 里的常常是同一批）只放一份。
    ders.sort_unstable_by(|a, b| a.as_ref().cmp(b.as_ref()));
    ders.dedup_by(|a, b| a.as_ref() == b.as_ref());
    let mut roots = rustls::RootCertStore::empty();
    let (added, _bad) = roots.add_parsable_certificates(ders);
    if added == 0 {
        let first = sources.first().map_or(Path::new(""), Source::path);
        return Err(format!("证书库 {} 里没有能用的证书", first.display()));
    }
    Ok(roots)
}

/// 照 `roots` 造 HTTPS 的配置。
fn config(roots: rustls::RootCertStore) -> Result<Arc<rustls::ClientConfig>, String> {
    let provider = lm2_net::provider();
    let config = rustls::ClientConfig::builder_with_provider(provider)
        .with_safe_default_protocol_versions()
        .map_err(|e| e.to_string())?
        .with_root_certificates(roots)
        .with_no_client_auth();
    Ok(Arc::new(lm2_net::resuming(config)))
}

/// 照 `sources` 造 HTTPS 的配置（macOS 上是下面 `keychain` 里的那一份，Android 上另加程序里带的一份）。
#[cfg(not(any(target_os = "macos", target_os = "android")))]
fn parse(sources: &[Source]) -> Result<Arc<rustls::ClientConfig>, String> {
    config(roots(sources)?)
}

/// Android 上信哪些根证书（AD-12）：照 [`roots`] 读系统的（或者环境变量给的），再加上程序里带的一份 Mozilla 根证书
/// （`webpki-roots`），系统里已经有的不重复放。老的 Android 自带的根证书偏旧、又不随系统更新：Android 7.0 没有 Let's
/// Encrypt 的 ISRG Root X1、X2（2026-12-03 实测，API 24 的模拟器里系统的 148 张里没有），用它的证书的网站一律验不过。
/// 带的那一份跟着程序升级；系统里另外信的（厂商、公司加的）照旧信。
#[cfg(target_os = "android")]
fn parse(sources: &[Source]) -> Result<Arc<rustls::ClientConfig>, String> {
    config(android_roots(sources)?)
}

/// [`parse`] 在 Android 上用的那一批：系统的加上带的。
#[cfg(target_os = "android")]
fn android_roots(sources: &[Source]) -> Result<rustls::RootCertStore, String> {
    let mut found = roots(sources)?;
    with_bundled(&mut found, webpki_roots::TLS_SERVER_ROOTS);
    Ok(found)
}

/// 把 `bundled` 里 `roots` 还没有的加进去：主体和公钥都一样的算已经有（系统的那一张和带的那一张是同一个根，只是编码的
/// 证书不同），不重复放。
#[cfg(any(test, target_os = "android"))]
fn with_bundled(
    roots: &mut rustls::RootCertStore,
    bundled: &[rustls_pki_types::TrustAnchor<'static>],
) {
    let missing: Vec<_> = bundled
        .iter()
        .filter(|anchor| {
            !roots.roots.iter().any(|have| {
                have.subject == anchor.subject
                    && have.subject_public_key_info == anchor.subject_public_key_info
            })
        })
        .cloned()
        .collect();
    roots.extend(missing);
}

/// macOS 上信哪些根证书（2026-11-27 帮手三十九，照 litemiyu `lm-engine/src/http/tls.rs` 的 `roots`）：照旧程序用的
/// `rustls-native-certs` 的 `load_native_certs`（MC-4 起照它的读法搬进 `lm2-macmem` 的 `trusted_roots`，两个框架用到时才装）。先后同旧程序：设了 `SSL_CERT_FILE` 或者 `SSL_CERT_DIR` 的只读那里，
/// 都没设的读钥匙串（系统的根证书和人、公司自己加进钥匙串并设成信任的）。读不懂的那一张跳过。一张都没读到的（钥匙串读不了）
/// 退回别的系统的读法（[`roots`]：环境变量给的和 `/etc/ssl/cert.pem`），报错的字也同那一路。
///
/// 读钥匙串在子进程里（KC-1，`keychain.rs`）：对话进程不碰 Security.framework 的信任设置，读完留下的几 MB 跟着子进程走。子进程
/// 那一路不成的（起不来、失败、到点、交回的不对，或者交回了证书却一张都解不开）退回在这个进程里读（改前的做法），记一行。
///
/// 旧程序另把 webpki 自带的一份根证书（`webpki-roots`）放在前面，这里没有搬：钥匙串里系统的根证书已经有这一批。
#[cfg(target_os = "macos")]
fn parse(sources: &[Source]) -> Result<Arc<rustls::ClientConfig>, String> {
    let certs = match keychain::keychain_wanted().then(keychain::certs).flatten() {
        Some(Ok(certs)) => {
            let mut store = rustls::RootCertStore::empty();
            let given = certs.len();
            let (added, _bad) = store.add_parsable_certificates(certs);
            if added > 0 || given == 0 {
                return finish(store, added, sources);
            }
            keychain::note_fallback("the keychain process gave no certificate that parses");
            here()
        }
        Some(Err(why)) => {
            keychain::note_fallback(&why);
            here()
        }
        // 设了 `SSL_CERT_FILE`、`SSL_CERT_DIR` 的（只读文件，不碰钥匙串）、没有子进程入口的（单元测试）：照旧在这个进程里读。
        None => here(),
    };
    let mut store = rustls::RootCertStore::empty();
    let (added, _bad) = store.add_parsable_certificates(certs);
    finish(store, added, sources)
}

/// 在这个进程里读（改前的做法）。设了 `SSL_CERT_FILE`、`SSL_CERT_DIR` 的不读钥匙串，交回空的：[`finish`] 照 [`roots`] 只读它们给的
/// （同旧程序用的 `rustls-native-certs`：设了就只读那里，读不了的报出来）。两个框架打不开的也当一张都没读到（同样退回 [`roots`]）。
#[cfg(target_os = "macos")]
fn here() -> keychain::Certs {
    if !keychain::keychain_wanted() {
        return Vec::new();
    }
    lm2_macmem::trusted_roots()
        .unwrap_or_default()
        .into_iter()
        .map(rustls_pki_types::CertificateDer::from)
        .collect()
}

/// 读到的一张都没有的退回别的系统的读法（[`roots`]），有的照它造配置。
#[cfg(target_os = "macos")]
fn finish(
    store: rustls::RootCertStore,
    added: usize,
    sources: &[Source],
) -> Result<Arc<rustls::ClientConfig>, String> {
    if added == 0 {
        return config(roots(sources)?);
    }
    config(store)
}

#[cfg(test)]
mod tests;
