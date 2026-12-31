//! Board 服务：界面和远程模式的 CLI 都通过它读写白板。
//!
//! - 身份（`auth`）：所有 `/api/*` 都要登录（GitHub 会话 Cookie）或带访问令牌，只有 `/api/health` 例外
//!   （它返回版本和提交号，部署后用来核对线上版本）；
//!   本机模式（`--local`）只接受本机访问，不需要登录
//! - `GET /api/workspace`、`/api/board`、`/api/card`：快照；`GET /api/events`：按游标向前翻页取动态
//! - `POST /api/cmd`：卡片命令（与 CLI 走同一个规则引擎）。带令牌的请求按 agent 执行，名字取请求里的 `as`，
//!   名字必须在线（先 `POST /api/agents/check`，之后每 10 秒 `POST /api/agents/beat`），否则 `NAME_OFFLINE`
//! - `POST /api/cards/batch`：界面批量移动、稍后再做和回收站操作（仅人）；一个写事务，单卡失败互不影响
//! - `POST /api/agents/check`、`/api/agents/beat`、`GET /api/agents`：agent 名字与 agent 级心跳（`agents`）
//! - `POST /api/files`、`GET /api/files/{id}`：卡片附件（上传、读取）
//! - `GET /api/me`、`POST /api/auth/logout`、`/api/tokens`：账号与访问令牌
//! - `/auth/github`、`/auth/github/callback`：GitHub 登录
//! - `GET /install.sh`、`/install.ps1`：命令行版 board 的安装脚本，不需要登录（`install`）
//! - `/api/skills`：skills 共用库（列出、取内容、上传、删除；`skills`）
//! - `/api/mcp`：MCP 服务器共用配置（打码列表和增删改只给界面；`/api/hosts/{名字}/mcp` 给 board host 原文，只给这台机器上报时用的令牌；`mcp`）
//! - `/api/env`：共用环境变量（打码列表和增删改只给界面；`/api/hosts/{名字}/env?project=<项目>` 给 board host 这个项目派发时带上的原文，只给这台机器上报时用的令牌；`envvars`）
//! - `/api/providers`：模型供应商共用配置（打码列表和增删改只给界面；`/api/hosts/{名字}/providers` 给 board host 原文，只给这台机器上报时用的令牌；`providers`）
//! - `/api/prompts`：新建卡片的快捷提示词，整个服务器一份（读整列、整列保存，只给界面；`prompts`）
//! - `/api/git`：Git 凭据共用配置（同上：令牌打码的列表和修改只给界面；`/api/hosts/{名字}/git` 给 board host 原文；`gitcred`）
//! - 项目 / 白板 / 标签（增删改、拖拽排序 `PUT /api/labels/order`、批量打标签 `POST /api/labels/batch`）
//! - 工作流：`/api/flow/{项目}/{白板}`（新增状态、调整顺序）、`…/layout`（状态块布局）、`…/layout/saved`、`…/layout/apply`（白板设置：保存、应用布局）、`…/order`（白板设置：保存顺序）、`…/{状态}`（修改、删除）
//! - 任务下发（`hosts`）：board host 上报、开始 / 结束派发、上传日志；机器列表与设置；创建、取消派发
//! - 「可视化」用的只读接口（只给界面）：`GET /api/teams` 活跃团队（`team`）、`GET /api/activity` 在跑的派发各自最近一次工具调用（`hosts`）
//! - `GET /api/stream`：SSE。任何一处（其他窗口、CLI、超时释放）写入后 ≤ 300ms 推送 `{rev, hosts, events}`；
//!   `hosts` 是机器和派发的版本，board host 看到它变了就重新取自己的任务
//!
//! 服务端每 250ms 检查一次数据库的 rev，发现变化就推送给已打开的界面（PRD §11）。
//! 服务端每秒扫描一次到期的领取（规则 7）和心跳中断的名字（PRD §3），没有命令执行时界面上也能看到超时释放、agent 下线。

pub mod agents;
pub mod auth;
pub mod chats;
mod team;
pub mod envvars;
pub mod gitcred;
pub mod healthcheck;
pub mod hosts;
pub mod install;
pub mod mcp;
pub mod prompts;
pub mod providers;
pub mod skills;

use auth::{Auth, Caller};
use axum::{
    body::Body,
    extract::{DefaultBodyLimit, Path, Query, State},
    http::{header, HeaderMap, Request, StatusCode, Uri},
    response::{
        sse::{Event as SseEvent, KeepAlive, Sse},
        IntoResponse, Response,
    },
    routing::{delete, get, patch, post, put},
    Extension, Json, Router,
};
use board_core::files::FileStore;
use board_core::*;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::{
    convert::Infallible,
    net::SocketAddr,
    path::PathBuf,
    sync::{Arc, Mutex},
    time::Duration,
};
use tokio::sync::{broadcast, watch, Notify};
use tower_http::compression::predicate::{DefaultPredicate, NotForContentType, Predicate};
use tower_http::compression::CompressionLayer;
use tower_http::trace::TraceLayer;

#[derive(rust_embed::RustEmbed)]
#[folder = "../../web/dist"]
#[allow_missing = true]
struct WebAssets;

/// 发布版本是否把界面（`web/dist/index.html`）编译了进来。`/api/health` 和启动检查用它，
/// 避免部署一个能启动、但每个页面都报「界面还没有构建」的服务端。
pub fn web_embedded() -> bool {
    WebAssets::get("index.html").is_some()
}

#[derive(Debug, Clone)]
pub struct Config {
    pub db: PathBuf,
    /// 空数据库时写入示例工作区
    pub demo: bool,
    /// 是否托管界面
    pub serve_web: bool,
    /// 登录方式：GitHub，或本机模式（不需要登录）
    pub auth: Auth,
    /// 单个附件的大小上限（字节）：人没在设置页改过时用它
    pub max_file: usize,
}

struct Inner {
    store: Mutex<Store>,
    /// 附件文件（和 Store 里的是同一份）：上传落盘、清理删文件在 Store 锁外用它（卡片 #426）
    files: Option<Arc<FileStore>>,
    tx: broadcast::Sender<Arc<str>>,
    poke: Notify,
    auth: Auth,
    /// 单个附件现在的大小上限（字节）：设置页改过的（存在库里），没改过用 [`Config::max_file`]。
    /// 只有服务端写库，改的时候在 Store 锁里一起更新，读的地方不用查库
    max_file: std::sync::atomic::AtomicUsize,
    /// 有会话被删除（退出登录）或令牌被吊销时加一：实时推送据此检查自己的登录态还在不在
    sessions: watch::Sender<u64>,
    /// 实时推送多久查一次自己的会话 / 令牌还在不在（毫秒，#510）：会话自然过期、另一个进程（`board-server token revoke`）
    /// 吊销令牌都不会触发 `sessions`，靠它在这个间隔内断开
    stream_check: std::sync::atomic::AtomicU64,
    /// 等 board host 回传的「列目录」请求（选工作空间用，只放内存）
    ls: std::sync::Mutex<LsState>,
    /// 测试用：下一次 `/api/dispatches/{id}/end` 返回 502（Cargo feature `test-hooks`）
    #[cfg(feature = "test-hooks")]
    fail_end: std::sync::atomic::AtomicBool,
    /// 测试用：收到过几次 `/api/hosts/{name}/pull`（数 board host 空闲时多久要一次卡，#679）
    #[cfg(feature = "test-hooks")]
    pulls: std::sync::atomic::AtomicU64,
}

/// 等 board host 回传的「列目录」请求
#[derive(Default)]
struct LsState {
    seq: i64,
    pending: Vec<LsPending>,
}

struct LsPending {
    id: i64,
    host: String,
    path: String,
    at: std::time::Instant,
    tx: tokio::sync::oneshot::Sender<DirList>,
}

#[derive(Clone)]
pub struct AppState(Arc<Inner>);

impl AppState {
    pub fn open(cfg: &Config) -> Result<AppState> {
        let mut store = Store::open(&cfg.db)?;
        let now = now_ms();
        if cfg.demo {
            board_core::seed::seed_demo(&mut store, now)?;
        }
        store.ensure_default(now)?;
        // 服务端重启：停机时间不计入心跳超时，否则第一次扫描就会把所有领取释放（#95）
        store.resume_after_downtime(now)?;
        // board-skills 随服务端版本：升级后各台机器要重新写一次
        store.write(now, Origin::system(), |w| w.request_config_sync())?;
        auth::setup(store.conn())?;
        let (tx, _) = broadcast::channel(256);
        let files = store.file_store();
        let max_file = store.read(|r| r.max_file())?.unwrap_or(cfg.max_file);
        Ok(AppState(Arc::new(Inner {
            store: Mutex::new(store),
            files,
            tx,
            poke: Notify::new(),
            auth: cfg.auth.clone(),
            max_file: max_file.into(),
            sessions: watch::channel(0).0,
            stream_check: std::sync::atomic::AtomicU64::new(STREAM_CHECK.as_millis() as u64),
            ls: std::sync::Mutex::new(LsState::default()),
            #[cfg(feature = "test-hooks")]
            fail_end: std::sync::atomic::AtomicBool::new(false),
            #[cfg(feature = "test-hooks")]
            pulls: std::sync::atomic::AtomicU64::new(0),
        })))
    }

    pub fn auth(&self) -> &Auth {
        &self.0.auth
    }

    /// 单个附件现在的大小上限（字节）
    pub fn max_file(&self) -> usize {
        self.0.max_file.load(std::sync::atomic::Ordering::Relaxed)
    }

    /// 测试专用：改实时推送检查登录态的间隔（默认 [`STREAM_CHECK`]）。只影响之后打开的推送
    #[cfg(feature = "test-hooks")]
    pub fn set_stream_check(&self, every: Duration) {
        self.0.stream_check.store(every.as_millis().max(1) as u64, std::sync::atomic::Ordering::Relaxed);
    }

    /// 测试专用：附件文件存储，用来装落盘钩子
    #[cfg(feature = "test-hooks")]
    pub fn file_store(&self) -> Option<Arc<FileStore>> {
        self.0.files.clone()
    }

    /// 清理附件：写事务里删过期的记录（`rev` 加一），再在 Store 锁外扫目录、删不再被引用的文件。
    /// 删之前短暂拿一下 Store 锁再查一次引用（[`FileStore::collect`]）。返回 (记录数, 文件数)
    pub(crate) async fn gc_files(&self) -> Result<(usize, usize)> {
        let (rows, used) = self.db(|st| st.gc_records(now_ms())).await?;
        if rows > 0 {
            self.poke();
        }
        let Some(files) = self.0.files.clone() else { return Ok((rows, 0)) };
        let inner = self.0.clone();
        let removed = tokio::task::spawn_blocking(move || {
            files.collect(&used, |shas| inner.store.lock().unwrap_or_else(|e| e.into_inner()).files_in_use(shas))
        })
        .await
        .map_err(|e| BoardError::new(ErrorCode::Internal, e.to_string()))??;
        Ok((rows, removed))
    }

