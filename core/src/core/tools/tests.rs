use super::shell::capture_for_test as cap;
use super::*;
use super::super::opt;
use crate::base::fsx::test_dir;
use crate::base::sys;
use crate::base::opt::Back;

fn ctx_run(name: &str, args: &str, cwd: &Path, vision: bool) -> Done {
    let prog = shell::Prog::find("", crate::testkit::ENV);
    let ctx = Ctx { cwd, vision, model: "m", effort: "default", dir: cwd, prog: &prog, hide: "", background: false, env: crate::testkit::ENV, own: None, machine: "" };
    match start(name, args.into(), &ctx) {
        Outcome::Done(d) => d,
        Outcome::Picture(p) => Done { ok: true, output: String::new(), image: Some(p.0) },
        Outcome::Running(_) => panic!("不该起命令"),
    }
}

/// 起一条命令，交回它（还在跑着）。
fn begin(command: &str, extra: &str, cwd: &Path, (named, hide): (&str, &str)) -> Box<shell::Shell> {
    let prog = shell::Prog::find(named, crate::testkit::ENV);
    let ctx = Ctx { cwd, vision: false, model: "m", effort: "", dir: cwd, prog: &prog, hide, background: true, env: crate::testkit::ENV, own: None, machine: "" };
    let mut args = Vec::from(&b"{\"description\":\"x\""[..]);
    args.extend_from_slice(extra.as_bytes());
    args.extend_from_slice(b",\"command\":");
    json::esc(command, &mut args);
    args.push(b'}');
    match start("shell", String::from_utf8(args).unwrap(), &ctx) {
        Outcome::Running(sh) => sh,
        Outcome::Done(d) => panic!("没起来：{}", d.output),
        Outcome::Picture(_) => unreachable!(),
    }
}

/// 跑完一条命令，交回给模型看的结果。
fn shell_run(command: &str, cwd: &Path, conf: (&str, &str)) -> String {
    let (mut sh, mut io) = (begin(command, "", cwd, conf), vec![0; 8192]);
    let status = loop {
        sh.read(&mut io, false, None, &mut |_| {});
        if let Some(status) = sh.exited() {
            break status;
        }
        std::thread::sleep(std::time::Duration::from_millis(2));
    };
    sh.read(&mut io, true, None, &mut |_| {});
    sh.end(shell::How::Exited(status));
    sh.finish().output
}

fn text(name: &str, args: &str, cwd: &Path) -> (bool, String) {
    let d = ctx_run(name, args, cwd, false);
    (d.ok, d.output)
}

/// 不能经 `/proc` 的系统上，命令里叫自己照真的路径；找不到的照旧。换过的那一句，shell 拿到的就是那条路径。
#[test]
fn commands_call_this_program_by_its_real_path() {
    let run = crate::core::prompt::word(crate::core::prompt::word::RUN);
    let as_it_was = sys::by_path(run, None);
    assert!(as_it_was == run || cfg!(target_os = "macos"));
    for own in ["/data/app/~~x==/a b-😀$HOME==/lib/arm64/lib甲.so", "/甲/`乙`\"\\", "/甲/it's", "'"] {
        let got = sys::by_path(run, Some(own));
        let first = got.split_once("; ").unwrap().0;
        let name = first["export ".len()..].split_once('=').unwrap().0;
        let out = std::process::Command::new("sh").args(["-c", &format!("{first}; printf %s \"${name}\"")]).output().unwrap();
        assert_eq!(String::from_utf8(out.stdout).unwrap(), own);
        assert_eq!(got.split_once("; ").unwrap().1, as_it_was.split_once("; ").unwrap().1);
        #[cfg(any(target_os = "android", target_os = "macos"))]
        assert_eq!(shell_run(&format!("printf %s \"${name}\""), Path::new("/"), ("", "")).trim_end(), std::env::current_exe().unwrap().to_str().unwrap());
    }
}

#[test]
fn short_output_is_whole_and_ends_with_a_newline() {
    assert_eq!(cap(&[]), "");
    assert_eq!(cap(&[b"a\r\nb"]), "a\nb\n");
    assert_eq!(cap(&["中文😀\n".as_bytes()]), "中文😀\n");
    // 一个字拆在两段里、解不开的字节
    let s = "结尾是表情😀".as_bytes();
    assert_eq!(cap(&[&s[..s.len() - 2], &s[s.len() - 2..]]), "结尾是表情😀\n");
    assert_eq!(cap(&[b"ok\xff\xfe!"]), "ok\u{FFFD}\u{FFFD}!\n");
    // 恰好到上限的不截
    let exact = "字".repeat(10_000);
    assert_eq!(cap(&[exact.as_bytes()]), format!("{exact}\n"));
}

