//! 团队成员的一次执行：占用普通会话位，在原工作目录开 ACP 或严格接回。
//! 服务端占位后才启动。一轮退出后收齐输出，一起回报；回报掉线时从同一份结果重试。

use super::*;
use crate::acp::TeamTurn;
use crate::proctree::Job;
use board_core::hosts::{TeamJob, TeamReport};
use sha2::{Digest, Sha256};
use std::process::ChildStdin;
use std::thread::JoinHandle;

const RETRY: Duration = Duration::from_secs(2);
const GIT_LIMIT: Duration = Duration::from_secs(60);

#[derive(Default)]
pub(super) struct TeamWorker {
    scope: PathBuf,
    preparing: Vec<Preparing>,
    runs: Vec<MemberRun>,
    pending: VecDeque<PendingReport>,
    // begin 失败等下一次取任务再试，成功的回报在旧快照里也不能重新启动。
    attempted: HashMap<i64, Instant>,
    reported: HashSet<i64>,
    retry_at: Option<Instant>,
}

impl TeamWorker {
    pub(super) fn live(&self) -> usize {
        self.runs.len() + self.preparing.len()
    }

    pub(super) fn logs(&self) -> impl Iterator<Item = PathBuf> + '_ {
        self.runs.iter().map(|r| r.log.clone())
    }

    fn owns(&self, id: i64) -> bool {
        self.runs.iter().any(|r| r.id == id) || self.preparing.iter().any(|p| p.task.id == id)
            || self.pending.iter().any(|p| p.id == id) || self.reported.contains(&id)
    }
}

struct Preparing {
    task: TeamJob,
    key: String,
    dir: JoinHandle<std::result::Result<PathBuf, String>>,
    env: Env,
    canceled: bool,
}

struct PendingReport {
    id: i64,
    report: TeamReport,
}

struct MemberRun {
    id: i64,
    child: Child,
    job: Job,
    stdin: Option<ChildStdin>,
    env: Env,
    cwd: PathBuf,
    dir: PathBuf,
    log: PathBuf,
    procfile: PathBuf,
    pidfile: PathBuf,
    started: Instant,
    output_at: Instant,
    log_len: u64,
    stopped: Option<Instant>,
    limited: Option<String>,
    key: String,
}

impl MemberRun {
    fn cancel(&mut self) {
        if self.stopped.is_none() {
            // 关标准输入触发 ACP 的 session/cancel。Windows 也和 Unix 一样有留给 agent 的宽限期。
            self.stdin.take();
            self.stopped = Some(Instant::now());
        }
    }

    fn kill(&self) {
        if self.env.wsl().is_some() {
            if let Some(pid) = std::fs::read_to_string(&self.pidfile).ok().and_then(|s| s.trim().parse::<u32>().ok()) {
                envs::wsl_kill(&self.env, pid, true);
            }
        }
        self.job.terminate(true);
    }
}

