//! 派发：类型、建立（指定机器、任意机器）、改派、掉线后接回、半成品交接、取消。

use super::*;

/// 一次派发
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Dispatch {
    pub id: i64,
    /// 白板路径
    pub board: String,
    pub card: i64,
    pub title: String,
    pub host_id: i64,
    pub host: String,
    /// agent 标识与名称
    pub agent: String,
    pub agent_label: String,
    /// 开始时生成的 agent 名字
    pub name: Option<String>,
    /// 开始时用的启动环境标识与名称；旧版 board host（直接启动）、还没开始时为空
    pub env: Option<String>,
    pub env_name: Option<String>,
    /// manual 手动 | cron 定时领取 | schedule 定时建卡（[`SOURCE_SCHEDULE`]）
    pub source: String,
    /// 发起人
    pub by: Actor,
    /// queued 排队 | running 在跑 | done 结束
    pub state: String,
    /// review 已交审 | stuck 做不下去 | crashed 异常退出 | stopped 已停止 | timeout 超时 | canceled 已取消 | lost 机器掉线 | unclaimed 没领到
    pub result: Option<String>,
    pub created_at: i64,
    pub started_at: Option<i64>,
    pub ended_at: Option<i64>,
    pub exit_code: Option<i64>,
    /// 有人请求停止（还在跑时）：谁
    pub stop_by: Option<String>,
    /// 持有者最近一次心跳（在跑时）；加入协作的不持有卡片，是它自己名字的心跳
    pub beat_at: Option<i64>,
    /// 同一个 agent 进程做的几张卡共用的会话标识：第一张的派发 ID（旧数据、还没开始时就是自己的 ID）。
    /// 排队中、`session` 不是自己的派发是开会话时排进去的，由这个会话的 `board next` 开始
    #[serde(default)]
    pub session: i64,
    /// 这个会话的第几张（从 1 开始），和这个会话一共排了几张（开会话时排好的，取消了的也算）；不属于会话时是 1、1
    #[serde(default = "one")]
    pub seq: i64,
    #[serde(default = "one")]
    pub total: i64,
    /// 开始时按机器设置传给 agent 的模型、思考强度；没设、旧版时为空
    #[serde(default)]
    pub model: Option<String>,
    #[serde(default)]
    pub effort: Option<String>,
    /// 空 = 做这张卡（领取它）；`split` = 拆解「未整理」里的这条（不领取、不移动，见 [`KIND_SPLIT`]）；
    /// `join` = 加入协作（不领取、不移动，见 [`KIND_JOIN`]）。旧服务端没有这个字段
    #[serde(default)]
    pub kind: String,
    /// 开始这次派发时这块白板在这台机器上的目录（工作空间里的 `<工作空间>/<项目>`）；还没开始、旧数据时为空
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub path: Option<String>,
    /// 派给任意机器（PRD §9.1「任意机器」）：由服务端挑机器。还没挑到时 `host` 是空的、`hostId` 是 0；
    /// 没指定 agent 时 `agent` 也是空的，挑到机器后换成那台的默认 agent
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub any: bool,
    /// 这张卡所在项目的仓库地址（没设是空的）：board host 开始派发前据此拉最新代码（PRD §9.1「派发前更新代码」）
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub repo: String,
    /// 项目的集成分支（没设是空的，board host 用远端的默认分支）：会话的 worktree 停在它上面
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub branch: String,
    /// 按哪个角色派的（角色标识，见 [`crate::profiles`]）；空 = 旧数据、按 agent 派的
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub profile: String,
    /// 派发时角色的名字
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub profile_name: String,
    /// 角色用的供应商：board host 给这一个 agent 进程换上它（ACP `providers/set`，dsh 写进这次的 `--patch`）；空 = 本机配置
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub provider: String,
    /// 角色的附加说明：board host 接在提示词后面
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub note: String,
}

/// 「任意机器」的派发还没指定 agent 时写的名称
pub const ANY_AGENT_LABEL: &str = "机器的默认 agent";

/// 派发的类型：拆解「未整理」里的条目（PRD §9.1）
pub const KIND_SPLIT: &str = "split";

/// 派发的类型：加入一张卡的协作（PRD §9.1「加入协作」）。和普通派发各算各的：不占这张卡的普通派发名额，一张卡可以同时有
/// 多个；不改卡片的状态、持有者、计时。查「这张卡的派发」的地方（占用、领取、改派、取消……）都要排除它
pub const KIND_JOIN: &str = "join";

/// 派发前看卡片的结果（`dispatch_card_check`、`join_card_check`）
pub(super) struct CardCheck {
    /// 派发的类型：空、[`KIND_SPLIT`]（卡片在「未整理」：派给 agent 拆解）、[`KIND_JOIN`]
    pub(super) kind: &'static str,
    /// 人从可领取状态以外派发：卡片现在所在的状态（排队时一步移进锁定状态，取消时回这里）
    pub(super) from: Option<String>,
}

/// 一张卡派到哪（校验都通过了，还没写）：手动派发、批量派发共用（[`W::dispatch_prep`]）
pub(super) struct Prep {
    pub(super) card: i64,
    pub(super) check: CardCheck,
    pub(super) role: Option<crate::profiles::Profile>,
    pub(super) target: Target,
}

pub(super) enum Target {
    /// 指定的机器和它上面的 agent
    Host(HostRow, HostAgent),
    /// 任意机器：指定的 agent（没指定为空）和写进派发的名称
    Any(Option<String>, String),
}

impl Prep {
    /// 批量派发分组用：会交给同一个角色 / agent 的卡才能排进同一个会话；拆解不进会话（各做各的，不 board next）
    fn key(&self) -> Option<(String, String)> {
        if !self.check.kind.is_empty() {
            return None;
        }
        let agent = match &self.target {
            Target::Host(_, a) => a.id.clone(),
            Target::Any(a, _) => a.clone().unwrap_or_default(),
        };
        Some((self.role.as_ref().map(|p| p.id.clone()).unwrap_or_default(), agent))
    }
}

/// 批量派发里这张排在会话的第几张（[`W::dispatch_batch`]）：k 从 1 开始，n 是这个会话一共几张；
/// head 是会话第 1 张的派发 ID 和卡片（第 1 张自己为空）
#[derive(Clone, Copy)]
pub(super) struct Seat {
    pub(super) k: usize,
    pub(super) n: usize,
    pub(super) head: Option<(i64, i64)>,
}

/// 批量派发的结果（`POST /api/dispatches/batch`）：派出去的（按选中的顺序）和没派成的卡片
#[derive(Debug, Clone, Default, Serialize)]
pub struct DispatchBatch {
    pub ok: Vec<Dispatch>,
    pub failed: Vec<crate::engine::CardBatchFail>,
}

/// 批量派发把同一种的 n 张卡切成几个会话：组数 = max(⌈n / 每个会话最多几张⌉, min(n, 现在空着的会话位))，
/// 各组张数尽量平均（前面的组多一张）。返回每组几张（default/main#737）
pub fn batch_groups(n: usize, per: usize, free: usize) -> Vec<usize> {
    if n == 0 {
        return vec![];
    }
    let groups = n.div_ceil(per.max(1)).max(free.min(n));
    (0..groups).map(|i| n / groups + usize::from(i < n % groups)).collect()
}

/// 派发的来源：定时建卡建出卡后按这一条的设置派给指定的机器（PRD §4「定时建卡」）。
/// 和手动派发一样排队、占用卡片，只做这一张；动态里写「定时建卡」
pub const SOURCE_SCHEDULE: &str = "schedule";

pub(super) fn one() -> i64 {
    1
}

impl Dispatch {
    /// 开会话时排进去、还在等这个会话的 `board next` 开始的派发。
    /// 服务端只按 `state` 筛排队中的派发，界面拿的是 `session` 和 `id`，所以只在测试里用它
    #[cfg(test)]
    pub fn in_session_queue(&self) -> bool {
        self.state == "queued" && self.session != self.id
    }
}

/// 一个会话（界面「会话」弹窗）：会话标识是第一张的派发 ID
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SessionView {
    pub session: i64,
    /// 这个会话的派发，按先后
    pub parts: Vec<SessionPart>,
    /// 事件的版本（meta.runs）：下次带上 `since` 只取之后新增、改过的事件
    #[serde(default)]
    pub runs: i64,
}

/// 会话里的一张卡：派发记录、它的输出（最后 500 行）和结构化事件（runlog.rs）
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SessionPart {
    #[serde(flatten)]
    pub dispatch: Dispatch,
    pub log: Vec<String>,
    /// agent 的输出格式：`claude`、`codex`、`dsh`；空字符串 = 这个 agent 只有原始输出；没有 = board host 没报（旧版，或还没开始）
    #[serde(default)]
    pub fmt: Option<String>,
    /// 事件（按先后）；增量取（`since`）时只有那之后新增、改过的
    #[serde(default)]
    pub events: Vec<crate::runlog::RunEvent>,
    /// 留着的事件里最早的序号：增量取时界面丢掉比它早的（被裁掉了）。没有事件时为 0
    #[serde(default)]
    pub events_from: i64,
    /// 删掉了几条（超过 2000 条删最早的；结束 30 天后只留结果和最后 50 条）
    #[serde(default)]
    pub events_dropped: i64,
}

