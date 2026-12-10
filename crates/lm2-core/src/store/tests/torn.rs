//! 写到一半写不进（磁盘满、配额、文件大小上限这一类）以后，会话日志、`meta.json` 不能留半截（2026-11-28 审计第 4 条）。
//!
//! 磁盘满用文件大小上限（`RLIMIT_FSIZE`）演：超过上限的那次 `write` 先写到上限、交回写了几个字节，下一次交回 `EFBIG`，和写到一半
//! 盘满了一样是「前一截进了文件、后一截没进」。上限是整个进程的，所以另起一个只跑探针的子进程（测试程序自己，`--exact` 只挑探针）
//! 在子进程里设；`SIGXFSZ` 经 `sh` 的 `trap ''` 忽略（忽略的信号跨 `exec` 留着），不然超限当场把它杀掉。不往真盘上写满任何东西。
//! 写法照旧程序的审计 #053（`lm-engine/src/store/log/tests/audit.rs`）。

use super::*;

/// 探针从这个环境变量拿数据目录；没有的（单跑 `--ignored` 时）什么都不做。
const DIR: &str = "LM2_TORN_PROBE_DIR";

/// 文件大小上限设成 `to`（`None` 是放开到原来的硬上限）。
fn limit(to: Option<u64>) {
    use rustix::process::{Resource, Rlimit, getrlimit, setrlimit};
    let hard = getrlimit(Resource::Fsize).maximum;
    let current = to.or(hard);
    setrlimit(
        Resource::Fsize,
        Rlimit {
            current,
            maximum: hard,
        },
    )
    .expect("设得了文件大小上限");
}

fn first() -> Vec<u8> {
    crate::record::user("😀第一句：你好，帮我看看这份日志。结尾也是中文", None)
}

fn after() -> Vec<u8> {
    crate::record::user("空间腾出来以后接着说的一句：「继续」😀", None)
}

/// 子进程里跑的那一半：写一条，把上限设在再多 30 字节，写一条很长的中文（写到一半被截住），放开上限再写一条；然后让
/// `meta.json` 在上限下变长地盖写一次。中间各断言一次；父进程再重开核对。
#[test]
#[ignore = "审计第 4 条的探针：只由 a_write_cut_short_leaves_no_half_line_and_the_index_stays_right 带着环境变量起"]
fn cut_short_probe() {
    let Some(data) = std::env::var_os(DIR).map(PathBuf::from) else {
        return;
    };
    let mut s = create(&data, "t1", Path::new("/w/项目"), "p/m").expect("建得了");
    s.append(&first()).expect("写得进");
    let log = root(&data).join("t1/log.jsonl");
    let size = std::fs::metadata(&log).expect("有日志").len();
    limit(Some(size + 30));
    let long = crate::record::user(&"很长的一行：工具的输出😀。".repeat(4000), None);
    assert!(s.append(&long).is_err(), "超过上限的那一行写不进");
    limit(Some(size));
    assert!(s.append(&after()).is_err(), "一个字节都写不进的也报错");
    limit(None);
    assert_eq!(
        std::fs::metadata(&log).expect("有日志").len(),
        size,
        "写不进的那一行一个字节都不留"
    );
    assert_eq!(s.len(), 1, "写不进的不算一行");
    let again = after();
    s.append(&again).expect("空间回来了写得进");
    let mut buf = Vec::new();
    s.read(1, &mut buf).expect("读得了");
    assert_eq!(buf, again, "接着写的一行照索引读回来一个字节不差");
    // meta.json：原地盖写变长的那一次写到一半写不进，文件还读得懂（原来那一份）。
    s.save_meta().expect("写得进");
    let meta = root(&data).join("t1/meta.json");
    let old = std::fs::read(&meta).expect("有 meta.json");
    s.meta.title = "很长的标题😀".repeat(100);
    limit(Some(old.len() as u64 + 40));
    let saved = s.save_meta();
    limit(None);
    assert!(saved.is_err(), "超过上限的那一次写不进");
    let back = meta::read(&meta).expect("写到一半的 meta.json 照样读得懂");
    assert_eq!(back.title, "", "读到的是原来那一份");
    s.meta.title = "第二次写成了".into();
    s.save_meta().expect("空间回来了写得进");
}

#[test]
fn a_write_cut_short_leaves_no_half_line_and_the_index_stays_right() {
    let data = scratch("torn");
    std::fs::create_dir_all(&data).expect("建得了");
    let exe = std::env::current_exe().expect("找得到测试程序");
    let status = std::process::Command::new("sh")
        .args(["-c", "trap '' XFSZ; exec \"$0\" \"$@\""])
        .arg(&exe)
        .args([
            "--exact",
            "store::tests::torn::cut_short_probe",
            "--ignored",
            "--test-threads=1",
            "--quiet",
        ])
        .env(DIR, &data)
        .status()
        .expect("起得了探针");
    assert!(status.success(), "探针跑完了：{status:?}");
    let s = match open(&data, "t1") {
        Ok(s) => s,
        Err(e) => panic!("写到一半的那一次留下了半截，会话打不开了：{e:?}"),
    };
    assert_eq!(s.len(), 2, "写成的两行都在，没写成的不在");
    let mut buf = Vec::new();
    // 记录里带着写的时刻（`at`），父进程造不出同一份字节：照话的字比。
    let text = |buf: &[u8]| {
        crate::record::read::Record::parse(buf, true)
            .expect("读得懂")
            .text
    };
    s.read(0, &mut buf).expect("读得了");
    assert_eq!(text(&buf), text(&first()));
    s.read(1, &mut buf).expect("读得了");
    assert_eq!(text(&buf), text(&after()));
    assert_eq!(s.meta.title, "第二次写成了");
    drop(s);
    let _ = std::fs::remove_dir_all(data);
}
