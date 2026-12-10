//! 测试用的本机服务器、证书、客户端。

use std::io::{self, Read, Write};
use std::net::{SocketAddr, TcpListener, TcpStream};
use std::path::Path;
use std::process::Command;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, OnceLock};
use std::thread;

use lm2_net::{Cancel, Client, Error, Proxies, Request, Response, Url};
use rustls::pki_types::pem::PemObject;
use rustls::pki_types::{CertificateDer, PrivateKeyDer};
use rustls::{ClientConfig, RootCertStore, ServerConfig, ServerConnection, StreamOwned};

/// 读写都行的一条连接（明文或者 TLS）。
pub trait Rw: Read + Write {}
impl<T: Read + Write> Rw for T {}

/// 服务器那边收到的一个请求。
pub struct Req {
    pub head: String,
    pub body: Vec<u8>,
}

/// 服务器的处理：拿着一条连接和它的编号（从 0 起）。
type Handler = dyn Fn(&mut dyn Rw, &Ctx) + Send + Sync;

pub struct Ctx {
    pub index: usize,
    log: Arc<Mutex<Vec<String>>>,
}

impl Ctx {
    /// 读一个请求（头，加上 `Content-Length` 那么长的正文），记下它的头。连接关了的交回 `None`。
    pub fn request(&self, s: &mut dyn Rw) -> Option<Req> {
        let req = read_request(s)?;
        self.log.lock().unwrap().push(req.head.clone());
        Some(req)
    }
}

/// 一个字节一个字节地读到空行（服务器这边慢一点没关系，不会多读下一个请求的字节）。
pub fn read_request(s: &mut dyn Rw) -> Option<Req> {
    let mut head = Vec::new();
    let mut byte = [0u8; 1];
    while !head.ends_with(b"\r\n\r\n") {
        match s.read(&mut byte) {
            Ok(1) => head.push(byte[0]),
            _ => return None,
        }
    }
    let head = String::from_utf8(head).expect("请求的头是 UTF-8");
    let len = head
        .lines()
        .find_map(|l| {
            l.to_ascii_lowercase()
                .strip_prefix("content-length:")
                .map(|v| v.trim().parse::<usize>().unwrap())
        })
        .unwrap_or(0);
    let mut body = vec![0; len];
    s.read_exact(&mut body).ok()?;
    Some(Req { head, body })
}

/// 等对方关连接（取消、超时的测试里，服务器一直不说话，直到客户端关了）。
pub fn wait_close(s: &mut dyn Rw) {
    let mut sink = [0u8; 256];
    while matches!(s.read(&mut sink), Ok(n) if n > 0) {}
}

pub struct Server {
    pub addr: SocketAddr,
    conns: Arc<AtomicUsize>,
    log: Arc<Mutex<Vec<String>>>,
}

impl Server {
    pub fn plain(handler: impl Fn(&mut dyn Rw, &Ctx) + Send + Sync + 'static) -> Server {
        Server::start("127.0.0.1:0", None, Arc::new(handler))
    }

    pub fn plain_v6(handler: impl Fn(&mut dyn Rw, &Ctx) + Send + Sync + 'static) -> Server {
        Server::start("[::1]:0", None, Arc::new(handler))
    }

    pub fn tls(
        config: Arc<ServerConfig>,
        handler: impl Fn(&mut dyn Rw, &Ctx) + Send + Sync + 'static,
    ) -> Server {
        Server::start("127.0.0.1:0", Some(config), Arc::new(handler))
    }

    fn start(bind: &str, tls: Option<Arc<ServerConfig>>, handler: Arc<Handler>) -> Server {
        let listener = TcpListener::bind(bind).expect("本机能监听");
        let addr = listener.local_addr().unwrap();
        let conns = Arc::new(AtomicUsize::new(0));
        let log = Arc::new(Mutex::new(Vec::new()));
        let (count, shared) = (Arc::clone(&conns), Arc::clone(&log));
        thread::spawn(move || {
            for tcp in listener.incoming() {
                let Ok(tcp) = tcp else { continue };
                let index = count.fetch_add(1, Ordering::SeqCst);
                let (handler, tls, log) = (Arc::clone(&handler), tls.clone(), Arc::clone(&shared));
                thread::spawn(move || {
                    let ctx = Ctx { index, log };
                    match tls {
                        None => {
                            let mut tcp = tcp;
                            handler(&mut tcp, &ctx);
                        }
                        Some(config) => {
                            let conn = ServerConnection::new(config).unwrap();
                            let mut stream = StreamOwned::new(conn, tcp);
                            handler(&mut stream, &ctx);
                        }
                    }
                });
            }
        });
        Server { addr, conns, log }
    }

