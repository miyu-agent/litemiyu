use std::ffi::OsString;
use std::path::{Path, PathBuf};

use super::{
    ANDROID_APEX, ANDROID_SYSTEM, SYSTEM_BUNDLES, Source, android_system, roots, sources,
    with_bundled,
};
#[cfg(target_os = "android")]
use super::{android_roots, android_sdk};

/// 测试用的目录：`target/lm2-test/tls/<名字>-<进程号>`（不放内存盘的 `/tmp`）。
fn scratch(name: &str) -> PathBuf {
    PathBuf::from(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../target/lm2-test/tls"
    ))
    .join(format!("{name}-{}", std::process::id()))
}

/// 照一张「这几处在」的表查。
fn look(
    file: Option<&str>,
    dirs: Option<&str>,
    files: &[&str],
    present_dirs: &[&str],
) -> Result<Vec<Source>, String> {
    sources(
        file.map(OsString::from),
        dirs.map(OsString::from),
        &|p| files.iter().any(|f| Path::new(f) == p),
        &|p| present_dirs.iter().any(|d| Path::new(d) == p),
    )
}

fn file(path: &str) -> Source {
    Source::File(PathBuf::from(path))
}

fn dir(path: &str) -> Source {
    Source::Dir(PathBuf::from(path))
}

/// 各发行版放证书库的地方（C-404）：Debian 系、Fedora 系、Alpine、OpenWrt、openSUSE、macOS、BSD 各认得出。
#[test]
fn each_system_store_is_found() {
    for (system, path) in [
        (
            "Debian、Ubuntu、Arch、OpenWrt 的 ca-bundle",
            "/etc/ssl/certs/ca-certificates.crt",
        ),
        ("Fedora、RHEL", "/etc/pki/tls/certs/ca-bundle.crt"),
        (
            "Fedora、RHEL 7 以后",
            "/etc/pki/ca-trust/extracted/pem/tls-ca-bundle.pem",
        ),
        ("openSUSE", "/etc/ssl/ca-bundle.pem"),
        ("Alpine、macOS、OpenBSD", "/etc/ssl/cert.pem"),
        ("FreeBSD", "/usr/local/etc/ssl/cert.pem"),
        ("NetBSD", "/etc/openssl/certs/ca-certificates.crt"),
    ] {
        assert!(SYSTEM_BUNDLES.contains(&path), "{system}：{path}");
        assert_eq!(
            look(None, None, &[path], &[]),
            Ok(vec![file(path)]),
            "{system}"
        );
    }
    // 只装了一张张证书的（OpenWrt 只装 `ca-certificates`、Android）：读目录。
    assert_eq!(
        look(None, None, &[], &["/etc/ssl/certs"]),
        Ok(vec![dir("/etc/ssl/certs")])
    );
    assert_eq!(
        look(None, None, &[], &["/system/etc/security/cacerts"]),
        Ok(vec![dir("/system/etc/security/cacerts")])
    );
    // 整份的在就不再读目录（Debian 的 `/etc/ssl/certs` 里放的就是整份拆开的那一批）。
    assert_eq!(
        look(
            None,
            None,
            &["/etc/ssl/certs/ca-certificates.crt"],
            &["/etc/ssl/certs"]
        ),
        Ok(vec![file("/etc/ssl/certs/ca-certificates.crt")])
    );
}

/// `SSL_CERT_FILE`、`SSL_CERT_DIR`（几个目录用 `:` 隔开）都认，写了的只读那里（同 `rustls-native-certs`）；给的目录都不在的照
/// 系统的；设成空的当没设；一处都没有的报「找不到系统的证书库」。
#[test]
fn the_two_variables_are_read_and_nothing_found_is_said() {
    let debian = "/etc/ssl/certs/ca-certificates.crt";
    assert_eq!(
        look(
            Some("/公司/根证书😀.pem"),
            Some("/a/证书:/b:/不在"),
            &[debian],
            &["/a/证书", "/b"]
        ),
        Ok(vec![file("/公司/根证书😀.pem"), dir("/a/证书"), dir("/b")])
    );
    assert_eq!(
        look(None, Some("/不在"), &[debian], &[]),
        Ok(vec![file(debian)]),
        "给的目录都不在：照系统的"
    );
    assert_eq!(
        look(Some(""), Some(""), &[], &[]),
        Err("找不到系统的证书库".to_owned())
    );
    assert_eq!(
        look(None, Some("/不在"), &[], &[]),
        Err("找不到系统的证书库".to_owned())
    );
    // 只有环境变量给的、系统里一份都没有（容器、嵌入式）：照环境变量的。
    assert_eq!(
        look(None, Some("/opt/证书"), &[], &["/opt/证书"]),
        Ok(vec![dir("/opt/证书")])
    );
}

