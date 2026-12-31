//! 数据从哪来：Board 服务端（PRD §9）。
//!
//! 服务端地址和访问令牌：环境变量 `BOARD_URL` / `BOARD_TOKEN` 优先，其次是 `board login` 写的
//! `~/.board/config.toml`（见 config.rs）。CLI 通过 HTTP API 读写白板，规则在服务端执行，
//! 被拒绝时服务端返回同样的错误码，这里原样还原。没有配置时直接报 `NOT_LOGGED_IN`，不会去读写本机的数据库文件。

use crate::attach::LocalFile;
use crate::config::{self, Conn};
use board_core::*;
use serde::de::DeserializeOwned;
use serde_json::{json, Value};
use std::collections::BTreeMap;
use std::time::Duration;

pub use crate::config::env;

/// 还没登录时的提示
const LOGIN_HINT: &str = "运行 board login --url <服务端地址> --token <令牌>（令牌在界面「Agent → 访问令牌」新建）";

/// 普通命令的请求超时：一个请求最多等 30 秒
const COMMAND_TIMEOUT: Duration = Duration::from_secs(30);
/// board host 的请求超时：主循环上的上报、开始派发、日志上传最多等 10 秒，不能被一个慢请求卡住 30 秒
const HOST_TIMEOUT: Duration = Duration::from_secs(10);

/// 传附件（上传、下载）按这个速度（字节/秒）在请求超时之外再加时间：100 MB 加 400 秒
const FILE_RATE: u64 = 256 * 1024;
/// 旧服务端（`GET /api/health` 里没有 `maxFileBytes`）写死的附件上限
const OLD_SERVER_MAX_FILE: usize = 10 * 1024 * 1024;

/// 一条命令要白板快照里的多少：每条命令都先取一次快照，取多了就慢——
/// 终点状态攒了几百张卡的白板，全量快照有几百 KB，而大多数命令只用得到工作流
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Want {
    /// 只要工作流、每个状态的张数、仓库和集成分支：`GET /api/board?brief=1`，不带卡片和事件。
    /// 旧服务端不认 `brief`，照常返回带卡片的快照，结果一样、只是没省下流量
    Brief,
    /// 还要卡片，终点状态只带最近的 `FINAL_RECENT` 张（省略了几张记在 `omitted` 里）
    Recent,
    /// 全部卡片：`GET /api/board?full=1`
    Full,
}

/// 这条命令要快照里的多少。只有 `ls` 用得到卡片：没写 `--column` 时列全部（终点状态也要全），
/// 写了时先取最近的，那个状态有被省略的再取全量（见 main.rs 的 `ls`）
pub fn want_of(sub: &str, has_column: bool) -> Want {
    match sub {
        "ls" if has_column => Want::Recent,
        "ls" => Want::Full,
        _ => Want::Brief,
    }
}

/// 这条命令的输出用不用得到标签（名称、是否优先）：用不到就不取工作区。
/// `--json` 的卡片都带标签名；文字输出里只有下面几条命令会写标签，`flow` 两种输出都不写
pub fn needs_labels(sub: &str, json: bool) -> bool {
    matches!(sub, "ls" | "show" | "new" | "start" | "claim" | "next" | "label" | "labels") || (json && sub != "flow")
}

/// 一块白板上命令需要的数据
pub struct BoardData {
    pub path: String,
    pub flow: Flow,
    /// 项目设置的代码仓库地址、集成分支（空表示没设；PRD §4）
    pub repo: String,
    pub branch: String,
    /// 按工作流和状态内顺序排列（「未整理」在最前）；`Want::Brief` 时为空，`Want::Recent` 时终点状态只有最近的几张
    pub cards: Vec<Card>,
    /// 每个状态的张数（含快照里省略的）
    pub counts: BTreeMap<String, usize>,
    /// 终点状态里被省略的张数（`Want::Full` 时为空）
    pub omitted: BTreeMap<String, usize>,
    /// 白板所属项目的标签；没要（`with_labels` 为 false）时为空
    pub labels: Vec<Label>,
    pub now: i64,
}

/// 画一张卡的输出要的白板信息：卡片命令、读一张卡的返回里顺带的（新服务端，见 `CardResp`），
/// 没有时再取一次白板快照（旧服务端）
pub struct View {
    pub path: String,
    pub flow: Flow,
    pub repo: String,
    pub branch: String,
    /// 卡片带的标签所在项目的标签（卡片没有标签时可能为空）
    pub labels: Vec<Label>,
    pub now: i64,
}

