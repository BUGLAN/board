use super::*;
use crate::profiles::{self, Profile};
use serde_json::Value;
use sha2::{Digest, Sha256};

pub(crate) const SCHEMA: &str = r#"
-- 团队任务独立于卡片派发。成员绑定机器、角色和工作目录，所有轮次都有独立的授权和结果。
CREATE TABLE IF NOT EXISTS teams (
  id INTEGER PRIMARY KEY AUTOINCREMENT,
  name TEXT NOT NULL,
  harness TEXT NOT NULL,
  session TEXT NOT NULL,
  host TEXT NOT NULL,
  project TEXT,
  token INTEGER NOT NULL,
  key_hash BLOB NOT NULL,
  closed_at INTEGER
);
CREATE UNIQUE INDEX IF NOT EXISTS teams_active_session
  ON teams(host, harness, session) WHERE closed_at IS NULL;

CREATE TABLE IF NOT EXISTS team_members (
  id INTEGER PRIMARY KEY AUTOINCREMENT,
  team INTEGER NOT NULL REFERENCES teams(id),
  name TEXT NOT NULL,
  host_id INTEGER NOT NULL,
  host TEXT NOT NULL,
  profile TEXT NOT NULL,
  cwd TEXT,
  code INTEGER NOT NULL,
  acp TEXT,
  removed_at INTEGER
);
CREATE UNIQUE INDEX IF NOT EXISTS team_members_active_name
  ON team_members(team, name COLLATE NOCASE) WHERE removed_at IS NULL;
CREATE INDEX IF NOT EXISTS team_members_host ON team_members(host_id, id);

CREATE TABLE IF NOT EXISTS team_tasks (
  id INTEGER PRIMARY KEY AUTOINCREMENT,
  member INTEGER NOT NULL REFERENCES team_members(id),
  text TEXT NOT NULL,
  card TEXT,
  version INTEGER NOT NULL DEFAULT 1,
  state TEXT NOT NULL DEFAULT 'queued',
  result TEXT
);
CREATE INDEX IF NOT EXISTS team_tasks_member ON team_tasks(member, id);

CREATE TABLE IF NOT EXISTS team_rounds (
  id INTEGER PRIMARY KEY AUTOINCREMENT,
  task INTEGER NOT NULL REFERENCES team_tasks(id),
  member INTEGER NOT NULL REFERENCES team_members(id),
  version INTEGER NOT NULL,
  text TEXT NOT NULL,
  state TEXT NOT NULL DEFAULT 'queued',
  runtime TEXT,                      -- 开始时固定的 agent、模型和环境
  instance TEXT,
  key_hash BLOB,
  cancel INTEGER NOT NULL DEFAULT 0,
  declaration TEXT,
  question INTEGER NOT NULL DEFAULT 0,
  output TEXT NOT NULL DEFAULT '',
  reason TEXT,
  acp TEXT,
  cwd TEXT,
  lines TEXT NOT NULL DEFAULT '[]',
  reported INTEGER NOT NULL DEFAULT 0,
  late TEXT,                        -- 在该轮已经结算后补回的最终报告
  UNIQUE(task, version)
);
CREATE INDEX IF NOT EXISTS team_rounds_member ON team_rounds(member, state, id);
CREATE UNIQUE INDEX IF NOT EXISTS team_rounds_running ON team_rounds(member) WHERE state = 'running';
CREATE UNIQUE INDEX IF NOT EXISTS team_rounds_key ON team_rounds(key_hash) WHERE key_hash IS NOT NULL;

CREATE TABLE IF NOT EXISTS team_messages (
  id INTEGER PRIMARY KEY AUTOINCREMENT,
  team INTEGER NOT NULL REFERENCES teams(id),
  round INTEGER NOT NULL REFERENCES team_rounds(id),
  kind TEXT NOT NULL,
  text TEXT NOT NULL,
  state TEXT NOT NULL,
  at INTEGER NOT NULL,
  delivery_at INTEGER
);
CREATE INDEX IF NOT EXISTS team_messages_team ON team_messages(team, state, id);
"#;

/// 发给 board host 的一轮团队对话。消息和取消都按轮次 id 区分。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TeamJob {
    pub id: i64,
    pub member: i64,
    pub task: i64,
    pub version: i64,
    pub code: bool,
    pub project: Option<String>,
    pub chat: ChatTask,
    pub running: bool,
}

