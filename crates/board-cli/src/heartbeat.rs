//! `board heartbeat start | stop | final <ID>`：一个 agent 会话只有一路后台心跳（PRD §8 规则 6）。
//!
//! - `start`：check 之后执行一次。先同步发一次 agent 级心跳（`board beat`），失败直接报错；成功后启动后台循环
//!   （`board heartbeat _loop`，不在 help 里列出），立即返回。循环每 10 秒发一次 agent 级心跳，同时维持名字在线和
//!   这个名字持有、还没 final 的每张卡片。
//! - `stop`：先让后台循环停下并等它退出（正在发的那次心跳先发完），再发 `board beat --final`，保证 final 是最后一条
//!   心跳；名字立刻离线。重复执行不报错。
//! - `final <ID>`：等同 `board beat <ID> --final`，结束这张卡片这一次的计时；之后 50 秒内要沿连线移走。
//!
//! 后台循环跟随 agent 进程（从 board 往上找第一个不是 shell 的祖先进程，Claude Code、Codex 等；可以用
//! `BOARD_HEARTBEAT_PID` 指定）。下面这些情况循环自己停下，不发 final：
//! - agent 进程不在了（崩溃、被关掉）→ 服务端 50 秒收不到心跳，名字离线，持有的卡片回到领取起点；
//! - 心跳被拒绝（名字已离线 `NAME_OFFLINE`、令牌失效等）。连不上服务端（`UNREACHABLE`）时继续重试。
//!
//! 进程信息用 sysinfo 取（Windows 上是 NtQuerySystemInformation / OpenProcess），不用 ps、WMI、PowerShell。
//!
//! 本机状态文件按名字区分：`<临时目录>/board-heartbeat/<名字>.json`，记着 check 这个名字的 agent 进程、服务端发的会话标识、
//! 后台循环的进程（进程号:启动时间）。目录和文件都是当前用户私有（0700 / 0600）；共享临时目录里的固定名字被别人占了时，
//! 改用同目录下按 uid 区分的 `board-heartbeat-<uid>`。`board check` 成功时写下；循环每 200 毫秒看一次，记的循环不是自己了
//! （stop、重新 start）就在发完手上这次心跳后退出。
//!
//! 同名会话互相干扰（同一台机器上两个会话用了同一个名字）的保护：
//! - 服务端：agent 级心跳和 final 带着会话标识，和名字最近一次 check 发出的对不上就拒绝（`NAME_TAKEN`）；
//! - 本机：`start`、`stop`、不带 ID 的 `board beat` 只在 check 这个名字的会话里生效。名字属于另一个还活着的会话时
//!   拒绝（`NAME_TAKEN`，写明是哪个），不停它的循环、不发 final；那个会话的 agent 进程已经不在了才接管。`--force` 只放开本机这一层。
//!
//! 「哪个会话」= agent 进程 + 它给的会话号（[`Caller`]）：Codex 桌面版的几个会话共用一个进程，只看进程会把后一个会话当成前一个，
//! 用上它的名字，结束时停掉它的心跳（default/main#797）。

use crate::backend::Backend;
use board_core::*;
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};
use sysinfo::{Pid, ProcessRefreshKind, ProcessStatus, ProcessesToUpdate, System};

/// 循环看一次 pid 文件的间隔
const TICK: Duration = Duration::from_millis(200);
/// 新循环启动后，pid 文件还没写好的宽限时间（start 在启动进程之后才写 pid 文件）
const GRACE: Duration = Duration::from_secs(3);
/// stop 等循环退出的上限：一次请求最长 30 秒，再多给 5 秒；超时强制结束
const STOP_WAIT: Duration = Duration::from_secs(35);

/// 这些进程不算 agent：往上找时跳过
const SHELLS: [&str; 18] = [
    "sh", "bash", "zsh", "dash", "ksh", "mksh", "fish", "env", "nohup", "login", "timeout", "sudo", "cmd", "powershell", "pwsh",
    "conhost", "wsl", "board",
];

/// 两次心跳的间隔：`BOARD_HEARTBEAT_INTERVAL`（秒，只给测试用），默认 10 秒
pub(crate) fn interval() -> Duration {
    let secs = std::env::var("BOARD_HEARTBEAT_INTERVAL").ok().and_then(|s| s.trim().parse::<f64>().ok()).filter(|s| *s > 0.0);
    secs.map(Duration::from_secs_f64).unwrap_or(Duration::from_millis(BEAT_MS as u64))
}

/* ------------------------------ 进程 ------------------------------ */

/// 一个进程：进程号 + 启动时间（防止进程号被复用后认错）
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Proc {
    pub pid: u32,
    /// 启动时间（秒）；0 表示不知道，不比较
    pub start: u64,
}

