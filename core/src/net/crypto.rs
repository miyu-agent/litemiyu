//! 把 RustCrypto 的算法接到 rustls 上。算法一个都不自己写：这里写错了，人看不出来，密钥却可能交给了别人。
//!
//! 只放一定用得到的：换密钥 P-256、加密 AES-128-GCM、摘要 SHA-256（TLS 1.3 规定服务器都要支持这一套，只会 TLS 1.2 的也都会）；验证签名
//! （证书的、握手的）收 RSA 2048 到 4096 位的两种填充、ECDSA 的 P-256 和 P-384。

use std::sync::Arc;

use aes_gcm::{AeadInPlace, Aes128Gcm, KeyInit};
use p256::ecdh::EphemeralSecret;
use p256::ecdsa::signature::hazmat::PrehashVerifier;
use p256::elliptic_curve::rand_core::{self, CryptoRng, RngCore};
use rsa::pkcs1::DecodeRsaPublicKey;
use rsa::traits::PublicKeyParts;
use rsa::{Pkcs1v15Sign, Pss, RsaPublicKey};
use rustls::crypto::cipher::{
    AeadKey, InboundOpaqueMessage, InboundPlainMessage, Iv, KeyBlockShape, MessageDecrypter, MessageEncrypter, Nonce, OutboundOpaqueMessage,
    OutboundPlainMessage, PrefixedPayload, Tls12AeadAlgorithm, Tls13AeadAlgorithm, UnsupportedOperationError, make_tls12_aad, make_tls13_aad,
};
use rustls::crypto::tls12::PrfUsingHmac;
use rustls::crypto::tls13::HkdfUsingHmac;
use rustls::crypto::{self, ActiveKeyExchange, CipherSuiteCommon, CryptoProvider, GetRandomFailed, KeyExchangeAlgorithm, KeyProvider, SecureRandom, SharedSecret, SupportedKxGroup};
use rustls::pki_types::{AlgorithmIdentifier, InvalidSignature, PrivateKeyDer, SignatureVerificationAlgorithm, alg_id};
use rustls::sign::SigningKey;
use rustls::{CipherSuite, ConnectionTrafficSecrets, ContentType, Error, NamedGroup, PeerMisbehaved, ProtocolVersion, SignatureScheme, SupportedCipherSuite, Tls12CipherSuite, Tls13CipherSuite};
use sha2::{Digest, Sha256, Sha384, Sha512};

use crate::base::sys;

#[optimize(size)]
pub fn provider() -> CryptoProvider {
    CryptoProvider { cipher_suites: vec![AES, AES_RSA, AES_ECDSA], kx_groups: vec![&P256Group], signature_verification_algorithms: SIGS, secure_random: &System(false), key_provider: &NoKeys }
}

/// 系统的随机数；有一次填不出来的是真。
#[derive(Debug)]
struct System(bool);

impl SecureRandom for System {
    fn fill(&self, buf: &mut [u8]) -> Result<(), GetRandomFailed> {
        if sys::random(buf) { Ok(()) } else { Err(GetRandomFailed) }
    }
}

impl CryptoRng for System {}

impl RngCore for System {
    fn next_u32(&mut self) -> u32 {
        rand_core::impls::next_u32_via_fill(self)
    }

    fn next_u64(&mut self) -> u64 {
        rand_core::impls::next_u64_via_fill(self)
    }

    /// 这个接口没有地方交回「填不出来」：记下来，填上一样凑得成密钥的，叫它的（[`P256Group::start`]）看见了就不用。
    fn fill_bytes(&mut self, buf: &mut [u8]) {
        if !sys::random(buf) {
            self.0 = true;
            buf.fill(1);
        }
    }

    fn try_fill_bytes(&mut self, buf: &mut [u8]) -> Result<(), rand_core::Error> {
        self.fill_bytes(buf);
        Ok(())
    }
}

