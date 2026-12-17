//! 伪终端里打开长会话要的零件（界面线第十二趟）：在测试进程里造一个 N 轮的会话（人说一句、模型调一次 `echo`、再说一句；
//! 每句话带编号，`/jump` 认得出），拿它起 litemiyu，等程序画完按了键以后的那一帧。
//!
//! 旧的那一份在测试进程里起旧引擎、照剧本真跑 N 轮；这里照新格式直接写文件，不经程序：
//! `<根>/data/sessions/<编号>/log.jsonl`（每轮一条 `user`、一条带一次工具调用的 `assistant`、一条 `tool`、一条回答的
//! `assistant`，写法同 `crates/lm2/src/record.rs`）和 `meta.json`。用量写得小（每次请求几百到几万 token），不会碰上压缩。

use std::path::Path;
use std::sync::atomic::{AtomicU64, Ordering};

use super::paths::Paths;
use super::{Options, Scratch, Session};

/// 第 `n` 句你说的话。
pub fn said(n: usize) -> String {
    format!("第 {n} 句：照构建日志看看这次链接错误是哪个静态库的顺序不对。")
}

/// 模型说完的一句。
pub const REPLY: &str =
    "缺的符号在第二个静态库里，它排在用它的那个前面，链接器把它丢了；两个换一下再编。";

/// 模型每一轮调 `echo` 的参数（JSON 的原文）。
const ARGS: &str = r#"{"path":"build/link.log","pattern":"undefined"}"#;

/// 造的会话用的模型（同 [`Session::seeded`] 写的配置）。
const MODEL: &str = "fake/m1";

/// 在数据根 `root` 里造一个 `turns` 轮的会话。
pub fn make(root: &Path, turns: usize) {
    let id = new_id();
    let dir = Paths::under(root).sessions().join(&id);
    std::fs::create_dir_all(&dir).expect("建得了会话目录");
    let mut log = String::new();
    for n in 1..=turns {
        let call = format!("call_{n}");
        let input = 200 * n as u64;
        log.push_str(&record(&[("k", text("user")), ("text", text(&said(n)))]));
        let calls = format!(
            r#"[{{"id":{},"name":"echo","args":{}}}]"#,
            text(&call),
            text(ARGS)
        );
        log.push_str(&record(&[
            ("k", text("assistant")),
            ("calls", calls),
            ("usage", usage(input, 20)),
            ("model", text(MODEL)),
        ]));
        // 旧的假工具 `echo` 把参数原样交回。
        log.push_str(&record(&[
            ("k", text("tool")),
            ("id", text(&call)),
            ("name", text("echo")),
            ("ok", "true".into()),
            ("output", text(ARGS)),
        ]));
        log.push_str(&record(&[
            ("k", text("assistant")),
            ("text", text(REPLY)),
            ("usage", usage(input + 100, 40)),
            ("model", text(MODEL)),
        ]));
    }
    std::fs::write(dir.join("log.jsonl"), log).expect("写得进日志");
    meta(&dir, &id);
}

/// 在数据根 `root` 里造一个会话：第 n 轮是人说 [`said`]`(n)`、模型照 `replies` 的第 n 段回答（不调工具）、这一轮收尾（`end`）。
/// 正文的视口测试用（`follow_latest.rs`：回答多长、最后一轮收没收尾都由测试定）。
pub fn make_replies(root: &Path, replies: &[String]) {
    let id = new_id();
    let dir = Paths::under(root).sessions().join(&id);
    std::fs::create_dir_all(&dir).expect("建得了会话目录");
    let mut log = String::new();
    for (k, reply) in replies.iter().enumerate() {
        let n = k + 1;
        let input = 200 * n as u64;
        log.push_str(&record(&[("k", text("user")), ("text", text(&said(n)))]));
        log.push_str(&record(&[
            ("k", text("assistant")),
            ("text", text(reply)),
            ("usage", usage(input, 40)),
            ("model", text(MODEL)),
        ]));
        log.push_str(&record(&[
            ("k", text("end")),
            ("reason", text("completed")),
            ("at", now_ms().to_string()),
        ]));
    }
    std::fs::write(dir.join("log.jsonl"), log).expect("写得进日志");
    meta(&dir, &id);
}

/// 在数据根 `root` 里造一个会话，日志照 `lines` 原样一行一条写（JSON 的原文，不带换行）。要日志里有压缩、后台命令这些记录的测试用
/// （`undo_wake.rs`）。
pub fn make_log(root: &Path, lines: &[String]) {
    let id = new_id();
    let dir = Paths::under(root).sessions().join(&id);
    std::fs::create_dir_all(&dir).expect("建得了会话目录");
    let log: String = lines.iter().map(|l| format!("{l}\n")).collect();
    std::fs::write(dir.join("log.jsonl"), log).expect("写得进日志");
    meta(&dir, &id);
}

