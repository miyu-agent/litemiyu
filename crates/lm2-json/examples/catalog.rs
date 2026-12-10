//! 量尺：读一份模型目录，量花多少时间。
//!
//! `catalog <路径> [skip|extract]`：`skip` 从头到尾跳过一遍；`extract`（默认）抽出 `deepseek` → `models` →
//! `deepseek-flash` 的 `limit.context`。最后印出进程的峰值内存（Linux 的 `/proc/self/status` 里的 `VmHWM`）。

use std::fs::File;
use std::io::BufReader;
use std::time::Instant;

use lm2_json::{Error, Reader};

fn extract(r: &mut Reader<'_>) -> Result<Option<u64>, Error> {
    let mut found = None;
    let mut want = ["deepseek", "models", "deepseek-flash", "limit"].into_iter();
    descend(r, &mut want, &mut found)?;
    r.finish()?;
    Ok(found)
}

/// 照 `want` 一层层往下找，最后一层里找 `context`。
fn descend(
    r: &mut Reader<'_>,
    want: &mut dyn Iterator<Item = &str>,
    found: &mut Option<u64>,
) -> Result<(), Error> {
    let Some(key) = want.next() else {
        return r.object(&mut |k, r| {
            if k == "context" {
                *found = Some(r.u64()?);
                Ok(())
            } else {
                r.skip()
            }
        });
    };
    r.object(&mut |k, r| {
        if k == key {
            descend(r, want, found)
        } else {
            r.skip()
        }
    })
}

fn main() {
    let mut args = std::env::args().skip(1);
    let path = args.next().expect("用法：catalog <路径> [skip|extract]");
    let mode = args.next().unwrap_or_else(|| "extract".to_owned());
    let started = Instant::now();
    let mut src = BufReader::new(File::open(&path).expect("打不开目录"));
    let mut r = Reader::new(&mut src);
    if mode == "skip" {
        r.skip().and_then(|_| r.finish()).expect("目录不合法");
        println!(
            "skip：{} 字节，{:.1} ms",
            r.offset(),
            started.elapsed().as_secs_f64() * 1000.0
        );
    } else {
        let context = extract(&mut r).expect("目录不合法");
        println!(
            "extract：context = {context:?}，{:.1} ms",
            started.elapsed().as_secs_f64() * 1000.0
        );
    }
    let status = std::fs::read_to_string("/proc/self/status").unwrap_or_default();
    if let Some(line) = status.lines().find(|l| l.starts_with("VmHWM")) {
        println!("{line}");
    }
}
