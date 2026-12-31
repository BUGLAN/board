//! 里程碑（PRD §6「版本标签」、§9 `board versions sync`、§10.15）。
//!
//! - 版本 = 名称是 `v` 加数字开头的标签（`v0.1.21`、`v2`），不另设字段。
//! - 版本记录：发版时间和这一版的提交，由 `board versions sync` 在代码仓库里从 git tag 和提交历史反推后写进来
//!   （[`W::sync_release`]）：两个相邻 tag 之间的提交属于后一个 tag；提交说明里的「卡片：项目/白板#ID」把提交连到卡片，
//!   这些卡片带上这个版本的标签（标签不存在时新建）。同一个版本再同步一次，记录换成新的，已经带着标签的卡片不重复打。
//! - 里程碑页的数据（[`R::milestones`]）：项目里所有版本（带不带记录都列出）、带版本标签的卡片，以及
//!   「未发版」（还没有版本标签、已经进了工作流的卡片：待办、返工这些可领取状态，进行中、待审核这些锁定状态；
//!   终点状态里的只算最近一次发版之后移进去的）和「没有版本」（最近一次发版之前就到了终点、却没有版本标签的卡片，
//!   最多 [`NONE_LIMIT`] 张）。只有「未整理」里的不算：还没进工作流的想法。
//! - 分组只看状态的规则（[`group_of`]），不看状态名称：可领取、锁定都算「未发版」，终点才看时间。
//! - 未发版的提交：最新的版本 tag 之后、已经推上集成分支的提交，`board land` 推完、`board versions sync` 时由 CLI 从 git 算出来写进来
//!   （[`W::sync_unreleased`]）。按提交号合并，不整份覆盖：几个 agent 同时推、旧仓库晚到的结果不会冲掉新提交（集成分支不 force，提交只会多）。
//!   已经在某个版本里的提交、发版提交本身不收；同步一个版本时把这一版的提交从里面删掉，所以发版之后自然清空，两边谁先到都一样。
//!   短提交号在各台机器上长短可能不同，按前缀认同一个提交（[`same_commit`]）。

use crate::error::{BoardError, ErrorCode, Result};
use crate::model::{Actor, Label, INBOX};
use crate::Cmd;
use crate::store::{R, W};
use rusqlite::{params, OptionalExtension};
use serde::{Deserialize, Serialize};
use std::cmp::Ordering;
use std::collections::{BTreeSet, HashMap};

pub(crate) const SCHEMA: &str = r#"
-- 版本记录（PRD §10.15）：board versions sync 从 git tag 反推后写入；name 是 tag 名，也是版本标签的名称
CREATE TABLE IF NOT EXISTS releases (
  project     TEXT NOT NULL REFERENCES projects(key) ON DELETE CASCADE,
  name        TEXT NOT NULL,
  -- tag 的时间（毫秒）
  released_at INTEGER NOT NULL,
  -- 这一版的提交（JSON 数组：{h, at, s, cards: ["白板#ID", …]}），按时间从新到旧
  commits     TEXT NOT NULL,
  synced_at   INTEGER NOT NULL,
  PRIMARY KEY (project, name)
);
-- 未发版的提交（PRD §10.4、§10.15）：最新的版本 tag 之后、已经推上集成分支的提交，一个项目一行；
-- board land 推完、board versions sync 时写入，按提交号合并（见 releases.rs 模块说明）
CREATE TABLE IF NOT EXISTS unreleased (
  project     TEXT PRIMARY KEY REFERENCES projects(key) ON DELETE CASCADE,
  -- 和 releases.commits 同样的 JSON 数组，按时间从新到旧
  commits     TEXT NOT NULL,
  synced_at   INTEGER NOT NULL
);
"#;

/// 自动新建的版本标签用的颜色（色板里的紫色）
pub const VERSION_COLOR: &str = "#8B5CF6";

/// 「没有版本」最多列多少张（最近到终点的在前）
pub const NONE_LIMIT: usize = 300;

/// 一次同步最多带多少个提交；未发版的提交最多存这么多（多了丢最早的）
pub const COMMITS_MAX: usize = 5000;

