//! `paste.rs` 里贴图片、复制图片文件的测试（2026-12-03 帮手一百三十八从 `paste.rs` 挪出来：那个文件过了 500 行）。

use crate::compat::session::AttachSource;
use crate::compat::tool::picture;

use super::image_file;
use crate::app::App;
use crate::clipboard::Staging;
use crate::config::Config;
use crate::core::Core;
use crate::transcript::Kind;

/// 一张 `width` × `height` 的 PNG 的开头（量宽高只看它），后面垫 `pad` 个字节。
fn png(width: u32, height: u32, pad: usize) -> Vec<u8> {
    let mut bytes = b"\x89PNG\r\n\x1a\n\x00\x00\x00\x0dIHDR".to_vec();
    bytes.extend_from_slice(&width.to_be_bytes());
    bytes.extend_from_slice(&height.to_be_bytes());
    bytes.extend_from_slice(&[8, 6, 0, 0, 0, 0, 0, 0, 0]);
    bytes.resize(bytes.len() + pad, 0);
    bytes
}

fn scratch(name: &str) -> std::path::PathBuf {
    let dir = std::env::temp_dir().join(format!("litemiyu-{name}-{}", std::process::id()));
    std::fs::remove_dir_all(&dir).unwrap_or_default();
    dir
}

/// 一个不起引擎的界面，贴进来的图片暂存在 `staging`（不碰真实的缓存目录）。
fn app(staging: Staging) -> App {
    let mut app = App::new(Config::builtin().expect("出厂的配置读得懂"), Core::idle());
    app.typing.staging = Some(staging);
    app
}

/// 超了上限时的那一句（2026-12-08 项目主人定，PX-1）。
const OVER: &str = "图片超出限制。\n大小上限 5 MB，最长边上限 2000 像素，请裁剪或压缩后重试。";

fn notice(app: &App) -> Option<String> {
    app.typing.notice.as_ref().map(|n| n.text.clone())
}

#[test]
fn a_pasted_screenshot_becomes_a_block_and_is_sent_as_a_picture() {
    let cache = scratch("paste-shot");
    let mut app = app(Staging::on_disk(&cache));
    app.typing.input.editor.insert("看看这个报错");
    app.paste_image(crate::clipboard::Pasted::Bytes(png(800, 600, 32)));
    app.paste_image(crate::clipboard::Pasted::Bytes(png(640, 480, 32)));
    app.renumber_images();
    assert_eq!(
        app.typing.input.editor.text(),
        "看看这个报错[图片 1][图片 2]"
    );
    assert_eq!(notice(&app), None);
    let draft = app.typing.input.draft();
    let images = app.images(&draft);
    assert_eq!(images.len(), 2);
    for image in &images {
        assert!(image.keep, "剪贴板贴的：会话另拷一份留着");
        let AttachSource::File(path) = &image.source else {
            panic!("平常暂存在盘上，交路径");
        };
        assert!(path.starts_with(&cache) && path.is_file());
        assert_eq!(path.extension().and_then(|e| e.to_str()), Some("png"));
    }
    // 回车：正文里那句照输入框的样子写着图片块，输入框空了；下一张接着正文里的编号。
    let taken = app.typing.input.editor.take_draft();
    app.submit(taken);
    let said = &app.talk.transcript.entries[0];
    assert_eq!(said.kind, Kind::User);
    assert_eq!(said.text, "看看这个报错[图片 1][图片 2]");
    assert_eq!(said.pasted.iter().filter(|c| c.image).count(), 2);
    app.paste_image(crate::clipboard::Pasted::Bytes(png(10, 10, 0)));
    app.renumber_images();
    assert_eq!(
        app.typing.input.editor.text(),
        "[图片 3]",
        "整个会话一直往下排"
    );
    drop(app);
    assert!(
        !cache
            .join("tui")
            .join("pasted")
            .join(std::process::id().to_string())
            .exists()
    );
    std::fs::remove_dir_all(&cache).unwrap_or_default();
}

#[test]
fn rescue_mode_keeps_the_screenshot_in_memory() {
    let mut app = app(Staging::in_memory());
    app.paste_image(crate::clipboard::Pasted::Bytes(png(800, 600, 32)));
    app.renumber_images();
    assert_eq!(app.typing.input.editor.text(), "[图片 1]");
    let images = app.images(&app.typing.input.draft());
    let AttachSource::Held(bytes) = &images[0].source else {
        panic!("应急模式不落盘，交字节");
    };
    assert_eq!(&bytes[..], png(800, 600, 32));
}

