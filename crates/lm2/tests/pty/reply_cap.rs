//! CAP-1（2026-12-04 协调人定）：一次回答攒下的内容（正文、思考、工具调用的参数）到 8 MiB 就停这一轮，照「回答太大」那一路收
//! （不重试），给人看的话说明的是内容的大小；会话照常接着用。

use crate::cli::{Home, Input, serve, stream};
use crate::replies::says;

#[test]
fn a_reply_over_eight_mib_of_content_stops_and_the_session_goes_on() {
    // 9 段，每段 1 MiB 上下：中文开头、表情结尾。
    let piece: String = format!("中{}😀", "a".repeat(1024 * 1024 - 7));
    let pieces: Vec<&str> = (0..9).map(|_| piece.as_str()).collect();
    let server = serve(vec![stream(says(&pieces)), stream(says(&["接着说😀"]))]);
    let home = Home::new(Some(&server.base_url));
    let out = home.run(&["ask", "说很多很多😀"], Input::Null);
    assert_ne!(out.code, Some(0), "停了这一轮：{}", out.stderr);
    assert!(
        out.stderr.contains("8 MiB"),
        "说明是 8 MiB 的内容：{}",
        out.stderr
    );
    assert_eq!(server.talks().len(), 1, "不重试");
    let next = home.run(&["ask", "-c", "再说一句😀"], Input::Null);
    assert_eq!(next.code, Some(0), "{}", next.stderr);
    assert!(next.stdout.contains("接着说😀"), "{}", next.stdout);
}
