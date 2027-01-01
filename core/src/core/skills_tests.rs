use super::*;
use crate::base::fsx::test_dir;
use std::fs;

const SHIPPED: &str = "---\nname: make-one\ndescription: Write a new one.\n---\n\n放在 {skills}/ 里😀，不是 {skills} 别处。\n";

fn scratch(name: &str) -> PathBuf {
    test_dir(&format!("skills-{name}")).canonicalize().unwrap()
}

/// 只看列表的。
fn list(s: &Search) -> String {
    super::list(s, &mut String::new())
}

fn with(front: &str) -> String {
    format!("---\n{front}---\n\n# 正文\n")
}

/// 库里只有平台那一层能叫系统调用：怪的文件用命令建。
fn run(cmd: &str, args: &[&Path]) {
    let (cmd, first) = cmd.split_once(' ').unwrap_or((cmd, ""));
    assert!(std::process::Command::new(cmd).args(Some(first).filter(|f| !f.is_empty())).args(args).status().unwrap().success());
}

fn symlink(to: impl AsRef<Path>, at: PathBuf) {
    run("ln -s", &[to.as_ref(), &at]);
}

fn put_one(place: &Path, name: &str, raw: impl AsRef<[u8]>) {
    fs::create_dir_all(place.join(name)).unwrap();
    fs::write(place.join(name).join(FILE), raw).unwrap();
}

fn about(front: &str) -> Result<String, Bad> {
    head(&with(&format!("name: a\n{front}")), "a").map(|k| k.about)
}

/// 旧版的样本（`skills/head_tests.rs`），和几条它不收、这里认的。
#[test]
fn the_head_reads_as_in_the_old_version() {
    for (front, want) in [
        ("description: \"Say: hi, \\\"you\\\"\"\n", "Say: hi, \"you\""),
        ("description: >\n  First line\n  goes on.\n", "First line goes on."),
        ("description: |\n  First line.\n  Second\tline.\n", "First line. Second line."),
        ("description: Use this skill when: the user says \"PDF\" or a\\b\nlicense: MIT\n", "Use this skill when: the user says \"PDF\" or a\\b"),
        ("description: \"Say: hi\"\nlicense: MIT: or Apache\n", "Say: hi"),
        ("description: 'it''s 😀'\n", "it's 😀"),
        ("description: 普通 # 注释\n", "普通"),
        ("description: C# 和 F#\n", "C# 和 F#"),
        ("description: 第一行\n  接着写的😀\nlicense: x\n", "第一行 接着写的😀"),
        ("description: >-\n  第一行\n\n  第二行 # 不是注释\nmetadata:\n  description: 不是这个\n", "第一行 第二行 # 不是注释"),
        ("description: \"两行\n  引号\"\n", "两行 引号"),
        ("description:\n  写在下一行😀\n", "写在下一行😀"),
        ("description:不是它\ndescription: 是它\n", "是它"),
        ("description: \"\\u4e2d\\x41\\U0001F600\\n尾\" # 注释\n", "中A😀 尾"),
        // `prettier` 把长的排到下一行，引号在那里；JSON 的写法把表情分成两半。
        ("description:\n  \"说: \\\"好\\\" # 不是注释,\n  接着😀\"\nlicense: MIT\n", "说: \"好\" # 不是注释, 接着😀"),
        ("description: # 注释\n\n  'it''s 😀' # 注释\n", "it's 😀"),
        ("description:\n  >-\n  一\n  二😀\n", "一 二😀"),
        ("description: \"\\ud83d\\ude80 和 \\uD83D\\uDE00\"\n", "🚀 和 😀"),
    ] {
        assert_eq!(about(front).as_deref(), Ok(want), "{front}");
    }
    for front in ["", "description: \"  \"\n", "description: [unclosed\n", "description: &anchor Hi.\n", "description: \"没收尾\n", "description: \"\\ud800\"\n", "description: \"\\ud83d好\"\n", "description: \"\\ud83d\\n\"\n", "description: \"\\ud83d\\u0041\"\n", "description: \"\\ude80\\ud83d\"\n", "description:\n  [a]\n", "description:\nname: b\n", "description: \"\\u12\n", "description: # 只有注释\n"] {
        assert_eq!(about(front), Err(Bad::About), "{front}");
    }
    assert_eq!(about(&format!("description: {}😀{}\n", "字".repeat(1023), "字".repeat(9))).unwrap(), format!("{}😀", "字".repeat(1023)));
    let name = |dir: &str, text: &str| head(text, dir).map(|k| k.name);
    assert_eq!(name("b", "\u{feff}---\r\nname: a\r\ndescription: Hi.\r\n---\r\nbody\r\n"), Ok("a".into()));
    assert_eq!(name("pdf-main", &with("name: pdf\ndescription: Hi.\n")), Ok("pdf".into()));
    for front in ["description: Hi.\n", "name: PDF\ndescription: Hi.\n", "name: [a]\ndescription: Hi.\n", "name: 中文\ndescription: Hi.\n"] {
        assert_eq!(name("a", &with(front)), Ok("a".into()), "没有写、写错了的用文件夹的名字：{front}");
    }
    for bad in ["A B", "PDF", "-a", "a-", "a--b", "", "中文", &"a".repeat(65)] {
        assert_eq!(name(bad, &with(&format!("name: {bad}\ndescription: Hi.\n"))), Err(Bad::Name), "{bad}");
    }
    assert_eq!(name(&"a".repeat(64), &with("description: Hi.\n")), Ok("a".repeat(64)));
    for text in ["", "# 没有开头\n", "---\nname: a\n", "---", "\n---\nname: a\ndescription: x\n---\n", "--- \nname: 中文😀"] {
        assert_eq!(name("a", text), Err(Bad::Head), "{text}");
    }
    let hidden = |v: &str| head(&with(&format!("name: a\ndescription: A.\n{v}")), "a").unwrap().hidden;
    assert_eq!(["", "true", "True", "TRUE", "\"true\" # 注释", "yes", "False", "truee", "真😀"].map(|v| hidden(&format!("disable-model-invocation: {v}\n"))), [false, true, true, true, true, false, false, false, false]);
}