impl Proc {
    pub fn parse(s: &str) -> Option<Proc> {
        let mut it = s.split(|c: char| c == ':' || c.is_whitespace()).filter(|x| !x.is_empty());
        let pid = it.next()?.parse().ok().filter(|p| *p > 0)?;
        let start = it.next().and_then(|x| x.parse().ok()).unwrap_or(0);
        Some(Proc { pid, start })
    }
    fn arg(&self) -> String {
        format!("{}:{}", self.pid, self.start)
    }
    /// 是同一个进程；启动时间有一边不知道时只比进程号
    fn same(self, o: Proc) -> bool {
        self.pid == o.pid && (self.start == 0 || o.start == 0 || self.start == o.start)
    }
}

pub(crate) struct Procs(System);

impl Procs {
    pub(crate) fn new() -> Option<Procs> {
        System::new().ok().map(Procs)
    }
    fn refresh(&mut self, pids: Option<&[Pid]>) {
        let which = match pids {
            Some(p) => ProcessesToUpdate::Some(p),
            None => ProcessesToUpdate::All,
        };
        self.0.refresh_processes_specifics(which, true, ProcessRefreshKind::nothing());
    }
    /// 进程还在（进程号对得上，启动时间也对得上；僵尸进程算不在）
    pub(crate) fn alive(&mut self, p: Proc) -> bool {
        let pid = Pid::from_u32(p.pid);
        self.refresh(Some(&[pid]));
        match self.0.process(pid) {
            Some(x) => {
                !matches!(x.status(), ProcessStatus::Zombie | ProcessStatus::Dead) && (p.start == 0 || x.start_time() == p.start)
            }
            None => false,
        }
    }
    pub(crate) fn get(&mut self, pid: u32) -> Option<Proc> {
        let id = Pid::from_u32(pid);
        self.refresh(Some(&[id]));
        self.0.process(id).map(|x| Proc { pid, start: x.start_time() })
    }
    /// 是 board 自己的进程（旧版 heartbeat.sh / heartbeat.ps1 的循环、或复用了进程号的别的进程都不是）
    pub(crate) fn is_board(&mut self, p: Proc) -> bool {
        let pid = Pid::from_u32(p.pid);
        self.refresh(Some(&[pid]));
        self.0.process(pid).is_some_and(|x| base_name(&x.name().to_string_lossy()) == "board")
    }
    /// 强制结束（stop 等超时）
    fn kill(&mut self, p: Proc) {
        let pid = Pid::from_u32(p.pid);
        self.refresh(Some(&[pid]));
        if let Some(x) = self.0.process(pid) {
            if p.start == 0 || x.start_time() == p.start {
                x.kill();
            }
        }
    }
}

/// 进程名去掉路径、`.exe` 和登录 shell 的 `-` 前缀，转成小写
fn base_name(name: &str) -> String {
    let n = name.rsplit(['/', '\\']).next().unwrap_or(name).trim_start_matches('-').to_lowercase();
    n.strip_suffix(".exe").map(str::to_string).unwrap_or(n)
}

/// 后台循环要跟随的 agent 进程：`BOARD_HEARTBEAT_PID`，否则从 board 往上找第一个不是 shell 的祖先进程
pub fn agent_process() -> Option<Proc> {
    let mut ps = Procs::new()?;
    if let Some(v) = std::env::var("BOARD_HEARTBEAT_PID").ok().filter(|s| !s.trim().is_empty()) {
        let pid = Proc::parse(&v)?.pid;
        return ps.get(pid);
    }
    ps.refresh(None);
    let me = ps.0.process(Pid::from_u32(std::process::id()))?;
    let mut child_start = me.start_time();
    let mut cur = me.parent()?;
    for _ in 0..64 {
        let x = ps.0.process(cur)?;
        // Windows 不会给孤儿进程重新找父进程：父进程号可能已经被一个更晚启动的进程复用，那就不是我们的祖先
        if x.start_time() > child_start {
            return None;
        }
        let name = base_name(&x.name().to_string_lossy());
        if !SHELLS.contains(&name.as_str()) {
            return Some(Proc { pid: cur.as_u32(), start: x.start_time() });
        }
        child_start = x.start_time();
        cur = x.parent()?;
        if cur.as_u32() <= 1 {
            return None;
        }
    }
    None
}

/// 调用 board 的会话。
///
/// 一个 agent 进程通常就是一个会话，但 Codex 桌面版（app-server）一个进程里同时开着几个，要再看它给每条命令带上的会话号
#[derive(Clone, Debug, Default, PartialEq, Eq)]
struct Caller {
    /// agent 进程；认不出时为空
    proc: Option<Proc>,
    /// agent 自己的会话号（[`agent_session`]）；这个 agent 不给时为空
    thread: Option<String>,
}

impl Caller {
    fn now() -> Caller {
        Caller { proc: agent_process(), thread: agent_session(|k| std::env::var(k).ok()) }
    }
    /// 记录 st 是这个会话 check 的。会话号有一边不知道时（旧版 board 写的记录、不给会话号的 agent）只看进程
    fn owns(&self, st: &State) -> bool {
        let same_proc = match (st.agent(), self.proc) {
            (Some(a), Some(m)) => a.same(m),
            (None, None) => true,
            _ => false,
        };
        same_proc && !matches!((&st.thread, &self.thread), (Some(a), Some(b)) if a != b)
    }
    /// 会话号两边都有、而且一样
    fn same_thread(&self, st: &State) -> bool {
        self.thread.is_some() && self.thread == st.thread
    }
}