    /// 一共接了几条连接。
    pub fn conns(&self) -> usize {
        self.conns.load(Ordering::SeqCst)
    }

    /// 收到的请求的头。
    pub fn heads(&self) -> Vec<String> {
        self.log.lock().unwrap().clone()
    }

    pub fn url(&self, path: &str) -> Url {
        Url::parse(&format!("http://{}{path}", self.addr)).unwrap()
    }
}

/// 每个请求都回同一段。
pub fn always(answer: &'static str) -> impl Fn(&mut dyn Rw, &Ctx) + Send + Sync {
    move |s, ctx| {
        while ctx.request(s).is_some() {
            if s.write_all(answer.as_bytes())
                .and_then(|()| s.flush())
                .is_err()
            {
                return;
            }
        }
    }
}

pub fn client() -> Client {
    Client::new(client_tls(), Proxies::none())
}

pub fn get(client: &Client, url: &Url) -> Result<Response, Error> {
    send(client, "GET", url, &[], None)
}

pub fn send(
    client: &Client,
    method: &str,
    url: &Url,
    headers: &[(&str, &str)],
    body: Option<&[u8]>,
) -> Result<Response, Error> {
    let mut body = body;
    let request = Request {
        method,
        url,
        headers,
        body: body.as_mut().map(|b| b as &mut dyn lm2_net::Body),
    };
    client.send(request, &Cancel::new())
}

/// 读完正文。
pub fn text(mut response: Response) -> io::Result<String> {
    let mut out = String::new();
    response.read_to_string(&mut out)?;
    Ok(out)
}