    /// 有写入：马上检查 rev，把变更推给界面（不用等下一次轮询）
    pub(crate) fn poke(&self) {
        self.0.poke.notify_one();
    }

    /// 记下一个「列目录」请求，返回它的序号和等结果用的接收端
    pub(crate) fn ls_ask(&self, host: &str, path: &str) -> (i64, tokio::sync::oneshot::Receiver<DirList>) {
        let (tx, rx) = tokio::sync::oneshot::channel();
        let mut st = self.0.ls.lock().unwrap_or_else(|e| e.into_inner());
        st.seq += 1;
        let id = st.seq;
        // 等太久没人收的（界面已经不等了）顺带清掉
        st.pending.retain(|p| p.at.elapsed() < std::time::Duration::from_secs(60) && !p.tx.is_closed());
        st.pending.push(LsPending { id, host: host.to_string(), path: path.to_string(), at: std::time::Instant::now(), tx });
        (id, rx)
    }

    /// 这台机器等着列的目录（发任务时补上）
    pub(crate) fn ls_asks(&self, host: &str) -> Vec<LsAsk> {
        let st = self.0.ls.lock().unwrap_or_else(|e| e.into_inner());
        st.pending.iter().filter(|p| p.host == host && !p.tx.is_closed()).map(|p| LsAsk { id: p.id, path: p.path.clone() }).collect()
    }

    /// board host 回传了结果：交给等着的界面请求
    pub(crate) fn ls_done(&self, host: &str, id: i64, list: DirList) {
        let mut st = self.0.ls.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(i) = st.pending.iter().position(|p| p.id == id && p.host == host) {
            let p = st.pending.remove(i);
            let _ = p.tx.send(list);
        }
    }

    /// 界面不等了：丢掉这个请求
    pub(crate) fn ls_drop(&self, id: i64) {
        let mut st = self.0.ls.lock().unwrap_or_else(|e| e.into_inner());
        st.pending.retain(|p| p.id != id);
    }

    pub(crate) fn sessions_changed(&self) {
        self.0.sessions.send_modify(|v| *v += 1);
    }

    /// 测试用：让下一次 `POST /api/dispatches/{id}/end` 返回 502（只生效一次）
    #[cfg(feature = "test-hooks")]
    pub fn fail_next_end(&self) {
        self.0.fail_end.store(true, std::sync::atomic::Ordering::SeqCst);
    }

    /// 测试用：到现在为止收到过几次 `/api/hosts/{name}/pull`
    #[cfg(feature = "test-hooks")]
    pub fn pulls(&self) -> u64 {
        self.0.pulls.load(std::sync::atomic::Ordering::SeqCst)
    }

    /// 测试用：记一次 pull
    #[cfg(feature = "test-hooks")]
    pub(crate) fn count_pull(&self) {
        self.0.pulls.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
    }

    /// 测试用：取走一次 502 标记
    #[cfg(feature = "test-hooks")]
    pub(crate) fn take_fail_end(&self) -> bool {
        self.0.fail_end.swap(false, std::sync::atomic::Ordering::SeqCst)
    }

    /// 在阻塞线程里使用数据库
    pub(crate) async fn db<T: Send + 'static>(&self, f: impl FnOnce(&mut Store) -> Result<T> + Send + 'static) -> Result<T> {
        let inner = self.0.clone();
        tokio::task::spawn_blocking(move || {
            let mut s = inner.store.lock().unwrap_or_else(|e| e.into_inner());
            f(&mut s)
        })
        .await
        .map_err(|e| BoardError::new(ErrorCode::Internal, e.to_string()))?
    }
}

/* ------------------------------ 错误 ------------------------------ */

pub(crate) struct ApiError(pub(crate) BoardError);

impl From<BoardError> for ApiError {
    fn from(e: BoardError) -> Self {
        ApiError(e)
    }
}

/// 成功的心跳、日志上传不刷屏：给它们的响应打个标记，请求日志降到 DEBUG
#[derive(Clone, Copy)]
struct Quiet;

async fn quiet(mut res: Response) -> Response {
    res.extensions_mut().insert(Quiet);
    res
}

/// 成功的心跳、日志上传用 DEBUG，其他请求（含所有失败）用 INFO
fn response_level(response: &Response) -> tracing::Level {
    if response.status().is_success() && response.extensions().get::<Quiet>().is_some() {
        tracing::Level::DEBUG
    } else {
        tracing::Level::INFO
    }
}

impl IntoResponse for ApiError {
    fn into_response(self) -> Response {
        // 500 的原因也要进日志；请求的 span 里带着方法、路径和 who
        if self.0.code == ErrorCode::Internal {
            tracing::error!(error = %self.0.message, code = self.0.code.as_str(), "请求失败：内部错误");
        }
        let status = match self.0.code {
            ErrorCode::Usage | ErrorCode::EmptyTitle | ErrorCode::NoBoard | ErrorCode::NoIdentity => StatusCode::BAD_REQUEST,
            ErrorCode::NotFound | ErrorCode::BoardNotFound | ErrorCode::NoSuchHost => StatusCode::NOT_FOUND,
            ErrorCode::NotLoggedIn | ErrorCode::InvalidToken => StatusCode::UNAUTHORIZED,
            ErrorCode::NotAuthor => StatusCode::FORBIDDEN,
            ErrorCode::InTrash => StatusCode::GONE,
            ErrorCode::CardLocked => StatusCode::LOCKED,
            ErrorCode::Internal => StatusCode::INTERNAL_SERVER_ERROR,
            _ => StatusCode::CONFLICT,
        };
        (status, Json(json!({ "error": self.0 }))).into_response()
    }
}

type ApiResult<T> = std::result::Result<Json<T>, ApiError>;

pub(crate) fn parse<T: serde::de::DeserializeOwned>(v: Value) -> Result<T> {
    serde_json::from_value(v).map_err(|e| BoardError::usage(format!("请求格式不正确：{e}")))
}

pub(crate) fn client_of(h: &HeaderMap) -> Option<String> {
    h.get("x-board-client").and_then(|v| v.to_str().ok()).map(|s| s.chars().take(64).collect())
}

/* ------------------------------ 路由 ------------------------------ */

pub fn router(state: AppState, cfg: &Config) -> Router {
    let api = Router::new()
        .route("/info", get(info))
        .route("/workspace", get(workspace))
        .route("/board", get(board))
        .route("/card", get(card))
        .route("/trash", get(trash))
        .route("/events", get(events))
        .route("/stats", get(stats))
        .route("/search", get(search))
        .route("/milestones", get(milestones))
        .route("/releases", post(sync_release))
        .route("/releases/next", post(sync_unreleased))
        .route("/cmd", post(cmd))
        .route("/cards/batch", post(card_batch))
        .route("/agents", get(agents::list))
        .route("/agents/check", post(agents::check))
        .route("/agents/beat", post(agents::beat).layer(axum::middleware::map_response(quiet)))
        .route("/agents/next", post(agents::next))
        // 附件：请求体边收边写盘，大小在 receive 里自己数
        .route("/files", post(upload))
        .route("/files/{id}", get(file))
        .route("/settings", patch(update_settings))
        .route("/projects", post(create_project))
        .route("/projects/{key}", patch(update_project).delete(delete_project))
        .route("/boards", post(create_board))
        .route("/boards/{project}/{board}", patch(update_board).delete(delete_board))
        .route("/labels", post(create_label))
        .route("/labels/order", put(reorder_labels))
        .route("/labels/batch", post(label_batch))
        .route("/labels/{id}", patch(update_label))
        .route("/labels/{project}/{id}", delete(delete_label))
        .route("/card-crons/{project}/{board}", post(create_card_cron))
        .route("/card-crons/{project}/{board}/{id}", patch(update_card_cron).delete(delete_card_cron))
        .route("/card-crons/{project}/{board}/{id}/run", post(run_card_cron))
        .route("/flow/{project}/{board}", post(create_status).put(reorder_statuses))
        .route("/flow/{project}/{board}/layout", put(flow_layout))
        .route("/flow/{project}/{board}/layout/saved", put(save_flow_layout))
        .route("/flow/{project}/{board}/layout/apply", post(apply_saved_layout))
        .route("/flow/{project}/{board}/order", put(keep_sorted))
        .route("/flow/{project}/{board}/edges", put(flow_edges))
        .route("/flow/{project}/{board}/{key}", patch(update_status).delete(delete_status))
        .route("/hosts", get(hosts::list))
        .route("/hosts/mine", get(hosts::mine))
        .route("/hosts/pause-all", post(hosts::pause_all))
        .route("/sched", patch(hosts::sched_update))
        .route("/profiles", post(hosts::profile_put))
        .route("/profiles/{id}", delete(hosts::profile_remove))
        .route("/hosts/stop-all", post(hosts::stop_all))
        .route("/hosts/{name}", patch(hosts::update).delete(hosts::remove))
        .route("/hosts/{name}/rename", post(hosts::rename))
        .route("/hosts/{name}/ask", post(hosts::ask))
        .route("/hosts/{name}/selftest", post(hosts::selftest))
        .route("/hosts/{name}/selftested", post(hosts::selftest_done))
        .route("/hosts/{name}/skills/import", post(hosts::skills_import))
        .route("/hosts/{name}/skills/imported", post(hosts::skills_imported))
        .route("/hosts/{name}/sync", post(hosts::sync))
        .route("/hosts/{name}/quota", post(hosts::quota_ask))
        .route("/hosts/{name}/copy", post(hosts::copy))
        .route("/hosts/{name}/synced", post(hosts::synced))
        .route("/hosts/{name}/ls", post(hosts::list_dir))
        .route("/hosts/{name}/ls/{id}", post(hosts::listed))
        .route("/hosts/{name}/dirs/clone", post(hosts::clone_dir))
        .route("/hosts/{name}/beat", post(hosts::beat).layer(axum::middleware::map_response(quiet)))
        .route("/hosts/{name}/work", get(hosts::work))
        .route("/hosts/{name}/begin", post(hosts::begin))
        .route("/hosts/{name}/pull", post(hosts::pull))
        .route("/hosts/{name}/round", post(hosts::round))
        .route("/hosts/{name}/recent", get(hosts::recent))
        .route("/hosts/{name}/chats", post(chats::start))
        .route("/hosts/{name}/chats/{id}", post(chats::report).layer(axum::middleware::map_response(quiet)))
        .route("/activity", get(hosts::activity))
        .route("/teams", get(team::list))
        .route("/team", post(team::command))
        .route("/team/member", post(team::member))
        .route("/hosts/{name}/team/{id}/begin", post(team::begin))
        .route("/hosts/{name}/team/{id}/report", post(team::report))
        .route("/chats/{id}", get(chats::view))
        .route("/chats/{id}/prompt", post(chats::prompt))
        .route("/chats/{id}/cancel", post(chats::cancel))
        .route("/dispatches", post(hosts::create).get(hosts::card_dispatches))
        .route("/dispatches/batch", post(hosts::create_batch))
        .route("/sessions/{id}", get(hosts::session))
        .route("/dispatches/cancel", post(hosts::cancel))
        .route("/dispatches/move", post(hosts::move_to))
        .route("/dispatches/{id}/end", post(hosts::end))
        .route("/dispatches/{id}/wip", post(hosts::wip))
        .route("/dispatches/{id}/log", post(hosts::append_log).layer(axum::middleware::map_response(quiet)))
        .route("/dispatches/{id}/events", post(hosts::append_events).layer(axum::middleware::map_response(quiet)))
        .route("/stream", get(stream))
        .route("/me", get(auth::me))
        .route("/auth/logout", post(auth::logout))
        .route("/skills", get(skills::list).post(skills::put).layer(DefaultBodyLimit::max(12 * 1024 * 1024)))
        .route("/skills/{name}", get(skills::get).delete(skills::remove))
        .route("/mcp", get(mcp::list).post(mcp::put))
        .route("/mcp/{name}", delete(mcp::remove))
        .route("/env", get(envvars::list).post(envvars::put))
        .route("/env/{key}", delete(envvars::remove))
        .route("/providers", get(providers::list).post(providers::put))
        .route("/providers/models", post(providers::models))
        .route("/providers/{name}", delete(providers::remove))
        .route("/hosts/{name}/mcp", get(mcp::for_host))
        .route("/hosts/{name}/env", get(envvars::for_host))
        .route("/hosts/{name}/providers", get(providers::for_host))
        .route("/prompts", get(prompts::get).put(prompts::put))
        .route("/git", get(gitcred::get).post(gitcred::put).delete(gitcred::remove))
        .route("/hosts/{name}/git", get(gitcred::for_host))
        .route("/tokens", get(auth::tokens).post(auth::new_token))
        .route("/tokens/{id}", delete(auth::revoke))
        .route("/health", get(health))
        .fallback(|| async { ApiError(BoardError::usage("未知的接口")) })
        .layer(axum::middleware::from_fn_with_state(state.clone(), auth::guard))
        // 响应压缩（gzip / br，按请求的 Accept-Encoding）：白板快照、工作区这类 JSON 几百 KB，压缩后小很多（default/main#504）。
        // 只压 /api：界面的静态文件照原样返回。默认规则跳过 SSE（/api/stream 的推送不被缓冲）、图片和很小的响应；
        // 附件里的 ZIP、PDF、视频本来就压过，再压只费 CPU、还会变大（#791），视频压了还不能分段取
        .layer(CompressionLayer::new().compress_when(
            DefaultPredicate::new()
                .and(NotForContentType::const_new("application/zip"))
                .and(NotForContentType::const_new("application/pdf"))
                .and(NotForContentType::const_new("video/")),
        ));

    let mut app = Router::new()
        .nest("/api", api)
        .route("/auth/github", get(auth::login))
        .route("/auth/github/callback", get(auth::callback))
        .route("/auth/desktop", get(auth::desktop))
        // 命令行版 board 的安装脚本：新机器上还没有令牌，不需要登录
        .route("/install.sh", get(install::sh))
        .route("/install.ps1", get(install::ps1));
    if cfg.serve_web {
        app = app.fallback(get(static_file));
    }
    // 请求日志：方法、路径（不含查询参数）、状态、耗时、是谁。不记录令牌和 Cookie
    app.layer(
        TraceLayer::new_for_http()
            .make_span_with(|req: &Request<_>| {
                tracing::info_span!("http", method = %req.method(), path = %req.uri().path(), who = tracing::field::Empty)
            })
            .on_request(())
            // 成功的心跳、日志上传是 DEBUG；其他请求（含所有失败）是 INFO
            .on_response(|response: &Response, latency: Duration, _span: &tracing::Span| {
                if response_level(response) == tracing::Level::DEBUG {
                    tracing::debug!(status = response.status().as_u16(), ?latency, "finished processing request");
                } else {
                    tracing::info!(status = response.status().as_u16(), ?latency, "finished processing request");
                }
            }),
    )
    .with_state(state)
}