/// Codex 给每条命令带的会话号：`CODEX_SESSION_ID` 是根会话的，子代理和主会话一样；旧版只有 `CODEX_THREAD_ID`，主会话里两个相同。
/// Claude Code 一个会话一个进程，它的会话号在 /clear 之后会变，不用来认会话
fn agent_session(env: impl Fn(&str) -> Option<String>) -> Option<String> {
    ["CODEX_SESSION_ID", "CODEX_THREAD_ID"].iter().find_map(|k| env(k).map(|v| v.trim().to_string()).filter(|v| !v.is_empty()))
}

/* ------------------------------ 本机状态文件 ------------------------------ */

/// 一个名字在本机的状态：谁 check 的、会话标识、后台循环
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct State {
    pub name: String,
    /// 服务端在 check 时发的会话标识；旧版服务端没有
    #[serde(default)]
    pub session: Option<String>,
    /// check 这个名字的 agent 进程（进程号:启动时间）
    #[serde(default)]
    pub agent: Option<String>,
    /// check 这个名字的会话在 agent 里的会话号（[`Caller::thread`]）：几个会话共用一个 agent 进程时靠它分开
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub thread: Option<String>,
    /// 后台循环（进程号:启动时间）
    #[serde(default)]
    pub heartbeat: Option<String>,
    /// 刚被 stop / 重新 start 停掉的循环：它看到自己在这里就马上退出，不用等满 [`GRACE`]
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub stopped: Option<String>,
    /// 名字是 `board check --agent <标识>` 由 Board 生成时记下的 agent 标识：之后没带 --as 的命令用它接着 check
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub agent_id: Option<String>,
    /// 生成这个名字时本机配置的机器名（`[host] name`）：配置里的名字改了时按新名字再 check
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub host: Option<String>,
}

impl State {
    fn agent(&self) -> Option<Proc> {
        self.agent.as_deref().and_then(Proc::parse)
    }
    fn heartbeat(&self) -> Option<Proc> {
        self.heartbeat.as_deref().and_then(Proc::parse)
    }
}

fn dir_at(base: &Path) -> std::io::Result<PathBuf> {
    let primary = base.join("board-heartbeat");
    #[cfg(unix)]
    {
        let uid = unsafe { libc::geteuid() };
        if crate::securetmp::create_private_dir_owned(&primary, uid).is_ok() {
            return Ok(primary);
        }
        // Linux 的 /tmp 是共享的：别的用户先占了固定名字时，不能相信里面的状态文件
        let fallback = base.join(format!("board-heartbeat-{uid}"));
        crate::securetmp::create_private_dir_owned(&fallback, uid)?;
        return Ok(fallback);
    }
    #[cfg(not(unix))]
    {
        crate::securetmp::create_private_dir(&primary)?;
        Ok(primary)
    }
}

fn dir() -> Result<PathBuf> {
    dir_at(&std::env::temp_dir()).map_err(|e| BoardError::usage(format!("无法创建心跳状态目录：{e}")))
}

fn key(name: &str) -> String {
    name.chars().map(|c| if c.is_ascii_alphanumeric() || "._-".contains(c) { c } else { '_' }).collect()
}

fn state_file(name: &str) -> Result<PathBuf> {
    Ok(dir()?.join(format!("{}.json", key(name))))
}

fn readable_state(path: &Path) -> Option<State> {
    let md = std::fs::symlink_metadata(path).ok()?;
    if !md.file_type().is_file() {
        return None;
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        if md.uid() != unsafe { libc::geteuid() } {
            return None;
        }
    }
    serde_json::from_str::<State>(&std::fs::read_to_string(path).ok()?).ok()
}

pub fn read_state(name: &str) -> Option<State> {
    let f = state_file(name).ok()?;
    readable_state(&f).filter(|s| s.name == name)
}

fn write_state(st: &State) -> Result<()> {
    let f = state_file(&st.name)?;
    let dir = f.parent().ok_or_else(|| BoardError::usage(format!("{} 没有所在目录", f.display())))?;
    let body = serde_json::to_string_pretty(st).unwrap_or_default();
    let mut tmp = tempfile::NamedTempFile::new_in(dir).map_err(|e| BoardError::usage(format!("写不了 {}：{e}", f.display())))?;
    use std::io::Write;
    tmp.write_all(body.as_bytes()).map_err(|e| BoardError::usage(format!("写不了 {}：{e}", f.display())))?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        tmp.as_file().set_permissions(std::fs::Permissions::from_mode(0o600)).map_err(|e| BoardError::usage(format!("写不了 {}：{e}", f.display())))?;
    }
    tmp.persist(&f).map_err(|e| BoardError::usage(format!("写不了 {}：{}", f.display(), e.error)))?;
    Ok(())
}