/// 一张张证书的目录读得出整份里的那一批（C-404 ③：只设 `SSL_CERT_DIR` 的）：拿这台机器的整份证书库拆成一张一份、另加一个指着
/// 其中一张的链接和一个不是证书的文件，读出来的张数和整份的一样。这台机器上没有整份的证书库的不比。
#[test]
fn a_directory_of_single_certificates_reads_like_the_bundle() {
    let Some(bundle) = SYSTEM_BUNDLES.iter().map(Path::new).find(|p| p.is_file()) else {
        return;
    };
    let text = std::fs::read_to_string(bundle).expect("读得了");
    let dir = scratch("dir");
    drop(std::fs::remove_dir_all(&dir));
    std::fs::create_dir_all(&dir).expect("建得了");
    let mut n = 0;
    for block in text.split("-----END CERTIFICATE-----") {
        let Some(at) = block.find("-----BEGIN CERTIFICATE-----") else {
            continue;
        };
        n += 1;
        std::fs::write(
            dir.join(format!("证书{n}.pem")),
            format!("{}-----END CERTIFICATE-----\n", &block[at..]),
        )
        .expect("写得进");
    }
    std::os::unix::fs::symlink(dir.join("证书1.pem"), dir.join("abcd0123.0")).expect("链得上");
    std::fs::write(dir.join("说明😀.txt"), "不是证书").expect("写得进");
    let whole = roots(&[Source::File(bundle.to_path_buf())]).expect("整份读得出");
    let split = roots(&[Source::Dir(dir.clone())]).expect("目录读得出");
    let both =
        roots(&[Source::Dir(dir.clone()), Source::File(bundle.to_path_buf())]).expect("两处读得出");
    drop(std::fs::remove_dir_all(&dir));
    assert!(n > 0 && !whole.is_empty());
    assert_eq!(split.len(), whole.len(), "拆开的 {n} 张");
    assert_eq!(both.len(), whole.len(), "同一张只放一份");
}

/// 一张能用的都没有的、`SSL_CERT_FILE` 给的读不了的：照原话报（界面照 `why` 换成句子）。
#[test]
fn nothing_usable_is_said() {
    let dir = scratch("empty");
    drop(std::fs::remove_dir_all(&dir));
    std::fs::create_dir_all(&dir).expect("建得了");
    std::fs::write(dir.join("坏的.pem"), "-----BEGIN CERTIFICATE-----\n不是\n").expect("写得进");
    let empty = roots(&[Source::Dir(dir.clone())]).map(|r| r.len());
    let missing = roots(&[Source::File(dir.join("没有😀.pem"))]).map(|r| r.len());
    drop(std::fs::remove_dir_all(&dir));
    assert_eq!(
        empty,
        Err(format!("证书库 {} 里没有能用的证书", dir.display()))
    );
    assert!(
        missing
            .as_ref()
            .is_err_and(|e| e.starts_with("读不了证书库 ")),
        "{missing:?}"
    );
}

/// 带的那一批只补系统里没有的（AD-12）：系统的只有一半时补齐，全有时一张不加。拿这台机器的整份证书库当两边。
#[test]
fn bundled_roots_only_add_what_the_system_lacks() {
    let Some(bundle) = SYSTEM_BUNDLES.iter().map(Path::new).find(|p| p.is_file()) else {
        return;
    };
    let whole = roots(&[Source::File(bundle.to_path_buf())]).expect("整份读得出");
    let mut half = rustls::RootCertStore::empty();
    half.extend(whole.roots.iter().take(whole.len() / 2).cloned());
    with_bundled(&mut half, &whole.roots);
    let mut full = roots(&[Source::File(bundle.to_path_buf())]).expect("整份读得出");
    with_bundled(&mut full, &whole.roots);
    assert!(whole.len() > 1);
    assert_eq!(half.len(), whole.len());
    assert_eq!(full.len(), whole.len());
}

/// Android 上系统的那一份里没有 Let's Encrypt 的根（Android 7.0）也认（AD-12）：系统的加上带的，里面有 ISRG Root X1、X2。
/// 编成 Android 的测试程序推进模拟器跑。
#[cfg(target_os = "android")]
#[test]
fn android_trusts_lets_encrypt_even_when_the_system_lacks_it() {
    let found = android_roots(&[Source::Dir(PathBuf::from("/system/etc/security/cacerts"))])
        .expect("系统的证书读得出");
    let has = |name: &[u8]| {
        found.roots.iter().any(|anchor| {
            anchor
                .subject
                .as_ref()
                .windows(name.len())
                .any(|w| w == name)
        })
    };
    assert!(has(b"ISRG Root X1"));
    assert!(has(b"ISRG Root X2"));
}

/// 照 Android 的规矩查（RL-1）：`dirs` 是在的目录，`filled` 是在而且里面有文件的目录。
fn on_android(
    files: &[&str],
    dirs: &[&str],
    filled: &[&str],
    sdk: Option<u32>,
    prefix: Option<&str>,
) -> Vec<Source> {
    android_system(
        &|p| files.iter().any(|f| Path::new(f) == p),
        &|p| dirs.iter().any(|d| Path::new(d) == p),
        &|p| filled.iter().any(|d| Path::new(d) == p),
        sdk,
        prefix.map(std::ffi::OsStr::new),
    )
}