/// 结果的中文
pub fn result_words(r: &str) -> &'static str {
    match r {
        "review" => "已交审",
        "stuck" => "做不下去",
        "crashed" => "异常退出",
        "stopped" => "已停止",
        "timeout" => "超时",
        "canceled" => "已取消",
        "lost" => "机器掉线",
        "unclaimed" => "没领到",
        "split" => "已拆解",
        "fine" => "不用拆",
        "nosplit" => "没拆出卡",
        "joined" => "协作结束",
        "quota" => "额度用完",
        _ => "已结束",
    }
}

/// 动态里的「，模型 sonnet，强度 high」；都没设时为空
pub(super) fn opts_words(model: &Option<String>, effort: &Option<String>) -> String {
    let mut s = String::new();
    if let Some(m) = model {
        s += &format!("，模型 {m}");
    }
    if let Some(e) = effort {
        s += &format!("，强度 {e}");
    }
    s
}

pub(super) fn source_words(s: &str) -> &'static str {
    match s {
        "cron" => "定时",
        SOURCE_SCHEDULE => "定时建卡",
        _ => "手动",
    }
}

/// 批量派发的动态后半句：第 1 张「，在「进行中」排队；批量派发，会话第 1/3 张」；
/// 后面几张「，在「进行中」排队：批量派发，会话第 2/3 张，等 #12 的会话接着做」
pub(super) fn seat_words(s: Seat, at: &str, wait: &str) -> String {
    match s.head {
        Some((_, card)) => format!("，{at}排队：批量派发，会话第 {}/{} 张，等 #{card} 的会话接着做", s.k, s.n),
        None => format!("{wait}；批量派发，会话第 1/{} 张", s.n),
    }
}

/// 派发怎么结束（host 上报）
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum EndHow {
    /// agent 进程退出（任何退出码；人停止时也是这样上报）
    Exit,
    /// board host 退出前结束了 agent 进程
    HostExit,
    /// board host 按机器的兜底设置结束了 agent 进程（运行超时 / 长时间没有输出），原因在 `why` 里
    Timeout,
}

pub(super) const DISPATCH_SELECT: &str = "SELECT d.id, b.project || '/' || b.key, d.card, COALESCE(c.title, d.title), d.host_id, d.host, d.agent,
       d.agent_label, d.name, d.source, d.by_kind, d.by_name, d.state, d.result, d.created_at, d.started_at, d.ended_at,
       d.exit_code, d.stop_by,
       CASE WHEN d.kind = 'join' THEN CASE WHEN d.state = 'running' THEN (SELECT a.beat_at FROM agents a WHERE a.name = d.name) END
            WHEN c.holder = d.name THEN c.beat_at END, d.env, d.env_name, COALESCE(d.session, d.id),
       CASE WHEN d.session IS NULL THEN 1 ELSE (SELECT COUNT(*) FROM dispatches s WHERE s.session = d.session AND s.id <= d.id) END,
       CASE WHEN d.session IS NULL THEN 1 ELSE (SELECT COUNT(*) FROM dispatches s WHERE s.session = d.session) END,
       d.model, d.effort, d.kind, d.path, d.any_host, COALESCE(p.repo, ''), COALESCE(p.branch, ''),
       d.profile, d.profile_name, d.provider, d.note
  FROM dispatches d JOIN boards b ON b.id = d.board LEFT JOIN projects p ON p.key = b.project LEFT JOIN cards c ON c.board = d.board AND c.id = d.card";

pub(super) fn dispatch_row(r: &rusqlite::Row<'_>) -> rusqlite::Result<Dispatch> {
    Ok(Dispatch {
        id: r.get(0)?,
        board: r.get(1)?,
        card: r.get(2)?,
        title: r.get(3)?,
        host_id: r.get(4)?,
        host: r.get(5)?,
        agent: r.get(6)?,
        agent_label: r.get(7)?,
        name: r.get(8)?,
        env: r.get(20)?,
        env_name: r.get(21)?,
        source: r.get(9)?,
        by: Actor { kind: ActorKind::parse(&r.get::<_, String>(10)?), name: r.get(11)?, agent: None },
        state: r.get(12)?,
        result: r.get(13)?,
        created_at: r.get(14)?,
        started_at: r.get(15)?,
        ended_at: r.get(16)?,
        exit_code: r.get(17)?,
        stop_by: r.get(18)?,
        beat_at: r.get(19)?,
        session: r.get(22)?,
        seq: r.get(23)?,
        total: r.get(24)?,
        model: r.get(25)?,
        effort: r.get(26)?,
        kind: r.get(27)?,
        path: r.get(28)?,
        any: r.get::<_, i64>(29)? != 0,
        repo: r.get(30)?,
        branch: r.get(31)?,
        profile: r.get(32)?,
        profile_name: r.get(33)?,
        provider: r.get(34)?,
        note: r.get(35)?,
    })
}

/* ------------------------------ 写 ------------------------------ */

/// 数据库里一次派发的几项（写操作用）
pub(super) struct DRow {
    pub(super) id: i64,
    pub(super) board: i64,
    pub(super) card: i64,
    pub(super) host_id: i64,
    pub(super) host: String,
    pub(super) agent: String,
    pub(super) agent_label: String,
    pub(super) name: Option<String>,
    pub(super) env_name: Option<String>,
    pub(super) source: String,
    pub(super) state: String,
    pub(super) stop_by: Option<String>,
    pub(super) started_at: Option<i64>,
    pub(super) env: Option<String>,
    /// 会话标识：第一张的派发 ID
    pub(super) session: i64,
    pub(super) model: Option<String>,
    pub(super) effort: Option<String>,
    /// 空 = 做这张卡；`split` = 拆解；`join` = 加入协作
    pub(super) kind: String,
    /// 开始这次派发时这块白板在这台机器上的目录；还没开始、旧数据时为空
    pub(super) path: Option<String>,
    /// 派给任意机器：由服务端挑机器
    pub(super) any_host: bool,
    /// 派给任意机器时没指定 agent：用挑中那台的默认 agent
    pub(super) any_agent: bool,
    /// 角色标识和派发时的名字；空 = 按 agent 派的
    pub(super) profile: String,
    pub(super) profile_name: String,
}

impl DRow {
    pub(super) fn split(&self) -> bool {
        self.kind == KIND_SPLIT
    }
    pub(super) fn join(&self) -> bool {
        self.kind == KIND_JOIN
    }
}

/// 动态里写的「谁来做」：按角色派的是「批量（Codex · local-proxy · model-a · max）」，否则是 agent 名称
pub(super) fn role_label(label: &str, role: Option<&crate::profiles::Profile>) -> String {
    match role {
        Some(p) => format!("{}（{}）", p.name, p.recipe()),
        None => label.to_string(),
    }
}

impl R<'_> {
    /// 一张卡按规则会交给哪个角色（不看机器）：按顺序第一条命中的规则；没命中、角色已经不在了时为空
    pub fn rule_profile(&self, board: &BoardRef, card: i64) -> Result<Option<crate::profiles::Profile>> {
        let (rules, _) = self.sched_rules()?;
        let labels = card_label_names(self.conn, board.id, card)?;
        let Some(hit) = rules.iter().find(|r| {
            let want: Vec<String> = r.labels.iter().map(|l| l.trim().to_lowercase()).collect();
            crate::hosts::rule_matches(&r.op, &want, &labels)
        }) else {
            return Ok(None);
        };
        self.profile(&hit.profile)
    }
}

impl<'a> W<'a> {
    /// 手动派发（任务下发需求 §五）：校验通过后进入排队。给了角色时按角色（这台机器要能跑它）；没给角色、给了 agent 时
    /// 用这个 agent 和机器上它自己的配置（旧版的派发）；都没给时用按规则会交给的角色，规则都没命中时用机器的默认 agent
    pub fn dispatch_create(&mut self, board: &BoardRef, card: i64, host: &str, agent: Option<&str>, profile: Option<&str>, by: &Actor) -> Result<Dispatch> {
        self.dispatch_create_from(board, card, host, agent, profile, by, "manual")
    }

    /// 这次派发用哪个角色：给了就按标识或名字找（找不到报错）；没给角色也没给 agent 时用按规则会交给的角色
    pub(super) fn dispatch_profile(&self, board: &BoardRef, card: i64, agent: Option<&str>, profile: Option<&str>) -> Result<Option<crate::profiles::Profile>> {
        if let Some(key) = profile.map(str::trim).filter(|s| !s.is_empty()) {
            return Ok(Some(self.read().profile_by(key)?.ok_or_else(|| {
                BoardError::usage(format!("没有角色「{key}」：Agent → 自动领取 → 分工里能看到所有角色"))
            })?));
        }
        if agent.map(str::trim).is_some_and(|a| !a.is_empty()) {
            return Ok(None);
        }
        let hit = self.read().rule_profile(board, card)?;
        // 明确要按角色派（`profile` 是空字符串：`board dispatch` 没带 --profile）、有角色、规则又都没命中：说清要带上角色。
        // 还一个角色都没有时（没配过分工）照旧用机器的默认 agent
        if hit.is_none() && profile.is_some() {
            let names: Vec<String> = self.read().profiles()?.into_iter().map(|p| p.name).collect();
            if !names.is_empty() {
                return Err(BoardError::usage(format!("#{card} 没有命中领取规则，不知道交给哪个角色：带上 --profile <角色>，可选：{}", names.join("、"))));
            }
        }
        Ok(hit)
    }