/// 启动后台任务（超时扫描、变更推送）并开始服务。不会返回，除非监听失败
pub async fn serve(state: AppState, cfg: Config, listener: std::net::TcpListener) -> std::io::Result<()> {
    listener.set_nonblocking(true)?;
    let listener = tokio::net::TcpListener::from_std(listener)?;
    spawn_background(state.clone());
    let app = router(state, &cfg);
    axum::serve(listener, app).await
}

pub fn bind(addr: SocketAddr) -> std::io::Result<std::net::TcpListener> {
    std::net::TcpListener::bind(addr)
}

/// 测试专用：在后台线程里运行服务。返回后即可连接
#[cfg(feature = "test-hooks")]
pub fn serve_in_thread(state: AppState, cfg: Config, listener: std::net::TcpListener) {
    std::thread::Builder::new()
        .name("board-server".into())
        .spawn(move || {
            let rt = tokio::runtime::Builder::new_multi_thread().worker_threads(2).enable_all().build().expect("tokio");
            rt.block_on(async move {
                if let Err(e) = serve(state, cfg, listener).await {
                    eprintln!("Board 服务异常退出：{e}");
                }
            });
        })
        .expect("线程");
}

fn spawn_background(state: AppState) {
    // 规则 7：每秒释放一次到期的领取；每 10 分钟清理一次附件（没归到卡片的、不再被引用的文件）。
    // 回收站里的卡片不自动删，附件也还被它们引用着
    let s = state.clone();
    tokio::spawn(async move {
        let mut tick: u64 = 0;
        // 定时建卡（PRD §4）：每进入新的一分钟按这一分钟到点一次；从启动的那一分钟之后算起，停机期间错过的不补建。
        // 一次最多补 5 分钟（服务端卡住、睡眠唤醒后不一口气补很多次）
        let mut minute = now_ms().div_euclid(60_000);
        loop {
            tokio::time::sleep(Duration::from_secs(1)).await;
            match s.db(|st| st.sweep(now_ms())).await {
                Ok(n) if n > 0 => s.0.poke.notify_one(),
                Ok(_) => {}
                Err(e) => tracing::warn!("超时扫描失败：{e}"),
            }
            let cur = now_ms().div_euclid(60_000);
            if cur > minute {
                for m in (minute + 1).max(cur - 4)..=cur {
                    match s.db(move |st| st.write(now_ms(), Origin::system(), |w| w.card_crons_due(m * 60_000))).await {
                        Ok(n) if n > 0 => s.0.poke.notify_one(),
                        Ok(_) => {}
                        Err(e) => tracing::warn!("定时建卡失败：{e}"),
                    }
                }
                minute = cur;
            }
            tick += 1;
            if tick % 600 == 0 {
                // 回收站不自动清理（default/main#486）：只有人「永久删除」才真的删掉卡片
                // 结束超过 30 天的派发只留结果事件和最后 50 条
                match s.db(|st| st.write(now_ms(), Origin::system(), |w| w.prune_run_events())).await {
                    Ok(n) if n > 0 => tracing::info!("清理派发事件：删了 {n} 条"),
                    Ok(_) => {}
                    Err(e) => tracing::warn!("清理派发事件失败：{e}"),
                }
                match s.gc_files().await {
                    Ok((r, f)) if r + f > 0 => tracing::info!("清理附件：{r} 条记录，{f} 个文件"),
                    Ok(_) => {}
                    Err(e) => tracing::warn!("清理附件失败：{e}"),
                }
            }
        }
    });
    // 变更推送：rev 变化时把新事件广播给所有界面和 board host。
    // agent 的结构化事件（会话「过程」）不算变更：只有 runs 变了时推 { rev（不变）, runs, ran: [有新事件的派发] }，
    // 界面不重新取工作区，打开着这些派发的会话增量取。
    // boards：上次推送之后快照内容变过的白板（`<项目>/<白板>`），界面只在当前白板在其中时重取白板快照；
    // 机器、派发状态、名字上下线这类只改工作区的写为空。期间删掉过白板时为 null（查不到删了哪块，界面照旧按当前白板算）
    tokio::spawn(async move {
        let (mut rev, mut last, mut runs) = state
            .db(|st| Ok((st.rev()?, st.read(|r| r.last_event_id())?, st.read(|r| r.runs_rev())?)))
            .await
            .unwrap_or((0, 0, 0));
        loop {
            tokio::select! {
                _ = tokio::time::sleep(Duration::from_millis(250)) => {}
                _ = state.0.poke.notified() => {}
            }
            let r = state
                .db(move |st| {
                    let now = st.rev()?;
                    let now_runs = st.read(|r| r.runs_rev())?;
                    let latest = st.read(|r| r.last_event_id())?;
                    if now == rev && now_runs == runs && latest == last {
                        return Ok(None);
                    }
                    let events = if latest == last { vec![] } else { st.read(|r| r.events_since(last, 200))? };
                    let ran = if now_runs == runs { vec![] } else { st.read(|r| r.dispatches_with_events_since(runs))? };
                    let chats = if now_runs == runs { vec![] } else { st.read(|r| r.chats_with_events_since(runs))? };
                    let boards = if now == rev { Some(vec![]) } else { st.read(|r| r.boards_changed_since(rev))? };
                    Ok(Some((now, st.hosts_rev()?, events, now_runs, ran, chats, boards)))
                })
                .await;
            match r {
                Ok(Some((now, hosts, events, now_runs, ran, chats, boards))) => {
                    rev = now;
                    runs = now_runs;
                    if let Some(e) = events.last() {
                        last = e.id;
                    }
                    // chats：有新事件的机器对话（打开着的对话增量取）
                    let msg = json!({ "rev": rev, "hosts": hosts, "events": events, "runs": runs, "ran": ran, "chats": chats, "boards": boards }).to_string();
                    let _ = state.0.tx.send(Arc::from(msg));
                }
                Ok(None) => {}
                Err(e) => tracing::warn!("读取变更失败：{e}"),
            }
        }
    });
}

/* ------------------------------ 读 ------------------------------ */

pub(crate) const VERSION: &str = env!("CARGO_PKG_VERSION");
/// 编译时的提交号，见 build.rs
pub const COMMIT: &str = env!("BOARD_COMMIT");

async fn info() -> Json<Value> {
    Json(json!({ "name": "board", "version": VERSION, "commit": COMMIT }))
}

/// `GET /api/health`：不需要登录。带上版本、提交号、登录模式和界面是否已经编译进来，
/// 部署后用来核对线上是不是这次的版本、有没有错误地跑成本机模式（`--local`）。
/// `maxFileBytes` 是单个附件的大小上限：命令行上传前按它在本地检查。
async fn health(State(s): State<AppState>) -> Json<Value> {
    let mode = match s.auth() {
        Auth::Local => "local",
        Auth::GitHub(_) => "github",
    };
    Json(json!({ "ok": true, "version": VERSION, "commit": COMMIT, "mode": mode, "ui": web_embedded(), "maxFileBytes": s.max_file() }))
}

