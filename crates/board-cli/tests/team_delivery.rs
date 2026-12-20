//! 本机真实 HTTP、数据库和子进程。队列可执行文件写到隔离目录，不触碰开发者的主控会话。
mod common;
use common::{isolate, start, Server};
use board_core::{now_ms, Origin, Store};
use serde_json::{json, Value};
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant};

struct Running(Child);
impl Drop for Running {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

fn board(s: &Server) -> Command {
    let mut cmd = Command::new(env!("CARGO_BIN_EXE_board"));
    isolate(&mut cmd, &s.home);
    for (key, value) in s.env() { cmd.env(key, value); }
    cmd.env_remove("CODEX_THREAD_ID").env_remove("CLAUDE_CODE_MESSAGING_SOCKET").arg("team");
    cmd
}

fn run(s: &Server, args: &[&str]) -> Value {
    let out = board(s).args(args).arg("--json").output().unwrap();
    assert!(out.status.success(), "{args:?} {} {}", String::from_utf8_lossy(&out.stdout), String::from_utf8_lossy(&out.stderr));
    serde_json::from_slice(&out.stdout).unwrap()
}

fn post(s: &Server, path: &str, token: &str, body: Value, ok: bool) -> Value {
    let agent: ureq::Agent = ureq::Agent::config_builder().http_status_as_error(false).build().into();
    let mut r = agent.post(format!("{}/api/{path}", s.url)).header("authorization", format!("Bearer {token}")).send_json(body).unwrap();
    let status = r.status();
    let body: Value = r.body_mut().read_json().unwrap();
    assert_eq!(status.is_success(), ok, "{path}: {status}, {body}");
    body
}

fn prepare(s: &Server) -> String {
    let mut store = Store::open(&s.db).unwrap();
    let host = board_server::auth::create_token_for(store.conn(), "node", Some("node"), now_ms()).unwrap().1;
    post(s, "hosts/node/beat", &host, json!({
        "name":"node","instance":"host-1","os":"test","version":env!("CARGO_PKG_VERSION"),"teams":true,
        "agents":[{"id":"claude","name":"Agent","version":"2.4.1","found":true}]
    }), true);
    store.write(now_ms(), Origin::ui(None), |w| {
        w.profile_put(&board_core::profiles::Profile { name:"worker".into(), agent:"claude".into(), ..Default::default() }, "test")
    }).unwrap();
    host
}

fn assign(s: &Server, host: &str, team: &str) -> (i64, String) {
    run(s, &["spawn","--team",team,"--member","test","--profile","worker","--host","node"]);
    run(s, &["assign","--team",team,"--member","test","--text","inspect"]);
    let work = post(s, "hosts/node/beat", host, json!({
        "name":"node","instance":"host-1","os":"test","version":env!("CARGO_PKG_VERSION"),"teams":true,
        "agents":[{"id":"claude","name":"Agent","version":"2.4.1","found":true}]
    }), true);
    let id = work["teams"][0]["id"].as_i64().unwrap_or_else(|| panic!("没有任务：{work}"));
    let path = format!("hosts/node/team/{id}/begin");
    let body = json!({"instance":"host-1"});
    post(s, &path, &s.token, body.clone(), false);
    post(s, &path, host, json!({"instance":"old"}), false);
    let key = post(s, &path, host, body.clone(), true)["key"].as_str().unwrap().to_string();
    post(s, &path, host, body, false);
    (id, key)
}

fn wait_for(mut f: impl FnMut() -> bool) {
    let limit = Instant::now() + Duration::from_secs(15);
    while !f() {
        assert!(Instant::now() < limit, "团队事件等待超时");
        std::thread::sleep(Duration::from_millis(80));
    }
}

#[test]
fn wakes_original_thread_for_complete_report_once_and_isolates_credentials() {
    let s = start();
    let host = prepare(&s);
    let session = "00000000-0000-4000-8000-000000000003";
    let created = run(&s, &["create","--name","check","--host","client","--harness","codex","--session",session]);
    assert!(created.get("key").is_none());
    let team = created["team"].to_string();
    let (id, key) = assign(&s, &host, &team);
    post(&s, "team", &key, json!({"op":"hosts"}), false);
    post(&s, "team/member", &s.token, json!({"op":"report","text":"spoof"}), false);
    post(&s, "team/member", &key, json!({"op":"send_message","to":"other","text":"x"}), false);
    post(&s, "team/member", &key, json!({"op":"spawn","text":"x"}), false);
    post(&s, "team/member", &key, json!({"op":"report","text":"private-note"}), true);
    assert_eq!(run(&s, &["inbox","--team",&team])["messages"], json!([]));
    let report = json!({"instance":"host-1","idle":"end_turn","acp":"child-a","output":"last-output","lines":["last-line"]});
    let path = format!("hosts/node/team/{id}/report");
    post(&s, &path, &host, report.clone(), true);
    post(&s, &path, &host, report, true);
    post(&s, "team/member", &key, json!({"op":"send_message","text":"expired"}), false);

    let dir = s.home.join("bin");
    std::fs::create_dir(&dir).unwrap();
    let log = dir.join("calls");
    #[cfg(windows)]
    std::fs::write(dir.join("codex.cmd"), "@echo off\r\necho %*>>\"%CAPTURE%\"\r\n").unwrap();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let exe = dir.join("codex");
        std::fs::write(&exe, "#!/bin/sh\nprintf '%s\\n' \"$*\" >> \"$CAPTURE\"\n").unwrap();
        std::fs::set_permissions(&exe, std::fs::Permissions::from_mode(0o700)).unwrap();
    }
    // 收件早于连接。首帧补送，并保证不会把成员原文写入主控用户输入。
    let mut listener = Running(board(&s).args(["listen","--team",&team]).env("PATH",&dir).env("CAPTURE",&log)
        .stdin(Stdio::null()).spawn().unwrap());
    wait_for(|| {
        assert!(listener.0.try_wait().unwrap().is_none());
        run(&s, &["inbox","--team",&team])["messages"][0]["state"] == "submitted"
    });
    let batch = run(&s, &["inbox","--team",&team]);
    assert_eq!(batch["messages"].as_array().unwrap().len(), 1);
    let msg = &batch["messages"][0];
    assert_eq!(msg["text"], "private-note");
    let task = msg["task"].to_string();
    let result = run(&s, &["result","--team",&team,"--task",&task]);
    assert_eq!(result["state"], "review");
    assert!(result.to_string().contains("last-output"));
    run(&s, &["ack","--team",&team,"--id",&msg["id"].to_string()]);
    run(&s, &["accept","--team",&team,"--task",&task]);
    assert_eq!(run(&s, &["inbox","--team",&team])["messages"], json!([]));
    run(&s, &["close","--team",&team]);
    wait_for(|| listener.0.try_wait().unwrap().is_some());
    let calls = String::from_utf8_lossy(&std::fs::read(log).unwrap()).to_string();
    assert_eq!(calls.lines().count(), 1, "{calls}");
    assert!(calls.contains(session) && calls.contains("--thread") && !calls.contains("private-note") && !calls.contains("last-output"));
}

