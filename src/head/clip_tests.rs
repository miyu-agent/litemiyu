//! 读剪贴板的测试：真的起脚本，读的是假的 `wl-paste`（见 `testkit::clipboard`）。
use super::*;
use crate::base::fsx;
use crate::base::opt::Back;
use crate::testkit::{IMAGE_MAX_MB, clipboard, peek, png};

const TEXT: u64 = 1 << 20;

/// 读到的写成一行一样，好比。
fn told(got: Vec<Clip>) -> Vec<String> {
    let one = |c| match c {
        Clip::Text(s) => format!("字 {s}"),
        Clip::File(s, kind) => format!("{} {s}", ["路径", "文件", "文件夹"][kind as usize]),
        Clip::Image(s) => format!("图 {s}"),
        Clip::Big(mb, side) => format!("太大 {mb} {side}"),
        Clip::Long => "太长".into(),
        Clip::Nothing => "没有".into(),
        Clip::Missing => "没装".into(),
        Clip::Late => "没等到".into(),
        Clip::Lost => "没存下".into(),
    };
    got.into_iter().map(one).collect()
}

/// 一个空的核心，里面有一个会话；和正在读的。
struct Rig {
    core: Core,
    here: SessionId,
    clip: Option<Reading>,
}

impl Rig {
    fn clip(&mut self, most: (u32, u64), said: String, how: u8) {
        start(&mut self.clip, &self.core, Some(self.here), most, "", said, how);
    }
}

fn core(data: &Path) -> Rig {
    let mut core = Core::at(data.to_path_buf(), String::new());
    let here = core.new_session(data.parent().unwrap()).unwrap();
    Rig { core, here, clip: None }
}

/// 名字是 `blob` 的那一份存在哪。
fn stored(data: &Path, blob: &str) -> PathBuf {
    data.join("blobs").join(&blob[..2]).join(blob)
}

fn wait(core: &mut Rig) -> (Vec<String>, u64) {
    for _ in 0..20_000 {
        if let Some((got, last)) = done(&mut core.clip) {
            assert!(core.clip.is_none() && !got.is_empty());
            return (told(got), last);
        }
        assert!(core.clip.is_some());
        std::thread::sleep(std::time::Duration::from_millis(1));
    }
    panic!("一直没有读完");
}

fn read(core: &mut Rig, ms: u32, text: u64) -> Vec<String> {
    core.clip((ms, text), String::new(), 0);
    wait(core).0
}

/// `blobs` 下面的文件，从小到大。临时文件直接放在它里面。
fn kept(data: &Path) -> Vec<String> {
    let mut all = Vec::new();
    for at in std::fs::read_dir(data.join("blobs")).into_iter().flatten().map(|e| e.unwrap().path()) {
        match std::fs::read_dir(&at) {
            Ok(sub) => all.extend(sub.map(|e| e.unwrap().file_name().into_string().unwrap())),
            Err(_) => all.push(format!("临时 {}", at.display())),
        }
    }
    all.sort();
    all
}

