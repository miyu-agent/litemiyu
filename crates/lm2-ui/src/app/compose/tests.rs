//! `Ctrl+G` 的编辑器退出以后取回草稿（2026-11-28 帮手七十九，LM-13）：取得回来的放进输入框、删掉草稿文件；取不回来的（不是
//! UTF-8、读不了、文件没了、编辑器非零退出、被信号结束、起不来）输入框照原样，草稿文件留着，提示里写为什么、在哪。

use std::os::unix::process::ExitStatusExt;
use std::path::PathBuf;
use std::process::ExitStatus;

use crate::app::App;
use crate::config::Config;
use crate::core::Core;
use crate::editor::{Edit, Then};
use crate::input::Draft;

/// 按 `Ctrl+G` 以前输入框里的字：中文、表情放在开头、中间、结尾。
const BEFORE: &str = "🙂原来的草稿，写到一半abc😀";

/// 编辑器里写的（UTF-8 的那几种取回来应该是它）。
const WRITTEN: &str = "你好，世界。这是在编辑器里写的一大段🎉";

/// 正常退出。
fn ok() -> ExitStatus {
    ExitStatus::from_raw(0)
}

fn fresh() -> App {
    let mut app = App::new(Config::builtin().expect("出厂的配置读得懂"), Core::idle());
    app.typing.input.editor.set_draft(Draft::plain(BEFORE));
    app
}

/// 一份草稿文件，里面是 `bytes`（编辑器存下的样子）。
fn draft_file(tag: &str, bytes: &[u8]) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("litemiyu-compose-{}", std::process::id()));
    std::fs::create_dir_all(&dir).expect("建得了目录");
    let file = dir.join(format!("litemiyu-prompt-{tag}.md"));
    std::fs::write(&file, bytes).expect("写得进去");
    file
}

/// 编辑器照 `status` 退了（`ran` 交回的样子）。
fn edited(app: &mut App, file: &std::path::Path, ran: std::io::Result<ExitStatus>) {
    let edit = Edit {
        editor: "vi".into(),
        file: file.to_path_buf(),
        then: Then::Compose(Draft::plain(BEFORE)),
    };
    app.edited(edit, Ok(ran));
}

fn typed(app: &App) -> String {
    app.typing.input.draft().text
}

fn notice(app: &App) -> String {
    app.typing
        .notice
        .as_ref()
        .map(|n| format!("{}{}", n.text, n.tail))
        .unwrap_or_default()
}

/// 取不回来：输入框照原样，草稿文件还在、一个字节没动，提示里有 `why`、有文件在哪。
fn kept(app: &App, file: &std::path::Path, bytes: &[u8], why: &str) {
    assert_eq!(typed(app), BEFORE, "输入框照原样");
    assert_eq!(
        std::fs::read(file).ok().as_deref(),
        Some(bytes),
        "草稿文件留着、没动"
    );
    let said = notice(app);
    assert!(said.contains(why), "提示说了为什么（{why}）：{said}");
    let name = file
        .file_name()
        .expect("有名字")
        .to_string_lossy()
        .into_owned();
    assert!(
        said.ends_with(&name),
        "提示的最后一行是草稿的文件名：{said}"
    );
    let dir = file
        .parent()
        .expect("有目录")
        .file_name()
        .expect("有名字")
        .to_string_lossy()
        .into_owned();
    assert!(
        said.contains(&format!("{dir}/\n")),
        "上一行是它所在的目录：{said}"
    );
    assert!(
        app.typing
            .notice
            .as_ref()
            .is_some_and(|n| n.until.is_none()),
        "提示留到下一次按键"
    );
}