#[test]
fn long_output_keeps_head_and_tail_by_characters() {
    // 每行一个数：1..=20000，再加一行，共 108896 个字。
    let all: String = (1..=20000).map(|i| format!("{i}\n")).collect::<String>() + "x\n";
    let total = all.chars().count();
    for step in [1usize, 7, 4096, 1 << 20] {
        if step == 1 && total > 50_000 {
            continue;
        }
        let chunks: Vec<&[u8]> = all.as_bytes().chunks(step).collect();
        let got = cap(&chunks);
        // 头 5000 个字截在行尾，尾 5000 个字从行首起。
        let head: String = all.chars().take(5000).collect();
        let head = &head[..=head.rfind('\n').unwrap()];
        let tail: String = all.chars().skip(total - 5000).collect();
        // 这份输出里尾巴恰好从行首起（前一个字是换行），照原样；不然要从第一个换行后面起。
        assert_eq!(all.chars().nth(total - 5001), Some('\n'));
        let tail = &tail[..];
        let omitted = total - head.chars().count() - tail.chars().count();
        assert_eq!(got, format!("{head}[... {omitted} characters omitted ...]\n{tail}(Showed the start and end of {total} characters.)\n"), "step={step}");
        assert!(got.ends_with("20000\nx\n(Showed the start and end of 108896 characters.)\n"));
    }
    // 尾巴不从行首起的：从它的第一个换行后面起。
    let all: String = (1..=20000).map(|i| format!("{i}\n")).collect();
    let got = cap(&[all.as_bytes()]);
    assert!(got.contains(" characters omitted ...]\n19168\n19169\n"), "{}", &got[4900..5100]);
    assert!(got.ends_with("19999\n20000\n(Showed the start and end of 108894 characters.)\n"));
    // 没有换行的多字节长输出：按字数截，不切在字中间。
    let wide = "宽😀".repeat(10_000);
    let got = cap(&wide.as_bytes().chunks(4093).collect::<Vec<_>>());
    let head: String = wide.chars().take(5000).collect();
    let tail: String = wide.chars().skip(15000).collect();
    assert_eq!(got, format!("{head}\n[... 10000 characters omitted ...]\n{tail}\n(Showed the start and end of 20000 characters.)\n"));
}

/// 全文的文件：分成多大的块来都一样，一块就过了上限的也一样，是一个字节不差的原文；上限是单数、全是数不出字的字节也没有裁过的。
#[test]
fn the_file_is_the_same_however_the_output_arrives() {
    let _back = Back;
    let dir = test_dir("tools-spill");
    let text = "宽😀尾\n".repeat(1500).into_bytes();
    let raw = [vec![0xA9u8; 4000], "字".repeat(1001).into_bytes(), vec![0; 3000]].concat();
    let mut n = 0;
    for most in [1000, 1001] {
        opt::OUTPUT_CHARS.set(most);
        for all in [&text, &raw] {
            let mut said = Vec::new();
            for step in [1, 7, 4096, 1 << 20] {
                let mut c = shell::Capture::new();
                for chunk in all.chunks(step) {
                    c.push(chunk, &mut Some((&dir, &mut n)));
                }
                crate::base::disk::wait();
                assert_eq!(c.kept().unwrap().size(), all.len() as u64);
                assert!(std::fs::read(dir.join(format!("jobs/j{n}.out"))).unwrap() == *all, "{most} {step}");
                said.push(c.body().replace(&format!("/j{n}.out"), ""));
            }
            assert!(said.iter().all(|s| *s == said[0] && s.contains(" Full output: /")), "{most}：{said:?}");
        }
    }
    assert_eq!(n, 16);
}

#[test]
fn the_last_characters_start_at_a_line_when_one_starts_early_enough() {
    // 一次一次换长度比：最后 `most` 个字；起点不在行首、第一个换行落在前一半里的，从那个换行后面起。
    let text = "一\n二二😀\n\n三三三三三三三三三三三三三三三三三\n四😀";
    let chars: Vec<char> = text.chars().collect();
    for from in 0..=chars.len() {
        let s: String = chars[..from].iter().collect();
        for most in 1..=chars.len() + 1 {
            let part: String = chars[from.saturating_sub(most)..from].iter().collect();
            let at_line = from <= most || chars[from - most - 1] == '\n';
            let want = match part.find('\n') {
                Some(nl) if !at_line && nl < part.len() / 2 => &part[nl + 1..],
                _ => &part,
            };
            assert_eq!(core::str::from_utf8(shell::last(s.as_bytes(), most)), Ok(want), "{s:?} {most}");
        }
    }
}

#[test]
fn output_that_is_all_continuation_bytes_is_capped_too() {
    // 一串 0x80–0xBF 的字节不是任何字的开头；照「开头的字节」数字数的话一个字也数不到，输出多大就存多大。
    // 一个字至多带三个后续字节，再多出来的各算一个字，所以存的和给模型看的都有上限。
    let chunk = [0xA9u8; 65536];
    let mut c = shell::Capture::new();
    for _ in 0..64 {
        c.push(&chunk, &mut None);
    }
    assert!(c.held() <= 4 * 3 * 5000 + chunk.len(), "{}", c.held());
    let got = c.body();
    assert!(got.len() <= 4 * 10_000 * 3 + 200, "{}", got.len());
    assert!(got.ends_with("(Showed the start and end of 1048576 characters.)\n"), "{}", &got[got.len() - 80..]);
    // 合法的字（四个字节的）数出来和原来一样。
    let wide = "😀".repeat(20_000);
    let got = cap(&wide.as_bytes().chunks(4093).collect::<Vec<_>>());
    assert!(got.contains("\n[... 10000 characters omitted ...]\n") && got.ends_with("(Showed the start and end of 20000 characters.)\n"));
}