/// 我们这边不出示证书，没有私钥。
#[derive(Debug)]
struct NoKeys;

impl KeyProvider for NoKeys {
    fn load_private_key(&self, _: PrivateKeyDer<'static>) -> Result<Arc<dyn SigningKey>, Error> {
        Err(Error::General(String::new()))
    }
}

// ---- 摘要 ----

#[cold]
#[inline(never)] // `tools/apart.py` 照名字找它
pub fn digest(data: &[u8]) -> [u8; 32] {
    Sha256::digest(data).into()
}

struct Hash256;
struct Hashing(Sha256);

impl crypto::hash::Hash for Hash256 {
    #[optimize(size)]
    fn start(&self) -> Box<dyn crypto::hash::Context> {
        Box::new(Hashing(Sha256::new()))
    }

    fn hash(&self, data: &[u8]) -> crypto::hash::Output {
        crypto::hash::Output::new(&Sha256::digest(data))
    }

    fn output_len(&self) -> usize {
        32
    }

    fn algorithm(&self) -> crypto::hash::HashAlgorithm {
        crypto::hash::HashAlgorithm::SHA256
    }
}

impl crypto::hash::Context for Hashing {
    fn fork_finish(&self) -> crypto::hash::Output {
        crypto::hash::Output::new(&self.0.clone().finalize())
    }

    fn fork(&self) -> Box<dyn crypto::hash::Context> {
        Box::new(Hashing(self.0.clone()))
    }

    fn finish(self: Box<Self>) -> crypto::hash::Output {
        crypto::hash::Output::new(&self.0.finalize())
    }

    fn update(&mut self, data: &[u8]) {
        self.0.update(data)
    }
}

type Mac = hmac::Hmac<Sha256>;
struct Hmac256;
struct MacKey(Mac);

impl crypto::hmac::Hmac for Hmac256 {
    #[optimize(size)]
    fn with_key(&self, key: &[u8]) -> Box<dyn crypto::hmac::Key> {
        // 多长的密钥都收，不会不成。
        Box::new(MacKey(<Mac as hmac::Mac>::new_from_slice(key).unwrap()))
    }

    fn hash_output_len(&self) -> usize {
        32
    }
}

impl crypto::hmac::Key for MacKey {
    #[optimize(size)]
    fn sign_concat(&self, first: &[u8], middle: &[&[u8]], last: &[u8]) -> crypto::hmac::Tag {
        use hmac::Mac;
        let mut m = self.0.clone();
        m.update(first);
        middle.iter().for_each(|x| m.update(x));
        m.update(last);
        crypto::hmac::Tag::new(&m.finalize().into_bytes())
    }

    fn tag_len(&self) -> usize {
        32
    }
}

// ---- 加密 ----

/// 一把密钥至多加密 2^24 条记录，到了由 rustls 换（RFC 8446 5.5）；TLS 1.2 没有换这回事，到了就断开。
const fn common(suite: CipherSuite) -> CipherSuiteCommon {
    CipherSuiteCommon { suite, hash_provider: &Hash256, confidentiality_limit: 1 << 24 }
}

static AES: SupportedCipherSuite = SupportedCipherSuite::Tls13(&Tls13CipherSuite {
    common: common(CipherSuite::TLS13_AES_128_GCM_SHA256),
    hkdf_provider: &HkdfUsingHmac(&Hmac256),
    aead_alg: &Gcm,
    quic: None,
});

/// TLS 1.2 的：证书是 RSA 的、ECDSA 的各一种，别的都一样。`sign` 是对面在握手里能用哪些签名。
const fn old(suite: CipherSuite, sign: &'static [SignatureScheme]) -> Tls12CipherSuite {
    Tls12CipherSuite { common: common(suite), prf_provider: &PrfUsingHmac(&Hmac256), kx: KeyExchangeAlgorithm::ECDHE, sign, aead_alg: &Gcm }
}

