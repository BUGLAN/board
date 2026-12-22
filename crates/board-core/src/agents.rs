//! agent 名字（PRD §3）。
//!
//! - 名字表只增不删：名字、首次 check 时间、最近一次心跳、令牌 ID，以及离线时间（在线时为空）。
//! - 在线：最近一次心跳在 50 秒以内（每 10 秒一次，连续 5 次没收到算离线），并且没有主动下线。
//! - `board check --as <名字>`：名字正被在线 agent 使用时 `NAME_TAKEN`；否则标为在线，心跳时间记为现在。
//!   查重和占用在同一个写事务里完成，同时 check 同一个名字只有一个成功。
//! - `board check --agent <标识>`（不带名字）：名字由服务端按这台机器、这个 agent 的设置生成（[`W::agent_check_generated`]），
//!   规则和 `board host` 派发时一样（[`crate::hosts::dispatch_agent_name`]）：`<机器名>/<模型名>-<推理强度>`，
//!   模型名后面按需要加 `-1`、`-2` …，只有在线的名字算占用；被占用时自动换下一个序号，不报 `NAME_TAKEN`。
//!   服务端查不到这台机器（没跑 board host、名字对不上）时退回 `<agent 标识>/<模型>`。服务端怎么知道是哪台机器：
//!   请求里带的机器名，或者令牌是某台在线机器的 board host 上报用的那个。
//! - `board beat`（agent 级心跳）：更新名字的心跳时间，并对这个名字持有、还没 final 的每张卡片
//!   做一次与 `board beat <ID>` 相同的心跳。名字已离线时 `NAME_OFFLINE`。
//! - `board beat --final`（不带 ID）：名字立刻离线。它持有的卡片不再收到心跳，按规则 7 在 50 秒内释放。
//! - 会话标识（防止同名会话互相干扰）：新版 CLI check 时要一个随机的会话标识，之后它的 agent 级心跳和 final 都带上；
//!   board host 开始派发时生成的名字属于那台 host。名字在线时，标识对不上（或没带）的 agent 级心跳和 final 被拒绝
//!   （`NAME_TAKEN`），名字的状态不变；属于 board host 的名字只有 board host 能发心跳、让它离线。
//!   旧版 CLI check 的名字没有标识，规则和以前一样。卡片级心跳（`board beat <ID>`）不看标识。
//! - 严格模式：带令牌的卡片命令、上传附件里的名字必须在线（[`R::require_online`]）。
//! - 只有上线、下线算变更（推送给界面）；只更新心跳时间的 `board beat` 不推送。

use crate::error::{BoardError, ErrorCode, Result};
use crate::model::*;
use crate::store::{cards_of, R, W};
use rusqlite::{params, OptionalExtension};
use serde_json::json;

pub(crate) const SCHEMA: &str = r#"
-- agent 名字（PRD §3）：只增不删。在线 = off_at 为空，并且最近一次心跳在 50 秒以内
CREATE TABLE IF NOT EXISTS agents (
  name       TEXT PRIMARY KEY,
  agent      TEXT,             -- 跑在哪个 agent 里（claude、dsh、codex …）：名字里不再带标识，界面画图标用它
  checked_at INTEGER NOT NULL, -- 首次 check 的时间
  beat_at    INTEGER NOT NULL, -- 最近一次心跳（check 也算一次）
  token      INTEGER,          -- 最近一次 check 用的访问令牌 ID
  off_at     INTEGER,          -- 离线的时间：board beat --final，或扫描发现心跳中断；在线时为空
  session    TEXT,             -- 最近一次 check 时占用它的会话：s:<随机标识>（新版 CLI）| host（board host 派发）；旧版 CLI 为空
  host_id    INTEGER           -- 最近一次 check 是在哪台机器上（hosts.id，机器改名不变）；认不出（没跑 board host）时为空
);
"#;

/// 从旧格式名字里认 agent 标识：`<agent 标识>-<机器名>/<模型名>`、`<agent 标识>/<模型名>`。
/// 只认内置 agent 的标识（自定义 agent 的旧名字认不出，保持空），大小写不敏感
pub(crate) fn legacy_agent_id(name: &str) -> Option<String> {
    let head = name.trim().split('/').next()?.trim().to_lowercase();
    if head.is_empty() {
        return None;
    }
    let mut ids: Vec<&str> = crate::agentdef::ids().collect();
    ids.sort_by_key(|id| std::cmp::Reverse(id.len()));
    ids.into_iter().find(|id| head == *id || head.starts_with(&format!("{id}-"))).map(str::to_string)
}