async fn workspace(State(s): State<AppState>, Extension(caller): Extension<Caller>) -> ApiResult<Workspace> {
    let mut ws = s.db(|st| st.read(|r| r.workspace(now_ms()))).await?;
    ws.max_file_bytes = Some(s.max_file() as u64);
    if matches!(caller, Caller::Agent { .. }) {
        // 机器对话只给登录后的界面看（消息里可能有不想给 agent 看的东西）
        ws.chats.clear();
        // 「稍后再做」「已拆分」是人收起来的，不给 agent 看（default/main#789）
        for b in ws.projects.iter_mut().flat_map(|p| &mut p.boards) {
            b.counts.remove(LATER);
            b.counts.remove(SPLIT);
        }
    }
    Ok(Json(ws))
}

#[derive(Deserialize)]
struct BoardQuery {
    path: String,
    #[serde(default)]
    id: Option<i64>,
    /// GET /api/board?full=1：终点状态也带全部卡片（默认只带最近的 FINAL_RECENT 张）
    #[serde(default)]
    full: Option<String>,
    /// GET /api/board?brief=1：不带卡片和事件，只有工作流、每个状态的卡片编号（`cols`）和省略的张数。
    /// 命令行的大多数命令只用得到工作流，不用每次传几百 KB 的卡片
    #[serde(default)]
    brief: Option<String>,
    /// GET /api/board?labels=1：带上所在项目的标签（`labels`），命令行不用为了标签名再取整个工作区
    #[serde(default)]
    labels: Option<String>,
}

/// `GET /api/board`：白板快照。带令牌的（agent）拿到的不含「未整理」里收进「稍后再做」「已拆分」的条目（default/main#789）：
/// 在服务端去掉，各台机器上还没升级的命令行也不会再列出来
async fn board(State(s): State<AppState>, Extension(caller): Extension<Caller>, Query(q): Query<BoardQuery>) -> ApiResult<BoardSnapshot> {
    Ok(Json(
        s.db(move |st| {
            st.read(|r| {
                let b = r.resolve(&q.path)?;
                let full = matches!(q.full.as_deref(), Some("1" | "true"));
                let mut snap = r.board_snapshot(&b, now_ms(), full)?;
                if matches!(caller, Caller::Agent { .. }) {
                    snap.hide_grouped_inbox();
                }
                if matches!(q.brief.as_deref(), Some("1" | "true")) {
                    snap.cards.clear();
                    snap.log.clear();
                }
                if matches!(q.labels.as_deref(), Some("1" | "true")) {
                    snap.labels = Some(r.labels(&b.project)?);
                }
                Ok(snap)
            })
        })
        .await?,
    ))
}

/// `GET /api/card?path=&id=`：一张卡的详情，带上所在白板的工作流、仓库（`board`，命令行画输出用，见 [`CardResp`]）
async fn card(State(s): State<AppState>, Query(q): Query<BoardQuery>) -> ApiResult<CardResp> {
    let id = q.id.ok_or_else(|| BoardError::usage("缺少 id"))?;
    Ok(Json(
        s.db(move |st| {
            st.read(|r| {
                let b = r.resolve(&q.path)?;
                let detail = r.card(&b, id)?;
                let board = r.board_brief(&b, now_ms(), &detail, false)?;
                Ok(CardResp { detail, board: Some(board) })
            })
        })
        .await?,
    ))
}

/// `GET /api/trash?path=<项目>/<白板>`：这块白板回收站里的卡片（按删除时间，最近删的在最后）
async fn trash(State(s): State<AppState>, Query(q): Query<BoardQuery>) -> ApiResult<Vec<board_core::TrashCard>> {
    Ok(Json(
        s.db(move |st| {
            st.read(|r| {
                let b = r.resolve(&q.path)?;
                r.trash(&b)
            })
        })
        .await?,
    ))
}

/// 动态一页默认多少条、最多多少条（界面滚到底时按 cursor 往回翻页）
const EVENTS_PAGE_DEFAULT: i64 = 20;
const EVENTS_PAGE_MAX: i64 = 100;

#[derive(Deserialize)]
struct EventsQuery {
    path: String,
    /// 上一页最后一条的 id；不传表示从最新一条开始。越界（比所有 id 都小）时返回空数组
    #[serde(default)]
    before: Option<i64>,
    #[serde(default)]
    limit: Option<i64>,
}

/// `GET /api/events?path=<项目>/<白板>&before=<id>&limit=<n>`：按 id 倒序分页取动态。
///
/// 新的在前；把这一页最后一条的 id 当 `before` 再请求就是更早的一页，两页之间不重不漏。
/// 没有更早的了就返回 `[]`，界面据此停止加载。
async fn events(State(s): State<AppState>, Query(q): Query<EventsQuery>) -> ApiResult<Vec<Event>> {
    let limit = q.limit.unwrap_or(EVENTS_PAGE_DEFAULT);
    if !(1..=EVENTS_PAGE_MAX).contains(&limit) {
        return Err(BoardError::usage(format!("limit 必须是 1 到 {EVENTS_PAGE_MAX} 之间的整数")).into());
    }
    Ok(Json(
        s.db(move |st| {
            st.read(|r| {
                let b = r.resolve(&q.path)?;
                r.events_page(&b, q.before, limit)
            })
        })
        .await?,
    ))
}

#[derive(Deserialize)]
struct StatsQueryRaw {
    scope: String,
    #[serde(default)]
    path: Option<String>,
    from: i64,
    to: i64,
    tz: String,
}

/// `GET /api/stats?scope=board|project|all&path=<项目/白板 或 项目>&from=<ms>&to=<ms>&tz=<IANA 时区>`：大盘的全部数据
async fn stats(State(s): State<AppState>, Query(q): Query<StatsQueryRaw>) -> ApiResult<board_core::stats::Stats> {
    use board_core::stats::{Scope, StatsQuery};
    let scope = Scope::parse(&q.scope).ok_or_else(|| BoardError::usage("scope 只能是 board、project 或 all"))?;
    if scope != Scope::All && q.path.as_deref().is_none_or(|p| p.trim().is_empty()) {
        return Err(BoardError::usage("缺少 path").into());
    }
    let q = StatsQuery { scope, path: q.path, from: q.from, to: q.to, tz: q.tz };
    Ok(Json(s.db(move |st| st.read(|r| r.stats(&q, now_ms()))).await?))
}

#[derive(Deserialize)]
struct MilestonesQuery {
    project: String,
}

/// `GET /api/milestones?project=<项目>`：里程碑页（PRD §10.15）——项目里的版本、带版本标签的卡片、未发版和没有版本的卡片
async fn milestones(State(s): State<AppState>, Query(q): Query<MilestonesQuery>) -> ApiResult<board_core::releases::Milestones> {
    Ok(Json(s.db(move |st| st.read(|r| r.milestones(q.project.trim()))).await?))
}

/// `POST /api/releases`：写入一个版本的记录（`board versions sync`，PRD §9）：
/// 版本标签不存在时新建，提交里连到的卡片带上这个标签，记录按项目和名称覆盖
async fn sync_release(
    State(s): State<AppState>,
    Extension(caller): Extension<Caller>,
    headers: HeaderMap,
    Json(v): Json<Value>,
) -> ApiResult<board_core::releases::SyncResult> {
    let req: board_core::releases::ReleaseSync = parse(v)?;
    let origin = match caller {
        Caller::Human { .. } => Origin::ui(client_of(&headers)),
        Caller::Agent { .. } => Origin::cli(),
    };
    let out = s.db(move |st| st.write(now_ms(), origin, |w| w.sync_release(req))).await?;
    s.0.poke.notify_one();
    Ok(Json(out))
}

/// `POST /api/releases/next`：写入未发版的提交（`board land` 推完、`board versions sync`，PRD §9）：
/// 最新的版本 tag 之后、已经推上集成分支的提交，按提交号合并进已有的
async fn sync_unreleased(
    State(s): State<AppState>,
    Extension(caller): Extension<Caller>,
    headers: HeaderMap,
    Json(v): Json<Value>,
) -> ApiResult<board_core::releases::UnreleasedResult> {
    let req: board_core::releases::UnreleasedSync = parse(v)?;
    let origin = match caller {
        Caller::Human { .. } => Origin::ui(client_of(&headers)),
        Caller::Agent { .. } => Origin::cli(),
    };
    let out = s.db(move |st| st.write(now_ms(), origin, |w| w.sync_unreleased(req))).await?;
    s.0.poke.notify_one();
    Ok(Json(out))
}

/* ------------------------------ 卡片命令 ------------------------------ */

const SEARCH_LIMIT_DEFAULT: usize = 20;

#[derive(Deserialize)]
struct SearchQuery {
    q: String,
    #[serde(default)]
    limit: Option<usize>,
}

/// `GET /api/search?q=<文字>&limit=<n>`：跨白板搜卡片（PRD §9）。
///
/// `q` 可以是普通文字（标题、描述、评论），也可以是 `#12`、`oss/main#3`、`label:bug`。
/// 不需要白板：一次在所有白板（含「未整理」）里找，结果带上白板路径。最多 50 条。
async fn search(State(s): State<AppState>, Query(q): Query<SearchQuery>) -> ApiResult<Vec<board_core::SearchHit>> {
    let limit = q.limit.unwrap_or(SEARCH_LIMIT_DEFAULT);
    Ok(Json(s.db(move |st| st.read(|r| r.search(&q.q, limit))).await?))
}

#[derive(Deserialize)]
struct CmdBody {
    board: String,
    /// agent 的名字（`--as` / `BOARD_AS`），只有带令牌的请求使用
    #[serde(default, rename = "as")]
    agent: Option<String>,
    #[serde(flatten)]
    cmd: Cmd,
}

async fn cmd(State(s): State<AppState>, Extension(caller): Extension<Caller>, headers: HeaderMap, Json(v): Json<Value>) -> ApiResult<CardResp> {
    let body: CmdBody = parse(v)?;
    // 界面上是人；带令牌的是 agent，名字由 CLI 给出（PRD §3）
    let (actor, origin) = match caller {
        Caller::Human { .. } => (Actor::human(), Origin::ui(client_of(&headers))),
        Caller::Agent { token } => {
            let name = agent_name(body.agent.as_deref())?;
            tracing::Span::current().record("who", format!("{name}（令牌#{token}）"));
            (Actor::agent(name), Origin::cli())
        }
    };
    let out = s
        .db(move |st| {
            st.write(now_ms(), origin, |w| {
                // 严格模式（PRD §3）：agent 的名字必须在线
                if actor.is_agent() {
                    w.read().require_online(&actor.name, w.now())?;
                }
                let b = w.resolve(&body.board)?;
                // 移动和「稍后再做」由规则引擎检查回收站，其余单卡命令在这里保持原有的 IN_TRASH 提示。
                if let Some(id) = card_id_of(&body.cmd) {
                    if !matches!(
                        &body.cmd,
                        Cmd::Restore { .. } | Cmd::Purge { .. } | Cmd::Delete { .. } | Cmd::Move { .. } | Cmd::Later { .. }
                    ) {
                        w.ensure_not_in_trash(&b, id)?;
                    }
                }
                let claim = matches!(body.cmd, Cmd::Claim { .. });
                let detail = w.exec(&b, &actor, body.cmd)?;
                // 返回里带上白板的工作流这些：命令行不用先取一次快照。新领取 = 领取时间就是这次写入的时间
                let claimed_now = claim && detail.card.claimed_at == Some(w.now());
                let board = w.read().board_brief(&b, w.now(), &detail, claimed_now)?;
                Ok(CardResp { detail, board: Some(board) })
            })
        })
        .await?;
    s.0.poke.notify_one();
    Ok(Json(out))
}