pub struct Backend(Remote);

impl Backend {
    pub fn open() -> Result<Backend> {
        Self::open_with_timeout(COMMAND_TIMEOUT)
    }

    /// board host、`board wait` 用的连接：请求超时降到 10 秒（普通命令仍用 30 秒）
    pub fn open_host() -> Result<Backend> {
        Self::open_with_timeout(HOST_TIMEOUT)
    }

    /// 同一地址、令牌、请求超时的新连接，不和原来的共用连接池（见 [`Remote::fresh`]）
    pub fn fresh(&self) -> Backend {
        Backend(self.0.fresh())
    }

    fn open_with_timeout(timeout: Duration) -> Result<Backend> {
        // 派发的配置文件里有 `[agent_env]` 时先补上 `BOARD_*`：agent 可能把环境变量过滤掉了（见 config::from_agent_env）
        let conn = Conn::resolve_for_agent()?;
        let Some((url, url_src)) = conn.url else {
            return Err(BoardError::new(ErrorCode::NotLoggedIn, format!("还没有登录：{LOGIN_HINT}")));
        };
        let Some((token, _)) = conn.token else {
            return Err(BoardError::new(
                ErrorCode::NotLoggedIn,
                format!("有服务端地址（{url}）但没有访问令牌：运行 board login（令牌在界面「Agent → 访问令牌」新建）"),
            ));
        };
        Ok(Backend(Remote::with_timeout(&url, &token, timeout).map_err(|e| {
            BoardError::new(e.code, format!("{}（来自{}）", e.message, config::origin(url_src, "BOARD_URL")))
        })?))
    }

    /// `board help` 里「数据」一行
    pub fn describe() -> String {
        match Conn::resolve_for_agent() {
            // 地址是从派发的配置文件（`[agent_env]`）补来的时说清楚，只补了别的变量时照旧按环境变量、配置文件说（见 config::describe）
            Ok(Conn { url: Some((url, src)), filled, .. }) => config::describe(&url, src, &filled),
            Ok(_) => format!("还没有登录：{LOGIN_HINT}"),
            Err(e) => e.message,
        }
    }

    /// `board check --as <名字>`
    /// 同时要一个会话标识（新版服务端返回在 `session` 里；旧版服务端不认这个字段，返回里没有）。
    /// 带上本机的机器名（`[host] name`）：服务端记下这个会话在哪台机器上，「可视化」里坐进那台机器的房间
    pub fn check(&mut self, name: &str) -> Result<AgentInfo> {
        let mut body = json!({ "name": name, "session": true });
        if let Some(h) = crate::config::host_name() {
            body["host"] = json!(h);
        }
        self.0.post("/api/agents/check", body)
    }

    /// `board check --agent <标识>`：不带名字，服务端按这台机器（`host` 是 `[host] name`，空时按令牌认）、
    /// 这个 agent 的设置生成名字（`<机器名>/<模型名>-<强度>`，占用时加序号），返回在 `name` 里
    pub fn check_generated(&mut self, agent: &str, host: Option<&str>) -> Result<AgentInfo> {
        let mut body = json!({ "agent": agent, "session": true });
        if let Some(h) = host {
            body["host"] = json!(h);
        }
        self.0.post("/api/agents/check", body)
    }

    /// 这个令牌是哪台在线机器用的：`GET /api/hosts/mine`，返回那台机器（没有时为空）。
    /// `board check --agent <标识>` 收到旧服务端（不认 `agent`，报 `NO_IDENTITY`）时用它自己拼名字
    pub fn my_host(&mut self) -> Result<Option<HostInfo>> {
        self.0.get("/api/hosts/mine", &[])
    }

    /// `board next`：board host 启动的会话接着做下一张
    pub fn next(&mut self, name: &str) -> Result<CardResp> {
        self.0.post("/api/agents/next", json!({ "name": name }))
    }

    /// agent 级心跳 `board beat [--final]`
    /// session：check 时拿到的会话标识（本机状态文件里的）；没有时不带
    pub fn agent_beat(&mut self, name: &str, done: bool, session: Option<&str>) -> Result<AgentInfo> {
        let mut body = json!({ "name": name, "final": done });
        if let Some(s) = session {
            body["session"] = json!(s);
        }
        self.0.post("/api/agents/beat", body)
    }