/// 旧数据库的名字表补上会话标识、机器、agent 标识几列；已有名字按旧格式解析一次补上 agent
pub(crate) fn migrate(conn: &rusqlite::Connection) -> rusqlite::Result<()> {
    let has_session: bool = conn.query_row("SELECT COUNT(*) FROM pragma_table_info('agents') WHERE name = 'session'", [], |r| r.get::<_, i64>(0))? > 0;
    if !has_session {
        conn.execute_batch("ALTER TABLE agents ADD COLUMN session TEXT")?;
    }
    let has_host: bool = conn.query_row("SELECT COUNT(*) FROM pragma_table_info('agents') WHERE name = 'host_id'", [], |r| r.get::<_, i64>(0))? > 0;
    if !has_host {
        conn.execute_batch("ALTER TABLE agents ADD COLUMN host_id INTEGER")?;
    }
    let has_agent: bool = conn.query_row("SELECT COUNT(*) FROM pragma_table_info('agents') WHERE name = 'agent'", [], |r| r.get::<_, i64>(0))? > 0;
    if !has_agent {
        conn.execute_batch("ALTER TABLE agents ADD COLUMN agent TEXT")?;
        let names: Vec<String> = {
            let mut st = conn.prepare("SELECT name FROM agents WHERE agent IS NULL")?;
            let rows = st.query_map([], |r| r.get(0))?.collect::<std::result::Result<_, _>>()?;
            rows
        };
        for name in names {
            if let Some(agent) = legacy_agent_id(&name) {
                conn.execute("UPDATE agents SET agent = ?2 WHERE name = ?1", params![name, agent])?;
            }
        }
    }
    Ok(())
}

/// 谁占用一个名字：决定之后谁能给它发 agent 级心跳、让它离线
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NameOwner<'a> {
    /// 旧版 CLI：没有会话标识，任何人都能发心跳和 final（和以前一样）
    Anyone,
    /// 新版 CLI 的一个会话：只接受带同一个标识的 agent 级心跳和 final
    Session(&'a str),
    /// board host 开始派发时生成的名字：只有 board host 能发 agent 级心跳、让它离线
    Host,
}

/// agent 级心跳是谁发的
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BeatBy<'a> {
    /// CLI（`board beat`、后台心跳、`board heartbeat stop`），带着 check 时拿到的会话标识（旧版 CLI 没有）
    Cli(Option<&'a str>),
    /// board host 替它派发的 agent 发的：只对 board host 生成的名字（`NameOwner::Host`）有效
    Host,
}

const HOST_OWNED: &str = "host";

fn stored(owner: NameOwner<'_>) -> Option<String> {
    match owner {
        NameOwner::Anyone => None,
        NameOwner::Session(s) => Some(format!("s:{s}")),
        NameOwner::Host => Some(HOST_OWNED.into()),
    }
}

/// 名字在线时，这次 agent 级心跳 / final 能不能被接受：标识对得上才行；名字没有标识（旧版 CLI check 的）时都接受。
/// `BeatBy::Host` 只放行 `board host` 自己派发时生成的名字（`session` 为 `host`）：别的机器（或会话）不能替
/// `NameOwner::Session` 的名字发 agent 级心跳、让它离线
fn allowed(session: Option<&str>, by: BeatBy<'_>) -> bool {
    match (session, by) {
        (None, _) => true,
        (Some(HOST_OWNED), BeatBy::Host) => true,
        (Some(_), BeatBy::Host) => false,
        (Some(HOST_OWNED), BeatBy::Cli(_)) => false,
        (Some(s), BeatBy::Cli(Some(mine))) => s.strip_prefix("s:") == Some(mine),
        (Some(_), BeatBy::Cli(None)) => false,
    }
}

fn not_yours(name: &str, session: Option<&str>, by: BeatBy<'_>) -> BoardError {
    let why = if session == Some(HOST_OWNED) {
        format!("名字「{name}」属于 board host 派发的会话：只有 board host 能给它发心跳、让它离线（派发会话里不用 heartbeat start / stop）")
    } else if matches!(by, BeatBy::Host) {
        format!("名字「{name}」现在属于另一个会话：board host 只能给自己派发生成的名字发心跳、让它离线，不能替它操作")
    } else {
        format!("名字「{name}」现在属于另一个会话（会话标识对不上）：不能替它发心跳或让它离线。你的名字要么 check 时得到了 NAME_TAKEN，要么已经被别的会话重新 check；换一个带后缀的名字 check")
    };
    BoardError::new(ErrorCode::NameTaken, why).with_detail(json!({ "name": name }))
}