/// 卡片命令里的卡片 id（新建、领取不带 id 时为 None）
fn card_id_of(cmd: &Cmd) -> Option<i64> {
    match cmd {
        Cmd::New { .. } | Cmd::Claim { id: None } | Cmd::Seen { id: None } => None,
        Cmd::Edit { id, .. }
        | Cmd::Move { id, .. }
        | Cmd::Comment { id, .. }
        | Cmd::Reply { id, .. }
        | Cmd::EditComment { id, .. }
        | Cmd::DeleteComment { id, .. }
        | Cmd::Label { id, .. }
        | Cmd::Beat { id, .. }
        | Cmd::Release { id }
        | Cmd::Delete { id }
        | Cmd::Restore { id }
        | Cmd::Purge { id }
        | Cmd::Merge { id, .. }
        | Cmd::Seen { id: Some(id) }
        | Cmd::Submit { id, .. }
        | Cmd::GiveUp { id, .. }
        | Cmd::Later { id, .. }
        | Cmd::Unsplit { id }
        | Cmd::Lock { id, .. }
        | Cmd::Copy { id, .. }
        | Cmd::Claim { id: Some(id) } => Some(*id),
    }
}

/// 带令牌的请求里 agent 的名字：不能为空（是否在线在写库前检查）
fn agent_name(raw: Option<&str>) -> std::result::Result<String, ApiError> {
    let name = raw.map(str::trim).unwrap_or_default();
    if name.is_empty() {
        return Err(BoardError::code(ErrorCode::NoIdentity).into());
    }
    Ok(name.to_string())
}

/* ------------------------------ 附件 ------------------------------ */

#[derive(Deserialize)]
struct UploadQuery {
    board: String,
    /// 不传：先不归到卡片（界面新建卡片时）
    #[serde(default)]
    card: Option<i64>,
    name: String,
    /// 带令牌时 agent 的名字
    #[serde(default, rename = "as")]
    agent: Option<String>,
}

/// `POST /api/files?board=<白板>&card=<ID>&name=<文件名>`：请求体就是文件内容。
/// 分三步，落盘不拿全局 Store 锁（卡片 #426）：只读检查名字在线、白板、卡片 → 锁外边收边写盘（#791，收完拿着预约）→
/// 写事务里重新检查、记一条，`rev` 加一（别的窗口据此刷新），记完才释放预约（请求中途断开也一样）
async fn upload(
    State(s): State<AppState>,
    Extension(caller): Extension<Caller>,
    h: HeaderMap,
    Query(q): Query<UploadQuery>,
    body: Body,
) -> ApiResult<Attachment> {
    let size = h.get(header::CONTENT_LENGTH).and_then(|v| v.to_str().ok()).and_then(|v| v.parse::<u64>().ok());
    let mut body = Upload { stream: body.into_data_stream(), seen: 0 };
    let out = save_upload(&s, caller, client_of(&h), q, size, &mut body).await;
    if out.is_err() {
        body.discard(size, s.max_file() as u64 + UPLOAD_SLACK).await;
    }
    Ok(Json(out?))
}

/// 被拒绝的上传，请求体比附件上限多出这么多以内时照样收完（丢掉不存），见 [`Upload::discard`]
const UPLOAD_SLACK: u64 = 1024 * 1024;

/// 上传的请求体，记着收了多少
struct Upload {
    stream: axum::body::BodyDataStream,
    seen: u64,
}

impl Upload {
    async fn next(&mut self) -> Result<Option<axum::body::Bytes>> {
        match futures_util::StreamExt::next(&mut self.stream).await {
            Some(Ok(b)) => {
                self.seen += b.len() as u64;
                Ok(Some(b))
            }
            Some(Err(e)) => Err(BoardError::usage(format!("上传中断：{e}"))),
            None => Ok(None),
        }
    }

    /// 拒绝之前把剩下的请求体收完丢掉：不收完就回，对方还在发，连接会被重置，看不到拒绝的原因。
    /// 总共超过 `limit` 的不收了，直接回
    async fn discard(&mut self, size: Option<u64>, limit: u64) {
        if size.is_some_and(|n| n > limit) {
            return;
        }
        while self.seen <= limit && matches!(self.next().await, Ok(Some(_))) {}
    }
}

/// 阻塞的文件读写放到专门的线程里
async fn blocking<T: Send + 'static>(f: impl FnOnce() -> Result<T> + Send + 'static) -> Result<T> {
    tokio::task::spawn_blocking(f).await.map_err(|e| BoardError::new(ErrorCode::Internal, e.to_string()))?
}

async fn save_upload(s: &AppState, caller: Caller, client: Option<String>, q: UploadQuery, size: Option<u64>, body: &mut Upload) -> Result<Attachment> {
    let (actor, origin) = match caller {
        Caller::Human { .. } => (Actor::human(), Origin::ui(client)),
        Caller::Agent { token } => {
            let name = agent_name(q.agent.as_deref()).map_err(|e| e.0)?;
            tracing::Span::current().record("who", format!("{name}（令牌#{token}）"));
            (Actor::agent(name), Origin::cli())
        }
    };
    let max = s.max_file();
    let (name, _, _) = board_core::files::check_name(&q.name)?;
    if let Some(n) = size {
        board_core::files::check_size(&name, n, max)?;
    }
    let files = s.0.files.clone().ok_or_else(|| BoardError::usage("这个数据库不支持附件"))?;
    // 1. 只读、很快：名字不在线、白板或卡片不在的上传不落盘
    let (board, card, who) = (q.board.clone(), q.card, actor.clone());
    s.db(move |st| {
        st.attach_check(card, |r| {
            // 严格模式（PRD §3）：agent 的名字必须在线
            if who.is_agent() {
                r.require_online(&who.name, now_ms())?;
            }
            r.resolve(&board)
        })
    })
    .await?;
    // 2. 锁外边收边写盘：慢盘、大文件只挡这一个请求，不挡心跳和别的写。中途出错、连接断开时 inc 丢掉，临时文件跟着删
    let mut inc = blocking(move || files.receive(&name, max)).await?;
    while let Some(chunk) = body.next().await? {
        inc = blocking(move || inc.write(&chunk).map(|()| inc)).await?;
    }
    let (put, stored) = blocking(move || inc.finish()).await?;
    // 3. 写事务里重新检查（期间卡片可能被删、名字可能掉线），记一条；预约跟着进来，记完才释放
    s.db(move |st| {
        let out = st.attach_record(now_ms(), origin, q.card, &actor, &stored, |w| {
            if actor.is_agent() {
                w.read().require_online(&actor.name, w.now())?;
            }
            w.resolve(&q.board)
        });
        drop(put);
        out
    })
    .await
}

/// RFC 5987：Content-Disposition 里的 UTF-8 文件名
fn pct(s: &str) -> String {
    s.bytes()
        .map(|b| match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'!' | b'#' | b'$' | b'&' | b'+' | b'-' | b'.' | b'^' | b'_' | b'`' | b'|' | b'~' => {
                (b as char).to_string()
            }
            _ => format!("%{b:02X}"),
        })
        .collect()
}

/// `PATCH /api/settings {maxFileMb}`：改全局设置（只有人能改；访问令牌调不到这个接口）。单个附件的大小上限马上生效，不用重启；
/// 改过之后以它为准，不再看 `BOARD_MAX_FILE_MB`
async fn update_settings(State(s): State<AppState>, h: HeaderMap, Json(v): Json<Value>) -> ApiResult<Value> {
    #[derive(Deserialize)]
    struct Body {
        #[serde(rename = "maxFileMb")]
        max_file_mb: u64,
    }
    let b: Body = parse(v)?;
    let client = client_of(&h);
    let inner = s.0.clone();
    let max = s
        .db(move |st| {
            let max = st.write(now_ms(), Origin::ui(client), |w| w.set_max_file_mb(b.max_file_mb))?;
            inner.max_file.store(max, std::sync::atomic::Ordering::Relaxed);
            Ok(max)
        })
        .await?;
    s.poke();
    Ok(Json(json!({ "maxFileBytes": max })))
}

/// 下载时一次读这么多
const FILE_CHUNK: u64 = 256 * 1024;

/// 请求要文件的哪一段
#[derive(Debug, PartialEq)]
enum Span {
    All,
    /// 从第几个字节开始、多少字节
    Part(u64, u64),
    /// 起点超出了文件：416
    Outside,
}

/// 解析 `Range`（RFC 9110 §14）：视频播放器靠它拖进度，Safari 不支持分段就不播。只认一段；几段的、写得不对的当没写，返回整个文件
fn span_of(range: Option<&str>, len: u64) -> Span {
    let Some((from, to)) = range.and_then(|r| r.trim().strip_prefix("bytes=")).and_then(|r| r.split_once('-')) else { return Span::All };
    let (from, to) = (from.trim(), to.trim());
    let digits = |s: &str| s.bytes().all(|b| b.is_ascii_digit()).then(|| s.parse::<u64>().ok()).flatten();
    match (from.is_empty(), to.is_empty()) {
        // 最后几个字节
        (true, false) => match digits(to) {
            Some(n) if n > 0 && len > 0 => Span::Part(len - n.min(len), n.min(len)),
            Some(_) => Span::Outside,
            None => Span::All,
        },
        (false, open) => match (digits(from), if open { Some(u64::MAX) } else { digits(to) }) {
            (Some(a), Some(b)) if a > b => Span::All,
            (Some(a), Some(_)) if a >= len => Span::Outside,
            (Some(a), Some(b)) => Span::Part(a, b.min(len - 1) - a + 1),
            _ => Span::All,
        },
        (true, true) => Span::All,
    }
}

