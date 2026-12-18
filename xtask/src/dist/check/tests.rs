use super::{
    contains, elf_kind, linked, macos_problems, name_of, static_problems, version_matches,
};
use crate::dist::{MAIN, MIGRATOR};

#[test]
fn the_printed_version_must_be_exactly_one_line_with_the_package_version() {
    assert!(version_matches("litemiyu 2026.11.0\n", "litemiyu", "2026.11.0").is_ok());
    assert!(version_matches("litemiyu 2026.11.1\n", "litemiyu", "2026.11.0").is_err());
    assert!(version_matches("litemiyu 2026.11.0", "litemiyu", "2026.11.0").is_err());
    assert!(version_matches("litemiyu 2026.11.0\nmore\n", "litemiyu", "2026.11.0").is_err());
    assert!(version_matches("", "litemiyu", "2026.11.0").is_err());
    assert!(
        version_matches(
            "litemiyu-migrate 2026.11.0\n",
            "litemiyu-migrate",
            "2026.11.0"
        )
        .is_ok()
    );
    assert!(version_matches("litemiyu 2026.11.0\n", "litemiyu-migrate", "2026.11.0").is_err());
}

/// 压缩包名认得出两种：迁移工具的名字也以 `litemiyu-` 开头，要先认它。
#[test]
fn the_archive_name_tells_the_kind_and_the_version() {
    let (kind, version) =
        name_of("litemiyu-2026.11.2-linux-x86_64.tar.gz", "linux-x86_64").unwrap();
    assert_eq!((kind, version.as_str()), (MAIN, "2026.11.2"));
    let (kind, version) = name_of(
        "litemiyu-migrate-2026.11.2-rc.1-macos-aarch64.tar.gz",
        "macos-aarch64",
    )
    .unwrap();
    assert_eq!((kind, version.as_str()), (MIGRATOR, "2026.11.2-rc.1"));
    for bad in [
        "litemiyu-2026.11.2-linux-aarch64.tar.gz",
        "litemiyu-2026.11.2-linux-x86_64.tar",
        "litemiyu--linux-x86_64.tar.gz",
        "litemiyu-migrate--linux-x86_64.tar.gz",
        "other-2026.11.2-linux-x86_64.tar.gz",
    ] {
        assert!(name_of(bad, "linux-x86_64").is_err(), "{bad}");
    }
}

/// 全静态：静态的程序有动态段（自己改写自己的地址用）也没关系，只要没有 `NEEDED`、没有 `INTERP`。
#[test]
fn a_static_program_needs_no_library_and_no_interpreter() {
    let static_pie = "Dynamic section at offset 0x95a710 contains 20 entries:\n  0x000000000000000c (INIT)               0x59000\n  0x000000006ffffffb (FLAGS_1)            Flags: NOW PIE\n";
    let segments = "Elf file type is DYN (Position-Independent Executable file)\n  PHDR           0x000040\n  LOAD           0x000000 0x0000000000000000\n  DYNAMIC        0x95a710\n";
    assert!(static_problems(static_pie, segments, "litemiyu").is_empty());
    assert!(
        static_problems(
            "There is no dynamic section in this file.\n",
            "  LOAD 0x0\n",
            "litemiyu"
        )
        .is_empty()
    );
    let dynamic = " 0x0000000000000001 (NEEDED)             共享库：[libc.so.6]\n 0x0000000000000001 (NEEDED)             共享库：[libgcc_s.so.1]\n";
    let interp = "  PHDR           0x000040\n  INTERP         0x0002a8 0x00000000000002a8\n      [Requesting program interpreter: /lib64/ld-linux-x86-64.so.2]\n";
    let problems = static_problems(dynamic, interp, "litemiyu");
    assert_eq!(problems.len(), 2, "{problems:?}");
    assert!(
        problems[0].contains("libc.so.6、libgcc_s.so.1"),
        "{problems:?}"
    );
    assert!(problems[1].contains("INTERP"), "{problems:?}");
}

#[test]
fn the_elf_kind_comes_from_the_header() {
    assert_eq!(
        elf_kind(
            "  Type:                              DYN (Position-Independent Executable file)\n"
        ),
        Some("DYN (Position-Independent Executable file)")
    );
    assert_eq!(
        elf_kind("  Type:   EXEC (Executable file)\n"),
        Some("EXEC (Executable file)")
    );
    assert_eq!(elf_kind("nothing"), None);
}

/// macOS：`otool -L` 第一行是程序自己，后面每行一个库；单子里的过，多出来的报出来。`ok` 是 2026-12-08 在 Mac Studio 上 `otool -L`
/// 主程序印的原样（MC-4 起读钥匙串的两个框架用到时才装，不再链）；再链上它们的报出来。
#[test]
fn a_macos_program_links_only_the_listed_system_libraries() {
    let ok = "target/plain/aarch64-apple-darwin/release/litemiyu:\n\
              \t/usr/lib/libiconv.2.dylib (compatibility version 7.0.0, current version 7.0.0)\n\
              \t/usr/lib/libSystem.B.dylib (compatibility version 1.0.0, current version 1356.0.0)\n";
    assert_eq!(
        linked(ok),
        ["/usr/lib/libiconv.2.dylib", "/usr/lib/libSystem.B.dylib"]
    );
    assert!(macos_problems(ok).is_empty(), "{:?}", macos_problems(ok));
    let more = format!(
        "{ok}\t/System/Library/Frameworks/Security.framework/Versions/A/Security (compatibility version 1.0.0, current version 61901.120.67)\n\
         \t/usr/lib/libz.1.dylib (compatibility version 1.0.0, current version 1.2.12)\n"
    );
    let problems = macos_problems(&more);
    assert_eq!(problems.len(), 2, "{problems:?}");
    assert!(problems[0].contains("Security.framework"));
    assert!(problems[1].contains("libz.1.dylib"));
}

#[test]
fn contains_finds_a_path_anywhere() {
    assert!(contains(b"abc/home/x/def", b"/home/x"));
    assert!(!contains(b"abc", b"/home/x"));
}

/// 交叉编的包多了放错架构的可能：每个发行目标的架构都认得出该是哪个机器号（`readelf -h` 的写法），别的不认。
#[test]
fn each_release_architecture_has_its_machine() {
    for (target, _) in crate::build::RELEASES {
        let arch = target.split('-').next().unwrap_or_default();
        assert!(super::machine_of(arch).is_some(), "{target}");
    }
    assert_eq!(super::machine_of("loongarch64"), Some("LoongArch"));
    assert_eq!(super::machine_of("riscv64gc"), None);
}
