//! 门面（[`super::Remote`]）和设置扩展那一层 JSON（[`super::wire`]）的单元测试。
//!
//! 原来是 `lm2` 的端到端测试 `tests/pty/acp/ext*.rs` 的 24 条（2026-12-03 帮手五）：起 `litemiyu acp`、发 `_litemiyu/…` 请求、
//! 看回答。设置扩展只在 Android 的程序里编以后（帮手十一），桌面上起的程序不认这组方法，那 24 条在本机跑不了，就挪到这里：
//! 每条照原样的配置、假服务器、请求和断言，只是不经标准输入输出，直接调 [`wire::answer`]（拆参数、调门面、拼回答、错误码都在它
//! 里面），回答照 JSON-RPC 的样子拼成 `{"result": …}` 或 `{"error": {…}}` 再查。经标准输入输出的那一层（哪几个放到别的线程、
//! `$/cancel_request`、握手里的声明）只在 Android 上编，由手机应用那边换核心时在模拟器里的走查守着。
//!
//! 环境变量照端到端测试的 `Home::command`（`LITEMIYU_TEST_KEY=sk-test`、不取目录），给门面一张假的表，不改这个进程的环境。

mod add;
// 列模型拉到新列表以后补取目录、照别家借资料（CM-1，帮手一百四十七）。
mod borrowed;
mod cleared;
mod facts;
mod list;
mod models;
mod net;
mod old_agent_log;
// 编辑预设（帮手一百二十五）。
mod presets;
mod rename;
mod restore;
mod secrets;
mod settings;
mod skills;
// 随程序装的工具的开关（AD-107）。
mod tools;
// 被忽略的配置项（帮手一百一十四）。
mod ignored;
mod undo;
mod undo_reopen;
mod woke_turns;

use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use lm2_core::setup::Paths;
use lm2_core::turn::Cancel;
use lm2_testkit::{Piece, Reply, Server};

use super::Remote;
use super::wire::{self, Answer};
use crate::json::{Value, json};

/// 一个测试里假的密钥：不许出现在任何回答里。
const FAKE_KEY: &str = "sk-h5-假密钥-never-shown-7f3a";

/// 测试的环境（同端到端测试的 `Home::command`）：`fake` 那一家的 key 照 `LITEMIYU_TEST_KEY` 取；不去 models.dev 取目录。
const ENV: [(&str, &str); 2] = [
    ("LITEMIYU_TEST_KEY", "sk-test"),
    ("LITEMIYU_CATALOG_UPDATE", "false"),
];

/// 临时的数据目录（同端到端测试的 `Home`：`config/config.toml`、`config/secrets.toml`），用完删掉。
struct Home(PathBuf);

impl Home {
    fn new(name: &str) -> Home {
        let dir = crate::settings::test_root()
            .join(format!("litemiyu-remote-{}-{name}", std::process::id()));
        // 上一回同一个进程号留下的（测试崩在半路）先清掉；本来就没有的不管。
        std::fs::remove_dir_all(&dir).ok();
        std::fs::create_dir_all(dir.join("config")).expect("建得了目录");
        Home(dir)
    }

    fn paths(&self) -> Paths {
        Paths::under(&self.0)
    }

    fn file(&self, name: &str) -> PathBuf {
        self.0.join("config").join(name)
    }

    fn write_config(&self, text: &str) {
        std::fs::write(self.file("config.toml"), text).expect("写得进");
    }

    /// 写密钥文件（0600）。
    fn write_secrets(&self, text: &str) {
        use std::os::unix::fs::PermissionsExt;
        let file = self.file("secrets.toml");
        std::fs::write(&file, text).expect("写得进");
        std::fs::set_permissions(&file, std::fs::Permissions::from_mode(0o600))
            .expect("改得了权限");
    }

    /// 配置文件现在的字。
    fn config_text(&self) -> String {
        std::fs::read_to_string(self.file("config.toml")).unwrap_or_default()
    }

