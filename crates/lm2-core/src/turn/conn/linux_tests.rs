//! 手机上那一句跟着 Linux 环境换（AD-53）。工具说明里不写是哪种 shell（主线 CT-7c），原来照环境换 shell 名字的那一段（`linux.rs` 的
//! `follow_linux`、`swap_shell`）2026-12-15 变基到主线 f69ef29 时去掉了。

use std::sync::Arc;

use crate::tools::shell::linux::{Mode, Spec};

fn spec(shell: &str) -> Mode {
    Mode::Linux(Arc::new(Spec {
        id: "ubuntu".into(),
        name: "Ubuntu 26.04 🐧".into(),
        argv: vec!["/p".into()],
        env: Vec::new(),
        shell: shell.into(),
        install: Some("apt-get install -y".into()),
    }))
}

/// 手机上那一句跟着本机那一行作为事实走（SY-1；原来在系统提示里就地换，`swap_line` 随之去掉）：Linux 环境开着的那一句照规格写，
/// 也认得出是本机那一块里的（和最近同类整块比，变了再交）。
#[test]
fn the_android_line_follows_the_environment_and_goes_with_the_machine_line() {
    let linux = crate::prompt::android_line(&spec("/bin/bash"));
    assert!(
        linux.starts_with("This is Android, but") && linux.contains("Ubuntu 26.04 🐧"),
        "{linux}"
    );
    assert!(linux.contains("`apt-get install -y <package>`"), "{linux}");
    let plain = crate::prompt::android_line(&Mode::Android);
    assert_ne!(linux, plain);
    assert!(crate::prompt::machine_tail(&linux) && crate::prompt::machine_tail(&plain));
}