fn remove_state(name: &str) {
    if let Ok(f) = state_file(name) {
        let _ = std::fs::remove_file(f);
    }
}

/// 等一个循环进程退出，超时强制结束。不是 board 的进程（旧版脚本、进程号被复用）不等也不结束
fn wait_loop(p: Proc) {
    let Some(mut ps) = Procs::new() else { return };
    if p.start == 0 || !ps.is_board(p) {
        return;
    }
    let begun = Instant::now();
    while ps.alive(p) {
        if begun.elapsed() > STOP_WAIT {
            ps.kill(p);
            break;
        }
        std::thread::sleep(Duration::from_millis(100));
    }
}

/// 停掉状态里记的后台循环并等它退出（先把记录清掉，循环看到就停下）；没有循环时什么也不做
fn stop_loop(st: &mut State) -> Result<()> {
    let Some(p) = st.heartbeat() else { return Ok(()) };
    st.heartbeat = None;
    st.stopped = Some(p.arg());
    write_state(st)?;
    wait_loop(p);
    Ok(())
}

/// 名字属于谁：本机另一个还活着的会话
struct Other {
    proc: Option<Proc>,
    /// 和调用方在同一个 agent 进程里（或两边都认不出进程），只是会话号不同：写它的会话号
    thread: Option<String>,
}

impl std::fmt::Display for Other {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match (self.proc, &self.thread) {
            (Some(p), Some(t)) => write!(f, "同一个 agent 进程（进程 {}）里的另一个会话（{t}）", p.pid),
            (Some(p), None) => write!(f, "另一个 agent 进程（进程 {}）", p.pid),
            (None, t) => write!(f, "另一个会话（{}）", t.as_deref().unwrap_or("认不出进程")),
        }
    }
}

/// 名字属于本机另一个还活着的会话：返回是谁（me 是调用方）。
/// 会话结束了、它的 agent 进程还在（Codex 桌面版开着）时看不出来，照样算活着
fn foreign(st: &State, me: &Caller) -> Option<Other> {
    if me.owns(st) {
        return None;
    }
    let mut ps = Procs::new()?;
    match (st.agent(), me.proc) {
        (Some(a), m) => ps.alive(a).then(|| Other { proc: Some(a), thread: m.is_some_and(|m| a.same(m)).then(|| st.thread.clone()).flatten() }),
        // 两边都认不出进程、会话号不同：它的后台心跳还在跑就算活着
        (None, None) => st.heartbeat().is_some_and(|h| ps.alive(h)).then(|| Other { proc: None, thread: st.thread.clone() }),
        (None, Some(_)) => None,
    }
}

fn taken_locally(name: &str, other: Other, what: &str) -> BoardError {
    BoardError::new(
        ErrorCode::NameTaken,
        format!(
            "名字「{name}」是本机{other} check 的，它还在运行：{what}。你 check 时多半得到了 NAME_TAKEN——换一个带后缀的名字重新 check；确实是本机残留、要清理时加 --force"
        ),
    )
    .with_detail(serde_json::json!({ "name": name, "agent_pid": other.proc.map(|p| p.pid) }))
}

/// 其他带 --as 的命令用：名字是本机另一个还活着的会话 check 的，返回给人看的提醒；否则为空
pub fn borrowed_warning(name: &str) -> Option<String> {
    let st = read_state(name)?;
    let other = foreign(&st, &Caller::now())?;
    Some(format!("名字「{name}」是本机{other} check 的，你可能用了别人的名字：check 得到 NAME_TAKEN 时要换带后缀的名字"))
}

/// 不带 ID 的 `board beat` 要带的会话标识：名字属于本机另一个还活着的会话时拒绝（force 放开）
pub fn session_for(name: &str, force: bool) -> Result<Option<String>> {
    let Some(st) = read_state(name) else { return Ok(None) };
    if !force {
        if let Some(other) = foreign(&st, &Caller::now()) {
            return Err(taken_locally(name, other, "不能替它发心跳"));
        }
    }
    Ok(st.session)
}

/// `board wait` 等待期间用：名字是这个会话自己 check 的、后台心跳却没在跑时，补发一次 agent 级心跳（带着会话标识）。
/// 别的会话的名字、没 check 过的名字不管：不替别人维持在线。名字已经离线时服务端拒绝（`NAME_OFFLINE`），不会被它复活
pub fn beat_unattended(be: &mut Backend, name: &str) -> Result<()> {
    let Some(st) = read_state(name) else { return Ok(()) };
    let me = Caller::now();
    if !me.owns(&st) || mine_and_beating(&st, &me) {
        return Ok(());
    }
    be.agent_beat(name, false, st.session.as_deref()).map(|_| ())
}