#[test]
fn dsh_queues_while_busy_and_resumes_the_same_acp_session() {
    let s = start();
    let host = prepare(&s);
    let team = run(&s, &["create","--name","check","--host","client","--harness","dsh","--session","controller"])["team"].to_string();
    let (_id, key) = assign(&s, &host, &team);
    let dir = s.home.join("bin");
    std::fs::create_dir(&dir).unwrap();
    // 用本仓库测试依赖 Node 模拟 ACP v1。首轮在文件信号前不返回，期间并发发 prompt 会直接报错。
    let mock = dir.join("fixture.cjs");
    std::fs::write(&mock, r#"
const fs = require('node:fs');
const lines = require('node:readline').createInterface({input:process.stdin});
let busy = false;
lines.on('line', line => {
  const {id,method,params} = JSON.parse(line);
  const reply = result => console.log(JSON.stringify({jsonrpc:'2.0',id,result}));
  if (method === 'initialize') return reply({protocolVersion:1,agentCapabilities:{sessionCapabilities:{resume:{}}}});
  if (method === 'session/new' || method === 'session/resume') {
    const mcp = params.mcpServers[0];
    if (!mcp || mcp.args.join(' ') !== 'team mcp' || !mcp.env.some(e => e.name === 'BOARD_TEAM_ID')) process.exit(4);
    if (method === 'session/resume' && params.sessionId !== 'same-id') process.exit(5);
    fs.appendFileSync('seen', method+'\n');
    return reply(method === 'session/new' ? {sessionId:'same-id'} : {});
  }
  if (method !== 'session/prompt') return;
  if (busy) process.exit(6);
  busy = true;
  const text = params.prompt[0].text;
  fs.appendFileSync('seen',text+'\n');
  function done() {
    if (text === 'initial' && !fs.existsSync('release')) return setTimeout(done,30);
    busy = false;
    reply({stopReason:'end_turn'});
  }
  done();
});
"#).unwrap();
    #[cfg(windows)]
    std::fs::write(dir.join("dsh.cmd"), "@echo off\r\nnode \"%~dp0fixture.cjs\"\r\n").unwrap();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let exe = dir.join("dsh");
        std::fs::write(&exe, "#!/bin/sh\nexec node ./bin/fixture.cjs\n").unwrap();
        std::fs::set_permissions(&exe, std::fs::Permissions::from_mode(0o700)).unwrap();
    }
    let mut path = vec![dir];
    path.extend(std::env::split_paths(&std::env::var_os("PATH").unwrap()));
    let launch = |extra: &[&str]| {
        Running(board(&s).args(["dsh","--team",&team]).args(extra).env("PATH",std::env::join_paths(&path).unwrap())
            .current_dir(&s.home).stdin(Stdio::null()).spawn().unwrap())
    };
    let seen = || std::fs::read_to_string(s.home.join("seen")).unwrap_or_default();
    let mut proc = launch(&["--prompt","initial"]);
    wait_for(|| seen().contains("initial"));
    post(&s, "team/member", &key, json!({"op":"send_message","text":"private-body"}), true);
    std::thread::sleep(Duration::from_millis(700));
    assert_eq!(run(&s, &["inbox","--team",&team])["messages"][0]["state"], "pending");
    std::fs::write(s.home.join("release"), "").unwrap();
    wait_for(|| seen().contains("team_inbox"));
    assert!(!seen().contains("private-body"));
    wait_for(|| run(&s, &["inbox","--team",&team])["messages"][0]["state"] == "submitted");
    proc.0.kill().unwrap();
    proc.0.wait().unwrap();
    let mut resumed = launch(&["--resume"]);
    wait_for(|| seen().contains("session/resume"));
    post(&s, "team/member", &key, json!({"op":"ask_controller","text":"private-question"}), true);
    wait_for(|| seen().matches("team_inbox").count() == 2);
    assert!(!seen().contains("private-question"));
    run(&s, &["close","--team",&team]);
    wait_for(|| resumed.0.try_wait().unwrap().is_some());
    assert!(resumed.0.wait().unwrap().success());
}


