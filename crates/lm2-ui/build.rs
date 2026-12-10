//! 编进程序的界面 JSON 去掉排版的空白（瘦身，界面线第七趟）。
//!
//! 2026-11-28 帮手六十七：设置项的说明（`resources/settings/`，界面的配置页读）同样去掉，省约 2 kB。
//!
//! `resources/tui/` 下的 JSON（连同只有界面读的 `resources/core/human/`）是写给人改的：缩进、换行占了原文的一到三成
//! （`code.json` 一半）。程序里只拿来读，这些空白编进去是白占。这里把每一份照原样抄到 `OUT_DIR` 下同样的路径（`tui/…`、
//! `core/human/…`），只去掉字串外面的空白：字串里的一个字不动、各格的先后不动，读出来和原文一模一样（`config/tests.rs`
//! 守着）。代码里照 `tui_json!`（`lib.rs`）引用抄好的那一份。
//!
//! 界面上的字（`text/<语言>.json`）另记一张目录（[`index`]，2026-11-27 帮手五十一）：最外层每一格的名字和值在抄好的那一份里
//! 从第几个字节到第几个字节，照名字排好，写进 `OUT_DIR/tui/text/<语言>.index`（`config/parts.rs` 照它取）。第一屏要的几格、
//! 只要一两格的地方各读各的那几段，不把整份几十 kB 建成一棵树。原文还是只编进去一份，目录每格 12 个字节。
//!
//! 2026-12-08 帮手一百六十一（ZT-1，项目主人为了减小程序体积定的「压缩中英文 cli 文案，压缩设置页文案及配置项说明」）：用到的时候
//! 很少、用完就走的几份去过空白以后再压成 gzip（`build/gzip.rs`），程序里用到时才经 `lm2_core::packed::unpack` 解开：
//! - 设置页的字（`tui/settings/<语言>.json`）和配置项的说明（`settings/<语言>.json`）：只有设置页（`litemiyu config`、对话里的
//!   `/config` 起的子进程、第一次运行的引导）读，整份压成 `<语言>.json.gz`，不再留去过空白的那一份。
//! - 命令行的字（`tui/cli/<语言>.json`，只有 `cli` 一格）拆成两份（[`cold`]）：`--help` 印的说明、用错参数时的报错、shell 集成的
//!   安装、卸载、检查这些只在那几条命令里用到的，压成 `<语言>.cold.json.gz`；别的（`ask`、ACP、shell 集成里说话、全屏界面
//!   里的几句，都是聊天的进程会碰到的）照旧去过空白放在 `<语言>.json`，聊天的进程一个字节都不解。两份合起来和原文一格不差
//!   （`cli/words.rs` 的测试守着）。

use std::fs;
use std::path::Path;

fn main() {
    let manifest = std::env::var("CARGO_MANIFEST_DIR").expect("cargo 给了 CARGO_MANIFEST_DIR");
    let out = std::env::var("OUT_DIR").expect("cargo 给了 OUT_DIR");
    for dir in ["tui", "core/human", "settings"] {
        let from = Path::new(&manifest).join("../../resources").join(dir);
        println!("cargo::rerun-if-changed={}", from.display());
        copy(&from, &Path::new(&out).join(dir));
    }
    // `build/` 下的两份（`human.rs`、`gzip.rs`）是 `include!` 进来的，cargo 只知道 `build.rs` 本身：它们改了也要重跑。
    for file in ["build/human.rs", "build/gzip.rs"] {
        println!(
            "cargo::rerun-if-changed={}",
            Path::new(&manifest).join(file).display()
        );
    }
    generate_human(Path::new(&manifest), Path::new(&out));
}

include!("build/human.rs");

