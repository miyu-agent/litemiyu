//! 测试的零件：沙箱（[`Sandbox`]：`CARGO_TARGET_TMPDIR` 下的临时目录，样本拷进它的数据目录）、跑程序、比目录、造大会话。

use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicUsize, Ordering};

/// 样本在哪。
fn data_dir() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests")
        .join("data")
}

/// 一个沙箱：`root/litemiyu` 是 `LITEMIYU_HOME`，`root/home` 是家目录。用完删掉。
pub struct Sandbox {
    root: PathBuf,
}

impl Drop for Sandbox {
    fn drop(&mut self) {
        if fs::remove_dir_all(&self.root).is_err() {}
    }
}

fn copy_dir(from: &Path, to: &Path) {
    fs::create_dir_all(to).unwrap();
    for entry in fs::read_dir(from).unwrap().flatten() {
        let (src, dst) = (entry.path(), to.join(entry.file_name()));
        if src.is_dir() {
            copy_dir(&src, &dst);
        } else {
            fs::copy(&src, &dst).unwrap();
        }
    }
}

/// 目录里的每一个文件（相对路径 → 内容）；`skip_new` 的不算迁移工具写的两个文件。
pub fn tree(dir: &Path, skip_new: bool) -> BTreeMap<String, Vec<u8>> {
    fn walk(base: &Path, dir: &Path, skip_new: bool, out: &mut BTreeMap<String, Vec<u8>>) {
        let Ok(rd) = fs::read_dir(dir) else {
            return;
        };
        for entry in rd.flatten() {
            let p = entry.path();
            let rel = p.strip_prefix(base).unwrap().display().to_string();
            if p.is_dir() {
                out.insert(format!("{rel}/"), Vec::new());
                walk(base, &p, skip_new, out);
            } else if !(skip_new && (rel.ends_with("/log.jsonl") || rel.ends_with("/meta.json"))) {
                out.insert(rel, fs::read(&p).unwrap());
            }
        }
    }
    let mut out = BTreeMap::new();
    walk(dir, dir, skip_new, &mut out);
    out
}