#[test]
fn fields_under_metadata_are_read_apart() {
    let front = "name: a\ndisplay_name: 顶格的\nmetadata: \n  display_name: Write a skill\n  display_name_zh: 写技能😀\n  display_name_ja: \"\"\n  \n  summary_zh: >\n    照包的样子\n    写\nother:\n  summary: 不是这里\n";
    let of = |key: &str| field(front, key, true);
    assert_eq!([of("display_name"), of("display_name_zh"), of("display_name_ja"), of("summary_zh")], [Some("Write a skill".into()), Some("写技能😀".into()), Some(String::new()), Some("照包的样子 写".into())]);
    assert_eq!((of("summary"), of("name"), field(front, "display_name", false)), (None, None, Some("顶格的".into())));
}

/// 截断在哪里都不崩，读出来的也不会比整份的多。
#[test]
fn a_head_cut_anywhere_is_harmless() {
    let text = "\u{feff}---\r\nname: \"a-b\"\ndescription: >-\n  中文\\u4e2d 😀 # x\n\n  'it''s'\nmetadata:\n  display_name: '甲''乙😀'\n---\n正文😀";
    for n in (0..=text.len()).filter(|&n| text.is_char_boundary(n)) {
        let _ = (head(&text[..n], "a"), field(&text[..n], "display_name", true), quoted(&text.chars().rev().take(n).collect::<String>()));
    }
    assert!(head(text, "a").is_ok());
}

/// 不是平常文件的都不等、不崩。
#[test]
fn odd_folders_are_skipped_or_said_to_be_unreadable() {
    let s = scratch("odd");
    put_one(&s, "ok", with("name: ok\ndescription: 好😀\n"));
    put_one(&s, ".hidden", with("name: hidden\ndescription: 不看\n"));
    put_one(&s, "latin", b"---\nname: latin\ndescription: \xe9t\xe9\n---\n");
    put_one(&s, "body", b"---\nname: body\ndescription: \xe4\xb8\xad\n---\n\xff\xfe");
    put_one(&s, "locked", with("name: locked\ndescription: 没有权限\n"));
    // 开头很长的、收尾在后面的：只读开头的一截；截在一个字中间的正文不要紧。
    put_one(&s, "long", with("name: long\ndescription: 长\n") + &"字".repeat(20_000));
    put_one(&s, "endless", format!("---\nname: endless\ndescription: 长\nx: {}\n---\n", "字".repeat(20_000)));
    fs::create_dir_all(s.join("empty")).unwrap();
    fs::create_dir_all(s.join("folder/SKILL.md")).unwrap();
    fs::write(s.join("file"), "不是文件夹").unwrap();
    fs::create_dir_all(s.join("pipe")).unwrap();
    run("mkfifo", &[&s.join("pipe/SKILL.md")]);
    fs::create_dir_all(s.join("zero")).unwrap();
    symlink("/dev/zero", s.join("zero/SKILL.md"));
    fs::create_dir_all(s.join("loop")).unwrap();
    symlink(s.join("loop/SKILL.md"), s.join("loop/SKILL.md"));
    // 断了的链接：放的时候是有的，说出来。
    symlink(s.join("没有的"), s.join("dangling"));
    symlink(s.join("circle"), s.join("circle"));
    symlink(s.join("file"), s.join("to-file"));
    symlink(s.join("empty"), s.join("to-empty"));
    let locked = s.join("locked/SKILL.md");
    run("chmod 0", &[&locked]);
    let all: Vec<_> = find(&[s.join("没有这一处"), s.clone()]).into_iter().map(|k| (k.name, k.bad)).collect();
    // 管理员什么都读得到。
    let locked = if fs::read(&locked).is_ok() { None } else { Some(Bad::Read) };
    let want = [("body", None), ("circle", Some(Bad::Read)), ("dangling", Some(Bad::Read)), ("endless", Some(Bad::Head)), ("folder", Some(Bad::Read)), ("latin", Some(Bad::Read)), ("locked", locked), ("long", None), ("loop", Some(Bad::Read)), ("ok", None), ("pipe", Some(Bad::Read)), ("zero", Some(Bad::Read))];
    assert_eq!(all, want.map(|(n, b)| (n.to_owned(), b)));
}