    /// 密钥文件现在的字。
    fn secrets_text(&self) -> String {
        std::fs::read_to_string(self.file("secrets.toml")).unwrap_or_default()
    }
}

impl Drop for Home {
    fn drop(&mut self) {
        if std::fs::remove_dir_all(&self.0).is_err() {}
    }
}

/// 一头「应用」：照 `home` 的数据、给定的环境调设置扩展，听到的每一个回答都记着（核对密钥不出现）。
struct Talk<'a> {
    home: &'a Home,
    env: Vec<(String, String)>,
    /// 程序起来时认的语言（命令行的字表照配置、`LANG` 认的那一种）。
    language: &'static str,
    heard: Vec<String>,
}

impl Talk<'_> {
    fn start(home: &Home) -> Talk<'_> {
        Talk::start_with(home, &[])
    }

    /// 同 [`Talk::start`]，另给几个环境变量（同名的压过 [`ENV`]）。
    fn start_with<'a>(home: &'a Home, env: &[(&str, &str)]) -> Talk<'a> {
        let mut all: Vec<(String, String)> = env
            .iter()
            .map(|(k, v)| ((*k).to_string(), (*v).to_string()))
            .collect();
        for (k, v) in ENV {
            if !all.iter().any(|(have, _)| have == k) {
                all.push((k.to_string(), v.to_string()));
            }
        }
        Talk {
            home,
            env: all,
            language: "en",
            heard: Vec::new(),
        }
    }

    /// 照这一刻的配置开门面（同 `litemiyu acp` 每个请求开一次）。交给门面的语言是程序起来时认的那一种（[`Talk::language`]，默认
    /// 英文，同手机应用没设 `LANG` 时）：配置里选了的照配置，由门面自己认。
    fn remote(&self) -> Remote {
        let env = self.env.clone();
        let lookup = move |name: &str| env.iter().find(|(k, _)| k == name).map(|(_, v)| v.clone());
        Remote::with_env(self.home.paths(), self.language, Arc::new(lookup)).expect("开得了门面")
    }

    /// 发一个请求（方法名带 `_litemiyu/`），交回 JSON-RPC 的样子：`{"result": …}` 或 `{"error": {code, message, data}}`。
    fn call(&mut self, method: &str, params: Value) -> Value {
        let answer = answered(&self.remote(), method, &params, &Cancel::new());
        self.heard.push(answer.to_string());
        answer
    }

    /// 发一个请求，要它成；交回 `result`。
    fn ok(&mut self, method: &str, params: Value) -> Value {
        let answer = self.call(method, params);
        assert!(answer.get("error").is_none(), "{method} 应当成：{answer}");
        answer["result"].clone()
    }

    /// 收尾：听到的回答里一个都没有密钥的值。
    fn finish(self) {
        assert!(
            self.heard.iter().all(|line| !line.contains(FAKE_KEY)),
            "密钥的值出现在了回答里"
        );
    }
}

/// 办 `method`（带 `_litemiyu/`），回答拼成 JSON-RPC 的样子。
fn answered(remote: &Remote, method: &str, params: &Value, cancel: &Cancel) -> Value {
    let name = method.strip_prefix(wire::PREFIX).expect("是设置扩展的方法");
    match wire::answer(remote, name, params, cancel) {
        Answer::Done(result) => json!({"result": result}),
        Answer::Failed {
            code,
            message,
            data,
        } => {
            let mut error = json!({"code": code, "message": message});
            if let Some(data) = data {
                error["data"] = data;
            }
            json!({"error": error})
        }
    }
}

/// 在另一条线程上办 `method`（联网的、要从这边叫停的），交回等它的那一头。
fn aside(
    remote: Remote,
    method: &'static str,
    params: Value,
    cancel: &Cancel,
) -> std::thread::JoinHandle<Value> {
    let cancel = cancel.clone();
    std::thread::Builder::new()
        .stack_size(512 * 1024)
        .spawn(move || answered(&remote, method, &params, &cancel))
        .expect("起得了线程")
}