/// 抽屉里正在写字时（2026-11-28）：截图收进写字的那一处、从 1 编号，输入框不动；交给引擎的样子同说一句话附的图。
#[test]
fn a_screenshot_pasted_while_answering_goes_into_the_drawer() {
    let mut app = app(Staging::in_memory());
    let asked = crate::json::json!({"call_id": "c1", "questions": [{"question": "哪里？"}]});
    let asked: crate::drawer::Asked = crate::json::from_value(asked).unwrap();
    app.talk
        .drawers
        .push(crate::drawer::Drawer::question(asked));
    let enter = crate::term::event::KeyEvent::new(
        crate::term::event::KeyCode::Enter,
        crate::term::event::KeyModifiers::NONE,
    );
    app.drawer_key(enter);
    app.paste_image(crate::clipboard::Pasted::Bytes(png(800, 600, 32)));
    app.renumber_images();
    let drawer = app.talk.drawers.current.as_ref().unwrap();
    assert_eq!(drawer.typed[0], "[图片 1]");
    assert!(app.typing.input.editor.is_empty(), "输入框不动");
    let images = app.attachments(drawer.typed[0].images());
    assert!(matches!(&images[0].source, AttachSource::Held(b) if b[..] == png(800, 600, 32)[..]));
}

#[test]
fn what_cannot_be_pasted_says_why() {
    let mut app = app(Staging::in_memory());
    app.paste_image(crate::clipboard::Pasted::Bytes(png(
        10,
        10,
        usize::try_from(picture::MAX_BYTES).unwrap(),
    )));
    // 2026-12-08 帮手一百五十九（PX-1）：超了字节、超了最长边的都说项目主人定的那一句（原来各说各的）。
    assert_eq!(notice(&app).as_deref(), Some(OVER));
    app.paste_image(crate::clipboard::Pasted::Bytes(png(
        picture::MAX_SIDE + 1,
        10,
        0,
    )));
    assert_eq!(notice(&app).as_deref(), Some(OVER));
    // 剪贴板说是图片、内容认不出（坏了的、别的格式）。
    app.paste_image(crate::clipboard::Pasted::Bytes(
        b"BM not a supported picture".to_vec(),
    ));
    assert_eq!(
        notice(&app).as_deref(),
        Some("剪贴板里既不是文字，也不是支持的图片（PNG、JPEG、GIF、WebP），无法粘贴")
    );
    assert!(app.typing.input.editor.is_empty(), "一块都没收");
}

#[test]
fn a_copied_file_is_a_picture_by_its_content_and_an_oversized_one_falls_back_to_its_path() {
    let dir = scratch("paste-files");
    std::fs::create_dir_all(&dir).unwrap();
    let file = |name: &str, bytes: &[u8]| {
        let path = dir.join(name);
        std::fs::write(&path, bytes).unwrap();
        path
    };
    let photo = file("晚霞.PNG", &png(800, 600, 16));
    let fake = file("fake.png", b"just text");
    let notes = file("notes.txt", &png(8, 6, 0));
    let wide = file("wide.png", &png(picture::MAX_SIDE + 1, 10, 0));
    assert_eq!(image_file(&photo), Some(true), "扩展名不分大小写");
    assert_eq!(image_file(&fake), None, "内容不是图片：照文件块");
    assert_eq!(image_file(&notes), None, "扩展名不像图片的不去读");
    assert_eq!(image_file(&wide), Some(false), "超了上限");
    assert_eq!(image_file(&dir), None);
    let mut app = app(Staging::in_memory());
    let text = format!(
        "{}\n{}\n{}",
        photo.display(),
        wide.display(),
        fake.display()
    );
    assert!(app.paste_files(&text));
    app.renumber_images();
    assert_eq!(
        app.typing.input.editor.text(),
        "[图片 1] [wide.png] [fake.png]"
    );
    assert_eq!(
        notice(&app).as_deref(),
        Some(
            "图片 wide.png 超出限制，改为只发送文件路径。\n大小上限 5 MB，最长边上限 2000 像素，可以裁剪或压缩后重新粘贴。"
        )
    );
    let draft = app.typing.input.draft();
    let images = app.images(&draft);
    assert_eq!(images.len(), 1);
    assert!(!images[0].keep, "本机原来的文件：不另拷，带原来的路径");
    assert_eq!(images[0].name, "晚霞.PNG");
    std::fs::remove_dir_all(&dir).unwrap_or_default();
}