impl Host<'_> {
    pub(super) fn team_restore_reports(&mut self) {
        let Some(host) = self.work.as_ref().map(|w| &w.host) else { return };
        // id 在同一个服务端唯一；不同服务端上的轮次和工作目录也要隔离。
        let scope = format!("{:x}", Sha256::digest(self.rm().url().as_bytes()));
        self.teams.scope = self.host_dir().join("teams").join(&scope[..16]).join(host.id.to_string());
        let Ok(dir) = std::fs::read_dir(self.teams.scope.join("pending")) else { return };
        for file in dir.flatten() {
            let path = file.path();
            if path.extension().and_then(|s| s.to_str()) != Some("json") {
                continue;
            }
            let Some(id) = path.file_stem().and_then(|s| s.to_str()).and_then(|s| s.parse().ok()) else { continue };
            let Some(report) = std::fs::read(path).ok().and_then(|b| serde_json::from_slice(&b).ok()) else { continue };
            self.teams.pending.push_back(PendingReport { id, report });
        }
    }

    pub(super) fn team_tick(&mut self) -> bool {
        let Some(w) = self.work.as_ref() else { return false };
        let tasks = w.teams.clone();
        let max = w.host.max.max(1) as usize;
        let paused = w.host.paused || self.updating.is_some() || w.host.ask.as_ref().is_some_and(|a| a.kind == "restart" || a.kind == "upgrade");
        let work_at = self.work_at;
        let active: HashSet<i64> = tasks.iter().map(|t| t.id).collect();
        self.teams.reported.retain(|id| active.contains(id));
        self.teams.attempted.retain(|id, _| active.contains(id));
        for t in &tasks {
            if t.chat.cancel > 0 {
                if let Some(p) = self.teams.preparing.iter_mut().find(|p| p.task.id == t.id) {
                    p.canceled = true;
                }
                if let Some(r) = self.teams.runs.iter_mut().find(|r| r.id == t.id) {
                    r.cancel();
                }
            }
        }
        for p in &mut self.teams.preparing {
            p.canceled |= !active.contains(&p.task.id);
        }
        for r in &mut self.teams.runs {
            if !active.contains(&r.id) {
                r.cancel();
            }
        }
        self.team_reap();
        self.team_prepared();
        let mut fetch = self.team_send_report();
        for t in tasks {
            if self.teams.owns(t.id) {
                continue;
            }
            if t.running {
                // begin 可能已成功，但回复丢了，本机没有这轮的 key。释放占位并明确失败，绝不重复启动。
                let report = if t.chat.cancel > 0 {
                    TeamReport { idle: Some("cancelled".into()), ..Default::default() }
                } else {
                    TeamReport { error: Some("本机没有这轮团队任务的执行进程或启动凭据".into()), ..Default::default() }
                };
                self.team_queue_report(t.id, report);
                continue;
            }
            if paused || t.chat.cancel > 0 || self.live() >= max || self.teams.attempted.get(&t.id) == Some(&work_at) {
                continue;
            }
            self.teams.attempted.insert(t.id, work_at);
            let path = format!("/api/hosts/{}/team/{}/begin", self.name, t.id);
            let grant = match self.rm().post::<Value>(&path, json!({ "instance": self.instance })) {
                Ok(grant) => grant,
                Err(e) if e.code == ErrorCode::Unreachable => break,
                Err(e) => {
                    // 机器空位、暂停和已领取都会在下一次取任务时重新确认。
                    if e.code != ErrorCode::Usage {
                        self.say(format!("{} 团队轮次 #{} 未能开始：{}", self.p.yellow("!"), t.id, e.message));
                    }
                    continue;
                }
            };
            let Some(key) = grant["key"].as_str().filter(|s| !s.is_empty()) else {
                self.team_error(t.id, "服务器没有返回团队成员启动凭据".into());
                fetch = true;
                continue;
            };
            match self.team_prepare(t, key.to_string()) {
                Ok(p) => self.teams.preparing.push(p),
                Err((id, why)) => self.team_error(id, why),
            }
            fetch = true;
        }
        fetch
    }

    fn team_prepare(&self, task: TeamJob, key: String) -> std::result::Result<Preparing, (i64, String)> {
        let (_, _, env) = self.team_agent(&task).map_err(|e| (task.id, e))?;
        let env = env.clone();
        let for_dir = env.clone();
        let repo = task.project.as_deref().and_then(|p| ws_dir(&self.ws, &format!("{p}/main"), &self.os));
        let tree = self.teams.scope.join("worktrees").join(task.member.to_string());
        let cwd = task.chat.cwd.clone();
        let wants_resume = task.chat.acp.as_deref().is_some_and(|s| !s.is_empty());
        let code = task.code;
        let project = task.project.clone();
        let dir = std::thread::spawn(move || member_dir(&for_dir, cwd.as_deref(), wants_resume, code, project.as_deref(), repo.as_deref(), &tree));
        Ok(Preparing { task, key, dir, env, canceled: false })
    }

    fn team_agent(&self, t: &TeamJob) -> std::result::Result<(&Spec, &Check, &Env), String> {
        let spec = self.agents.iter().find(|a| a.id == t.chat.agent).ok_or_else(|| format!("本机没有 agent「{}」", t.chat.agent))?;
        let check = match t.chat.env.as_deref() {
            Some(id) => spec.checks.iter().find(|c| c.env == id),
            None => spec.default_check(),
        }.ok_or_else(|| format!("在指定启动环境里没找到 {}", spec.bin))?;
        let env = self.envs.iter().find(|e| e.id == check.env).ok_or_else(|| format!("本机没有启动环境「{}」", check.env))?;
        if let Some(m) = &check.missing {
            return Err(format!("在{}里缺 {m}，{} 跑不起来", env.name, spec.name));
        }
        Ok((spec, check, env))
    }

    fn team_prepared(&mut self) {
        let mut i = 0;
        while i < self.teams.preparing.len() {
            if !self.teams.preparing[i].dir.is_finished() {
                i += 1;
                continue;
            }
            let Preparing { task, key, dir, env, canceled } = self.teams.preparing.swap_remove(i);
            let result = dir.join();
            if canceled {
                self.team_queue_report(task.id, TeamReport { idle: Some("cancelled".into()), ..Default::default() });
                continue;
            }
            let Ok(dir) = result else {
                self.team_error(task.id, "团队成员工作目录准备失败".into());
                continue;
            };
            match dir.and_then(|d| self.team_spawn(&task, &env, key, d)) {
                Ok(run) => self.teams.runs.push(run),
                Err(e) => self.team_error(task.id, e),
            }
        }
    }

    fn team_spawn(&self, t: &TeamJob, env: &Env, key: String, cwd: PathBuf) -> std::result::Result<MemberRun, String> {
        let (spec, check, current_env) = self.team_agent(t)?;
        if current_env.id != env.id || current_env.prog != env.prog {
            return Err("准备工作目录期间修改了成员启动环境".into());
        }
        let prompt = one_prompt(t)?;
        let dir = self.run.join(format!("team-{}", t.id));
        std::fs::create_dir_all(&dir).map_err(|e| format!("无法创建成员运行目录：{e}"))?;
        let started = (|| {
            let mut d = chat_dispatch(&t.chat);
            d.id = t.id;
            let role = self.role_run_in(&d, &dir)?;
            let file = dir.join("prompt");
            write_secret(&file, &prompt).map_err(|e| format!("无法保存成员提示词：{e}"))?;
            let mcp_file = dir.join("mcp.json");
            let tool = if env.wsl().is_some() { crate::acp::wsl_path(env, &self.exe)? } else { self.exe.display().to_string() };
            let mcp = member_mcp(&tool, self.rm().url(), &key, env.wsl().is_some());
            write_secret(&mcp_file, &mcp.to_string()).map_err(|e| format!("无法保存成员 MCP 配置：{e}"))?;
            let result = dir.join("result.json");
            let mut more = vec!["--team-result".into(), result.display().to_string(), "--mcp-file".into(), mcp_file.display().to_string()];
            if let Some(s) = t.chat.acp.as_deref().filter(|s| !s.is_empty()) {
                more.extend(["--resume".into(), s.to_string()]);
            }
            let mut cmd = self.acp_command(spec, check, env, &cwd, &file, 0, role.as_ref(), &more, &[])?;
            remove_board_env(&mut cmd);
            // 普通 board 命令也只能读到本轮的空白配置，避免沿用机器用户的登录。
            let config = dir.join("board.toml");
            write_secret(&config, "").map_err(|e| format!("无法隔离成员的 Board 配置：{e}"))?;
            cmd.env("BOARD_CONFIG", &config)
                .env("BOARD_TEAM_MEMBER", "1")
                .env(envs::ENVS, "BOARD_CONFIG BOARD_TEAM_MEMBER")
                .env(format!("{}BOARD_CONFIG", envs::ENV_COPY), &config)
                .env(format!("{}BOARD_TEAM_MEMBER", envs::ENV_COPY), "1");
            let scope = self.teams.scope.parent().and_then(Path::file_name).and_then(|s| s.to_str()).unwrap_or("local");
            let log = self.logs.join(format!("team-{scope}-{}.log", t.id));
            let (out, err) = append_log(&log).map_err(|e| format!("无法打开团队日志：{e}"))?;
            let procfile = self.run.join(format!("team-{}.proc", t.id));
            let pidfile = procfile.with_extension("pid");
            if env.wsl().is_some() {
                let wslenv = cmd.get_envs().find(|(k, _)| *k == "WSLENV")
                    .and_then(|(_, v)| v).map(|v| v.to_string_lossy().into_owned()).unwrap_or_default();
                cmd.env("BOARD_PIDFILE", &pidfile).env("WSLENV", format!(
                    "{wslenv}:BOARD_TEAM_MEMBER/u:BOARD_ENVS/u:BOARD_ENV_BOARD_CONFIG/pu:BOARD_ENV_BOARD_TEAM_MEMBER/u"
                ));
            }
            cmd.stdin(Stdio::piped()).stdout(out).stderr(err);
            envs::detach(&mut cmd);
            let mut child = cmd.spawn().map_err(|e| format!("无法启动团队成员：{e}"))?;
            let job = Job::attach(&child).map_err(|e| {
                kill_tree(child.id(), true);
                let _ = child.kill();
                let _ = child.wait();
                format!("无法接管团队成员进程树：{e}")
            })?;
            let stdin = child.stdin.take();
            let pid = child.id();
            let start = Procs::new().and_then(|mut ps| ps.get(pid)).map(|x| x.start).unwrap_or(0);
            let now = Instant::now();
            let mut run = MemberRun {
                id: t.id, child, job, stdin, env: env.clone(), cwd, dir: dir.clone(), log, procfile, pidfile,
                started: now, output_at: now, log_len: 0, stopped: None, limited: None, key,
            };
            if let Err(e) = std::fs::write(&run.procfile, format!("{pid} {start} {} 团队轮次#{}\n", env.id, t.id)) {
                run.kill();
                let _ = run.child.wait();
                return Err(format!("无法记录团队成员进程：{e}"));
            }
            Ok(run)
        })();
        if started.is_err() {
            let _ = std::fs::remove_dir_all(&dir);
        }
        started
    }

    fn team_reap(&mut self) {
        let (limit, silence) = self.limits();
        let mut i = 0;
        while i < self.teams.runs.len() {
            let r = &mut self.teams.runs[i];
            let status = r.child.try_wait();
            if !matches!(status, Ok(None)) {
                let mut run = self.teams.runs.swap_remove(i);
                let status = match status {
                    Ok(status) => status,
                    Err(_) => {
                        run.kill();
                        let _ = run.child.kill();
                        run.child.wait().ok()
                    }
                };
                self.team_finish(run, status.and_then(exit_code));
                continue;
            }
            let len = std::fs::metadata(&r.log).map(|m| m.len()).unwrap_or_default();
            if len != r.log_len {
                r.log_len = len;
                r.output_at = Instant::now();
            }
            if r.stopped.is_none() && (elapsed(r.started, limit) || elapsed(r.output_at, silence)) {
                r.limited = Some("团队成员超过本机设置的运行或无输出时限".into());
                r.cancel();
            }
            if r.stopped.is_some_and(|at| at.elapsed() >= KILL_AFTER) {
                r.kill();
                let _ = r.child.kill();
            }
            i += 1;
        }
    }

    fn team_finish(&mut self, run: MemberRun, code: Option<i64>) {
        run.kill();
        let turn = TeamTurn::load(&run.dir.join("result.json")).unwrap_or_default();
        let mut secrets = self.secrets();
        secrets.push(run.key);
        let secrets: Vec<&str> = secrets.iter().map(String::as_str).collect();
        let (raw, _) = new_lines(&run.log, 0, true);
        let lines: Vec<String> = upload_lines_redacted(raw, Some(Stream::Acp), &secrets).into_iter().map(|s| bounded(s, 2048)).collect();
        let mut idle = turn.stop;
        let mut error = run.limited.or(turn.error);
        if run.stopped.is_some() {
            idle = Some("cancelled".into());
        } else if error.is_none() && idle.is_none() {
            let exit = code.map(|n| n.to_string()).unwrap_or_else(|| "未知".into());
            let detail = lines.iter().rev().find(|l| l.contains('✗')).map(|s| format!("：{s}")).unwrap_or_default();
            error = Some(format!("agent 没有回报 ACP 单轮结果（退出码 {exit}）{detail}"));
        }
        let report = TeamReport {
            acp: turn.session,
            cwd: Some(run.cwd.display().to_string()),
            idle,
            error: error.map(|s| bounded(redact::redact(&s, &secrets), 8192)),
            output: bounded(redact::redact(&turn.output, &secrets), 256 * 1024),
            lines,
        };
        self.team_queue_report(run.id, report);
        let _ = std::fs::remove_file(run.procfile);
        let _ = std::fs::remove_file(run.pidfile);
        let _ = std::fs::remove_dir_all(run.dir);
    }

    fn team_error(&mut self, id: i64, why: String) {
        let values = self.secrets();
        let secrets: Vec<&str> = values.iter().map(String::as_str).collect();
        let error = Some(bounded(redact::redact(&why, &secrets), 8192));
        self.team_queue_report(id, TeamReport { error, ..Default::default() });
    }

    fn team_queue_report(&mut self, id: i64, mut report: TeamReport) {
        fit_report(&mut report);
        let path = self.team_pending_file(id);
        if let Err(e) = save_report(&path, &report) {
            self.say(format!("{} 无法缓存团队轮次 #{id} 的结果：{e}", self.p.yellow("!")));
        }
        self.teams.pending.push_back(PendingReport { id, report });
    }

    fn team_pending_file(&self, id: i64) -> PathBuf {
        self.teams.scope.join("pending").join(format!("{id}.json"))
    }

    fn team_send_report(&mut self) -> bool {
        if self.teams.retry_at.is_some_and(|at| Instant::now() < at) {
            return false;
        }
        self.teams.retry_at = None;
        let Some(PendingReport { id, report }) = self.teams.pending.pop_front() else { return false };
        let mut body = serde_json::to_value(&report).unwrap_or_default();
        body["instance"] = json!(&self.instance);
        let path = format!("/api/hosts/{}/team/{id}/report", self.name);
        match self.rm().post::<Value>(&path, body) {
            Ok(_) => {
                self.teams.reported.insert(id);
                let _ = std::fs::remove_file(self.team_pending_file(id));
                true
            }
            Err(e) => {
                if e.code != ErrorCode::Unreachable {
                    self.say(format!("{} 团队轮次 #{id} 回报失败：{}", self.p.yellow("!"), e.message));
                }
                self.teams.pending.push_back(PendingReport { id, report });
                self.teams.retry_at = Some(Instant::now() + RETRY);
                false
            }
        }
    }

    pub(super) fn team_shutdown(&mut self) {
        for p in std::mem::take(&mut self.teams.preparing) {
            self.team_error(p.task.id, "board host 在准备成员目录时退出".into());
        }
        for run in &mut self.teams.runs {
            run.cancel();
        }
        while self.teams.live() > 0 {
            self.team_reap();
            if self.teams.live() > 0 {
                std::thread::sleep(TICK);
            }
        }
        while self.team_send_report() {}
    }
}