    /// 定时建卡保存前看它要派的机器：机器存在、有这块白板的目录，指定的 agent 在这台机器上（找没找到命令到点时再看）。
    /// 不合适时 `USAGE`，写明哪里不对
    pub(crate) fn dispatch_target_check(&self, board: &BoardRef, host: &str, agent: Option<&str>) -> Result<()> {
        let h = self.host_row(host)?.ok_or_else(|| BoardError::usage(format!("没有叫「{host}」的机器：界面「机器」里能看到所有机器")))?;
        // 有工作空间的机器就视为有这块白板的目录（目录状态只在机器详情里提示，不再拒绝派发）
        if h.workspace().is_none() && !h.dirs.iter().any(|d| d.board == board.path()) {
            return Err(BoardError::usage(format!(
                "机器「{host}」还没有配工作空间：先在机器详情里填上，{} 项目的目录是 <工作空间>/{}",
                board.project, board.project
            )));
        }
        if let Some(a) = agent {
            if !h.agents.iter().any(|x| x.id == a) {
                let all: Vec<String> = h.agents.iter().map(|x| x.id.clone()).collect();
                let all = if all.is_empty() { "（这台机器还没上报 agent）".to_string() } else { all.join("、") };
                return Err(BoardError::usage(format!("机器「{host}」上没有 agent「{a}」，可选：{all}")));
            }
        }
        Ok(())
    }

    /// 派发一张卡（手动派发、定时建卡共用）：source 是 manual 或 [`SOURCE_SCHEDULE`]
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn dispatch_create_from(&mut self, board: &BoardRef, card: i64, host: &str, agent: Option<&str>, profile: Option<&str>, by: &Actor, source: &str) -> Result<Dispatch> {
        let p = self.dispatch_prep(board, card, Some(host), agent, profile, by)?;
        self.insert_prep(board, &p, source, by, None)
    }

    /// 派发前的全部校验（不写）：卡片能不能派、用哪个角色、去哪台机器和 agent。host 为空 = 任意机器
    pub(super) fn dispatch_prep(&self, board: &BoardRef, card: i64, host: Option<&str>, agent: Option<&str>, profile: Option<&str>, by: &Actor) -> Result<Prep> {
        let check = self.dispatch_card_check(board, card, by)?;
        let role = self.dispatch_profile(board, card, agent, profile)?;
        self.prep_target(board, card, host, agent, role, check)
    }

    /// 加入协作前的全部校验（不写）：卡片能不能邀请、用哪个角色、去哪台机器。角色要写明：按领取规则推出来的多半就是
    /// 持有者自己的角色，不是要请的那个；还一个角色都没有时（没配过分工）照旧用机器的默认 agent
    fn join_prep(&self, board: &BoardRef, card: i64, host: Option<&str>, agent: Option<&str>, profile: Option<&str>) -> Result<Prep> {
        let check = self.join_card_check(board, card)?;
        let given = |s: Option<&str>| s.map(str::trim).is_some_and(|s| !s.is_empty());
        let role = if given(profile) || given(agent) {
            self.dispatch_profile(board, card, agent, profile)?
        } else {
            let names: Vec<String> = self.read().profiles()?.into_iter().map(|p| p.name).collect();
            if !names.is_empty() {
                return Err(BoardError::usage(format!("邀请协作要写明角色：带上 --profile <角色>，可选：{}", names.join("、"))));
            }
            None
        };
        self.prep_target(board, card, host, agent, role, check)
    }

    /// 校验去哪台机器、用它上面的哪个 agent（派发和加入协作共用）
    fn prep_target(&self, board: &BoardRef, card: i64, host: Option<&str>, agent: Option<&str>, role: Option<crate::profiles::Profile>, check: CardCheck) -> Result<Prep> {
        let Some(host) = host else {
            let agent = match &role {
                Some(p) => Some(p.agent.as_str()),
                None => agent.map(str::trim).filter(|s| !s.is_empty()),
            };
            let label = self.any_target(board, agent, role.as_ref(), check.kind == KIND_JOIN)?;
            return Ok(Prep { card, check, target: Target::Any(agent.map(str::to_string), label), role });
        };
        let h = self.host_row(host)?.ok_or_else(|| no_such_host(host))?;
        if check.kind == KIND_JOIN {
            Self::host_joins(&h)?;
        }
        if let Some(p) = &role {
            if let Err(why) = crate::profiles::fit(p, &h, self.now) {
                return Err(BoardError::new(ErrorCode::AgentNotOnHost, format!("机器「{host}」跑不了角色「{}」：{why}", p.name))
                    .with_detail(json!({ "host": host, "profile": p.id })));
            }
        }
        let a = self.dispatch_agent(&h, role.as_ref().map(|p| p.agent.as_str()).or(agent))?;
        // 这台机器接不了这块白板的卡：没有工作空间、目录不对（`fit.rs`）
        if let Some(u) = self.read().board_unfit(&h, board)? {
            return Err(u.error(host, board));
        }
        Ok(Prep { card, check, role, target: Target::Host(h, a) })
    }

    /// 按校验好的去向记一条排队的派发。seat：批量派发时这张在会话里的位置（第 2 张起记成会话里排着的，由会话头的 board next 开始）
    pub(super) fn insert_prep(&mut self, board: &BoardRef, p: &Prep, source: &str, by: &Actor, seat: Option<Seat>) -> Result<Dispatch> {
        match &p.target {
            Target::Host(h, a) => self.insert_dispatch(board.id, p.card, h, &a.id, &a.name, p.role.as_ref(), source, by, p.check.kind, p.check.from.as_deref(), seat),
            Target::Any(agent, label) => self.insert_any(board, p, agent.as_deref(), label, by, seat),
        }
    }

    /// 派发前看卡片：存在、没有排队或在跑的派发、在可领取状态或「未整理」。人派发时也可以在别的状态（待审核、错误节点、
    /// 终点……），只要不在锁定状态、没人持有：排队时一步移进锁定状态，不在可领取状态里停留（停一下就可能被自动领取领走）
    pub(super) fn dispatch_card_check(&self, board: &BoardRef, card: i64, by: &Actor) -> Result<CardCheck> {
        let flow = flow_of(self.tx, board.id)?;
        let row: Option<(String, Option<String>)> = self
            .tx
            .query_row("SELECT col, holder FROM cards WHERE board = ?1 AND id = ?2 AND deleted_at IS NULL", params![board.id, card], |r| {
                Ok((r.get(0)?, r.get(1)?))
            })
            .optional()?;
        let (col, holder) = row.ok_or_else(|| BoardError::new(ErrorCode::NotFound, format!("卡片 #{card} 不存在")))?;
        self.ensure_unlocked(board.id, card)?;
        // 先看派发：排队的卡片已经在锁定状态里，报「已经派发」比「不在可领取状态」清楚
        if let Some(d) = self.read().card_dispatch(board, card)? {
            let what = if d.state == "queued" { "排队" } else { "在跑" };
            return Err(BoardError::new(
                ErrorCode::AlreadyDispatched,
                format!("#{card} 已经派发给 {} · {}，正在{what}：先取消或停止它", d.host, d.agent_label),
            )
            .with_detail(json!({ "dispatch": d.id })));
        }
        // 「未整理」里的条目：派给 agent 拆解（不领取、不移动）
        let split = col == INBOX;
        if split || flow.is_claim(&col) {
            return Ok(CardCheck { kind: if split { KIND_SPLIT } else { "" }, from: None });
        }
        let human = by.kind == ActorKind::Human;
        if human && !flow.is_lock(&col) && holder.is_none() && Self::dispatch_entry(&flow).is_some() {
            return Ok(CardCheck { kind: "", from: Some(col) });
        }
        let names: Vec<String> = flow.0.iter().filter(|s| s.claim).map(|s| format!("「{}」", s.name)).collect();
        let why = if flow.is_lock(&col) || holder.is_some() {
            format!("#{card} 在「{}」，正在被领取，不能派发", flow.name(&col))
        } else {
            format!("#{card} 在「{}」，不在可领取的状态{}，不能派发（「{INBOX_NAME}」里的条目可以派给 agent 拆解）", flow.name(&col), names.join(""))
        };
        Err(BoardError::new(ErrorCode::NotInTodo, why))
    }

