//! lm2-net 的端到端测试：只连本机，服务器是测试里起的（明文用标准库，TLS 用 rustls 加现造的证书）。

mod plain;
mod proxy;
mod redirect;
mod reuse;
mod support;
mod timing;
mod tls;
