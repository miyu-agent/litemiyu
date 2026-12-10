//! 量尺、排函数备缓存用（不进程序，2026-12-01 帮手一百一十八）：`catalog_seed <数据目录>`。从标准输入读一份模型目录的原文（不压缩的
//! JSON），照 `<数据目录>`（`LITEMIYU_HOME` 那样的一处）里的配置走取到以后的那一段（`lm2_core::catalog::take_in`）写进它的缓存。
//! 盘上留下的和程序真取一次一模一样，量的时候程序不再去取。`bench/fake_model.py` 的 `home(catalog=…)` 调它。

use std::io::Read;

use lm2_core::catalog::{Want, take_in};
use lm2_core::setup::{self, Paths};

fn main() {
    let root = std::env::args()
        .nth(1)
        .expect("用法：catalog_seed <数据目录> < 目录原文");
    let paths = Paths::under(std::path::Path::new(&root));
    let doc = setup::config(&paths).ok().flatten().unwrap_or_default();
    let want = Want::from_config(&paths, &doc, &Default::default());
    let mut text = Vec::new();
    std::io::stdin()
        .read_to_end(&mut text)
        .expect("读得了标准输入");
    if let Err(e) = take_in(
        &paths.cache,
        "http://127.0.0.1:9/api.json",
        &mut &text[..],
        &want,
    ) {
        eprintln!("catalog_seed：{e}");
        std::process::exit(1);
    }
}