/// 名字多久没有心跳算离线：连续 5 次（50 秒）
pub const NAME_GAP_MS: i64 = BEAT_MS * BEAT_MISSES;

/// 名字表里的一行：(最近一次心跳, 离线时间)
type Row = (i64, Option<i64>);

fn online(row: Option<Row>, now: i64) -> bool {
    matches!(row, Some((beat, None)) if beat + NAME_GAP_MS > now)
}

/// [`info_row`] 要的列
const INFO_COLS: &str = "name, agent, checked_at, beat_at, host_id, session";

/// 名字表的一行 → 对外的样子（持有的卡片另外查）。会话标识不往外给，只说是不是 board host 派发的
fn info_row(r: &rusqlite::Row<'_>) -> rusqlite::Result<AgentInfo> {
    Ok(AgentInfo {
        name: r.get(0)?,
        agent: r.get(1)?,
        checked_at: r.get(2)?,
        beat_at: r.get(3)?,
        host_id: r.get(4)?,
        dispatched: r.get::<_, Option<String>>(5)?.as_deref() == Some(HOST_OWNED),
        cards: vec![],
        session: None,
        modeled: None,
    })
}

/// 名字现在属于哪个会话（存的原样：s:<标识> | host | 空）
fn session_of(conn: &rusqlite::Connection, name: &str) -> Result<Option<String>> {
    Ok(conn.query_row("SELECT session FROM agents WHERE name = ?1", [name], |r| r.get(0)).optional()?.flatten())
}

fn offline(name: &str) -> BoardError {
    BoardError::new(
        ErrorCode::NameOffline,
        format!("名字「{name}」不在线：没有 check，或心跳中断超过 {} 秒，先 board check --as {name}", NAME_GAP_MS / 1000),
    )
    .with_detail(json!({ "name": name }))
}

impl<'a> R<'a> {
    fn agent_row(&self, name: &str) -> Result<Option<Row>> {
        Ok(self
            .conn
            .query_row("SELECT beat_at, off_at FROM agents WHERE name = ?1", [name], |r| Ok((r.get(0)?, r.get(1)?)))
            .optional()?)
    }

    /// 严格模式：带令牌的卡片命令、上传附件之前，名字必须在线，否则 `NAME_OFFLINE`
    pub fn require_online(&self, name: &str, now: i64) -> Result<()> {
        if online(self.agent_row(name)?, now) {
            Ok(())
        } else {
            Err(offline(name))
        }
    }

    /// 一个名字的情况（不管在不在线），以及它持有的卡片；没有 check 过时为空
    pub fn agent(&self, name: &str) -> Result<Option<AgentInfo>> {
        let row = self.conn.query_row(&format!("SELECT {INFO_COLS} FROM agents WHERE name = ?1"), [name], info_row).optional()?;
        let Some(mut info) = row else { return Ok(None) };
        info.cards = self.held(name)?;
        Ok(Some(info))
    }

    /// 在线的 agent（所有白板），按名字排序
    pub fn agents(&self, now: i64) -> Result<Vec<AgentInfo>> {
        let mut st = self.conn.prepare(&format!("SELECT {INFO_COLS} FROM agents WHERE off_at IS NULL AND beat_at + ?2 > ?1 ORDER BY name"))?;
        let mut out: Vec<AgentInfo> = st.query_map(params![now, NAME_GAP_MS], info_row)?.collect::<std::result::Result<_, _>>()?;
        for info in &mut out {
            info.cards = self.held(&info.name)?;
        }
        Ok(out)
    }

    /// 名字持有的卡片（按项目、白板的顺序）
    fn held(&self, name: &str) -> Result<Vec<HeldCard>> {
        let mut st = self.conn.prepare(
            "SELECT c.board, b.project || '/' || b.key, c.id FROM cards c
             JOIN boards b ON b.id = c.board
             JOIN projects p ON p.key = b.project
             WHERE c.holder = ?1 AND c.deleted_at IS NULL ORDER BY p.sort, p.created_at, b.sort, b.created_at, c.id",
        )?;
        let rows: Vec<(i64, String, i64)> =
            st.query_map([name], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))?.collect::<std::result::Result<_, _>>()?;
        let mut out = vec![];
        for (b, path, id) in rows {
            if let Some(card) = cards_of(self.conn, b, Some(id))?.pop() {
                out.push(HeldCard { board: path, card });
            }
        }
        Ok(out)
    }
}

