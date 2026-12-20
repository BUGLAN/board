//! DSH 主控只由 board acp 持有。持久化的是 sessionId 和原工作目录，
//! 进程重启后必须显式 --resume；不向其他已打开的 DSH 会话发消息。
use crate::acp::ChatState;
use crate::backend::Remote;
use crate::proctree::Job;
use board_core::{private, BoardError, Result};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::io::{BufRead, BufReader, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant};

#[derive(Deserialize, Serialize)]
struct Session {
    id: String,
    cwd: PathBuf,
}

pub(super) struct Controller {
    child: Child,
    job: Job,
    state: PathBuf,
    seq: i64,
    _dir: tempfile::TempDir,
}

impl Controller {
    pub(super) fn start(team: i64, path: &Path, remote: &Remote, resume: bool, prompt: Option<&str>) -> Result<Self> {
        let binding = path.with_extension("dsh");
        let cwd = std::env::current_dir()?;
        let prior = if resume {
            let saved: Session = serde_json::from_slice(&std::fs::read(&binding)?)
                .map_err(|e| BoardError::usage(format!("DSH 会话绑定损坏：{e}")))?;
            if saved.cwd != cwd || saved.id.is_empty() {
                return Err(BoardError::usage(format!("请在原目录 {} 恢复 DSH 主控", saved.cwd.display())));
            }
            Some(saved.id)
        } else {
            if binding.try_exists()? {
                return Err(BoardError::usage("已有绑定的 DSH 会话，请加 --resume 继续"));
            }
            None
        };
        let dir = tempfile::tempdir_in(path.parent().expect("团队目录"))?;
        let mcp = dir.path().join("mcp.json");
        let state = dir.path().join("acp.state");
        let exe = std::env::current_exe()?;
        let dsh = crate::envs::which("dsh").ok_or_else(|| BoardError::usage("PATH 中找不到 dsh"))?;
        let servers = json!([{"name":"board","command":exe,"args":["team","mcp"],"env":[
            {"name":"BOARD_TEAM_ID","value":team.to_string()},
            {"name":"BOARD_URL","value":remote.url()},
            {"name":"BOARD_TOKEN","value":remote.token()}
        ]}]);
        private::write_new(&mcp, servers.to_string().as_bytes())?;
        let mut cmd = Command::new(exe);
        cmd.args(["acp", "--env", "direct", "--cwd"]).arg(&cwd).arg("--chat").arg(&state)
            .args(["--idle-exit",&u64::MAX.to_string(),"--mcp-file"]).arg(&mcp);
        if let Some(sid) = &prior {
            cmd.arg("--resume").arg(sid);
        }
        cmd.arg("--").arg(dsh).arg("acp").stdin(Stdio::piped()).stdout(Stdio::piped());
        for key in ["BOARD_URL","BOARD_TOKEN","BOARD_HOST_TOKEN","BOARD_TEAM_PARENT","BOARD_TEAM_KEY"] {
            cmd.env_remove(key);
        }
        crate::envs::detach(&mut cmd);
        let mut child = cmd.spawn()?;
        let job = Job::attach(&child).inspect_err(|_| { let _ = child.kill(); })?;
        let out = child.stdout.take().expect("ACP 输出管道");
        std::thread::spawn(move || {
            // 只显示助手回答，不把协议帧（含工具参数、内部上下文）输出到终端。
            for line in BufReader::new(out).lines().map_while(std::result::Result::ok) {
                let Ok(v) = serde_json::from_str::<Value>(&line) else { continue };
                let update = &v["params"]["update"];
                if v["method"] == "session/update" && update["sessionUpdate"] == "agent_message_chunk" {
                    if let Some(text) = update["content"]["text"].as_str() {
                        println!("{text}");
                    }
                }
            }
        });
        let mut controller = Self { child, job, state, seq: 0, _dir: dir };
        let state = controller.wait_state(|st| st.session.is_some())?;
        let id = state.session.expect("已取得会话");
        if let Some(saved) = prior {
            if id != saved {
                return Err(BoardError::usage("DSH 返回的会话 ID 与原会话不一致"));
            }
        } else {
            let data = serde_json::to_vec(&Session { id, cwd }).map_err(|e| BoardError::usage(e.to_string()))?;
            private::write_new(&binding, &data)?;
        }
        if let Some(text) = prompt {
            controller.prompt(text)?;
        }
        Ok(controller)
    }

    fn check(&mut self) -> Result<()> {
        if let Some(status) = self.child.try_wait()? {
            return Err(BoardError::usage(format!("DSH 主控已退出（{status}），请核对原会话")));
        }
        Ok(())
    }

    fn wait_state(&mut self, ok: impl Fn(&ChatState) -> bool) -> Result<ChatState> {
        let start = Instant::now();
        while start.elapsed() < Duration::from_secs(60) {
            self.check()?;
            if let Some(state) = ChatState::load(&self.state).filter(&ok) {
                return Ok(state);
            }
            std::thread::sleep(Duration::from_millis(50));
        }
        Err(BoardError::usage("等不到 DSH 的 ACP 会话状态，请检查主控进程"))
    }

    pub(super) fn ready(&mut self) -> Result<bool> {
        self.check()?;
        let state = ChatState::load(&self.state).ok_or_else(|| BoardError::usage("无法读取 DSH 主控会话状态"))?;
        if state.stop.as_deref() == Some("error") {
            return Err(BoardError::usage("DSH 主控执行失败，请检查 ACP 输出并核对收件箱"));
        }
        Ok(!state.busy && state.seq == self.seq)
    }

    pub(super) fn prompt(&mut self, text: &str) -> Result<()> {
        let seq = self.seq + 1;
        let stdin = self.child.stdin.as_mut().ok_or_else(|| BoardError::usage("DSH 主控已关闭"))?;
        writeln!(stdin, "{}", json!({"seq":seq,"prompt":text}))?;
        stdin.flush()?;
        let state = self.wait_state(|st| st.seq == seq)?;
        if state.stop.as_deref() == Some("error") {
            return Err(BoardError::usage("DSH 主控拒绝了本轮请求"));
        }
        self.seq = seq;
        Ok(())
    }
}

impl Drop for Controller {
    fn drop(&mut self) {
        drop(self.child.stdin.take());
        let start = Instant::now();
        while start.elapsed() < Duration::from_secs(6) {
            if let Ok(Some(_)) = self.child.try_wait() { return; }
            std::thread::sleep(Duration::from_millis(50));
        }
        self.job.terminate(true);
        let _ = self.child.wait();
    }
}