/// 把 `from` 下的 JSON 去掉空白抄进 `to`，一层层往下。
fn copy(from: &Path, to: &Path) {
    fs::create_dir_all(to).expect("OUT_DIR 写得进");
    let mut entries: Vec<_> = fs::read_dir(from)
        .expect("resources 读得了")
        .map(|entry| entry.expect("resources 读得了").path())
        .collect();
    entries.sort();
    for path in entries {
        let name = path.file_name().expect("目录里的都有名字");
        if path.is_dir() {
            copy(&path, &to.join(name));
        } else if path.extension().is_some_and(|ext| ext == "json") {
            let text = fs::read_to_string(&path).expect("resources 的 JSON 是 UTF-8");
            let squeezed = squeeze(&text);
            if from.ends_with("settings") {
                let mut packed = name.to_os_string();
                packed.push(".gz");
                fs::write(to.join(packed), gzip(squeezed.as_bytes())).expect("OUT_DIR 写得进");
                continue;
            }
            if from.ends_with("tui/cli") {
                let (hot, cold) =
                    split(&squeezed).unwrap_or_else(|why| panic!("{}：{why}", path.display()));
                let stem = path.file_stem().expect("有名字").to_string_lossy();
                fs::write(
                    to.join(format!("{stem}.cold.json.gz")),
                    gzip(cold.as_bytes()),
                )
                .expect("OUT_DIR 写得进");
                fs::write(to.join(name), hot).expect("OUT_DIR 写得进");
                continue;
            }
            if from.ends_with("tui/text") {
                let mut stem = path.file_stem().expect("有名字").to_os_string();
                stem.push(".index");
                let index =
                    index(&squeezed).unwrap_or_else(|why| panic!("{}：{why}", path.display()));
                fs::write(to.join(stem), index).expect("OUT_DIR 写得进");
            }
            fs::write(to.join(name), squeezed).expect("OUT_DIR 写得进");
        }
    }
}

/// 去掉字串外面的空白（JSON 的四种：空格、制表、换行、回车）；字串里照抄，`\"` 不算字串的尾。
fn squeeze(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut in_string = false;
    let mut escaped = false;
    for c in text.chars() {
        if in_string {
            out.push(c);
            if escaped {
                escaped = false;
            } else if c == '\\' {
                escaped = true;
            } else if c == '"' {
                in_string = false;
            }
        } else if !matches!(c, ' ' | '\t' | '\n' | '\r') {
            out.push(c);
            in_string = c == '"';
        }
    }
    out
}

/// 去过空白的一个对象（`squeezed`）最外层每一格在哪：照名字排好，每格三个数（名字的头、值的头、值的尾，字节下标），写成小端的
/// `u32`。名字里不许有反斜杠（照原样比，不解转义）；重了的名字照 JSON 的规矩后一个算数。
fn index(squeezed: &str) -> Result<Vec<u8>, String> {
    let bytes = squeezed.as_bytes();
    if bytes.first() != Some(&b'{') || bytes.last() != Some(&b'}') {
        return Err("最外层应该是一个对象".into());
    }
    let mut at = 1;
    let mut parts: Vec<(&str, [u32; 3])> = Vec::new();
    while at < bytes.len() - 1 {
        if bytes[at] != b'"' {
            return Err(format!("第 {at} 个字节应该是名字"));
        }
        let key_end = at + 1 + squeezed[at + 1..].find('"').ok_or("名字没有收尾")?;
        let key = &squeezed[at + 1..key_end];
        if key.contains('\\') || bytes.get(key_end + 1) != Some(&b':') {
            return Err(format!("{key} 这一格的名字写法不认"));
        }
        let start = key_end + 2;
        let end = value_end(bytes, start).ok_or_else(|| format!("{key} 的值没有收尾"))?;
        let span = [at + 1, start, end].map(|n| u32::try_from(n).expect("资源不到 4 GB"));
        parts.retain(|(k, _)| *k != key);
        parts.push((key, span));
        at = match bytes.get(end) {
            Some(b',') => end + 1,
            Some(b'}') if end == bytes.len() - 1 => end,
            _ => return Err(format!("{key} 后面应该是逗号")),
        };
    }
    parts.sort_by(|a, b| a.0.cmp(b.0));
    Ok(parts
        .iter()
        .flat_map(|(_, span)| span.iter().flat_map(|n| n.to_le_bytes()))
        .collect())
}

/// 从 `start` 起的一个值在哪个字节结束（不含）：字串外面数括号，到这一层的逗号或者收尾的括号为止。
fn value_end(bytes: &[u8], start: usize) -> Option<usize> {
    let (mut depth, mut in_string, mut escaped) = (0usize, false, false);
    for (i, &c) in bytes.iter().enumerate().skip(start) {
        if in_string {
            if escaped {
                escaped = false;
            } else if c == b'\\' {
                escaped = true;
            } else if c == b'"' {
                in_string = false;
            }
            continue;
        }
        match c {
            b'"' => in_string = true,
            b'{' | b'[' => depth += 1,
            b'}' | b']' if depth == 0 => return Some(i),
            b'}' | b']' => depth -= 1,
            b',' if depth == 0 => return Some(i),
            _ => {}
        }
    }
    None
}