/// `GET /api/files/{id}`：图片、视频直接显示，其他文件下载。内容不会变，可以长期缓存；边读边发，不把整个文件读进内存（#791）。
/// 支持只取一段（`Range`，见 [`span_of`]）。nosniff + sandbox，任何附件都不会被当成网页执行
async fn file(State(s): State<AppState>, Path(id): Path<i64>, h: HeaderMap) -> std::result::Result<Response, ApiError> {
    let not_found = || BoardError::new(ErrorCode::NotFound, format!("附件 {id} 不存在"));
    let (a, _, path) = s.db(move |st| st.attachment(id)).await?.ok_or_else(not_found)?;
    // 只有记录或文件确实不存在才是 404：读不了（权限、磁盘、路径损坏）、读取线程异常都是 500，
    // 否则真实故障会被当成「附件不存在」掩盖
    let tried = path.clone();
    let open = move || {
        let f = std::fs::File::open(path)?;
        let m = f.metadata()?;
        if !m.is_file() {
            return Err(std::io::Error::other("不是普通文件"));
        }
        Ok((f, m.len()))
    };
    let (f, len) = match tokio::task::spawn_blocking(open).await {
        Ok(Ok(x)) => x,
        Ok(Err(e)) if e.kind() == std::io::ErrorKind::NotFound => return Err(ApiError(not_found())),
        Ok(Err(e)) => {
            tracing::error!(attachment = id, path = %tried.display(), error = %e, "读取附件失败");
            return Err(ApiError(BoardError::new(ErrorCode::Internal, format!("读取附件 {id} 失败：{e}"))));
        }
        Err(e) => {
            tracing::error!(attachment = id, path = %tried.display(), error = %e, "读取附件失败：读取任务异常结束");
            return Err(ApiError(BoardError::new(ErrorCode::Internal, format!("读取附件 {id} 失败：{e}"))));
        }
    };
    // 我们不发 ETag、Last-Modified，带着 If-Range 来的对不上任何版本，按规定返回整个文件
    let range = if h.contains_key(header::IF_RANGE) { None } else { h.get(header::RANGE).and_then(|v| v.to_str().ok()) };
    let (status, start, size) = match span_of(range, len) {
        Span::All => (StatusCode::OK, 0, len),
        Span::Part(start, size) => (StatusCode::PARTIAL_CONTENT, start, size),
        Span::Outside => return Ok((StatusCode::RANGE_NOT_SATISFIABLE, [(header::CONTENT_RANGE, format!("bytes */{len}"))]).into_response()),
    };
    // 已经开始发了才读失败：状态码改不了，记日志、断开连接，对方按 Content-Length 知道没收完
    let body = Body::from_stream(futures_util::stream::try_unfold((f, start, size), move |(mut f, at, left)| async move {
        let read = move || {
            use std::io::{Read, Seek, SeekFrom};
            let mut buf = Vec::with_capacity(FILE_CHUNK.min(left) as usize);
            f.seek(SeekFrom::Start(at))?;
            (&f).take(FILE_CHUNK.min(left)).read_to_end(&mut buf)?;
            let n = buf.len() as u64;
            Ok((n > 0).then(|| (axum::body::Bytes::from(buf), (f, at + n, left - n))))
        };
        tokio::task::spawn_blocking(read)
            .await
            .unwrap_or_else(|e| Err(std::io::Error::other(e)))
            .inspect_err(|e| tracing::error!(attachment = id, error = %e, "读取附件中途失败"))
    }));
    let inline = a.image || a.mime.starts_with("video/");
    let disposition = format!("{}; filename*=UTF-8''{}", if inline { "inline" } else { "attachment" }, pct(&a.name));
    let mut res = (
        status,
        [
            (header::CONTENT_TYPE, a.mime),
            (header::CONTENT_LENGTH, size.to_string()),
            (header::ACCEPT_RANGES, "bytes".into()),
            (header::CONTENT_DISPOSITION, disposition),
            (header::CACHE_CONTROL, "private, max-age=31536000, immutable".into()),
            (header::X_CONTENT_TYPE_OPTIONS, "nosniff".into()),
            (header::CONTENT_SECURITY_POLICY, "default-src 'none'; img-src 'self'; media-src 'self'; style-src 'unsafe-inline'; sandbox".into()),
        ],
        body,
    )
        .into_response();
    if status == StatusCode::PARTIAL_CONTENT {
        let v = format!("bytes {start}-{}/{len}", start + size - 1);
        res.headers_mut().insert(header::CONTENT_RANGE, v.parse().expect("只有数字和 ASCII"));
    }
    Ok(res)
}

/* ------------------------------ 项目 / 白板 / 标签 ------------------------------ */

async fn write<T: Send + 'static>(
    s: &AppState,
    headers: &HeaderMap,
    f: impl FnOnce(&mut W) -> Result<T> + Send + 'static,
) -> std::result::Result<T, ApiError> {
    let client = client_of(headers);
    let out = s.db(move |st| st.write(now_ms(), Origin::ui(client), f)).await?;
    s.0.poke.notify_one();
    Ok(out)
}

#[derive(Deserialize)]
struct NewBoardBody {
    name: String,
    key: String,
    #[serde(default)]
    desc: String,
}

#[derive(Deserialize)]
struct NewProjectBody {
    name: String,
    key: String,
    #[serde(default)]
    desc: String,
    #[serde(default)]
    color: Option<String>,
    /// 项目目录（#488）：每台机器上是 `<工作空间>/<项目目录>`；不给、空的用项目标识
    #[serde(default)]
    dir: String,
    board: NewBoardBody,
}

async fn create_project(State(s): State<AppState>, h: HeaderMap, Json(v): Json<Value>) -> ApiResult<Value> {
    let b: NewProjectBody = parse(v)?;
    let key = write(&s, &h, move |w| {
        let key = w.create_project(
            &b.name,
            &b.key,
            &b.desc,
            b.color.as_deref(),
            NewBoard { name: b.board.name, key: b.board.key, desc: b.board.desc },
        )?;
        // 不填也查一遍：项目标识不能和别的项目填的目录重名
        w.set_project_dir(&key, &b.dir)?;
        Ok(key)
    })
    .await?;
    Ok(Json(json!({ "key": key })))
}

#[derive(Deserialize)]
struct PatchBody {
    #[serde(default)]
    name: Option<String>,
    #[serde(default)]
    desc: Option<String>,
    #[serde(default)]
    color: Option<String>,
    /// 白板说明（Markdown）
    #[serde(default)]
    readme: Option<String>,
    /// 这块白板参不参与自动领取（PRD §9.1「自动领取」）
    #[serde(default)]
    auto: Option<bool>,
    /// 项目的代码仓库地址、集成分支（空字符串表示清空）；改白板时给的也写到它所在的项目上（旧客户端）
    #[serde(default)]
    repo: Option<String>,
    #[serde(default)]
    branch: Option<String>,
    /// 项目目录（空字符串表示清空，回到用项目标识，#488）
    #[serde(default)]
    dir: Option<String>,
    #[serde(default)]
    project: Option<String>,
    /// 标签：仅人可打
    #[serde(default, rename = "humanOnly")]
    human_only: Option<bool>,
    /// 标签：优先（带这个标签的卡片先被领取）
    #[serde(default)]
    priority: Option<bool>,
    /// 项目：隐藏的标签规则（整组替换，default/main#324）
    #[serde(default, rename = "hiddenLabels")]
    hidden_labels: Option<Vec<String>>,
    /// 项目：不在左侧项目面板显示（default/main#610）
    #[serde(default)]
    hidden: Option<bool>,
}

async fn update_project(
    State(s): State<AppState>,
    Extension(caller): Extension<Caller>,
    h: HeaderMap,
    Path(key): Path<String>,
    Json(v): Json<Value>,
) -> ApiResult<Value> {
    let p: PatchBody = parse(v)?;
    // 代码仓库地址、集成分支（一个项目一个仓库）和项目目录决定 agent 往哪推、机器往哪克隆：只有人能改（PRD §4）
    if (p.repo.is_some() || p.branch.is_some() || p.dir.is_some()) && matches!(caller, Caller::Agent { .. }) {
        return Err(ApiError(BoardError::code(ErrorCode::NotLoggedIn)));
    }
    write(&s, &h, move |w| {
        w.update_project_with(
            &key,
            board_core::store::ProjectPatch {
                name: p.name.as_deref(),
                desc: p.desc.as_deref(),
                color: p.color.as_deref(),
                hidden_labels: p.hidden_labels.as_deref(),
                hidden: p.hidden,
            },
        )?;
        if p.repo.is_some() || p.branch.is_some() {
            w.set_repo_branch(&key, p.repo.as_deref(), p.branch.as_deref())?;
        }
        if let Some(d) = p.dir.as_deref() {
            w.set_project_dir(&key, d)?;
        }
        Ok(())
    })
    .await?;
    Ok(Json(json!({ "ok": true })))
}

async fn delete_project(State(s): State<AppState>, h: HeaderMap, Path(key): Path<String>) -> ApiResult<Value> {
    write(&s, &h, move |w| w.delete_project(&key)).await?;
    Ok(Json(json!({ "ok": true })))
}

#[derive(Deserialize)]
struct CreateBoardBody {
    project: String,
    #[serde(flatten)]
    board: NewBoardBody,
}

async fn create_board(State(s): State<AppState>, h: HeaderMap, Json(v): Json<Value>) -> ApiResult<Value> {
    let b: CreateBoardBody = parse(v)?;
    let path = write(&s, &h, move |w| w.create_board(&b.project, &b.board.name, &b.board.key, &b.board.desc)).await?;
    Ok(Json(json!({ "path": path })))
}

async fn update_board(
    State(s): State<AppState>,
    Extension(caller): Extension<Caller>,
    h: HeaderMap,
    Path((project, board)): Path<(String, String)>,
    Json(v): Json<Value>,
) -> ApiResult<Value> {
    let p: PatchBody = parse(v)?;
    // 代码仓库地址和集成分支决定 agent 往哪推、界面把提交号链到哪：只有人能改（PRD §4）。
    // 仓库设在项目上：旧客户端改白板时给的写到白板所在的项目
    if p.repo.is_some() || p.branch.is_some() {
        if let Caller::Agent { .. } = caller {
            return Err(ApiError(BoardError::code(ErrorCode::NotLoggedIn)));
        }
    }
    let path = format!("{project}/{board}");
    write(&s, &h, move |w| {
        w.update_board(&path, p.name.as_deref(), p.desc.as_deref(), p.readme.as_deref())?;
        if let Some(on) = p.auto {
            w.set_board_auto(&path, on)?;
        }
        if p.repo.is_some() || p.branch.is_some() {
            w.set_repo_branch(&path, p.repo.as_deref(), p.branch.as_deref())?;
        }
        Ok(())
    })
    .await?;
    Ok(Json(json!({ "ok": true })))
}

/* ---------------- 定时建卡（PRD §4「定时建卡」）：只有人能改 ---------------- */

async fn create_card_cron(
    State(s): State<AppState>,
    Extension(caller): Extension<Caller>,
    h: HeaderMap,
    Path((project, board)): Path<(String, String)>,
    Json(v): Json<Value>,
) -> ApiResult<board_core::card_crons::CardCron> {
    auth::human(&caller)?;
    let p: board_core::card_crons::CardCronPatch = parse(v)?;
    let path = format!("{project}/{board}");
    Ok(Json(write(&s, &h, move |w| w.card_cron_create(&path, &p)).await?))
}

async fn update_card_cron(
    State(s): State<AppState>,
    Extension(caller): Extension<Caller>,
    h: HeaderMap,
    Path((project, board, id)): Path<(String, String, i64)>,
    Json(v): Json<Value>,
) -> ApiResult<board_core::card_crons::CardCron> {
    auth::human(&caller)?;
    let p: board_core::card_crons::CardCronPatch = parse(v)?;
    let path = format!("{project}/{board}");
    Ok(Json(write(&s, &h, move |w| w.card_cron_update(&path, id, &p)).await?))
}