fn elapsed(start: Instant, limit: Option<i64>) -> bool {
    limit.is_some_and(|n| start.elapsed() >= minute().saturating_mul(n as u32))
}

fn bounded(mut s: String, n: usize) -> String {
    if s.len() > n {
        s.truncate(s.floor_char_boundary(n));
    }
    s
}

/// Axum 默认限制请求体 2 MiB。JSON 转义会让字节数超过裸文本长度，优先保留答复和最新日志。
fn fit_report(report: &mut TeamReport) {
    const MAX: usize = 1_900_000;
    let mut bytes = serde_json::to_vec(report).map(|body| body.len()).unwrap_or_default();
    let mut drop = 0;
    while bytes > MAX && drop < report.lines.len() {
        let len = serde_json::to_string(&report.lines[drop]).map(|line| line.len()).unwrap_or_default();
        bytes = bytes.saturating_sub(len + 1);
        drop += 1;
    }
    report.lines.drain(..drop);
}

fn save_report(path: &Path, report: &TeamReport) -> std::io::Result<()> {
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)?;
    }
    let tmp = path.with_extension("tmp");
    write_secret(&tmp, &serde_json::to_string(report)?)?;
    std::fs::rename(&tmp, path)
}

fn remove_board_env(cmd: &mut Command) {
    for name in CHAT_DROP_ENV.into_iter().chain(["BOARD_TEAM_KEY", "BOARD_TEAM_URL", "BOARD_TEAM_ID", "BOARD_TEAM_MEMBER", "BOARD_EXE", "BOARD_PIDFILE", envs::ENVS]) {
        cmd.env_remove(name);
    }
    for (key, _) in std::env::vars_os() {
        if key.to_string_lossy().to_ascii_uppercase().starts_with(envs::ENV_COPY) {
            cmd.env_remove(key);
        }
    }
}