impl<'a> W<'a> {
    /// `board check --as <名字>`（旧版 CLI，名字没有会话标识）：见 [`W::agent_check_owned`]。
    /// 生产路径都走 `agent_check_owned`（服务端带会话、board host 带 [`NameOwner::Host`]），只有测试用它
    #[cfg(test)]
    pub fn agent_check(&mut self, name: &str, token: Option<i64>) -> Result<AgentInfo> {
        self.agent_check_owned(name, token, NameOwner::Anyone)
    }

    /// `board check --as <名字>`：格式不对 `USAGE`；正被在线 agent 使用 `NAME_TAKEN`；
    /// 否则标为在线，心跳时间记为现在（首次 check 时间保留第一次的），记下名字现在属于谁。
    /// 新版 CLI 的会话：返回里带上会话标识（只在这里返回一次）
    pub fn agent_check_owned(&mut self, name: &str, token: Option<i64>, owner: NameOwner<'_>) -> Result<AgentInfo> {
        self.agent_check_with_agent(None, name, None, token, owner)
    }

    /// 同 [`W::agent_check_owned`]，另外记下在哪台机器上：按带了的机器名、令牌认（同 [`W::agent_check_generated`]），认不出时为空
    pub fn agent_check_named(&mut self, host: Option<&str>, name: &str, token: Option<i64>, owner: NameOwner<'_>) -> Result<AgentInfo> {
        let host = self.caller_host(host, token)?.map(|h| h.id);
        self.agent_check_with_agent(None, name, host, token, owner)
    }

    /// check 的会话在哪台在线的机器上：「带了的机器名 → 令牌是它的 board host 用的那个」；查不到时为空
    fn caller_host(&self, host: Option<&str>, token: Option<i64>) -> Result<Option<crate::hosts::HostInfo>> {
        match host.map(str::trim).filter(|h| !h.is_empty()) {
            Some(h) => crate::hosts::named_host(self.tx, h, self.now),
            None => token.map_or(Ok(None), |t| crate::hosts::host_by_token(self.tx, t, self.now)),
        }
    }

    /// 同 [`W::agent_check_owned`]，另外记下这个名字跑在哪个 agent 里（服务端生成名字、board host 派发时知道）。
    /// `agent` 为空时保留名字表里原来的标识（`--as` 重复 check 不会把它清掉）；`host` 是这次在哪台机器上，认不出时为空
    pub fn agent_check_with_agent(
        &mut self,
        agent: Option<&str>,
        name: &str,
        host: Option<i64>,
        token: Option<i64>,
        owner: NameOwner<'_>,
    ) -> Result<AgentInfo> {
        check_agent_name(name).map_err(BoardError::usage)?;
        if online(self.read().agent_row(name)?, self.now) {
            return Err(BoardError::new(
                ErrorCode::NameTaken,
                format!("名字「{name}」正被在线 agent 使用：加一个和本会话相关的后缀（例如任务名或分支名）再 check，例如 {name}-<后缀>"),
            )
            .with_detail(json!({ "name": name })));
        }
        self.tx.execute(
            "INSERT INTO agents (name, agent, checked_at, beat_at, token, off_at, session, host_id) VALUES (?1, ?2, ?3, ?3, ?4, NULL, ?5, ?6)
             ON CONFLICT (name) DO UPDATE SET agent = COALESCE(excluded.agent, agent), beat_at = excluded.beat_at,
               token = excluded.token, off_at = NULL, session = excluded.session, host_id = excluded.host_id",
            params![name, agent, self.now, token, stored(owner), host],
        )?;
        self.changed = true;
        let mut info = self.read().agent(name)?.ok_or_else(|| offline(name))?;
        if let NameOwner::Session(s) = owner {
            info.session = Some(s.to_string());
        }
        Ok(info)
    }

    /// agent 级心跳 `board beat`：更新名字的心跳时间；对这个名字持有、还没 final 的每张卡片做一次心跳
    /// （与 `board beat <ID>` 相同）。名字不在线时 `NAME_OFFLINE`。
    ///
    /// `done`（`board beat --final`）：名字立刻离线；已经离线时什么也不做。返回名字的情况和它持有的卡片。
    /// 不带会话标识（旧版 CLI 的写法）：见 [`W::agent_beat_by`]。
    /// CLI 和 board host 都传了会话标识/来源（`agent_beat_by`），只有测试用不带标识的这一个
    #[cfg(test)]
    pub fn agent_beat(&mut self, name: &str, done: bool) -> Result<AgentInfo> {
        self.agent_beat_by(name, done, BeatBy::Cli(None))
    }