/// `board check` 成功后：记下这个名字属于调用它的会话（agent 进程、会话号）和服务端发的会话标识。
/// 本机还留着这个名字之前的后台循环（名字已经离线，它的心跳会被拒绝）就先停掉。
/// `board check --agent <标识>` 还把 agent 标识、本机的机器名记下（见 [`State::agent_id`]）
/// 名字换了一个（模型变了、机器改名了）时，之前那个名字的记录也清掉，免得以后又用回旧名字
pub fn checked_with(name: &str, session: Option<String>, agent_id: Option<String>, host: Option<String>) -> Result<()> {
    let mut old = read_state(name).unwrap_or(State { name: name.to_string(), ..Default::default() });
    stop_loop(&mut old)?;
    if agent_id.is_some() {
        drop_stale(name, agent_id.as_deref());
    }
    let me = Caller::now();
    write_state(&State { name: name.to_string(), session, agent: me.proc.map(|a| a.arg()), thread: me.thread, heartbeat: None, stopped: None, agent_id, host })
}

/// 本机记下的、agent 标识相同的其他名字（不是 name）：名字由 Board 生成时换过名字留下的，删掉。
/// 只删这个会话自己以前 check 的、或者 check 它的会话已经不在了的；本机另一个还活着的会话的不动——
/// 删了它的状态文件，它的后台心跳会跟着退出，50 秒后名字离线、卡片被释放（default/main#538）
fn drop_stale(name: &str, agent_id: Option<&str>) {
    let Some(id) = agent_id else { return };
    let me = Caller::now();
    let Ok(dir) = dir() else { return };
    let Ok(entries) = std::fs::read_dir(dir) else { return };
    for e in entries.flatten() {
        let path = e.path();
        if path.extension().and_then(|x| x.to_str()) != Some("json") {
            continue;
        }
        if path.file_stem().and_then(|x| x.to_str()) == Some(key(name).as_str()) {
            continue;
        }
        let Some(st) = readable_state(&path) else { continue };
        if st.agent_id.as_deref() == Some(id) && !other_live_session(&st, &me) {
            let _ = std::fs::remove_file(&path);
        }
    }
}

/// 记录是本机另一个还活着的会话的：check 它的会话还在、不是 me（[`foreign`]）；或者没记 agent 进程（认不出进程的会话）、
/// 它的后台心跳还在跑，而 me 认得出（认不出进程、又没有会话号的会话同时只能开一个，见 board start 的提醒，两边都这样时当成同一个）
fn other_live_session(st: &State, me: &Caller) -> bool {
    match (st.agent(), me.proc) {
        (Some(_), _) | (None, None) => foreign(st, me).is_some(),
        (None, Some(_)) => st.heartbeat().is_some_and(|h| Procs::new().is_some_and(|mut ps| ps.alive(h))),
    }
}

/// 状态文件最近一次写入的时间（毫秒）：同时有几个名字时取最近 check 的
fn written_at(name: &str) -> i64 {
    state_file(name).ok().and_then(|f| std::fs::metadata(f).ok()).and_then(|m| m.modified().ok()).and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok()).map(|d| d.as_millis() as i64).unwrap_or(0)
}

/// 没带 `--as` / `BOARD_AS` 的心跳、beat、claim、hold、comment、submit 等命令用的名字：
/// - 先找这个会话自己 check 的（`--agent` 生成的、`--as` 起的都算），同时有几个时取最近 check 的。
///   本机开着几个会话时，各用各的名字（default/main#538），共用一个 agent 进程的也一样（default/main#797）；
/// - 没有（认不出 agent 进程、这个会话没 check 过）：退回最近一次 `board check --agent <标识>` 记下的名字。
///
/// 本机配置里的机器名变了（桌面端「设置 → 本机」改了名字）时按它重新 check 一遍、换成新名字
pub fn current_name() -> Option<String> {
    if let Some(name) = own_name() {
        return Some(name);
    }
    let mut best: Option<(i64, State)> = None;
    for st in states() {
        if st.agent_id.is_none() {
            continue;
        }
        let at = written_at(&st.name);
        if best.as_ref().is_none_or(|(b, _)| at >= *b) {
            best = Some((at, st));
        }
    }
    let (_, st) = best?;
    // 本机另一个还活着的会话 check 的：它自己也按这个名字做事（心跳由它维持），只是发不了 final
    let name = st.name.clone();
    Some(refreshed(st).unwrap_or(name))
}

/// 这个会话自己 check 的名字（[`current_name`] 的第一步），不退回本机别的会话的：人在终端里派发时没有自己的名字，
/// 不能记成哪个 agent 派的（default/main#807）
pub fn own_name() -> Option<String> {
    let me = Caller::now();
    let st = states()
        .into_iter()
        .filter(|st| me.owns(st) && (me.proc.is_some() || me.same_thread(st)))
        .max_by_key(|st| (me.same_thread(st), written_at(&st.name)))?;
    let name = st.name.clone();
    Some(if st.agent_id.is_some() { refreshed(st).unwrap_or(name) } else { name })
}

