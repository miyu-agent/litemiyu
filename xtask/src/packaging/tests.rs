use super::{FILES, NPM_MAIN, PLATFORMS, fill, hash_of, pkgver};
use crate::json::Value;

const HASH: &str = "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef";

#[test]
fn pkgver_has_no_dash_and_rc_sorts_before_the_release() {
    assert_eq!(pkgver("2026.11.0"), "2026.11.0");
    assert_eq!(pkgver("2026.11.0-rc.1"), "2026.11.0rc1");
}

#[test]
fn hash_is_found_by_exact_file_name() {
    let sums = format!(
        "{}  litemiyu-1.0.0-linux-x86_64.tar.gz.sig\n{}  litemiyu-1.0.0-linux-x86_64.tar.gz\n",
        "f".repeat(64),
        HASH.to_uppercase()
    );
    assert_eq!(
        hash_of(&sums, "litemiyu-1.0.0-linux-x86_64.tar.gz").unwrap(),
        HASH
    );
    assert_eq!(
        hash_of(&format!("{HASH} *a.tar.gz\n"), "a.tar.gz").unwrap(),
        HASH
    );
    assert!(hash_of(&sums, "litemiyu-2.0.0-linux-x86_64.tar.gz").is_err());
    assert!(hash_of("nothex  a.tar.gz\n", "a.tar.gz").is_err());
}

#[test]
fn unfilled_placeholders_are_reported_but_emails_are_not() {
    let filled = fill(
        "# Maintainer: someone <a@users.noreply.github.com>\npkgver=@PKGVER@\n",
        &[("PKGVER", "1.0.0".to_owned())],
    )
    .unwrap();
    assert!(filled.contains("pkgver=1.0.0"));
    assert!(fill("x=@VERSION@ y=@SHA256_LINUX_X86_64@", &[]).is_err());
}

/// 仓库里的模板照这几个占位填得满（模板多了占位、写错了名字，这里先红）。
#[test]
fn the_template_in_the_repo_fills_completely() {
    for (template, _) in FILES {
        let path = super::root().join("packaging").join(template);
        let text = std::fs::read_to_string(&path).unwrap();
        let values = [
            ("VERSION", "2026.11.0-rc.1".to_owned()),
            ("PKGVER", "2026.11.0rc1".to_owned()),
            ("LICENSE", "AGPL-3.0-only".to_owned()),
            ("SHA256_LINUX_X86_64", HASH.to_owned()),
            ("SHA256_LINUX_AARCH64", HASH.to_uppercase()),
            ("SHA256_MACOS_AARCH64", HASH.replace('0', "9")),
        ];
        let filled = fill(&text, &values).unwrap();
        assert!(filled.contains(HASH), "{template}");
        assert!(
            filled.contains("AGPL-3.0-only"),
            "{template}：许可证照 Cargo.toml 填"
        );
        assert!(
            filled.contains(&HASH.to_uppercase()),
            "{template}：aarch64 那一份"
        );
    }
}

/// 配方里三个平台的哈希各在各的下载地址后面一行。
#[test]
fn the_formula_pairs_each_archive_with_its_own_hash() {
    let text =
        std::fs::read_to_string(super::root().join("packaging/homebrew/litemiyu.rb.in")).unwrap();
    for platform in ["macos-aarch64", "linux-x86_64", "linux-aarch64"] {
        let url = format!("litemiyu-@VERSION@-{platform}.tar.gz\"");
        let at = text
            .find(&url)
            .unwrap_or_else(|| panic!("没有 {platform} 的地址"));
        let next = text[at..].lines().nth(1).unwrap();
        let key = format!("@SHA256_{}@", platform.replace('-', "_").to_uppercase());
        assert!(next.contains(&key), "{platform}：下一行是 {next}");
    }
}

/// 配方里单写着版本：不写的话 Homebrew 照文件名猜，`…-linux-x86_64.tar.gz` 会被猜成 86.64（演练时撞到过）。
#[test]
fn the_formula_states_its_version() {
    let text =
        std::fs::read_to_string(super::root().join("packaging/homebrew/litemiyu.rb.in")).unwrap();
    assert!(text.contains("\n  version \"@VERSION@\"\n"));
}

