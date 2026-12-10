//! 证书验不过的不重试（2026-11-28 帮手九十三；帮手六十九查出这一种原来归「可以重试」，白等几遍）：假服务器用自签的证书
//! （`openssl s_server`），`ask` 只连一次就报「TLS 证书验证失败」，不再发第二次。旧程序这一种照重试（重试 31 秒才报），这里有意比它严。

use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream};
use std::process::{Child, Command, Stdio};
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::{Duration, Instant};

use crate::cli::{Home, Input};

/// 起完就杀的 `openssl s_server`。
struct Openssl(Child);

impl Drop for Openssl {
    fn drop(&mut self) {
        drop(self.0.kill());
        drop(self.0.wait());
    }
}

/// 把 `from` 上接到的每一条连接接到 `to`，数一共接了几条。
fn relay(from: TcpListener, to: u16, count: Arc<AtomicUsize>) {
    let spawned = std::thread::Builder::new().spawn(move || {
        for client in from.incoming() {
            let Ok(client) = client else {
                return;
            };
            count.fetch_add(1, Ordering::SeqCst);
            let Ok(server) = TcpStream::connect(("127.0.0.1", to)) else {
                continue;
            };
            for (mut a, mut b) in [
                (
                    client.try_clone().expect("拷得了"),
                    server.try_clone().expect("拷得了"),
                ),
                (server, client),
            ] {
                let copy = std::thread::Builder::new().spawn(move || {
                    let mut buf = [0u8; 4096];
                    while let Ok(n) = a.read(&mut buf) {
                        if n == 0 || b.write_all(&buf[..n]).is_err() {
                            break;
                        }
                    }
                    drop(b.shutdown(std::net::Shutdown::Both));
                });
                drop(copy);
            }
        }
    });
    drop(spawned);
}

#[test]
fn a_certificate_that_fails_verification_is_said_after_one_try() {
    let home = Home::new(None);
    let dir = home.home.join("证书😀");
    std::fs::create_dir_all(&dir).expect("建得了");
    let made = Command::new("openssl")
        .args([
            "req",
            "-x509",
            "-newkey",
            "ec",
            "-pkeyopt",
            "ec_paramgen_curve:P-256",
            "-pkeyopt",
            "ec_param_enc:named_curve",
            "-nodes",
            "-keyout",
            "k.pem",
            "-out",
            "c.pem",
            "-days",
            "1",
            "-subj",
            "/CN=127.0.0.1",
            "-addext",
            "subjectAltName=IP:127.0.0.1",
        ])
        .current_dir(&dir)
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .expect("要有 openssl 命令");
    assert!(made.success());
    // openssl 自己挑不了空闲的口：先绑一个、放掉、交给它。
    let port = TcpListener::bind("127.0.0.1:0")
        .and_then(|l| l.local_addr())
        .expect("绑得上")
        .port();
    let _server = Openssl(
        Command::new("openssl")
            .args([
                "s_server", "-quiet", "-www", "-cert", "c.pem", "-key", "k.pem", "-accept",
            ])
            // macOS 自带的 LibreSSL（3.3）的 `-accept` 只认端口号，写成「地址:端口」当场报用法退出。
            .arg(if cfg!(target_os = "macos") {
                port.to_string()
            } else {
                format!("127.0.0.1:{port}")
            })
            .current_dir(&dir)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .expect("起得了 openssl s_server"),
    );
    let started = Instant::now();
    while TcpStream::connect(("127.0.0.1", port)).is_err() {
        assert!(
            started.elapsed() < Duration::from_secs(20),
            "s_server 没起来"
        );
        std::thread::sleep(Duration::from_millis(50));
    }
    let front = TcpListener::bind("127.0.0.1:0").expect("绑得上");
    let front_port = front.local_addr().expect("有地址").port();
    let count = Arc::new(AtomicUsize::new(0));
    relay(front, port, Arc::clone(&count));
    home.write_config(&crate::cli::config(&format!(
        "https://127.0.0.1:{front_port}/v1"
    )));
    let began = Instant::now();
    let out = home.run(&["ask", "你好😀"], Input::Null);
    assert_eq!(out.code, Some(1), "{out:?}");
    assert!(out.stderr.contains("TLS 证书验证失败"), "{}", out.stderr);
    assert_eq!(count.load(Ordering::SeqCst), 1, "只连了一次，不重试");
    assert!(
        began.elapsed() < Duration::from_secs(15),
        "当场报：{:?}",
        began.elapsed()
    );
}
