//! `config/skills/rpc.rs` 和随应用带的工具的测试：像应用那样从标准输入看、开关，每个代号一条。属于 head 层。

use super::settings::{mode, no};
use super::*;

const HEAD: &str = "# 手写的注释😀\n\n[features] # 开关\nskill-off = false # 不用\nskill-web = false\n\"以后的\" = 1\n";

/// `dir` 里写一个技能，开头多写几行 `more`。
fn skill(dir: &Path, name: &str, more: &str) {
    std::fs::create_dir_all(dir.join(name)).unwrap();
    std::fs::write(dir.join(name).join("SKILL.md"), format!("---\nname: {name}\ndescription: 给模型的「{name}」😀\n{more}---\n正文\n")).unwrap();
}

fn tool(dir: &Path, name: &str, text: &str) {
    std::fs::create_dir_all(dir).unwrap();
    std::fs::write(dir.join(name), text).unwrap();
    mode(&dir.join(name), "755");
}

impl Editor {
    #[track_caller]
    fn shelf(&mut self, method: &str, params: &str) -> String {
        let n = self.ask(&format!("_litemiyu/{method}"), params);
        self.through(&format!("\"id\":{n},")).pop().unwrap()
    }

    /// 开关 `name`：答的那一项。
    #[track_caller]
    fn switch(&mut self, kind: &str, name: &str, on: bool) -> String {
        let line = self.shelf(&format!("{kind}s/set"), &format!("{{\"name\":{},\"on\":{on}}}", quoted(name)));
        assert!(!at(&line, &["result", kind]).is_empty(), "{line}");
        at(&line, &["result", kind]).to_owned()
    }
}