static AES_RSA: SupportedCipherSuite = SupportedCipherSuite::Tls12(&old(
    CipherSuite::TLS_ECDHE_RSA_WITH_AES_128_GCM_SHA256,
    &[
        SignatureScheme::RSA_PSS_SHA256, SignatureScheme::RSA_PSS_SHA384, SignatureScheme::RSA_PSS_SHA512,
        SignatureScheme::RSA_PKCS1_SHA256, SignatureScheme::RSA_PKCS1_SHA384, SignatureScheme::RSA_PKCS1_SHA512,
    ],
));
static AES_ECDSA: SupportedCipherSuite =
    SupportedCipherSuite::Tls12(&old(CipherSuite::TLS_ECDHE_ECDSA_WITH_AES_128_GCM_SHA256, &[SignatureScheme::ECDSA_NISTP256_SHA256, SignatureScheme::ECDSA_NISTP384_SHA384]));

const TAG: usize = 16;
struct Gcm;
/// 密钥，和每条记录的随机数从哪算起：和记录的序号异或。
struct Sealer(Aes128Gcm, Iv);

impl Sealer {
    #[optimize(size)]
    fn new(key: AeadKey, iv: Iv) -> Sealer {
        // 长度照 `key_len`、`enc_key_len` 来，不会不成。
        Sealer(Aes128Gcm::new_from_slice(key.as_ref()).unwrap(), iv)
    }

    /// 加密 `out` 里 `from` 往后的，核对码接在后面。
    #[optimize(size)]
    fn seal(&self, n: u64, aad: &[u8], out: &mut PrefixedPayload, from: usize) -> Result<(), Error> {
        let tag = self.0.encrypt_in_place_detached(&Nonce::new(&self.1, n).0.into(), aad, &mut out.as_mut()[from..]).map_err(|_| Error::EncryptError)?;
        out.extend_from_slice(&tag);
        Ok(())
    }

    /// 就地解开；`sealed` 的末尾是核对码，不会比它短。
    #[optimize(size)]
    fn open(&self, n: u64, aad: &[u8], sealed: &mut [u8]) -> Result<(), Error> {
        let (body, tag) = sealed.split_at_mut(sealed.len() - TAG);
        self.0.decrypt_in_place_detached(&Nonce::new(&self.1, n).0.into(), aad, body, (&*tag).into()).map_err(|_| Error::DecryptError)
    }
}

impl Tls13AeadAlgorithm for Gcm {
    fn encrypter(&self, key: AeadKey, iv: Iv) -> Box<dyn MessageEncrypter> {
        Box::new(Sealer::new(key, iv))
    }

    fn decrypter(&self, key: AeadKey, iv: Iv) -> Box<dyn MessageDecrypter> {
        Box::new(Sealer::new(key, iv))
    }

    fn key_len(&self) -> usize {
        16
    }

    fn extract_keys(&self, _: AeadKey, _: Iv) -> Result<ConnectionTrafficSecrets, UnsupportedOperationError> {
        Err(UnsupportedOperationError)
    }
}

impl MessageEncrypter for Sealer {
    #[optimize(size)]
    fn encrypt(&mut self, msg: OutboundPlainMessage<'_>, seq: u64) -> Result<OutboundOpaqueMessage, Error> {
        let len = self.encrypted_payload_len(msg.payload.len());
        let mut out = PrefixedPayload::with_capacity(len);
        out.extend_from_chunks(&msg.payload);
        out.extend_from_slice(&msg.typ.to_array());
        self.seal(seq, &make_tls13_aad(len), &mut out, 0)?;
        Ok(OutboundOpaqueMessage::new(ContentType::ApplicationData, ProtocolVersion::TLSv1_2, out))
    }

    fn encrypted_payload_len(&self, len: usize) -> usize {
        len + 1 + TAG
    }
}