/// 这个会话已经 check 过、后台心跳还在跑的名字（`board start` 用：同一个会话里做下一张卡时接着用，
/// 不再 check、不再启动心跳）。会话号对得上的优先。认不出 agent 进程（没有祖先进程可跟随）、又没有会话号时，
/// 只认没记 agent 进程的：带了 `--agent` 时要标识相同；没带时本机只有一条这样的记录才接着用（几条时分不清是哪个会话的）
pub fn live_name(agent_id: Option<&str>) -> Option<String> {
    let me = Caller::now();
    let live: Vec<State> = states().into_iter().filter(|st| mine_and_beating(st, &me)).collect();
    if let Some(st) = live.iter().find(|st| me.same_thread(st)) {
        return Some(st.name.clone());
    }
    if me.proc.is_some() {
        return live.first().map(|st| st.name.clone());
    }
    match agent_id {
        Some(id) => live.iter().find(|st| st.agent_id.as_deref() == Some(id)).map(|st| st.name.clone()),
        None => (live.len() == 1).then(|| live[0].name.clone()),
    }
}

/// 名字的后台心跳跟着一个 agent 进程（那个进程不在了心跳就停）：check 时认出了 agent 进程。
/// 认不出时心跳会一直跑到 `board heartbeat stop`
pub fn follows(name: &str) -> bool {
    read_state(name).is_some_and(|st| st.agent.is_some())
}

/// 名字 name 是这个会话 check 的，后台心跳还在跑
pub fn is_live(name: &str) -> bool {
    read_state(name).is_some_and(|st| mine_and_beating(&st, &Caller::now()))
}

fn mine_and_beating(st: &State, me: &Caller) -> bool {
    me.owns(st) && st.heartbeat().is_some_and(|h| Procs::new().is_some_and(|mut ps| ps.alive(h)))
}

/// 配置里的机器名和记下的不一样了：后台心跳已经停了才按新名字重新 check 一次（失败时照旧用原来的）。
/// 心跳还在跑时继续用旧名字；这时换名会删掉旧记录，让心跳退出、持有的卡片被释放（default/main#690）
fn refreshed(st: State) -> Option<String> {
    let host = crate::config::host_name();
    if st.host == host {
        return Some(st.name);
    }
    if mine_and_beating(&st, &Caller::now()) {
        return Some(st.name);
    }
    let id = st.agent_id.clone()?;
    let mut be = Backend::open().ok()?;
    let info = be.check_generated(&id, host.as_deref()).ok()?;
    let name = info.name.clone();
    checked_with(&name, info.session.clone(), Some(id), host).ok()?;
    Some(name)
}

/// 本机记下的所有名字
fn states() -> Vec<State> {
    let Ok(dir) = dir() else { return vec![] };
    let Ok(entries) = std::fs::read_dir(dir) else { return vec![] };
    entries
        .flatten()
        .filter(|e| e.path().extension().and_then(|x| x.to_str()) == Some("json"))
        .filter_map(|e| readable_state(&e.path()))
        .collect()
}

/* ------------------------------ 命令 ------------------------------ */

pub struct Started {
    pub loop_pid: u32,
    pub agent: Option<Proc>,
    pub interval: Duration,
}

/// `board heartbeat start`：名字属于本机另一个还活着的会话时拒绝，不顶掉它的循环（force 放开）；
/// 那个会话的 agent 进程已经不在了才接管
pub fn start(name: &str, force: bool) -> Result<Started> {
    let me = Caller::now();
    let agent = me.proc;
    let mut st = read_state(name).unwrap_or(State { name: name.to_string(), ..Default::default() });
    if !force {
        if let Some(other) = foreign(&st, &me) {
            return Err(taken_locally(name, other, "它的后台心跳还在跑，不顶掉它"));
        }
    }
    stop_loop(&mut st)?;
    // 第一次心跳同步发：名字不在线、令牌不对、会话对不上、连不上，都直接报错
    Backend::open()?.agent_beat(name, false, st.session.as_deref())?;

    let exe = std::env::current_exe().map_err(|e| BoardError::usage(format!("找不到 board 自己的路径：{e}")))?;
    let mut cmd = Command::new(exe);
    cmd.args(["heartbeat", "_loop", &agent.map(|a| a.arg()).unwrap_or_else(|| "-".into())])
        .env("BOARD_AS", name)
        .env("BOARD_HEARTBEAT_SESSION", st.session.clone().unwrap_or_default())
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    let child = spawn_detached(&mut cmd).map_err(|e| BoardError::usage(format!("启动后台心跳失败：{e}")))?;
    let pid = child.id();
    let start = Procs::new().and_then(|mut ps| ps.get(pid)).map(|p| p.start).unwrap_or(0);
    // 接管：名字现在属于这个会话，循环记成新的这个
    if !me.owns(&st) || me.thread.is_some() {
        st.thread = me.thread;
    }
    st.agent = agent.map(|a| a.arg()).or(st.agent);
    st.heartbeat = Some(Proc { pid, start }.arg());
    st.stopped = None;
    write_state(&st)?;
    // 不等子进程：它在后台一直跑，start 立即返回
    drop(child);
    Ok(Started { loop_pid: pid, agent, interval: interval() })
}