/// Android 14（API 34）起两处都在时只读 Conscrypt 模块里的那一处，同系统（`TrustedCertificateStore.shouldUseApex`）：系统分区里
/// 那一份不再更新，里面可能还有被撤下的根证书。
#[test]
fn android_14_reads_only_the_updatable_store_when_both_are_there() {
    for sdk in [34, 35, 37] {
        assert_eq!(
            on_android(
                &[],
                &[ANDROID_APEX, ANDROID_SYSTEM],
                &[ANDROID_APEX, ANDROID_SYSTEM],
                Some(sdk),
                None
            ),
            vec![dir(ANDROID_APEX)],
            "API {sdk}"
        );
    }
    // 系统分区里那一处没有了（以后的系统）也照样读 APEX 的。
    assert_eq!(
        on_android(&[], &[ANDROID_APEX], &[ANDROID_APEX], Some(36), None),
        vec![dir(ANDROID_APEX)]
    );
}

/// 只有一处能用的读那一处：Android 13 以前（Conscrypt 模块更新以后也可能带着 APEX 的那个目录，系统照旧不用它）、API 级别读不出来、
/// APEX 的目录在但是空的，都读系统分区的；一处都没有的是空的（由 `sources` 报找不到）。
#[test]
fn android_reads_the_system_partition_when_the_updatable_store_does_not_count() {
    let both = [ANDROID_APEX, ANDROID_SYSTEM];
    for (why, sdk, filled) in [
        ("Android 13", Some(33), &both[..]),
        ("Android 7", Some(24), &both[..]),
        ("API 级别读不出来", None, &both[..]),
        ("APEX 的目录是空的", Some(34), &[ANDROID_SYSTEM][..]),
    ] {
        assert_eq!(
            on_android(&[], &both, filled, sdk, None),
            vec![dir(ANDROID_SYSTEM)],
            "{why}"
        );
    }
    assert_eq!(
        on_android(&[], &[ANDROID_SYSTEM], &[ANDROID_SYSTEM], Some(37), None),
        vec![dir(ANDROID_SYSTEM)],
        "没有 APEX 的那一处"
    );
    assert_eq!(on_android(&[], &[], &[], Some(37), None), vec![]);
}

/// 在 Termux 里另读 Termux 自己的证书库（`$PREFIX/etc/tls` 的 `cert.pem`、`certs/`），系统的照旧读（只多信）；`$PREFIX` 不是
/// 绝对路径、是空的不读；只有 Termux 的那一份的读那一份。
#[test]
fn android_also_reads_the_termux_store() {
    let prefix = "/data/data/com.termux/files/usr";
    let pem = "/data/data/com.termux/files/usr/etc/tls/cert.pem";
    let certs = "/data/data/com.termux/files/usr/etc/tls/certs";
    assert_eq!(
        on_android(
            &[pem],
            &[ANDROID_APEX, ANDROID_SYSTEM, certs],
            &[ANDROID_APEX, ANDROID_SYSTEM],
            Some(34),
            Some(prefix)
        ),
        vec![dir(ANDROID_APEX), file(pem), dir(certs)]
    );
    assert_eq!(
        on_android(&[pem], &[ANDROID_SYSTEM], &[], Some(30), Some(prefix)),
        vec![dir(ANDROID_SYSTEM), file(pem)],
        "没有人自己加的证书（没有 certs/）"
    );
    assert_eq!(
        on_android(&[pem], &[], &[], Some(30), Some(prefix)),
        vec![file(pem)],
        "只有 Termux 的"
    );
    for odd in ["", "data/data/com.termux/files/usr"] {
        assert_eq!(
            on_android(&[pem], &[ANDROID_SYSTEM], &[], Some(30), Some(odd)),
            vec![dir(ANDROID_SYSTEM)],
            "PREFIX={odd:?}"
        );
    }
    // 别的目录名带中文、表情的前缀也照拼。
    let odd = "/存储/😀";
    assert_eq!(
        on_android(&["/存储/😀/etc/tls/cert.pem"], &[], &[], None, Some(odd)),
        vec![file("/存储/😀/etc/tls/cert.pem")]
    );
}

/// 真的系统上（模拟器、手机）：API 级别读得出来；没设 `SSL_CERT_FILE`、`SSL_CERT_DIR` 时读的系统那一处照规矩（API 34 起 APEX 里
/// 有证书的是它），读出来的证书里有 Let's Encrypt 的根。编成 Android 的测试程序推进模拟器跑。
#[cfg(target_os = "android")]
#[test]
fn android_reads_the_store_the_system_uses() {
    let sdk = android_sdk().expect("读得出 ro.build.version.sdk");
    let apex_filled = std::fs::read_dir(ANDROID_APEX).is_ok_and(|mut d| d.next().is_some());
    let want = match sdk >= 34 && apex_filled {
        true => ANDROID_APEX,
        false => ANDROID_SYSTEM,
    };
    let found = sources(None, None, &|p| p.is_file(), &|p| p.is_dir()).expect("找得到");
    assert_eq!(found.first(), Some(&dir(want)), "API {sdk}");
    let found = android_roots(&found).expect("读得出");
    assert!(found.len() > 100, "{}", found.len());
}
