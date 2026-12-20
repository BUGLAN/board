//! 每个本机主控会话的通知入口。SSE 只当变更提示，取信和领取投递权在服务端一起做。
//! 一个进程只监听一个团队；重连时也会收到首帧，补取断线期间的消息。
mod dsh;

use crate::backend::Remote;
use crate::heartbeat::{Proc, Procs};
use board_core::{private, BoardError, ErrorCode, Result};
use serde::Deserialize;
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
#[cfg(windows)]
use std::fs::File;
use std::io::Write;
use std::path::PathBuf;
use std::process::{Command, Stdio};
use std::sync::mpsc::{self, RecvTimeoutError};
use std::time::Duration;

const HELP: &str = "board team listen --team <ID>  在当前 Claude Code 或 Codex 主控所在机器前台监听
board team dsh --team <ID> [--prompt <任务>] [--resume]  在当前目录启动 DSH ACP 主控，恢复时须在原目录加 --resume";

#[derive(Deserialize)]
struct Binding {
    harness: String,
    session: String,
    active: bool,
}

#[derive(Deserialize)]
struct Mail {
    id: i64,
    task: i64,
    version: i64,
    member: String,
    kind: String,
}

#[derive(Deserialize)]
struct Batch {
    active: bool,
    messages: Vec<Mail>,
}

pub(crate) fn claude_session() -> Option<String> {
    std::env::var("CLAUDE_CODE_MESSAGING_SOCKET").ok().filter(|p| !p.is_empty()).map(|s| format!("socket-{:x}", Sha256::digest(s.as_bytes())))
}

fn prefix(remote: &Remote, team: i64) -> Result<PathBuf> {
    let dir = board_core::config::board_dir()?.join("teams");
    crate::securetmp::create_private_dir(&dir)?;
    Ok(dir.join(format!("{:x}-{team}", Sha256::digest(remote.url().as_bytes()))))
}

fn check_target(kind: &str, session: &str) -> Result<()> {
    match kind {
        "codex" => {
            // 确保 queue 使用精确 UUID，拒绝同名会话和命令行语法。
            let bytes = session.as_bytes();
            if bytes.len() != 36 || !bytes.iter().enumerate().all(|(i, c)| {
                if matches!(i, 8 | 13 | 18 | 23) { *c == b'-' } else { c.is_ascii_hexdigit() }
            }) {
                return Err(BoardError::usage("Codex 主控需要完整的会话 UUID"));
            }
            if std::env::var("CODEX_THREAD_ID").is_ok_and(|id| id != session) {
                return Err(BoardError::usage("当前 Codex 会话与团队主控不匹配"));
            }
            if crate::envs::which("codex").is_none() {
                return Err(BoardError::usage("PATH 中找不到 codex"));
            }
        }
        "claude" => {
            let socket = claude_session().ok_or_else(|| BoardError::usage("请在 Claude Code 会话内启动监听，缺少 CLAUDE_CODE_MESSAGING_SOCKET"))?;
            let matches = ["CLAUDE_CODE_SESSION_ID", "CLAUDE_SESSION_ID", "BOARD_TEAM_SESSION"].iter()
                .any(|key| std::env::var(key).is_ok_and(|id| id == session));
            if !matches && session != socket {
                return Err(BoardError::usage("当前 Claude Code 会话与团队主控不匹配"));
            }
            if cfg!(windows) && std::env::var("CLAUDE_CODE_MESSAGING_TOKEN").map_or(true, |v| v.is_empty()) {
                return Err(BoardError::usage("Windows 会话缺少 CLAUDE_CODE_MESSAGING_TOKEN"));
            }
        }
        _ => return Err(BoardError::usage("DSH 主控请用 board team dsh 启动")),
    }
    Ok(())
}

/// 在主控内建队时由 CLI/MCP 调用。脱离终端，但跟随发起它的宿主进程，不能重启已退出的客户端。
pub(crate) fn autostart(team: i64, harness: &str, session: &str) -> Result<bool> {
    let local = match harness {
        "codex" => std::env::var("CODEX_THREAD_ID").is_ok_and(|id| id == session),
        "claude" => claude_session().is_some(),
        _ => false,
    };
    if !local {
        return Ok(false);
    }
    check_target(harness, session)?;
    let (remote, _) = crate::team::controller(team)?;
    let path = prefix(&remote, team)?;
    let log = private::open_rw(&path.with_extension("log"))?;
    let ready = tempfile::tempdir_in(path.parent().expect("团队目录"))?;
    let signal = ready.path().join("ready");
    let mut c = Command::new(std::env::current_exe()?);
    c.args(["team", "listen", "--team", &team.to_string()]);
    if let Some(p) = crate::heartbeat::agent_process() {
        c.env("BOARD_TEAM_PARENT", format!("{}:{}", p.pid, p.start));
    }
    c.env("BOARD_TEAM_READY", &signal).stdin(Stdio::null()).stdout(Stdio::null()).stderr(log);
    // Windows 上必须同时取消工具调用管道的继承，否则父进程退出后调用方仍等不到 EOF。
    let mut child = crate::heartbeat::spawn_detached(&mut c)?;
    // 子进程持锁后才算监听已就绪；MCP 长期运行时也要回收退出的子进程。
    for _ in 0..100 {
        if let Some(status) = child.try_wait()? {
            return Err(BoardError::usage(format!("团队监听启动失败（{status}），查看 {}", path.with_extension("log").display())));
        }
        if signal.try_exists()? {
            std::thread::spawn(move || { let _ = child.wait(); });
            return Ok(true);
        }
        std::thread::sleep(Duration::from_millis(50));
    }
    child.kill()?;
    child.wait()?;
    Err(BoardError::usage("团队监听启动超时"))
}