/// npm 主包的可选依赖正好是三个平台包，版本同主包；启动脚本认的平台和它们对得上。
#[test]
fn the_npm_main_package_depends_on_exactly_the_platform_packages() {
    let dir = super::root().join("packaging/npm");
    let values = [
        ("VERSION", "2026.11.0-rc.1".to_owned()),
        ("LICENSE", "AGPL-3.0-only".to_owned()),
    ];
    // 主包两个名字，除了名字别的一样。
    let named = |name: &str| -> Value {
        let mut values = values.to_vec();
        values.push(("NPM_MAIN_NAME", name.to_owned()));
        let text = fill(
            &std::fs::read_to_string(dir.join("litemiyu/package.json.in")).unwrap(),
            &values,
        )
        .unwrap();
        Value::parse(text.as_bytes()).unwrap()
    };
    let main = named("litemiyu");
    assert_eq!(main["name"], "litemiyu");
    let scoped = named("@miyu-agent/litemiyu");
    assert_eq!(scoped["name"], "@miyu-agent/litemiyu");
    let without_name = |value: &Value| -> Vec<(String, Value)> {
        let fields = value.as_object().unwrap();
        fields
            .iter()
            .filter(|(key, _)| key != "name")
            .cloned()
            .collect()
    };
    assert_eq!(
        without_name(&scoped),
        without_name(&main),
        "两个名字的主包除了名字一字不差"
    );
    assert_eq!(main["license"], "AGPL-3.0-only");
    assert_eq!(
        super::NPM_MAINS.map(|(name, _)| name),
        ["litemiyu", "@miyu-agent/litemiyu"]
    );
    let optional = main["optionalDependencies"].as_object().unwrap();
    let script = std::fs::read_to_string(dir.join("litemiyu/lib/platform.js")).unwrap();
    assert_eq!(optional.len(), PLATFORMS.len());
    for (platform, os, cpu) in PLATFORMS {
        let name = format!("@miyu-agent/litemiyu-{os}-{cpu}");
        let pinned = optional
            .iter()
            .find(|(key, _)| *key == name)
            .map(|(_, value)| value);
        assert_eq!(
            pinned,
            Some(&Value::String("2026.11.0-rc.1".to_owned())),
            "{name}"
        );
        assert!(
            script.contains(&format!("'{os} {cpu}': '{name}'")),
            "platform.js 里没有 {name}"
        );
        let mut values = values.to_vec();
        values.extend([
            ("NPM_OS", os.to_owned()),
            ("NPM_CPU", cpu.to_owned()),
            ("PLATFORM", platform.to_owned()),
        ]);
        let one = fill(
            &std::fs::read_to_string(dir.join("platform/package.json.in")).unwrap(),
            &values,
        )
        .unwrap();
        let one = Value::parse(one.as_bytes()).unwrap();
        assert_eq!(one["name"], name.as_str());
        assert_eq!(one["version"], "2026.11.0-rc.1");
        assert_eq!(one["os"][0], os);
        assert_eq!(one["cpu"][0], cpu);
        fill(
            &std::fs::read_to_string(dir.join("platform/README.md.in")).unwrap(),
            &values,
        )
        .unwrap();
    }
    for (file, _) in NPM_MAIN {
        assert!(dir.join("litemiyu").join(file).is_file(), "{file}");
        if file != "README.md" {
            assert!(
                main["files"].as_array().unwrap().iter().any(|f| f == file),
                "package.json 的 files 里没有 {file}"
            );
        }
    }
}

#[test]
fn the_command_line_takes_the_flags_in_any_order() {
    let args = |words: &[&str]| words.iter().map(|w| (*w).to_owned()).collect::<Vec<_>>();
    let asked = super::asked(&args(&[
        "v1",
        "--out",
        "o",
        "--sums",
        "s",
        "--archives",
        "a",
    ]))
    .unwrap();
    assert_eq!((asked.tag.as_str(), asked.sums.as_str()), ("v1", "s"));
    assert_eq!(asked.archives.unwrap().to_str(), Some("a"));
    assert_eq!(asked.out.unwrap().to_str(), Some("o"));
    assert!(super::asked(&args(&["v1"])).is_err(), "没有 --sums");
    assert!(super::asked(&args(&["v1", "--sums", "s", "--sums", "t"])).is_err());
    assert!(super::asked(&args(&["v1", "--sums", "s", "extra"])).is_err());
    assert!(super::asked(&args(&["--sums", "s"])).is_err());
}

/// WS-2：技能 `web` 不编进程序，随压缩包发。AUR 的 PKGBUILD、Homebrew 的配方把压缩包里的 `skills/web/` 三个文件装进
/// `share/litemiyu/skills/web/`，npm 主包的 `files` 里有它（`npm()` 从压缩包里拿）。
#[test]
fn every_package_template_carries_the_web_skill() {
    let read =
        |path: &str| std::fs::read_to_string(super::root().join("packaging").join(path)).unwrap();
    let pkgbuild = read("aur/litemiyu/PKGBUILD.in");
    assert!(
        pkgbuild.contains("for f in SKILL.md web-fetch.sh web-search.sh; do")
            && pkgbuild.contains(r#""${pkgdir}/usr/share/litemiyu/skills/web/${f}""#),
        "{pkgbuild}"
    );
    let names: Vec<&str> = crate::dist::SKILLS
        .iter()
        .map(|file| file.rsplit('/').next().unwrap())
        .collect();
    assert_eq!(names, ["SKILL.md", "web-fetch.sh", "web-search.sh"]);
    assert!(read("homebrew/litemiyu.rb.in").contains("\n    pkgshare.install \"skills\"\n"));
    let main = read("npm/litemiyu/package.json.in");
    assert!(main.contains("\n    \"share/litemiyu/skills\"\n"), "{main}");
}

/// WS-2b：程序照自己旁边的 `../share/litemiyu/skills` 认技能，`SKILL.md` 里的 `{dir}` 由各家换好：AUR 的路径固定，打包时换；
/// Homebrew、npm 的前缀不固定，装的时候换（配方的 `inreplace`、npm 主包的 `install.js`）。
#[test]
fn each_package_fills_in_the_skill_folder() {
    let read =
        |path: &str| std::fs::read_to_string(super::root().join("packaging").join(path)).unwrap();
    assert!(read("aur/litemiyu/PKGBUILD.in").contains(
        "sed -i 's|{dir}|/usr/share/litemiyu/skills/web|g' \"${pkgdir}/usr/share/litemiyu/skills/web/SKILL.md\""
    ));
    assert!(read("homebrew/litemiyu.rb.in").contains(
        "inreplace pkgshare/\"skills/web/SKILL.md\", \"{dir}\", (pkgshare/\"skills/web\").to_s"
    ));
    let install = read("npm/litemiyu/install.js");
    assert!(
        install.contains("'share', 'litemiyu', 'skills', 'web'")
            && install.contains("text.split('{dir}').join(skill)"),
        "{install}"
    );
}