fn one_prompt(t: &TeamJob) -> std::result::Result<String, String> {
    let [prompt] = t.chat.prompts.as_slice() else { return Err("团队轮次必须只有一条提示词".into()) };
    Ok(format!(
        concat!(
            "你是 Board 团队成员，正在执行任务 #{} 的第 {} 版。\n",
            "只通过本会话的 board-team MCP 向你的主控通信。完成后调用 report 提交结果，需要主控澄清、授权或决策时调用 ask_controller。",
            "调用 report 或 ask_controller 后结束本轮。send_message 用于主动同步进展。\n\n{}"
        ),
        t.task, t.version, prompt.text
    ))
}

fn member_mcp(exe: &str, url: &str, key: &str, wsl: bool) -> Value {
    let mut env = vec![json!({ "name": "BOARD_TEAM_URL", "value": url }), json!({ "name": "BOARD_TEAM_KEY", "value": key })];
    if wsl {
        // WSL 内的 ACP 拉起 Windows 版 board.exe，只有 WSLENV 声明的变量才跨进 Windows。
        env.push(json!({ "name": "WSLENV", "value": "BOARD_TEAM_URL/w:BOARD_TEAM_KEY/w" }));
    }
    json!([{ "name": "board-team", "command": exe, "args": ["team", "member-mcp"], "env": env }])
}