    /// 在线的名字（`GET /api/agents`）：`board base` 判断别的会话留下的 worktree 是不是空闲用
    pub fn online(&mut self) -> Result<Vec<String>> {
        Ok(self.0.get::<Vec<AgentInfo>>("/api/agents", &[])?.into_iter().map(|a| a.name).collect())
    }

    pub fn workspace(&mut self) -> Result<Workspace> {
        self.0.get("/api/workspace", &[])
    }

    /// 白板所属项目的标签，从工作区里取（`GET /api/workspace`）：旧服务端的快照不带标签时用
    pub fn labels(&mut self, path: &str) -> Result<Vec<Label>> {
        let project = path.split('/').next().unwrap_or_default();
        let ws = self.workspace()?;
        Ok(ws.projects.into_iter().find(|p| p.key == project).map(|p| p.labels).unwrap_or_default())
    }

    /// 取一块白板。`want`：要快照里的多少；`with_labels`：要不要项目的标签（`needs_labels`）——
    /// 新服务端随快照一起返回（`labels=1`），旧服务端的快照里没有，再取一次工作区
    pub fn board(&mut self, raw: &str, want: Want, with_labels: bool) -> Result<BoardData> {
        let mut query = vec![("path", raw)];
        match want {
            Want::Brief => query.push(("brief", "1")),
            Want::Recent => {}
            Want::Full => query.push(("full", "1")),
        }
        if with_labels {
            query.push(("labels", "1"));
        }
        let mut snap: BoardSnapshot = self.0.get("/api/board", &query)?;
        let labels = match snap.labels.take() {
            Some(l) => l,
            None if with_labels => self.labels(&snap.path)?,
            None => vec![],
        };
        let mut counts: BTreeMap<String, usize> = snap.cols.iter().map(|(k, ids)| (k.clone(), ids.len())).collect();
        for (k, n) in &snap.omitted {
            *counts.entry(k.clone()).or_insert(0) += n;
        }
        // ls 的顺序：未整理，再按工作流顺序，状态内按位置
        let mut order: Vec<String> = vec![INBOX.to_string()];
        order.extend(snap.statuses.iter().map(|s| s.key.clone()));
        order.extend(snap.cols.keys().filter(|k| !order.contains(k)).cloned().collect::<Vec<_>>());
        let mut cards = vec![];
        for col in &order {
            for id in snap.cols.get(col).into_iter().flatten() {
                if let Some(c) = snap.cards.remove(id) {
                    cards.push(c);
                }
            }
        }
        Ok(BoardData {
            path: snap.path,
            flow: Flow(snap.statuses),
            repo: snap.repo,
            branch: snap.branch,
            cards,
            counts,
            omitted: snap.omitted,
            labels,
            now: snap.now,
        })
    }

    /// 一张卡（`path` 可以只写项目标识）。新服务端的返回里带着白板信息（`board`），见 [`Backend::view`]
    pub fn card(&mut self, path: &str, id: i64) -> Result<CardResp> {
        self.0.get("/api/card", &[("path", path), ("id", &id.to_string())])
    }

    /// 画这张卡的输出要的白板信息：返回里带着就用它（一个请求做完），旧服务端的返回里没有时再取一次快照。
    /// `with_labels`：旧服务端时要不要标签（`needs_labels`，卡片没有标签时不用）
    pub fn view(&mut self, raw: &str, r: &CardResp, with_labels: bool) -> Result<View> {
        if let Some(b) = &r.board {
            return Ok(View {
                path: b.path.clone(),
                flow: Flow(b.statuses.clone()),
                repo: b.repo.clone(),
                branch: b.branch.clone(),
                labels: b.labels.clone(),
                now: b.now,
            });
        }
        let d = self.board(raw, Want::Brief, with_labels && !r.card.labels.is_empty())?;
        Ok(View { path: d.path, flow: d.flow, repo: d.repo, branch: d.branch, labels: d.labels, now: d.now })
    }

    /// `board search "<文字>" [--limit <条数>]`：跨白板搜卡片（不需要白板）
    pub fn search(&mut self, q: &str, limit: usize) -> Result<Vec<SearchHit>> {
        self.0.get("/api/search", &[("q", q), ("limit", &limit.to_string())])
    }