impl MessageDecrypter for Sealer {
    fn decrypt<'a>(&mut self, mut msg: InboundOpaqueMessage<'a>, seq: u64) -> Result<InboundPlainMessage<'a>, Error> {
        let len = msg.payload.len();
        let at = len.checked_sub(TAG).ok_or(Error::DecryptError)?;
        self.open(seq, &make_tls13_aad(len), &mut msg.payload)?;
        msg.payload.truncate(at);
        msg.into_tls13_unpadded_message()
    }
}

/// TLS 1.2 的记录（RFC 5288）：随机数后 8 个字节写在记录前面，类型不加密，也算进核对码。
struct Old(Sealer);
const LEAD: usize = 8;

impl Old {
    #[optimize(size)]
    fn new(key: AeadKey, salt: &[u8], lead: &[u8; LEAD]) -> Old {
        let mut iv = [0; 12];
        iv[..4].copy_from_slice(salt);
        iv[4..].copy_from_slice(lead);
        Old(Sealer::new(key, Iv::new(iv)))
    }
}

impl Tls12AeadAlgorithm for Gcm {
    fn encrypter(&self, key: AeadKey, iv: &[u8], extra: &[u8]) -> Box<dyn MessageEncrypter> {
        Box::new(Old::new(key, iv, extra.try_into().unwrap()))
    }

    fn decrypter(&self, key: AeadKey, iv: &[u8]) -> Box<dyn MessageDecrypter> {
        Box::new(Old::new(key, iv, &[0; LEAD]))
    }

    fn key_block_shape(&self) -> KeyBlockShape {
        KeyBlockShape { enc_key_len: 16, fixed_iv_len: 4, explicit_nonce_len: LEAD }
    }

    fn extract_keys(&self, _: AeadKey, _: &[u8], _: &[u8]) -> Result<ConnectionTrafficSecrets, UnsupportedOperationError> {
        Err(UnsupportedOperationError)
    }
}

impl MessageEncrypter for Old {
    #[optimize(size)]
    fn encrypt(&mut self, msg: OutboundPlainMessage<'_>, seq: u64) -> Result<OutboundOpaqueMessage, Error> {
        let len = msg.payload.len();
        let mut out = PrefixedPayload::with_capacity(self.encrypted_payload_len(len));
        out.extend_from_slice(&Nonce::new(&self.0.1, seq).0[4..]);
        out.extend_from_chunks(&msg.payload);
        self.0.seal(seq, &make_tls12_aad(seq, msg.typ, msg.version, len), &mut out, LEAD)?;
        Ok(OutboundOpaqueMessage::new(msg.typ, msg.version, out))
    }

    fn encrypted_payload_len(&self, len: usize) -> usize {
        LEAD + len + TAG
    }
}

impl MessageDecrypter for Old {
    fn decrypt<'a>(&mut self, mut msg: InboundOpaqueMessage<'a>, seq: u64) -> Result<InboundPlainMessage<'a>, Error> {
        let len = msg.payload.len().checked_sub(LEAD + TAG).ok_or(Error::DecryptError)?;
        // 一条记录至多装 2^14 个字节（RFC 5246 6.2.1）。
        if len > 1 << 14 {
            return Err(Error::PeerSentOversizedRecord);
        }
        let aad = make_tls12_aad(seq, msg.typ, msg.version, len);
        let (lead, sealed) = msg.payload.split_at_mut(LEAD);
        self.0.open(u64::from_be_bytes((&*lead).try_into().unwrap()), &aad, sealed)?;
        Ok(msg.into_plain_message_range(LEAD..LEAD + len))
    }
}

// ---- 换密钥 ----

#[derive(Debug)]
struct P256Group;
struct Exchange(EphemeralSecret, p256::EncodedPoint);

/// 对面的点。不在曲线上的、是无穷远的，库读的时候就不收；只许不压缩的写法（65 个字节）。
#[optimize(size)]
fn peer(point: &[u8]) -> Option<p256::PublicKey> {
    p256::PublicKey::from_sec1_bytes(point).ok().filter(|_| point.len() == 65)
}