/// 版本标签：名称是 `v`（不区分大小写）加数字开头
pub fn is_version_name(name: &str) -> bool {
    let mut c = name.trim().chars();
    matches!(c.next(), Some('v' | 'V')) && c.next().is_some_and(|d| d.is_ascii_digit())
}

/// 版本号比较：去掉开头的 v，按点分开逐段比，数字段按数值、其他按文本；`v0.1.10` 比 `v0.1.9` 大
pub fn version_cmp(a: &str, b: &str) -> Ordering {
    let parts = |s: &str| s.trim().trim_start_matches(['v', 'V']).split('.').map(str::to_string).collect::<Vec<_>>();
    let (x, y) = (parts(a), parts(b));
    for i in 0..x.len().max(y.len()) {
        let (p, q) = (x.get(i).map(String::as_str).unwrap_or("0"), y.get(i).map(String::as_str).unwrap_or("0"));
        let o = match (p.parse::<u64>(), q.parse::<u64>()) {
            (Ok(m), Ok(n)) => m.cmp(&n),
            _ => p.cmp(q),
        };
        if o != Ordering::Equal {
            return o;
        }
    }
    Ordering::Equal
}

/// 发版提交本身：`chore` 开头、说明里写着这个 tag 名（例如「chore: 发版 v0.1.21」），不算进哪个版本，也不算未发版
pub fn is_release_commit(subject: &str, tag: &str) -> bool {
    subject.trim_start().starts_with("chore") && subject.split(|c: char| c.is_whitespace() || c == ':' || c == '：').any(|w| w == tag)
}

/// 两个短提交号是不是同一个提交：git 按仓库大小决定短号的长度，各台机器上可能不一样长，一个是另一个的前缀就算
pub fn same_commit(a: &str, b: &str) -> bool {
    let (a, b) = (a.trim(), b.trim());
    !a.is_empty() && !b.is_empty() && (a.starts_with(b) || b.starts_with(a))
}

/// 一个提交
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct ReleaseCommit {
    /// 短提交号
    pub h: String,
    /// 提交时间（毫秒）
    pub at: i64,
    /// 提交说明的第一行
    pub s: String,
    /// 连到的卡片：这个项目里的「白板#ID」（白板写标识）；没写「卡片：…」的提交为空
    #[serde(default)]
    pub cards: Vec<String>,
}

/// `POST /api/releases` 的请求：一个版本的记录
#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ReleaseSync {
    pub project: String,
    /// tag 名，也是版本标签的名称
    pub name: String,
    pub released_at: i64,
    #[serde(default)]
    pub commits: Vec<ReleaseCommit>,
}

/// `POST /api/releases/next` 的请求：最新的版本 tag 之后、已经推上集成分支的提交
#[derive(Debug, Clone, Deserialize)]
pub struct UnreleasedSync {
    pub project: String,
    #[serde(default)]
    pub commits: Vec<ReleaseCommit>,
}

/// 同步未发版提交的结果
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct UnreleasedResult {
    /// 这次新收的提交数
    pub added: usize,
    /// 现在一共有几个未发版的提交
    pub total: usize,
}

/// 同步一个版本的结果
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SyncResult {
    pub label: Label,
    /// 这次新建了版本标签
    pub created: bool,
    /// 这次新打上标签的卡片（「白板#ID」）
    pub added: Vec<String>,
    /// 已经带着这个标签的张数
    pub already: usize,
    /// 找不到的卡片（白板不存在、卡片不存在或在回收站里）
    pub missing: Vec<String>,
    /// 锁定了、没打上标签的条目（PRD §8 规则 14）：解锁后再同步一次。旧服务端没有这个字段
    #[serde(default)]
    pub locked: Vec<String>,
}

/// 里程碑页的一个版本
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct VersionInfo {
    /// 版本标签的 id
    pub label: i64,
    pub name: String,
    pub color: String,
    /// 发版时间；没有版本记录（标签是手动建的、还没打 tag）时为空
    pub released_at: Option<i64>,
    /// 这一版的提交（从新到旧）；没有版本记录时为空
    pub commits: Vec<ReleaseCommit>,
}

