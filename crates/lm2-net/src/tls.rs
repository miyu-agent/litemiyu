//! 建 HTTPS 配置时用的那一套密码实现（2026-11-27 帮手五十二）：ring 的默认那一套，只把读本地私钥的那一块换掉。
//!
//! 程序里的 HTTPS 配置都不带客户端证书（`with_no_client_auth`），用不到读私钥。ring 的默认那一套另带着读 PKCS#8、RSA、ECDSA、
//! Ed25519 私钥并拿它签名的实现，有人引用它，链接时就留在程序里。这里换成一个明确回「不支持」的，别的（密码套件、密钥交换、
//! 随机源、验签的算法表）原样照 ring 的默认那一套。以后要加客户端证书（mTLS），这里要换回能签名的实现。

use std::sync::Arc;

use rustls::crypto::{CryptoProvider, KeyProvider};
use rustls::pki_types::PrivateKeyDer;
use rustls::sign::SigningKey;

/// 不读私钥：程序不带客户端证书。
#[derive(Debug)]
struct NoPrivateKeys;

impl KeyProvider for NoPrivateKeys {
    fn load_private_key(
        &self,
        _key: PrivateKeyDer<'static>,
    ) -> Result<Arc<dyn SigningKey>, rustls::Error> {
        Err(rustls::Error::General(
            "不带客户端证书，不读私钥".to_owned(),
        ))
    }
}

/// 建 HTTPS 配置用的密码实现：ring 的默认那一套，读私钥的那一块换成 [`NoPrivateKeys`]。
pub fn provider() -> Arc<CryptoProvider> {
    Arc::new(CryptoProvider {
        key_provider: &NoPrivateKeys,
        ..rustls::crypto::ring::default_provider()
    })
}

#[cfg(test)]
mod tests {
    use super::provider;

    /// 换掉的只有读私钥那一块：密码套件、密钥交换、验签的算法表和 ring 的默认那一套一样，读私钥的回错。
    #[test]
    fn only_the_key_loader_differs_from_the_ring_default() {
        let ours = provider();
        let ring = rustls::crypto::ring::default_provider();
        let suites = |p: &rustls::crypto::CryptoProvider| {
            p.cipher_suites
                .iter()
                .map(|s| s.suite())
                .collect::<Vec<_>>()
        };
        assert_eq!(suites(&ours), suites(&ring));
        let groups = |p: &rustls::crypto::CryptoProvider| {
            p.kx_groups.iter().map(|g| g.name()).collect::<Vec<_>>()
        };
        assert_eq!(groups(&ours), groups(&ring));
        assert_eq!(
            format!("{:?}", ours.signature_verification_algorithms),
            format!("{:?}", ring.signature_verification_algorithms)
        );
        let key = rustls::pki_types::PrivateKeyDer::Pkcs8(vec![0u8; 8].into());
        assert!(ours.key_provider.load_private_key(key).is_err());
    }
}