    /// 能不能邀请别的 agent 加入这张卡：在工作流里、还没到终点就行，有没有人持有、有没有普通派发都不管
    fn join_card_check(&self, board: &BoardRef, card: i64) -> Result<CardCheck> {
        let flow = flow_of(self.tx, board.id)?;
        let col: Option<String> = self
            .tx
            .query_row("SELECT col FROM cards WHERE board = ?1 AND id = ?2 AND deleted_at IS NULL", params![board.id, card], |r| r.get(0))
            .optional()?;
        let col = col.ok_or_else(|| BoardError::new(ErrorCode::NotFound, format!("卡片 #{card} 不存在")))?;
        if col == INBOX {
            return Err(BoardError::new(ErrorCode::NotInTodo, format!("#{card} 在「{INBOX_NAME}」，还没开始做，不能邀请协作（可以派给 agent 拆解）")));
        }
        if flow.is_final(&col) {
            return Err(BoardError::new(ErrorCode::NotInTodo, format!("#{card} 已经在终点「{}」，不能邀请协作", flow.name(&col))));
        }
        Ok(CardCheck { kind: KIND_JOIN, from: None })
    }

    /// 这台机器的 board host 会不会接「加入协作」：旧版不认识它，会当成普通派发去做这张卡，不能派给它
    fn host_joins(h: &HostRow) -> Result<()> {
        if h.joins {
            return Ok(());
        }
        Err(BoardError::new(ErrorCode::AgentNotOnHost, format!("机器「{}」的 board 版本太旧，不会接协作邀请：先升级它", h.name))
            .with_detail(json!({ "host": h.name })))
    }

    /// 人从可领取状态以外派发时，卡片进哪个锁定状态排队：首个连到锁定状态的可领取状态领取时会进的那个。没有时为空（不能这样派发）
    pub(super) fn dispatch_entry(flow: &Flow) -> Option<(&Status, &Status)> {
        flow.0.iter().filter(|s| s.claim).find_map(|s| flow.claim_target(&s.key).map(|t| (s, t)))
    }

    /// 动态里写「从「X」」：人从可领取状态以外派发时
    pub(super) fn from_words(&self, b: i64, from: Option<&str>) -> Result<String> {
        let Some(k) = from else { return Ok(String::new()) };
        let flow = flow_of(self.tx, b)?;
        Ok(format!("从「{}」", flow.name(k)))
    }

    /// 这台机器上的 agent：指定了就要找得到命令，没指定用机器的默认 agent
    pub(super) fn agent_on_host(&self, h: &HostRow, agent: Option<&str>) -> Result<HostAgent> {
        let host = h.name.as_str();
        let all = h.resolved();
        let a = match agent.map(str::trim).filter(|s| !s.is_empty()) {
            Some(id) => all.iter().find(|a| a.id == id && a.found).cloned().ok_or_else(|| {
                let missing = all.iter().find(|a| a.id == id);
                BoardError::new(
                    ErrorCode::AgentNotOnHost,
                    match missing {
                        // 装了 agent、缺 ACP 入口要的命令（Node.js）：说缺什么（#458）
                        Some(a) if a.missing.is_some() => {
                            let place = a.env.as_deref().map(|e| format!("在{}里", h.env_name(e))).unwrap_or_default();
                            format!("机器「{host}」上{place}缺 {}：agent「{id}」跑不起来，先装上", a.missing.as_deref().unwrap_or_default())
                        }
                        Some(a) => match &a.env {
                            Some(e) => format!("机器「{host}」上在{}里没找到 agent「{id}」的命令", h.env_name(e)),
                            None => format!("机器「{host}」上没找到 agent「{id}」的命令"),
                        },
                        None => format!("机器「{host}」上没有 agent「{id}」，可选：{}", found_list(h)),
                    },
                )
            })?,
            None => h
                .default_agent()
                .ok_or_else(|| BoardError::new(ErrorCode::AgentNotOnHost, format!("机器「{host}」上一个 agent 也没找到")))?,
        };
        Ok(a)
    }

    /// 这次派发在这台机器上用哪个 agent：指定了就要找得到命令，没指定用机器的默认 agent；
    /// 连续异常退出、暂停了接单的不接新的派发（`fit.rs`）
    pub(super) fn dispatch_agent(&self, h: &HostRow, agent: Option<&str>) -> Result<HostAgent> {
        let a = self.agent_on_host(h, agent)?;
        // 连续异常退出、暂停了接单的 agent 不接新的派发（`fit.rs`）
        if self.read().agent_tripped(h, &a.id)? {
            return Err(BoardError::new(
                ErrorCode::AgentNotOnHost,
                format!(
                    "机器「{}」上的 {} 连续 {} 次异常退出，已经暂停接单：修好后在机器详情里点「恢复」",
                    h.name,
                    a.name,
                    crate::fit::TRIP_AFTER
                ),
            )
            .with_detail(json!({ "host": h.name, "agent": a.id })));
        }
        Ok(a)
    }

    /// 派发记下按哪个角色：标识、当时的名字、供应商、附加说明，模型、强度也按角色写（本机配置、不指定模型时留空，
    /// 开始时按机器上报的写）
    pub(super) fn set_profile(&mut self, id: i64, role: Option<&crate::profiles::Profile>) -> Result<()> {
        let Some(p) = role else { return Ok(()) };
        let model = (!p.model.is_empty()).then(|| p.model.clone());
        let effort = (!p.effort.is_empty()).then(|| p.effort.clone());
        self.tx.execute(
            "UPDATE dispatches SET profile = ?2, profile_name = ?3, provider = ?4, note = ?5, model = ?6, effort = ?7 WHERE id = ?1",
            params![id, p.id, p.name, p.provider, p.note, model, effort],
        )?;
        Ok(())
    }

    /// 记一条排队的派发。手动派发、定时建卡派发（source 是 manual、schedule）的卡片进入领取时会进的锁定状态排队
    /// （[`W::reserve`]）；定时领取（cron）的第一张马上开始，不经过排队；拆解、加入协作（kind 是 split、join）不动卡片
    #[allow(clippy::too_many_arguments)]
    pub(super) fn insert_dispatch(
        &mut self,
        b: i64,
        card: i64,
        h: &HostRow,
        agent: &str,
        label: &str,
        role: Option<&crate::profiles::Profile>,
        source: &str,
        by: &Actor,
        kind: &str,
        from: Option<&str>,
        seat: Option<Seat>,
    ) -> Result<Dispatch> {
        let title: String = self.tx.query_row("SELECT title FROM cards WHERE board = ?1 AND id = ?2 AND deleted_at IS NULL", params![b, card], |r| r.get(0))?;
        self.tx.execute(
            "INSERT INTO dispatches (board, card, title, host_id, host, agent, agent_label, source, by_kind, by_name, state, created_at, kind)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, 'queued', ?11, ?12)",
            params![b, card, title, h.id, h.name, agent, label, source, by.kind.as_str(), by.name, self.now, kind],
        )?;
        let id = self.tx.last_insert_rowid();
        self.set_profile(id, role)?;
        self.set_seat(id, seat)?;
        let label = &role_label(label, role);
        let label = label.as_str();
        let reserve = source != "cron" && kind.is_empty();
        let into = if reserve { self.reserve(b, card, by)? } else { None };
        let at = into.map(|n| format!("在「{n}」")).unwrap_or_default();
        let wait = if !h.online(self.now) {
            format!("，{at}排队等机器上线")
        } else if h.paused {
            format!("，{at}排队（机器暂停接单）")
        } else {
            format!("，{at}排队")
        };
        let wait = match seat {
            Some(s) => seat_words(s, &at, &wait),
            None => wait,
        };
        let what = match kind {
            KIND_SPLIT => format!("派给 {} · {} 拆解", h.name, label),
            KIND_JOIN => format!("邀请 {} · {} 加入协作，派发 {id}", h.name, label),
            _ => format!("{}派发到 {} · {}", self.from_words(b, from)?, h.name, label),
        };
        self.track(b, card, by, "dispatch", &format!("{what}（{}）{wait}", source_words(source)))?;
        self.touch_hosts();
        self.read().dispatch(id)
    }

    /// 派给任意机器：不指定机器，服务端在能接的机器里挑空位最多的一台（[`crate::fit::pick_host`]）；现在没有能马上
    /// 开始的就排着，等有机器上线、恢复接单、空出位置。agent 为空时用挑中那台的默认 agent。
    /// 一台能接这块白板的机器都没有（看的是能不能接，不看在不在线）时拒绝
    pub fn dispatch_create_any(&mut self, board: &BoardRef, card: i64, agent: Option<&str>, profile: Option<&str>, by: &Actor) -> Result<Dispatch> {
        let p = self.dispatch_prep(board, card, None, agent, profile, by)?;
        let d = self.insert_prep(board, &p, "manual", by, None)?;
        self.assign_any()?;
        self.read().dispatch(d.id)
    }

    /// 邀请协作（`board dispatch <ID> … --join`、界面「邀请协作」）：在一台机器上按角色另开一个会话加入这张卡（[`KIND_JOIN`]）。
    /// 机器、角色、排队、空位、暂停这些都和派发一样，但不领取、不移动卡片，和它的普通派发互不影响，一张卡可以邀请多个。
    /// host 为空 = 任意机器
    pub fn dispatch_join(&mut self, board: &BoardRef, card: i64, host: Option<&str>, agent: Option<&str>, profile: Option<&str>, by: &Actor) -> Result<Dispatch> {
        let host = host.map(str::trim).filter(|s| !s.is_empty());
        let p = self.join_prep(board, card, host, agent, profile)?;
        let d = self.insert_prep(board, &p, "manual", by, None)?;
        if host.is_none() {
            self.assign_any()?;
        }
        self.read().dispatch(d.id)
    }

