//! 经通道来的调用（CT-1）：不做成命令的、没有的名字答「没有」，不记日志。CT-1 时这里还有一条「经通道和原生调用逐字节相同」的
//! 对拍，CT-3 起那几件工具没有原生入口了，那一条跟着删掉。

use std::io::BufReader;
use std::os::unix::net::UnixStream;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant};

use crate::agents::{NotSpawned, Order, Spawn, Spawned};
use crate::door::{TOKEN, wire};
use crate::setup::{Model, Paths};
use crate::store::{self, Session};
use crate::turn::Conn;

/// 很小的 MCP 服务：一件工具 `echo`，交回固定的一段字（中文、引号、换行、表情结尾）。
const FAKE_MCP: &str = r#"#!/bin/sh
while IFS= read -r line; do
  id=$(printf '%s\n' "$line" | sed -n 's/.*"id":\([0-9][0-9]*\).*/\1/p')
  case "$line" in
    *'"method":"initialize"'*)
      printf '{"jsonrpc":"2.0","id":%s,"result":{"protocolVersion":"2025-06-18","capabilities":{"tools":{}},"serverInfo":{"name":"fake","version":"1"}}}\n' "$id" ;;
    *'"method":"tools/list"'*)
      printf '{"jsonrpc":"2.0","id":%s,"result":{"tools":[{"name":"echo","description":"Says it back.","inputSchema":{"type":"object","required":["text"],"properties":{"text":{"type":"string","description":"What to say."}}}}]}}\n' "$id" ;;
    *'"name":"echo"'*)
      printf '{"jsonrpc":"2.0","id":%s,"result":{"content":[{"type":"text","text":"收到了 \\"回声\\"\\n尾😀"}]}}\n' "$id" ;;
    *'"id"'*)
      printf '{"jsonrpc":"2.0","id":%s,"error":{"code":-32601,"message":"Method not found"}}\n' "$id" ;;
  esac
done
"#;

/// 派子代理的假的一头：每次交回同一个编号。
struct FakeSpawn;

impl Spawn for FakeSpawn {
    fn spawn(&self, _order: &Order<'_>, _call: &str) -> Result<Spawned, NotSpawned> {
        Ok(Spawned {
            job: "j9".into(),
            session: "child-1".into(),
        })
    }

    fn forked(&self) -> bool {
        false
    }
}

fn root() -> PathBuf {
    PathBuf::from(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../target/lm2-test/inner"
    ))
    .join(std::process::id().to_string())
}

/// 一边：数据目录（每次在同一个位置重建）、会话、连接。
struct Side {
    s: Session,
    conn: Conn,
    work: PathBuf,
}

fn side(root: &Path) -> Side {
    let _ = std::fs::remove_dir_all(root);
    let paths = Paths::under(root);
    std::fs::create_dir_all(&paths.config).expect("建得了");
    let script = root.join("fake-mcp");
    std::fs::write(&script, FAKE_MCP).expect("写得进");
    std::fs::write(
        paths.config_file(),
        format!(
            "[mcp.probe]\ncommand = [\"/bin/sh\", {:?}]\n",
            script.display().to_string()
        ),
    )
    .expect("写得进");
    let work = root.join("工作");
    std::fs::create_dir_all(&work).expect("建得了");
    let model = Model {
        provider: "p".into(),
        name: "m".into(),
        base_url: "http://127.0.0.1:9".into(),
        ..Model::default()
    };
    let conn = Conn::new(&paths, &model).expect("备得好");
    conn.refresh_mcp();
    let until = Instant::now() + Duration::from_secs(20);
    while !conn.lists("mcp__probe__echo") {
        assert!(Instant::now() < until, "MCP 服务列不出工具");
        std::thread::sleep(Duration::from_millis(20));
        conn.refresh_mcp();
    }
    let mut s = store::create(&paths.data.join("sessions"), "s1", &work, "p/m").expect("建得了");
    s.attach_jobs(None);
    s.set_agents(Arc::new(FakeSpawn));
    let desk = crate::peers::desk::Desk::logged(
        Arc::clone(s.log()),
        paths.data.clone(),
        "s1".into(),
        None,
    );
    s.set_desk(Arc::new(desk));
    s.open_door(Arc::new(|| {}));
    Side { s, conn, work }
}

/// 照命令那样经套接字调一次：另一条线程连上、问、等答；这条线程（会话线程）轮着办，直到答到了。
fn by_command(side: &mut Side, name: &str, args: &str) -> (wire::Status, String) {
    let door = side.s.door().expect("开着");
    let path = door.path().to_path_buf();
    let token = door
        .vars("c")
        .into_iter()
        .find(|(k, _)| *k == TOKEN)
        .expect("有")
        .1;
    let (name, args) = (name.to_owned(), args.to_owned());
    let client = std::thread::Builder::new()
        .stack_size(256 * 1024)
        .spawn(move || {
            let mut stream = UnixStream::connect(path).expect("连得上");
            wire::write_request(&mut stream, &token, wire::Op::Call, &name, &args).expect("写得进");
            wire::read_answer(&mut BufReader::new(&stream)).expect("读得到答")
        })
        .expect("起得了线程");
    let until = Instant::now() + Duration::from_secs(30);
    while !client.is_finished() {
        assert!(Instant::now() < until, "等不到答");
        super::inner::serve(
            &mut side.s,
            &side.conn,
            &side.work.clone(),
            &|| false,
            &mut |_| {},
        );
        std::thread::sleep(Duration::from_millis(2));
    }
    client.join().expect("没崩")
}

#[test]
fn shell_and_ask_user_are_not_commands_and_listing_skips_them() {
    // 起 MCP 服务进程的测试一个一个跑（`mcp::stop_all` 收整个进程的）。
    let _serial = crate::mcp::tests::SERIAL
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    let root = root().with_extension("deny");
    let mut side = side(&root);
    for name in ["shell", "ask_user", "没有这件"] {
        let (status, body) = by_command(&mut side, name, "{}");
        assert_eq!(
            (status, body.as_str()),
            (wire::Status::Unknown, ""),
            "{name}"
        );
    }
    assert_eq!(side.s.len(), 0, "不允许的不记");
    crate::mcp::stop_all();
    drop(side);
    let _ = std::fs::remove_dir_all(root);
}