    /// `board check --agent <标识>`（不带名字）：按这台机器、这个 agent 的设置生成名字并 check。
    ///
    /// `host` 是请求里带的机器名（`~/.board/config.toml` 的 `[host] name`），`token` 是这次请求用的访问令牌。
    /// 机器按这个顺序认：带了的机器名（在这台机器在线时）→ 令牌是它的 board host 上报用的那个。查不到时没有机器名，
    /// 名字退回 `<agent 标识>/<模型>`。模型、强度按 `board host` 派发时同样的顺序取：机器设置里选的 → board host 上报的
    /// `model`、`effort`（配置文件 → 内置模板默认值）→ agent 标识。不带名字的 check 还没有名字，所以不怕重名：占用时自动换序号。
    pub fn agent_check_generated(&mut self, host: Option<&str>, agent: &str, token: Option<i64>, owner: NameOwner<'_>) -> Result<AgentInfo> {
        crate::hosts::check_agent_id(agent).map_err(BoardError::usage)?;
        if let Some(h) = host.map(str::trim).filter(|h| !h.is_empty()) {
            crate::hosts::check_host_name(h).map_err(BoardError::usage)?;
        }
        // 机器按「带了的机器名 → 令牌是它的 board host 用的那个」认；查不到时没有机器
        let found = self.caller_host(host, token)?;
        let host_id = found.as_ref().map(|h| h.id);
        // 名字：<机器名>/<模型名>-<强度>；没有机器时退回 <agent 标识>/<agent 标识>。被在线会话占用时都在末尾加 -1、-2 …
        // （同一个 free_agent_name：没有机器名、模型时第一段、第二段都是 agent 标识）
        let (name, modeled) = match found {
            Some(m) => {
                let (model, effort, set) = crate::hosts::name_opts_for_transaction(&m, agent);
                (self.free_agent_name(agent, &m.name, &model, &effort)?, set)
            }
            None => (self.free_agent_name(agent, "", "", "")?, false),
        };
        let mut info = self.agent_check_with_agent(Some(agent), &name, host_id, token, owner)?;
        // 名字里的模型和这台机器、这个 agent 的设置对不上（机器改名了、模型不是这个）：之后按设置里的修正
        info.modeled = Some(modeled);
        Ok(info)
    }

    /// 同 [`W::agent_beat`]，说明是谁发的：名字在线、而且属于某个会话时，标识对不上的拒绝（`NAME_TAKEN`），名字的状态不变
    pub fn agent_beat_by(&mut self, name: &str, done: bool, by: BeatBy<'_>) -> Result<AgentInfo> {
        let row = self.read().agent_row(name)?;
        let is_online = online(row, self.now);
        if is_online {
            let session = session_of(self.tx, name)?;
            if !allowed(session.as_deref(), by) {
                return Err(not_yours(name, session.as_deref(), by));
            }
        }
        if done {
            if row.is_none() {
                return Err(offline(name));
            }
            if is_online {
                self.tx.execute("UPDATE agents SET off_at = ?2 WHERE name = ?1", params![name, self.now])?;
                self.changed = true;
            }
            return self.read().agent(name)?.ok_or_else(|| offline(name));
        }
        if !is_online {
            return Err(offline(name));
        }
        self.tx.execute("UPDATE agents SET beat_at = ?2 WHERE name = ?1", params![name, self.now])?;
        let boards: Vec<i64> =
            self.collect("SELECT DISTINCT board FROM cards WHERE holder = ?1 AND final_at IS NULL AND deleted_at IS NULL", [name], |r| r.get(0))?;
        let actor = Actor::agent(name);
        for b in boards {
            // 先释放这块白板上已经到期的领取（规则 7），再给还持有的卡片发心跳
            self.sweep_board(b)?;
            let ids: Vec<i64> = self.collect(
                "SELECT id FROM cards WHERE board = ?1 AND holder = ?2 AND final_at IS NULL AND deleted_at IS NULL",
                params![b, name],
                |r| r.get(0),
            )?;
            for id in ids {
                self.beat_card(b, id, &actor)?;
            }
        }
        self.read().agent(name)?.ok_or_else(|| offline(name))
    }

    /// 心跳中断超过 50 秒的名字标为离线（服务端每秒扫描一次）。返回离线的个数
    pub(crate) fn sweep_agents(&mut self) -> Result<usize> {
        let n = self.tx.execute(
            "UPDATE agents SET off_at = beat_at + ?2 WHERE off_at IS NULL AND beat_at + ?2 <= ?1",
            params![self.now, NAME_GAP_MS],
        )?;
        if n > 0 {
            self.changed = true;
        }
        Ok(n)
    }
}
