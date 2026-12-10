//! 读一份 6.7 MB 的假模型目录（`bench/catalog.py` 造的）：从头到尾跳过一遍，再抽出量尺那一家的窗口。
//!
//! 文件放在仓库外面，路径由环境变量 `LM2_JSON_CATALOG` 给；没给或者文件不在，这条测试打印一行说明后跳过。造法：
//!
//! ```text
//! python3 -I -c 'import sys; sys.path.insert(0, "bench"); import catalog; open(sys.argv[1], "w").write(catalog.text())' <路径>
//! ```

use std::fs::File;
use std::io::BufReader;

use crate::{Error, Reader};

/// 照程序抽模型资料的样子：供应商 → `models` → 模型 → `limit` → `context`，别的全跳过。
pub(crate) fn context_of(
    r: &mut Reader<'_>,
    provider: &str,
    model: &str,
) -> Result<Option<u64>, Error> {
    let mut found = None;
    r.object(&mut |p, r| {
        if p != provider {
            return r.skip();
        }
        r.object(&mut |k, r| {
            if k != "models" {
                return r.skip();
            }
            r.object(&mut |m, r| {
                if m != model {
                    return r.skip();
                }
                r.object(&mut |k, r| {
                    if k != "limit" {
                        return r.skip();
                    }
                    r.object(&mut |k, r| {
                        if k == "context" {
                            found = Some(r.u64()?);
                            Ok(())
                        } else {
                            r.skip()
                        }
                    })
                })
            })
        })
    })?;
    r.finish()?;
    Ok(found)
}

#[test]
fn fake_models_dev_catalog() {
    let Some(path) = std::env::var_os("LM2_JSON_CATALOG") else {
        println!(
            "跳过 fake_models_dev_catalog：没给 LM2_JSON_CATALOG（假模型目录的路径，用 bench/catalog.py 造）"
        );
        return;
    };
    let Ok(file) = File::open(&path) else {
        println!(
            "跳过 fake_models_dev_catalog：{} 不在",
            path.to_string_lossy()
        );
        return;
    };
    let size = file.metadata().unwrap().len();
    assert!(
        size > 6_000_000,
        "假模型目录只有 {size} 字节，不像是 catalog.py 造的"
    );

    // 一遍全跳过：核对整份合法，解码缓冲不长。
    let mut src = BufReader::new(file);
    let mut r = Reader::new(&mut src);
    r.skip().unwrap();
    r.finish().unwrap();
    assert_eq!(r.offset(), size);
    assert_eq!(r.text_capacity(), 0, "全跳过不该用到解码缓冲");

    // 一遍抽字段。
    let mut src = BufReader::new(File::open(&path).unwrap());
    let mut r = Reader::new(&mut src);
    assert_eq!(
        context_of(&mut r, "deepseek", "deepseek-flash").unwrap(),
        Some(1_048_576)
    );
    assert!(
        r.text_capacity() < 4096,
        "抽字段以后解码缓冲长到了 {}",
        r.text_capacity()
    );
}