    /// 记一条派给任意机器的排队派发（还没挑机器，由 [`W::assign_any`] 挑）
    fn insert_any(&mut self, board: &BoardRef, p: &Prep, agent: Option<&str>, label: &str, by: &Actor, seat: Option<Seat>) -> Result<Dispatch> {
        let (card, kind) = (p.card, p.check.kind);
        let who = role_label(label, p.role.as_ref());
        let title: String = self.tx.query_row("SELECT title FROM cards WHERE board = ?1 AND id = ?2 AND deleted_at IS NULL", params![board.id, card], |r| r.get(0))?;
        self.tx.execute(
            "INSERT INTO dispatches (board, card, title, host_id, host, agent, agent_label, source, by_kind, by_name, state, created_at, kind, any_host, any_agent)
             VALUES (?1, ?2, ?3, 0, '', ?4, ?5, 'manual', ?6, ?7, 'queued', ?8, ?9, 1, ?10)",
            params![board.id, card, title, agent.unwrap_or(""), label, by.kind.as_str(), by.name, self.now, kind, agent.is_none() as i64],
        )?;
        let id = self.tx.last_insert_rowid();
        self.set_profile(id, p.role.as_ref())?;
        self.set_seat(id, seat)?;
        let into = if kind.is_empty() { self.reserve(board.id, card, by)? } else { None };
        let at = into.map(|n| format!("在「{n}」")).unwrap_or_default();
        let wait = match seat {
            Some(s @ Seat { head: Some(_), .. }) => seat_words(s, &at, &format!("，{at}排队")),
            Some(s) => seat_words(s, &at, &format!("，{at}排队，等服务端挑一台能接的机器")),
            None => format!("，{at}排队，等服务端挑一台能接的机器"),
        };
        let what = match kind {
            KIND_SPLIT => format!("派给任意机器 · {who} 拆解"),
            KIND_JOIN => format!("邀请任意机器 · {who} 加入协作，派发 {id}"),
            _ => format!("{}派发到任意机器 · {who}", self.from_words(board.id, p.check.from.as_deref())?),
        };
        self.track(board.id, card, by, "dispatch", &format!("{what}（手动）{wait}"))?;
        self.touch_hosts();
        self.read().dispatch(id)
    }

    /// 批量派发记下会话：第 1 张（后面还有）的 session 记成自己，后面几张记成第 1 张的派发 ID（由它的 board next 开始）
    fn set_seat(&mut self, id: i64, seat: Option<Seat>) -> Result<()> {
        match seat {
            Some(Seat { head: Some((head, _)), .. }) => {
                self.tx.execute("UPDATE dispatches SET session = ?2 WHERE id = ?1", params![id, head])?;
            }
            Some(Seat { n, .. }) if n > 1 => {
                self.tx.execute("UPDATE dispatches SET session = id WHERE id = ?1", [id])?;
            }
            _ => {}
        }
        Ok(())
    }

    /// 批量派发（界面多选后派发，default/main#737）：一次写入派整批。每张卡的校验和单张派发一样，不通过的记进
    /// `failed`、其余照常派；按目标机器的「一个会话最多做几张」把会交给同一个角色 / agent 的卡按选中的顺序连续切成几个会话
    /// （[`batch_groups`]，空着的会话位按现在能开始、接得了的机器合计）：每个会话第 1 张照单张派发排队、开始，后面几张排在
    /// 这个会话里，由它做完一张后的 `board next` 接着做。host 为空 = 任意机器（后面几张跟着第 1 张分到的机器走）
    pub fn dispatch_batch(&mut self, board: &BoardRef, cards: &[i64], host: Option<&str>, agent: Option<&str>, profile: Option<&str>, by: &Actor) -> Result<DispatchBatch> {
        let mut ids: Vec<i64> = vec![];
        for c in cards {
            if !ids.contains(c) {
                ids.push(*c);
            }
        }
        if ids.len() > crate::engine::BATCH_MAX {
            return Err(BoardError::usage(format!("一次最多派发 {} 张卡片，这次选了 {} 张", crate::engine::BATCH_MAX, ids.len())));
        }
        let host = host.map(str::trim).filter(|s| !s.is_empty());
        let mut out = DispatchBatch::default();
        let mut preps: Vec<Prep> = vec![];
        for id in ids {
            match self.dispatch_prep(board, id, host, agent, profile, by) {
                Ok(p) => preps.push(p),
                Err(e) if e.code == ErrorCode::Internal => return Err(e),
                Err(e) => out.failed.push(crate::engine::CardBatchFail { id, code: e.code, message: e.message }),
            }
        }
        // 现在空着的会话位：每台能开始新派发的机器（上限 − 在跑的会话 − 排着的会话），分组时按种类依次占
        let hosts = self.read().host_rows()?;
        let mut free: Vec<(usize, i64)> = vec![];
        for (i, h) in hosts.iter().enumerate() {
            if Self::can_start(h, self.now) {
                free.push((i, self.candidate(h)?.free.max(0)));
            }
        }
        // 同一种的卡（按第一次出现的先后），各自切成几组；组按组里第一张的先后排
        let mut kinds: Vec<(Option<(String, String)>, Vec<usize>)> = vec![];
        for (i, p) in preps.iter().enumerate() {
            let k = p.key();
            match kinds.iter_mut().find(|(x, _)| k.is_some() && *x == k) {
                Some((_, list)) => list.push(i),
                None => kinds.push((k, vec![i])),
            }
        }
        let mut groups: Vec<Vec<usize>> = vec![];
        for (k, list) in kinds {
            if k.is_none() {
                groups.extend(list.into_iter().map(|i| vec![i]));
                continue;
            }
            // 能接这一种的机器：每个会话最多几张取其中最小的（不让哪台超出它的设置），空位取它们的合计
            let first = &preps[list[0]];
            let mut able: Vec<usize> = vec![];
            for (i, h) in hosts.iter().enumerate() {
                if self.batch_able(h, board, first)? {
                    able.push(i);
                }
            }
            let per = able.iter().map(|i| hosts[*i].per_session.max(1)).min().unwrap_or(1) as usize;
            let mut spare: Vec<&mut (usize, i64)> = free.iter_mut().filter(|(i, _)| able.contains(i)).collect();
            let total: i64 = spare.iter().map(|(_, n)| *n).sum();
            let sizes = batch_groups(list.len(), per, total as usize);
            // 马上能开始的组占掉空位：先占空位多的机器
            let mut take = sizes.len().min(total as usize);
            while take > 0 {
                spare.sort_by_key(|(_, n)| std::cmp::Reverse(*n));
                let Some(top) = spare.first_mut() else { break };
                top.1 -= 1;
                take -= 1;
            }
            let mut at = 0;
            for n in sizes {
                groups.push(list[at..at + n].to_vec());
                at += n;
            }
        }
        groups.sort_by_key(|g| g[0]);
        let mut made: Vec<(usize, i64)> = vec![];
        for g in groups {
            let n = g.len();
            let mut head: Option<(i64, i64)> = None;
            for (k, i) in g.into_iter().enumerate() {
                let p = &preps[i];
                let seat = (n > 1).then_some(Seat { k: k + 1, n, head });
                let d = self.insert_prep(board, p, "manual", by, seat)?;
                if head.is_none() {
                    head = Some((d.id, p.card));
                }
                made.push((i, d.id));
            }
        }
        self.assign_any()?;
        made.sort();
        for (_, id) in made {
            out.ok.push(self.read().dispatch(id)?);
        }
        Ok(out)
    }

    /// 批量派发算空位时：这台机器能不能接这一种卡（接得了这块白板、跑得了这个角色、有能用的这个 agent）
    fn batch_able(&self, h: &HostRow, board: &BoardRef, p: &Prep) -> Result<bool> {
        if let Target::Host(x, _) = &p.target {
            return Ok(x.id == h.id);
        }
        if self.read().board_unfit(h, board)?.is_some() {
            return Ok(false);
        }
        if let Some(r) = &p.role {
            if !h.can_run(&r.id, self.now) {
                return Ok(false);
            }
        }
        let a = match &p.target {
            Target::Any(Some(id), _) => h.resolved().into_iter().find(|a| &a.id == id && a.found),
            _ => h.default_agent(),
        };
        Ok(match a {
            Some(a) => !self.read().agent_tripped(h, &a.id)?,
            None => false,
        })
    }