/// 参数不对的回答：`-32602`，`data` 是 `{field, reason}`，有给人看的话。
fn refused(answer: &Value, field: &str, reason: &str) {
    assert_eq!(answer["error"]["code"], -32602, "{answer}");
    assert_eq!(answer["error"]["data"]["field"], field, "{answer}");
    assert_eq!(answer["error"]["data"]["reason"], reason, "{answer}");
    let message = answer["error"]["message"].as_str().unwrap_or_default();
    assert!(!message.trim().is_empty(), "有给人看的话：{answer}");
}

/// 两家：一家照环境变量取 key、写了两个模型；一家 key 在密钥文件里、显示名是中文加表情。手写的注释、别的键都在。
fn two_providers(base_url: &str) -> String {
    format!(
        "# 用户自己写的注释，要留着\n[ui]\nlanguage = \"zh\"\n\n\
         [providers.fake]\ndriver = \"openai-chat\"\nbase_url = \"{base_url}\"\nkey = {{ env = \"LITEMIYU_TEST_KEY\" }}\n\n\
         [providers.fake.models.\"m1\"]\n\n\
         [providers.fake.models.\"看图\"]\ninputs = [\"text\", \"image\"]\n\n\
         [providers.mine]\nname = \"我的中转站🚀\"\ndriver = \"anthropic\"\nbase_url = \"{base_url}\"\nkey = {{ secret = \"mine\" }}\n\n\
         [providers.mine.models.\"m2\"]\ninputs = [\"text\"]\n\n\
         [models]\nchat = \"fake/m1\"\n"
    )
}

/// 供应商列表里编号是 `id` 的那一家。
fn provider<'a>(listed: &'a Value, id: &str) -> &'a Value {
    listed["providers"]
        .as_array()
        .and_then(|all| all.iter().find(|p| p["id"] == id))
        .unwrap_or_else(|| panic!("有 {id} 这一家：{listed}"))
}

/// 一家的模型名，照先后。
fn model_ids(provider: &Value) -> Vec<String> {
    provider["models"]
        .as_array()
        .map(|all| {
            all.iter()
                .filter_map(|m| m["id"].as_str().map(str::to_string))
                .collect()
        })
        .unwrap_or_default()
}

/// 本机的假供应商（同端到端测试 `support.rs` 的 `served_listing`）：列模型的 GET 一律回 `models`，说话的请求照 `bodies` 一份份回。
fn served_listing(models: &str, bodies: Vec<String>) -> Server {
    let models = Reply::error(200, &[("Content-Type", "application/json")], models);
    let replies = bodies
        .into_iter()
        .map(|body| Reply::stream(vec![Piece::Bytes(body.into_bytes())]))
        .collect();
    Server::start_listing(replies, models)
}

/// 等 `server` 收到列模型的请求（最多五秒）。
fn wait_listing(server: &Server) {
    let until = std::time::Instant::now() + Duration::from_secs(5);
    while !server
        .received()
        .iter()
        .any(|r| r.path.ends_with("/models"))
    {
        assert!(std::time::Instant::now() < until, "五秒内去拉了列表");
        std::thread::sleep(Duration::from_millis(20));
    }
}

#[test]
fn every_reason_without_settings_page_words_has_a_sentence_in_both_languages() {
    for reason in [
        "bad_value",
        "unknown_key",
        "unknown_provider",
        "no_key",
        "cancelled",
        "need_key",
    ] {
        for language in ["zh", "en"] {
            let said = wire::said(language, reason, "name");
            assert!(
                !said.starts_with("acp.ext."),
                "{language} 有 {reason}：{said}"
            );
        }
    }
    assert_eq!(wire::said("zh", "bad_value", "chat"), "「chat」的值不对");
    assert_eq!(
        wire::said("fr", "cancelled", ""),
        "Cancelled",
        "别的语言照英文"
    );
}