/// 卡片属于里程碑页的哪一组
#[derive(Debug, Clone, Copy, Serialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum Group {
    /// 带版本标签（属于哪个版本看 labels）
    Version,
    /// 未发版
    Next,
    /// 没有版本
    None,
}

/// 里程碑页的一张卡片
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct MilestoneCard {
    /// 白板路径：项目/白板
    pub board: String,
    pub id: i64,
    pub title: String,
    /// 状态标识
    pub column: String,
    /// 全部标签的 id（按项目里标签的顺序）
    pub labels: Vec<i64>,
    pub holder: Option<String>,
    /// 持有者跑在哪个 agent 里（名字表里的标识）：新名字不再带标识，界面画图标用它
    pub holder_agent: Option<String>,
    pub created_at: i64,
    /// 移入现在这个状态的时间：终点状态里的就是做完的时间
    pub moved_at: Option<i64>,
    pub group: Group,
}

/// `GET /api/milestones?project=<项目>`
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Milestones {
    /// 版本，版本号从新到旧
    pub versions: Vec<VersionInfo>,
    /// 最近一次发版的时间（所有版本记录里最晚的）；还没有版本记录时为空
    pub last_release: Option<i64>,
    /// 未发版的提交（从新到旧）：最新的版本 tag 之后、已经推上集成分支的；没同步过时为空
    pub unreleased: Vec<ReleaseCommit>,
    pub cards: Vec<MilestoneCard>,
}

/// 一张卡片放进里程碑页的哪一组（default/main#313）。
/// - 带版本标签 → 这一版的
/// - 未整理里的 → 不算（还没进工作流的想法）
/// - 终点状态（`final`）：最近一次发版之后移进去的算「未发版」，更早的、没写卡片行的算「没有版本」；
///   还没有任何版本记录时都算「没有版本」
/// - 其他状态（可领取的待办、返工，锁定的进行中、待审核，错误节点）→ 「未发版」：进了工作流就是这一轮的活儿
pub fn group_of(column: &str, final_: bool, moved_at: Option<i64>, created_at: i64, last_release: Option<i64>) -> Option<Group> {
    if column == INBOX {
        return None;
    }
    if final_ {
        return Some(if last_release.is_some_and(|t| moved_at.unwrap_or(created_at) > t) { Group::Next } else { Group::None });
    }
    Some(Group::Next)
}

/// 「白板#ID」拆成白板标识和编号
fn parse_ref(r: &str) -> Option<(&str, i64)> {
    let (b, id) = r.trim().rsplit_once('#')?;
    let id = id.parse::<i64>().ok().filter(|n| *n > 0)?;
    (!b.is_empty() && !b.contains('/')).then_some((b, id))
}