    /// 单个附件的大小上限（字节）：服务端配置的，上传前在本地按它检查（`GET /api/health`，不需要登录）。
    /// 旧服务端的返回里没有这一项：它的上限写死是 10 MB
    pub fn max_file(&self) -> Result<usize> {
        let v: Value = self.0.get("/api/health", &[])?;
        Ok(v["maxFileBytes"].as_u64().map_or(OLD_SERVER_MAX_FILE, |n| n as usize))
    }

    /// 上传附件到卡片
    pub fn attach(&mut self, path: &str, id: i64, actor: &Actor, f: &LocalFile) -> Result<Attachment> {
        let id = id.to_string();
        self.0.upload(&[("board", path), ("card", &id), ("name", &f.name), ("as", &actor.name)], f)
    }

    /// 上传附件，先不归到卡片：新建卡片时描述里引用到它，服务端就归到这张卡片（24 小时没被引用的会被清理）
    pub fn upload_unbound(&mut self, path: &str, actor: &Actor, f: &LocalFile) -> Result<Attachment> {
        self.0.upload(&[("board", path), ("name", &f.name), ("as", &actor.name)], f)
    }

    /// 读取附件内容，边收边写进 `to`
    pub fn download(&mut self, a: &Attachment, to: &mut impl std::io::Write) -> Result<()> {
        self.0.download(&a.url, a.size.max(0) as u64, to)
    }

    /// 连接服务端用的地址和令牌（board host 启动 agent 时放进环境变量）
    pub fn remote(&self) -> &Remote {
        &self.0
    }

    /// `board dispatch <ID> --host <机器名> | --any [--agent <标识>]`（host 为空 = 任意机器，服务端挑）
    /// 不带 agent 时总带上角色：空字符串表示「用按规则会交给的角色，规则都没命中时报错」（旧版服务端不认这一项，用机器的默认 agent）
    #[allow(clippy::too_many_arguments)]
    pub fn dispatch(&mut self, path: &str, card: i64, host: &str, agent: Option<&str>, profile: Option<&str>, join: bool, who: Option<&str>) -> Result<Dispatch> {
        let profile = if agent.is_some() { profile } else { Some(profile.unwrap_or("")) };
        self.0.post("/api/dispatches", json!({ "board": path, "card": card, "host": host, "agent": agent, "profile": profile, "join": join, "as": who }))
    }

    /// `board dispatch <ID> --move --host <机器名> | --any`：改派一条还在排队的派发（host 为空 = 交给任意机器）
    pub fn move_dispatch(&mut self, path: &str, card: i64, host: &str, agent: Option<&str>, profile: Option<&str>, who: Option<&str>) -> Result<Dispatch> {
        self.0.post("/api/dispatches/move", json!({ "board": path, "card": card, "host": host, "agent": agent, "profile": profile, "as": who }))
    }

    /// `board dispatch <ID> --cancel [--id <派发编号>]`：取消排队中的派发，或停止正在跑的派发；加入协作的要写派发编号
    pub fn cancel_dispatch(&mut self, path: &str, card: i64, id: Option<i64>, who: Option<&str>) -> Result<Dispatch> {
        self.0.post("/api/dispatches/cancel", json!({ "board": path, "card": card, "id": id, "as": who }))
    }

    /// `board host rename <新机器名>`：把这台机器的记录改名（设置和历史派发记录保留）
    pub fn host_rename(&mut self, from: &str, to: &str) -> Result<HostInfo> {
        self.0.post(&format!("/api/hosts/{}/rename", from), json!({ "name": to }))
    }

    pub fn exec(&mut self, path: &str, actor: &Actor, cmd: Cmd) -> Result<CardDetail> {
        self.exec_full(path, actor, cmd).map(|r| r.detail)
    }

    /// 同 [`Backend::exec`]，连同返回里的白板信息（`path` 可以只写项目标识）
    pub fn exec_full(&mut self, path: &str, actor: &Actor, cmd: Cmd) -> Result<CardResp> {
        let mut body = cmd_json(&cmd);
        body["board"] = json!(path);
        body["as"] = json!(actor.name);
        self.0.post("/api/cmd", body)
    }
}