/// board host 完成本轮后的回报。返回成功前可重试同一回报。
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct TeamReport {
    pub acp: Option<String>,
    pub cwd: Option<String>,
    pub idle: Option<String>,
    pub error: Option<String>,
    pub output: String,
    pub lines: Vec<String>,
}

#[derive(Clone)]
struct Team {
    id: i64,
    name: String,
    harness: String,
    session: String,
    host: String,
    project: Option<String>,
    active: bool,
}

struct Member {
    id: i64,
    name: String,
    host_id: i64,
    host: String,
    profile: Profile,
    cwd: Option<String>,
    acp: Option<String>,
    code: bool,
    active: bool,
}

const MEMBER_COLS: &str = "m.id, m.name, m.host_id, COALESCE(h.name, m.host), m.profile, m.cwd, m.acp, m.code, m.removed_at IS NULL";

fn member_row(r: &rusqlite::Row<'_>) -> rusqlite::Result<Member> {
    let profile: String = r.get(4)?;
    let profile = serde_json::from_str(&profile)
        .map_err(|e| rusqlite::Error::FromSqlConversionFailure(4, rusqlite::types::Type::Text, Box::new(e)))?;
    Ok(Member {
        id: r.get(0)?,
        name: r.get(1)?,
        host_id: r.get(2)?,
        host: r.get(3)?,
        profile,
        cwd: r.get(5)?,
        acp: r.get(6)?,
        code: r.get(7)?,
        active: r.get(8)?,
    })
}

#[derive(Deserialize)]
struct TeamRequest {
    op: String,
    #[serde(default)]
    team: i64,
    #[serde(default)]
    key: String,
    name: Option<String>,
    harness: Option<String>,
    session: Option<String>,
    host: Option<String>,
    project: Option<String>,
    member: Option<String>,
    profile: Option<String>,
    code: Option<bool>,
    text: Option<String>,
    card: Option<String>,
    task: Option<i64>,
    ids: Option<Vec<i64>>,
    state: Option<String>,
}

fn missing(what: &str) -> BoardError {
    BoardError::new(ErrorCode::NotFound, format!("{what}不存在"))
}

fn key_hash(key: &str) -> [u8; 32] {
    Sha256::digest(key.as_bytes()).into()
}

fn valid_key_input(key: &str) -> bool {
    key.len() == 64 && key.bytes().all(|b| b.is_ascii_hexdigit())
}

fn required<'a>(v: Option<&'a str>, what: &str, max: usize) -> Result<&'a str> {
    let text = v.unwrap_or_default().trim();
    if text.is_empty() {
        return Err(BoardError::usage(format!("{what}不能为空")));
    }
    if text.len() > max {
        return Err(BoardError::usage(format!("{what}过长，最多 {max} 字节")));
    }
    Ok(text)
}

fn text_input(text: &str) -> Result<&str> {
    required(Some(text), "消息", CHAT_TEXT_MAX)
}

fn encode(v: &impl Serialize) -> Result<String> {
    serde_json::to_string(v).map_err(|e| BoardError::new(ErrorCode::Internal, format!("保存团队数据失败：{e}")))
}

fn team_row(r: &rusqlite::Row<'_>) -> rusqlite::Result<Team> {
    Ok(Team {
        id: r.get(0)?,
        name: r.get(1)?,
        harness: r.get(2)?,
        session: r.get(3)?,
        host: r.get(4)?,
        project: r.get(5)?,
        active: r.get(6)?,
    })
}

fn task_row(r: &rusqlite::Row<'_>) -> rusqlite::Result<Value> {
    Ok(json!({
        "task": r.get::<_, i64>(0)?, "member": r.get::<_, String>(1)?,
        "version": r.get::<_, i64>(2)?, "state": r.get::<_, String>(3)?,
        "text": r.get::<_, String>(4)?, "card": r.get::<_, Option<String>>(5)?, "result": r.get::<_, Option<String>>(6)?,
    }))
}