include!("build/gzip.rs");

/// 命令行的字里压起来的那一份（[`split`]）：编号的开头。`a.`、`s.`、`o.`、`u.`、`v.`、`x.` 是 `--help` 印的命令和选项的说明、
/// 用法、参数的写法、例子；`shellhook.` 下面这几样是 `shellhook install`、`uninstall`、`status`、`doctor` 印的。
const COLD_PREFIXES: [&str; 10] = [
    "a.",
    "s.",
    "o.",
    "u.",
    "v.",
    "x.",
    "shellhook.doctor.",
    "shellhook.ask.",
    "shellhook.other.",
    "shellhook.status.",
];

/// 同上，整个编号：帮助的几个标题；用错参数时的报错（`cli/misuse.rs`、`cli/preset.rs`）；从 Miyu 导入、应急模式开设置页；
/// `shellhook install`、`uninstall` 印的几句。
const COLD_KEYS: [&str; 26] = [
    "usage",
    "commands",
    "options",
    "see_help",
    "bad_value",
    "conflict",
    "did_you_mean",
    "needs",
    "no_value",
    "not_utf8_arg",
    "possible",
    "unexpected",
    "unknown_option",
    "unknown_sub",
    "command_first",
    "hint.preset_rescue",
    "miyu_imported",
    "miyu_import_failed",
    "rescue_no_config",
    "shellhook.installed",
    "shellhook.updated",
    "shellhook.foreign",
    "shellhook.removed",
    "shellhook.not_installed",
    "shellhook.no_program",
    "shellhook.at_line",
];

/// 编号 `key` 压不压。
fn cold(key: &str) -> bool {
    COLD_PREFIXES.iter().any(|prefix| key.starts_with(prefix)) || COLD_KEYS.contains(&key)
}

/// 把去过空白的 `{"cli":{…}}` 拆成两份同样形状的：不压的（[`cold`] 以外的）、压的。每一格的名字和值照原文的字节抄，先后不变。
fn split(squeezed: &str) -> Result<(String, String), String> {
    let inner = squeezed
        .strip_prefix("{\"cli\":{")
        .and_then(|rest| rest.strip_suffix("}}"))
        .ok_or("最外层只许有 cli 一格")?;
    let (mut hot, mut cold_part) = (Vec::new(), Vec::new());
    let bytes = inner.as_bytes();
    let mut at = 0;
    while at < bytes.len() {
        let key_end = string_end(bytes, at).ok_or("名字没有收尾")?;
        if bytes.get(key_end) != Some(&b':') || bytes.get(key_end + 1) != Some(&b'"') {
            return Err(format!("第 {at} 个字节起的那一格的值不是字串"));
        }
        let value_end = string_end(bytes, key_end + 1).ok_or("值没有收尾")?;
        let key = &inner[at + 1..key_end - 1];
        if key.contains('\\') {
            return Err(format!("名字里有反斜杠：{key}"));
        }
        let member = &inner[at..value_end];
        if cold(key) {
            cold_part.push(member);
        } else {
            hot.push(member);
        }
        at = match bytes.get(value_end) {
            Some(b',') => value_end + 1,
            None => value_end,
            Some(_) => return Err(format!("第 {value_end} 个字节不是逗号")),
        };
    }
    let wrap = |members: Vec<&str>| format!("{{\"cli\":{{{}}}}}", members.join(","));
    Ok((wrap(hot), wrap(cold_part)))
}

/// `bytes[at]` 是一个字串的开头引号：交回收尾引号后面那个字节的下标。
fn string_end(bytes: &[u8], at: usize) -> Option<usize> {
    if bytes.get(at) != Some(&b'"') {
        return None;
    }
    let mut escaped = false;
    for (i, &c) in bytes.iter().enumerate().skip(at + 1) {
        if escaped {
            escaped = false;
        } else if c == b'\\' {
            escaped = true;
        } else if c == b'"' {
            return Some(i + 1);
        }
    }
    None
}