#[test]
fn text_saved_in_another_encoding_is_left_in_the_draft_file_and_said_so() {
    // GBK 的「你好，世界。这是在编辑器里写的一大段」（报告 LM-13 的假编辑器写的那一句）。
    let gbk: &[u8] = b"\xc4\xe3\xba\xc3\xa3\xac\xca\xc0\xbd\xe7\xa1\xa3\xd5\xe2\xca\xc7\xd4\xda\xb1\xe0\xbc\xad\xc6\xf7\xc0\xef\xd0\xb4\xb5\xc4\xd2\xbb\xb4\xf3\xb6\xce\n";
    // 截断了的 UTF-8：「你好🎉」最后一个字少了两个字节。
    let cut = "你好🎉".as_bytes();
    let cut = &cut[..cut.len() - 2];
    // UTF-16（小端，带 BOM）的「你好😀」。
    let utf16: Vec<u8> = std::iter::once(0xfeff_u16)
        .chain("你好😀".encode_utf16())
        .flat_map(u16::to_le_bytes)
        .collect();
    // 开头、中间、结尾各混进一个不是 UTF-8 的字节。
    let mut mixed = Vec::new();
    mixed.extend_from_slice("编辑器里写的".as_bytes());
    mixed.push(0xff);
    mixed.extend_from_slice("😀".as_bytes());
    // 审计 v4 的例子：一大段中文中间夹着 GBK 的「我」（CE D2）。
    let mut audit = "在编辑器里写的一大段话，".as_bytes().to_vec();
    audit.extend_from_slice(&[0xce, 0xd2]);
    audit.extend_from_slice("后面还有好几行。\n".as_bytes());
    for (tag, bytes) in [
        ("audit", audit.as_slice()),
        ("gbk", gbk),
        ("cut", cut),
        ("utf16", utf16.as_slice()),
        ("mixed", mixed.as_slice()),
    ] {
        let mut app = fresh();
        let file = draft_file(tag, bytes);
        edited(&mut app, &file, Ok(ok()));
        kept(&app, &file, bytes, "UTF-8");
        drop(std::fs::remove_file(&file));
    }
}

#[test]
fn an_editor_that_fails_or_is_killed_leaves_the_draft_where_it_is() {
    let bytes = WRITTEN.as_bytes();
    // 非零退出（`:cq`、编辑器报错）：退出码 3。
    let mut app = fresh();
    let file = draft_file("exit", bytes);
    edited(&mut app, &file, Ok(ExitStatus::from_raw(3 << 8)));
    kept(&app, &file, bytes, "3");
    drop(std::fs::remove_file(&file));
    // 被 `kill -9`。
    let mut app = fresh();
    let file = draft_file("killed", bytes);
    edited(&mut app, &file, Ok(ExitStatus::from_raw(9)));
    kept(&app, &file, bytes, "9");
    drop(std::fs::remove_file(&file));
    // 起不来、等不到它。
    let mut app = fresh();
    let file = draft_file("unstarted", bytes);
    edited(
        &mut app,
        &file,
        Err(std::io::Error::other("couldn't wait for the editor")),
    );
    kept(&app, &file, bytes, "couldn't wait for the editor");
    drop(std::fs::remove_file(&file));
}

#[test]
fn a_draft_that_cannot_be_read_or_is_gone_leaves_the_input_as_it_was() {
    // 读不了：草稿那一处换成了一个目录。
    let mut app = fresh();
    let dir = draft_file("unread", b"").with_extension("dir");
    std::fs::create_dir_all(&dir).expect("建得了目录");
    edited(&mut app, &dir, Ok(ok()));
    assert_eq!(typed(&app), BEFORE, "输入框照原样");
    assert!(dir.is_dir(), "那一处没删");
    let name = dir
        .file_name()
        .expect("有名字")
        .to_string_lossy()
        .into_owned();
    assert!(notice(&app).ends_with(&name), "{}", notice(&app));
    drop(std::fs::remove_dir_all(&dir));
    // 编辑器把文件删了。
    let mut app = fresh();
    let file = draft_file("gone", WRITTEN.as_bytes());
    std::fs::remove_file(&file).expect("删得了");
    edited(&mut app, &file, Ok(ok()));
    assert_eq!(typed(&app), BEFORE, "输入框照原样");
    assert!(!notice(&app).is_empty(), "说了一句");
}

#[test]
fn a_normal_exit_takes_the_text_back_and_removes_the_draft() {
    // 改过的（末尾一个换行去掉）、带 BOM 的 UTF-8（BOM 去掉）、没改的、改成空的。
    let cases: [(&str, Vec<u8>, &str); 4] = [
        ("changed", format!("{WRITTEN}\n").into_bytes(), WRITTEN),
        ("bom", format!("\u{feff}{WRITTEN}\n").into_bytes(), WRITTEN),
        ("same", BEFORE.as_bytes().to_vec(), BEFORE),
        ("empty", Vec::new(), ""),
    ];
    for (tag, bytes, want) in cases {
        let mut app = fresh();
        let file = draft_file(tag, &bytes);
        edited(&mut app, &file, Ok(ok()));
        assert_eq!(typed(&app), want, "{tag}：取回来了");
        assert!(!file.exists(), "{tag}：草稿文件删了");
        assert!(notice(&app).is_empty(), "{tag}：不弹提示：{}", notice(&app));
    }
}