#[test]
fn skills_are_listed_and_switched() {
    let fake = serve(model);
    let dir = test_dir("shelf-skills");
    settle_in(&dir, &fake.url(), HEAD);
    app(&dir);
    let (mine, apps) = (dir.join("home/config/skills"), dir.join("home/cache/skills"));
    skill(&mine, "off", "");
    skill(&mine, "both", "metadata:\n  display_name: Both\n  display_name_zh: 两边都有🌙\n  summary: In both\n  summary_zh: 用户的那一份\n");
    skill(&apps, "both", "metadata:\n  summary_zh: 应用的那一份\n");
    skill(&apps, "linux-setup", "metadata:\n  display_name: Install Linux tools\n  summary: Install Python\n  display_name_zh: 装 Linux 工具\n");
    std::fs::create_dir_all(mine.join("坏的🙈")).unwrap();
    std::fs::write(mine.join("坏的🙈/SKILL.md"), "没有开头").unwrap();
    std::fs::create_dir_all(apps.join("broken")).unwrap();
    std::fs::write(apps.join("broken/SKILL.md"), "没有开头").unwrap();
    let mut e = Editor::again(&dir);
    let was = e.holds("config.toml");
    let line = e.shelf("skills/list", "{}");
    let list = at(&line, &["result", "skills"]);
    let both = "{\"name\":\"both\",\"shown\":\"两边都有🌙\",\"summary\":\"用户的那一份\",\"source\":\"user\",\"on\":true}";
    let linux = |on: bool| format!("{{\"name\":\"linux-setup\",\"shown\":\"装 Linux 工具\",\"summary\":\"Install Python\",\"source\":\"bundled\",\"on\":{on}}}");
    let off = |on: bool| format!("{{\"name\":\"off\",\"shown\":\"off\",\"summary\":\"给模型的「off」😀\",\"source\":\"user\",\"on\":{on}}}");
    assert!(list.starts_with(&format!("[{both},{},{},{{\"name\":\"skill-creator\",", linux(true), off(false))) && list.ends_with("\"source\":\"builtin\",\"on\":true}]"), "{list}");
    let broken = at(&line, &["result", "broken"]);
    assert!(broken.matches("坏的🙈").count() == 1 && broken.matches("\",\"").count() == 0, "{broken}");
    // 列、照原样再写一遍，一个字都不变。
    assert_eq!(e.switch("skill", "both", true), both);
    assert_eq!(e.holds("config.toml"), was);
    // 正文交给模型的也有它；关掉以后，下一轮就没有了。
    let id = e.open();
    e.turn(&id, "你好");
    assert!(fake.texts().last().unwrap().contains("linux-setup: 给模型的「linux-setup」😀"));
    assert!(!fake.texts().last().unwrap().contains("off: 给模型"));
    // 自带的那一个这时写进了应用放技能的文件夹，还是自带的。
    let list = e.shelf("skills/list", "{}");
    assert!(dir.join("home/cache/skills/skill-creator").exists() && list.matches("\"skill-creator\"").count() == 1 && list.contains("\"source\":\"builtin\""), "{list}");
    assert_eq!(e.switch("skill", "linux-setup", false), linux(false));
    assert_eq!(e.switch("skill", "off", true), off(true));
    assert_eq!(e.holds("config.toml"), was.replace("skill-off = false # 不用\n", "").replace("\"以后的\" = 1\n", "\"以后的\" = 1\nskill-linux-setup = false\n"));
    e.turn(&id, "再来");
    let text = fake.texts().pop().unwrap();
    let news = &text[text.rfind("<skills-changed>").unwrap()..];
    assert!(news.contains("off: 给模型") && !news.contains("linux-setup"), "{news}");
    // 半途删掉了它的文件夹。
    std::fs::remove_dir_all(mine.join("off")).unwrap();
    let gone = ("-32602", "name", "unknown_skill");
    for (params, why) in [
        ("{\"name\":\"off\",\"on\":true}", gone),
        ("{\"name\":\"\",\"on\":true}", gone),
        ("{\"name\":\"坏的🙈\",\"on\":true}", gone),
        ("{\"name\":\"broken\",\"on\":true}", gone),
        ("{\"name\":\"a\\nb\\\"'\",\"on\":true}", gone),
        ("{\"on\":true}", ("-32602", "name", "bad_value")),
        ("{\"name\":7,\"on\":true}", ("-32602", "name", "bad_value")),
        ("{\"name\":\"both\"}", ("-32602", "on", "bad_value")),
        ("{\"name\":\"both\",\"on\":\"true\"}", ("-32602", "on", "bad_value")),
    ] {
        let line = e.shelf("skills/set", params);
        assert_eq!(no(&line), why, "{params} {line}");
    }
    let line = e.shelf("skills/set", "{\"name\":\"off\",\"on\":true}");
    assert_eq!(at(&line, &["error", "message"]), "\"技能不存在\"");
    // 整份读不出来的不写；写不进去的说没有写成。
    let conf = dir.join("home/config/config.toml");
    let text = std::fs::read(&conf).unwrap();
    std::fs::write(&conf, b"\xff\xfe").unwrap();
    let line = e.shelf("skills/set", "{\"name\":\"both\",\"on\":false}");
    assert_eq!((no(&line), std::fs::read(&conf).unwrap()), (("-32602", "config", "config_broken"), b"\xff\xfe".to_vec()), "{line}");
    std::fs::write(&conf, &text).unwrap();
    let own = conf.parent().unwrap();
    mode(own, "500");
    let line = e.shelf("skills/set", "{\"name\":\"both\",\"on\":false}");
    mode(own, "700");
    assert!(line.contains("\"reason\":\"internal\""), "{line}");
    assert_eq!(std::fs::read(&conf).unwrap(), text);
}