async fn delete_card_cron(
    State(s): State<AppState>,
    Extension(caller): Extension<Caller>,
    h: HeaderMap,
    Path((project, board, id)): Path<(String, String, i64)>,
) -> ApiResult<Value> {
    auth::human(&caller)?;
    let path = format!("{project}/{board}");
    write(&s, &h, move |w| w.card_cron_delete(&path, id)).await?;
    Ok(Json(json!({ "ok": true })))
}

/// 「现在建一张」：同样受跳过规则约束，返回这条（带这一次的结果）
async fn run_card_cron(
    State(s): State<AppState>,
    Extension(caller): Extension<Caller>,
    h: HeaderMap,
    Path((project, board, id)): Path<(String, String, i64)>,
) -> ApiResult<board_core::card_crons::CardCron> {
    auth::human(&caller)?;
    let path = format!("{project}/{board}");
    Ok(Json(write(&s, &h, move |w| w.card_cron_run(&path, id)).await?))
}

async fn delete_board(State(s): State<AppState>, h: HeaderMap, Path((project, board)): Path<(String, String)>) -> ApiResult<Value> {
    let path = format!("{project}/{board}");
    write(&s, &h, move |w| w.delete_board(&path)).await?;
    Ok(Json(json!({ "ok": true })))
}

async fn create_label(State(s): State<AppState>, h: HeaderMap, Json(v): Json<Value>) -> ApiResult<Label> {
    let p: PatchBody = parse(v)?;
    let project = p.project.ok_or_else(|| BoardError::usage("缺少 project"))?;
    let name = p.name.unwrap_or_default();
    let l = write(&s, &h, move |w| w.create_label(&project, &name, p.color.as_deref(), p.human_only.unwrap_or(false))).await?;
    Ok(Json(l))
}

async fn update_label(State(s): State<AppState>, h: HeaderMap, Path(id): Path<i64>, Json(v): Json<Value>) -> ApiResult<Value> {
    let p: PatchBody = parse(v)?;
    let project = p.project.ok_or_else(|| BoardError::usage("缺少 project"))?;
    write(&s, &h, move |w| w.update_label(&project, id, p.name.as_deref(), p.color.as_deref(), p.human_only, p.priority)).await?;
    Ok(Json(json!({ "ok": true })))
}

async fn delete_label(State(s): State<AppState>, h: HeaderMap, Path((project, id)): Path<(String, i64)>) -> ApiResult<Value> {
    write(&s, &h, move |w| w.delete_label(&project, id)).await?;
    Ok(Json(json!({ "ok": true })))
}

/* ------------------------------ 卡片批量操作 ------------------------------ */

#[derive(Deserialize)]
struct CardBatchBody {
    board: String,
    ids: Vec<i64>,
    #[serde(flatten)]
    op: CardBatchOp,
}

/// `POST /api/cards/batch`：界面一次处理多张卡片的移动、稍后再做和回收站操作。
///
/// 只有人能用（访问令牌访问不到，规则引擎也只认人），agent 走单卡命令。每张卡片沿用单卡规则；
/// 一张失败只回滚这一张，其余继续。整个操作在一个写事务里，有改动时 rev 只加一次。
/// 返回 `{ ok, failed, rev }`，界面等加载到 rev 后撤掉乐观补丁。
async fn card_batch(State(s): State<AppState>, h: HeaderMap, Json(v): Json<Value>) -> ApiResult<CardBatchOut> {
    let p: CardBatchBody = parse(v)?;
    let client = client_of(&h);
    let out = s
        .db(move |st| {
            let batch = st.write(now_ms(), Origin::ui(client), |w| {
                let b = w.resolve(&p.board)?;
                w.card_batch(&b, &Actor::human(), &p.op, &p.ids)
            })?;
            Ok(CardBatchOut { batch, rev: st.rev()? })
        })
        .await?;
    s.0.poke.notify_one();
    Ok(Json(out))
}

#[derive(Serialize)]
struct CardBatchOut {
    #[serde(flatten)]
    batch: board_core::CardBatch,
    rev: i64,
}

/* ------------------------------ 标签批量操作 ------------------------------ */

#[derive(Deserialize)]
struct LabelBatchBody {
    board: String,
    ids: Vec<i64>,
    #[serde(default)]
    add: Vec<i64>,
    #[serde(default)]
    remove: Vec<i64>,
}

/// `POST /api/labels/batch`：界面批量条一次给多张卡片加、去标签（default/main#531）。
///
/// 只有人能用（访问令牌访问不到，规则引擎也只认人），agent 走单卡的 `board label`。规则和单卡标签命令相同；一个写事务、rev 只加一次。
/// 返回 `{ changed, failed, rev }`：标签真的变了的卡片，失败的卡片（不存在、在回收站里，不影响其他卡片），
/// 和写完后的 rev（界面等加载到这个 rev 就算刷新完，不用再多取一轮）
async fn label_batch(State(s): State<AppState>, h: HeaderMap, Json(v): Json<Value>) -> ApiResult<LabelBatchOut> {
    let p: LabelBatchBody = parse(v)?;
    let client = client_of(&h);
    let out = s
        .db(move |st| {
            let batch = st.write(now_ms(), Origin::ui(client), |w| {
                let b = w.resolve(&p.board)?;
                w.label_batch(&b, &Actor::human(), &p.ids, &p.add, &p.remove)
            })?;
            Ok(LabelBatchOut { batch, rev: st.rev()? })
        })
        .await?;
    s.0.poke.notify_one();
    Ok(Json(out))
}

#[derive(Serialize)]
struct LabelBatchOut {
    #[serde(flatten)]
    batch: board_core::LabelBatch,
    rev: i64,
}

#[derive(Deserialize)]
struct LabelOrderBody {
    project: String,
    /// 拖拽后的标签 id 顺序；没出现在里面的标签按原顺序补在后面
    ids: Vec<i64>,
}

/// `PUT /api/labels/order`：保存拖拽排序后的标签顺序。
///
/// ids 里的标签必须都属于这个项目、不能重复；任何一个不合法都整体拒绝、顺序不变。
async fn reorder_labels(State(s): State<AppState>, h: HeaderMap, Json(v): Json<Value>) -> ApiResult<Value> {
    let b: LabelOrderBody = parse(v)?;
    write(&s, &h, move |w| w.reorder_labels(&b.project, &b.ids)).await?;
    Ok(Json(json!({ "ok": true })))
}

/* ------------------------------ 工作流 ------------------------------ */

#[derive(Deserialize)]
struct NewStatusBody {
    name: String,
    #[serde(default)]
    color: Option<String>,
}

async fn create_status(
    State(s): State<AppState>,
    h: HeaderMap,
    Path((project, board)): Path<(String, String)>,
    Json(v): Json<Value>,
) -> ApiResult<Status> {
    let b: NewStatusBody = parse(v)?;
    let path = format!("{project}/{board}");
    Ok(Json(write(&s, &h, move |w| w.create_status(&path, &b.name, b.color.as_deref())).await?))
}

#[derive(Deserialize)]
struct OrderBody {
    keys: Vec<String>,
}

async fn reorder_statuses(
    State(s): State<AppState>,
    h: HeaderMap,
    Path((project, board)): Path<(String, String)>,
    Json(v): Json<Value>,
) -> ApiResult<Value> {
    let b: OrderBody = parse(v)?;
    let path = format!("{project}/{board}");
    write(&s, &h, move |w| w.reorder_statuses(&path, &b.keys)).await?;
    Ok(Json(json!({ "ok": true })))
}

async fn update_status(
    State(s): State<AppState>,
    h: HeaderMap,
    Path((project, board, key)): Path<(String, String, String)>,
    Json(v): Json<Value>,
) -> ApiResult<Value> {
    let p: StatusPatch = parse(v)?;
    let path = format!("{project}/{board}");
    write(&s, &h, move |w| w.update_status(&path, &key, p)).await?;
    Ok(Json(json!({ "ok": true })))
}

async fn delete_status(
    State(s): State<AppState>,
    h: HeaderMap,
    Path((project, board, key)): Path<(String, String, String)>,
) -> ApiResult<Value> {
    let path = format!("{project}/{board}");
    write(&s, &h, move |w| w.delete_status(&path, &key)).await?;
    Ok(Json(json!({ "ok": true })))
}

#[derive(Deserialize)]
struct FlowLayoutBody {
    /// 状态标识 → 位置；空对象表示复原默认布局
    tiles: std::collections::BTreeMap<String, Tile>,
}

async fn flow_layout(
    State(s): State<AppState>,
    h: HeaderMap,
    Path((project, board)): Path<(String, String)>,
    Json(v): Json<Value>,
) -> ApiResult<Value> {
    let b: FlowLayoutBody = parse(v)?;
    let path = format!("{project}/{board}");
    write(&s, &h, move |w| w.set_flow_layout(&path, &b.tiles)).await?;
    Ok(Json(json!({ "ok": true })))
}

/// 白板设置「保存布局」：body 和复原 / 拖动布局一样是 {tiles}
async fn save_flow_layout(
    State(s): State<AppState>,
    h: HeaderMap,
    Path((project, board)): Path<(String, String)>,
    Json(v): Json<Value>,
) -> ApiResult<Value> {
    let b: FlowLayoutBody = parse(v)?;
    let path = format!("{project}/{board}");
    write(&s, &h, move |w| w.save_flow_layout(&path, &b.tiles)).await?;
    Ok(Json(json!({ "ok": true })))
}

/// 白板设置「应用布局」
async fn apply_saved_layout(State(s): State<AppState>, h: HeaderMap, Path((project, board)): Path<(String, String)>) -> ApiResult<Value> {
    let path = format!("{project}/{board}");
    write(&s, &h, move |w| w.apply_saved_layout(&path)).await?;
    Ok(Json(json!({ "ok": true })))
}

#[derive(Deserialize)]
struct KeepSortedBody {
    #[serde(rename = "keepSorted")]
    keep_sorted: bool,
}

/// 白板设置「保留顺序」开关
async fn keep_sorted(
    State(s): State<AppState>,
    h: HeaderMap,
    Path((project, board)): Path<(String, String)>,
    Json(v): Json<Value>,
) -> ApiResult<Value> {
    let b: KeepSortedBody = parse(v)?;
    let path = format!("{project}/{board}");
    write(&s, &h, move |w| w.set_keep_sorted(&path, b.keep_sorted)).await?;
    Ok(Json(json!({ "ok": true })))
}

#[derive(Deserialize)]
struct EdgesBody {
    /// 要加上的连线 [起点, 终点]
    #[serde(default)]
    add: Vec<(String, String)>,
    /// 要去掉的连线
    #[serde(default)]
    remove: Vec<(String, String)>,
}

async fn flow_edges(
    State(s): State<AppState>,
    h: HeaderMap,
    Path((project, board)): Path<(String, String)>,
    Json(v): Json<Value>,
) -> ApiResult<Value> {
    let b: EdgesBody = parse(v)?;
    let path = format!("{project}/{board}");
    write(&s, &h, move |w| w.update_edges(&path, &b.add, &b.remove)).await?;
    Ok(Json(json!({ "ok": true })))
}

