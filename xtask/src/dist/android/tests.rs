use super::{clear_pie, elf_problems};

/// 拼一份最小的 64 位小端 ELF：一个程序头（`PT_DYNAMIC`），动态段里依次是 `entries`，再是 `DT_NULL`。
fn elf(entries: &[(u64, u64)]) -> Vec<u8> {
    let mut bytes = vec![0u8; 0x40 + 56];
    bytes[..6].copy_from_slice(b"\x7fELF\x02\x01");
    bytes[0x20..0x28].copy_from_slice(&0x40u64.to_le_bytes()); // e_phoff
    bytes[0x36..0x38].copy_from_slice(&56u16.to_le_bytes()); // e_phentsize
    bytes[0x38..0x3a].copy_from_slice(&1u16.to_le_bytes()); // e_phnum
    let dynamic = bytes.len();
    let size = (entries.len() + 1) * 16;
    bytes[0x40..0x44].copy_from_slice(&2u32.to_le_bytes()); // PT_DYNAMIC
    bytes[0x48..0x50].copy_from_slice(&(dynamic as u64).to_le_bytes()); // p_offset
    bytes[0x60..0x68].copy_from_slice(&(size as u64).to_le_bytes()); // p_filesz
    for (tag, value) in entries {
        bytes.extend_from_slice(&tag.to_le_bytes());
        bytes.extend_from_slice(&value.to_le_bytes());
    }
    bytes.extend_from_slice(&[0u8; 16]);
    bytes
}

#[test]
fn clearing_pie_changes_only_that_bit() {
    let mut bytes = elf(&[(1, 7), (0x6fff_fffb, 0x0800_0001), (0x1e, 8)]);
    let before = bytes.clone();
    let at = clear_pie(&mut bytes).unwrap().expect("改了");
    let changed: Vec<usize> = (0..bytes.len())
        .filter(|&i| bytes[i] != before[i])
        .collect();
    assert_eq!(changed, vec![at + 3], "只有 0x08 那一个字节");
    assert_eq!(
        u64::from_le_bytes(bytes[at..at + 8].try_into().unwrap()),
        1,
        "DF_1_NOW 留着"
    );
    // 再清一次：本来就没有了，什么都不改。
    let again = bytes.clone();
    assert_eq!(clear_pie(&mut bytes).unwrap(), None);
    assert_eq!(bytes, again);
}

#[test]
fn nothing_to_clear_and_broken_files() {
    let mut no_flags = elf(&[(1, 7)]);
    let before = no_flags.clone();
    assert_eq!(clear_pie(&mut no_flags).unwrap(), None);
    assert_eq!(no_flags, before);
    let mut two = elf(&[(0x6fff_fffb, 0x0800_0000), (0x6fff_fffb, 0x0800_0000)]);
    assert!(clear_pie(&mut two).is_err(), "两个 DT_FLAGS_1");
    let mut text = "不是 ELF，结尾是表情🙂".as_bytes().to_vec();
    assert!(clear_pie(&mut text).is_err());
    let mut cut = elf(&[(0x6fff_fffb, 0x0800_0000)]);
    cut.truncate(0x50);
    assert!(clear_pie(&mut cut).is_err(), "断在程序头里");
    let mut no_dynamic = elf(&[]);
    no_dynamic[0x40] = 1; // PT_LOAD
    assert!(clear_pie(&mut no_dynamic).is_err());
}

/// 照 `readelf -hW`、`-lW`、`-dW`（LC_ALL=C）印的样子判。
#[test]
fn the_elf_checks_read_readelf() {
    let header = "ELF Header:\n  Type:                              DYN (Position-Independent Executable file)\n";
    let segments = "  PHDR 0x000040 0x0000000000000040 0x0000000000000040 0x000268 0x000268 R   0x8\n  INTERP 0x0002a8 0x00000000000002a8 0x00000000000002a8 0x000015 0x000015 R   0x1\n      [Requesting program interpreter: /system/bin/linker64]\n  LOAD 0x000000 0x0000000000000000 0x0000000000000000 0x1e7a20 0x1e7a20 R   0x4000\n  LOAD 0x1e8000 0x00000000001ec000 0x00000000001ec000 0x4a1b2c 0x4a1b2c R E 0x4000\n";
    let dynamic = " 0x0000000000000001 (NEEDED)             Shared library: [libc.so]\n 0x0000000000000001 (NEEDED)             Shared library: [libdl.so]\n 0x000000006ffffffb (FLAGS_1)            Flags: NOW\n";
    assert!(elf_problems(header, segments, dynamic, "litemiyu").is_empty());

    let pie = dynamic.replace("Flags: NOW", "Flags: NOW PIE");
    let other = format!(
        "{dynamic} 0x0000000000000001 (NEEDED)             Shared library: [libc++_shared.so]\n"
    );
    let small = segments.replace("R E 0x4000", "R E 0x1000");
    let glibc = segments.replace("/system/bin/linker64", "/lib64/ld-linux-x86-64.so.2");
    let exec = header.replace(
        "DYN (Position-Independent Executable file)",
        "EXEC (Executable file)",
    );
    let cases = [
        (header, segments, pie.as_str(), "PIE"),
        (header, segments, other.as_str(), "libc++_shared.so"),
        (header, small.as_str(), dynamic, "16 kB"),
        (header, glibc.as_str(), dynamic, "linker64"),
        (exec.as_str(), segments, dynamic, "DYN"),
    ];
    for (header, segments, dynamic, said) in cases {
        let found = elf_problems(header, segments, dynamic, "litemiyu");
        assert_eq!(found.len(), 1, "{said}：{found:?}");
        assert!(found[0].contains(said), "{said}：{found:?}");
    }
}