#[test]
fn binary_lines_fold_into_one_line() {
    let mut data = b"text before\n".to_vec();
    data.extend_from_slice(b"\x00\x01ELF\x02\n");
    data.extend_from_slice(b"short gap\n");
    data.extend_from_slice(b"more\x00binary\n");
    let long_gap = "这一行文字足够长，超过六十四个字节，所以不会被并进二进制里去😀\n";
    data.extend_from_slice(long_gap.as_bytes());
    data.extend_from_slice(b"tail\x1b[0m colour is not binary\r\n");
    let got = cap(&[&data]);
    let n = 7 + 10 + 12;
    assert_eq!(got, format!("text before\n[... {n} bytes of binary data ...]\n{long_gap}tail\x1b[0m colour is not binary\n"));
    assert_eq!(cap(&[b"\x00\x00\x00"]), "[... 3 bytes of binary data ...]\n");
}

#[test]
fn argument_errors_use_the_original_sentences() {
    let d = test_dir("tools-args");
    assert_eq!(text("shell", "[1]", &d), (false, "The arguments for \"shell\" are not a JSON object.\n".into()));
    assert_eq!(text("view", "{\"path\":", &d), (false, "The arguments for \"view\" are not a JSON object.\n".into()));
    assert_eq!(text("edit", "{}", &d), (false, "There is no tool named \"edit\".\n".into()));
    assert_eq!(text("shell", "{\"command\":\"ls\"}", &d), (false, "Bad arguments: `description` is required.\n".into()));
    assert_eq!(text("shell", "", &d), (false, "Bad arguments: `command` is required.\n".into()));
    assert_eq!(text("shell", "{\"command\":[\"ls\"],\"description\":\"x\"}", &d), (false, "Bad arguments: `command` takes a string; got an array.\n".into()));
    assert_eq!(text("shell", "{\"command\":\"ls\",\"description\":null}", &d), (false, "Bad arguments: `description` takes a string; got `null`.\n".into()));
    assert_eq!(
        text("shell", "{\"command\":\"ls\",\"description\":\"x\",\"timeout\":\"abc\"}", &d),
        (false, "Bad arguments: `timeout` takes a non-negative integer; got the string `abc`.\n".into())
    );
    assert_eq!(
        text("shell", "{\"command\":\"ls\",\"description\":\"x\",\"run_in_background\":true}", &d),
        (false, "Running in the background is not available here.\n".into())
    );
    // 两个键里有一个是 true 就拒，不管谁排在后面。
    for (first, then) in [("run_in_background", "watch"), ("watch", "run_in_background")] {
        let args = format!("{{\"command\":\"echo 跑了😀\",\"description\":\"x\",\"{first}\":true,\"{then}\":false}}");
        assert_eq!(text("shell", &args, &d), (false, "Running in the background is not available here.\n".into()), "{args}");
    }
    assert_eq!(text("view", "{}", &d), (false, "Bad arguments: `path` is required.\n".into()));
}

/// 会话的目录没有了的新建一个空的，上面几层也没有了的一起；建不成的说为什么，放回来了就不再说。
#[test]
fn a_working_directory_that_is_gone_is_created_again() {
    let d = test_dir("tools-gone");
    assert_eq!(shell::gone(&d), None);
    for at in [d.join("项目😀"), d.join("上面/也 没有/了")] {
        assert_eq!(shell::gone(&at), Some(format!("Not run: the working directory {} no longer exists. It was deleted or moved, or its disk is not mounted. It has been created again, empty, and commands can run there now. Git commands there may act on a repository in a parent directory.\n", at.display())));
        assert_eq!((std::fs::read_dir(&at).unwrap().count(), shell::gone(&at)), (0, None));
    }
    let (file, link) = (d.join("文件"), d.join("链接"));
    std::fs::write(&file, "内容😀").unwrap();
    assert!(std::process::Command::new("ln").arg("-s").arg(d.join("盘/没有挂上")).arg(&link).status().unwrap().success());
    for (at, why) in [(file.clone(), "File exists"), (file.join("里面"), "Not a directory"), (link.clone(), "File exists")] {
        for _ in 0..2 {
            assert_eq!(shell::gone(&at), Some(format!("Not run: the working directory {} cannot be used or created again: {why}. It may have been deleted or moved, or its disk is not mounted. Commands can run once it is back.\n", at.display())));
        }
    }
    assert_eq!(std::fs::read_to_string(&file).unwrap(), "内容😀");
    std::fs::create_dir_all(d.join("盘/没有挂上")).unwrap();
    assert_eq!(shell::gone(&link), None);
}