impl W<'_> {
    /// 写入一个版本的记录（`board versions sync`）：版本标签不存在时新建；提交里连到的卡片带上这个标签
    /// （由系统打，动态里写「添加了标签 vX」，仅人可打的标签也照打）；记录按项目和名称覆盖
    pub fn sync_release(&mut self, req: ReleaseSync) -> Result<SyncResult> {
        let project = req.project.trim().to_string();
        let name: String = req.name.trim().to_string();
        if !is_version_name(&name) {
            return Err(BoardError::usage(format!("版本名称要以 v 加数字开头：{name}")));
        }
        if name.chars().count() > 24 {
            return Err(BoardError::usage(format!("版本名称最多 24 个字：{name}")));
        }
        if req.commits.len() > COMMITS_MAX {
            return Err(BoardError::usage(format!("一个版本最多 {COMMITS_MAX} 个提交")));
        }
        // 项目不存在时 create_label、查标签都会报错，这里先给出明确的原因
        let exists: Option<String> = self.tx.query_row("SELECT key FROM projects WHERE key = ?1", [&project], |r| r.get(0)).optional()?;
        if exists.is_none() {
            return Err(BoardError::new(ErrorCode::BoardNotFound, format!("项目「{project}」不存在")));
        }

        let found: Option<(i64, String, String, bool, bool)> = self
            .tx
            .query_row(
                "SELECT id, name, color, human_only, priority FROM labels WHERE project = ?1 AND lower(name) = lower(?2)",
                params![project, name],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?)),
            )
            .optional()?;
        let (label, created) = match found {
            Some((id, name, color, human_only, priority)) => (Label { id, name, color, uses: 0, human_only, priority }, false),
            None => (self.create_label(&project, &name, Some(VERSION_COLOR), false)?, true),
        };

        // 连到的卡片：去重，按出现的顺序
        let mut refs: Vec<String> = Vec::new();
        for c in &req.commits {
            for r in &c.cards {
                let r = r.trim().to_string();
                if !refs.contains(&r) {
                    refs.push(r);
                }
            }
        }
        let system = Actor::system();
        let (mut added, mut already, mut missing, mut locked) = (Vec::new(), 0usize, Vec::new(), Vec::new());
        for r in &refs {
            let Some((board_key, id)) = parse_ref(r) else {
                missing.push(r.clone());
                continue;
            };
            let Ok(board) = self.resolve(&format!("{project}/{board_key}")) else {
                missing.push(r.clone());
                continue;
            };
            let deleted: Option<Option<i64>> = self
                .tx
                .query_row("SELECT deleted_at FROM cards WHERE board = ?1 AND id = ?2", params![board.id, id], |r| r.get(0))
                .optional()?;
            if !matches!(deleted, Some(None)) {
                missing.push(r.clone());
                continue;
            }
            let has: i64 = self.tx.query_row(
                "SELECT COUNT(*) FROM card_labels WHERE board = ?1 AND card = ?2 AND label = ?3",
                params![board.id, id, label.id],
                |r| r.get(0),
            )?;
            if has > 0 {
                already += 1;
                continue;
            }
            if crate::lock::is_locked(self.tx, board.id, id)? {
                locked.push(r.clone());
                continue;
            }
            self.exec(&board, &system, Cmd::Label { id, add: vec![label.id], remove: vec![] })?;
            added.push(format!("{board_key}#{id}"));
        }

        let mut commits = req.commits;
        commits.sort_by(|a, b| b.at.cmp(&a.at));
        let old: Option<(i64, String)> = self
            .tx
            .query_row("SELECT released_at, commits FROM releases WHERE project = ?1 AND name = ?2", params![project, label.name], |r| {
                Ok((r.get(0)?, r.get(1)?))
            })
            .optional()?;
        // 这一版的记录和库里的相同（只更新 synced_at）、也没有新建标签、给卡片打标签：不算变化，不涨 rev
        let same = old.is_some_and(|(at, json)| at == req.released_at && serde_json::from_str::<Vec<ReleaseCommit>>(&json).is_ok_and(|c| c == commits));
        self.tx.execute(
            "INSERT INTO releases (project, name, released_at, commits, synced_at) VALUES (?1, ?2, ?3, ?4, ?5)
             ON CONFLICT (project, name) DO UPDATE SET released_at = excluded.released_at, commits = excluded.commits, synced_at = excluded.synced_at",
            params![project, label.name, req.released_at, serde_json::to_string(&commits).unwrap_or_else(|_| "[]".into()), self.now],
        )?;
        // 这一版的提交、发版提交本身不再算未发版
        let pruned = self.prune_unreleased(&project, |c| commits.iter().any(|x| same_commit(&x.h, &c.h)) || is_release_commit(&c.s, &label.name))?;
        self.changed |= created || !added.is_empty() || !same || pruned;
        let uses: i64 = self.tx.query_row(
            "SELECT COUNT(*) FROM card_labels cl JOIN cards c ON c.board = cl.board AND c.id = cl.card WHERE cl.label = ?1 AND c.deleted_at IS NULL",
            [label.id],
            |r| r.get(0),
        )?;
        Ok(SyncResult { label: Label { uses, ..label }, created, added, already, missing, locked })
    }

    /// 写入未发版的提交（`board land` 推完、`board versions sync`）：按提交号合并进已有的；已经在某个版本里的、
    /// 发版提交本身不收。只有收了新提交才涨 rev
    pub fn sync_unreleased(&mut self, req: UnreleasedSync) -> Result<UnreleasedResult> {
        let project = req.project.trim().to_string();
        if req.commits.len() > COMMITS_MAX {
            return Err(BoardError::usage(format!("一次最多同步 {COMMITS_MAX} 个提交")));
        }
        let exists: Option<String> = self.tx.query_row("SELECT key FROM projects WHERE key = ?1", [&project], |r| r.get(0)).optional()?;
        if exists.is_none() {
            return Err(BoardError::new(ErrorCode::BoardNotFound, format!("项目「{project}」不存在")));
        }
        // 版本记录里的提交和版本名：这些提交已经发版了
        let mut names: Vec<String> = Vec::new();
        let mut released: Vec<String> = Vec::new();
        {
            let mut st = self.tx.prepare("SELECT name, commits FROM releases WHERE project = ?1")?;
            let rows = st.query_map([&project], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?)))?;
            for row in rows {
                let (name, json) = row?;
                names.push(name);
                released.extend(serde_json::from_str::<Vec<ReleaseCommit>>(&json).unwrap_or_default().into_iter().map(|c| c.h));
            }
        }
        let mut commits = self.unreleased_of(&project)?;
        let mut added = 0usize;
        for c in req.commits {
            if c.h.trim().is_empty()
                || released.iter().any(|h| same_commit(h, &c.h))
                || names.iter().any(|n| is_release_commit(&c.s, n))
                || commits.iter().any(|x| same_commit(&x.h, &c.h))
            {
                continue;
            }
            commits.push(c);
            added += 1;
        }
        commits.sort_by(|a, b| b.at.cmp(&a.at));
        commits.truncate(COMMITS_MAX);
        self.tx.execute(
            "INSERT INTO unreleased (project, commits, synced_at) VALUES (?1, ?2, ?3)
             ON CONFLICT (project) DO UPDATE SET commits = excluded.commits, synced_at = excluded.synced_at",
            params![project, serde_json::to_string(&commits).unwrap_or_else(|_| "[]".into()), self.now],
        )?;
        self.changed |= added > 0;
        Ok(UnreleasedResult { added, total: commits.len() })
    }

    /// 项目现在存着的未发版提交（从新到旧）
    fn unreleased_of(&self, project: &str) -> Result<Vec<ReleaseCommit>> {
        let json: Option<String> = self.tx.query_row("SELECT commits FROM unreleased WHERE project = ?1", [project], |r| r.get(0)).optional()?;
        Ok(json.and_then(|j| serde_json::from_str(&j).ok()).unwrap_or_default())
    }

    /// 从未发版的提交里删掉符合条件的；删了才写回，返回删没删
    fn prune_unreleased(&mut self, project: &str, gone: impl Fn(&ReleaseCommit) -> bool) -> Result<bool> {
        let mut commits = self.unreleased_of(project)?;
        let n = commits.len();
        commits.retain(|c| !gone(c));
        if commits.len() == n {
            return Ok(false);
        }
        self.tx.execute(
            "UPDATE unreleased SET commits = ?2, synced_at = ?3 WHERE project = ?1",
            params![project, serde_json::to_string(&commits).unwrap_or_else(|_| "[]".into()), self.now],
        )?;
        Ok(true)
    }
}

