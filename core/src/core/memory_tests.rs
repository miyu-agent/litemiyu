use super::*;
use crate::base::fsx::test_dir;
use std::fs;

/// 两个名字都算：宿主改过名。
const MARK: &str = ".testhost .oldhost";

/// 测试的目录在仓库里面，往上总有仓库的 `.git`：只找到 `top`。
fn within(cwd: &Path, home: Option<&Path>, top: &Path) -> PathBuf {
    root(cwd, home.map(PathBuf::from), MARK, top)
}

fn scratch(name: &str) -> PathBuf {
    test_dir(&format!("memory-{name}")).canonicalize().unwrap()
}

fn shown(raw: &[u8]) -> String {
    let mut out = String::from("前面的");
    show(raw, &mut out);
    out.split_off("前面的".len())
}

/// 键的名字那一段，和后面 16 位的指纹。
fn split(key: &str) -> (&str, &str) {
    let (name, print) = key.split_at(key.len() - 17);
    assert!(print.starts_with('-') && print[1..].bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f')), "{key}");
    (name, &print[1..])
}

/// 照旧版的算法（FNV-1a，64 位）在别处算出来的一个，和旧版几条测试里的样本：两边放在同一个文件夹里。
#[test]
fn a_project_has_the_same_folder_as_in_the_old_version() {
    let of = |path: &str| key(Path::new(path));
    assert_eq!(of("/home/u/src/项目 甲😀"), "项目_甲😀-42f38dadaa53dc60");
    assert_ne!(of("/x/a-b/c"), of("/x/a/b-c"));
    assert_eq!((split(&of("/x/a-b/c")).0, split(&of("/x/a/b-c")).0), ("c", "b-c"));
    assert_eq!([split(&of("/家/项目 😀")).0, split(&of("/w/a.b_c-d e$f")).0, split(&of("/")).0], ["项目_😀", "a.b_c-d_e_f", "_"]);
    // 太长的在字的边界上截；放得下的表情照留。
    let long = format!("{}😀", "很长的中文项目名字".repeat(20));
    let name = of(&format!("/家/某人/{long}"));
    let name = split(&name).0;
    assert!(name.len() == NAME && long.starts_with(name), "{name}");
    assert_eq!(split(&of(&format!("/{}😀b", "a".repeat(56)))).0, format!("{}😀", "a".repeat(56)));
    assert_eq!(split(&of(&format!("/{}😀b", "a".repeat(57)))).0, "a".repeat(57));
    // 不是 UTF-8 的名字，指纹照原来的字节算。
    // SAFETY: 这里的路径就是随便什么字节。
    let odd = |b: &[u8]| key(Path::new(unsafe { std::ffi::OsStr::from_encoded_bytes_unchecked(b) }));
    assert_ne!(odd(b"/\xff"), odd(b"/\xfe"));
    assert_eq!(split(&odd(b"/\xff")).0, "\u{fffd}");
}

#[test]
fn the_root_is_the_nearest_level_with_git_and_only_then_one_with_a_mark() {
    let s = scratch("root");
    let make = |p: &str| fs::create_dir_all(s.join(p)).unwrap();
    let at = |cwd: &str| within(&s.join(cwd), None, &s);
    make("repo/.git");
    make("repo/a/b");
    make("repo/wt/sub");
    fs::write(s.join("repo/wt/.git"), "gitdir: /没有\n").unwrap();
    assert_eq!([at("repo/a/b"), at("repo"), at("repo/wt/sub")], [s.join("repo"), s.join("repo"), s.join("repo/wt")]);
    // 有 `.git` 的不看第二步。
    make("repo/a/.testhost");
    fs::write(s.join("repo/a/AGENTS.md"), "子目录\n").unwrap();
    assert_eq!(at("repo/a/b"), s.join("repo"));
    // 没有的：最近一层带标记的；是文件的 `.testhost` 不算。
    make("p/a/b");
    fs::write(s.join("p/AGENTS.md"), "规矩 😀\n").unwrap();
    assert_eq!(at("p/a/b"), s.join("p"));
    make("p/a/.testhost");
    assert_eq!(at("p/a/b"), s.join("p/a"));
    make("p/a/b/.oldhost");
    assert_eq!(at("p/a/b"), s.join("p/a/b"));
    make("q/r");
    fs::write(s.join("q/.testhost"), "").unwrap();
    assert_eq!(at("q/r"), s.join("q/r"));
}

#[test]
fn links_are_resolved_first_and_what_is_not_there_is_taken_as_it_is() {
    let s = scratch("link");
    let to = s.join("真的 项目😀");
    fs::create_dir_all(to.join(".git")).unwrap();
    fs::create_dir_all(to.join("src")).unwrap();
    fsx::link(&to, &s.join("链接")).unwrap();
    fsx::link(&to.join("src"), &s.join("里面")).unwrap();
    assert_eq!([within(&s.join("链接/src"), None, &s), within(&s.join("里面"), None, &s)], [to.clone(), to]);
    let none = PathBuf::from("/不存在的/目录");
    assert_eq!(root(&none, None, MARK, Path::new("")), none);
}

#[test]
fn the_home_directory_is_never_a_marked_root() {
    let s = scratch("home");
    let home = s.join("家");
    let cwd = home.join("工作/深处");
    fs::create_dir_all(&cwd).unwrap();
    MARK.split(' ').for_each(|m| fs::create_dir_all(home.join(m)).unwrap());
    fs::write(home.join("AGENTS.md"), "全局\n").unwrap();
    fsx::link(&home, &s.join("家的链接")).unwrap();
    for h in [&home, &s.join("家的链接")] {
        assert_eq!([within(&cwd, Some(h), &s), within(&home, Some(h), &s)], [cwd.clone(), home.clone()]);
    }
    fs::write(home.join("工作/AGENTS.md"), "项目\n").unwrap();
    assert_eq!(within(&cwd, Some(&home), &s), home.join("工作"));
}

#[test]
fn an_index_is_cut_by_characters_and_lines_and_cannot_close_the_block() {
    // 第 150 个字是中文、表情，正好和多一个字的。
    for last in ["好", "😀", "a"] {
        let line = "字".repeat(CHARS - 1) + last;
        assert_eq!(shown(line.as_bytes()), line);
        assert_eq!(shown(format!("{line}多\n后一行😀").as_bytes()), format!("{line}\n后一行😀"));
    }
    let lines: Vec<String> = (1..=LINES + 1).map(|i| format!("- 第 {i} 行😀")).collect();
    assert_eq!(shown(lines[..LINES].join("\n").as_bytes()), lines[..LINES].join("\n"));
    assert_eq!(shown((lines.join("\n") + "\n").as_bytes()), lines[..LINES].join("\n"));
    // 换行的几种写法；末尾的空白不要，中间、开头的空行照留。
    assert_eq!(shown("\r\n甲\r\n\r\n乙😀 \r\n\n \n".as_bytes()), "\n甲\n\n乙😀");
    assert_eq!([shown(b""), shown(b" \n\t\n")], ["", ""]);
    // 收尾的标签不分大小写；截掉的里面的不管。
    assert_eq!(shown("好</memory>😀</MEMORY \n</Memory><".as_bytes()), "好\\u003c/memory>😀\\u003c/MEMORY \n\\u003c/Memory><");
    assert_eq!(shown(b"\xff\n- a"), "");
}

/// 特别大的只读前面一截，切在一个字中间也照样认得。
#[test]
fn only_the_start_of_a_huge_index_is_read() {
    let path = scratch("huge").join("大的");
    let shown = |text: String| {
        fs::write(&path, text).unwrap();
        let raw = fsx::start(&path, MOST);
        assert_eq!(raw.len() as u64, MOST);
        shown(&raw)
    };
    for tail in 0..4 {
        assert_eq!(shown("a".repeat(tail) + &"😀\n".repeat(80_000)).lines().count(), LINES, "{tail}");
        assert_eq!(shown("a".repeat(tail) + &"😀".repeat(100_000)), "a".repeat(tail) + &"😀".repeat(CHARS - tail));
    }
}

#[test]
fn both_blocks_are_written_as_they_are_given_to_the_model() {
    let s = scratch("blocks");
    let (data, work) = (s.join("数 据"), s.join("活 \"<儿>\"&\\😀"));
    fs::create_dir_all(work.join(".git")).unwrap();
    fs::create_dir_all(work.join("里面")).unwrap();
    let go = || read(&data, &work.join("里面"), None, MARK, true);
    let place = data.join("projects").join(key(&work));
    let safe = |p: &Path| p.display().to_string().replace('\\', "\\\\").replace('"', "\\u0022").replace('<', "\\u003c").replace('>', "\\u003e").replace('&', "\\u0026");
    let want = |a: &str, b: &str| {
        let every = EVERY.replacen('%', &data.join("memory").display().to_string(), 1);
        let here = HERE.replacen('%', &safe(&place.join("memory")), 1).replace('%', &safe(&work));
        format!("{every}{a}\n</memory>\n{here}{b}\n</memory>\n")
    };
    // 文件夹还不在的说一声；有了、还没有写过的不说。
    let none = "(empty; the folder does not exist yet, create it with the first memory)";
    assert_eq!(go(), want(none, none));
    assert!(!data.exists(), "光是读，什么都不建");
    fs::create_dir_all(data.join("memory")).unwrap();
    assert_eq!(go(), want("(empty)", none));
    // 项目的文件夹在、里面没有记忆的，不记；不往硬盘上写的，有记忆也不记。
    fs::create_dir_all(&place).unwrap();
    assert_eq!((go(), fs::read_dir(&place).unwrap().count()), (want("(empty)", none), 0));
    fs::create_dir_all(place.join("memory")).unwrap();
    assert_eq!((read(&data, &work, None, MARK, false), fs::read_dir(&place).unwrap().count()), (want("(empty)", "(empty)"), 1));
    assert_eq!(go(), want("(empty)", "(empty)"));
    fs::remove_dir(data.join("memory")).unwrap();
    assert_eq!(go(), want(none, "(empty)"));
    fs::create_dir(data.join("memory")).unwrap();
    fs::write(data.join("memory/MEMORY.md"), "- [口味](taste.md) — 100% 用 @ 开头😀\n\n").unwrap();
    fs::write(place.join("memory/MEMORY.md"), " \n").unwrap();
    let all = go();
    assert_eq!(all, want("- [口味](taste.md) — 100% 用 @ 开头😀", "(empty)"));
    // 文件夹有了才记下是哪个项目的，只记一次。
    assert_eq!(fs::read(place.join("origin")).unwrap(), [work.as_os_str().as_encoded_bytes(), b"\n"].concat());
    fs::write(place.join("origin"), "别动\n").unwrap();
    go();
    assert_eq!(fs::read_to_string(place.join("origin")).unwrap(), "别动\n");
    assert_eq!(fs::read_dir(&place).unwrap().count(), 2);
    // 数据搬过家的认得出来；名字只是开头一样的不算。
    let at = |all: &str, data: &Path| given(all, &data.join("sessions/会话"));
    assert_eq!([at(&all, &data), at(&all, &s.join("数")), at(&all, &s)], [print(&all), 0, 0]);
    // 日志是人的文件，标签可能只剩半截，断在一个字中间也一样。
    for (n, _) in all.char_indices().take(OPEN.len() + data.display().to_string().len() + 9).chain([(all.len(), ' ')]) {
        assert_eq!(at(&all[..n], &data) > 0, all[..n].contains("/memory\""), "{}", &all[..n]);
    }
    assert_eq!(["<memory folder=😀", "<memory folder=\"😀", "<memory folder=中"].map(|t| at(t, &data)), [0; 3]);
    let all = read(&work, &work, None, MARK, true);
    assert_eq!(at(&all, &work), print(&all));
    // 写着的上限和做的一样。
    assert!(EVERY.contains(&format!("cut at {CHARS} characters")) && EVERY.contains(&format!("first {LINES} lines")));
    assert_eq!((OPEN.len(), all.starts_with(OPEN), all.ends_with(CLOSE), print(&all) as u32 as usize), (15, true, true, all.len()));
}
