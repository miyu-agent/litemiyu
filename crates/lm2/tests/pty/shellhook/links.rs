//! MD-1（2026-12-03 项目主人定）：shell 集成里印在终端上的回答收不到点击，用链接语法写的链接照旧画 `标题 <地址>`；全屏界面里
//! 只画标题（`link_titles.rs`）。

use super::{nothing, say, terminal};
use crate::cli::{Home, serve, stream};
use crate::replies::says;

#[test]
fn links_printed_in_the_shell_keep_their_address() {
    let server = serve(vec![stream(says(&[
        "资料：\n\n- [Rust 官方文档😀](https://example.invalid/rust-docs)（官网，2026-11）：入门\n\n裸地址 https://example.invalid/bare 照写。\n\n说完了😀",
    ]))]);
    let home = Home::new(Some(&server.base_url));
    let said = say(
        &home,
        &home.work,
        ("给几个链接😀", &terminal("links"), None),
        &[],
        nothing,
    );
    assert_eq!(said.code, Some(0), "{:?}", said.shown);
    let lines = said.lines(120);
    assert!(
        lines.iter().any(|l| l.contains(
            "Rust 官方文档😀 <https://example.invalid/rust-docs>（官网，2026-11）：入门"
        )),
        "{lines:#?}"
    );
    assert!(
        lines
            .iter()
            .any(|l| l.contains("裸地址 https://example.invalid/bare 照写。")),
        "{lines:#?}"
    );
    assert!(lines.iter().any(|l| l.contains("说完了😀")), "{lines:#?}");
}
