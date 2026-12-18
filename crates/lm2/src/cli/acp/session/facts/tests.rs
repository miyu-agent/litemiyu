//! 目录取到以后开着的会话不等下一轮（2026-12-16 帮手一百五十八）：刚加了一家、模型目录还没取到时开的会话，原来取到以后打开换模型
//! 的面板也没有「思考程度」那一行（应用打开面板时先 `providers/refresh`、再对现在的模型 `set_config_option` 重取配置项，回的还是
//! 开会话时备的档位），新开的会话才有。目录是本机的假服务，模型的思考档位只在目录里有（配置里没写 `reasoning`、`effort`）。

use std::io::{Read, Write};
use std::net::TcpListener;
use std::path::{Path, PathBuf};
use std::sync::atomic::AtomicBool;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use lm2_core::setup::Paths;
use lm2_core::turn::{Cancel, Conn};
use lm2_ui::json::{self, Value};
use lm2_ui::remote::catalog::TRIES;

use super::super::super::rpc::Rpc;
use super::super::{Ctx, How, Job, Owner, State};
use super::Held;
use crate::cli::ask::steps::Human;
use crate::cli::words::Words;

const MODEL: &str = "fakevendor/m1";

/// 写到一块共用的内存里（拿 `Rpc` 发出去的看）。
#[derive(Clone, Default)]
struct Out(Arc<Mutex<Vec<u8>>>);

impl Write for Out {
    fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
        self.0.lock().expect("没中毒").extend_from_slice(buf);
        Ok(buf.len())
    }

    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

impl Out {
    /// 发出去的每一条（拿走）。
    fn sent(&self) -> Vec<Value> {
        let bytes = std::mem::take(&mut *self.0.lock().expect("没中毒"));
        let text = String::from_utf8(bytes).expect("是 UTF-8");
        text.lines()
            .map(|l| json::from_str::<Value>(l).expect("是 JSON"))
            .collect()
    }
}

/// 只回一份目录的假服务（照 models.dev 的形状）：`fakevendor` 的 `m1` 有三档思考。交回地址。
fn serve_catalog() -> String {
    let body = r#"{"fakevendor":{"id":"fakevendor","name":"假供应商🙂","api":"https://api.fakevendor.invalid/v1","npm":"@ai-sdk/openai-compatible","env":["FAKE_VENDOR_KEY"],"models":{"m1":{"id":"m1","name":"模型一","reasoning":true,"reasoning_options":[{"type":"effort","values":["low","high","max"]}],"tool_call":true,"modalities":{"input":["text"],"output":["text"]},"limit":{"context":128000,"output":8000}}}}}"#;
    let listener = TcpListener::bind("127.0.0.1:0").expect("绑得上本机回环");
    let port = listener.local_addr().expect("有地址").port();
    let serve = move || {
        for socket in listener.incoming() {
            let Ok(mut socket) = socket else {
                return;
            };
            let mut got = Vec::new();
            let mut chunk = [0u8; 4096];
            while !got.windows(4).any(|w| w == b"\r\n\r\n") {
                match socket.read(&mut chunk) {
                    Ok(0) | Err(_) => break,
                    Ok(n) => got.extend_from_slice(&chunk[..n]),
                }
            }
            let reply = format!(
                "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                body.len()
            );
            let _ = socket.write_all(reply.as_bytes());
        }
    };
    std::thread::Builder::new()
        .stack_size(64 * 1024)
        .spawn(serve)
        .expect("起得了线程");
    format!("http://127.0.0.1:{port}/api.json")
}

fn scratch(name: &str) -> PathBuf {
    let dir =
        std::env::temp_dir().join(format!("litemiyu-acp-facts-{name}-{}", std::process::id()));
    std::fs::remove_dir_all(&dir).ok();
    std::fs::create_dir_all(dir.join("config")).expect("建得了");
    dir
}

/// 配置：一家不在本机的 `fakevendor`（密钥在 `secrets.toml`），默认用它的 `m1`，配置里没写思考档位；目录照 `url` 取。
fn configure(root: &Path, url: &str) -> Paths {
    let config = format!(
        "[ui]\nlanguage = \"zh\"\n\n[providers.fakevendor]\ndriver = \"openai-chat\"\nbase_url = \"https://api.fakevendor.invalid/v1\"\n\
         key = {{ secret = \"fake\" }}\n\n[providers.fakevendor.models.\"m1\"]\ntools = true\n\n[models]\nchat = \"{MODEL}\"\n\n\
         [models.catalog]\nurl = \"{url}\"\n"
    );
    std::fs::write(root.join("config/config.toml"), config).expect("写得进");
    std::fs::write(
        root.join("config/secrets.toml"),
        "fake = \"placeholder-key\"\n",
    )
    .expect("写得进");
    Paths::under(root)
}