/// 后台循环脱离当前终端和进程组：调用它的 shell 结束、agent 的工具调用超时被结束，都不会带走它
#[cfg(unix)]
pub(crate) fn spawn_detached(cmd: &mut Command) -> std::io::Result<std::process::Child> {
    use std::os::unix::process::CommandExt;
    cmd.process_group(0).spawn()
}

#[cfg(windows)]
pub(crate) fn spawn_detached(cmd: &mut Command) -> std::io::Result<std::process::Child> {
    use std::os::windows::io::AsRawHandle;
    use std::os::windows::process::CommandExt;
    const DETACHED_PROCESS: u32 = 0x0000_0008;
    const CREATE_NEW_PROCESS_GROUP: u32 = 0x0000_0200;
    const CREATE_BREAKAWAY_FROM_JOB: u32 = 0x0100_0000;
    const HANDLE_FLAG_INHERIT: u32 = 0x0000_0001;
    #[link(name = "kernel32")]
    extern "system" {
        fn SetHandleInformation(h: *mut std::ffi::c_void, mask: u32, flags: u32) -> i32;
    }
    // CreateProcess 会把所有可继承的句柄带给子进程。board 的标准输入输出通常是 agent 工具调用的管道（可继承），
    // 后台循环要是继承了它们，管道就一直不关，调用方等不到输出结束而卡住。start 马上就退出，这里把它们改成不可继承
    for h in [std::io::stdin().as_raw_handle(), std::io::stdout().as_raw_handle(), std::io::stderr().as_raw_handle()] {
        if !h.is_null() {
            unsafe { SetHandleInformation(h, HANDLE_FLAG_INHERIT, 0) };
        }
    }
    // 先尝试脱离 agent 工具调用所在的作业对象（作业结束时会结束里面所有进程）；作业不允许脱离时退回普通方式
    match cmd.creation_flags(DETACHED_PROCESS | CREATE_NEW_PROCESS_GROUP | CREATE_BREAKAWAY_FROM_JOB).spawn() {
        Ok(c) => Ok(c),
        Err(_) => cmd.creation_flags(DETACHED_PROCESS | CREATE_NEW_PROCESS_GROUP).spawn(),
    }
}

/// `board heartbeat stop`：返回发 final 时名字是否还在线（false：之前已经离线，重复执行）。
/// 名字属于本机另一个还活着的会话时拒绝：不停它的循环、不发 final（force 放开）
pub fn stop(name: &str, force: bool) -> Result<Option<AgentInfo>> {
    let mut st = read_state(name).unwrap_or(State { name: name.to_string(), ..Default::default() });
    if !force {
        if let Some(other) = foreign(&st, &Caller::now()) {
            return Err(taken_locally(name, other, "不停它的后台心跳，也不发 final"));
        }
    }
    stop_loop(&mut st)?;
    let out = match Backend::open()?.agent_beat(name, true, st.session.as_deref()) {
        Ok(info) => Ok(Some(info)),
        Err(e) if e.code == ErrorCode::NameOffline => Ok(None),
        Err(e) => Err(e),
    };
    // 名字已经离线（或本来就离线）：本机的记录没用了
    if out.is_ok() {
        remove_state(name);
    }
    out
}