#[test]
fn a_relative_screenshot_of_firefox_is_told() {
    let page = "https://example.com";
    for (command, want) in [
        ("firefox --headless --screenshot out.png @", true),
        ("firefox --headless --screenshot=shots/out.png @", true),
        ("firefox --headless --screenshot './图😀.png' @", true),
        ("/usr/lib/firefox/firefox --headless --screenshot @", true),
        ("firefox --headless @ --screenshot", true),
        ("cd /tmp && firefox-esr --screenshot out.png @", true),
        ("firefox --headless --screenshot \"$PWD/out.png\" @", false),
        ("firefox --headless --screenshot /tmp/out.png @", false),
        ("firefox --headless --screenshot=~/out.png @", false),
        ("chromium --headless --screenshot=out.png @", false),
        ("firefox --headless --screenshots out.png @", false),
        ("firefox --headless @", false),
    ] {
        assert_eq!(shell::lost(command.replace('@', page).as_bytes()), want, "{command}");
    }
    let d = test_dir("tools-shot");
    std::fs::write(d.join("firefox"), "#!/bin/sh\necho \"$2\"\n").unwrap();
    assert_eq!(shell_run("sh ./firefox --screenshot 图😀.png", &d, ("", "")), ["图😀.png\n", shell::LOST].concat());
    assert_eq!(shell_run("sh ./firefox --screenshot \"$PWD/图😀.png\"", &d, ("", "")), format!("{}/图😀.png\n", d.display()));
}

/// 只在内存里的文件照它在 `/proc` 里的路径看得到，看几次都从头起；看的时候不动写的那一头写到哪里。
#[test]
fn a_file_kept_in_memory_can_be_viewed() {
    use std::io::Write;
    let mut file = fsx::nameless(Path::new("")).unwrap();
    let path = fsx::in_proc(fsx::number(&file));
    let see = |more: &str| text("view", &format!("{{\"path\":\"{path}\"{more}}}"), Path::new("/"));
    assert_eq!(see(""), (true, "(It is empty.)\n".into()));
    file.write_all("第一行\n第二行😀\n".as_bytes()).unwrap();
    assert_eq!(see(""), (true, "1\t第一行\n2\t第二行😀\n".into()));
    for n in 3..=3000 {
        writeln!(file, "第{n}行").unwrap();
    }
    assert_eq!(see(",\"offset\":2999"), (true, "2999\t第2999行\n3000\t第3000行\n".into()));
    assert_eq!(see(",\"offset\":2,\"limit\":1"), (true, "2\t第二行😀\n(Lines 2-2 of 3000. Next: offset=3.)\n".into()));
}

#[test]
fn view_text_files() {
    let d = test_dir("tools-view");
    std::fs::write(d.join("a.txt"), "\u{feff}第一行\r\n第二行😀\n最后一行没有换行😀").unwrap();
    assert_eq!(text("view", "{\"path\":\"a.txt\"}", &d), (true, "1\t第一行\n2\t第二行😀\n3\t最后一行没有换行😀\n".into()));
    assert_eq!(text("view", "{\"file_path\":\"a.txt\",\"offset\":2,\"limit\":1}", &d), (true, "2\t第二行😀\n(Lines 2-2 of 3. Next: offset=3.)\n".into()));
    assert_eq!(text("view", "{\"path\":\"a.txt\",\"offset\":0,\"limit\":-3}", &d).1, "1\t第一行\n2\t第二行😀\n3\t最后一行没有换行😀\n");
    assert_eq!(text("view", "{\"path\":\"a.txt\",\"offset\":9}", &d), (true, "(offset 9 is past the file's 3 lines.)\n".into()));
    assert_eq!(text("view", "{\"path\":\"a.txt\",\"limit\":\"x\"}", &d), (false, "Bad arguments: `limit` takes an integer; got the string `x`.\n".into()));
    std::fs::write(d.join("empty"), "").unwrap();
    assert_eq!(text("view", "{\"path\":\"empty\"}", &d), (true, "(It is empty.)\n".into()));
    std::fs::write(d.join("bin"), b"ab\x00cd").unwrap();
    assert_eq!(text("view", "{\"path\":\"bin\"}", &d), (false, "\"bin\" is a binary file.\n".into()));
    // 2000 行一页
    let many: String = (1..=4500).map(|i| format!("行{i}\n")).collect();
    std::fs::write(d.join("many.txt"), &many).unwrap();
    let (_, got) = text("view", "{\"path\":\"many.txt\"}", &d);
    assert!(got.starts_with("1\t行1\n2\t行2\n"));
    assert!(got.ends_with("2000\t行2000\n(Lines 1-2000 of 4500. Next: offset=2001.)\n"), "{}", &got[got.len() - 80..]);
    let (_, got) = text("view", "{\"path\":\"many.txt\",\"offset\":4001}", &d);
    assert!(got.starts_with("4001\t行4001\n") && got.ends_with("4500\t行4500\n"));
    // 一行超过 2000 个字的截掉补省略号；一页超过 64 KiB 的提前停。
    let wide = format!("{}\n", "宽😀".repeat(1500));
    std::fs::write(d.join("wide.txt"), wide.repeat(40)).unwrap();
    let (_, got) = text("view", "{\"path\":\"wide.txt\"}", &d);
    let one = format!("1\t{}…\n", "宽😀".repeat(1000));
    assert!(got.starts_with(&one));
    let shown = got.lines().count() - 1;
    assert!(got.len() <= 64 * 1024 + 80 && shown < 40 && shown >= 9, "{shown}");
    assert!(got.ends_with(&format!("(Lines 1-{shown} of 40. Next: offset={}.)\n", shown + 1)));
}

