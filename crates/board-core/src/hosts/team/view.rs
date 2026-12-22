//! 界面「可视化」用的团队只读视图（`GET /api/teams`）。
//! 单独列出能给界面的字段：主控会话标识、令牌、密钥、ACP 会话、工作目录、日志和完整输出都不在里面。
use super::*;
use std::collections::HashMap;

/// 正文最多带多少个字符：界面上只显示一两行，完整内容不发
const TEXT_CHARS: i64 = 200;
/// 每个团队带最近几条消息
const MESSAGES: i64 = 20;

#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct TeamView {
    pub id: i64,
    pub name: String,
    pub harness: String,
    pub host: String,
    pub project: Option<String>,
    pub members: Vec<TeamMemberView>,
    pub messages: Vec<TeamMessageView>,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct TeamMemberView {
    pub id: i64,
    pub name: String,
    pub host_id: i64,
    pub host: String,
    pub agent: String,
    pub profile_name: String,
    pub model: String,
    pub effort: String,
    pub running: bool,
    pub task: Option<TeamTaskView>,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct TeamTaskView {
    pub id: i64,
    pub version: i64,
    pub state: String,
    pub text: String,
    pub last: String,
    pub card: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct TeamMessageView {
    pub id: i64,
    /// 可能是已经移除的成员
    pub member: i64,
    pub task: i64,
    pub version: i64,
    pub kind: String,
    pub text: String,
    pub at: i64,
}

impl R<'_> {
    /// 没关闭的团队，按建立先后；成员只含没移除的，按加入先后
    pub fn teams(&self) -> Result<Vec<TeamView>> {
        let mut st = self.conn.prepare("SELECT id, name, harness, host, project FROM teams WHERE closed_at IS NULL ORDER BY id")?;
        let mut teams = st
            .query_map([], |r| {
                Ok(TeamView { id: r.get(0)?, name: r.get(1)?, harness: r.get(2)?, host: r.get(3)?, project: r.get(4)?, members: vec![], messages: vec![] })
            })?
            .collect::<std::result::Result<Vec<_>, _>>()?;
        // 没有团队是常态：不用再读机器和成员
        if teams.is_empty() {
            return Ok(teams);
        }
        let index: HashMap<i64, usize> = teams.iter().enumerate().map(|(i, t)| (t.id, i)).collect();
        let hosts: HashMap<i64, HostRow> = self.host_rows()?.into_iter().map(|h| (h.id, h)).collect();

        // 正文在 SQL 里截：substr 对 TEXT 按字符数，不会截坏 UTF-8，也不用把长正文读出来
        let mut st = self.conn.prepare(&format!(
            "SELECT {MEMBER_COLS}, m.team, EXISTS (SELECT 1 FROM team_rounds WHERE member = m.id AND state = 'running'),
                    t.id, t.version, t.state, substr(t.text, 1, ?1), substr(r.text, 1, ?1), t.card
             FROM team_members m JOIN teams q ON q.id = m.team LEFT JOIN hosts h ON h.id = m.host_id
             LEFT JOIN team_tasks t ON t.id = (SELECT MAX(id) FROM team_tasks WHERE member = m.id)
             LEFT JOIN team_rounds r ON r.task = t.id AND r.version = t.version
             WHERE q.closed_at IS NULL AND m.removed_at IS NULL ORDER BY m.id",
        ))?;
        let mut rows = st.query([TEXT_CHARS])?;
        while let Some(r) = rows.next()? {
            let m = member_row(r)?;
            let task = match r.get::<_, Option<i64>>(11)? {
                Some(id) => Some(TeamTaskView { id, version: r.get(12)?, state: r.get(13)?, text: r.get(14)?, last: r.get(15)?, card: r.get(16)? }),
                None => None,
            };
            let p = m.profile;
            // 角色没填模型（本机配置）：和真正开跑时一样，用这台机器上这个 agent 现在的（见 work.rs 的 chat）。
            // 机器已经移除时查不到，留空
            let (local_model, local_effort) =
                if p.model.is_empty() { hosts.get(&m.host_id).map(|h| h.run_opts(&p.agent)).unwrap_or_default() } else { (None, None) };
            teams[index[&r.get::<_, i64>(9)?]].members.push(TeamMemberView {
                id: m.id,
                name: m.name,
                host_id: m.host_id,
                host: m.host,
                agent: p.agent,
                profile_name: p.name,
                model: local_model.unwrap_or(p.model),
                effort: if p.effort.is_empty() { local_effort.unwrap_or_default() } else { p.effort },
                running: r.get(10)?,
                task,
            });
        }

        let mut st = self.conn.prepare(
            "SELECT n.team, n.id, r.member, r.task, r.version, n.kind, substr(n.text, 1, ?1), n.at
             FROM (SELECT id, ROW_NUMBER() OVER (PARTITION BY team ORDER BY id DESC) AS nth FROM team_messages
                   WHERE team IN (SELECT id FROM teams WHERE closed_at IS NULL)) latest
             JOIN team_messages n ON n.id = latest.id JOIN team_rounds r ON r.id = n.round
             WHERE latest.nth <= ?2 ORDER BY n.id",
        )?;
        let mut rows = st.query([TEXT_CHARS, MESSAGES])?;
        while let Some(r) = rows.next()? {
            teams[index[&r.get::<_, i64>(0)?]].messages.push(TeamMessageView {
                id: r.get(1)?,
                member: r.get(2)?,
                task: r.get(3)?,
                version: r.get(4)?,
                kind: r.get(5)?,
                text: r.get(6)?,
                at: r.get(7)?,
            });
        }
        Ok(teams)
    }
}