/// `board heartbeat _loop <agent>`：后台循环，只由 start 启动
pub fn run_loop(name: &str, agent: Option<Proc>) {
    let me = std::process::id();
    let begun = Instant::now();
    let every = interval();
    let Ok(mut be) = Backend::open() else { return };
    let session = std::env::var("BOARD_HEARTBEAT_SESSION").ok().filter(|s| !s.trim().is_empty());
    let mut ps = Procs::new();
    // 还是不是自己在跑：状态里记的循环被清掉（stop）或换成了别的进程（重新 start）就停下。
    // 没有记录时：记着停的就是自己（stop 写的）马上停；否则是 start 还没写好 pid，宽限内接着等
    let mine = || {
        let st = read_state(name);
        match st.as_ref().and_then(|st| st.heartbeat()) {
            Some(p) => p.pid == me,
            None => {
                let stopped = st.as_ref().and_then(|st| st.stopped.as_deref()).and_then(Proc::parse);
                stopped.is_none_or(|p| p.pid != me) && begun.elapsed() < GRACE
            }
        }
    };
    let bye = || {
        if let Some(mut st) = read_state(name).filter(|st| st.heartbeat().is_some_and(|p| p.pid == me)) {
            st.heartbeat = None;
            let _ = write_state(&st);
        }
    };
    let mut next = Instant::now() + every;
    loop {
        std::thread::sleep(TICK);
        if !mine() {
            return;
        }
        if Instant::now() < next {
            continue;
        }
        // agent 不在了：不发 final，交给服务端判定名字离线、卡片心跳中断
        if let (Some(a), Some(ps)) = (agent, ps.as_mut()) {
            if !ps.alive(a) {
                return bye();
            }
        }
        match be.agent_beat(name, false, session.as_deref()) {
            Ok(_) => {}
            Err(e) if e.code == ErrorCode::Unreachable => {}
            Err(_) => return bye(),
        }
        next = Instant::now() + every;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[cfg(unix)]
    use std::os::unix::fs::PermissionsExt;

    #[test]
    fn parse_proc() {
        assert_eq!(Proc::parse("123 456\n"), Some(Proc { pid: 123, start: 456 }));
        assert_eq!(Proc::parse("123:456"), Some(Proc { pid: 123, start: 456 }));
        assert_eq!(Proc::parse("123"), Some(Proc { pid: 123, start: 0 }));
        assert_eq!(Proc::parse("-"), None);
        assert_eq!(Proc::parse("0"), None);
    }

    #[test]
    fn sessions_are_told_apart_by_process_and_thread() {
        let env = |pairs: &'static [(&str, &str)]| move |k: &str| pairs.iter().find(|(n, _)| *n == k).map(|(_, v)| v.to_string());
        assert_eq!(agent_session(env(&[("CODEX_THREAD_ID", "child"), ("CODEX_SESSION_ID", "root")])).as_deref(), Some("root"), "子代理和主会话是同一个");
        assert_eq!(agent_session(env(&[("CODEX_THREAD_ID", "root"), ("CODEX_SESSION_ID", " ")])).as_deref(), Some("root"), "旧版 Codex");
        assert_eq!(agent_session(env(&[("CLAUDE_CODE_SESSION_ID", "x")])), None);

        let st = |agent: Option<&str>, thread: Option<&str>| State { agent: agent.map(Into::into), thread: thread.map(Into::into), ..Default::default() };
        let me = |pid: Option<u32>, thread: Option<&str>| Caller { proc: pid.map(|pid| Proc { pid, start: 5 }), thread: thread.map(Into::into) };
        assert!(me(Some(1), Some("a")).owns(&st(Some("1:5"), Some("a"))));
        assert!(!me(Some(1), Some("b")).owns(&st(Some("1:5"), Some("a"))), "同一个进程里的另一个会话");
        assert!(!me(Some(2), Some("a")).owns(&st(Some("2:6"), Some("a"))), "进程号被复用");
        assert!(me(Some(1), Some("a")).owns(&st(Some("1:5"), None)), "旧版 board 写的记录");
        assert!(me(Some(1), None).owns(&st(Some("1:5"), None)), "不给会话号的 agent");
        assert!(me(None, None).owns(&st(None, None)));
        assert!(!me(None, Some("b")).owns(&st(None, Some("a"))), "认不出进程时也看会话号");
    }

    #[test]
    fn shell_names() {
        assert_eq!(base_name("/bin/zsh"), "zsh");
        assert_eq!(base_name("-bash"), "bash");
        assert_eq!(base_name(r"C:\Windows\System32\WindowsPowerShell\v1.0\PowerShell.EXE"), "powershell");
        assert_eq!(base_name("node"), "node");
    }

    #[test]
    fn finds_a_live_ancestor() {
        // 测试进程的祖先里总有一个不是 shell 的进程（cargo），而且它活着
        let a = agent_process().expect("应该能找到 agent 进程");
        assert_ne!(a.pid, std::process::id());
        assert!(Procs::new().unwrap().alive(a));
    }

    #[cfg(unix)]
    #[test]
    fn upgrades_the_existing_heartbeat_dir_in_place() {
        let tmp = tempfile::tempdir().unwrap();
        let old = tmp.path().join("board-heartbeat");
        std::fs::create_dir(&old).unwrap();
        std::fs::set_permissions(&old, std::fs::Permissions::from_mode(0o755)).unwrap();
        let state = State { name: "mbp/codex".into(), session: Some("old".into()), ..Default::default() };
        let file = old.join("mbp_codex.json");
        std::fs::write(&file, serde_json::to_vec(&state).unwrap()).unwrap();

        let dir = dir_at(tmp.path()).unwrap();
        assert_eq!(dir, old, "单用户机器升级后接着用原来的名字，读得到旧会话");
        assert_eq!(std::fs::metadata(&dir).unwrap().permissions().mode() & 0o777, 0o700);
        let restored: State = serde_json::from_str(&std::fs::read_to_string(file).unwrap()).unwrap();
        assert_eq!(restored, state);
    }

    #[cfg(unix)]
    #[test]
    fn occupied_shared_path_falls_back_to_the_uid_dir() {
        let tmp = tempfile::tempdir().unwrap();
        let primary = tmp.path().join("board-heartbeat");
        std::fs::write(&primary, b"not ours").unwrap();

        let dir = dir_at(tmp.path()).unwrap();
        let uid = unsafe { libc::geteuid() };
        assert_eq!(dir, tmp.path().join(format!("board-heartbeat-{uid}")));
        assert_eq!(std::fs::metadata(&dir).unwrap().permissions().mode() & 0o777, 0o700);
        assert_eq!(std::fs::read(&primary).unwrap(), b"not ours", "不能用也不能改占着固定名字的路径");
    }
}
