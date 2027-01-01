//! 握手里对面拿证书的私钥签的那一下，真的验了没有：拿着别人的真证书、没有私钥的，不能当真。证书本身验得对不对，在伪终端的检查里跟真的服务器说。
use rustls::client::Resumption;
use rustls::client::danger::ServerCertVerifier;
use rustls::internal::msgs::codec::{Codec, Reader};
use rustls::pki_types::CertificateDer;
use rustls::{DigitallySignedStruct, SignatureScheme};

use super::on::{Roots, config};

/// `openssl` 做的：P-256 的证书，和它的私钥给 [`SAID`] 签的名（ECDSA，摘要是 SHA-256 的、SHA-384 的）。
const CERT: &str = "308201433081eaa00302010202145f10c6340cf50065af32167a5387d4421d4a5b87300a06082a8648ce3d0403023011310f300d06035504030c06612e74657374301e170d323631323232 \
    3232313134335a170d3237303132313232313134335a3011310f300d06035504030c06612e746573743059301306072a8648ce3d020106082a8648ce3d03010703420004e737c6c61371d8 \
    8834d6f3fb0720468b2947787b6a6a54d257c0e1d051a5147c181b00d58726410a770a3c9b978f149ec0dc13bb7668afea9b7a8017949ee2e8a320301e30090603551d1304023000301106 \
    03551d11040a30088206612e74657374300a06082a8648ce3d040302034800304502200700fe180790cef1008a06b23c130b78aa03f8fff1802e9c8402959c3cff3633022100cd527077f1 \
    a493b5109f0e1c23c8f1e4eb859666f8304210e2660bc366654764";
const SIGN: &str = "3046022100f803a3265fd78a424b5c6e5199cead778e6788176e5b3da427eb9d872437f997022100f1479f48bac8ba9c9914109ccf5f75cdb87688f71381ebf8c22aed8fd3cc764b";
const SIGN_384: &str = "30450220716860d8d6dbd6cc1b7d5ace0dafed987283ffce1738adae9dc52bd21c97370b022100cf4c04df6000473617b20a8d15df4c855acda92d43816f8ae84e9b760730a228";
const SAID: &str = "握手的记录，结尾是表情😀";

fn hex(s: &str) -> Vec<u8> {
    let s: Vec<u32> = s.chars().filter_map(|c| c.to_digit(16)).collect();
    s.chunks(2).map(|c| (c[0] * 16 + c[1]) as u8).collect()
}

#[test]
fn a_server_without_the_key_of_its_certificate_is_refused() {
    let (cert, roots) = (CertificateDer::from(hex(CERT)), Roots(Default::default()));
    // TLS 1.2 收不收，TLS 1.3 收不收。
    let good = |said: &str, scheme: SignatureScheme, sign: &[u8]| {
        let mut raw = u16::from(scheme).to_be_bytes().to_vec();
        raw.extend_from_slice(&(sign.len() as u16).to_be_bytes());
        raw.extend_from_slice(sign);
        let signed = DigitallySignedStruct::read(&mut Reader::init(&raw)).unwrap();
        (roots.verify_tls12_signature(said.as_bytes(), &cert, &signed).is_ok(), roots.verify_tls13_signature(said.as_bytes(), &cert, &signed).is_ok())
    };
    let (sign, p256, p384) = (hex(SIGN), SignatureScheme::ECDSA_NISTP256_SHA256, SignatureScheme::ECDSA_NISTP384_SHA384);
    assert_eq!(good(SAID, p256, &sign), (true, true));
    assert_eq!(good("别的一次握手", p256, &sign), (false, false));
    for at in [10, sign.len() - 1] {
        let mut bad = sign.clone();
        bad[at] ^= 1;
        assert_eq!(good(SAID, p256, &bad), (false, false), "第 {at} 个字节");
    }
    assert_eq!(good(SAID, p256, b""), (false, false));
    // 签名对，说的却是另一种。
    for scheme in [p384, SignatureScheme::RSA_PSS_SHA256, SignatureScheme::RSA_PKCS1_SHA256, SignatureScheme::ED25519] {
        assert_eq!(good(SAID, scheme, &sign), (false, false), "{scheme:?}");
    }
    // P-256 的证书配 SHA-384：TLS 1.2 可以，TLS 1.3 不可以。
    assert_eq!(good(SAID, p384, &hex(SIGN_384)), (true, false));
}