#[test]
fn each_kind_of_content_comes_in_its_own_way() {
    let _back = Back;
    let dir = fsx::test_dir("clip-kinds");
    let data = dir.join("数据");
    let mut core = core(&data);
    let shot = png(1920, 1080, 60_001);
    let work = dir.join("复制的 😀");
    std::fs::create_dir_all(&work).unwrap();
    std::fs::write(work.join("图 1.png"), png(3, 2, 900)).unwrap();
    std::fs::write(work.join("说明 一.md"), "字").unwrap();
    std::fs::write(work.join("it's 二.md"), "字").unwrap();
    let work = work.to_str().unwrap();
    let uri = |name: &str| format!("{work}/{name}").bytes().map(|b| if b.is_ascii_alphanumeric() || b"/._-".contains(&b) { (b as char).to_string() } else { format!("%{b:02X}") }).collect::<String>();

    // 一样都没有装；装了，剪贴板是空的。macOS 自己就带着。
    let mac = cfg!(target_os = "macos");
    std::fs::create_dir_all(data.join("bin")).unwrap();
    assert_eq!(read(&mut core, 5000, TEXT), [if mac { "没有" } else { "没装" }]);
    clipboard(&data, &[]);
    assert_eq!(read(&mut core, 5000, TEXT), ["没有"]);

    // 只有 `xsel` 的读得到字，剪贴板空着、里面不是字的是没有；还装着 `xclip` 的先用它。
    if !mac {
        let bin = data.join("bin");
        std::fs::rename(bin.join("wl-paste"), data.join("先放着")).unwrap();
        let tool = |name: &str, body: &str| {
            let at = bin.join(name);
            std::fs::write(&at, format!("#!/bin/sh\n{body}\n")).unwrap();
            assert!(std::process::Command::new("chmod").arg("755").arg(at).status().unwrap().success());
        };
        tool("xsel", &format!("[ \"$*\" = \"-b -o\" ] && cat '{}/字'", data.display()));
        std::fs::write(data.join("字"), "两行\n字😀").unwrap();
        assert_eq!(read(&mut core, 5000, TEXT), ["字 两行\n字😀"]);
        std::fs::write(data.join("字"), "").unwrap();
        assert_eq!(read(&mut core, 5000, TEXT), ["没有"]);
        tool("xclip", "case $4$5 in *TARGETS) echo UTF8_STRING;; *) printf 用的是它;; esac");
        assert_eq!(read(&mut core, 5000, TEXT), ["字 用的是它"]);
        ["xsel", "xclip"].iter().for_each(|name| std::fs::remove_file(bin.join(name)).unwrap());
        std::fs::rename(data.join("先放着"), bin.join("wl-paste")).unwrap();
    }

    // 截图：存着的那一份和原来逐字节相同，路径也是它；再贴一次还是这一份。断电留下空的那一份，再贴就换成好的。
    for torn in [false, false, true] {
        if torn {
            let blob = &kept(&data)[0];
            std::fs::write(stored(&data, blob), "").unwrap();
        }
        clipboard(&data, &[("text/html", b"<img>"), ("image/png", &shot), ("text/plain", "别的".as_bytes())]);
        let got = read(&mut core, 5000, TEXT);
        let blob = kept(&data);
        assert_eq!(blob.len(), 1, "{blob:?}");
        let at = stored(&data, &blob[0]);
        assert_eq!(std::fs::read(&at).unwrap(), shot);
        assert_eq!(got, [format!(r#"图 ,"path":"{}","blob":"{}","type":"image/png","width":1920,"height":1080,"size":60001}}"#, at.display(), blob[0])]);
    }

    // 从文件管理器复制的几个：图记着原来的路径，别的写成路径，有空白的加引号。后面跟着的字不看。macOS 只说得出头一个：后面几个另外看。
    let list = format!("# 复制的\r\nfile://{}\r\nfile://localhost{}\r\nfile://{}\r\nfile:///没有的.md\r\n", uri("图 1.png"), uri("说明 一.md"), uri("it's 二.md"));
    clipboard(&data, &[("text/plain", "别的".as_bytes()), ("text/uri-list", list.as_bytes())]);
    let mut got = read(&mut core, 5000, TEXT);
    assert!(got[0].starts_with(&format!(r#"图 ,"path":"{work}/图 1.png","blob":""#)) && got[0].ends_with(r#""width":3,"height":2,"size":900}"#), "{got:?}");
    if mac {
        assert_eq!(got.len(), 1);
        for one in list.split("\r\n").skip(2).filter(|l| !l.is_empty()) {
            clipboard(&data, &[("text/uri-list", one.replace("localhost", "").as_bytes())]);
            got.extend(read(&mut core, 5000, TEXT));
        }
    }
    assert_eq!(got[1..], [format!("文件 '{work}/说明 一.md'"), format!("文件 \"{work}/it's 二.md\""), "路径 /没有的.md".into()]);
    assert_eq!(kept(&data).len(), 2);

    // 复制的是网址：照字贴。
    let web = "https://a.example/长😀";
    clipboard(&data, &[("text/uri-list", web.as_bytes()), ("text/plain;charset=utf-8", web.as_bytes())]);
    assert_eq!(read(&mut core, 5000, TEXT), [format!("字 {web}")]);
    // 字：不去掉换行；不是 UTF-8 的那几个字节换掉；带着 NUL 的不是字。
    for (kind, bytes, want) in [("UTF8_STRING", "一行\r\n两行，结尾是😀\n".as_bytes(), "字 一行\r\n两行，结尾是😀\n"), ("STRING", b"a\xffb", "字 a\u{fffd}b"), ("text/plain", b"a\0b", "没有"), ("image/png", b"\0\0", "没有")] {
        clipboard(&data, &[(kind, bytes)]);
        assert_eq!(read(&mut core, 5000, TEXT), [want], "{kind}");
    }

    // 给图的程序中途没了，只送来一截；宽高写着 0。
    for bytes in [&shot[..30_000], &shot[..shot.len() - 1], &png(0, 5, 99), &png(5, 0, 99)] {
        clipboard(&data, &[("image/png", bytes), ("text/plain", "别的".as_bytes())]);
        assert_eq!(read(&mut core, 5000, TEXT), ["没有"], "{}", bytes.len());
    }
    assert_eq!(kept(&data).len(), 2, "没有留下半张图");

    // 刚好到上限的收，多一个字节就不收；字、图、图的边长各有各的。
    clipboard(&data, &[("text/plain", "十个字节😀".as_bytes())]);
    let most = "十个字节😀".len() as u64;
    assert_eq!([most, most - 1].map(|n| read(&mut core, 5000, n)), [["字 十个字节😀"], ["太长"]]);
    // 没完没了的：读到上限就停。
    let run = |name: &str, args: &[&str]| assert!(std::process::Command::new(name).args(args).status().unwrap().success());
    run("ln", &["-sf", "/dev/zero", data.join("clip/text/plain").to_str().unwrap()]);
    assert_eq!(read(&mut core, 5000, 10), ["太长"]);
    IMAGE_MAX_MB.set(1);
    for (w, h, len, ok) in [(2000, 1, 1 << 20, true), (2000, 1, (1 << 20) + 1, false), (2001, 1, 99, false), (1, 2001, 99, false)] {
        clipboard(&data, &[("image/png", &png(w, h, len))]);
        let got = read(&mut core, 5000, 10);
        assert!(if ok { got[0].starts_with("图 ") } else { got == ["太大 1 2000"] }, "{w}x{h} {len} {got:?}");
        // 再大的图，写进硬盘的也只多出一个字节。
        assert_eq!(std::fs::read_to_string(data.join("clip/cut")).unwrap(), format!("-c {}\n", (1 << 20) + 1));
    }
    // 几个里有一个太大的，别的照收。
    std::fs::write(format!("{work}/太大.png"), png(1, 2001, 99)).unwrap();
    clipboard(&data, &[("text/uri-list", format!("file://{}\nfile://{}\n", uri("太大.png"), uri("说明 一.md")).as_bytes())]);
    assert_eq!(read(&mut core, 5000, TEXT), ["太大 1 2000".to_owned(), format!("文件 '{work}/说明 一.md'")][..if mac { 1 } else { 2 }]);
    // 复制的是管道：打开它会一直等，只写路径。
    run("mkfifo", &[&format!("{work}/管道")]);
    clipboard(&data, &[("text/uri-list", format!("file://{}\n", uri("管道")).as_bytes())]);
    assert_eq!(read(&mut core, 5000, TEXT), [format!("文件 '{work}/管道'")]);
    assert_eq!(kept(&data).len(), 3, "没有留下临时文件");

    // 磁盘满了，图只写进去一截；`blobs` 建不成：图说没存下，字照样贴。
    let both = |core: &mut Rig| {
        clipboard(&data, &[("image/png", &shot)]);
        assert_eq!(read(core, 5000, TEXT), ["没存下"]);
        clipboard(&data, &[("text/plain", "一个字都不少😀".as_bytes())]);
        assert_eq!(read(core, 5000, TEXT), ["字 一个字都不少😀"]);
    };
    std::fs::write(data.join("full"), "").unwrap();
    both(&mut core);
    std::fs::remove_file(data.join("full")).unwrap();
    assert_eq!(kept(&data).len(), 3);
    std::fs::remove_dir_all(data.join("blobs")).unwrap();
    std::fs::write(data.join("blobs"), "占着").unwrap();
    both(&mut core);
    // 贴字不建 `blobs`；贴图的时候才建，只有自己进得去。
    std::fs::remove_file(data.join("blobs")).unwrap();
    assert_eq!(read(&mut core, 5000, TEXT), ["字 一个字都不少😀"]);
    assert!(!data.join("blobs").exists());
    clipboard(&data, &[("image/png", &shot)]);
    assert!(read(&mut core, 5000, TEXT)[0].starts_with("图 "));
    let mode = |at: &Path| String::from_utf8(std::process::Command::new("ls").arg("-ld").arg(at).output().unwrap().stdout).unwrap()[..10].to_owned();
    let [blob] = &kept(&data)[..] else { panic!("{:?}", kept(&data)) };
    assert_eq!([mode(&data.join("blobs")), mode(&stored(&data, blob))], ["drwx------", "-rw-------"]);
}

/// 剪贴板那边一直不回话：到时候就不等了。没到时候就不要了的、退出了的，当场结束。哪一种都不留下进程、临时文件。
#[test]
fn a_clipboard_that_never_answers_leaves_nothing_behind() {
    let dir = fsx::test_dir("clip-stuck");
    let data = dir.join("data");
    let mut core = core(&data);
    clipboard(&data, &[("text/plain", "读到了😀".as_bytes())]);
    let stuck = data.join("stuck");
    let hold = || std::fs::write(&stuck, "").unwrap();
    let asked = || std::fs::read_to_string(data.join("clip/asked")).unwrap_or_default().lines().count();
    let begun = |core: &mut Rig, n| {
        core.clip((60_000, TEXT), String::new(), 0);
        while asked() < n {
            std::thread::sleep(std::time::Duration::from_millis(1));
        }
    };
    hold();
    let from = std::time::Instant::now();
    assert_eq!(read(&mut core, 300, TEXT), ["没等到"]);
    assert!((300..5000).contains(&from.elapsed().as_millis()), "{:?}", from.elapsed());
    assert_eq!(kept(&data).len(), 0);
    let bin = data.join("bin").to_str().unwrap().to_owned();
    let left = || peek::running(&bin);
    let gone = || {
        for _ in 0..5000 {
            if left() == 0 {
                return;
            }
            std::thread::sleep(std::time::Duration::from_millis(1));
        }
        panic!("还有 {} 个进程", left());
    };
    // 不回话的那个程序还在等（`stuck` 还在）：是读的这一边把它结束的。
    gone();
    // 又按了一次：前一次的不要了，读到的是后一次的。
    let n = asked();
    begun(&mut core, n + 1);
    let first = core.clip.as_ref().unwrap().0.clone();
    core.clip((60_000, TEXT), String::new(), 0);
    assert!(lock(&first).sh.is_none(), "前一次的进程还在");
    drop(first);
    std::fs::remove_file(&stuck).unwrap();
    assert_eq!(wait(&mut core).0, ["字 读到了😀"]);
    // 读着的时候退出。
    hold();
    let n = asked();
    begun(&mut core, n + 1);
    let last = core.clip.as_ref().unwrap().0.clone();
    core.clip = None;
    assert!(lock(&last).sh.is_none());
    drop(last);
    std::fs::remove_file(&stuck).unwrap();
    // 图的临时文件已经建了的时候退出、又按一次、到时候：都删掉。
    std::fs::write(data.join("half"), "").unwrap();
    clipboard(&data, &[("image/png", &png(3, 2, 900))]);
    let open = |core: &mut Rig| {
        core.clip((60_000, TEXT), String::new(), 0);
        while kept(&data).is_empty() {
            std::thread::sleep(std::time::Duration::from_millis(1));
        }
        core.clip.as_ref().unwrap().0.clone()
    };
    let last = open(&mut core);
    core.clip = None;
    assert!(lock(&last).sh.is_none());
    assert_eq!(kept(&data).len(), 0);
    let last = open(&mut core);
    core.clip((300, TEXT), String::new(), 0);
    while Arc::strong_count(&last) > 1 {
        std::thread::sleep(std::time::Duration::from_millis(1));
    }
    assert_eq!(wait(&mut core).0, ["没等到"]);
    assert_eq!(kept(&data).len(), 0);
    std::fs::remove_file(data.join("half")).unwrap();
    hold();
    // 刚按下就退出，读的线程还没有走到起进程那一步：过一会儿也什么都没有。
    for n in 0..60 {
        core.clip((60_000, TEXT), String::new(), 0);
        let one = core.clip.as_ref().unwrap().0.clone();
        std::thread::sleep(std::time::Duration::from_micros(n * 50));
        core.clip = None;
        while Arc::strong_count(&one) > 1 {
            std::thread::sleep(std::time::Duration::from_millis(1));
        }
        assert!(lock(&one).sh.is_none());
        assert_eq!(kept(&data).len(), 0, "{n}");
    }
    gone();
}

/// 拖进来的一段字：每一样都是现成的才算，几种写法都认；管道、设备只要路径，不打开；名字里有控制字符的不算。
#[test]
fn a_dropped_text_is_files_only_if_all_of_it_is() {
    let dir = fsx::test_dir("clip-drop");
    let data = dir.join("data");
    let mut core = core(&data);
    let at = |name: &str| dir.join(name).to_str().unwrap().to_owned();
    for name in ["a.md", "说明 一.md", "it's 二]😀.md", " 头尾 ", "坏\n的.md", "没权限.md"] {
        std::fs::write(at(name), "字").unwrap();
    }
    std::fs::write(at("大.png"), crate::testkit::png(9000, 2, 900)).unwrap();
    let run = |what: &str, args: &[&str]| assert!(std::process::Command::new(what).args(args).status().unwrap().success());
    run("chmod", &["0", &at("没权限.md")]);
    run("ln", &["-s", &at("没有的"), &at("断链")]);
    run("mkfifo", &[&at("管道")]);
    let mut drop = |s: &str, how: u8| {
        core.clip((60_000, TEXT), s.into(), how);
        loop {
            if let Some((got, _)) = done(&mut core.clip) {
                break told(got);
            }
            std::thread::sleep(std::time::Duration::from_millis(1));
        }
    };
    let file = |name: &str| format!("文件 {}", quoted(&at(name)));
    let (a, b, c) = (at("a.md"), at("说明 一.md"), at("it's 二]😀.md"));
    let all = [file("a.md"), file("说明 一.md"), file("it's 二]😀.md")];
    for s in [
        format!("{a}\n{b}\n{c}"),
        format!("\r\n{a}\r\n\r\n  {b} \r{c}\n"),
        format!("'{a}' '{b}' \"{c}\" "),
        format!("{a} {} {}", b.replace(' ', "\\ "), c.replace(' ', "\\ ").replace('\'', "\\'")),
        format!("file://{a}\nfile://localhost{}\n{}", b.replace(' ', "%20").replace('说', "%E8%AF%B4"), format!("'{}'", c.replace('\'', "'\\''"))),
    ] {
        assert_eq!(drop(&s, NAME), all, "{s}");
    }
    assert_eq!(drop(&format!("{}\n{}\n/dev/null\n{}", at("管道"), dir.display(), at("没权限.md")), 0), [file("管道"), format!("文件夹 {}", dir.display()), "文件 /dev/null".into(), file("没权限.md")]);
    assert_eq!(drop(&at(" 头尾 "), 0), [file(" 头尾 ")]);
    assert_eq!(drop(&at("大.png"), NAME), ["太大 5 2000".into(), file("大.png")]);
    assert_eq!(drop(&at("大.png"), 0), ["太大 5 2000"]);
    assert_eq!(drop(&format!("{}\n{b}", at("大.png")), PATHS), [format!("字 {}", at("大.png")), format!("字 '{b}'")]);
    for s in [format!("{a}\n{}", at("没有的")), format!("{a} 和"), format!("'{a}"), at("断链"), at("坏\n的.md"), "a.md".to_string(), "/help".into(), "file://别处/a.md".into(), " \n".into(), "''".into()] {
        assert_eq!(drop(&s, NAME), Vec::<String>::new(), "{s}");
    }
}