#[test]
fn background_listener_releases_the_callers_pipes() {
    let s = start();
    // 只需通过启动时的 PATH 检查，不产生任何消息或真实客户端调用。
    let bin = s.home.join("bin");
    std::fs::create_dir(&bin).unwrap();
    let fake = bin.join(if cfg!(windows) { "codex.cmd" } else { "codex" });
    std::fs::write(&fake, "").unwrap();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&fake, std::fs::Permissions::from_mode(0o700)).unwrap();
    }
    let mut cmd = board(&s);
    cmd.args(["create","--name","auto","--harness","codex","--host","client","--json"])
        .env("PATH",bin).env("BOARD_HEARTBEAT_PID",std::process::id().to_string())
        .env("CODEX_THREAD_ID","00000000-0000-4000-8000-000000000001");
    let (tx, rx) = std::sync::mpsc::channel();
    let output = std::thread::spawn(move || { let _ = tx.send(cmd.output()); });
    let received = rx.recv_timeout(Duration::from_secs(12));
    // 即便捕获输出超时也先结束监听，避免留下后台进程。
    run(&s, &["close","--team","1"]);
    let out = received.expect("监听进程继承了输出管道").unwrap();
    output.join().unwrap();
    assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
    let created: Value = serde_json::from_slice(&out.stdout).unwrap();
    assert_eq!(created["listening"], true);
}