/// 开着的会话（同 `mod.rs` 开会话时备的）：这时缓存里还没有目录。
fn owner(root: &Path, paths: Paths, out: &Out) -> Owner {
    let Ok(model) = lm2_core::setup::model(&paths, Some(MODEL)) else {
        panic!("配置里有这个模型");
    };
    let conn = Conn::new(&paths, &model).expect("备得好");
    assert!(
        conn.levels.is_empty(),
        "开会话时还不知道思考档位：{:?}",
        conn.levels
    );
    let session = lm2_core::store::create(&paths.data, "s1", root, MODEL).expect("建得了");
    let ctx = Arc::new(Ctx {
        rpc: Rpc::writing_to(Box::new(out.clone())),
        words: Words::load("zh"),
        human: Human::load("zh"),
        notices: AtomicBool::new(true),
        compaction: AtomicBool::new(true),
        usage: lm2_ui::remote::usage::Words::load("zh").ok().map(Arc::new),
    });
    Owner {
        facts: Held::new(&paths, &model),
        id: "s1".into(),
        session,
        conn,
        cwd: root.to_path_buf(),
        paths,
        ctx,
        state: Arc::new(Mutex::new(State::default())),
        model: MODEL.into(),
        billed: None,
        notices: Vec::new(),
        paged: false,
        book: None,
        turn: None,
        reports: Arc::default(),
    }
}

/// 配置项里「思考程度」那一项的几档（没有这一项的是空的）。
fn efforts(options: &Value) -> Vec<String> {
    (options.as_array().into_iter().flatten())
        .filter(|o| o["id"].as_str() == Some("effort"))
        .flat_map(|o| o["options"].as_array().into_iter().flatten())
        .filter_map(|v| v["value"].as_str().map(str::to_owned))
        .collect()
}

/// 应用打开换模型的面板：`providers/refresh` 取到了目录（[`TRIES`] 的 `now`，同那个请求），再对现在的模型 `set_config_option`
/// 重取配置项：回的里有「思考程度」那一项。
#[test]
fn reasking_for_the_options_after_the_catalog_arrived_shows_the_effort() {
    let root = scratch("reask");
    let paths = configure(&root, &serve_catalog());
    let out = Out::default();
    let mut owner = owner(&root, paths.clone(), &out);
    assert_eq!(TRIES.now(&paths, &Cancel::new()), Some(true), "取到了目录");
    let request = Value::from(7u64);
    let job = Job::SetModel(request.clone(), MODEL.into());
    owner.before(&job);
    owner.set_model(&request, MODEL);
    let sent = out.sent();
    let answer = sent
        .iter()
        .find(|m| m["id"] == request)
        .expect("回了这个请求");
    assert_eq!(
        efforts(&answer["result"]["configOptions"]),
        vec!["default", "low", "high", "max"],
        "回的配置项里有思考程度：{sent:?}"
    );
}

/// 开会话时在后台取的那一趟取成了：叫醒会话线程（交一个 [`Job::Door`]），它照新目录重备、发一条 `config_option_update`，不用等下一轮。
#[test]
fn a_background_fetch_tells_the_open_session() {
    let root = scratch("knock");
    let paths = configure(&root, &serve_catalog());
    let out = Out::default();
    let mut owner = owner(&root, paths, &out);
    let (jobs, inbox) = lm2_core::mpsc::channel::<Job>();
    owner.facts.knock = Some(Arc::new(jobs.downgrade()));
    owner.before(&Job::Opened(Value::Null, How::New, None));
    let got = inbox
        .recv_timeout(Duration::from_secs(20))
        .expect("取成了叫醒会话线程");
    assert!(matches!(got, Job::Door));
    owner.before(&got);
    let sent = out.sent();
    let update = (sent.iter())
        .map(|m| &m["params"]["update"])
        .find(|u| u["sessionUpdate"].as_str() == Some("config_option_update"))
        .unwrap_or_else(|| panic!("发了配置项变了：{sent:?}"));
    assert_eq!(
        efforts(&update["configOptions"]),
        vec!["default", "low", "high", "max"]
    );
    drop(jobs);
}