/// 列表的样子和旧版逐字一样；同名的前面的算数，链接写它指着的。
#[test]
fn the_list_is_sorted_escaped_and_the_first_of_a_name_wins() {
    let s = scratch("list");
    let (own, more) = (s.join("own"), s.join("more"));
    put_one(&own, "z-dir", with("name: demo\ndescription: '演示：带冒号: 的 <b> \"引号\"😀'\n"));
    put_one(&own, "multi", with("name: multi\ndescription: >-\n  第一行\n  第二行 # 不是注释\n"));
    put_one(&own, "broken", "没有开头\n");
    put_one(&own, "secret", with("name: secret\ndescription: 人点名才用\ndisable-model-invocation: true\n"));
    put_one(&more, "demo", with("name: demo\ndescription: 后面的\n"));
    put_one(&s, "真的 地方😀", with("name: linked\ndescription: 链接\n"));
    symlink(s.join("真的 地方😀"), more.join("linked"));
    let mut look = Search { places: vec![own.clone(), more.clone()], ..Search::default() };
    let at = s.display().to_string();
    let demo = format!("- demo: 演示：带冒号: 的 \\u003cb\\u003e \\u0022引号\\u0022😀 ({at}/own/z-dir/SKILL.md)\n");
    let rest = format!("- linked: 链接 ({at}/真的 地方😀/SKILL.md)\n- multi: 第一行 第二行 # 不是注释 ({at}/own/multi/SKILL.md)\n");
    assert_eq!(list(&look), format!("{OPEN}{demo}{rest}"));
    assert_eq!(find(&look.places).iter().filter(|k| k.bad == Some(Bad::Twice)).map(|k| k.path.clone()).collect::<Vec<_>>(), [more.join("demo/SKILL.md")]);
    // 写坏了的说一声；重名的另有一个可用，关掉的是人不要了，都不算。
    let mut odd = String::new();
    super::list(&look, &mut odd);
    look.muted = "broken\n".into();
    super::list(&look, &mut odd);
    assert_eq!(odd, "broken/");
    // 关掉的不让后面同名的顶上来。
    look.muted = "demo\nnone\n".into();
    assert_eq!(list(&look), format!("{OPEN}{rest}"));
    look.preset = "{\"features\":{\"skill-multi\":false}}".into();
    assert_eq!(list(&look), format!("{OPEN}{}", rest.split_once('\n').unwrap().0.to_owned() + "\n"));
    look.preset = "{\"unlisted\":false,\"features\":{\"skill-multi\":true,\"skill-demo\":true}}".into();
    assert_eq!(list(&look), format!("{OPEN}{}\n", rest.trim_end().split_once('\n').unwrap().1), "全局关掉的，预设打不开");
    look.preset = "{\"unlisted\":false}".into();
    assert_eq!(list(&look), NONE);
    look.preset = "{\"unlisted\":false,\"features\":{\"skills\":true}}".into();
    assert_eq!(list(&look), format!("{OPEN}{rest}"));
}