impl Sandbox {
    /// 新的沙箱，`samples` 这几个样本的数据目录合在一起拷进去。
    pub fn with(samples: &[&str]) -> Sandbox {
        static NEXT: AtomicUsize = AtomicUsize::new(0);
        let root = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join(format!(
            "lm2-migrate-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        let _ = fs::remove_dir_all(&root);
        fs::create_dir_all(root.join("home")).unwrap();
        fs::create_dir_all(root.join("litemiyu").join("data").join("sessions")).unwrap();
        for name in samples {
            copy_dir(
                &data_dir().join(name).join("data"),
                &root.join("litemiyu").join("data"),
            );
        }
        Sandbox { root }
    }

    pub fn root(&self) -> PathBuf {
        self.root.clone()
    }

    pub fn data(&self) -> PathBuf {
        self.root.join("litemiyu").join("data")
    }

    pub fn sessions(&self) -> PathBuf {
        self.data().join("sessions")
    }

    /// 会话目录的名字，照名字排。
    pub fn ids(&self) -> Vec<String> {
        let mut ids: Vec<String> = fs::read_dir(self.sessions())
            .unwrap()
            .flatten()
            .filter_map(|e| e.file_name().into_string().ok())
            .collect();
        ids.sort();
        ids
    }

    /// 样本 `name` 期望的输出：会话编号、文件名、内容。
    pub fn expected(&self, name: &str) -> Vec<(String, String, Vec<u8>)> {
        let mut out = Vec::new();
        let dir = data_dir().join(name).join("expected");
        for id in fs::read_dir(&dir).unwrap().flatten() {
            for f in fs::read_dir(id.path()).unwrap().flatten() {
                out.push((
                    id.file_name().into_string().unwrap(),
                    f.file_name().into_string().unwrap(),
                    fs::read(f.path()).unwrap(),
                ));
            }
        }
        assert!(!out.is_empty(), "{name} 没有期望的输出");
        out
    }

    pub fn run(&self, args: &[&str]) -> (i32, String, String) {
        self.run_lang("zh_CN.UTF-8", args)
    }

    pub fn run_lang(&self, lang: &str, args: &[&str]) -> (i32, String, String) {
        let out = Command::new(env!("CARGO_BIN_EXE_litemiyu-migrate"))
            .args(args)
            .env_clear()
            .env("PATH", "/usr/bin:/bin")
            .env("LANG", lang)
            .env("HOME", self.root.join("home"))
            .env("LITEMIYU_HOME", self.root.join("litemiyu"))
            .output()
            .unwrap();
        (
            out.status.code().unwrap_or(-1),
            String::from_utf8_lossy(&out.stdout).into_owned(),
            String::from_utf8_lossy(&out.stderr).into_owned(),
        )
    }

    /// 迁过的每一个会话新主干都打得开（拿得到锁、日志每一行都读得懂），主会话列得出来。
    pub fn opens_in_the_new_program(&self) {
        let data = self.data();
        let listed: Vec<String> = lm2_core::store::list(&data)
            .unwrap()
            .into_iter()
            .map(|m| m.id)
            .collect();
        for id in self.ids() {
            if !self.sessions().join(&id).join("meta.json").exists() {
                continue;
            }
            let s = match lm2_core::store::open(&data, &id) {
                Ok(s) => s,
                Err(e) => panic!("{id} 打不开：{e:?}"),
            };
            let mut buf = Vec::new();
            for i in s.log().base()..s.len() {
                s.read(i, &mut buf).unwrap();
                lm2_core::record::read::Record::parse(&buf, false)
                    .unwrap_or_else(|e| panic!("{id} 第 {i} 行读不懂：{e:?}"));
            }
            if s.meta.parent.is_empty() {
                assert!(listed.contains(&id), "{id} 列不出来");
            }
        }
    }
}

/// 在沙箱里造一个 `turns` 轮的旧会话（只有文字：你说一句、回一句），交回它的编号。
pub fn synthesize(sb: &Sandbox, turns: u64) -> String {
    let id = "01a20000-0000-7000-8000-000000000001".to_owned();
    let dir = sb.sessions().join(&id);
    fs::create_dir_all(&dir).unwrap();
    let policy = "0".repeat(64);
    let blob = sb.data().join("blobs").join("00");
    fs::create_dir_all(&blob).unwrap();
    fs::write(
        blob.join(&policy),
        r#"{"skills":"Skills you can use, each with its instructions in the file:\n- demo: x"}"#,
    )
    .unwrap();
    let mut log = String::new();
    let at = |n: u64| format!("2026-11-01T00:{:02}:{:02}.000Z", (n / 60) % 60, n % 60);
    log.push_str(&format!(
        r#"{{"seq":1,"at":"{}","kind":"session.created","by":{{"kind":"person"}},"body":{{"policy":"sha256:{policy}","cwd":"/sandbox/work","model":"fake/m1"}}}}"#,
        at(0)
    ));
    log.push('\n');
    let mut seq = 1u64;
    for t in 0..turns {
        let u = seq + 1;
        let lines = [
            format!(
                r#""kind":"message.user","by":{{"kind":"person"}},"body":{{"blocks":[{{"type":"text","text":"第 {t} 句"}}]}}"#
            ),
            format!(
                r#""kind":"turn.started","turn":{},"by":{{"kind":"kernel"}},"body":{{"trigger":{u},"cwd":"/sandbox/work"}}"#,
                u + 1
            ),
            format!(
                r#""kind":"message.assistant","turn":{},"by":{{"kind":"model","endpoint":"fake","model":"m1"}},"body":{{"blocks":[{{"type":"text","text":"第 {t} 个回答"}}],"seen":{}}}"#,
                u + 1,
                u + 1
            ),
            format!(
                r#""kind":"turn.ended","turn":{},"by":{{"kind":"kernel"}},"body":{{"reason":"completed"}}"#,
                u + 1
            ),
        ];
        for body in lines {
            seq += 1;
            log.push_str(&format!(r#"{{"seq":{seq},"at":"{}",{body}}}"#, at(seq)));
            log.push('\n');
        }
    }
    fs::write(dir.join("000000000001.jsonl"), log).unwrap();
    id
}
