//! 算法本身是库做的，这里查接得对不对：哪一种签名用哪一种钥匙、哪一种摘要，太短的钥匙收不收，换出来的密钥对不对。
use super::*;

/// `-` 是空的。
fn hex(s: &str) -> Vec<u8> {
    (0..s.len() / 2).map(|i| u8::from_str_radix(&s[2 * i..2 * i + 2], 16).unwrap()).collect()
}

fn sig(name: &str) -> Sig {
    let (key, sum) = name.split_once('-').unwrap();
    let key = match key {
        "p256" => P256,
        "p384" => P384,
        "pkcs1" => Pkcs1,
        "pss" => Pss,
        _ => panic!("{name}"),
    };
    Sig(key, [S256, S384, S512][["256", "384", "512"].iter().position(|s| *s == sum).unwrap()])
}

/// 数据的写法见文件开头。
#[test]
fn signatures_and_shared_secrets_agree_with_the_published_vectors() {
    let (mut alg, mut key, mut seen) = ("", Vec::new(), [0; 2]);
    for line in include_str!("crypto_vectors.txt").lines().filter(|l| !l.starts_with('#')) {
        let p: Vec<&str> = line.split(' ').collect();
        if p[0] == "key" {
            (alg, key) = (p[1], hex(p[2]));
            continue;
        }
        let good = p[0] == "ok";
        if alg == "ecdh" {
            // 平常的私钥是随机的，这里用给定的：走 `p256` 一样的算法，对面的点怎么读是我们自己写的那一处。
            let mine = p256::SecretKey::from_slice(&hex(p[1])).unwrap();
            let got = peer(&hex(p[2])).map(|t| p256::ecdh::diffie_hellman(mine.to_nonzero_scalar(), t.as_affine()).raw_secret_bytes().to_vec());
            assert_eq!(got, good.then(|| hex(p[3])), "{line}");
        } else {
            assert_eq!(sig(alg).verify_signature(&key, &hex(p[1]), &hex(p[2])).is_ok(), good, "{alg} {line}");
        }
        seen[good as usize] += 1;
    }
    assert!(seen[0] > 80 && seen[1] > 40, "{seen:?}");
}

/// 一种签名的数据拿给别的几种都不收：名单里没有写串的。
#[test]
fn a_signature_fits_only_its_own_scheme() {
    let all = include_str!("crypto_vectors.txt");
    let mut tried = std::collections::BTreeSet::new();
    for block in all.split("\nkey ").skip(1).filter(|b| !b.starts_with("ecdh")) {
        let (head, rest) = block.split_once('\n').unwrap();
        let (name, key) = head.split_once(' ').unwrap();
        let Some(line) = rest.lines().find(|l| l.starts_with("ok ")) else { continue };
        let p: Vec<&str> = line.split(' ').collect();
        for one in SIGS.all {
            let right = one.signature_alg_id() == sig(name).signature_alg_id() && one.public_key_alg_id() == sig(name).public_key_alg_id();
            assert_eq!(one.verify_signature(&hex(key), &hex(p[1]), &hex(p[2])).is_ok(), right, "{name} 拿给 {one:?}");
        }
        tried.insert(name.to_owned());
    }
    assert_eq!(tried.len(), SIGS.all.len(), "每一种都要有一条对的：{tried:?}");
    // 握手里认的几种：头一个是名字里说的那一种（TLS 1.3 只看它），后面的只换曲线，摘要一样。
    for (scheme, algs) in SIGS.mapping {
        let name = format!("{scheme:?}");
        assert!(algs.len() == if name.starts_with("ECDSA") { 2 } else { 1 }, "{name}");
        for (i, alg) in algs.iter().enumerate() {
            let is = format!("{alg:?}").to_uppercase();     // 例如 SIG(P256, S256)
            assert!(name.ends_with(&is[is.len() - 4..is.len() - 1]), "{name} {is}");
            assert!(!name.starts_with("ECDSA") || name.contains(&is[4..8]) == (i == 0), "{name} {is}");
        }
    }
}

/// TLS 1.2 从换出来的密钥算出别的密钥。数据：https://mailarchive.ietf.org/arch/msg/tls/fzVCzk-z3FShgGJ6DOXqM1ydxms/ ，`openssl kdf` 算的也是它。
#[test]
fn the_tls_1_2_key_derivation_agrees_with_the_published_vector() {
    let SupportedCipherSuite::Tls12(suite) = AES_RSA else { panic!() };
    let mut out = [0; 100];
    suite.prf_provider.for_secret(&mut out, &hex("9bbe436ba940f017b17652849a71db35"), b"test label", &hex("a0ba9f936cda311827a6f796ffd5198c"));
    assert_eq!(out[..], hex("e3f229ba727be17b8d122620557cd453c2aab21d07c3d495329b52d4e61edb5a6b301791e90d35c9c9a46b4e14baf9af0fa022f7077def17abfd3797c0564bab4fbc91666e9def9b97fce34f796789baa48082d122ee42c5a72e5a5110fff70187347b66"));
}

/// TLS 1.2 的一条记录：随机数、正文、核对码、类型、第几条，哪一样变了都解不开。和真的服务器说得通，在伪终端的检查里。
#[test]
fn a_changed_tls_1_2_record_does_not_open() {
    let old = |lead: [u8; 8]| Old(Sealer(Aes128Gcm::new(&[7; 16].into()), Iv::new([[1; 4].as_slice(), &lead].concat().try_into().unwrap())));
    let (mut seal, mut open) = (old([2; 8]), old([0; 8]));
    let text = "正文，结尾是表情😀".as_bytes();
    let mut sealed = |seq| {
        let msg = OutboundPlainMessage { typ: ContentType::ApplicationData, version: ProtocolVersion::TLSv1_2, payload: text.into() };
        seal.encrypt(msg, seq).unwrap().payload.as_ref().to_vec()
    };
    let mut opened = |mut raw: Vec<u8>, typ, seq| open.decrypt(InboundOpaqueMessage::new(typ, ProtocolVersion::TLSv1_2, &mut raw), seq).map(|m| m.payload.to_vec());
    let raw = sealed(5);
    assert_eq!(raw.len(), 8 + text.len() + 16);
    assert_ne!(raw[..8], sealed(6)[..8], "两条记录的随机数不能一样");
    assert_eq!(opened(raw.clone(), ContentType::ApplicationData, 5).unwrap(), text);
    for at in [0, 7, 8, raw.len() - 17, raw.len() - 16, raw.len() - 1] {
        let mut bad = raw.clone();
        bad[at] ^= 1;
        assert!(opened(bad, ContentType::ApplicationData, 5).is_err(), "第 {at} 个字节");
    }
    assert!(opened(raw.clone(), ContentType::ApplicationData, 6).is_err());
    assert!(opened(raw.clone(), ContentType::Handshake, 5).is_err());
    for n in [0, 23, raw.len() - 1] {
        assert!(opened(raw[..n].to_vec(), ContentType::ApplicationData, 5).is_err(), "只剩 {n} 个字节");
    }
}

/// 系统给不出随机数的，这一次连接不成，程序接着走；密钥不会是凑数的那一个。
#[test]
fn without_random_numbers_there_is_no_key_and_the_program_goes_on() {
    let ok = || P256Group.start().map(|x| x.pub_key().to_vec());
    assert_ne!(ok().unwrap(), ok().unwrap());
    let blind = move || {
        sys::no_random();
        assert_eq!(ok().unwrap_err(), Error::FailedToGetRandomBytes);
    };
    std::thread::spawn(blind).join().unwrap();
}