impl R<'_> {
    /// 里程碑页的数据（见模块说明）
    pub fn milestones(&self, project: &str) -> Result<Milestones> {
        let exists: Option<String> = self.conn.query_row("SELECT key FROM projects WHERE key = ?1", [project], |r| r.get(0)).optional()?;
        if exists.is_none() {
            return Err(BoardError::new(ErrorCode::BoardNotFound, format!("项目「{project}」不存在")));
        }

        // 版本记录（按名称，不区分大小写）
        let mut releases: HashMap<String, (i64, Vec<ReleaseCommit>)> = HashMap::new();
        let mut last_release: Option<i64> = None;
        {
            let mut st = self.conn.prepare("SELECT name, released_at, commits FROM releases WHERE project = ?1")?;
            let rows = st.query_map([project], |r| Ok((r.get::<_, String>(0)?, r.get::<_, i64>(1)?, r.get::<_, String>(2)?)))?;
            for row in rows {
                let (name, at, commits) = row?;
                last_release = Some(last_release.map_or(at, |t: i64| t.max(at)));
                releases.insert(name.to_lowercase(), (at, serde_json::from_str(&commits).unwrap_or_default()));
            }
        }

        // 版本标签
        let mut versions: Vec<VersionInfo> = Vec::new();
        let mut label_order: HashMap<i64, usize> = HashMap::new();
        {
            let mut st = self.conn.prepare("SELECT id, name, color FROM labels WHERE project = ?1 ORDER BY sort, id")?;
            let rows = st.query_map([project], |r| Ok((r.get::<_, i64>(0)?, r.get::<_, String>(1)?, r.get::<_, String>(2)?)))?;
            for (i, row) in rows.enumerate() {
                let (id, name, color) = row?;
                label_order.insert(id, i);
                if is_version_name(&name) {
                    let rel = releases.remove(&name.to_lowercase());
                    versions.push(VersionInfo {
                        label: id,
                        name,
                        color,
                        released_at: rel.as_ref().map(|(at, _)| *at),
                        commits: rel.map(|(_, c)| c).unwrap_or_default(),
                    });
                }
            }
        }
        versions.sort_by(|a, b| version_cmp(&b.name, &a.name));
        let version_ids: BTreeSet<i64> = versions.iter().map(|v| v.label).collect();

        // 项目里所有没删的卡片：标签、所在状态的规则一起取出来，再在内存里分组
        struct Row {
            board: String,
            id: i64,
            title: String,
            column: String,
            labels: Vec<i64>,
            holder: Option<String>,
            holder_agent: Option<String>,
            created_at: i64,
            moved_at: Option<i64>,
            final_: bool,
        }
        let mut st = self.conn.prepare(
            "SELECT b.project || '/' || b.key, c.id, c.title, c.col, c.holder, c.created_at, c.moved_at,
                    COALESCE(s.final, 0),
                    COALESCE((SELECT GROUP_CONCAT(cl.label) FROM card_labels cl WHERE cl.board = c.board AND cl.card = c.id), ''),
                    (SELECT a.agent FROM agents a WHERE a.name = c.holder)
             FROM cards c JOIN boards b ON b.id = c.board
             LEFT JOIN statuses s ON s.board = c.board AND s.key = c.col
             WHERE b.project = ?1 AND c.deleted_at IS NULL",
        )?;
        let rows = st.query_map([project], |r| {
            let labels: String = r.get(8)?;
            Ok(Row {
                board: r.get(0)?,
                id: r.get(1)?,
                title: r.get(2)?,
                column: r.get(3)?,
                holder: r.get(4)?,
                created_at: r.get(5)?,
                moved_at: r.get(6)?,
                final_: r.get::<_, i64>(7)? != 0,
                labels: labels.split(',').filter_map(|s| s.parse().ok()).collect(),
                holder_agent: r.get(9)?,
            })
        })?;

        let mut cards: Vec<MilestoneCard> = Vec::new();
        let mut none: Vec<MilestoneCard> = Vec::new();
        for row in rows {
            let mut r = row?;
            r.labels.sort_by_key(|l| label_order.get(l).copied().unwrap_or(usize::MAX));
            // 可领取的状态（待办、返工）也算「未发版」：进了工作流就是这一轮的活儿（default/main#313）
            let Some(group) = (if r.labels.iter().any(|l| version_ids.contains(l)) {
                Some(Group::Version)
            } else {
                group_of(&r.column, r.final_, r.moved_at, r.created_at, last_release)
            }) else {
                continue;
            };
            let c = MilestoneCard {
                board: r.board,
                id: r.id,
                title: r.title,
                column: r.column,
                labels: r.labels,
                holder: r.holder,
                holder_agent: r.holder_agent,
                created_at: r.created_at,
                moved_at: r.moved_at,
                group,
            };
            if group == Group::None {
                none.push(c);
            } else {
                cards.push(c);
            }
        }
        none.sort_by(|a, b| b.moved_at.unwrap_or(b.created_at).cmp(&a.moved_at.unwrap_or(a.created_at)));
        none.truncate(NONE_LIMIT);
        cards.extend(none);
        let unreleased: Option<String> = self.conn.query_row("SELECT commits FROM unreleased WHERE project = ?1", [project], |r| r.get(0)).optional()?;
        let unreleased = unreleased.and_then(|j| serde_json::from_str(&j).ok()).unwrap_or_default();
        Ok(Milestones { versions, last_release, unreleased, cards })
    }
}

