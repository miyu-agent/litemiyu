//! TLS（1.3 和 1.2）的一层，夹在套接字和 HTTP 之间。协议是 rustls 做的，算法见 [`super::crypto`]；这里只接套接字、找根证书、说明为什么没成。
#[cfg(not(feature = "tls"))]
pub fn open(_: &str, _: super::trust::Held) -> Result<Box<dyn super::http::Layer>, (String, bool)> {
    Err((String::from("this build has no https support; the url must start with http://"), true))
}

/// 叫 [`open`] 以前先叫它。握手是一次对话里占得最多的时候：少用的那一段先放掉，刚用过它的（压缩、载入会话）不和握手的代码叠在一起。这一层的代码要在
/// 走进去以前切开：没有切开时缺一页，内核至多带进 64 kB。
#[cold]
pub fn ready() {
    #[cfg(feature = "tls")]
    {
        crate::base::split::rest();
        crate::base::split::cut(open as *const () as usize);
    }
}

/// 握完手了、握手时做完了一段，或者一条加密的连接关了：这一层的代码、用过的栈都放掉，再用到时读回来。一段里用到的挨着放，名单是 `tools/tls.txt`。
/// 不标少用的：握手的每一段都走到它，它自己在少用的那一段里，每放一次又带回来几片。
#[inline(never)]
pub fn over() {
    #[cfg(feature = "tls")]
    crate::base::split::shed(open as *const () as usize);
}

#[cfg(feature = "tls")]
pub use on::open;

#[cfg(all(test, feature = "tls"))]
#[path = "tls_tests.rs"]
mod tests;

#[cfg(feature = "tls")]
mod on {
    use std::io::{self, Read, Write};
    use std::sync::Arc;

    use rustls::client::danger::{HandshakeSignatureValid, ServerCertVerified, ServerCertVerifier};
    use rustls::client::{Resumption, verify_server_cert_signed_by_trust_anchor, verify_server_name};
    use rustls::pki_types::{CertificateDer, ServerName, UnixTime};
    use rustls::server::ParsedCertificate;
    use rustls::version::{TLS12, TLS13};
    use rustls::{CertificateError as Bad, ClientConfig, ClientConnection, DigitallySignedStruct, Error, InvalidMessage, RootCertStore, SignatureScheme};

    use crate::base::{fsx, split, sys};
    use crate::net::crypto;
    use crate::net::http::{BEGUN, LEFT, Layer, SHAKES, WAITS};
    use crate::net::trust::{self, Held};

    struct Tls {
        c: ClientConnection,
        begun: bool,
        why: (String, bool),
        #[cfg(any(target_os = "macos", test))]
        trust: Held,
    }

    /// TLS 1.2 里不强求扩展主密钥（RFC 7627）：OpenSSL 1.0.2 一代的服务器不会。它防的几种攻击要靠会话恢复、重新协商、客户端的证书，
    /// 这里一样都没有（重新协商 rustls 不做）。要打开哪一样，先写 `require_ems = true`；`tls_tests.rs` 有一条看着。
    #[optimize(size)]
    pub(super) fn config(trust: Held) -> Result<ClientConfig, Error> {
        ClientConfig::builder_with_provider(Arc::new(crypto::provider())).with_protocol_versions(&[&TLS13, &TLS12]).map(|c| {
            let mut c = c.dangerous().with_custom_certificate_verifier(Arc::new(Roots(trust))).with_no_client_auth();
            c.resumption = Resumption::disabled();
            c
        })
    }