/// 测试的证书：一张 CA，它签的 `localhost`/`127.0.0.1`/`::1`/`lm2-target.test` 的证书，它签的只给 `other.test` 的证书，
/// 和一张别的 CA 自签的证书。用 `openssl` 现造，文件放在 `CARGO_TARGET_TMPDIR` 下，读完就删。
pub struct Certs {
    pub ca: CertificateDer<'static>,
    pub good: (Vec<CertificateDer<'static>>, Vec<u8>),
    pub wrong_name: (Vec<CertificateDer<'static>>, Vec<u8>),
    pub stranger: (Vec<CertificateDer<'static>>, Vec<u8>),
}

pub fn certs() -> &'static Certs {
    static CERTS: OnceLock<Certs> = OnceLock::new();
    CERTS.get_or_init(make_certs)
}

fn openssl(dir: &Path, args: &[&str]) {
    let out = Command::new("openssl")
        .args(args)
        .current_dir(dir)
        .output()
        .expect("要有 openssl 命令");
    assert!(
        out.status.success(),
        "openssl {args:?}：{}",
        String::from_utf8_lossy(&out.stderr)
    );
}

fn make_certs() -> Certs {
    let dir = Path::new(env!("CARGO_TARGET_TMPDIR"))
        .join(format!("lm2-net-certs-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    // `req` 不读系统的 openssl.cnf，只读这一份空的：系统的那份可能给 `-x509` 另配一套扩展（`x509_extensions = v3_ca`，里面也有
    // basicConstraints），macOS 自带的 LibreSSL 不拿 `-addext` 的替换它、两份都写进证书，rustls 认重复的扩展是坏证书
    // （`ExtensionValueInvalid`，GitHub 的 macOS 15 上 53 条全红，CI-1，2026-12-10；OpenSSL 3 是替换）。
    std::fs::write(
        dir.join("req.cnf"),
        "[req]\ndistinguished_name = dn\n[dn]\n",
    )
    .unwrap();
    let ec = [
        "-newkey",
        "ec",
        "-pkeyopt",
        "ec_paramgen_curve:P-256",
        // 写成具名的曲线：macOS 自带的 LibreSSL 默认把曲线参数整份写进私钥，rustls 认不了（OpenSSL 3 默认就是具名的）。
        "-pkeyopt",
        "ec_param_enc:named_curve",
        "-nodes",
    ];
    let self_signed = |name: &str, cn: &str| {
        let (key, crt) = (format!("{name}.key"), format!("{name}.pem"));
        let mut args = vec!["req", "-config", "req.cnf", "-x509"];
        args.extend(ec);
        args.extend(["-keyout", &key, "-out", &crt, "-days", "3650", "-subj", cn]);
        args.extend([
            "-addext",
            "basicConstraints=critical,CA:TRUE",
            "-addext",
            "keyUsage=critical,keyCertSign",
        ]);
        openssl(&dir, &args);
    };
    let leaf = |name: &str, san: &str| {
        let ext = format!("{name}.ext");
        std::fs::write(
            dir.join(&ext),
            format!(
                "subjectAltName={san}\nbasicConstraints=CA:FALSE\nextendedKeyUsage=serverAuth\n"
            ),
        )
        .unwrap();
        let (key, csr, crt) = (
            format!("{name}.key"),
            format!("{name}.csr"),
            format!("{name}.pem"),
        );
        let mut args = vec!["req", "-config", "req.cnf"];
        args.extend(ec);
        args.extend(["-keyout", &key, "-out", &csr, "-subj", "/CN=lm2-test"]);
        openssl(&dir, &args);
        openssl(
            &dir,
            &[
                "x509",
                "-req",
                // 签名写明 SHA-256：macOS 自带的 LibreSSL 签发时默认用 SHA-1，rustls 不认（OpenSSL 3 默认就是 SHA-256）。
                "-sha256",
                "-in",
                &csr,
                "-CA",
                "ca.pem",
                "-CAkey",
                "ca.key",
                "-set_serial",
                "7",
                "-days",
                "3650",
                "-extfile",
                &ext,
                "-out",
                &crt,
            ],
        );
    };
    self_signed("ca", "/CN=lm2-test-ca");
    self_signed("stranger", "/CN=localhost");
    leaf(
        "good",
        "DNS:localhost,IP:127.0.0.1,IP:::1,DNS:lm2-target.test",
    );
    leaf("wrong", "DNS:other.test");
    let read_cert =
        |name: &str| CertificateDer::from_pem_file(dir.join(format!("{name}.pem"))).unwrap();
    let read_key = |name: &str| std::fs::read(dir.join(format!("{name}.key"))).unwrap();
    let certs = Certs {
        ca: read_cert("ca"),
        good: (vec![read_cert("good")], read_key("good")),
        wrong_name: (vec![read_cert("wrong")], read_key("wrong")),
        stranger: (vec![read_cert("stranger")], read_key("stranger")),
    };
    std::fs::remove_dir_all(&dir).unwrap();
    certs
}

fn provider() -> Arc<rustls::crypto::CryptoProvider> {
    Arc::new(rustls::crypto::ring::default_provider())
}

/// 客户端只信测试的 CA。
pub fn client_tls() -> Arc<ClientConfig> {
    let mut roots = RootCertStore::empty();
    roots.add(certs().ca.clone()).unwrap();
    let config = ClientConfig::builder_with_provider(provider())
        .with_safe_default_protocol_versions()
        .unwrap()
        .with_root_certificates(roots)
        .with_no_client_auth();
    Arc::new(config)
}

pub fn server_tls(which: &(Vec<CertificateDer<'static>>, Vec<u8>)) -> Arc<ServerConfig> {
    let key = PrivateKeyDer::from_pem_slice(&which.1).unwrap();
    let mut config = ServerConfig::builder_with_provider(provider())
        .with_safe_default_protocol_versions()
        .unwrap()
        .with_no_client_auth()
        .with_single_cert(which.0.clone(), key)
        .unwrap();
    config.alpn_protocols = vec![b"http/1.1".to_vec()];
    Arc::new(config)
}

/// 连上 `addr` 的一条明文连接（假代理往后转发用）。
pub fn dial(addr: SocketAddr) -> TcpStream {
    TcpStream::connect(addr).unwrap()
}