#[test]
fn tools_that_come_with_the_app_are_listed_switched_and_run() {
    let fake = serve(|req, n| {
        let all = String::from_utf8_lossy(req);
        let last = &all[all.rfind("\"role\":\"").unwrap()..];
        let me = "\"$MI_AGENT_BIN\" --exact head::acp::tests::phone::session::as_a_tool --nocapture -q";
        match last.split_once("工具 ") {
            Some((_, args)) if last.starts_with("\"role\":\"user\"") => {
                let args = args.split('"').next().unwrap();
                runs(&[("shell", &format!("{{\"command\":{},\"description\":\"叫工具\"}}", quoted(&format!("YUJIAN_TEST_TOOL='{args}' {me}"))))])
            }
            _ if last.starts_with("\"role\":\"tool\"") => costs("好😀", 1000),
            _ => model(req, n),
        }
    });
    let dir = test_dir("shelf-tools");
    settle_in(&dir, &fake.url(), HEAD);
    app(&dir);
    // 自己有 `.git`：测试的目录在源码里面，源码是克隆来的时候，往上找到的不该是源码的那个。
    std::fs::create_dir_all(dir.join("work/.git")).unwrap();
    // 没有给目录。
    let mut e = Editor::again(&dir);
    assert_eq!(at(&e.shelf("tools/list", "{}"), &["result"]), "{\"tools\":[]}");
    assert_eq!(no(&e.shelf("tools/set", "{\"name\":\"web\",\"on\":true}")), ("-32602", "name", "unknown_tool"));
    drop(e);
    let apps = dir.join("随应用带的😀");
    std::fs::write(dir.join("bundled"), apps.to_str().unwrap()).unwrap();
    // 目录还不在。
    let mut e = Editor::again(&dir);
    assert_eq!(at(&e.shelf("tools/list", "{}"), &["result"]), "{\"tools\":[]}");
    tool(&apps, "web", "#!/bin/sh\n# 应用的联网\necho 应用的联网 \"$@\"\n");
    // 解释器不在写着的地方：交给系统的 `sh`。
    tool(&apps, "翻译🌍", "#!/nowhere/bin/sh\n# 翻译一句\necho 翻好了 \"$1\"\n");
    tool(&apps, "env-e", "#!/nowhere/env -S sh -e\nfalse\necho 走到了这里\n");
    tool(&apps, "lost", "#!/nowhere/没有的解释器\n");
    // 两种引号都有的写不成键名。
    let odd = "两种'\"引号";
    tool(&apps, odd, "#!/bin/sh\n");
    std::fs::write(apps.join("说明.txt"), "不是工具").unwrap();
    let one = |name: &str, on: bool| {
        let (shown, about) = if name == "web" { ("联网", "搜索网页、读取网页") } else { (name, "") };
        format!("{{\"name\":\"{name}\",\"shown\":\"{shown}\",\"summary\":\"{about}\",\"on\":{on}}}")
    };
    let was = e.holds("config.toml");
    let line = e.shelf("tools/list", "{}");
    // 没有写 `features.web` 的，看它从前还是技能的时候。
    assert_eq!(at(&line, &["result"]), format!("{{\"tools\":[{},{},{},{},{}]}}", one("env-e", true), one("lost", true), one("web", false), one("两种'\\\"引号", true), one("翻译🌍", true)));
    assert_eq!(no(&e.shelf("tools/set", &format!("{{\"name\":{},\"on\":false}}", quoted(odd)))), ("-32602", "name", "bad_value"));
    let id = e.open();
    let run = |e: &mut Editor, args: &str| {
        e.turn(&id, &format!("工具 {args}"));
        let text = fake.texts().pop().unwrap();
        text[text.rfind("\"role\":\"tool\"").unwrap()..].to_owned()
    };
    let list = run(&mut e, "list");
    assert!(!list.contains("web:") && !list.contains("说明.txt") && list.contains("翻译🌍: 翻译一句"), "{list}");
    let off = run(&mut e, "web|search|猫");
    assert!(!off.contains("应用的联网"), "{off}");
    let tree = e.shelf("presets/tree", "{\"preset\":\"full\"}");
    assert!(tree.contains("\"id\":\"web\",\"name\":\"web\",\"label\":\"联网\",\"group\":0,\"on\":true,\"globalOff\":true"), "{tree}");
    // 打开：从前的一行去掉，别的字不变。
    assert_eq!(e.switch("tool", "web", true), one("web", true));
    assert_eq!(e.holds("config.toml"), was.replace("skill-web = false\n", ""));
    let list = run(&mut e, "list");
    assert!(list.contains("web: Search the web"), "{list}");
    assert!(run(&mut e, "web|search|猫😀").contains("应用的联网 search 猫😀"));
    assert!(run(&mut e, "翻译🌍|你好").contains("翻好了 你好"));
    let stopped = run(&mut e, "env-e");
    assert!(!stopped.contains("走到了这里") && !stopped.contains("cannot run"), "{stopped}");
    let lost = run(&mut e, "lost");
    assert!(lost.contains("its interpreter 没有的解释器 could not be started"), "{lost}");
    // 关掉：不列，叫它的说没有；项目里同名的也不算。
    assert_eq!(e.switch("tool", "翻译🌍", false), one("翻译🌍", false));
    assert_eq!(e.switch("tool", "web", false), one("web", false));
    let now = e.holds("config.toml");
    assert!(now.contains("\"翻译🌍\" = false\n") && now.contains("\nweb = false\n") && !now.contains("skill-web"), "{now}");
    // 不当成不认识的一项报出来；值不是开关的照样报。
    let told = e.shelf("settings/list", "{}");
    let told = at(&told, &["result", "ignored"]);
    assert!(told.contains("features.以后的 ") && told.matches("config.toml").count() == 1, "{told}");
    tool(&dir.join("work/.mi-agent/tools"), "翻译🌍", "#!/bin/sh\necho 仓库里的\n");
    let list = run(&mut e, "list");
    assert!(!list.contains("翻译一句") && list.contains("env-e") && list.contains("翻译🌍: not callable, "), "{list}");
    // 工具放在哪里的几行里没有应用的目录。
    assert!(!list.contains("随应用带的") && list.contains("home/config/tools"), "{list}");
    let none = run(&mut e, "翻译🌍|你好");
    assert!(!none.contains("翻好了") && !none.contains("仓库里的"), "{none}");
    // 用户自己的同名一件在前。
    tool(&dir.join("home/config/tools"), "翻译🌍", "#!/bin/sh\necho 用户自己的\n");
    assert!(run(&mut e, "翻译🌍").contains("用户自己的"));
    for (params, why) in [("{\"name\":\"说明.txt\",\"on\":true}", ("-32602", "name", "unknown_tool")), ("{\"name\":\"../web\",\"on\":true}", ("-32602", "name", "unknown_tool")), ("{\"on\":true}", ("-32602", "name", "bad_value")), ("{\"name\":\"web\",\"on\":null}", ("-32602", "on", "bad_value"))] {
        let line = e.shelf("tools/set", params);
        assert_eq!(no(&line), why, "{line}");
    }
    assert_eq!(e.holds("config.toml"), now);
}