/// 卡片命令的 JSON（与界面发给服务端的格式相同）。
///
/// CLI 只构造这里列出的命令；回复并移动、改评论、删评论、释放、删除、恢复、永久删除、合并、标为已读、复制为新卡片
/// 只有界面会发，CLI 不构造，所以在这里是 `unreachable!`（漏一个会在编译时报出来，不会漏发请求）
fn cmd_json(cmd: &Cmd) -> Value {
    match cmd {
        Cmd::New { title, body, column, top, labels, from } => {
            let mut v = json!({ "op": "new", "title": title, "body": body, "column": column, "top": top, "labels": labels });
            // 旧服务端不认 from：只在用到时带上
            if let Some(f) = from {
                v["from"] = json!(f);
            }
            v
        }
        Cmd::Edit { id, title, body } => json!({ "op": "edit", "id": id, "title": title, "body": body }),
        Cmd::Move { id, column, top, index, .. } => json!({ "op": "move", "id": id, "column": column, "top": top, "index": index }),
        Cmd::Claim { id } => json!({ "op": "claim", "id": id }),
        Cmd::Comment { id, text } => json!({ "op": "comment", "id": id, "text": text }),
        Cmd::Label { id, add, remove } => json!({ "op": "label", "id": id, "add": add, "remove": remove }),
        Cmd::Beat { id, done } => json!({ "op": "beat", "id": id, "final": done }),
        Cmd::Submit { id, text } => json!({ "op": "submit", "id": id, "text": text }),
        Cmd::GiveUp { id, text } => json!({ "op": "giveup", "id": id, "text": text }),
        Cmd::Reply { .. }
        | Cmd::EditComment { .. }
        | Cmd::DeleteComment { .. }
        | Cmd::Release { .. }
        | Cmd::Delete { .. }
        | Cmd::Restore { .. }
        | Cmd::Purge { .. }
        | Cmd::Merge { .. }
        | Cmd::Seen { .. }
        | Cmd::Later { .. }
        | Cmd::Unsplit { .. }
        | Cmd::Lock { .. }
        | Cmd::Copy { .. } => unreachable!("CLI 不构造这条命令"),
    }
}

/* ------------------------------ 服务端 ------------------------------ */

#[derive(Clone)]
pub struct Remote {
    url: String,
    token: String,
    agent: ureq::Agent,
}

/// 实时推送的一行读不到数据最多等多久：服务端每 15 秒发一次保活，超过这个时间算断开
const STREAM_READ: Duration = Duration::from_secs(45);

/// 服务端地址要以 http:// 或 https:// 开头
pub fn is_http(url: &str) -> bool {
    url.starts_with("https://") || url.starts_with("http://")
}

/// 读写白板用的 HTTP 客户端（每个都有自己的连接池）；`timeout` 为空表示不限
fn http_agent(timeout: Option<Duration>) -> ureq::Agent {
    ureq::Agent::config_builder()
        .timeout_global(timeout)
        .http_status_as_error(false)
        .user_agent(concat!("board-cli/", env!("CARGO_PKG_VERSION")))
        .build()
        .into()
}

impl Remote {
    pub fn new(url: &str, token: &str) -> Result<Remote> {
        Self::with_timeout(url, token, COMMAND_TIMEOUT)
    }

    pub fn with_timeout(url: &str, token: &str, timeout: Duration) -> Result<Remote> {
        let url = url.trim_end_matches('/').to_string();
        if !is_http(&url) {
            return Err(BoardError::usage(format!("服务端地址需要以 https:// 或 http:// 开头：{url}")));
        }
        let token = token.to_string();
        // 0 秒在 ureq 里是「不限」，不是「立刻超时」：调用方给了 0 就不设超时
        let timeout = Some(timeout).filter(|t| !t.is_zero());
        Ok(Remote { url, token, agent: http_agent(timeout) })
    }

    /// 同一地址、令牌、请求超时的新连接：新建 `ureq::Agent`，不和原来的（以及它的克隆）共用连接池。
    /// board host 连续连不上服务端时用它换掉旧的（#765）：服务端切换、代理链路切换、长连接半失效之后，
    /// 旧客户端可能一直超时，重新建池的马上恢复
    pub fn fresh(&self) -> Remote {
        Remote { url: self.url.clone(), token: self.token.clone(), agent: http_agent(self.agent.config().timeouts().global) }
    }

    pub fn delete<T: DeserializeOwned>(&self, path: &str) -> Result<T> {
        let res = self.agent.delete(format!("{}{path}", self.url)).header("authorization", format!("Bearer {}", self.token)).call();
        self.handle(res)
    }

