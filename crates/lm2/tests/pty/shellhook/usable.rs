//! shell 集成里模型用不上（key 取不到）：同全屏，这一轮照「没有可用的模型」结束，请求一次都不发（帮手四十五，2026-11-27；
//! `usable.rs` 那几条的 shell 集成版，期望的字照发行版 2026.11.2 在终端上印的写）。

use super::{nothing, say, terminal};
use crate::cli::{Home, serve, stream};
use crate::replies::says;

#[test]
fn a_key_that_cannot_be_read_says_there_is_no_usable_model() {
    let server = serve(vec![stream(says(&["不该到这里"]))]);
    let home = Home::new(Some(&server.base_url));
    let text = crate::cli::config(&server.base_url).replace("LITEMIYU_TEST_KEY", "LM2_UNSET_KEY");
    home.write_config(&text);
    let said = say(
        &home,
        &home.work,
        ("你好", &terminal("usable"), None),
        &[],
        nothing,
    );
    assert_eq!(said.code, Some(0), "{:?}", said.shown);
    let lines = said.lines(120);
    assert!(
        lines
            .iter()
            .any(|line| line.trim() == "出错：没有可用的模型"),
        "{lines:#?}"
    );
    assert!(server.requests().is_empty(), "一次请求都不发");
}