#[test]
fn view_directories_missing_files_and_images() {
    let d = test_dir("tools-view2");
    std::fs::create_dir(d.join("子目录")).unwrap();
    std::fs::write(d.join("b.txt"), "x").unwrap();
    std::fs::write(d.join("notes.md"), "x").unwrap();
    assert_eq!(text("view", "{\"path\":\".\"}", &d), (true, "b.txt\nnotes.md\n子目录/\n".into()));
    assert_eq!(text("view", "{\"path\":\".\",\"limit\":1}", &d), (true, "b.txt\n(Entries 1-1 of 3. Next: offset=2.)\n".into()));
    assert_eq!(text("view", "{\"path\":\"子目录\"}", &d), (true, "(It is empty.)\n".into()));
    assert_eq!(text("view", "{\"path\":\".\",\"offset\":5}", &d), (true, "(offset 5 is past the directory's 3 entries.)\n".into()));
    assert_eq!(text("view", "{\"path\":\"note.md\"}", &d), (false, "There is no file or directory at \"note.md\".\nDid you mean \"notes.md\"?\n".into()));
    // 像的多：差得最少的在前，一样的照名字，至多三个。
    std::fs::create_dir(d.join("像")).unwrap();
    for f in ["图纸55😀", "图纸3😀", "图纸44😀", "图纸2😀", "图纸66😀", "别的😀"] {
        std::fs::write(d.join("像").join(f), "x").unwrap();
    }
    let near = ["图纸2😀", "图纸3😀", "图纸44😀"].map(|f| format!("Did you mean \"像/{f}\"?\n")).concat();
    assert_eq!(text("view", "{\"path\":\"像/图纸1😀\"}", &d), (false, format!("There is no file or directory at \"像/图纸1😀\".\n{near}")));
    assert_eq!(text("view", "{\"path\":\"子目录/x.y\"}", &d), (false, "There is no file or directory at \"子目录/x.y\".\n".into()));
    assert_eq!(text("view", "{\"path\":\"/dev/null\"}", &d), (false, "\"/dev/null\" is not a regular file or a directory.\n".into()));
    // 图片
    let mut png = b"\x89PNG\r\n\x1a\n\x00\x00\x00\rIHDR".to_vec();
    png.extend_from_slice(&[0, 0, 0, 3, 0, 0, 0, 2, 8, 2, 0, 0, 0]);
    std::fs::write(d.join("小图.png"), &png).unwrap();
    assert_eq!(text("view", "{\"path\":\"小图.png\"}", &d), (false, "This model cannot take this kind of file.\n".into()));
    let got = ctx_run("view", "{\"path\":\"小图.png\"}", &d, true);
    let im = got.image.unwrap();
    assert!(got.ok && got.output.is_empty());
    assert_eq!((im.mime, im.size, im.width, im.height), ("image/png", png.len() as u64, 3, 2));
    assert!(im.path.ends_with("/小图.png") && im.path.starts_with('/'));
    png[16..20].copy_from_slice(&3000u32.to_be_bytes());
    std::fs::write(d.join("wide.png"), &png).unwrap();
    assert_eq!(ctx_run("view", "{\"path\":\"wide.png\"}", &d, true).output, "\"wide.png\" is 3000×2 pixels, over the 2000-pixel image side limit.\n");
    let mut gif = b"GIF89a".to_vec();
    gif.extend_from_slice(&[10, 0, 20, 0, 0, 0]);
    std::fs::write(d.join("a.gif"), &gif).unwrap();
    let im = ctx_run("view", "{\"path\":\"a.gif\"}", &d, true).image.unwrap();
    assert_eq!((im.mime, im.width, im.height), ("image/gif", 10, 20));
    std::fs::write(d.join("a.webp"), b"RIFF\x1a\0\0\0WEBPVP8X\x0a\0\0\0\0\0\0\0\x0b\0\0\x15\0\0").unwrap();
    let im = ctx_run("view", "{\"path\":\"a.webp\"}", &d, true).image.unwrap();
    assert_eq!((im.mime, im.width, im.height), ("image/webp", 12, 22));
    let jpeg = [0xFF, 0xD8, 0xFF, 0xE0, 0, 4, 1, 2, 0xFF, 0xC0, 0, 11, 8, 0, 7, 0, 9, 3, 0, 0, 0];
    std::fs::write(d.join("a.jpg"), jpeg).unwrap();
    let im = ctx_run("view", "{\"path\":\"a.jpg\"}", &d, true).image.unwrap();
    assert_eq!((im.mime, im.width, im.height), ("image/jpeg", 9, 7));
    // 宽高前面有几大段别的内容的照片（相机的 EXIF、色彩配置）：一段段跳过去，不读中间的；段的开头跨在已读的头和
    // 没读的部分之间的、宽高在 1 MiB 以后的、文件在一段中间就没了的。
    for (pad, segs, found) in [(60_000usize, 6usize, true), (8183, 1, true), (8185, 1, true), (65_000, 17, false), (65_000, 3, true)] {
        let mut photo = vec![0xFF, 0xD8];
        for _ in 0..segs {
            photo.extend_from_slice(&[0xFF, 0xE1, (pad >> 8) as u8, pad as u8]);
            photo.resize(photo.len() + pad - 2, 0xAA);
        }
        photo.extend_from_slice(&[0xFF, 0xD0, 0xFF, 0xFF, 0xC2, 0, 11, 8, 3, 0xE8, 5, 0xDC, 3, 0, 0, 0]);
        std::fs::write(d.join("photo.jpg"), &photo).unwrap();
        let got = ctx_run("view", "{\"path\":\"photo.jpg\"}", &d, true);
        assert_eq!(got.image.map(|im| (im.width, im.height)), found.then_some((1500, 1000)), "{pad} {segs}");
        std::fs::write(d.join("photo.jpg"), &photo[..photo.len() - 12]).unwrap();
        assert_eq!(ctx_run("view", "{\"path\":\"photo.jpg\"}", &d, true).output, "\"photo.jpg\" is a binary file.\n");
    }
    // 故意用一个字节一段的填充写满的：不是一段读一次盘。
    let reads = || crate::base::peek::eaten().1;
    let mut photo = vec![0xFF; 1_000_000];
    photo[1] = 0xD8;
    photo.extend_from_slice(&[0xFF, 0xC0, 0, 11, 8, 3, 0xE8, 5, 0xDC, 3, 0, 0, 0]);
    std::fs::write(d.join("photo.jpg"), &photo).unwrap();
    let before = reads();
    let got = ctx_run("view", "{\"path\":\"photo.jpg\"}", &d, true);
    let took = reads() - before;
    assert_eq!(got.image.map(|im| (im.width, im.height)), Some((1500, 1000)));
    assert!(took < 1000, "读了 {took} 次");
    std::fs::remove_file(d.join("photo.jpg")).unwrap();
    // 文件多的目录：哪一页都是照名字排好的那一段。
    let many = d.join("many");
    std::fs::create_dir(&many).unwrap();
    for i in (0..50).rev() {
        std::fs::write(many.join(format!("f{:02}", i * 7 % 50)), "").unwrap();
    }
    assert_eq!(text("view", "{\"path\":\"many\",\"offset\":21,\"limit\":3}", &d), (true, "f20\nf21\nf22\n(Entries 21-23 of 50. Next: offset=24.)\n".into()));
    assert_eq!(text("view", "{\"path\":\"many\",\"offset\":49}", &d).1, "f48\nf49\n");
    assert_eq!(text("view", "{\"path\":\"many\",\"offset\":51}", &d).1, "(offset 51 is past the directory's 50 entries.)\n");
    std::fs::remove_dir_all(&many).unwrap();
    let big = d.join("big.png");
    let mut f = png.clone();
    f.resize(7 * 1024 * 1024 + 300 * 1024, 0);
    std::fs::write(&big, &f).unwrap();
    assert_eq!(ctx_run("view", "{\"path\":\"big.png\"}", &d, true).output, "\"big.png\" is 7.3 MiB, over the 5 MiB image limit.\n");
    std::fs::remove_file(big).unwrap();
}