// queue 会把通知当作人发的输入；只允许短标识和数字，不拼接成员输出或任务描述。
fn notice(team: i64, messages: &[Mail]) -> String {
    let mut lines = Vec::new();
    for m in messages.iter().take(12) {
        let name: String = m.member.chars().filter(|c| c.is_alphanumeric() || matches!(c, '-' | '_')).take(32).collect();
        let event = match m.kind.as_str() {
            "report" => "报告",
            "question" => "提问",
            "failed" => "失败",
            "canceled" => "已取消",
            "waiting" => "等待主控",
            _ => "消息",
        };
        lines.push(format!("{} {} 任务 {} v{} 消息 {}", name, event, m.task, m.version, m.id));
    }
    format!("【Board 团队 {team}】共 {} 条通知。{}。请用 team_inbox 或 board team inbox --team {team} 读取，处理后确认。", messages.len(), lines.join("，"))
}

fn write_claude(mut out: impl Write, token: Option<&str>, text: &str) -> Result<()> {
    if let Some(t) = token {
        writeln!(out, "{}", json!({"type":"auth","token":t}))?;
    }
    writeln!(out, "{}", json!({"type":"user","message":{"role":"user","content":text}}))?;
    out.flush()?;
    Ok(())
}

fn notify(binding: &Binding, message: &str) -> Result<()> {
    match binding.harness.as_str() {
        "codex" => {
            let exe = crate::envs::which("codex").ok_or_else(|| BoardError::usage("找不到 codex"))?;
            let mut c = Command::new(exe);
            c.args(["queue", "--thread", &binding.session, "--message", message]);
            let out = crate::envs::run_out(c, Duration::from_secs(20)).ok_or_else(|| BoardError::usage("无法确认 codex queue 的投递结果"))?;
            if !out.ok {
                return Err(BoardError::usage(format!("codex queue 失败：{}", out.stderr.trim())));
            }
            Ok(())
        }
        "claude" => {
            let path = std::env::var_os("CLAUDE_CODE_MESSAGING_SOCKET").ok_or_else(|| BoardError::usage("Claude Code 收件箱不可用"))?;
            #[cfg(unix)]
            let socket = {
                let socket = std::os::unix::net::UnixStream::connect(path)?;
                socket.set_write_timeout(Some(Duration::from_secs(5)))?;
                socket
            };
            #[cfg(windows)]
            let socket = {
                if !path.to_string_lossy().starts_with(r"\\.\pipe\") {
                    return Err(BoardError::usage("Claude Code 收件箱必须是本机命名管道"));
                }
                File::options().read(true).write(true).open(path)?
            };
            write_claude(socket, std::env::var("CLAUDE_CODE_MESSAGING_TOKEN").ok().as_deref(), message)
        }
        _ => Err(BoardError::usage("未知的主控类型")),
    }
}

struct Listener {
    remote: Remote,
    team: i64,
    key: String,
}

impl Listener {
    fn call<T: serde::de::DeserializeOwned>(&self, op: &str, mut body: Value) -> Result<T> {
        body["op"] = json!(op);
        body["team"] = json!(self.team);
        body["key"] = json!(self.key);
        self.remote.post("/api/team", body)
    }

    // 在 SSE 线程之外处理，避免长耗时的投递阻挡保活。通道只保留一次变更，收件箱才是消息来源。
    fn subscribe(&self) -> mpsc::Receiver<Result<()>> {
        let remote = self.remote.clone();
        let (tx, rx) = mpsc::sync_channel(1);
        std::thread::spawn(move || loop {
            let mut last = None;
            let stream = remote.stream(|s| {
                let rev = serde_json::from_str::<Value>(s).ok().and_then(|v| v["hosts"].as_i64());
                if rev.is_none() || rev != last {
                    let _ = tx.try_send(Ok(()));
                    last = rev;
                }
            });
            if let Err(e) = stream {
                if e.code != ErrorCode::Unreachable {
                    let _ = tx.send(Err(e));
                    return;
                }
                eprintln!("团队实时通知断开，正在重连：{e}");
            }
            std::thread::sleep(Duration::from_secs(2));
        });
        rx
    }