impl SupportedKxGroup for P256Group {
    #[optimize(size)]
    fn start(&self) -> Result<Box<dyn ActiveKeyExchange>, Error> {
        let mut from = System(false);
        let mine = EphemeralSecret::random(&mut from);
        if from.0 {
            return Err(GetRandomFailed.into());
        }
        let public = p256::EncodedPoint::from(mine.public_key());
        Ok(Box::new(Exchange(mine, public)))
    }

    fn name(&self) -> NamedGroup {
        NamedGroup::secp256r1
    }
}

impl ActiveKeyExchange for Exchange {
    #[optimize(size)]
    fn complete(self: Box<Self>, theirs: &[u8]) -> Result<SharedSecret, Error> {
        let theirs = peer(theirs).ok_or(Error::PeerMisbehaved(PeerMisbehaved::InvalidKeyShare))?;
        let secret = SharedSecret::from(&self.0.diffie_hellman(&theirs).raw_secret_bytes()[..]);
        super::tls::over(); // 算密钥的一批：接着只剩解开、读懂对面的话
        Ok(secret)
    }

    fn pub_key(&self) -> &[u8] {
        self.1.as_bytes()
    }

    fn group(&self) -> NamedGroup {
        NamedGroup::secp256r1
    }
}

// ---- 验证签名 ----

/// 用哪一种钥匙、哪一种摘要。
#[derive(Debug)]
struct Sig(Key, Sum);

#[derive(Debug, Clone, Copy)]
enum Key {
    P256,
    P384,
    /// RSA 的两种填充。
    Pkcs1,
    Pss,
}

#[derive(Debug, Clone, Copy)]
enum Sum {
    S256,
    S384,
    S512,
}
use Key::*;
use Sum::*;

pub static SIGS: crypto::WebPkiSupportedAlgorithms = crypto::WebPkiSupportedAlgorithms {
    all: &[
        &Sig(P256, S256), &Sig(P256, S384), &Sig(P384, S256), &Sig(P384, S384),
        &Sig(Pkcs1, S256), &Sig(Pkcs1, S384), &Sig(Pkcs1, S512), &Sig(Pss, S256), &Sig(Pss, S384), &Sig(Pss, S512),
    ],
    // 握手里签的；证书里的（PKCS#1）也要在这里报给对面，它照着挑证书。TLS 1.3 只看每行的头一个：签名的名字定了用哪条曲线；
    // TLS 1.2 只定了摘要，两条曲线都算。
    mapping: &[
        (SignatureScheme::ECDSA_NISTP256_SHA256, &[&Sig(P256, S256), &Sig(P384, S256)]),
        (SignatureScheme::ECDSA_NISTP384_SHA384, &[&Sig(P384, S384), &Sig(P256, S384)]),
        (SignatureScheme::RSA_PSS_SHA256, &[&Sig(Pss, S256)]),
        (SignatureScheme::RSA_PSS_SHA384, &[&Sig(Pss, S384)]),
        (SignatureScheme::RSA_PSS_SHA512, &[&Sig(Pss, S512)]),
        (SignatureScheme::RSA_PKCS1_SHA256, &[&Sig(Pkcs1, S256)]),
        (SignatureScheme::RSA_PKCS1_SHA384, &[&Sig(Pkcs1, S384)]),
        (SignatureScheme::RSA_PKCS1_SHA512, &[&Sig(Pkcs1, S512)]),
    ],
};