#[test]
fn how_much_output_is_shown_can_be_set_and_a_running_command_keeps_what_it_started_with() {
    let _back = Back;
    let all: String = (1..=2000).map(|i| format!("{i}\n")).collect();
    let total = all.chars().count();
    assert_eq!(cap(&[all.as_bytes()]), all, "默认的上限放得下");
    for (most, half) in [(1000, 500), (1001, 500), (4000, 2000)] {
        opt::OUTPUT_CHARS.set(most);
        let got = cap(&all.as_bytes().chunks(333).collect::<Vec<_>>());
        let (head, rest) = got.split_once("[... ").unwrap();
        assert!(all.starts_with(head) && head.len() <= half && head.len() > half - 6, "{most}：{}", head.len());
        let (n, tail) = rest.split_once(" characters omitted ...]\n").unwrap();
        let tail = tail.strip_suffix(&format!("(Showed the start and end of {total} characters.)\n")).unwrap();
        assert!(all.ends_with(tail) && tail.len() <= half && tail.len() > half - 6, "{most}：{}", tail.len());
        assert_eq!(n.parse::<usize>().unwrap(), total - head.len() - tail.len());
        // 正好这么多的不截，多一个字就截。
        for (len, cut) in [(most as usize, false), (most as usize + 1, true)] {
            assert_eq!(cap(&["字".repeat(len).as_bytes()]).contains(" omitted "), cut, "{most} {len}");
        }
    }
    // 命令跑到一半，上限改大改小：已经截掉的回不来，这一条照旧截，不会把截过的当成完整的。
    for (from, to) in [(1000, 100_000), (100_000, 1000)] {
        opt::OUTPUT_CHARS.set(from);
        let want = cap(&[all.as_bytes()]);
        let mut c = shell::Capture::new();
        c.push(&all.as_bytes()[..5000], &mut None);
        opt::OUTPUT_CHARS.set(to);
        c.push(&all.as_bytes()[5000..], &mut None);
        assert_eq!(c.body(), want, "{from} → {to}");
    }
}