fn member_dir(env: &Env, saved: Option<&str>, resume: bool, code: bool, project: Option<&str>, repo: Option<&Path>, tree: &Path) -> std::result::Result<PathBuf, String> {
    let saved = saved.filter(|s| !s.is_empty());
    if resume && saved.is_none() {
        return Err("缺少团队成员原工作目录，无法接回会话".into());
    }
    // 首轮的 cwd 是项目配置（可能写成 ~/…），从第二轮起是上一次回报的实际路径。
    let saved = saved.map(|p| if resume { PathBuf::from(p) } else { expand(p) });
    if let Some(path) = saved.as_deref().filter(|p| resume || !code || *p == tree) {
        return if path.is_absolute() && path.is_dir() { Ok(path.to_path_buf()) } else { Err(format!("团队成员原工作目录不存在：{}", path.display())) };
    }
    if code {
        return team_worktree(saved.as_deref().or(repo).ok_or("这台机器没有配置团队项目的目录")?, tree);
    }
    if project.is_some() {
        return repo.filter(|p| p.is_dir()).map(Path::to_path_buf).ok_or_else(|| "这台机器没有团队项目的目录".into());
    }
    if env.wsl().is_some() {
        return envs::wsl_unc(env, "$HOME").ok_or_else(|| format!("找不到{}里的用户主目录", env.name));
    }
    chat_home(env).ok_or_else(|| format!("找不到{}里的用户主目录", env.name))
}