/* ------------------------------ 实时推送 ------------------------------ */

/// 实时推送每隔多久查一次自己的会话 / 令牌还在不在（#510）
pub const STREAM_CHECK: Duration = Duration::from_secs(20);

async fn stream(State(s): State<AppState>, Extension(caller): Extension<Caller>) -> impl IntoResponse {
    let rx = s.0.tx.subscribe();
    let (rev, hosts) = s.db(|st| Ok((st.rev()?, st.hosts_rev()?))).await.unwrap_or((0, 0));
    let first = SseEvent::default().data(json!({ "rev": rev, "hosts": hosts, "events": [] }).to_string());
    let (session, token) = match caller {
        Caller::Human { session, .. } => (session, None),
        Caller::Agent { token } => (None, Some(token)),
    };
    let watch = s.0.sessions.subscribe();
    let every = Duration::from_millis(s.0.stream_check.load(std::sync::atomic::Ordering::Relaxed));
    let mut tick = tokio::time::interval_at(tokio::time::Instant::now() + every, every);
    tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
    let rest = futures_util::stream::unfold((rx, watch, tick, s, session, token), |(mut rx, mut watch, mut tick, s, session, token)| async move {
        loop {
            let watching = session.is_some() || token.is_some();
            // 有人退出登录、吊销令牌（`watch` 马上通知），或者到了定时检查（会话自然过期、别的进程吊销了令牌）：
            // 自己的会话 / 令牌没了就断开（重连时会得到 401，回到登录页）
            // 定时检查先轮到时，排着的推送还在 `rx` 里，检查完（还在）下一圈照样发出去，不会丢
            let check = tokio::select! {
                r = rx.recv() => {
                    let ev = match r {
                        Ok(msg) => SseEvent::default().data(&*msg),
                        // 落后太多：让界面整体刷新一次
                        Err(broadcast::error::RecvError::Lagged(_)) => SseEvent::default().data(json!({ "rev": -1, "hosts": -1, "events": [] }).to_string()),
                        Err(broadcast::error::RecvError::Closed) => return None,
                    };
                    return Some((Ok::<_, Infallible>(ev), (rx, watch, tick, s, session, token)));
                }
                changed = watch.changed(), if watching => {
                    if changed.is_err() {
                        return None;
                    }
                    true
                }
                _ = tick.tick(), if watching => true,
            };
            if check {
                if !watching {
                    debug_assert!(false, "没有会话时不应检查登录态");
                    continue;
                }
                let alive = if let Some(h) = session.clone() {
                    s.db(move |st| auth::session_alive(st.conn(), &h, now_ms())).await.unwrap_or(false)
                } else if let Some(t) = token {
                    s.db(move |st| auth::token_alive(st.conn(), t)).await.unwrap_or(false)
                } else {
                    debug_assert!(false, "没有会话时不应检查登录态");
                    continue;
                };
                if !alive {
                    return None;
                }
            }
        }
    });
    let stream = futures_util::StreamExt::chain(futures_util::stream::once(async move { Ok(first) }), rest);
    // X-Accel-Buffering：让 nginx 等反向代理不要缓冲推送
    (
        [("x-accel-buffering", "no")],
        Sse::new(stream).keep_alive(KeepAlive::new().interval(Duration::from_secs(15))),
    )
}

/* ------------------------------ 界面 ------------------------------ */

async fn static_file(uri: Uri) -> Response {
    let path = uri.path().trim_start_matches('/');
    let path = if path.is_empty() { "index.html" } else { path };
    let (file, name) = match WebAssets::get(path) {
        Some(f) => (f, path),
        // 单页应用：其他路径都返回 index.html
        None => match WebAssets::get("index.html") {
            Some(f) => (f, "index.html"),
            None => {
                return (
                    StatusCode::NOT_FOUND,
                    "界面还没有构建：先在仓库根目录执行 npm run build:web，再重新编译 board-server",
                )
                    .into_response()
            }
        },
    };
    let cache = if name.starts_with("assets/") { "public, max-age=31536000, immutable" } else { "no-cache" };
    let mime = file.metadata.mimetype().to_string();
    let mut res = ([(header::CONTENT_TYPE, mime.clone()), (header::CACHE_CONTROL, cache.to_string())], file.data).into_response();
    if mime.starts_with("text/html") {
        res.headers_mut().insert(header::CONTENT_SECURITY_POLICY, header::HeaderValue::from_static(CSP));
    }
    res
}

/// 界面页面的内容安全策略（CSP）。卡片描述、评论来自 agent，Markdown 清理（web/src/lib/markdown.ts）之外的第二道屏障：
/// 就算漏进了脚本也执行不了，也不能把数据发到外站。
/// - script-src 只有同源文件：index.html 里不放内联脚本（首帧主题在 web/public/theme.js）
/// - style-src 允许内联：React 的 style 属性、index.html 首帧底色
/// - img-src：附件、data:/blob:（粘贴截图的预览）、GitHub 头像
/// - connect-src：同源接口和推送；ipc: / http://ipc.localhost 是桌面端（Tauri）调用本机命令的通道
pub const CSP: &str = "default-src 'self'; script-src 'self'; style-src 'self' 'unsafe-inline'; \
    img-src 'self' data: blob: https://avatars.githubusercontent.com; font-src 'self' data:; \
    connect-src 'self' ipc: http://ipc.localhost; object-src 'none'; base-uri 'none'; form-action 'self'; frame-ancestors 'none'";

#[cfg(test)]
mod tests {
    use super::{response_level, ApiError, Quiet, CSP};
    use axum::body::Body;
    use axum::response::IntoResponse;
    use board_core::{BoardError, ErrorCode};

    /// 测试用的日志收集器：把 tracing 的输出写进内存
    #[derive(Clone, Default)]
    struct Sink(std::sync::Arc<std::sync::Mutex<Vec<u8>>>);

    struct SinkWriter(Sink);

    impl std::io::Write for SinkWriter {
        fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
            self.0.0.lock().unwrap().extend_from_slice(buf);
            Ok(buf.len())
        }
        fn flush(&mut self) -> std::io::Result<()> {
            Ok(())
        }
    }

    fn capture(f: impl FnOnce()) -> String {
        let sink = Sink::default();
        let sub = tracing_subscriber::fmt()
            .with_writer({
                let sink = sink.clone();
                move || SinkWriter(sink.clone())
            })
            .with_ansi(false)
            .with_max_level(tracing::Level::TRACE)
            .finish();
        tracing::subscriber::with_default(sub, f);
        let out = String::from_utf8(sink.0.lock().unwrap().clone()).unwrap();
        out
    }

    #[test]
    fn internal_errors_are_logged_with_reason_path_and_caller() {
        let text = capture(|| {
            let span = tracing::info_span!("http", method = "POST", path = "/api/files", who = "claude/opus-5.5");
            let _guard = span.enter();
            let res = ApiError(BoardError::new(ErrorCode::Internal, "文件错误：磁盘已满")).into_response();
            assert_eq!(res.status(), axum::http::StatusCode::INTERNAL_SERVER_ERROR);
        });
        assert!(text.contains("ERROR"), "没有 ERROR：{text}");
        assert!(text.contains("文件错误：磁盘已满"), "没有原因：{text}");
        assert!(text.contains("path=\"/api/files\"") || text.contains("path=/api/files"), "没有路径：{text}");
        assert!(
            text.contains("who=\"claude/opus-5.5\"") || text.contains("who=claude/opus-5.5"),
            "没有调用者：{text}"
        );
        // 普通错误（例如参数不对）不写 ERROR，只有响应体
        let text = capture(|| {
            let _ = ApiError(BoardError::usage("参数不对")).into_response();
        });
        assert!(!text.contains("ERROR"), "普通错误不该写 ERROR：{text}");
    }

    #[test]
    fn quiet_success_is_debug_but_quiet_failures_stay_info() {
        let mut ok = axum::response::Response::new(Body::empty());
        ok.extensions_mut().insert(Quiet);
        assert_eq!(response_level(&ok), tracing::Level::DEBUG);
        let mut failed = axum::response::Response::new(Body::empty());
        failed.extensions_mut().insert(Quiet);
        *failed.status_mut() = axum::http::StatusCode::INTERNAL_SERVER_ERROR;
        assert_eq!(response_level(&failed), tracing::Level::INFO, "失败的心跳仍要记 INFO");
        let plain = axum::response::Response::new(Body::empty());
        assert_eq!(response_level(&plain), tracing::Level::INFO, "其他请求保持 INFO");
    }

    #[test]
    fn range_spans() {
        use super::{span_of, Span::*};
        let of = |r: &str| span_of(Some(r), 100);
        assert_eq!(span_of(None, 100), All);
        assert_eq!((of("bytes=0-"), of("bytes=0-1"), of("bytes=90-500")), (Part(0, 100), Part(0, 2), Part(90, 10)));
        assert_eq!((of("bytes=99-99"), of("bytes=-10"), of("bytes=-500")), (Part(99, 1), Part(90, 10), Part(0, 100)));
        assert_eq!((of("bytes=100-"), of("bytes=-0")), (Outside, Outside));
        for bad in ["bytes=", "bytes=-", "bytes=5-2", "bytes=a-b", "bytes=+1-2", "bytes=0-1,5-6", "items=0-1", "0-1"] {
            assert_eq!(of(bad), All, "{bad}");
        }
    }

    /// 页面的 CSP：脚本只能来自同源文件，不能 eval、不能内联；图片和请求不能发到外站（GitHub 头像、桌面端 IPC 除外）
    #[test]
    fn csp_directives() {
        let d: Vec<(&str, Vec<&str>)> = CSP
            .split(';')
            .map(|x| {
                let mut it = x.split_whitespace();
                (it.next().unwrap_or_default(), it.collect())
            })
            .collect();
        let get = |k: &str| d.iter().find(|(n, _)| *n == k).map(|(_, v)| v.clone()).unwrap_or_else(|| panic!("缺少 {k}"));
        assert_eq!(get("default-src"), ["'self'"]);
        assert_eq!(get("script-src"), ["'self'"]);
        assert_eq!(get("img-src"), ["'self'", "data:", "blob:", "https://avatars.githubusercontent.com"]);
        assert_eq!(get("connect-src"), ["'self'", "ipc:", "http://ipc.localhost"]);
        assert_eq!(get("object-src"), ["'none'"]);
        assert_eq!(get("base-uri"), ["'none'"]);
        assert_eq!(get("frame-ancestors"), ["'none'"]);
        assert!(!CSP.contains("unsafe-eval"));
        // index.html 不能有内联脚本（script-src 不允许），首帧主题在 public/theme.js
        let html = std::fs::read_to_string(concat!(env!("CARGO_MANIFEST_DIR"), "/../../web/index.html")).unwrap();
        for tag in html.split("<script").skip(1) {
            let head = &tag[..tag.find('>').unwrap()];
            assert!(head.contains("src="), "index.html 里有内联脚本：<script{head}>");
        }
    }
}