/// 自带的：头一次写进缓存目录，不等它写完；一样的不再写，关掉的、自己有同名的不写。
#[test]
fn the_shipped_one_is_written_once_and_only_when_it_is_used() {
    let s = scratch("shipped");
    let mut look = Search { places: vec![s.join("own 😀")], shipped: SHIPPED, cache: s.join("cache"), fresh: true, ..Search::default() };
    let file = s.join("cache/skills/make-one/SKILL.md");
    look.muted = "make-one\n".into();
    assert!(list(&look) == NONE && !s.join("cache").exists());
    look.muted.clear();
    let one = format!("{OPEN}- make-one: Write a new one. ({})\n", file.display());
    let stuck = disk::tests::stall();
    assert!(list(&look) == one && !file.exists(), "硬盘停着，话照样发");
    disk::tests::go_on(stuck);
    disk::wait();
    let own = s.join("own 😀").display().to_string();
    assert_eq!(fs::read_to_string(&file).unwrap(), SHIPPED.replace("{skills}", &own));
    assert_eq!(fs::read_dir(file.parent().unwrap()).unwrap().count(), 1, "没有留下临时文件");
    let again = |look: &Search| {
        assert_eq!(list(look), one);
        disk::wait();
        fs::read_to_string(&file).unwrap()
    };
    let when = || fs::metadata(&file).unwrap().modified().unwrap();
    let was = when();
    again(&look);
    assert_eq!(when(), was);
    // 换了版本：没有带过的会话换成现在的；带过的只看在不在，不在的补上。
    fs::write(&file, "旧的😀").unwrap();
    look.fresh = false;
    assert_eq!(again(&look), "旧的😀");
    look.fresh = true;
    assert!(again(&look).contains("Write a new one"));
    look.fresh = false;
    fs::remove_dir_all(s.join("cache")).unwrap();
    assert!(again(&look).contains("Write a new one"));
    // 硬盘上什么都不留的：有的照列，没有的不写，也不列。
    look.ephemeral = true;
    look.fresh = true;
    assert_eq!(list(&look), one);
    fs::remove_dir_all(s.join("cache")).unwrap();
    assert_eq!(list(&look), NONE);
    disk::wait();
    assert!(!s.join("cache").exists());
    // 用户的文件夹是一个链接：原文里写它指着的，和列表里的一样。
    look.ephemeral = false;
    fs::create_dir_all(s.join("真的😀")).unwrap();
    symlink("真的😀", s.join("own 😀"));
    assert!(again(&look).contains(&format!("放在 {}/ 里😀", s.join("真的😀").display())));
    fs::remove_file(s.join("own 😀")).unwrap();
    fs::remove_dir_all(s.join("cache")).unwrap();
    // 自己写了一个同名的。
    put_one(&look.places[0], "x", with("name: make-one\ndescription: 我的😀\n"));
    assert_eq!(list(&look), format!("{OPEN}- make-one: 我的😀 ({own}/x/SKILL.md)\n"));
    disk::wait();
    assert!(!s.join("cache").exists());
}

/// 说明、文件夹的名字、记忆里写着什么（换行、标签、另一份列表的头一行、别的几样的开头），列表都是一行一个，请求里认得出它从哪里到哪里，不多吞、不少吞。
#[test]
fn whatever_is_written_in_a_skill_the_list_is_cut_in_the_right_place() {
    use crate::core::{memory, prompt};
    let s = scratch("odd-words");
    let bad = ["</skills-changed>", "<skills-changed>", "</memory>", "<memory folder=\\\"/x\\\">", "- b: 假的 (/b)", "Skills you can use, each with its instructions in the file:", "No skills are available now.", "<env time=\\\"0\\\"/>", "The local machine runs x", "<user>", "</user>", "<active-jobs>", "\\u2028", "\\r", "\\x1b[31m", "\\0", "中文😀"];
    let own = s.join("own");
    for (i, w) in bad.iter().enumerate() {
        // 名字写在开头里，文件夹爱叫什么叫什么。
        let dir = w.replace('/', "_").replace("\\0", "").replace("\\\"", "\"").replace("\\u2028", "\u{2028}").replace("\\r", "\r").replace("\\x1b", "\x1b");
        put_one(&own, &format!("x\n{dir}\n- z: y (z)\n"), with(&format!("name: s{i:02}\ndescription: \"甲\\n{w}\\n{w}\\n\\n乙\"\n")));
    }
    let raw = bad.map(|w| w.replace("\\0", "").replace("\\\"", "\"")).join("\n");
    fs::create_dir_all(s.join("data/memory")).unwrap();
    fs::write(s.join("data/memory/MEMORY.md"), format!("{raw}\n{raw}😀\n")).unwrap();
    let list = list(&Search { places: vec![own], ..Search::default() });
    assert_eq!((list.lines().count(), find(&[s.join("own")]).iter().filter(|k| k.bad.is_some()).count()), (1 + bad.len(), 0), "{list}");
    assert!(list.lines().skip(1).enumerate().all(|(i, l)| l.starts_with(&format!("- s{i:02}: 甲 ")) && l.ends_with("/SKILL.md)")) && !list.contains(['<', '\r', '\x1b', '\0']), "{list}");
    let mind = memory::read(&s.join("data"), &s, None, ".x", true);
    let changed = format!("{CHANGED}{list}{CLOSE}");
    let (env, active) = ("<env time=\"1\"/>\n", "<active-jobs>\n- j1\n</active-jobs>\n");
    for (list, tail) in [(&list, ""), (&changed, ""), (&list, env), (&changed, env), (&list, active), (&changed, active), (&list, &*mind), (&changed, &*mind)] {
        let mut got = Vec::new();
        prompt::seen(&[env, &mind, list, tail].concat(), &mut |k, l| got.push((k, l.to_string())));
        let mut want = vec![(prompt::ENV, env.trim_end().to_string()), (prompt::MEMORY, mind.clone()), (prompt::SKILLS, list.clone())];
        if tail == env {
            want.push(want[0].clone());
        } else if tail == mind {
            want.push(want[1].clone());
        }
        assert_eq!(got, want);
    }
}