impl Sig {
    /// `sum` 是 `msg` 的摘要。钥匙、签名的写法不对的都是 `None`。
    #[optimize(size)]
    fn check(&self, key: &[u8], sum: &[u8], sig: &[u8]) -> Option<()> {
        match self.0 {
            P256 => by_p256(key, sum, sig),
            P384 => by_p384(key, sum, sig),
            Pkcs1 | Pss => {
                // 比 4096 位长的，库自己不收。
                let key = RsaPublicKey::from_pkcs1_der(key).ok().filter(|k| k.size() >= 256)?;
                match (self.0, self.1) {
                    (Pkcs1, S256) => key.verify(Pkcs1v15Sign::new::<Sha256>(), sum, sig),
                    (Pkcs1, S384) => key.verify(Pkcs1v15Sign::new::<Sha384>(), sum, sig),
                    (Pkcs1, _) => key.verify(Pkcs1v15Sign::new::<Sha512>(), sum, sig),
                    (_, S256) => key.verify(Pss::new::<Sha256>(), sum, sig),
                    (_, S384) => key.verify(Pss::new::<Sha384>(), sum, sig),
                    (_, _) => key.verify(Pss::new::<Sha512>(), sum, sig),
                }
                .ok()
            }
        }
    }
}

/// 两条曲线的各在自己的函数里，P-384 的再拆出读公钥、读签名：写在一起，编译器会把底下算数的几个抄进来好几份。
#[inline(never)]
#[optimize(size)]
fn by_p256(key: &[u8], sum: &[u8], sig: &[u8]) -> Option<()> {
    p256::ecdsa::VerifyingKey::from_sec1_bytes(key).ok()?.verify_prehash(sum, &p256::ecdsa::Signature::from_der(sig).ok()?).ok()
}

#[inline(never)]
#[optimize(size)]
fn by_p384(key: &[u8], sum: &[u8], sig: &[u8]) -> Option<()> {
    p384_key(key)?.verify_prehash(sum, &p384_sig(sig)?).ok()
}

#[inline(never)]
#[optimize(size)]
fn p384_key(key: &[u8]) -> Option<p384::ecdsa::VerifyingKey> {
    p384::ecdsa::VerifyingKey::from_sec1_bytes(key).ok()
}

#[inline(never)]
#[optimize(size)]
fn p384_sig(sig: &[u8]) -> Option<p384::ecdsa::Signature> {
    p384::ecdsa::Signature::from_der(sig).ok()
}

impl SignatureVerificationAlgorithm for Sig {
    #[optimize(size)]
    fn verify_signature(&self, key: &[u8], msg: &[u8], sig: &[u8]) -> Result<(), InvalidSignature> {
        // 握手里算得最多的一段，走的是单独一大批代码：和前后的不叠在一起。
        super::tls::over();
        let good = match self.1 {
            S256 => self.check(key, &Sha256::digest(msg), sig),
            S384 => self.check(key, &Sha384::digest(msg), sig),
            S512 => self.check(key, &Sha512::digest(msg), sig),
        };
        super::tls::over();
        good.ok_or(InvalidSignature)
    }

    fn public_key_alg_id(&self) -> AlgorithmIdentifier {
        match self.0 {
            P256 => alg_id::ECDSA_P256,
            P384 => alg_id::ECDSA_P384,
            Pkcs1 | Pss => alg_id::RSA_ENCRYPTION,
        }
    }

    fn signature_alg_id(&self) -> AlgorithmIdentifier {
        match (self.0, self.1) {
            (P256 | P384, S256) => alg_id::ECDSA_SHA256,
            (P256 | P384, _) => alg_id::ECDSA_SHA384,
            (Pkcs1, S256) => alg_id::RSA_PKCS1_SHA256,
            (Pkcs1, S384) => alg_id::RSA_PKCS1_SHA384,
            (Pkcs1, S512) => alg_id::RSA_PKCS1_SHA512,
            (Pss, S256) => alg_id::RSA_PSS_SHA256,
            (Pss, S384) => alg_id::RSA_PSS_SHA384,
            (Pss, S512) => alg_id::RSA_PSS_SHA512,
        }
    }
}

#[cfg(test)]
#[path = "crypto_tests.rs"]
mod tests;