/// 根证书从 `Held` 来：里面有的认，没有的说不受信任，还要另问；说了一半的、没有问到的，一张都不认。
#[test]
fn a_certificate_is_checked_against_the_answer_and_nothing_else() {
    use crate::base::roots::fake::{self, What};
    use crate::net::trust::Trust;
    use rustls::pki_types::{ServerName, UnixTime};
    let der: &'static [u8] = hex(CERT).leak();
    let (cert, name) = (CertificateDer::from(der), ServerName::try_from("a.test").unwrap());
    // 证书写的是 2026-12-22 起的三十天。
    let now = UnixTime::since_unix_epoch(core::time::Duration::from_secs(1_798_300_000));
    let (trust, door) = (Trust::fake(), fake::shut());
    let check = |what: Option<What>| {
        let held = trust.ask(true);
        if let Some(what) = what {
            door.open(what);
        }
        let got = Roots(held.clone()).verify_server_cert(&cert, &[], &name, &[], now).map(|_| ()).map_err(|e| super::on::said(&e).0);
        // 收到握手失败的那一处（`Tls::pull`）会这样说。
        if got.as_ref().is_err_and(|why| why.ends_with("is not trusted")) {
            held.doubt();
        }
        got
    };
    let (none, who) = (String::from("no trusted root certificates were found; set SSL_CERT_FILE"), String::from("the provider's certificate is not trusted"));
    assert_eq!(check(None), Err(none.clone()));
    assert_eq!((check(Some(What::Told(&[b"x"]))), fake::asked()), (Err(who), 1));
    // 验不过的，下一次另问：人这时加了信任，就连得上。以后接着用这一份。
    assert_eq!((check(Some(What::Told(vec![&b"x"[..], der].leak()))), fake::asked()), (Ok(()), 2));
    assert_eq!((check(None), fake::asked()), (Ok(()), 2));
    fake::shut();
    let trust = Trust::fake();
    for (n, what) in [What::Late, What::Nothing].into_iter().enumerate() {
        let held = trust.ask(true);
        door.open(what);
        assert_eq!((Roots(held).verify_server_cert(&cert, &[], &name, &[], now).is_err(), fake::asked()), (true, n + 1));
    }
}

/// TLS 1.2 里不强求扩展主密钥，靠的是它防的那几种攻击要用到的都没有（见 `config`）。这一条红了，先写上 `require_ems = true`。
/// 重新协商在伪终端的检查里拿真的服务器试。
#[test]
fn nothing_that_needs_the_extended_master_secret_is_on() {
    let c = config(Default::default()).unwrap();
    let resumes = |r: &Resumption| format!("{r:?}");
    assert_eq!(resumes(&c.resumption), resumes(&Resumption::disabled()));
    assert_ne!(resumes(&c.resumption), resumes(&Resumption::default()));
    assert!(!c.client_auth_cert_resolver.has_certs());
}

/// 程序里带的那一批里有 7.0 缺的 ISRG Root；只加对面说到的，系统里已经有的不重复加；人指定了证书的一张都不加。
#[cfg(target_os = "android")]
#[test]
fn the_roots_we_carry_fill_in_for_an_old_system() {
    let mut roots = rustls::RootCertStore::empty();
    let isrg = |name: &[u8]| name.windows(12).any(|w| w == b"ISRG Root X1");
    if std::env::var_os("SSL_CERT_FILE").is_some() {
        assert!(!super::on::bundled(&mut roots, &isrg) && roots.is_empty());
        return;
    }
    assert!(super::on::bundled(&mut roots, &|_| false) && roots.is_empty());
    for _ in 0..2 {
        assert!(super::on::bundled(&mut roots, &isrg));
        assert_eq!(roots.len(), 1);
    }
    assert!(super::on::bundled(&mut roots, &|_| true) && roots.len() == webpki_roots::TLS_SERVER_ROOTS.len());
    let me = std::process::Command::new(std::env::current_exe().unwrap()).args(["--exact", "net::tls::tests::the_roots_we_carry_fill_in_for_an_old_system"]).env("SSL_CERT_FILE", "/没有").output().unwrap();
    assert!(me.status.success() && String::from_utf8_lossy(&me.stdout).contains("1 passed"));
}