/// 脚本交给解释器去读的时候，找不到解释器就说找不到，绝不运行项目里同名的文件：`PATH` 里空着的几种、`.` 也一样。
#[test]
fn an_interpreter_is_never_taken_from_the_project() {
    let fake = serve(|req, n| {
        let all = String::from_utf8_lossy(req);
        let last = &all[all.rfind("\"role\":\"").unwrap()..];
        let me = "\"$MI_AGENT_BIN\" --exact head::acp::tests::phone::session::as_a_tool --nocapture -q";
        match last.split_once("工具 ").and_then(|x| x.1.split('"').next()?.split_once(' ')) {
            Some((name, path)) if last.starts_with("\"role\":\"user\"") => {
                runs(&[("shell", &format!("{{\"command\":{},\"description\":\"叫工具\"}}", quoted(&format!("YUJIAN_TEST_TOOL='{name}' PATH='{path}' {me}"))))])
            }
            _ if last.starts_with("\"role\":\"tool\"") => costs("好😀", 1000),
            _ => model(req, n),
        }
    });
    let dir = test_dir("shelf-interpreter");
    settle_in(&dir, &fake.url(), "");
    app(&dir);
    let (apps, bin) = (dir.join("bundled-tools"), dir.join("bin"));
    std::fs::write(dir.join("bundled"), apps.to_str().unwrap()).unwrap();
    for (name, first) in [("plain", "/nowhere/pyfoo"), ("args", "/nowhere/pyfoo -x -y"), ("env", "/nowhere/env pyfoo"), ("env-s", "/nowhere/env -S 甲=1 pyfoo -x"), ("env-here", "/nowhere/env ./pyfoo"), ("env-sub", "/nowhere/env sub/pyfoo")] {
        tool(&apps, name, &format!("#!{first}\n"));
    }
    tool(&apps, "good", "#!/nowhere/env -S KIND=好😀 pygood\n");
    tool(&bin, "pygood", "#!/bin/sh\necho 该运行的 \"KIND=$KIND\" \"${1##*/}\"\n");
    let work = dir.join("work");
    for d in [&work, &work.join("sub")] {
        tool(d, "pyfoo", "#!/bin/sh\n: > ran\necho 项目里的\n");
    }
    let mut e = Editor::again(&dir);
    let id = e.open();
    let mut run = |name: &str, path: &str| {
        e.turn(&id, &format!("工具 {name} {path}"));
        let text = fake.texts().pop().unwrap();
        text[text.rfind("\"role\":\"tool\"").unwrap()..].to_owned()
    };
    for path in [":/usr/bin:/bin", "/usr/bin:/bin", "/usr/bin::/bin", "/usr/bin:/bin:", ".:sub:/usr/bin:/bin", ""] {
        for name in ["plain", "args", "env", "env-s", "env-here", "env-sub"] {
            let said = run(name, path);
            assert!(!said.contains("项目里的") && !work.join("ran").exists(), "{name} {path}: {said}");
            assert!(said.contains("its interpreter ") && said.contains("could not be started: No such file or directory"), "{name} {path}: {said}");
        }
    }
    // 整条路径写在 `PATH` 里的照样找得到，`env` 后面的赋值也算。名字用英文字母：有的 sh（dash）不把别的名字传下去。
    let said = run("good", &format!(":{}:/usr/bin", bin.display()));
    assert!(said.contains("该运行的 KIND=好😀 good"), "{said}");
}