/// 列给人看的：名字、说明照界面的语言挑，没有的退到不带语言的、给模型看的；读不成的、重名的也在里面。只看，不往缓存目录里写。
#[test]
fn what_is_shown_is_in_the_language_of_the_screen() {
    let s = scratch("shown");
    let own = s.join("own");
    put_one(&own, "pdf", with("description: Read PDF.\nmetadata:\n  display_name: PDF forms\n  display_name_zh: 处理 PDF😀\n  summary_zh: '读取：填写😀'\n"));
    put_one(&own, "plain", with("description: 没有别的\nmetadata:\n  display_name_zh: ''\n  display_name_ja: 日本語\n  summary: Plain\n"));
    put_one(&own, "quiet", with("description: 点名才用\ndisable-model-invocation: true\n"));
    put_one(&own, "broken", "metadata:\n  display_name: 不读\n");
    put_one(&own, "z", with("name: pdf\ndescription: 后面的\n"));
    let shipped = "---\nname: make-one\ndescription: Write.\nmetadata:\n  display_name_zh: 写技能\n---\n";
    let mut c = Conf { skills: own.clone(), shipped, cache: s.join("cache"), muted: "plain\nnone\n".into(), ..Conf::at(&s) };
    let all = |c: &Conf, lang: &str| shown(c, lang).into_iter().map(|x| [&*x.skill.name, &x.title, &x.skill.about, if x.on { "开" } else { "关" }].join("|") + &x.skill.bad.map_or(String::new(), |b| format!("|{b:?}"))).collect::<Vec<_>>();
    assert_eq!(all(&c, "zh"), ["broken|broken||开|Head", "make-one|写技能|Write.|开", "pdf|处理 PDF😀|读取：填写😀|开", "pdf|pdf|后面的|开|Twice", "plain|plain|Plain|关", "quiet|quiet|点名才用|开"]);
    assert_eq!(all(&c, "en")[1..3], ["make-one|make-one|Write.|开", "pdf|PDF forms|Read PDF.|开"]);
    assert_eq!(all(&c, "ja")[4], "plain|日本語|Plain|关");
    let own_path = shown(&c, "zh").into_iter().map(|x| x.skill.path).collect::<Vec<_>>();
    assert_eq!((own_path[1].clone(), own_path[2].clone()), (PathBuf::new(), own.canonicalize().unwrap().join("pdf/SKILL.md")));
    disk::wait();
    assert!(!s.join("cache").exists());
    // 自己写了一个同名的，不列自带的；一个文件夹都没有的，只有自带的。
    put_one(&own, "mine", with("name: make-one\ndescription: 我的😀\n"));
    assert_eq!(all(&c, "zh")[1..3], ["make-one|make-one|我的😀|开", "pdf|处理 PDF😀|读取：填写😀|开"]);
    c.skills = s.join("没有");
    assert_eq!(all(&c, "zh"), ["make-one|写技能|Write.|开"]);
    c.shipped = "";
    assert!(shown(&c, "zh").is_empty());
}

#[test]
fn a_copy_loses_its_tags() {
    let one = format!("{OPEN}- a: 甲😀 (/a)\n");
    assert_eq!([bare(&one), bare(&format!("{CHANGED}{one}{CLOSE}")), bare(&format!("{CHANGED}{NONE}{CLOSE}"))], [&*one, &*one, NONE]);
}