#[test]
fn the_latest_output_of_a_running_command_is_as_long_as_the_setting_says() {
    let _back = Back;
    let d = test_dir("tools-recent");
    let all: String = (1..=30_000).map(|i| format!("{i}😀\n")).collect();
    std::fs::write(d.join("all"), &all).unwrap();
    // 留给模型看的比这一截短的时候，头尾不连着：只给连着的那一段。
    for (kb, chars) in [(4, 30_000), (1, 30_000), (64, 100_000), (64, 1000)] {
        opt::RECENT_KB.set(kb);
        opt::OUTPUT_CHARS.set(chars);
        let mut sh = begin("cat all; sleep 30", "", &d, ("", ""));
        let mut io = vec![0; 8192];
        while sh.cap.bytes < all.len() as u64 {
            sh.read(&mut io, false, None, &mut |_| {});
            assert!(sh.exited().is_none());
        }
        let (mut buf, mut out) = (Vec::new(), String::new());
        assert!(sh.recent(&mut buf, &mut out), "前面还有");
        assert!(all.ends_with(&out), "{kb} kB、{chars} 个字：不是连着的一截");
        let most = kb as usize * 1024;
        assert!(out.len() <= most && (chars < 2000 || out.len() > most - 4), "{kb} kB、{chars} 个字：{}", out.len());
        sh.kill_group();
    }
}

#[test]
fn the_limits_of_view_can_be_set() {
    let _back = Back;
    let d = test_dir("tools-view-set");
    std::fs::write(d.join("a.txt"), "一二三四五六七八九十😀尾\n短\n".repeat(200)).unwrap();
    opt::VIEW_LINES.set(3);
    assert!(text("view", "{\"path\":\"a.txt\"}", &d).1.ends_with("3\t一二三四五六七八九十😀尾\n(Lines 1-3 of 400. Next: offset=4.)\n"));
    assert!(text("view", "{\"path\":\"a.txt\",\"limit\":50}", &d).1.ends_with("(Lines 1-3 of 400. Next: offset=4.)\n"), "模型要得再多也是这么多");
    opt::VIEW_LINE_CHARS.set(11);
    assert_eq!(text("view", "{\"path\":\"a.txt\",\"limit\":2}", &d).1, "1\t一二三四五六七八九十😀…\n2\t短\n(Lines 1-2 of 400. Next: offset=3.)\n");
    opt::VIEW_LINES.set(2000);
    opt::VIEW_KB.set(1);
    let got = text("view", "{\"path\":\"a.txt\"}", &d).1;
    let page = got.rfind("(Lines 1-").unwrap();
    assert!(page <= 1024 && page > 1024 - 60, "{page}");
    // 目录也是。
    std::fs::create_dir(d.join("many")).unwrap();
    for i in 0..200 {
        std::fs::write(d.join(format!("many/{i:03}-结尾是中文")), "").unwrap();
    }
    let got = text("view", "{\"path\":\"many\"}", &d).1;
    let page = got.rfind("(Entries 1-").unwrap();
    assert!(page <= 1024 && page > 1024 - 60, "{page}");
    // 图片的两个上限，说的数就是配置的数。
    let mut png = b"\x89PNG\r\n\x1a\n\x00\x00\x00\rIHDR\x00\x00\x01\x2d\x00\x00\x00\x02\x08\x02\x00\x00\x00".to_vec();
    let mut look = |mb: u32, side: u32, len: usize| {
        opt::IMAGE_MAX_MB.set(mb);
        opt::IMAGE_MAX_SIDE.set(side);
        png.resize(len, 0);
        std::fs::write(d.join("50%图.png"), &png).unwrap();
        let got = ctx_run("view", "{\"path\":\"50%图.png\"}", &d, true);
        if got.ok { "看得到".into() } else { got.output }
    };
    assert_eq!(look(5, 2000, 100), "看得到");
    assert_eq!(look(5, 300, 100), "\"50%图.png\" is 301×2 pixels, over the 300-pixel image side limit.\n");
    assert_eq!(look(5, 301, 100), "看得到");
    assert_eq!(look(1, 301, (1 << 20) + 1), "\"50%图.png\" is 1.0 MiB, over the 1 MiB image limit.\n");
    assert_eq!(look(2, 301, (1 << 20) + 1), "看得到");
}

