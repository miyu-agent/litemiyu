use super::*;

/// 照旧名字写的变量换成现在的名字，换完一个旧的都不剩，只有指着程序的那一个（和只有开头、没有名字的）不动。每一种都另起一个自己来看：那里没有别的线程。
#[test]
fn variables_with_the_old_name_get_the_new_one() {
    const TURN: &str = "YUJIAN_TEST_RENAME";
    type Vars = &'static [(&'static str, &'static str)];
    // 一开始有的，换完以后有的。
    let all: &[(Vars, Vars)] = &[
        // 值不变，别的、长得像的不动。
        (&[(was!("HOME"), "/数据=😀"), (was!("X"), "短的"), (was!(""), "空的"), (was!("KEY"), ""), (was!(), "像"), (concat!(was!(), "S_HOME"), "像")], &[(own!("HOME"), "/数据=😀"), (own!("X"), "短的"), (was!(""), "空的"), (own!("KEY"), ""), (was!(), "像"), (concat!(was!(), "S_HOME"), "像")]),
        // 两个都有的照现在的，空的也是。
        (&[(was!("HOME"), "/旧"), (own!("HOME"), "/新"), (was!("URL"), "旧"), (own!("URL"), ""), (was!("MODEL"), "旧"), (own!("MODEL"), "新"), (was!("COLOR"), "16")], &[(own!("HOME"), "/新"), (own!("URL"), ""), (own!("MODEL"), "新"), (own!("COLOR"), "16")]),
        // 旧版的命令里：不当成自己的会话。
        (
            &[(was!("BIN"), "/usr/bin/旧"), (was!("TOOL_SOCK"), "/s"), (was!("TOOL_TOKEN"), "t"), (was!("MODEL"), "a/甲😀"), (was!("EFFORT"), "default"), (was!("SESSION_LOG"), "/h/sessions/1"), (was!("GIVEN"), "1"), (was!("TOOL_PATH"), "/工具")],
            &[(was!("BIN"), "/usr/bin/旧"), (own!("TOOL_SOCK"), "/s"), (own!("TOOL_TOKEN"), "t"), (own!("MODEL"), "a/甲😀"), (own!("EFFORT"), "default"), (own!("TOOL_PATH"), "/工具")],
        ),
        // 自己的命令里又照旧名字写了模型的，照写的；会话的别的几样还在。
        (
            &[(own!("BIN"), "/b"), (was!("BIN"), "/b"), (own!("MODEL"), "外面的"), (own!("EFFORT"), "high"), (own!("SESSION_LOG"), "/h/sessions/2"), (was!("MODEL"), "写的😀"), (was!("URL"), "http://写的")],
            &[(own!("BIN"), "/b"), (was!("BIN"), "/b"), (own!("MODEL"), "写的😀"), (own!("EFFORT"), "high"), (own!("SESSION_LOG"), "/h/sessions/2"), (own!("URL"), "http://写的")],
        ),
        (&[], &[]),
    ];
    let ours = |name: &str| [was!(), was!(""), own!("")].iter().any(|of| name.starts_with(of));
    if let Some(turn) = var_os(TURN) {
        let mut want: Vec<_> = all[turn.to_str().unwrap().parse::<usize>().unwrap()].1.iter().map(|&(k, v)| (k.to_owned(), v.to_owned())).collect();
        want.sort();
        // 第二遍什么都不改。
        for _ in 0..2 {
            renamed();
            // 不算数的名字里有 `-`，别的程序看到的也是这一块（见 `door.rs` 的 `hand_over`）。
            let mut got: Vec<_> = std::env::vars().filter(|(k, _)| ours(k) && !k.contains('-')).collect();
            got.sort();
            assert_eq!(got, want);
            #[cfg(not(target_os = "macos"))]
            {
                let text = String::from_utf8(std::fs::read("/proc/self/environ").unwrap()).unwrap();
                let mut seen: Vec<_> = text.split_terminator('\0').filter_map(|v| v.split_once('=')).filter(|(k, _)| ours(k) && !k.contains('-')).map(|(k, v)| (k.to_owned(), v.to_owned())).collect();
                seen.sort();
                assert_eq!(seen, want);
            }
        }
        return;
    }
    let me = concat!(module_path!(), "::variables_with_the_old_name_get_the_new_one").split_once("::").unwrap().1;
    for (i, (set, _)) in all.iter().enumerate() {
        // 先后倒过来也一样。
        for back in [false, true] {
            let clean = std::env::vars_os().filter(|(k, _)| !k.to_str().is_some_and(ours));
            let set: Vec<_> = if back { set.iter().rev().collect() } else { set.iter().collect() };
            // `Command` 按名字排好了再给，先后要靠 `env` 一个一个接上去。
            let out = std::process::Command::new("env").args(set.iter().map(|(k, v)| [k, "=", v].concat())).arg(std::env::current_exe().unwrap()).args(["--exact", me, "--test-threads=1"]).env_clear().envs(clean).env(TURN, i.to_string()).output().unwrap();
            let said = String::from_utf8_lossy(&out.stdout);
            assert!(out.status.success() && said.contains("1 passed"), "第 {i} 种：{said}");
        }
    }
}

