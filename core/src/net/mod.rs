//! 网络层：HTTP/1.1 客户端、域名、代理、TLS（编译开关 `tls`，默认开）。只依赖 base。
#[cfg(feature = "tls")]
mod crypto;
pub mod dns;
pub mod http;
mod proxy;
mod tls;
pub mod trust;

/// SHA-256；不带加密的版本没有。算它的代码在 TLS 的那一段里，和握手一样用完就放掉。只有主线程叫它，见 `split::shed`。
pub fn digest(data: &[u8]) -> Option<[u8; 32]> {
    #[cfg(feature = "tls")]
    let got = Some(crypto::digest(data));
    #[cfg(feature = "tls")]
    tls::over();
    #[cfg(not(feature = "tls"))]
    let got = data.get(..0).and(None);
    got
}
