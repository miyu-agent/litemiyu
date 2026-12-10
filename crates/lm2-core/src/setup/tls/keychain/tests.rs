//! 读钥匙串的子进程（KC-1）：交回的格式往坏里试，起子进程那一段用假的程序（一段 shell 脚本）演起不来、失败、到点、乱写。
//! 不读真的钥匙串。

use std::path::{Path, PathBuf};

use super::{FALLBACK_LOG, MAGIC, MAX_CERT, decode, encode, note_in, run};

/// 测试用的目录：`target/lm2-test/keychain/<名字>-<进程号>`（不放内存盘的 `/tmp`）。
fn scratch(name: &str) -> PathBuf {
    let dir = PathBuf::from(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../target/lm2-test/keychain"
    ))
    .join(format!("{name}-{}", std::process::id()));
    drop(std::fs::remove_dir_all(&dir));
    std::fs::create_dir_all(&dir).expect("建得了目录");
    dir
}

/// 一段假的「子进程」：`body` 是 shell 脚本的正文。
fn fake(dir: &Path, body: &str) -> PathBuf {
    use std::os::unix::fs::PermissionsExt;
    let path = dir.join("fake-keychain");
    std::fs::write(&path, format!("#!/bin/sh\n{body}\n")).expect("写得进");
    std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755)).expect("改得了权限");
    path
}

/// 照 [`run`] 起假的子进程；刚写好的脚本碰上别的测试线程正在 `fork`（子进程还没 `exec`，手里有一份写这个文件的描述符）时，
/// 内核拒绝执行它（`ETXTBSY`，os error 26）：这只是测试自己写可执行文件的竞争，等一下再起（同 cargo 的做法）。别的结果原样交回。
fn run_fake(program: &Path) -> Result<super::Certs, String> {
    for _ in 0..50 {
        match run(program) {
            Err(why) if why.contains("os error 26") => {
                std::thread::sleep(std::time::Duration::from_millis(20));
            }
            other => return other,
        }
    }
    run(program)
}

/// 两张「证书」（格式只管字节，解不解得开归 `RootCertStore`）：一张带中文和表情的字节，一张很短。
fn two() -> Vec<Vec<u8>> {
    vec![
        "证书一🙂".as_bytes().to_vec(),
        vec![0x30, 0x03, 0x02, 0x01, 0x01],
    ]
}

#[test]
fn what_is_encoded_decodes_back_to_the_same_certificates() {
    let ders = two();
    let refs: Vec<&[u8]> = ders.iter().map(Vec::as_slice).collect();
    let bytes = encode(&refs).expect("在上限里");
    let got = decode(&bytes).expect("读得回来");
    let got: Vec<&[u8]> = got.iter().map(AsRef::as_ref).collect();
    assert_eq!(got, refs);
    assert_eq!(
        decode(&encode(&[]).expect("空的"))
            .expect("空的读得回来")
            .len(),
        0
    );
}

#[test]
fn a_wrong_header_a_cut_answer_or_extra_bytes_fail() {
    let ders = two();
    let refs: Vec<&[u8]> = ders.iter().map(Vec::as_slice).collect();
    let good = encode(&refs).expect("在上限里");
    // 版本号对不上（程序文件升级换掉了）。
    let mut other = format!("{MAGIC}0.0.0-old\n").into_bytes();
    other.extend_from_slice(&good[good.iter().position(|&b| b == b'\n').expect("有头一行") + 1..]);
    assert!(decode(&other).is_err(), "版本号对不上");
    assert!(decode(b"").is_err(), "什么都没写");
    for cut in [good.len() - 1, good.len() - 4, good.len() - 6] {
        assert!(decode(&good[..cut]).is_err(), "截在 {cut}");
    }
    let mut extra = good.clone();
    extra.push(0);
    assert!(decode(&extra).is_err(), "收尾以后还有字节");
    // 一张超过上限：写的一方不写，读的一方不收。
    let big = vec![1u8; MAX_CERT + 1];
    assert!(encode(&[&big]).is_none());
    let mut over = format!("{MAGIC}{}\n", env!("CARGO_PKG_VERSION")).into_bytes();
    over.extend_from_slice(&u32::try_from(MAX_CERT + 1).expect("小").to_be_bytes());
    over.extend_from_slice(&big);
    over.extend_from_slice(&0u32.to_be_bytes());
    assert!(decode(&over).is_err(), "超过一张的上限");
}

