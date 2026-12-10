//! `Ctrl+G` 的编辑器存下的取不回来（2026-11-28 帮手七十九，LM-13）：存成 GBK 的、编辑器被 `kill -9` 的，输入框照原样，草稿文件
//! 留在缓存目录里（`<缓存>/tui/edit/`，只有自己读得了），屏幕上说为什么没取回来、草稿在哪。原来读不成 UTF-8 的什么都不说、照样
//! 删掉草稿，编辑器里写的字就没了。编辑器换成替身：`$VISUAL` 是一句往文件里写字的 `printf`（八进制转义，`dash` 的 `printf`
//! 也认），不开窗口、不读终端。

use std::path::PathBuf;

use crate::support::{Options, Session, served};

/// 按 `Ctrl+G` 以前输入框里的字。
const BEFORE: &str = "原来的草稿🙂abc";

/// GBK 的「你好，世界」。
const GBK: &[u8] = b"\xc4\xe3\xba\xc3\xa3\xac\xca\xc0\xbd\xe7";

/// 草稿文件放在哪：`<缓存>/tui/edit/` 里唯一的那一个。
fn drafts(session: &Session) -> Vec<PathBuf> {
    let dir = crate::support::paths::Paths::under(session.data())
        .cache
        .join("tui")
        .join("edit");
    std::fs::read_dir(dir)
        .map(|entries| entries.filter_map(|e| Some(e.ok()?.path())).collect())
        .unwrap_or_default()
}

/// 起窗口，打 [`BEFORE`]，按 `Ctrl+G`，等提示里出现 `said`；交回窗口。
fn edit_with(editor: &'static str, said: &str) -> (Session, crate::support::Served) {
    let server = served(Vec::new());
    let options = Options {
        env: vec![("VISUAL", editor)],
        ..Options::default()
    };
    let session = Session::start_with(&server.base_url, &[], &options);
    session.wait_for("❯", "输入框");
    session.type_text(BEFORE);
    session.wait_for(&format!("❯ {BEFORE}"), "打的字");
    session.press(b"\x07");
    session.wait_for(said, "说了为什么没取回来");
    (session, server)
}

/// 输入框照原样、草稿文件留着（内容是 `bytes`、只有自己读得了），提示里写着它在哪。
fn kept(session: &Session, bytes: &[u8]) {
    use std::os::unix::fs::PermissionsExt;
    let screen = session.screen();
    assert!(
        screen.contains(&format!("❯ {BEFORE}")),
        "输入框照原样：\n{screen}"
    );
    let files = drafts(session);
    assert_eq!(files.len(), 1, "草稿文件留着：{files:?}");
    let file = &files[0];
    assert_eq!(std::fs::read(file).expect("读得了"), bytes, "草稿没被动过");
    let mode = std::fs::metadata(file).expect("在").permissions().mode() & 0o777;
    assert_eq!(mode, 0o600, "只有自己读得了");
    let name = file
        .file_name()
        .expect("有名字")
        .to_string_lossy()
        .into_owned();
    // 路径长了会折行：只认文件名。
    let flat: String = screen.split_whitespace().collect();
    assert!(
        flat.contains(&name),
        "提示里写着草稿在哪（{name}）：\n{screen}"
    );
}

#[test]
fn text_saved_as_gbk_stays_in_the_draft_file_and_the_input_is_kept() {
    let (session, _server) = edit_with(
        r"printf '\304\343\272\303\243\254\312\300\275\347' >",
        "不是 UTF-8",
    );
    kept(&session, GBK);
}

#[test]
fn an_editor_killed_with_its_text_written_keeps_the_draft_file() {
    // 编辑器写下了字（UTF-8 的中文、表情），随后被 `kill -9`：不当成正常退出取回，草稿留着。
    let (session, _server) = edit_with("printf '编辑器里写的😀' > \"$1\"; kill -9 $$; :", "信号 9");
    kept(&session, "编辑器里写的😀".as_bytes());
}

#[test]
fn a_normal_exit_takes_the_text_back_and_removes_the_draft_file() {
    // 对照：正常退出、UTF-8 的取回来，草稿文件删掉。
    let server = served(Vec::new());
    let options = Options {
        env: vec![("VISUAL", "printf '编辑器里写的😀\\n' >")],
        ..Options::default()
    };
    let session = Session::start_with(&server.base_url, &[], &options);
    session.wait_for("❯", "输入框");
    session.type_text(BEFORE);
    session.wait_for(&format!("❯ {BEFORE}"), "打的字");
    session.press(b"\x07");
    session.wait_for("❯ 编辑器里写的😀", "取回来了");
    assert!(
        drafts(&session).is_empty(),
        "草稿文件删了：{:?}",
        drafts(&session)
    );
}