/// 会话目录 `dir` 里的 `meta.json`。
fn meta(dir: &Path, id: &str) {
    let now = now_ms();
    // 没起标题的会话，程序记第一句话的第一行（`store::preview`：至多 50 个字）。
    let title: String = said(1).chars().take(50).collect();
    let meta = record(&[
        ("id", text(id)),
        ("title", text(&title)),
        ("created", now.to_string()),
        ("updated", now.to_string()),
        ("cwd", text("/tmp")),
        ("model", text(MODEL)),
    ]);
    std::fs::write(dir.join("meta.json"), meta.trim_end()).expect("写得进 meta");
}

/// 一条记录，一行：键照给的先后（同 `record.rs`：`k` 在头一个），值是 JSON 的原文。
fn record(fields: &[(&str, String)]) -> String {
    let inner: Vec<String> = fields
        .iter()
        .map(|(key, value)| format!("{}:{value}", text(key)))
        .collect();
    format!("{{{}}}\n", inner.join(","))
}

/// 一个 JSON 字符串（带引号、转义好）。
fn text(s: &str) -> String {
    serde_json::Value::from(s).to_string()
}

/// 一次请求的用量（同 `record.rs` 的写法）。
fn usage(input: u64, output: u64) -> String {
    format!(r#"{{"input":{input},"output":{output},"cache_read":0,"cache_write":0}}"#)
}

fn now_ms() -> u64 {
    let millis = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .expect("1970 年以后")
        .as_millis();
    u64::try_from(millis).expect("在范围里")
}

/// 会话编号：同程序的写法（UUID 第 7 版的样子：毫秒时间 + 随机），随机那一段换成进程号和一个往上数的数。
fn new_id() -> String {
    static NEXT: AtomicU64 = AtomicU64::new(0);
    let ms = now_ms() & 0xffff_ffff_ffff;
    let n = NEXT.fetch_add(1, Ordering::Relaxed);
    let pid = u64::from(std::process::id());
    format!(
        "{:08x}-{:04x}-7{:03x}-8{:03x}-{:012x}",
        ms >> 16,
        ms & 0xffff,
        n & 0xfff,
        pid & 0xfff,
        (pid << 16 | n) & 0xffff_ffff_ffff
    )
}

/// 照 `src` 整个拷一份到 `dst`。
fn copy(src: &Path, dst: &Path) {
    std::fs::create_dir_all(dst).expect("建得了目录");
    for entry in std::fs::read_dir(src).expect("读得了目录") {
        let entry = entry.expect("读得了");
        let to = dst.join(entry.file_name());
        if entry.file_type().expect("看得了").is_dir() {
            copy(&entry.path(), &to);
        } else {
            std::fs::copy(entry.path(), &to).expect("拷得了");
        }
    }
}

impl Session {
    /// 起 litemiyu：数据目录是 `seed`（造好的会话）的一份拷贝，供应商指向 `base_url`；别的同 [`Session::start_with`]。
    pub fn seeded(seed: &Path, base_url: &str, options: &Options) -> Session {
        Session::seeded_with(seed, base_url, options, &[])
    }

    /// 同 [`Session::seeded`]，命令行带 `args`（`-c` 打开造好的那一个）。
    pub fn seeded_with(seed: &Path, base_url: &str, options: &Options, args: &[&str]) -> Session {
        let scratch = Scratch::new();
        let home = scratch.0.join("home");
        let data = scratch.0.join("litemiyu");
        let work = scratch.0.join("work");
        copy(seed, &data);
        for dir in [&home, &work] {
            std::fs::create_dir_all(dir).expect("建得了目录");
        }
        let paths = Paths::under(&data);
        std::fs::create_dir_all(&paths.config).expect("建得了配置那一处");
        let config = format!(
            "[providers.fake]\ndriver = \"openai-chat\"\nbase_url = \"{base_url}\"\nkey = {{ env = \"LITEMIYU_TEST_KEY\" }}\n\n\
             [providers.fake.models.\"m1\"]\ninputs = [\"text\", \"image\"]\n[models]\nchat = \"fake/m1\"\n"
        );
        std::fs::write(paths.config_file(), config).expect("写得进");
        Session::spawn_in((data, home, work), Some(scratch), args, options)
    }

    /// 程序写出来的字节有多长：按键以前记下，[`Session::frame_after`] 等这以后画完的一帧。
    pub fn written(&self) -> usize {
        self.raw.lock().expect("锁得上").len()
    }

    /// 等第 `from` 个字节以后画完一帧（同步输出的尾），交回那时的正文（输入框以上的几行）。
    pub fn frame_after(&self, from: usize) -> String {
        let deadline = std::time::Instant::now() + super::WAIT;
        loop {
            let done = {
                let raw = self.raw.lock().expect("锁得上");
                super::contains(raw.get(from..).unwrap_or_default(), b"\x1b[?2026l")
            };
            if done {
                return self.body();
            }
            assert!(std::time::Instant::now() < deadline, "没等到按键以后的一帧");
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
    }

    /// 屏幕上输入框以上的几行（输入框里空着时轮换的小贴士随机，不比）。
    pub fn body(&self) -> String {
        self.screen()
            .lines()
            .take_while(|line| !line.trim_start().starts_with('╭'))
            .collect::<Vec<_>>()
            .join("\n")
    }
}