/// 2026-12-08 帮手一百五十九（PX-1）：大图不再缩。最长边超过 2000 像素的截图（PNG、GIF 都一样）不收、说那一句，输入框不动、
/// 什么都不暂存；正好 2000 的收下，交给引擎的字节和剪贴板里的一样；复制的大图文件改成只发路径；回答提问时贴的同样拦。
#[test]
fn a_wide_screenshot_is_refused_with_both_limits_and_one_at_the_limit_is_taken_as_it_is() {
    let cache = scratch("paste-wide");
    let mut app = app(Staging::on_disk(&cache));
    app.typing.input.editor.insert("看看这张截图😀");
    app.paste_image(crate::clipboard::Pasted::Bytes(png(3840, 2160, 64)));
    assert_eq!(notice(&app).as_deref(), Some(OVER));
    assert_eq!(
        app.typing.input.editor.text(),
        "看看这张截图😀",
        "一块都没收"
    );
    let mine = cache
        .join("tui")
        .join("pasted")
        .join(std::process::id().to_string());
    assert!(!mine.exists(), "什么都没暂存");
    let mut gif = b"GIF89a".to_vec();
    gif.extend_from_slice(&2500u16.to_le_bytes());
    gif.extend_from_slice(&10u16.to_le_bytes());
    gif.extend_from_slice(&[0, 0, 0, 0x3B]);
    app.paste_image(crate::clipboard::Pasted::Bytes(gif.clone()));
    assert_eq!(notice(&app).as_deref(), Some(OVER));
    let edge = png(2000, 1125, 64);
    app.paste_image(crate::clipboard::Pasted::Bytes(edge.clone()));
    app.renumber_images();
    assert_eq!(app.typing.input.editor.text(), "看看这张截图😀[图片 1]");
    let images = app.images(&app.typing.input.draft());
    let AttachSource::File(path) = &images[0].source else {
        panic!("平常暂存在盘上，交路径");
    };
    assert_eq!(std::fs::read(path).unwrap(), edge, "交给引擎的是原样的字节");
    drop(app);
    let dir = scratch("paste-wide-gif");
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("动图😀.gif");
    std::fs::write(&path, &gif).unwrap();
    let mut app = self::app(Staging::in_memory());
    assert!(app.paste_files(&path.display().to_string()));
    assert_eq!(app.typing.input.editor.text(), "[动图😀.gif]");
    assert_eq!(
        notice(&app).as_deref(),
        Some(
            "图片 动图😀.gif 超出限制，改为只发送文件路径。\n大小上限 5 MB，最长边上限 2000 像素，可以裁剪或压缩后重新粘贴。"
        )
    );
    std::fs::remove_dir_all(&dir).unwrap_or_default();
    std::fs::remove_dir_all(&cache).unwrap_or_default();
}

/// 回答提问时贴的超了上限的截图（PX-1）：同样不收、说那一句，抽屉里写字的那一处不动。
#[test]
fn a_wide_screenshot_pasted_while_answering_is_refused_too() {
    let mut app = app(Staging::in_memory());
    let asked = crate::json::json!({"call_id": "c1", "questions": [{"question": "哪里？"}]});
    let asked: crate::drawer::Asked = crate::json::from_value(asked).unwrap();
    app.talk
        .drawers
        .push(crate::drawer::Drawer::question(asked));
    let enter = crate::term::event::KeyEvent::new(
        crate::term::event::KeyCode::Enter,
        crate::term::event::KeyModifiers::NONE,
    );
    app.drawer_key(enter);
    app.paste_image(crate::clipboard::Pasted::Bytes(png(10, 2001, 0)));
    assert_eq!(notice(&app).as_deref(), Some(OVER));
    let drawer = app.talk.drawers.current.as_ref().unwrap();
    assert_eq!(drawer.typed[0], "", "抽屉里一块都没收");
}

/// shell 集成里的 `Ctrl+V`（SP-1 走的同一段，`App::paste_shell`）：超了上限的什么都不插、交回那一句；不超的收成块，暂存的字节
/// 和剪贴板里的一样（PX-1）。
#[test]
fn the_shell_paste_refuses_a_wide_screenshot_with_the_same_words() {
    let cache = scratch("paste-shell-wide");
    let grabbed = |bytes: Vec<u8>| crate::clipboard::Grabbed {
        files: None,
        image: Some(crate::clipboard::Pasted::Bytes(bytes)),
        text: Ok(String::new()),
        pictured: true,
    };
    let mut app = app(Staging::in_memory());
    let got = app.paste_shell(
        grabbed(png(4000, 3000, 0)),
        Staging::for_shell(&cache, 4242),
        0,
    );
    assert_eq!(got.map(|d| d.text), Err(OVER.to_owned()));
    let small = png(800, 600, 16);
    let mut app = self::app(Staging::in_memory());
    let draft = app
        .paste_shell(grabbed(small.clone()), Staging::for_shell(&cache, 4243), 2)
        .expect("收得下");
    assert_eq!(draft.text, "[图片 3]", "接着这个 shell 里贴过的往下编号");
    let staged = draft.images();
    assert_eq!(
        std::fs::read(&staged[0]).unwrap(),
        small,
        "暂存的是原样的字节"
    );
    std::fs::remove_dir_all(&cache).unwrap_or_default();
}

