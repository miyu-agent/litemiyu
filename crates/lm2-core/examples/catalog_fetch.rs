//! 量尺（不进程序）：取模型目录时进程的内存跟不跟着目录的大小涨、盘上留下多少、查一次多久。
//!
//! `catalog_fetch <目录文件> <缓存目录> [<中转照这一家报的模型>]`：起一个本机的明文 HTTP 假服务器（一条小栈的线程，从硬盘上一块
//! 一块地读、发，自己不把目录读进内存），把 `<目录文件>`（真目录、`python3 -I bench/catalog.py` 造的那一份；文件名以 `.gz` 结尾的
//! 当压缩过的，带 `Content-Encoding: gzip`）当 `api.json` 吐出来；照「配了 DeepSeek」（给了第三个参数的，另加「一个认不出的中转报了
//! 那一家的全部模型」，最坏的情形）调 `catalog::fetch` 取进 `<缓存目录>`，取之前、取之后各读一次 `/proc/self/status` 的 `VmHWM`
//! （取之前先把它清零，`/proc/self/clear_refs` 写 5）和 `VmRSS`；报盘上每样多大；再调 `catalog::lookup` 认几种名字，记每一次多久。

use std::io::{BufRead, BufReader, Read, Write};
use std::net::TcpListener;
use std::path::{Path, PathBuf};
use std::time::Instant;

use lm2_core::catalog::{self, Query, Want};

fn status(field: &str) -> String {
    let text = std::fs::read_to_string("/proc/self/status").unwrap_or_default();
    text.lines()
        .find(|l| l.starts_with(field))
        .map(|l| l.split_whitespace().skip(1).collect::<Vec<_>>().join(" "))
        .unwrap_or_default()
}

fn report(when: &str) {
    println!(
        "{when}：VmHWM {}，VmRSS {}",
        status("VmHWM:"),
        status("VmRSS:")
    );
}

/// 假服务器：每个连接读掉请求头，回 200 和整份文件（16 kB 一块地发）。
fn serve(file: PathBuf) -> String {
    let listener = TcpListener::bind("127.0.0.1:0").expect("占得到端口");
    let port = listener.local_addr().expect("有地址").port();
    std::thread::Builder::new()
        .stack_size(64 * 1024)
        .spawn(move || {
            for stream in listener.incoming() {
                let Ok(mut stream) = stream else { return };
                let mut src = BufReader::new(&stream);
                let mut line = String::new();
                while src.read_line(&mut line).is_ok_and(|n| n > 0) && line != "\r\n" {
                    line.clear();
                }
                let len = std::fs::metadata(&file).map_or(0, |m| m.len());
                let gzip = if file.extension().is_some_and(|e| e == "gz") {
                    "Content-Encoding: gzip\r\n"
                } else {
                    ""
                };
                let head = format!(
                    "HTTP/1.1 200 OK\r\nContent-Length: {len}\r\n{gzip}ETag: \"bench\"\r\nConnection: close\r\n\r\n"
                );
                let Ok(mut body) = std::fs::File::open(&file) else { return };
                let mut chunk = [0u8; 16 * 1024];
                let _ = stream.write_all(head.as_bytes());
                while let Ok(n) = body.read(&mut chunk) {
                    if n == 0 || stream.write_all(&chunk[..n]).is_err() {
                        break;
                    }
                }
            }
        })
        .expect("起得了线程");
    format!("http://127.0.0.1:{port}/api.json")
}

fn timed(cache: &Path, what: &str, q: &Query<'_>) {
    let started = Instant::now();
    let info = catalog::lookup(cache, q);
    let ms = started.elapsed().as_secs_f64() * 1000.0;
    let got = info.map(|i| {
        format!(
            "{}/{} 第 {} 层，窗口 {:?}，有价 {}",
            i.matched.provider,
            i.matched.model,
            i.matched.layer,
            i.window,
            i.price.is_some()
        )
    });
    println!("  {what}：{ms:.2} ms → {got:?}");
}

fn main() {
    let usage = "用法：catalog_fetch <目录文件> <缓存目录> [<中转照这一家报的模型>]";
    let mut args = std::env::args().skip(1);
    let file = PathBuf::from(args.next().expect(usage));
    let cache = PathBuf::from(args.next().expect(usage));
    let relay_of = args.next();
    let _ = std::fs::remove_dir_all(&cache);
    let url = serve(file.clone());
    println!(
        "目录 {} 字节",
        std::fs::metadata(&file).map_or(0, |m| m.len())
    );
    let relay = Some("https://relay.example.invalid/v1");
    let mut want = Want::default();
    for model in ["deepseek-flash", "deepseek-flash-2099-preview"] {
        want.models.push(catalog::Asked {
            provider: "deepseek".into(),
            model: model.into(),
            provider_catalog: None,
            model_catalog: None,
            base_url: Some("https://api.deepseek.com".into()),
        });
    }
    if let Some(id) = &relay_of {
        // 最坏的情形：一个认不出的中转报了这一家的全部模型（名字先从目录里抽出来，抽完把最高常驻清零再量）。
        let bytes = std::fs::read(&file).expect("读得了");
        let gzip = file.extension().is_some_and(|e| e == "gz");
        let held = catalog::Held { bytes, gzip };
        for (_, models) in catalog::extract(&held, std::slice::from_ref(id)) {
            for (name, _) in models {
                want.models.push(catalog::Asked {
                    provider: "newapi".into(),
                    model: name,
                    provider_catalog: None,
                    model_catalog: None,
                    base_url: relay.map(str::to_owned),
                });
            }
        }
        println!("中转报了 {} 个模型", want.models.len() - 2);
    }
    want.tidy();
    let _ = std::fs::write("/proc/self/clear_refs", "5");
    report("取之前");
    let started = Instant::now();
    let fetched = catalog::fetch(
        &cache,
        &url,
        &want,
        catalog::How::Need,
        &lm2_net::Cancel::new(),
    );
    println!(
        "fetch → {fetched:?}，{:.1} ms",
        started.elapsed().as_secs_f64() * 1000.0
    );
    report("取之后");
    let dir = catalog::dir(&cache);
    let mut total = 0;
    let mut files: Vec<(String, u64)> = std::fs::read_dir(&dir)
        .into_iter()
        .flatten()
        .flatten()
        .filter_map(|e| {
            Some((
                e.file_name().to_string_lossy().into_owned(),
                e.metadata().ok()?.len(),
            ))
        })
        .collect();
    files.sort();
    for (name, len) in &files {
        println!("  {name} {len} 字节");
        total += len;
    }
    println!("盘上一共 {total} 字节");
    let queries = [
        (
            "认出供应商、名字一样",
            Query {
                provider: "deepseek",
                model: "deepseek-flash",
                base_url: Some("https://api.deepseek.com"),
                ..Query::default()
            },
        ),
        (
            "认出供应商、最长前缀（答案）",
            Query {
                provider: "deepseek",
                model: "deepseek-flash-2099-preview",
                base_url: Some("https://api.deepseek.com"),
                ..Query::default()
            },
        ),
        (
            "没要过的（本地没有）",
            Query {
                provider: "newapi",
                model: "no-such-model-anywhere",
                base_url: relay,
                ..Query::default()
            },
        ),
    ];
    println!("查：");
    for (what, q) in &queries {
        timed(&cache, what, q);
    }
    report("查完");
    let listed = catalog::provider_models(&cache, &queries[0].1);
    println!("deepseek 列了 {} 个模型", listed.len());
}
