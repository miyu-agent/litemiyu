//! 照旧程序 `basesystem/shell/env/tests.rs` 搬（`told` 没搬，它的那一条测试也没搬），断言没改。

use std::ffi::OsString;

use super::*;

/// 拼一份环境。
fn vars(pairs: &[(&str, &str)]) -> Vec<(OsString, OsString)> {
    pairs
        .iter()
        .map(|(name, value)| (OsString::from(name), OsString::from(value)))
        .collect()
}

/// 挑出来的名字，照先后。
fn names(passed: &[(OsString, OsString)]) -> Vec<String> {
    passed
        .iter()
        .map(|(name, _)| name.to_string_lossy().into_owned())
        .collect()
}

/// 另外设上的那几个，照 [`SET`] 的先后。
const OURS: [&str; 5] = [
    "GIT_TERMINAL_PROMPT",
    "PAGER",
    "GIT_PAGER",
    "NO_COLOR",
    "TERM",
];

/// `names` 后面接上 [`OURS`]。
fn then_ours(names: &[&str]) -> Vec<String> {
    names
        .iter()
        .chain(OURS.iter())
        .map(|name| (*name).to_owned())
        .collect()
}

#[test]
fn everything_passes_but_secrets_and_our_own() {
    let passed = passed(vars(&[
        ("PATH", "/usr/bin"),
        ("DEEPSEEK_API_KEY", "secret"),
        ("AWS_ACCESS_KEY_ID", "secret"),
        ("aws_secret_access_key", "secret"),
        ("GH_TOKEN", "secret"),
        ("PGPASSWORD", "secret"),
        ("SMB_PASSWD", "secret"),
        ("GOOGLE_APPLICATION_CREDENTIALS", "/home/a/key.json"),
        ("LITEMIYU_HOME", "/home/a/.litemiyu"),
        ("KUBECONFIG", "/home/a/.kube/config"),
        ("DISPLAY", ":0"),
        ("WAYLAND_DISPLAY", "wayland-1"),
        ("SSH_AUTH_SOCK", "/run/agent"),
        ("LC_ALL", "C.UTF-8"),
    ]));
    assert_eq!(
        names(&passed),
        then_ours(&[
            "PATH",
            "KUBECONFIG",
            "DISPLAY",
            "WAYLAND_DISPLAY",
            "SSH_AUTH_SOCK",
            "LC_ALL"
        ])
    );
}

#[test]
fn what_we_set_is_always_ours() {
    let passed = passed(vars(&[
        ("GIT_TERMINAL_PROMPT", "1"),
        ("PAGER", "less"),
        ("GIT_PAGER", "delta"),
        ("NO_COLOR", ""),
        ("TERM", "xterm-kitty"),
    ]));
    assert_eq!(
        passed,
        vars(&[
            ("GIT_TERMINAL_PROMPT", "0"),
            ("PAGER", "cat"),
            ("GIT_PAGER", "cat"),
            ("NO_COLOR", "1"),
            ("TERM", "dumb"),
        ])
    );
}

#[test]
fn a_secret_word_counts_anywhere_in_the_name() {
    assert_eq!(
        names(&passed(vars(&[
            ("MY_KEYRING", "x"),
            ("api_token_v2", "y"),
            ("XLC_ALL", "z")
        ]))),
        then_ours(&["XLC_ALL"])
    );
}

#[test]
fn names_that_are_not_text_still_pass() {
    use std::os::unix::ffi::OsStringExt;

    let odd = OsString::from_vec(vec![b'A', 0xff]);
    let passed = passed([(odd.clone(), OsString::from("v"))]);
    assert_eq!(passed[0].0, odd);
    assert_eq!(passed.len(), 1 + OURS.len());
}

/// 改 `Command` 的环境（[`apply`]）和 [`passed`] 挑出来的一样，`PATH` 不算改过。
#[test]
fn applying_gives_the_same_environment_without_touching_path() {
    let given = vars(&[
        ("PATH", "/usr/bin"),
        ("GH_TOKEN", "x"),
        ("LITEMIYU_HOME", "/h"),
        ("LANG", "C"),
    ]);
    let mut c = std::process::Command::new("sh");
    apply(&mut c, given.clone());
    let changed: Vec<(String, Option<String>)> = c
        .get_envs()
        .map(|(k, v)| {
            (
                k.to_string_lossy().into_owned(),
                v.map(|v| v.to_string_lossy().into_owned()),
            )
        })
        .collect();
    assert!(!changed.iter().any(|(k, _)| k == "PATH"), "{changed:?}");
    let mut after: Vec<(OsString, OsString)> = given
        .into_iter()
        .filter(|(k, _)| {
            !changed
                .iter()
                .any(|(c, v)| v.is_none() && OsString::from(c) == *k)
        })
        .filter(|(k, _)| !SET.iter().any(|(s, _)| k == s))
        .collect();
    after.extend(
        SET.iter()
            .map(|(k, v)| (OsString::from(k), OsString::from(v))),
    );
    assert_eq!(
        names(&after),
        names(&passed(vars(&[
            ("PATH", "/usr/bin"),
            ("GH_TOKEN", "x"),
            ("LITEMIYU_HOME", "/h"),
            ("LANG", "C")
        ])))
    );
}

/// 配置里引用到的环境变量（`key = { env = "DEEPSEEK_H84" }`，名字里没有 KEY 这类词，丙 2）：读过配置以后不传给命令；`PATH` 照传
/// （改了它标准库就不用 `posix_spawn`）。
#[test]
fn variables_the_config_refers_to_are_not_passed() {
    let root = std::path::PathBuf::from(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../target/lm2-test/env-referenced"
    ));
    let _ = std::fs::remove_dir_all(&root);
    let paths = crate::setup::Paths::under(&root);
    std::fs::create_dir_all(&paths.config).expect("建得了");
    std::fs::write(
        paths.config_file(),
        "[providers.ds]\nkey = { env = \"DEEPSEEK_H84\" }\n\
         [mcp.files]\ncommand = [\"x\"]\nenv = { TOKEN_NAME = { env = \"MCP_H84_值\" } }\n\
         [models.catalog]\nurl = { env = \"PATH\" }\n",
    )
    .expect("写得进");
    let given = vars(&[
        ("DEEPSEEK_H84", "sk-秘密"),
        ("MCP_H84_值", "t"),
        ("PATH", "/bin"),
        ("LANG", "C"),
    ]);
    assert_eq!(
        names(&passed(given.clone())),
        then_ours(&["DEEPSEEK_H84", "MCP_H84_值", "PATH", "LANG"])
    );
    crate::setup::config(&paths)
        .expect("读得懂")
        .expect("有配置");
    assert_eq!(names(&passed(given)), then_ours(&["PATH", "LANG"]));
    let _ = std::fs::remove_dir_all(root);
}

/// 另加 tools 目录的 `LITEMIYU_TOOL_PATH`（CT-27）照传，命令里再起的 LiteMiyu 照同一个值找工具；别的 `LITEMIYU_*` 照旧不传。
#[test]
fn the_tool_path_passes_and_the_rest_of_ours_does_not() {
    let passed = passed(vars(&[
        ("LITEMIYU_TOOL_PATH", "/opt/我的 工具:/srv/tools"),
        ("LITEMIYU_HOME", "/h"),
        ("LITEMIYU_TOOL_PATHS", "/x"),
        ("LITEMIYU_RESCUE_API_KEY", "secret"),
    ]));
    assert_eq!(names(&passed), then_ours(&["LITEMIYU_TOOL_PATH"]));
    assert_eq!(passed[0].1, OsString::from("/opt/我的 工具:/srv/tools"));
}