/// 改名以前的几个目录都在里面；`XDG_…` 空的、相对的不算，没有家目录的只剩它们。每一种都另起一个自己来看：那里没有别的线程。
#[test]
fn the_directories_from_before_the_rename() {
    const TURN: &str = "YUJIAN_TEST_FORMER";
    if let Some(want) = var_os(TURN) {
        let got = former().into_iter().map(|p| p.into_os_string().into_string().unwrap()).collect::<Vec<_>>().join(":");
        assert_eq!(got, want.into_string().unwrap());
        return;
    }
    let usual = concat!("/家/😀/.", was!(), "/data:/家/😀/.", was!(), "/config:/家/😀/.config/", was!(), ":/家/😀/.local/share/", was!());
    let me = concat!(module_path!(), "::the_directories_from_before_the_rename").split_once("::").unwrap().1;
    for (set, want) in [
        (&[("HOME", "/家/😀")][..], usual),
        (&[("HOME", "/家/😀/"), ("XDG_CONFIG_HOME", ""), ("XDG_DATA_HOME", "相对的")], usual),
        (&[("HOME", "/家/😀"), ("XDG_CONFIG_HOME", "/配置"), ("XDG_DATA_HOME", "/数据/")], concat!("/家/😀/.", was!(), "/data:/家/😀/.", was!(), "/config:/家/😀/.config/", was!(), ":/家/😀/.local/share/", was!(), ":/配置/", was!(), ":/数据/", was!())),
        (&[("XDG_DATA_HOME", "/数据")], concat!("/数据/", was!())),
        (&[("HOME", "")], ""),
    ] {
        let out = std::process::Command::new(std::env::current_exe().unwrap()).args(["--exact", me, "--test-threads=1"]).env_clear().env(TURN, want).envs(set.iter().copied()).output().unwrap();
        let said = String::from_utf8_lossy(&out.stdout);
        assert!(out.status.success() && said.contains("1 passed"), "{set:?}：{said}");
    }
}

/// 从链接启动的，照真的文件找旁边的程序：链接那里的同名程序是别人的。找不到这个文件的照写的路径。
#[test]
fn the_program_beside_is_beside_the_real_file() {
    let dir = crate::base::fsx::test_dir("env-beside").canonicalize().unwrap();
    crate::base::fsx::link(&dir.join("lib"), &dir.join("bin")).unwrap();
    std::fs::write(dir.join("lib/it"), "").unwrap();
    for (exe, at) in [("bin/it", "lib/other"), ("lib/it", "lib/other"), ("bin/gone", "bin/other")] {
        assert_eq!(next_to(dir.join(exe), "other"), Some(dir.join(at)), "{exe}");
    }
}