    /// 和 `host` 的一条加密连接，还没有开始说。信任哪些根证书问 `trust`。
    #[inline(never)]
    #[optimize(size)]
    pub fn open(host: &str, trust: Held) -> Result<Box<dyn Layer>, (String, bool)> {
        let name = ServerName::try_from(host.to_owned()).map_err(|_| (String::from("the host name in the url is not valid"), true))?;
        let made = config(trust.clone()).and_then(|c| ClientConnection::new(Arc::new(c), name));
        Ok(Box::new(Tls { c: made.map_err(|e| said(&e))?, begun: false, why: Default::default(), #[cfg(any(target_os = "macos", test))] trust }))
    }

    /// 给 rustls 读写的套接字。
    struct Sock(sys::Fd);

    fn done(n: isize) -> io::Result<usize> {
        usize::try_from(n).map_err(|_| io::Error::last_os_error())
    }

    impl Read for Sock {
        fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
            done(sys::recv(self.0, buf))
        }
    }

    impl Write for Sock {
        fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
            done(sys::send(self.0, bytes))
        }

        fn flush(&mut self) -> io::Result<()> {
            Ok(())
        }
    }

    impl Tls {
        /// 攒着的发掉；没发完的是 `EAGAIN`。
        fn flush(&mut self, fd: sys::Fd) -> io::Result<()> {
            while self.c.wants_write() {
                self.c.write_tls(&mut Sock(fd))?;
                self.begun = true;
            }
            Ok(())
        }

        /// 收一次、解开；交回收到了几个字节。
        #[optimize(size)]
        fn pull(&mut self, fd: sys::Fd) -> io::Result<usize> {
            let n = self.c.read_tls(&mut Sock(fd))?;
            let shaking = self.c.is_handshaking();
            match self.c.process_new_packets() {
                Ok(_) => {}
                Err(e) => {
                    let _ = self.flush(fd); // 告诉对面为什么断
                    // 人看到以后可能去改信任设置：下一次另问。
                    #[cfg(any(target_os = "macos", test))]
                    if matches!(e, Error::InvalidCertificate(Bad::UnknownIssuer)) {
                        self.trust.doubt();
                    }
                    // 握手时说不拢的，再来一次也一样；握完以后解不开、对面说不要了的，是路上坏了。
                    self.why = (if shaking { said(&e).0 } else { "the encrypted connection failed".into() }, shaking);
                    return Err(io::Error::from_raw_os_error(sys::EPROTO));
                }
            }
            Ok(n)
        }

        #[optimize(size)]
        fn try_send(&mut self, fd: sys::Fd, bytes: &[u8]) -> io::Result<usize> {
            let greeting = !self.begun;
            self.flush(fd)?;
            if greeting {
                super::over(); // 招呼发出去了：等对面回话的这一阵，只占下面试收一次用到的几片（量过 24 kB）
            }
            while self.c.is_handshaking() {
                split::rest(); // 等着的时候界面画过几笔，少用的那一段又载入过
                if self.pull(fd)? == 0 {
                    return Err(io::Error::from_raw_os_error(sys::ECONNRESET));
                }
                self.flush(fd)?;
                if !self.c.is_handshaking() {
                    super::over(); // 握手用过的先放掉：接着只用得到加密、解密那一小部分
                    split::rest(); // 接着生成正文，又是另一批
                }
            }
            let n = self.c.writer().write(bytes)?;
            if n > 0 {
                let _ = self.flush(fd); // 没发完的留在里面，下一次先发它；出的错也是下一次报
            }
            Ok(n)
        }

        #[optimize(size)]
        fn try_recv(&mut self, fd: sys::Fd, buf: &mut [u8]) -> io::Result<usize> {
            loop {
                match self.c.reader().read(buf) {
                    Ok(n) => return Ok(n),
                    Err(e) if e.kind() == io::ErrorKind::WouldBlock => {}
                    // 没说再见就关了：正文收没收全，由它的长度、分块说了算。
                    Err(_) => return Ok(0),
                }
                let _ = self.flush(fd);
                self.pull(fd)?;
            }
        }
    }

    fn code(r: io::Result<usize>) -> isize {
        r.map_or_else(|e| fsx::fail(e.raw_os_error().unwrap_or(sys::EIO)), |n| n as isize)
    }

    impl Layer for Tls {
        fn send(&mut self, fd: sys::Fd, bytes: &[u8]) -> isize {
            code(self.try_send(fd, bytes))
        }

        fn recv(&mut self, fd: sys::Fd, buf: &mut [u8]) -> isize {
            code(self.try_recv(fd, buf))
        }

        fn now(&self) -> u8 {
            let shakes = self.c.is_handshaking();
            SHAKES * shakes as u8 | WAITS * (shakes && !self.c.wants_write()) as u8 | LEFT * !self.c.wants_read() as u8 | BEGUN * self.begun as u8
        }

        fn why(&mut self) -> (String, bool) {
            core::mem::take(&mut self.why)
        }
    }

    #[optimize(size)]
    pub(super) fn said(e: &Error) -> (String, bool) {
        let why = match e {
            Error::InvalidCertificate(bad) => match bad {
                Bad::Expired | Bad::ExpiredContext { .. } => "the provider's certificate has expired",
                Bad::NotValidYet | Bad::NotValidYetContext { .. } => "the provider's certificate is not valid yet; check the system clock",
                Bad::NotValidForName | Bad::NotValidForNameContext { .. } => "the provider's certificate is for another host name",
                Bad::UnknownIssuer => "the provider's certificate is not trusted",
                _ => "the provider's certificate is not valid",
            },
            Error::General(why) => why,
            Error::AlertReceived(_) | Error::PeerIncompatible(_) => "the provider does not support TLS 1.2 or 1.3 with AES-128-GCM",
            // 头一个字节就不是 TLS：多半是只说 http 的服务，回了一句看不懂。不劝人改成 http：路上有人把连接换成明文时，看着也是这样。
            Error::InvalidMessage(InvalidMessage::InvalidContentType) => "the provider does not use encryption; check the url's scheme and port",
            _ => "the encrypted connection failed",
        };
        (why.into(), true)
    }

    /// 系统的以外，再信程序里带的 Mozilla 的那一批：名字 `seen` 过、系统里没有的加进去。旧的 Android 自带的太旧，又不跟着系统更新：7.0 里没有
    /// Let's Encrypt 的 ISRG Root。人另外指定了证书的只信他指定的，交回假。
    #[cfg(target_os = "android")]
    #[cold]
    pub(super) fn bundled(roots: &mut RootCertStore, seen: &dyn Fn(&[u8]) -> bool) -> bool {
        if ["SSL_CERT_FILE", "SSL_CERT_DIR"].iter().any(|name| std::env::var_os(name).is_some_and(|v| !v.is_empty())) {
            return false;
        }
        let new = |a: &&rustls::pki_types::TrustAnchor| !roots.roots.iter().any(|r| (&r.subject, &r.subject_public_key_info) == (&a.subject, &a.subject_public_key_info));
        let more: Vec<_> = webpki_roots::TLS_SERVER_ROOTS.iter().filter(|a| seen(&a.subject)).filter(new).cloned().collect();
        roots.extend(more);
        true
    }

    /// 验证对面的证书。系统的根证书到这一刻才读，边读边找：只留名字在对面那几张证书里出现过的（一两张），别的不解、不留。
    #[derive(Debug)]
    pub(super) struct Roots(pub(super) Held);

    impl ServerCertVerifier for Roots {
        #[optimize(size)]
        fn verify_server_cert(&self, leaf: &CertificateDer<'_>, more: &[CertificateDer<'_>], name: &ServerName<'_>, _: &[u8], now: UnixTime) -> Result<ServerCertVerified, Error> {
            // 解证书、找根证书用的又是一批。每验一个签名，前后也各放一次（`crypto.rs` 的 `verify_signature`）。
            super::over();
            let cert = ParsedCertificate::try_from(leaf)?;
            let mut roots = RootCertStore::empty();
            let found = self.0.each(&mut |der| {
                if let Ok(root) = webpki::anchor_from_trusted_cert(&CertificateDer::from(der)) {
                    let name = &*root.subject;
                    if !name.is_empty() && core::iter::once(leaf).chain(more).any(|c| c.windows(name.len()).any(|w| w == name)) {
                        roots.roots.push(root.to_owned());
                    }
                }
            });
            #[cfg(target_os = "android")]
            let found = bundled(&mut roots, &|name| core::iter::once(leaf).chain(more).any(|c| c.windows(name.len()).any(|w| w == name))) | found;
            if !found {
                return Err(Error::General(trust::NONE.into()));
            }
            split::rest(); // 读证书文件用过的
            verify_server_cert_signed_by_trust_anchor(&cert, &roots, more, now, crypto::SIGS.all)?;
            verify_server_name(&cert, name)?;
            Ok(ServerCertVerified::assertion())
        }

        fn verify_tls12_signature(&self, said: &[u8], cert: &CertificateDer<'_>, signed: &DigitallySignedStruct) -> Result<HandshakeSignatureValid, Error> {
            rustls::crypto::verify_tls12_signature(said, cert, signed, &crypto::SIGS)
        }

        fn verify_tls13_signature(&self, said: &[u8], cert: &CertificateDer<'_>, signed: &DigitallySignedStruct) -> Result<HandshakeSignatureValid, Error> {
            rustls::crypto::verify_tls13_signature(said, cert, signed, &crypto::SIGS)
        }

        fn supported_verify_schemes(&self) -> Vec<SignatureScheme> {
            crypto::SIGS.supported_schemes()
        }
    }
}