fn team_worktree(repo: &Path, tree: &Path) -> std::result::Result<PathBuf, String> {
    if !repo.is_absolute() || !repo.is_dir() {
        return Err(format!("团队项目目录不存在：{}", repo.display()));
    }
    let tree_str = tree.to_str().ok_or("团队工作目录不是 UTF-8 路径")?;
    if let Some(parent) = tree.parent() {
        std::fs::create_dir_all(parent).map_err(|e| format!("无法创建团队 worktree 的父目录：{e}"))?;
    }
    if tree.exists() {
        let common = |dir: &Path| team_git(dir, &["rev-parse", "--path-format=absolute", "--git-common-dir"]);
        let registered = team_git(repo, &["worktree", "list", "--porcelain", "-z"])?;
        let target = tree.canonicalize().map_err(|e| format!("无法读取团队 worktree：{e}"))?;
        let listed = registered.split('\0').filter_map(|l| l.strip_prefix("worktree "))
            .any(|p| Path::new(p).canonicalize().is_ok_and(|d| d == target));
        if listed && common(repo)? == common(tree)? {
            return Ok(tree.to_path_buf());
        }
        return Err(format!("团队工作目录不属于项目仓库：{}", tree.display()));
    }
    team_git(repo, &["worktree", "add", "--detach", tree_str, "HEAD"])?;
    Ok(tree.to_path_buf())
}