#[cfg(test)]
mod unit {
    use super::*;

    #[test]
    fn version_names() {
        for n in ["v0.1.21", "V2", "v1.0-beta", " v3 "] {
            assert!(is_version_name(n), "{n}");
        }
        for n in ["visual", "v", "0.1.2", "版本 v1", "bug", ""] {
            assert!(!is_version_name(n), "{n}");
        }
    }

    #[test]
    fn version_order() {
        assert_eq!(version_cmp("v0.1.10", "v0.1.9"), Ordering::Greater);
        assert_eq!(version_cmp("v1", "v0.9.9"), Ordering::Greater);
        assert_eq!(version_cmp("v0.2", "v0.2.0"), Ordering::Equal);
        assert_eq!(version_cmp("V0.1.2", "v0.1.3"), Ordering::Less);
    }

    /// 卡片放进哪一组只看状态的规则，不看状态名称（default/main#313）：可领取、锁定都算未发版，只有未整理不算
    #[test]
    fn grouping_by_status_rules() {
        let rel = Some(100);
        // 可领取：待办、返工
        assert_eq!(group_of("todo", false, None, 200, rel), Some(Group::Next));
        assert_eq!(group_of("rework", false, None, 200, rel), Some(Group::Next));
        // 锁定：进行中、审核、错误节点
        for col in ["doing", "review", "error"] {
            assert_eq!(group_of(col, false, None, 200, rel), Some(Group::Next), "{col}");
        }
        // 未整理：还没进工作流的想法，哪一组都不算
        assert_eq!(group_of(INBOX, false, None, 200, rel), None);
        // 终点：发版之后移进去的算未发版，之前的算没有版本
        assert_eq!(group_of("done", true, Some(150), 10, rel), Some(Group::Next));
        assert_eq!(group_of("done", true, Some(50), 10, rel), Some(Group::None));
        // 没有移到终点的时间时按建卡时间算
        assert_eq!(group_of("done", true, None, 150, rel), Some(Group::Next));
        // 还没有任何版本记录：终点的都算没有版本
        assert_eq!(group_of("done", true, Some(150), 10, None), Some(Group::None));
        assert_eq!(group_of("todo", false, None, 150, None), Some(Group::Next));
    }