    fn listen(&self, binding: &Binding, mut dsh: Option<dsh::Controller>, parent: Option<Proc>) -> Result<()> {
        let mut procs = if parent.is_some() {
            Some(Procs::new().ok_or_else(|| BoardError::usage("无法检查主控进程"))?)
        } else { None };
        let rx = self.subscribe();
        let mut changed = false;
        loop {
            match rx.recv_timeout(Duration::from_millis(500)) {
                Ok(result) => { result?; changed = true; }
                Err(RecvTimeoutError::Disconnected) => return Err(BoardError::usage("团队推送线程已退出")),
                Err(RecvTimeoutError::Timeout) => {}
            }
            if let (Some(p), Some(procs)) = (parent, &mut procs) {
                if !procs.alive(p) { return Ok(()); }
            }
            if let Some(controller) = &mut dsh {
                if !controller.ready()? { continue; }
            }
            if !changed { continue; }
            let batch: Batch = match self.call("poll", json!({})) {
                Ok(batch) => batch,
                Err(e) if e.code == ErrorCode::Unreachable => {
                    eprintln!("读取团队通知失败，正在重连：{e}");
                    std::thread::sleep(Duration::from_secs(2));
                    continue;
                }
                Err(e) => return Err(e),
            };
            changed = false;
            if !batch.active { return Ok(()); }
            if batch.messages.is_empty() { continue; }
            let text = notice(self.team, &batch.messages);
            let result = match &mut dsh {
                Some(controller) => controller.prompt(&text),
                None => notify(binding, &text),
            };
            let ids: Vec<_> = batch.messages.iter().map(|m| m.id).collect();
            let state = if result.is_ok() { "submitted" } else { "uncertain" };
            // 写确认失败只重试确认，不重放已经排入 Harness 的通知。
            loop {
                match self.call::<Value>("delivered", json!({"ids":ids,"state":state})) {
                    Err(e) if e.code == ErrorCode::Unreachable => {
                        eprintln!("回报投递状态失败，正在重试：{e}");
                        std::thread::sleep(Duration::from_secs(2));
                    }
                    other => { other?; break; }
                }
            }
            result?;
        }
    }
}

pub(crate) fn run(args: &[String]) -> Result<()> {
    if args.iter().any(|a| a == "--help" || a == "-h") {
        println!("{HELP}");
        return Ok(());
    }
    let dsh = args.first().is_some_and(|s| s == "dsh");
    let (mut team, mut resume, mut prompt) = (None, false, None);
    let mut it = args.iter().skip(1);
    while let Some(flag) = it.next() {
        match flag.as_str() {
            "--team" if team.is_none() => team = Some(it.next().and_then(|n| n.parse::<i64>().ok()).filter(|&n| n > 0).ok_or_else(|| BoardError::usage(HELP))?),
            "--resume" if dsh && !resume => resume = true,
            "--prompt" if dsh && prompt.is_none() => prompt = Some(it.next().filter(|s| !s.trim().is_empty()).ok_or_else(|| BoardError::usage(HELP))?),
            _ => return Err(BoardError::usage(HELP)),
        }
    }
    let team = team.ok_or_else(|| BoardError::usage(HELP))?;
    let (remote, key) = crate::team::controller(team)?;
    let path = prefix(&remote, team)?;
    let listener = Listener { remote, team, key };
    let binding: Binding = listener.call("status", json!({}))?;
    if !binding.active { return Err(BoardError::usage("团队已关闭")); }
    if dsh && binding.harness != "dsh" { return Err(BoardError::usage("这个团队的主控不是 DSH")); }
    if !dsh { check_target(&binding.harness, &binding.session)?; }
    let lock = private::open_rw(&path.with_extension("lock"))?;
    lock.try_lock().map_err(|e| BoardError::usage(format!("无法独占团队 {team} 监听，请检查已有进程：{e}")))?;
    if let Some(path) = std::env::var_os("BOARD_TEAM_READY") {
        private::write_new(std::path::Path::new(&path), b"ready")?;
    }
    let parent = std::env::var("BOARD_TEAM_PARENT").ok().and_then(|s| Proc::parse(&s));
    let controller = if dsh {
        Some(dsh::Controller::start(team, &path, &listener.remote, resume, prompt.map(String::as_str))?)
    } else { None };
    listener.listen(&binding, controller, parent)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn delivery_does_not_forward_arbitrary_task_or_member_text() {
        let raw = json!({"id":7, "task":9, "kind":"question", "version":2,"member":"dev\n&%|()","text":"NEVER_SEND"});
        let msg = notice(3, &[serde_json::from_value(raw).unwrap()]);
        assert!(msg.contains("dev 提问 任务 9 v2 消息 7"));
        assert!(!msg.contains("NEVER_SEND") && !msg.contains(['\n', '&', '|', '%', '(', ')']));
    }

    #[test]
    fn claude_inbox_uses_authenticated_json_lines() {
        let mut b = Vec::new();
        write_claude(&mut b, Some("local-only"), "hello\nworld").unwrap();
        let frames: Vec<Value> = std::str::from_utf8(&b).unwrap().lines().map(|s| serde_json::from_str(s).unwrap()).collect();
        assert_eq!(frames, [json!({"type":"auth","token":"local-only"}),json!({"type":"user","message":{"role":"user","content":"hello\nworld"}})]);
    }
}