fn round_row(r: &rusqlite::Row<'_>) -> rusqlite::Result<Value> {
    let log: String = r.get(9)?;
    let late: Option<String> = r.get(10)?;
    let lines = serde_json::from_str::<Vec<String>>(&log)
        .map_err(|e| rusqlite::Error::FromSqlConversionFailure(9, rusqlite::types::Type::Text, Box::new(e)))?;
    let late = late.as_deref().map(serde_json::from_str::<Value>).transpose()
        .map_err(|e| rusqlite::Error::FromSqlConversionFailure(10, rusqlite::types::Type::Text, Box::new(e)))?;
    Ok(json!({
        "id": r.get::<_, i64>(0)?, "task": r.get::<_, i64>(1)?, "version": r.get::<_, i64>(2)?,
        "state": r.get::<_, String>(3)?, "text": r.get::<_, String>(4)?, "report": r.get::<_, Option<String>>(5)?,
        "output": r.get::<_, String>(6)?, "reason": r.get::<_, Option<String>>(7)?,
        "cwd": r.get::<_, Option<String>>(8)?, "lines": lines, "late": late,
    }))
}

const ROUND_VIEW_COLS: &str = "id, task, version, state, text, declaration, output, reason, cwd, lines, late";

mod work;
impl W<'_> {
    /// 团队控制面。查询和修改用同一个校验，团队密钥仅与创建它的访问令牌一起有效。
    pub fn team_command(&mut self, token: i64, req: &Value, new_key: &str) -> Result<Value> {
        let req: TeamRequest = serde_json::from_value(req.clone()).map_err(|e| BoardError::usage(format!("团队请求格式不对：{e}")))?;
        match req.op.as_str() {
            "hosts" => return self.team_hosts(),
            "profiles" => return Ok(json!({ "profiles": self.read().profiles()? })),
            "create" => return self.team_create(token, &req, new_key),
            _ => {}
        }

        if !valid_key_input(&req.key) {
            return Err(missing("团队"));
        }
        let team = self.tx.query_row(
            "SELECT id, name, harness, session, host, project, closed_at IS NULL FROM teams WHERE id = ?1 AND token = ?2 AND key_hash = ?3",
            params![req.team, token, &key_hash(&req.key)[..]],
            team_row,
        ).optional()?.ok_or_else(|| missing("团队"))?;
        let task = || req.task.filter(|id| *id > 0).ok_or_else(|| BoardError::usage("缺少任务号"));
        let member = || required(req.member.as_deref(), "成员名", 96);
        match req.op.as_str() {
            "status" => return self.team_status(&team),
            "inbox" | "poll" => return self.team_inbox(&team, req.op == "poll"),
            "ack" | "delivered" => return self.team_ack(team.id, &req),
            "result" => return self.team_result(team.id, task()?),
            "logs" => return self.team_logs(team.id, member()?),
            "close" if !team.active => return Ok(json!({ "team": team.id, "active": false })),
            _ => {}
        }
        if !team.active {
            return Err(BoardError::usage("团队已经关闭"));
        }

        match req.op.as_str() {
            "spawn" => self.team_spawn(&team, member()?, &req),
            "assign" | "send" => {
                let member = self.team_find_member(team.id, member()?, true)?;
                let text = text_input(req.text.as_deref().unwrap_or_default())?;
                self.team_queue(&team, &member, text, &req)
            }
            "remove" | "stop" => {
                let member = self.team_find_member(team.id, member()?, true)?;
                self.team_stop(member.id, req.op == "remove")?;
                Ok(json!({ "member": member.name }))
            }
            "accept" => self.team_accept(team.id, task()?),
            "close" => {
                let members: Vec<i64> = self.collect("SELECT id FROM team_members WHERE team = ?1 AND removed_at IS NULL", [team.id], |r| r.get(0))?;
                for id in members {
                    self.team_stop(id, true)?;
                }
                self.tx.execute("UPDATE teams SET closed_at = ?2 WHERE id = ?1", params![team.id, self.now])?;
                self.touch_hosts();
                Ok(json!({ "team": team.id, "active": false }))
            }
            _ => Err(BoardError::usage("不认识这个团队操作")),
        }
    }

    fn team_hosts(&self) -> Result<Value> {
        let mut out = vec![];
        for h in self.read().host_rows()? {
            if !h.online(self.now) {
                continue;
            }
            let free = self.candidate(&h)?.free.max(0);
            let info = h.info(self.now);
            out.push(json!({
                "id": h.id, "name": h.name, "online": true, "teams": h.teams, "free": free,
                "max": h.max, "paused": h.paused, "ready": h.teams && Self::can_start(&h, self.now) && free > 0,
                "fits": info.fits, "agents": info.agents, "run": h.run,
            }));
        }
        Ok(json!({ "hosts": out }))
    }

    fn team_create(&mut self, token: i64, req: &TeamRequest, key: &str) -> Result<Value> {
        let name = required(req.name.as_deref(), "团队名", 192)?;
        let session = required(req.session.as_deref(), "主控会话标识", 256)?;
        let host = required(req.host.as_deref(), "主控机器", 192)?;
        let harness = required(req.harness.as_deref(), "主控 Harness", 16)?;
        if !matches!(harness, "codex" | "claude" | "dsh") {
            return Err(BoardError::usage("主控 Harness 必须是 codex、claude 或 dsh"));
        }
        if !valid_key_input(key) {
            return Err(BoardError::new(ErrorCode::Internal, "无法生成团队密钥"));
        }
        let project = req.project.as_deref().map(str::trim).filter(|s| !s.is_empty());
        if let Some(p) = project {
            self.project_exists(p)?;
        }
        let n = self.tx.execute(
            "INSERT INTO teams (name, harness, session, host, project, token, key_hash) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)
             ON CONFLICT DO NOTHING",
            params![name, harness, session, host, project, token, &key_hash(key)[..]],
        )?;
        if n == 0 {
            return Err(BoardError::usage("这个主控会话已经绑定了一个活跃团队"));
        }
        let team = self.tx.last_insert_rowid();
        self.touch_hosts();
        Ok(json!({ "team": team, "key": key }))
    }

    fn team_status(&self, team: &Team) -> Result<Value> {
        let members = self.collect(
            &format!("SELECT {MEMBER_COLS}, (SELECT MAX(id) FROM team_tasks WHERE member = m.id)
                      FROM team_members m LEFT JOIN hosts h ON h.id = m.host_id WHERE m.team = ?1 ORDER BY m.id"),
            [team.id],
            |r| {
                let m = member_row(r)?;
                Ok(json!({ "id": m.id, "member": m.name, "profile": m.profile.name, "host": m.host, "code": m.code, "active": m.active, "task": r.get::<_, Option<i64>>(9)? }))
            },
        )?;
        let tasks = self.collect(
            "SELECT t.id, m.name, t.version, t.state, t.text, t.card, t.result
             FROM team_tasks t JOIN team_members m ON m.id = t.member WHERE m.team = ?1 ORDER BY t.id",
            [team.id],
            task_row,
        )?;
        Ok(json!({
            "team": team.id, "name": team.name, "host": team.host, "session": team.session,
            "harness": team.harness, "project": team.project, "active": team.active, "members": members, "tasks": tasks,
        }))
    }

    fn team_find_member(&self, team: i64, name: &str, active: bool) -> Result<Member> {
        self.tx.query_row(
            &format!("SELECT {MEMBER_COLS} FROM team_members m LEFT JOIN hosts h ON h.id = m.host_id
                      WHERE m.team = ?1 AND m.name = ?2 COLLATE NOCASE AND (?3 = 0 OR m.removed_at IS NULL)
                      ORDER BY m.removed_at IS NULL DESC, m.id DESC LIMIT 1"),
            params![team, name, active],
            member_row,
        ).optional()?.ok_or_else(|| missing("团队成员"))
    }

    fn team_spawn(&mut self, team: &Team, name: &str, req: &TeamRequest) -> Result<Value> {
        let profile_key = required(req.profile.as_deref(), "角色", 96)?;
        let profile = self.read().profile_by(profile_key)?.ok_or_else(|| profiles::no_such_profile(profile_key))?;
        let code = req.code.unwrap_or_default();
        if code && team.project.is_none() {
            return Err(BoardError::usage("代码成员需要团队关联项目"));
        }
        let (host, cwd) = if let Some(name) = req.host.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
            let h = self.host_row(name)?.ok_or_else(|| no_such_host(name))?;
            let cwd = self.team_spawn_fit(team, &profile, &h)?;
            (h, cwd)
        } else {
            let mut candidates = vec![];
            for h in self.read().host_rows()? {
                let cwd = match self.team_spawn_fit(team, &profile, &h) {
                    Ok(cwd) => cwd,
                    Err(e) if e.code != ErrorCode::Internal => continue,
                    Err(e) => return Err(e),
                };
                let slots = self.candidate(&h)?;
                if slots.free > 0 {
                    let members: i64 = self.tx.query_row(
                        "SELECT COUNT(*) FROM team_members WHERE host_id = ?1 AND team = ?2 AND removed_at IS NULL",
                        params![h.id, team.id], |r| r.get(0),
                    )?;
                    candidates.push((slots, members, h, cwd));
                }
            }
            // 同样的空位数时尽量分散同队成员，连续加人后可以立即并行分工。
            let chosen = candidates.into_iter().max_by(|(a, am, _, _), (b, bm, _, _)| {
                a.free.cmp(&b.free).then(bm.cmp(am)).then(b.last_at.cmp(&a.last_at)).then(b.name.cmp(&a.name))
            }).ok_or_else(|| {
                BoardError::usage(format!("没有能跑角色「{}」且有空位的在线机器", profile.name))
            })?;
            (chosen.2, chosen.3)
        };
        let n = self.tx.execute(
            "INSERT INTO team_members (team, name, host_id, host, profile, cwd, code) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)
             ON CONFLICT DO NOTHING",
            params![team.id, name, host.id, host.name, encode(&profile)?, cwd, code],
        )?;
        if n == 0 {
            return Err(BoardError::usage(format!("已经有成员「{name}」")));
        }
        let id = self.tx.last_insert_rowid();
        self.touch_hosts();
        Ok(json!({ "member": name, "id": id, "host": host.name, "profile": profile.name }))
    }

    fn team_spawn_fit(&self, team: &Team, profile: &Profile, h: &HostRow) -> Result<Option<String>> {
        if !h.teams || !Self::can_start(h, self.now) {
            return Err(BoardError::usage(format!("机器「{}」现在不能接团队任务", h.name)));
        }
        profiles::fit(profile, h, self.now).map_err(|why| {
            BoardError::new(ErrorCode::AgentNotOnHost, format!("机器「{}」没有适合角色「{}」的 agent：{why}", h.name, profile.name))
        })?;
        team.project.as_deref().map(|p| self.chat_dir(h, p)).transpose()
    }

    fn team_result(&self, team: i64, task: i64) -> Result<Value> {
        let mut out = self.tx.query_row(
            "SELECT t.id, m.name, t.version, t.state, t.text, t.card, t.result FROM team_tasks t
             JOIN team_members m ON m.id = t.member WHERE m.team = ?1 AND t.id = ?2",
            params![team, task], task_row,
        ).optional()?.ok_or_else(|| missing("任务"))?;
        let rounds = self.collect(&format!("SELECT {ROUND_VIEW_COLS} FROM team_rounds WHERE task = ?1 ORDER BY id"), [task], round_row)?;
        let messages = self.collect(
            "SELECT n.id, r.version, n.kind, n.text, n.state, n.at FROM team_messages n
             JOIN team_rounds r ON r.id = n.round WHERE n.team = ?1 AND r.task = ?2 ORDER BY n.id",
            params![team, task],
            |r| Ok(json!({
                "id": r.get::<_, i64>(0)?, "version": r.get::<_, i64>(1)?, "kind": r.get::<_, String>(2)?,
                "text": r.get::<_, String>(3)?, "state": r.get::<_, String>(4)?, "at": r.get::<_, i64>(5)?,
            })),
        )?;
        out["rounds"] = json!(rounds);
        out["messages"] = json!(messages);
        Ok(out)
    }

    fn team_logs(&self, team: i64, member: &str) -> Result<Value> {
        let m = self.team_find_member(team, member, false)?;
        let rounds = self.collect(&format!("SELECT {ROUND_VIEW_COLS} FROM team_rounds WHERE member = ?1 ORDER BY id"), [m.id], round_row)?;
        Ok(json!({ "member": m.name, "rounds": rounds }))
    }

    fn team_queue(&mut self, team: &Team, member: &Member, text: &str, req: &TeamRequest) -> Result<Value> {
        let h = self.host_row(&member.host)?.filter(|h| h.id == member.host_id)
            .ok_or_else(|| no_such_host(&member.host))?;
        if h.online(self.now) {
            if !h.teams {
                return Err(BoardError::usage("这台机器上的 board host 不支持团队协作"));
            }
            profiles::fit(&member.profile, &h, self.now).map_err(|e| BoardError::new(ErrorCode::AgentNotOnHost, e))?;
        }
        let previous: Option<(i64, i64, String)> = self.tx.query_row(
            "SELECT id, version, state FROM team_tasks WHERE member = ?1 ORDER BY id DESC LIMIT 1",
            [member.id], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
        ).optional()?;
        let (id, version) = if req.op == "assign" {
            if previous.is_some_and(|(_, _, state)| !matches!(state.as_str(), "done" | "failed" | "canceled")) {
                return Err(BoardError::usage("成员还有未结算的任务，可以继续发消息或停止当前任务"));
            }
            let card = req.card.as_deref().map(str::trim).filter(|s| !s.is_empty());
            let card = card.map(|card| self.team_card(team, card)).transpose()?;
            self.tx.execute("INSERT INTO team_tasks (member, text, card) VALUES (?1, ?2, ?3)", params![member.id, text, card])?;
            (self.tx.last_insert_rowid(), 1)
        } else {
            let (id, version, state) = previous.ok_or_else(|| BoardError::usage("请先给成员分配一个任务"))?;
            if state == "done" {
                return Err(BoardError::usage("任务已经验收，可以分配新任务"));
            }
            let next = version + 1;
            self.tx.execute("UPDATE team_tasks SET version = ?2, state = 'queued', result = NULL WHERE id = ?1", params![id, next])?;
            // 新要求已经发出，尚未投递的旧通知转为历史。已提交的通知仍可在收件箱读到。
            self.tx.execute(
                "UPDATE team_messages SET state = 'superseded' WHERE state = 'pending' AND round IN (SELECT id FROM team_rounds WHERE task = ?1)",
                [id],
            )?;
            (id, next)
        };
        self.tx.execute(
            "INSERT INTO team_rounds (task, member, version, text) VALUES (?1, ?2, ?3, ?4)",
            params![id, member.id, version, text],
        )?;
        self.touch_hosts();
        Ok(json!({ "task": id, "version": version }))
    }

    fn team_card(&self, team: &Team, card: &str) -> Result<String> {
        let (board, card) = card.split_once('#').ok_or_else(|| BoardError::usage("卡片引用应为 项目/白板#数字"))?;
        let id = card.parse::<i64>().ok().filter(|id| *id > 0).ok_or_else(|| BoardError::usage("卡片引用应为 项目/白板#数字"))?;
        let (project, _) = board.split_once('/').ok_or_else(|| BoardError::usage("卡片引用应为 项目/白板#数字"))?;
        if team.project.as_deref().is_some_and(|p| p != project) {
            return Err(BoardError::usage("卡片应属于团队关联的项目"));
        }
        let board = self.resolve_exact(board)?;
        self.read().card(&board, id)?;
        Ok(format!("{}#{id}", board.path()))
    }

    fn team_accept(&mut self, team: i64, task: i64) -> Result<Value> {
        let owner_and_state: Option<String> = self.tx.query_row(
            "SELECT t.state FROM team_tasks t JOIN team_members m ON m.id = t.member WHERE t.id = ?1 AND m.team = ?2",
            params![task, team], |r| r.get(0),
        ).optional()?;
        match owner_and_state.as_deref() {
            Some("review") => {
                self.tx.execute("UPDATE team_tasks SET state = 'done' WHERE id = ?1", [task])?;
                self.touch_hosts();
            }
            Some("done") => {}
            Some(_) => return Err(BoardError::usage("任务没有提交待验收的结果")),
            None => return Err(missing("任务")),
        }
        Ok(json!({ "task": task, "state": "done" }))
    }

    fn team_stop(&mut self, member: i64, remove: bool) -> Result<()> {
        let n = self.tx.execute(
            "UPDATE team_tasks SET state = 'canceled', result = NULL WHERE member = ?1 AND state IN ('queued', 'running', 'waiting', 'review')",
            [member],
        )?;
        self.tx.execute("UPDATE team_rounds SET state = 'canceled', reason = '主控已停止' WHERE member = ?1 AND state = 'queued'", [member])?;
        let running = self.tx.execute("UPDATE team_rounds SET cancel = 1 WHERE member = ?1 AND state = 'running' AND cancel = 0", [member])?;
        self.tx.execute(
            "UPDATE team_messages SET state = 'superseded' WHERE state = 'pending'
             AND round IN (SELECT r.id FROM team_rounds r JOIN team_tasks t ON t.id = r.task WHERE r.member = ?1 AND t.state = 'canceled')",
            [member],
        )?;
        if remove {
            self.tx.execute("UPDATE team_members SET removed_at = ?2 WHERE id = ?1", params![member, self.now])?;
        }
        if n > 0 || running > 0 || remove {
            self.touch_hosts();
        }
        Ok(())
    }
}

mod messages;
mod view;

pub use view::{TeamMemberView, TeamMessageView, TeamTaskView, TeamView};

#[cfg(test)]
mod tests;