    pub fn get<T: DeserializeOwned>(&self, path: &str, query: &[(&str, &str)]) -> Result<T> {
        let mut req = self.agent.get(format!("{}{path}", self.url)).header("authorization", format!("Bearer {}", self.token));
        for (k, v) in query {
            req = req.query(*k, *v);
        }
        self.handle(req.call())
    }

    pub fn url(&self) -> &str {
        &self.url
    }

    /// 建这个连接时给的请求超时（0 秒等于不限，见 `with_timeout`）；只有测试看它
    #[cfg(test)]
    fn timeout(&self) -> Option<Duration> {
        self.agent.config().timeouts().global
    }

    pub fn token(&self) -> &str {
        &self.token
    }

    /// 订阅实时推送 `GET /api/stream`：每收到一条 `data:` 调用一次 on_data。连接断开（或 45 秒没有任何数据）时返回
    pub fn stream(&self, mut on_data: impl FnMut(&str)) -> Result<()> {
        use std::io::BufRead;
        let agent: ureq::Agent = ureq::Agent::config_builder()
            .timeout_connect(Some(Duration::from_secs(10)))
            .timeout_recv_response(Some(Duration::from_secs(30)))
            .timeout_per_read(Some(STREAM_READ))
            .http_status_as_error(false)
            .user_agent(concat!("board-cli/", env!("CARGO_PKG_VERSION")))
            .build()
            .into();
        let res = agent.get(format!("{}/api/stream", self.url)).header("authorization", format!("Bearer {}", self.token)).call();
        let res = res.map_err(|e| BoardError::new(ErrorCode::Unreachable, format!("连不上 {}：{e}", self.url)))?;
        if !res.status().is_success() {
            return self.fail(res);
        }
        let reader = std::io::BufReader::new(res.into_body().into_reader());
        for line in reader.lines() {
            let line = line.map_err(|e| BoardError::new(ErrorCode::Unreachable, format!("实时推送断开：{e}")))?;
            if let Some(data) = line.strip_prefix("data:") {
                on_data(data.trim());
            }
        }
        Ok(())
    }

    pub fn post<T: DeserializeOwned>(&self, path: &str, body: Value) -> Result<T> {
        let req = self.agent.post(format!("{}{path}", self.url)).header("authorization", format!("Bearer {}", self.token));
        self.handle(req.send_json(body))
    }

    /// 传这么大的附件最多等多久：请求超时之外，按每秒 [`FILE_RATE`] 字节再加时间；没有请求超时的照旧不限
    fn file_timeout(&self, size: u64) -> Option<Duration> {
        self.agent.config().timeouts().global.map(|t| t + Duration::from_secs(size / FILE_RATE))
    }

    /// 上传附件：请求体是文件内容，从磁盘边读边发（带 Content-Length，服务端不用收就知道多大）
    fn upload(&self, query: &[(&str, &str)], f: &LocalFile) -> Result<Attachment> {
        let mut req = self
            .agent
            .post(format!("{}/api/files", self.url))
            .config()
            .timeout_global(self.file_timeout(f.size))
            .build()
            .header("authorization", format!("Bearer {}", self.token));
        for (k, v) in query {
            req = req.query(*k, *v);
        }
        self.handle(req.send(&f.file))
    }

    /// 读取附件内容（地址是服务端给的 /api/files/<id>，`size` 是附件记录里的大小），边收边写进 `to`；收到的大小不对时报错
    fn download(&self, path: &str, size: u64, to: &mut impl std::io::Write) -> Result<()> {
        let res = self
            .agent
            .get(format!("{}{path}", self.url))
            .config()
            .timeout_global(self.file_timeout(size))
            .build()
            // 不要压缩：压过的 ZIP 再压会变大，超过下面的 limit；大小也能对着 Content-Length 核对
            .header("accept-encoding", "identity")
            .header("authorization", format!("Bearer {}", self.token))
            .call();
        let mut res = res.map_err(|e| BoardError::new(ErrorCode::Unreachable, format!("连不上 {}：{e}", self.url)))?;
        if !res.status().is_success() {
            return self.fail(res);
        }
        let failed = |e: String| BoardError::new(ErrorCode::Unreachable, format!("下载 {path} 失败：{e}"));
        let mut body = res.body_mut().with_config().limit(size + 1024).reader();
        let mut buf = vec![0u8; 64 * 1024];
        let mut got = 0u64;
        loop {
            let n = match std::io::Read::read(&mut body, &mut buf) {
                Ok(0) => break,
                Ok(n) => n,
                Err(e) if e.kind() == std::io::ErrorKind::Interrupted => continue,
                Err(e) => return Err(failed(e.to_string())),
            };
            to.write_all(&buf[..n]).map_err(|e| BoardError::usage(format!("写入 {path} 的内容失败：{e}")))?;
            got += n as u64;
        }
        if got != size {
            return Err(failed(format!("应该有 {size} 字节，只收到 {got} 字节")));
        }
        Ok(())
    }