    /// 「任意机器」能不能派：至少有一台机器接得了这块白板，并且上面有能用的这个 agent（没指定时是它的默认 agent）。
    /// 返回 agent 的名称（没指定时是 [`ANY_AGENT_LABEL`]）。join：加入协作，只算会接协作邀请的机器
    pub(super) fn any_target(&self, board: &BoardRef, agent: Option<&str>, role: Option<&crate::profiles::Profile>, join: bool) -> Result<String> {
        let hosts = self.read().host_rows()?;
        if hosts.is_empty() {
            return Err(BoardError::new(ErrorCode::NoSuchHost, "还没有机器：在要干活的机器上运行 board host，它会出现在「机器」里"));
        }
        let path = board.path();
        let mut able: Vec<&HostRow> = vec![];
        let mut why: Vec<String> = vec![];
        for h in &hosts {
            match self.read().board_unfit(h, board)? {
                Some(u) => why.push(format!("{}（{}）", h.name, u.short())),
                None if join && !h.joins => why.push(format!("{}（board 版本太旧，不会接协作邀请）", h.name)),
                None => able.push(h),
            }
        }
        if able.is_empty() {
            return Err(BoardError::new(ErrorCode::BoardNotOnHost, format!("没有能接 {path} 的机器：{}", why.join("；"))).with_detail(json!({ "board": path })));
        }
        let mut label: Option<String> = None;
        let mut why_role: Vec<String> = vec![];
        for h in &able {
            if let Some(p) = role {
                if let Err(why) = crate::profiles::fit(p, h, self.now) {
                    why_role.push(format!("{}（{why}）", h.name));
                    continue;
                }
            }
            let a = match agent {
                Some(id) => h.resolved().into_iter().find(|a| a.id == id && a.found),
                None => h.default_agent(),
            };
            if let Some(a) = a {
                if !self.read().agent_tripped(h, &a.id)? {
                    label = Some(if agent.is_some() { a.name } else { ANY_AGENT_LABEL.to_string() });
                    break;
                }
            }
        }
        if let (None, Some(p)) = (&label, role) {
            if why_role.len() == able.len() {
                return Err(BoardError::new(ErrorCode::AgentNotOnHost, format!("能接 {path} 的机器都跑不了角色「{}」：{}", p.name, why_role.join("；")))
                    .with_detail(json!({ "board": path, "profile": p.id })));
            }
        }
        label.ok_or_else(|| {
            let names: Vec<&str> = able.iter().map(|h| h.name.as_str()).collect();
            BoardError::new(
                ErrorCode::AgentNotOnHost,
                match agent {
                    Some(id) => format!("能接 {path} 的机器（{}）上都没有能用的 agent「{id}」", names.join("、")),
                    None => format!("能接 {path} 的机器（{}）上都没有能用的 agent", names.join("、")),
                },
            )
        })
    }

    /// 挑机器时的一台候选：还能再开几个会话（上限 − 在跑的会话 − 已经排在它上面、还没开始的；会话里排着的不占会话位），
    /// 和最近一次给它派发的时间
    pub(crate) fn candidate(&self, h: &HostRow) -> Result<crate::fit::Candidate> {
        let queued: i64 = self.tx.query_row(
            "SELECT (SELECT COUNT(*) FROM dispatches WHERE host_id = ?1 AND state = 'queued' AND (session IS NULL OR session = id)) +
                    (SELECT COUNT(*) FROM team_members m WHERE m.host_id = ?1 AND m.removed_at IS NULL
                       AND EXISTS (SELECT 1 FROM team_rounds WHERE member = m.id AND state = 'queued')
                       AND NOT EXISTS (SELECT 1 FROM team_rounds WHERE member = m.id AND state = 'running'))",
            [h.id],
            |r| r.get(0),
        )?;
        let last_at: i64 = self.tx.query_row("SELECT COALESCE(MAX(COALESCE(started_at, created_at)), 0) FROM dispatches WHERE host_id = ?1", [h.id], |r| r.get(0))?;
        Ok(crate::fit::Candidate { name: h.name.clone(), free: h.max - self.sessions_on(h)? - queued, last_at })
    }

    /// 一台机器现在能开始新的派发：在线、没暂停接单、没在等重启或升级
    pub(super) fn can_start(h: &HostRow, now: i64) -> bool {
        h.online(now) && !h.paused && !h.restarting()
    }

    /// 给「任意机器」的排队派发挑机器（创建时、机器上报时、有派发结束时、机器设置变了时都跑一遍）：
    /// 1. 已经分给一台机器、但那台机器现在开始不了它的（离线、暂停接单、等重启、被移除、接不了这块白板了）收回；
    /// 2. 没有机器的按创建先后，在「接得了这块白板、有能用的 agent、现在能开始、还有空位」的机器里用
    ///    [`crate::fit::pick_host`] 挑一台，记到派发上——之后和指定机器的派发一样，由那台 board host 开始。
    /// 没有合适的机器就接着排
    pub(crate) fn assign_any(&mut self) -> Result<()> {
        let pending: Vec<i64> = self.collect(
            "SELECT id FROM dispatches WHERE any_host = 1 AND state = 'queued' AND (session IS NULL OR session = id) ORDER BY id",
            [],
            |r| r.get(0),
        )?;
        if pending.is_empty() {
            return Ok(());
        }
        let hosts = self.read().host_rows()?;
        let now = self.now;
        for id in &pending {
            let d = self.drow(*id)?;
            if d.host_id == 0 {
                continue;
            }
            let board = self.board_of(d.board)?;
            let why = match hosts.iter().find(|h| h.id == d.host_id) {
                None => Some("已经被移除".to_string()),
                Some(h) if !h.online(now) => Some("离线了".to_string()),
                Some(h) if h.paused => Some("暂停接单了".to_string()),
                Some(h) if h.restarting() => Some("在等重启或升级".to_string()),
                Some(h) if d.join() && !h.joins => Some("换成了旧版 board，不会接协作邀请".to_string()),
                Some(h) if !d.profile.is_empty() && !h.can_run(&d.profile, self.now) => Some("跑不了这个角色了".to_string()),
                Some(h) => self.read().board_unfit(h, &board)?.map(|u| format!("接不了这块白板了（{}）", u.short())),
            };
            if let Some(why) = why {
                self.unassign(&d, &why)?;
            }
        }
        let mut cands: Vec<(usize, crate::fit::Candidate)> = vec![];
        for (i, h) in hosts.iter().enumerate() {
            if !Self::can_start(h, now) {
                continue;
            }
            cands.push((i, self.candidate(h)?));
        }
        let mut seq = 0;
        for id in pending {
            let d = self.drow(id)?;
            if d.host_id != 0 {
                continue;
            }
            let board = self.board_of(d.board)?;
            // 这张卡能去的机器，和它在那台机器上用的 agent
            let mut list: Vec<crate::fit::Candidate> = vec![];
            let mut agents: Vec<(String, HostAgent)> = vec![];
            for (i, c) in &cands {
                let h = &hosts[*i];
                if c.free <= 0 || (d.join() && !h.joins) || self.read().board_unfit(h, &board)?.is_some() {
                    continue;
                }
                if !d.profile.is_empty() && !h.can_run(&d.profile, self.now) {
                    continue;
                }
                let a = if d.any_agent { h.default_agent() } else { h.resolved().into_iter().find(|a| a.id == d.agent && a.found) };
                let Some(a) = a else { continue };
                if self.read().agent_tripped(h, &a.id)? {
                    continue;
                }
                list.push(c.clone());
                agents.push((h.name.clone(), a));
            }
            let Some(pick) = crate::fit::pick_host(&list).map(|c| c.name.clone()) else { continue };
            let Some((_, a)) = agents.into_iter().find(|(n, _)| *n == pick) else { continue };
            let Some((_, c)) = cands.iter_mut().find(|(_, c)| c.name == pick) else { continue };
            let h = hosts.iter().find(|h| h.name == pick).expect("候选来自 hosts");
            // 批量派发排在这个会话里的几张跟着它走（default/main#737）
            self.tx.execute(
                "UPDATE dispatches SET host_id = ?2, host = ?3, agent = ?4, agent_label = ?5
                 WHERE id = ?1 OR (session = ?1 AND state = 'queued')",
                params![d.id, h.id, h.name, a.id, a.name],
            )?;
            let who = if d.profile.is_empty() { a.name.clone() } else { h.profile(&d.profile).map(|p| p.name.clone()).unwrap_or_else(|| a.name.clone()) };
            let what = if d.join() { "协作邀请" } else { "任意机器" };
            let text = format!("{what}：分给 {} · {who}（能接的机器里空位最多，还有 {} 个）", h.name, c.free);
            self.track_dispatch(d.board, d.card, &Actor::system(), "dispatch", &text)?;
            // 这一遍里后面的卡片看到的是分完之后的空位；刚分到的排到轮流的最后
            c.free -= 1;
            seq += 1;
            c.last_at = now + seq;
            self.touch_hosts();
        }
        Ok(())
    }

    /// 收回一条已经分给某台机器、还没开始的「任意机器」派发：回到没有机器的状态，等下一遍重新挑
    pub(super) fn unassign(&mut self, d: &DRow, why: &str) -> Result<()> {
        self.tx.execute(
            "UPDATE dispatches SET host_id = 0, host = '',
                    agent = CASE WHEN any_agent = 1 THEN '' ELSE agent END,
                    agent_label = CASE WHEN any_agent = 1 THEN ?2 ELSE agent_label END
             WHERE id = ?1 OR (session = ?1 AND state = 'queued')",
            params![d.id, ANY_AGENT_LABEL],
        )?;
        let what = if d.join() { "协作邀请" } else { "任意机器" };
        self.track_dispatch(d.board, d.card, &Actor::system(), "dispatch", &format!("{what}：{} {why}，这次派发收回，重新挑机器", d.host))?;
        self.touch_hosts();
        Ok(())
    }