    #[test]
    fn release_commits() {
        assert!(is_release_commit("chore: 发版 v0.1.21", "v0.1.21"));
        assert!(is_release_commit("chore(release): v1.2.0", "v1.2.0"));
        assert!(!is_release_commit("chore: 发版 v0.1.21", "v0.1.2"));
        assert!(!is_release_commit("feat: 支持 v0.1.21 的格式", "v0.1.21"));
    }

    /// 短提交号长短不一时按前缀认
    #[test]
    fn commits_match_by_prefix() {
        assert!(same_commit("af4e1c7", "af4e1c7ec"));
        assert!(same_commit("af4e1c7ec", "af4e1c7"));
        assert!(same_commit("af4e1c7", "af4e1c7"));
        assert!(!same_commit("af4e1c7", "af4e1c8"));
        assert!(!same_commit("", "af4e1c7"));
    }

    #[test]
    fn refs() {
        assert_eq!(parse_ref("main#228"), Some(("main", 228)));
        assert_eq!(parse_ref(" main#3 "), Some(("main", 3)));
        assert_eq!(parse_ref("main#0"), None);
        assert_eq!(parse_ref("oss/main#3"), None);
        assert_eq!(parse_ref("#3"), None);
        assert_eq!(parse_ref("main"), None);
    }
}
