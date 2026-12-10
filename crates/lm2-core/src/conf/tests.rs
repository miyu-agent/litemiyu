//! 读写配置文件：照 litemiyu `02f0b081` 的 `lm-engine/src/store/config_file/tests.rs`、`secrets/tests.rs` 测的那几样（没有的是空的、
//! BOM、1 MiB、不是 UTF-8；新建、建目录；读了以后有人改过的不盖；改名前一刻手改的留着、不留临时文件；崩在改名前原样；权限位
//! 留着、密钥文件一律 0600 连临时文件；顺着链接写、链接不动、绕圈报错；三次以内重来）。旧的版本号是 SHA-256，这里比原样字节，
//! 所以「上一次读到的」改成 [`read`] 交回的那一份。

use std::fs;
use std::io;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};

use super::*;

/// 测试的临时目录（放在 `target/lm2-test/` 下）。
struct Scratch(PathBuf);

impl Scratch {
    fn new(name: &str) -> Scratch {
        let dir = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../target/lm2-test")
            .join(format!("conf-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        Scratch(dir)
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

/// 目录里除了 `keep` 以外的文件。
fn leftovers(dir: &Path, keep: &[&str]) -> Vec<String> {
    let mut left: Vec<String> = fs::read_dir(dir)
        .unwrap()
        .flatten()
        .map(|entry| entry.file_name().to_string_lossy().into_owned())
        .filter(|name| !keep.contains(&name.as_str()))
        .collect();
    left.sort();
    left
}

fn mode(path: &Path) -> u32 {
    fs::metadata(path).unwrap().permissions().mode() & 0o777
}

#[test]
fn reading_takes_off_the_bom_and_refuses_big_or_broken_files() {
    let temp = Scratch::new("read");
    let path = temp.0.join("config.toml");
    assert!(read(&path).unwrap().is_none(), "没有的是空的");
    fs::write(&path, "\u{FEFF}a = 1\n").unwrap();
    let text = read(&path).unwrap().unwrap();
    assert_eq!(text.text, "a = 1\n");
    assert!(text.bom);
    fs::write(&path, vec![b'#'; LIMIT as usize + 1]).unwrap();
    assert!(matches!(read(&path), Err(ReadError::TooBig)));
    fs::write(&path, b"a = \"\xff\"\n").unwrap();
    assert!(matches!(read(&path), Err(ReadError::NotUtf8)));
    assert!(matches!(read(&temp.0), Err(ReadError::Unreadable(_))));
}

#[test]
fn a_new_file_is_written_and_its_directory_made() {
    let temp = Scratch::new("new");
    let path = temp.0.join("sub").join("settings.toml");
    write(&path, "a = 1\n", None, Mode::Keep).unwrap();
    assert_eq!(fs::read(&path).unwrap(), b"a = 1\n");
    assert_eq!(
        leftovers(path.parent().unwrap(), &["settings.toml"]),
        Vec::<String>::new()
    );
}

#[test]
fn a_file_changed_since_it_was_read_is_not_written_over() {
    let temp = Scratch::new("changed");
    let path = temp.0.join("config.toml");
    fs::write(&path, "a = 1\n").unwrap();
    let first = read(&path).unwrap();
    write(&path, "a = 2\n", first.as_ref(), Mode::Keep).unwrap();
    assert_eq!(fs::read(&path).unwrap(), b"a = 2\n");
    assert!(
        matches!(
            write(&path, "a = 3\n", first.as_ref(), Mode::Keep),
            Err(WriteError::Changed)
        ),
        "上一次读的已经不是现在的了"
    );
    assert!(
        matches!(
            write(&path, "a = 3\n", None, Mode::Keep),
            Err(WriteError::Changed)
        ),
        "以为没有"
    );
    assert_eq!(fs::read(&path).unwrap(), b"a = 2\n");
    assert_eq!(leftovers(&temp.0, &["config.toml"]), Vec::<String>::new());
}

#[test]
fn a_hand_edit_just_before_the_rename_wins_and_a_crash_leaves_the_file() {
    let temp = Scratch::new("race");
    let path = temp.0.join("config.toml");
    fs::write(&path, "a = 1\n").unwrap();
    let first = read(&path).unwrap();
    let mut beside = None;
    let written = write_with(&path, "a = 2\n", first.as_ref(), Mode::Keep, &mut |temp| {
        beside = Some(temp.to_path_buf());
        fs::write(&path, "a = 9\n")
    });
    assert!(matches!(written, Err(WriteError::Changed)));
    assert_eq!(fs::read(&path).unwrap(), b"a = 9\n", "手改的留着");
    let beside = beside.unwrap();
    assert_eq!(beside.parent(), path.parent(), "临时文件在本体旁边");
    let name = beside.file_name().unwrap().to_string_lossy().into_owned();
    assert!(
        name.starts_with(".config.toml.") && name.ends_with(".tmp"),
        "{name}"
    );
    assert_eq!(leftovers(&temp.0, &["config.toml"]), Vec::<String>::new());
    let now = read(&path).unwrap();
    let crashed = write_with(&path, "a = 2\n", now.as_ref(), Mode::Keep, &mut |_| {
        Err(io::Error::other("崩了"))
    });
    assert!(matches!(crashed, Err(WriteError::Io(_))));
    assert_eq!(fs::read(&path).unwrap(), b"a = 9\n");
    assert_eq!(leftovers(&temp.0, &["config.toml"]), Vec::<String>::new());
}

#[test]
fn the_bom_and_the_permission_bits_stay_and_secrets_are_private() {
    let temp = Scratch::new("bits");
    let path = temp.0.join("config.toml");
    fs::write(&path, "\u{FEFF}a = 1\n").unwrap();
    fs::set_permissions(&path, fs::Permissions::from_mode(0o640)).unwrap();
    let first = read(&path).unwrap();
    write(&path, "a = 2\n", first.as_ref(), Mode::Keep).unwrap();
    assert_eq!(fs::read(&path).unwrap(), "\u{FEFF}a = 2\n".as_bytes());
    assert_eq!(mode(&path), 0o640);
    let secrets = temp.0.join("secrets.toml");
    let mut seen = None;
    write_with(&secrets, "a = \"1\"\n", None, Mode::Private, &mut |temp| {
        seen = Some(mode(temp));
        Ok(())
    })
    .unwrap();
    assert_eq!(seen, Some(0o600), "临时文件建的时候就是 0600");
    assert_eq!(mode(&secrets), 0o600);
    fs::set_permissions(&secrets, fs::Permissions::from_mode(0o644)).unwrap();
    let now = read(&secrets).unwrap();
    write(&secrets, "a = \"2\"\n", now.as_ref(), Mode::Private).unwrap();
    assert_eq!(mode(&secrets), 0o600, "替换的收回 0600");
}

#[test]
fn links_are_followed_and_left_alone() {
    let temp = Scratch::new("links");
    let dotfiles = temp.0.join("dotfiles");
    let system = temp.0.join("system");
    fs::create_dir_all(&dotfiles).unwrap();
    fs::create_dir_all(&system).unwrap();
    fs::write(dotfiles.join("miyu.toml"), "a = 1\n").unwrap();
    let link = system.join("config.toml");
    std::os::unix::fs::symlink("../dotfiles/miyu.toml", &link).unwrap();
    let first = read(&link).unwrap();
    write(&link, "a = 2\n", first.as_ref(), Mode::Keep).unwrap();
    assert_eq!(fs::read(dotfiles.join("miyu.toml")).unwrap(), b"a = 2\n");
    assert!(
        fs::symlink_metadata(&link)
            .unwrap()
            .file_type()
            .is_symlink()
    );
    assert_eq!(
        fs::read_link(&link).unwrap(),
        Path::new("../dotfiles/miyu.toml")
    );
    assert_eq!(leftovers(&system, &["config.toml"]), Vec::<String>::new());
    let dangling = system.join("settings.toml");
    std::os::unix::fs::symlink(dotfiles.join("new.toml"), &dangling).unwrap();
    write(&dangling, "b = 1\n", None, Mode::Keep).unwrap();
    assert_eq!(fs::read(dotfiles.join("new.toml")).unwrap(), b"b = 1\n");
    let one = system.join("one.toml");
    let two = system.join("two.toml");
    std::os::unix::fs::symlink(&two, &one).unwrap();
    std::os::unix::fs::symlink(&one, &two).unwrap();
    assert!(
        matches!(
            write(&one, "c = 1\n", None, Mode::Keep),
            Err(WriteError::Io(_))
        ),
        "绕圈的报错"
    );
}

#[test]
fn update_writes_only_what_changed_and_tries_again_on_a_hand_edit() {
    let temp = Scratch::new("update");
    let path = temp.0.join("config.toml");
    let mut calls = 0;
    let wrote = update::<()>(&path, Mode::Keep, &mut |text| {
        calls += 1;
        // 第一次读到以后、写以前有人手改：在新的字上重来。
        if calls == 1 {
            fs::write(&path, "x = 1\n").unwrap();
        }
        Ok(Some(format!("{text}y = 2\n")))
    })
    .unwrap();
    assert!(wrote);
    assert_eq!(calls, 2);
    assert_eq!(fs::read_to_string(&path).unwrap(), "x = 1\ny = 2\n");
    let same = update::<()>(&path, Mode::Keep, &mut |_| Ok(None)).unwrap();
    assert!(!same, "不用改的不写");
    let busy = update::<()>(&path, Mode::Keep, &mut |text| {
        fs::write(&path, format!("{text}#\n")).unwrap();
        Ok(Some(String::new()))
    });
    assert!(matches!(busy, Err(Failed::Conflict)), "一直有人在手改");
}