    /// 改派：把一条还在排队的派发换到另一台机器（`host` 是机器名），或者交给任意机器（`host` 为空）。
    /// 已经开始的不能改（先停止它）；定时领取的会话里排着的由那个会话接着做，也不能改。批量派发排成的会话里的
    /// 改派后从会话里拿出来单独排队，会话第 1 张改派时由后面一张接替开头（default/main#737）。
    /// 换到指定机器时：`agent` 没给就沿用原来的，那台机器上用不了时换成它的默认 agent；校验和手动派发一样
    pub fn dispatch_move(&mut self, id: i64, host: Option<&str>, agent: Option<&str>, profile: Option<&str>, by: &Actor) -> Result<Dispatch> {
        let d = self.drow(id)?;
        match d.state.as_str() {
            "queued" => {}
            "running" => return Err(BoardError::usage(format!("派发 #{id} 已经开始，不能改派：先停止它，再重新派发"))),
            _ => return Err(BoardError::usage(format!("派发 #{id} 已经结束"))),
        }
        if d.session != d.id && d.source == "cron" {
            return Err(BoardError::usage(format!("派发 #{id} 排在会话里，由那个会话接着做，不能改派：先取消它，再重新派发")));
        }
        let board = self.board_of(d.board)?;
        let agent = agent.map(str::trim).filter(|s| !s.is_empty());
        // 角色：给了就换成它；没给、也没给 agent 时沿用原来的角色（原来按 agent 派的接着按 agent）
        let role = match profile.map(str::trim).filter(|s| !s.is_empty()) {
            Some(key) => Some(self.read().profile_by(key)?.ok_or_else(|| BoardError::usage(format!("没有角色「{key}」")))?),
            None if agent.is_none() && !d.profile.is_empty() => {
                Some(self.read().profile(&d.profile)?.ok_or_else(|| BoardError::usage("这次派发的角色已经删掉了：改派时选一个角色"))?)
            }
            None => None,
        };
        let agent = role.as_ref().map(|p| p.agent.as_str()).or(agent);
        let from = Self::dispatch_words(&d);
        match host.map(str::trim).filter(|s| !s.is_empty()) {
            None => {
                let label = self.any_target(&board, agent, role.as_ref(), d.join())?;
                let who = role_label(&label, role.as_ref());
                self.leave_session(&d)?;
                self.tx.execute(
                    "UPDATE dispatches SET host_id = 0, host = '', agent = ?2, agent_label = ?3, any_host = 1, any_agent = ?4,
                            profile = '', profile_name = '', provider = '', note = '' WHERE id = ?1",
                    params![d.id, agent.unwrap_or(""), label, agent.is_none() as i64],
                )?;
                self.set_profile(d.id, role.as_ref())?;
                self.track_dispatch(d.board, d.card, by, "dispatch", &format!("改派给任意机器 · {who}（原来 {from}）"))?;
                self.touch_hosts();
                self.assign_any()?;
            }
            Some(name) => {
                let h = self.host_row(name)?.ok_or_else(|| no_such_host(name))?;
                if d.join() {
                    Self::host_joins(&h)?;
                }
                if let Some(p) = &role {
                    if let Err(why) = crate::profiles::fit(p, &h, self.now) {
                        return Err(BoardError::new(ErrorCode::AgentNotOnHost, format!("机器「{name}」跑不了角色「{}」：{why}", p.name)));
                    }
                }
                // 没说用哪个 agent：沿用原来的；那台机器上用不了它时换成默认 agent
                let keep = if d.agent.is_empty() { None } else { Some(d.agent.as_str()) };
                let a = match agent {
                    Some(id) => self.dispatch_agent(&h, Some(id))?,
                    None => match keep.map(|id| self.dispatch_agent(&h, Some(id))) {
                        Some(Ok(a)) => a,
                        _ => self.dispatch_agent(&h, None)?,
                    },
                };
                if let Some(u) = self.read().board_unfit(&h, &board)? {
                    return Err(u.error(name, &board));
                }
                let same_role = role.as_ref().map(|p| p.id.as_str()).unwrap_or("") == d.profile;
                if h.id == d.host_id && a.id == d.agent && !d.any_host && same_role {
                    return self.read().dispatch(id);
                }
                self.leave_session(&d)?;
                self.tx.execute(
                    "UPDATE dispatches SET host_id = ?2, host = ?3, agent = ?4, agent_label = ?5, any_host = 0, any_agent = 0,
                            profile = '', profile_name = '', provider = '', note = '' WHERE id = ?1",
                    params![d.id, h.id, h.name, a.id, a.name],
                )?;
                self.set_profile(d.id, role.as_ref())?;
                let wait = if !h.online(self.now) {
                    "，等机器上线"
                } else if h.paused {
                    "（机器暂停接单）"
                } else {
                    ""
                };
                let who = role_label(&a.name, role.as_ref());
                self.track_dispatch(d.board, d.card, by, "dispatch", &format!("改派到 {} · {who}{wait}（原来 {from}）", h.name))?;
                self.touch_hosts();
            }
        }
        self.read().dispatch(id)
    }

    /// 改派前离开批量派发排成的会话：排在会话里的拿出来单独排队；会话第 1 张由后面一张接替开头（[`W::regroup`]）
    fn leave_session(&mut self, d: &DRow) -> Result<()> {
        if d.session == d.id {
            self.tx.execute("UPDATE dispatches SET session = NULL WHERE id = ?1", [d.id])?;
            self.regroup(d.id)
        } else {
            self.tx.execute("UPDATE dispatches SET session = NULL WHERE id = ?1", [d.id])?;
            Ok(())
        }
    }