#[test]
fn a_picture_spooled_to_a_file_is_staged_without_reading_it_whole_and_named_like_the_bytes() {
    // CF-2：剪贴板里的图直接写进暂存目录旁边的一个文件，收下时只读开头，改名成照内容起的名字（同读进内存的那一种）。
    let cache = scratch("paste-spool");
    let mut other = app(Staging::on_disk(&scratch("paste-spool-bytes")));
    let mut app = app(Staging::on_disk(&cache));
    let shot = png(800, 600, 32);
    let spool = app.staging().spool().expect("盘上的有");
    std::fs::write(&spool, &shot).unwrap();
    app.paste_image(crate::clipboard::Pasted::File(
        crate::clipboard::Spooled::new(spool.clone()),
    ));
    assert!(!spool.exists(), "写进去的那个文件改了名");
    other.paste_image(crate::clipboard::Pasted::Bytes(shot));
    let named = |app: &App| {
        app.typing
            .input
            .draft()
            .images()
            .first()
            .and_then(|p| p.file_name().map(|n| n.to_owned()))
    };
    assert!(named(&app).is_some(), "收成了一块");
    assert_eq!(named(&app), named(&other), "两种收法起的名字一样");
    std::fs::remove_dir_all(&cache).unwrap_or_default();
}

/// 暂存目录底下（`<缓存>/tui` 里）除了写进去的文件以外的东西：贴不成的一样都不该留。
fn left(cache: &std::path::Path) -> Vec<String> {
    let mut seen = Vec::new();
    let mut todo = vec![cache.to_path_buf()];
    while let Some(dir) = todo.pop() {
        for entry in std::fs::read_dir(&dir).into_iter().flatten().flatten() {
            let path = entry.path();
            if path.is_dir() {
                todo.push(path.clone());
            }
            seen.push(path.strip_prefix(cache).unwrap().display().to_string());
        }
    }
    seen.sort();
    seen
}

#[test]
fn a_spooled_paste_that_cannot_be_taken_leaves_nothing_behind() {
    // CF-2b：贴不成的（不是图、超了上限、读不出来、读到时已经不要了）写进去的那个文件删掉，暂存目录也不建。
    let cache = scratch("paste-spool-refused");
    let mut app = app(Staging::on_disk(&cache));
    let tui = app
        .staging()
        .spool()
        .unwrap()
        .parent()
        .unwrap()
        .to_path_buf();
    let only_tui = || left(&cache) == [tui.strip_prefix(&cache).unwrap().display().to_string()];
    let fresh = |app: &mut App, bytes: &[u8]| {
        let spool = app.staging().spool().unwrap();
        std::fs::write(&spool, bytes).unwrap();
        (
            spool.clone(),
            crate::clipboard::Pasted::File(crate::clipboard::Spooled::new(spool)),
        )
    };
    // 不是图。
    let (spool, pasted) = fresh(&mut app, b"BM not a supported picture");
    app.paste_image(pasted);
    assert!(!spool.exists(), "不是图的删掉");
    assert!(only_tui(), "不是图的不留东西：{:?}", left(&cache));
    // 超了上限（过了 5 MB）：只照文件的长度判断，不读进来。
    let mut gif = b"GIF89a".to_vec();
    gif.extend_from_slice(&[64, 0, 64, 0, 0, 0, 0]);
    let (spool, pasted) = fresh(&mut app, &gif);
    let file = std::fs::OpenOptions::new()
        .write(true)
        .open(&spool)
        .unwrap();
    file.set_len(6 << 20).unwrap();
    drop(file);
    app.paste_image(pasted);
    assert_eq!(notice(&app).as_deref(), Some(OVER));
    assert!(!spool.exists(), "超了的删掉");
    assert!(only_tui(), "超了的不暂存：{:?}", left(&cache));
    // 读不出来（文件已经没了）：照「不是图」说，不留东西。
    let (spool, pasted) = fresh(&mut app, b"");
    std::fs::remove_file(&spool).unwrap();
    app.paste_image(pasted);
    assert!(only_tui(), "读不出来的不留东西：{:?}", left(&cache));
    // 读到了，可是已经不要了（输入的地方换了、主循环不收了）：放下就删。
    let (spool, pasted) = fresh(&mut app, &png(64, 64, 32));
    drop(pasted);
    assert!(!spool.exists(), "放下的删掉");
    assert!(only_tui(), "放下的不留东西：{:?}", left(&cache));
    std::fs::remove_dir_all(&cache).unwrap_or_default();
}