#[test]
fn the_child_answer_is_read_and_every_failure_is_reported() {
    let dir = scratch("run");
    let ders = two();
    let refs: Vec<&[u8]> = ders.iter().map(Vec::as_slice).collect();
    let answer = dir.join("answer");
    std::fs::write(&answer, encode(&refs).expect("在上限里")).expect("写得进");
    // 好的：照格式写、退出码 0；头一个参数是子进程的记号。
    let good = fake(
        &dir,
        &format!(
            "[ \"$1\" = __litemiyu_keychain ] || exit 9\ncat '{}'",
            answer.display()
        ),
    );
    assert_eq!(run_fake(&good).expect("读得回来").len(), 2);
    // 退出码不是 0、乱写、写个没完、起不来。
    let failed = fake(&dir, &format!("cat '{}'; exit 2", answer.display()));
    assert!(run_fake(&failed).is_err(), "退出码不是 0");
    let junk = fake(&dir, "printf 'not a keychain answer'");
    assert!(run_fake(&junk).is_err(), "乱写");
    let flood = fake(&dir, "yes keychain");
    let why = run_fake(&flood).expect_err("写个没完");
    assert!(why.contains("too much"), "{why}");
    assert!(run(&dir.join("not-there")).is_err(), "起不来");
}

#[test]
fn a_child_that_takes_too_long_is_given_up() {
    let dir = scratch("slow");
    let slow = fake(&dir, "exec sleep 30");
    let started = std::time::Instant::now();
    let why = run_fake(&slow).expect_err("到点");
    assert!(why.contains("too long"), "{why}");
    assert!(
        started.elapsed() < std::time::Duration::from_secs(15),
        "到点就杀掉，不等它睡完"
    );
}

#[test]
fn falling_back_leaves_one_line_with_the_reason() {
    let dir = scratch("note");
    note_in(&dir, "原因：子进程到点没读完");
    note_in(&dir, "second");
    let text = std::fs::read_to_string(dir.join(FALLBACK_LOG)).expect("记下了");
    let lines: Vec<&str> = text.lines().collect();
    assert_eq!(lines.len(), 2);
    assert!(lines[0].ends_with("原因：子进程到点没读完"), "{text}");
    assert!(lines[0].contains(env!("CARGO_PKG_VERSION")));
}

/// 子进程自成一组（KL-1）：给起它的进程那一组发的停止信号（全屏界面 `Ctrl+Z` 整组发的 `SIGTSTP`、在后台碰终端整组收到的
/// `SIGTTIN`）停不住它。假的子进程比一比自己的组和起它的进程的组，同一组的不交回（Linux 上读 `/proc`，别的系统照 `ps`）。
#[test]
fn the_child_is_started_in_a_group_of_its_own() {
    let dir = scratch("group");
    let ders = two();
    let refs: Vec<&[u8]> = ders.iter().map(Vec::as_slice).collect();
    let answer = dir.join("answer");
    std::fs::write(&answer, encode(&refs).expect("在上限里")).expect("写得进");
    let apart = fake(
        &dir,
        &format!(
            "group() {{ if [ -r /proc/$1/stat ]; then sed 's/.*) //' /proc/$1/stat | cut -d' ' -f3; \
             else ps -o pgid= -p \"$1\" | tr -d ' '; fi; }}\n\
             mine=$(group $$); theirs=$(group $PPID)\n\
             [ -n \"$mine\" ] && [ \"$mine\" != \"$theirs\" ] || exit 7\ncat '{}'",
            answer.display()
        ),
    );
    assert_eq!(run_fake(&apart).expect("自成一组").len(), 2);
}