    /// 机器掉线超过 50 秒，服务端已经把它在跑的派发按「机器掉线」结束、卡片放回了可领取状态；之后机器恢复连接、
    /// agent 进程其实还在干活。卡片还没被别人领走（还在可领取状态、没有持有者、没有别的排队或在跑的派发）时把这次派发接回：
    /// 名字重新上线、以它重新领取卡片、派发回到在跑，agent 接着做，不用结束它、换一台从头来。
    /// 接不回（卡片已经被领走、被人移走、被删）时什么也不做，board host 照旧结束那个 agent。返回有没有接回
    pub(super) fn dispatch_revive(&mut self, id: i64, host: &str, token: Option<i64>) -> Result<bool> {
        let row: Option<(String, Option<String>, String)> =
            self.tx.query_row("SELECT state, result, host FROM dispatches WHERE id = ?1", [id], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?))).optional()?;
        let Some((state, result, on)) = row else { return Ok(false) };
        if state != "done" || result.as_deref() != Some("lost") || on != host {
            return Ok(false);
        }
        let d = self.drow(id)?;
        let Some(name) = d.name.clone() else { return Ok(false) };
        let board = self.board_of(d.board)?;
        let actor = Actor::agent(name.clone());
        // 加入协作的不领卡：卡片还在就接回，谁持有它、在哪个状态都不管
        if d.join() && !self.card_exists(d.board, d.card)? {
            return Ok(false);
        }
        // 掉线期间人把这一条锁上了：不接着拆
        if crate::lock::is_locked(self.tx, d.board, d.card)? {
            return Ok(false);
        }
        let works = d.kind.is_empty();
        if works {
            let card: Option<(String, Option<String>)> = self
                .tx
                .query_row("SELECT col, holder FROM cards WHERE board = ?1 AND id = ?2 AND deleted_at IS NULL", params![d.board, d.card], |r| Ok((r.get(0)?, r.get(1)?)))
                .optional()?;
            let Some((col, holder)) = card else { return Ok(false) };
            let flow = flow_of(self.tx, d.board)?;
            let busy: i64 = self.tx.query_row("SELECT COUNT(*) FROM dispatches WHERE board = ?1 AND card = ?2 AND state != 'done' AND kind != 'join'", params![d.board, d.card], |r| r.get(0))?;
            if holder.is_some() || !flow.is_claim(&col) || busy > 0 {
                return Ok(false);
            }
        }
        // 名字被别的在线会话用着（很少见）：不接
        if self.agent_check_with_agent(Some(&d.agent), &name, Some(d.host_id), token, crate::agents::NameOwner::Host).is_err() {
            return Ok(false);
        }
        if works {
            self.dispatch_ok = true;
            let claimed = self.exec(&board, &actor, Cmd::Claim { id: Some(d.card) });
            self.dispatch_ok = false;
            if claimed.is_err() {
                self.tx.execute("UPDATE agents SET off_at = ?2 WHERE name = ?1", params![name, self.now])?;
                return Ok(false);
            }
        }
        self.tx.execute("UPDATE dispatches SET state = 'running', result = NULL, ended_at = NULL, exit_code = NULL WHERE id = ?1", [id])?;
        let text = if d.join() {
            format!("机器 {host} 恢复连接：{name} 接着参与协作（接回掉线前的派发，{}）", Self::dispatch_words(&d))
        } else {
            format!("机器 {host} 恢复连接：这张卡还没被别人领走，{name} 接着做（接回掉线前的派发，{}）", Self::dispatch_words(&d))
        };
        self.track_dispatch(d.board, d.card, &actor, "dispatch", &text)?;
        self.touch_hosts();
        Ok(true)
    }

    /// 半成品交接：派发结束时 agent 的 worktree 里还有没推到远端的改动，board host 把它们保存成了 wip 分支。
    /// 在卡片上评论怎么结束的、留下了什么、agent 最后做了什么，最后一行是 `未完成的改动：<分支>`——接手的 agent
    /// 按 board-skills 的约定从这条分支接着做，不用从头来。派发结束之后也能调（机器掉线的那种就是结束之后才推的）
    pub fn dispatch_wip(&mut self, id: i64, branch: &str, how: &str, changes: &str, tail: &[String]) -> Result<()> {
        let branch = branch.trim();
        let ok = branch.starts_with("wip/") && branch.len() <= 120 && branch.chars().all(|c| c.is_ascii_alphanumeric() || "._/-".contains(c)) && !branch.contains("..");
        if !ok {
            return Err(BoardError::usage(format!("wip 分支名不对：{branch}")));
        }
        let d = self.drow(id)?;
        if !self.card_exists(d.board, d.card)? {
            return Ok(());
        }
        // 锁着时评论不上去：报给 board host，它在自己的日志里写明 wip 分支
        self.ensure_unlocked(d.board, d.card)?;
        let board = self.board_of(d.board)?;
        let line = |t: &str| t.trim().chars().take(300).collect::<String>();
        let mut text = format!(
            "board host（{}）：这次派发结束时，{} 的 worktree 里还有没推到远端的改动，已经保存到分支 `{branch}`。\n\n- 怎么结束的：{}\n- 留下了什么：{}",
            d.host,
            d.name.as_deref().unwrap_or(&d.agent_label),
            line(how),
            line(changes)
        );
        let tail: Vec<String> = tail.iter().map(|t| line(t)).filter(|t| !t.is_empty()).collect();
        if !tail.is_empty() {
            let skip = tail.len().saturating_sub(10);
            text += "\n- agent 最后做的：\n";
            text += &tail[skip..].iter().map(|t| format!("  - {t}")).collect::<Vec<_>>().join("\n");
        }
        // 加入协作的：不是这张卡没做完的主线，不写「未完成的改动：」——持有者的 board base 会照那一行切到这条分支上去
        text += &if d.join() {
            format!("\n\n这是协作者留下的，不是这张卡的主线：持有者按需要从 `{branch}` 里取，用完删掉这条分支。")
        } else {
            format!("\n\n接手时从这条分支接着做（先看它相对集成分支改了什么），不用从头来；做完推进集成分支后删掉这条分支。\n\n未完成的改动：{branch}")
        };
        soft(self.exec(&board, &Actor::system(), Cmd::Comment { id: d.card, text }))?;
        Ok(())
    }

    /// 取消排队中的派发，或请求停止正在跑的派发（board host 结束 agent 进程后上报结束）。who 是给人看的称呼
    pub fn dispatch_cancel(&mut self, id: i64, by: &Actor, who: &str) -> Result<Dispatch> {
        let d = self.drow(id)?;
        match d.state.as_str() {
            "queued" => {
                // 记下是谁取消的：会话结束时自动取消的排队这一轮还能重排，人取消的不再排（见 dispatch_pull 的 skip）
                self.tx.execute("UPDATE dispatches SET stop_by = ?2 WHERE id = ?1", params![id, who])?;
                self.close_dispatch(&d, "canceled", None)?;
                let back = self.give_back(&d, by)?;
                let what = if d.join() { format!("取消了协作邀请，派发 {id}") } else { "取消了派发".to_string() };
                self.track_dispatch(d.board, d.card, by, "dispatch", &format!("{what}（{}）{back}", Self::dispatch_words(&d)))?;
            }
            "running" => self.request_stop(id, by, who)?,
            _ => return Err(BoardError::usage(format!("派发 #{id} 已经结束"))),
        }
        self.read().dispatch(id)
    }

    /// 一张卡片排队或正在跑的派发（不含加入协作的）；没有时 USAGE，有加入协作的就列出来
    pub fn card_dispatch_id(&self, board: &BoardRef, card: i64) -> Result<i64> {
        if let Some(d) = self.read().card_dispatch(board, card)? {
            return Ok(d.id);
        }
        let joins: Vec<String> = self
            .read()
            .card_joins(board, card)?
            .iter()
            .map(|d| {
                let host = if d.host.is_empty() { "任意机器" } else { d.host.as_str() };
                let who = d.name.as_deref().filter(|n| !n.is_empty()).unwrap_or(if d.profile_name.is_empty() { &d.agent_label } else { &d.profile_name });
                format!("派发 {}（{host} · {who}，{}）", d.id, if d.state == "queued" { "排队" } else { "在跑" })
            })
            .collect();
        let more = if joins.is_empty() { String::new() } else { format!("；加入协作的有 {}，用 --id <派发编号> 指定其中一个", joins.join("、")) };
        Err(BoardError::usage(format!("#{card} 没有排队或正在跑的派发{more}")))
    }

    /// 取消、停止时指定了派发编号又写了卡片：两个要对得上，免得把别的卡的派发停了
    pub fn dispatch_on_card(&self, id: i64, board: &BoardRef, card: i64) -> Result<i64> {
        let d = self.drow(id)?;
        if d.board != board.id || d.card != card {
            return Err(BoardError::new(ErrorCode::NotFound, format!("派发 {id} 不是 #{card} 的")));
        }
        Ok(id)
    }

    /// 请求停止正在跑的派发：记下是谁，board host 收到后结束 agent 进程树再上报结束
    pub(crate) fn request_stop(&mut self, id: i64, by: &Actor, who: &str) -> Result<()> {
        let d = self.drow(id)?;
        if d.state != "running" || d.stop_by.is_some() {
            return Ok(());
        }
        self.tx.execute("UPDATE dispatches SET stop_by = ?2 WHERE id = ?1", params![id, who])?;
        let what = if d.join() { "停止协作" } else { "停止派发" };
        self.track_dispatch(d.board, d.card, by, "dispatch", &format!("{what}：通知 {} 结束 agent 进程（{}）", d.host, Self::dispatch_words(&d)))?;
        self.touch_hosts();
        Ok(())
    }

    /// 人把排队的卡片移走（拖出它排队的锁定状态，或拖出可领取状态）：排队中的派发自动取消（规则引擎调用，卡片已经放到新位置）
    pub(crate) fn cancel_queued_on_move(&mut self, b: i64, card: i64, by: &Actor) -> Result<()> {
        if let Some((id, _)) = self.queued_dispatch(b, card)? {
            let d = self.drow(id)?;
            self.close_dispatch(&d, "canceled", None)?;
            // 排队时记下的原来的可领取状态：卡片已经被人移走，不再用它
            self.tx.execute("UPDATE cards SET claimed_from = NULL WHERE board = ?1 AND id = ?2 AND holder IS NULL", params![b, card])?;
            self.track(b, card, by, "dispatch", &format!("卡片被移走，排队的派发自动取消（{}）", Self::dispatch_words(&d)))?;
        }
        Ok(())
    }

    /// 卡片到了终点：还没开始的协作邀请取消（在跑的看到状态变化后自己收尾，见 board-skills 的 collaborate.md）
    pub(crate) fn cancel_queued_joins(&mut self, b: i64, card: i64, by: &Actor) -> Result<()> {
        let ids: Vec<i64> =
            self.collect("SELECT id FROM dispatches WHERE board = ?1 AND card = ?2 AND state = 'queued' AND kind = 'join' ORDER BY id", params![b, card], |r| r.get(0))?;
        for id in ids {
            let d = self.drow(id)?;
            self.close_dispatch(&d, "canceled", None)?;
            self.track(b, card, by, "dispatch", &format!("卡片已经完成，排队的协作邀请自动取消，派发 {id}（{}）", Self::dispatch_words(&d)))?;
        }
        Ok(())
    }

    /// 名字现在是以协作者的身份在跑（[`KIND_JOIN`]）：在哪张卡上
    pub(crate) fn joining(&self, name: &str) -> Result<Option<i64>> {
        Ok(self
            .tx
            .query_row("SELECT card FROM dispatches WHERE name = ?1 AND state = 'running' AND kind = 'join' ORDER BY id DESC LIMIT 1", [name], |r| r.get(0))
            .optional()?)
    }

    /// 卡片删除前：排队的派发取消，正在跑的请求停止（规则引擎调用）
    pub(crate) fn on_card_delete(&mut self, b: i64, card: i64, by: &Actor) -> Result<()> {
        let ids: Vec<(i64, String)> =
            self.collect("SELECT id, state FROM dispatches WHERE board = ?1 AND card = ?2 AND state != 'done'", params![b, card], |r| {
                Ok((r.get(0)?, r.get(1)?))
            })?;
        for (id, state) in ids {
            if state == "queued" {
                let d = self.drow(id)?;
                self.close_dispatch(&d, "canceled", None)?;
            } else {
                self.tx.execute("UPDATE dispatches SET stop_by = COALESCE(stop_by, ?2) WHERE id = ?1", params![id, by.display()])?;
                self.touch_hosts();
            }
        }
        Ok(())
    }
}