#[test]
fn the_time_limits_can_be_set_and_the_default_never_passes_the_longest() {
    let _back = Back;
    let d = test_dir("tools-timeout");
    let limit = |extra: &str| {
        let mut sh = begin("true", extra, &d, ("", ""));
        sh.kill_group();
        sh.timeout_ms
    };
    assert_eq!((limit(""), limit(",\"timeout\":0"), limit(",\"timeout\":5"), limit(",\"timeout\":999999999")), (120_000, 120_000, 5, 600_000));
    opt::TIMEOUT_MS.set(3000);
    opt::TIMEOUT_MAX_MS.set(7000);
    assert_eq!((limit(""), limit(",\"timeout\":5"), limit(",\"timeout\":\"8000\"")), (3000, 5, 7000));
    opt::TIMEOUT_MS.set(9000);
    assert_eq!((limit(""), limit(",\"timeout\":8000")), (7000, 7000));
}

#[test]
fn the_shell_and_the_hidden_variables_can_be_set() {
    let d = test_dir("tools-shell-set");
    // 程序找得到：完整的路径，或者 PATH 里的名字。
    let named = |name: &str| shell::Prog::named(name, crate::testkit::ENV);
    let sh = d.join("我的 shell😀");
    assert!(std::process::Command::new("ln").args(["-s", "/bin/sh"]).arg(&sh).status().unwrap().success());
    let path = sh.to_str().unwrap();
    assert_eq!(named(path).as_deref(), Some(path));
    assert!(named("sh").is_some_and(|p| p.starts_with('/') && p.ends_with("/sh")));
    for no in ["", "/", "没有这个程序😀", "./sh", "~/sh", d.to_str().unwrap(), "/没有/sh"] {
        assert_eq!(named(no), None, "{no}");
    }
    assert_eq!(shell_run("echo \"$0\"", &d, (path, "")), format!("{path}\n"));
    // 开始以后被删掉了：回到自己找的那一个。
    assert_eq!(shell_run("echo \"$0\"", &d, ("/没有/sh", "")), format!("{}\n", shell::Prog::find("", crate::testkit::ENV).path));
    // 原来的六个词一直在，配置只往上加；不分大小写。`cargo test` 给的环境变量里有一堆 `CARGO_`。
    let vars = |hide: &str| -> Vec<String> { shell_run("env", &d, ("", hide)).lines().filter_map(|l| Some(l.split_once('=')?.0.to_owned())).collect::<std::collections::BTreeSet<_>>().into_iter().collect() };
    let (all, less) = (vars(""), vars("  manifest  HOME "));
    let hidden = |v: &String| ["KEY", "SECRET", "TOKEN", "PASSWORD", "PASSWD", "CREDENTIAL"].iter().any(|w| v.to_ascii_uppercase().contains(w));
    assert!(all.iter().any(|v| v == "PATH") && !all.iter().any(hidden));
    let gone = |v: &String| v.contains("MANIFEST") || v.contains("HOME");
    assert!(all.iter().any(gone), "{all:?}");
    assert_eq!(less, all.iter().filter(|v| !gone(v)).cloned().collect::<Vec<_>>());
    // 前面有等号的是配置里取密钥的那几个变量，名字要整个一样：别的带着这几个字的留下。
    // （不整个比：同一个进程里别的测试会临时设变量。）
    let named = vars(" =Home =ATH");
    let has = |all: &[String], name: &str| all.iter().any(|v| v == name);
    assert!(has(&all, "HOME") && !has(&named, "HOME") && has(&named, "PATH"), "{named:?}");
}

/// 本程序自己的环境变量都不给命令，名字里没有「密钥」的也一样；只是中间带着这个名字的是别人的。
#[test]
fn variables_of_this_program_are_kept_from_commands() {
    for (name, kept) in [("TESTHOST_HOME", true), ("testhost_url", true), ("TESTHOST_LINUX_SPEC", true), ("TESTHOST_LINUX_RUN", false), ("TESTHOST_BUNDLED_TOOLS", false), ("MY_API_KEY", true), ("HOME", false), ("MY_TESTHOST_DIR", false)] {
        assert_eq!(shell::withheld(name, shell::HIDDEN), kept, "{name}");
    }
    // 进 Linux 环境的命令只带两个工具目录。
    for (name, given) in [("TESTHOST_TOOL_PATH", true), ("TESTHOST_BUNDLED_TOOLS", true), ("TESTHOST_LINUX_RUN", false), ("TESTHOST_KEY", false), ("MY_API_KEY", false), ("HOME", false), ("TOOL_PATH", false)] {
        assert_eq!(shell::shared(name), given, "{name}");
    }
}