fn team_git(repo: &Path, args: &[&str]) -> std::result::Result<String, String> {
    let mut cmd = crate::gitcmd::command();
    cmd.arg("-C").arg(repo).args(args);
    remove_board_env(&mut cmd);
    let out = envs::run_out(cmd, GIT_LIMIT).ok_or("无法完成团队工作目录的 Git 命令")?;
    if out.ok {
        Ok(out.stdout.trim().to_string())
    } else {
        Err(out.stderr.trim().to_string())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn member_mcp_injects_only_its_round_credentials() {
        let frame = member_mcp("/bin/board", "http://127.0.0.1", "member-key", false);
        let server = &frame[0];
        assert_eq!(server["command"], "/bin/board");
        assert_eq!(server["args"], json!(["team", "member-mcp"]));
        assert_eq!(server["env"], json!([
            { "name": "BOARD_TEAM_URL", "value": "http://127.0.0.1" },
            { "name": "BOARD_TEAM_KEY", "value": "member-key" }
        ]));
    }

    #[test]
    fn code_uses_a_separate_worktree_and_resume_requires_it() {
        let root = tempfile::tempdir().unwrap();
        let repo = root.path().join("repo");
        let tree = root.path().join("worktrees").join("1");
        let another = root.path().join("worktrees").join("2");
        std::fs::create_dir(&repo).unwrap();
        team_git(&repo, &["init"]).unwrap();
        team_git(&repo, &["-c", "user.email=board@example.invalid", "-c", "user.name=Board", "-c", "commit.gpgsign=false", "commit", "--allow-empty", "-m", "base"]).unwrap();
        let env = Env::from_parts("direct", "");
        let dir = |saved, resume, target: &Path| member_dir(&env, saved, resume, true, Some("p"), Some(&repo), target);
        assert_eq!(dir(repo.to_str(), false, &tree).unwrap(), tree);
        assert_eq!(dir(repo.to_str(), false, &another).unwrap(), another);
        std::fs::write(tree.join("edit"), "draft").unwrap();
        assert!(!repo.join("edit").exists() && !another.join("edit").exists());
        assert_eq!(dir(tree.to_str(), true, &another).unwrap(), tree);
        assert!(dir(None, true, &another).is_err());
    }
}