    fn handle<T: DeserializeOwned>(&self, res: std::result::Result<ureq::http::Response<ureq::Body>, ureq::Error>) -> Result<T> {
        let mut res = res.map_err(|e| BoardError::new(ErrorCode::Unreachable, format!("连不上 {}：{e}", self.url)))?;
        if !res.status().is_success() {
            return self.fail(res);
        }
        let text = res
            .body_mut()
            .read_to_string()
            .map_err(|e| BoardError::new(ErrorCode::Unreachable, format!("读取 {} 的响应失败：{e}", self.url)))?;
        serde_json::from_str(&text).map_err(|e| BoardError::new(ErrorCode::Internal, format!("服务端返回的数据无法解析：{e}")))
    }

    /// 服务端拒绝时还原错误码
    fn fail<T>(&self, mut res: ureq::http::Response<ureq::Body>) -> Result<T> {
        let status = res.status();
        let text = res.body_mut().read_to_string().unwrap_or_default();
        // 服务端的拒绝：{"error": {"code", "message", "detail"}}
        let v: Value = serde_json::from_str(&text).unwrap_or(Value::Null);
        let e = &v["error"];
        match e["code"].as_str().and_then(ErrorCode::parse) {
            Some(code) => {
                let mut err = BoardError::new(code, e["message"].as_str().unwrap_or(code.message()));
                if !e["detail"].is_null() {
                    err = err.with_detail(e["detail"].clone());
                }
                Err(err)
            }
            // 请求体超过上限，多半是反向代理拦下的（附件大小上传前已经按服务端的上限检查过）：重试没有用
            None if status.as_u16() == 413 => Err(BoardError::usage(format!(
                "{} 返回 HTTP 413：请求太大，前面的反向代理可能限制了请求体大小，要调到不小于附件上限",
                self.url
            ))),
            // 不是 Board 的响应（例如反向代理返回 502）
            None => Err(BoardError::new(ErrorCode::Unreachable, format!("{} 返回 HTTP {status}", self.url))),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    // 测试不连服务端：只建连接，看它带上的是哪种请求超时
    fn timeout_of(be: fn(&str, &str, Duration) -> Result<Remote>, t: Duration) -> Option<Duration> {
        be("http://127.0.0.1:1", "token", t).unwrap().timeout()
    }

    // board host 的请求最多等 10 秒，普通命令 30 秒：主循环上的上报不能被一个慢请求卡住
    #[test]
    fn host_uses_short_timeout_commands_keep_long_one() {
        assert_eq!(timeout_of(Remote::with_timeout, HOST_TIMEOUT), Some(Duration::from_secs(10)));
        assert_eq!(timeout_of(Remote::with_timeout, COMMAND_TIMEOUT), Some(Duration::from_secs(30)));
    }

    /// 只有 ls 取卡片：不写 --column 取全量，写了先取最近的；其他先取白板的命令只取工作流。
    /// 读写一张卡的命令（show、edit、move、claim、next、comment、beat、files、start、submit、giveup、hold）不先取白板：
    /// 白板信息在返回里（旧服务端时补取的也是 Brief）
    #[test]
    fn only_ls_wants_cards() {
        assert_eq!(want_of("ls", false), Want::Full);
        assert_eq!(want_of("ls", true), Want::Recent);
        for sub in ["flow", "new", "label", "labels", "attach"] {
            assert_eq!(want_of(sub, false), Want::Brief, "{sub}");
        }
    }

    /// 文字输出里写标签的命令和所有 --json 输出（flow 除外）才取标签。读写一张卡的命令只在旧服务端补取快照、
    /// 卡片又带着标签时看它（新服务端在返回里带上标签）
    #[test]
    fn labels_only_when_the_output_shows_them() {
        for sub in ["ls", "show", "new", "start", "claim", "next", "label", "labels"] {
            assert!(needs_labels(sub, false), "{sub}");
        }
        for sub in ["flow", "edit", "move", "comment", "beat", "attach", "files", "submit", "giveup"] {
            assert!(!needs_labels(sub, false), "{sub}");
        }
        for sub in ["edit", "move", "comment", "beat", "attach", "files"] {
            assert!(needs_labels(sub, true), "{sub} --json");
        }
        assert!(!needs_labels("flow", true));
    }

    // 0 秒在 ureq 里是「不限」：不能把「没给超时」变成「立刻超时」
    #[test]
    fn file_timeout_grows_with_size() {
        let r = Remote::with_timeout("http://127.0.0.1:1", "token", COMMAND_TIMEOUT).unwrap();
        assert_eq!(r.file_timeout(1000), Some(COMMAND_TIMEOUT), "小文件和普通命令一样");
        assert_eq!(r.file_timeout(100 * 1024 * 1024), Some(COMMAND_TIMEOUT + Duration::from_secs(400)));
        assert_eq!(Remote::with_timeout("http://127.0.0.1:1", "token", Duration::ZERO).unwrap().file_timeout(1000), None);
    }

    #[test]
    fn zero_timeout_means_no_limit() {
        assert_eq!(timeout_of(Remote::with_timeout, Duration::ZERO), None);
    }

    /// 本机的一个最小 HTTP 服务端：每个请求都答 `{}`、保持连接；返回地址和接受过的连接数
    fn keepalive_server() -> (String, std::sync::Arc<std::sync::atomic::AtomicUsize>) {
        use std::io::{BufRead, BufReader, Write};
        use std::sync::atomic::{AtomicUsize, Ordering};
        let l = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("http://{}", l.local_addr().unwrap());
        let conns = std::sync::Arc::new(AtomicUsize::new(0));
        let n = conns.clone();
        std::thread::spawn(move || {
            for s in l.incoming() {
                let Ok(mut s) = s else { continue };
                n.fetch_add(1, Ordering::SeqCst);
                std::thread::spawn(move || {
                    let mut r = BufReader::new(s.try_clone().unwrap());
                    let mut line = String::new();
                    loop {
                        // 读完一个请求头（GET 没有请求体）再答，连接留着给下一个请求
                        loop {
                            line.clear();
                            if r.read_line(&mut line).unwrap_or(0) == 0 {
                                return;
                            }
                            if line == "\r\n" {
                                break;
                            }
                        }
                        let ok = "HTTP/1.1 200 OK\r\ncontent-type: application/json\r\ncontent-length: 2\r\n\r\n{}";
                        if s.write_all(ok.as_bytes()).is_err() {
                            return;
                        }
                    }
                });
            }
        });
        (url, conns)
    }

    /// 重建连接（#765）：地址、令牌、请求超时和原来的一样，但不用原来连接池里的连接——
    /// 旧连接半失效时，新客户端重新连一次服务端
    #[test]
    fn fresh_keeps_url_token_timeout_but_not_the_pool() {
        use std::sync::atomic::Ordering;
        let (url, conns) = keepalive_server();
        let old = Remote::with_timeout(&url, "tok", HOST_TIMEOUT).unwrap();
        let _: Value = old.get("/a", &[]).unwrap();
        let _: Value = old.get("/b", &[]).unwrap();
        assert_eq!(conns.load(Ordering::SeqCst), 1, "同一个客户端复用连接池里的连接");
        // 克隆共用连接池：board host 后台任务拿的是克隆，换掉的是 Host 自己那一个
        let _: Value = old.clone().get("/c", &[]).unwrap();
        assert_eq!(conns.load(Ordering::SeqCst), 1);

        let new = Backend(old.clone()).fresh();
        let new = new.remote();
        assert_eq!((new.url(), new.token(), new.timeout()), (old.url(), old.token(), Some(HOST_TIMEOUT)));
        let _: Value = new.get("/d", &[]).unwrap();
        assert_eq!(conns.load(Ordering::SeqCst), 2, "新客户端不用旧连接池，重新连服务端");
        let _: Value = new.get("/e", &[]).unwrap();
        assert_eq!(conns.load(Ordering::SeqCst), 2, "之后复用自己的连接");
        // 不限超时的连接重建后仍然不限
        assert_eq!(Remote::with_timeout(&url, "tok", Duration::ZERO).unwrap().fresh().timeout(), None);
    }
}
