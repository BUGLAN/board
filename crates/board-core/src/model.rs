//! 数据模型：工作流、身份、快照（界面与 CLI 共用）。

use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

/// 心跳间隔：agent 会话 check 之后，skill 里的脚本每 10 秒发送一次 `board beat`，同时维持名字在线和卡片的持有（PRD §3、§8 规则 7）
pub const BEAT_MS: i64 = 10 * 1000;
/// 连续这么多次没收到心跳：名字离线；卡片（从领取或最近一次心跳算起）释放（PRD §3、§8 规则 7）
pub const BEAT_MISSES: i64 = 5;

/// 项目颜色色板
pub const PROJECT_COLORS: [&str; 8] =
    ["#FF6A33", "#4DB5FF", "#3DDC97", "#B98CFF", "#FFB020", "#FF5C8A", "#2DD4BF", "#94A3B8"];
/// 标签颜色色板
pub const LABEL_COLORS: [&str; 9] =
    ["#F43F5E", "#F97316", "#EAB308", "#22C55E", "#14B8A6", "#3B82F6", "#8B5CF6", "#EC4899", "#64748B"];

/// 状态颜色色板：前 4 个是主题色（随浅色 / 深色主题变化），其余是固定颜色
pub const STATUS_COLORS: [&str; 10] =
    ["todo", "doing", "review", "done", "#A855F7", "#EC4899", "#14B8A6", "#F59E0B", "#EF4444", "#84CC16"];

/// 「未整理」：每块白板固定都有，不属于工作流
pub const INBOX: &str = "inbox";
pub const INBOX_NAME: &str = "未整理";
/// 「稍后再做」的计数键：`counts` 里单独算，不占 `inbox`（default/main#585）
pub const LATER: &str = "later";
/// 已拆分原条目的计数键：`counts` 里单独算，不占 `inbox`；和 `later` 重合的原条目只算在 `later` 里
pub const SPLIT: &str = "split";

/// 状态块在白板上的位置：12 栏网格里的起始栏 x、宽度 w，以及决定上下先后的 y
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct Tile {
    pub x: i64,
    pub w: i64,
    pub y: f64,
}

/// 状态块里卡片的形态（PRD §7）：只影响界面显示
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum CardView {
    /// 卡片：编号、标题、标签、持有者和计时
    #[default]
    Card,
    /// 单行：编号和标题占一行
    Line,
    /// 磁贴：只显示编号，横向排列、自动换行
    Tile,
}

impl CardView {
    pub fn as_str(self) -> &'static str {
        match self {
            CardView::Card => "card",
            CardView::Line => "line",
            CardView::Tile => "tile",
        }
    }

    pub fn parse(s: &str) -> Option<CardView> {
        match s {
            "card" => Some(CardView::Card),
            "line" => Some(CardView::Line),
            "tile" => Some(CardView::Tile),
            _ => None,
        }
    }

    /// 没有设置过时：终点用磁贴，其他用卡片
    pub fn default_for(fin: bool) -> CardView {
        if fin { CardView::Tile } else { CardView::Card }
    }
}

/// 白板设置「保留顺序」开着时，状态块里卡片的排序依据（PRD §10.3）：只影响界面显示，不改优先级和领取顺序
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum OrderBy {
    /// 移入这个状态的时间
    #[default]
    Moved,
    /// 编号
    Id,
    /// 最近更新
    Updated,
    /// 标签（按项目里的标签顺序，没有标签的排最后）；不分方向
    Labels,
    /// 累计耗时
    Work,
}

impl OrderBy {
    pub fn as_str(self) -> &'static str {
        match self {
            OrderBy::Moved => "moved",
            OrderBy::Id => "id",
            OrderBy::Updated => "updated",
            OrderBy::Labels => "labels",
            OrderBy::Work => "work",
        }
    }

    pub fn parse(s: &str) -> Option<OrderBy> {
        match s {
            "moved" => Some(OrderBy::Moved),
            "id" => Some(OrderBy::Id),
            "updated" => Some(OrderBy::Updated),
            "labels" => Some(OrderBy::Labels),
            "work" => Some(OrderBy::Work),
            _ => None,
        }
    }
}

/// 一个状态的排序依据：按什么排、是否倒序。默认按移入时间，新移入的在最后
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct Order {
    pub by: OrderBy,
    /// 倒序（按标签时不用）
    #[serde(default)]
    pub desc: bool,
}

/// 工作流里的一个状态（PRD §7）
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Status {
    pub key: String,
    pub name: String,
    pub color: String,
    /// 可领取：board claim 从这里领取（至少一个）。排在最前面的一个是「首个可领取状态」，新建卡片放在这里
    pub claim: bool,
    /// 锁定：只能由 agent 领取进入；被持有期间只有持有者能编辑和移动
    pub lock: bool,
    /// 终点：只有人能把卡片移入或移出
    #[serde(rename = "final")]
    pub fin: bool,
    /// 错误节点：agent 异常退出、做不下去时沿连线移到这里；只有人能移出。不和可领取、锁定、终点同时打开
    /// （不可领取，配了定时领取也不会被下一轮重新领走）
    #[serde(default, rename = "error")]
    pub err: bool,
    /// 交审状态：`board submit` 把做完的卡片移到这里（从锁定状态连过来的）。人在状态设置里打开；
    /// 只有不是可领取、锁定、终点、错误节点的状态能打开。一块白板上都没打开时按名称里的关键词认（旧白板不用改设置）
    #[serde(default)]
    pub review: bool,
    /// 不在「可视化」（像素办公室）的墙上显示：只影响界面，和上面几项都不互斥，也不改任何卡片行为
    #[serde(default, rename = "officeHidden")]
    pub office_hidden: bool,
    /// 卡片形态；没有设置过时按 CardView::default_for 取
    #[serde(default)]
    pub view: CardView,
    /// 白板设置「保留顺序」开着时这块按什么排；旧服务端没有这个字段（按移入时间）
    #[serde(default)]
    pub order: Order,
    /// 状态块的位置；没有时界面用默认布局
    pub layout: Option<Tile>,
    /// 连线：从这里出发可以去往的状态（按工作流顺序）。agent 只能沿连线移动卡片（PRD §8 规则 12）
    #[serde(default)]
    pub to: Vec<String>,
}

/// 新建白板时的默认工作流：(标识, 名称, 颜色, 可领取, 锁定, 终点)
pub const DEFAULT_FLOW: [(&str, &str, &str, bool, bool, bool); 6] = [
    ("todo", "待办", "todo", true, false, false),
    ("doing", "进行中", "doing", false, true, false),
    ("review", "待审核", "review", false, false, false),
    ("done", "已完成", "done", false, false, true),
    ("rework", "返工", "#A855F7", true, false, false),
    ("check", "需人工校验", "#F59E0B", false, false, false),
];

/// 默认工作流的连线
pub const DEFAULT_EDGES: [(&str, &str); 7] = [
    ("todo", "doing"),
    ("doing", "review"),
    ("doing", "check"),
    ("review", "done"),
    ("review", "rework"),
    ("rework", "doing"),
    ("check", "todo"),
];

/// 一块白板的工作流（按顺序）
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(transparent)]
pub struct Flow(pub Vec<Status>);

impl Flow {
    pub fn get(&self, key: &str) -> Option<&Status> {
        self.0.iter().find(|s| s.key == key)
    }
    /// 首个可领取状态：新建卡片、整理、删除状态时卡片都放进这里（数据保证至少一个可领取状态；万一没有，退回第一个状态）
    pub fn home(&self) -> &Status {
        self.0.iter().find(|s| s.claim).unwrap_or(&self.0[0])
    }
    /// 是否可领取
    pub fn is_claim(&self, key: &str) -> bool {
        self.get(key).is_some_and(|s| s.claim)
    }
    /// 有没有连线 a → b
    pub fn has_edge(&self, a: &str, b: &str) -> bool {
        self.get(a).is_some_and(|s| s.to.iter().any(|t| t == b))
    }
    /// a 能去的状态名称，用「、」连接（错误信息里用）
    pub fn outs(&self, a: &str) -> String {
        let v: Vec<String> = self.get(a).map(|s| s.to.iter().map(|t| format!("「{}」", self.name(t))).collect()).unwrap_or_default();
        if v.is_empty() { "（没有连线）".into() } else { v.join("") }
    }
    pub fn is_lock(&self, key: &str) -> bool {
        self.get(key).is_some_and(|s| s.lock)
    }
    pub fn is_final(&self, key: &str) -> bool {
        self.get(key).is_some_and(|s| s.fin)
    }
    /// 状态的中文名；「未整理」也在这里
    pub fn name<'a>(&'a self, key: &'a str) -> &'a str {
        if key == INBOX {
            return INBOX_NAME;
        }
        self.get(key).map(|s| s.name.as_str()).unwrap_or(key)
    }
    /// 从可领取状态 from 领取后进入的锁定状态：from 连向的锁定状态里按顺序排在最前面的（PRD §8 规则 1）
    pub fn claim_target(&self, from: &str) -> Option<&Status> {
        self.0.iter().find(|s| s.lock && self.has_edge(from, &s.key))
    }
    /// 释放后卡片回到哪里：领取它时所在的可领取状态；那个状态已删除或不再可领取时，回首个可领取状态（PRD §8 规则 7）
    pub fn back_to(&self, from: Option<&str>) -> &Status {
        from.and_then(|k| self.get(k)).filter(|s| s.claim).unwrap_or_else(|| self.home())
    }
    /// 用标识或名称（不区分大小写）找状态；`inbox` / 「未整理」返回 INBOX
    pub fn resolve(&self, raw: &str) -> Option<String> {
        let q = raw.trim();
        let lower = q.to_lowercase();
        if lower == INBOX || q == INBOX_NAME {
            return Some(INBOX.to_string());
        }
        self.0
            .iter()
            .find(|s| s.key == q)
            .or_else(|| self.0.iter().find(|s| s.name.to_lowercase() == lower))
            .map(|s| s.key.clone())
    }
    /// 可选值说明（错误信息里用）
    pub fn choices(&self) -> String {
        let mut v: Vec<String> = self.0.iter().map(|s| format!("{}（{}）", s.name, s.key)).collect();
        v.push(format!("{INBOX_NAME}（{INBOX}）"));
        v.join("、")
    }
    /// 交审状态：状态设置里打开了「交审状态」的，或者锁定状态连出去、名称里带「审核」之类关键词的状态
    pub fn is_review(&self, key: &str) -> bool {
        self.get(key).is_some_and(|s| s.review && plain(s)) || self.role_of(key, &REVIEW_WORDS)
    }
    /// 需要人处理的状态：锁定状态连出去、名称里带「人工」之类关键词的状态
    pub fn is_human(&self, key: &str) -> bool {
        self.role_of(key, &HUMAN_WORDS)
    }
    /// 错误节点：状态设置里打开了「错误节点」的状态（看属性，不看名称）。和「需要人处理」分开认：
    /// 错误节点表示 agent 异常退出、做不下去，不是等人校验
    pub fn is_error(&self, key: &str) -> bool {
        self.get(key).is_some_and(|s| s.err)
    }
    /// 从锁定状态 from 沿连线能去的、需要人处理的状态（按工作流顺序第一个）。可领取状态和终点不算：
    /// 放回可领取状态人看不到出了问题，终点只归人管。「错误」节点另算（[`Self::error_after`]），不算在这里
    pub fn human_after(&self, from: &str) -> Option<&Status> {
        self.after(from, &HUMAN_WORDS)
    }
    /// 从锁定状态 from 沿连线能去的「错误」节点（按工作流顺序第一个）。agent 异常退出、做不下去时先去这里：
    /// 它不在可领取状态里，配了定时领取也不会被下一轮重新领走。
    /// 没有错误节点时由调用方退回 [`Self::human_after`]
    pub fn error_after(&self, from: &str) -> Option<&Status> {
        let s = self.get(from)?;
        s.to.iter().filter_map(|k| self.get(k)).find(|t| t.err)
    }
    /// 从锁定状态 from 沿连线能去的交审状态（按工作流顺序第一个）：`board submit` 把卡片移到这里
    /// 先看连出去的、打开了「交审状态」开关的；一个都没有时按名称里的关键词（还没设置过开关的旧白板）
    pub fn review_after(&self, from: &str) -> Option<&Status> {
        let s = self.get(from)?;
        s.to.iter().filter_map(|k| self.get(k)).find(|t| t.review && plain(t)).or_else(|| self.after(from, &REVIEW_WORDS))
    }
    /// 做不下去时从锁定状态 from 去哪：先错误节点，没有时是需要人处理的状态（`board giveup`，和派发异常退出时一样）
    pub fn giveup_after(&self, from: &str) -> Option<&Status> {
        self.error_after(from).or_else(|| self.human_after(from))
    }
    /// 从锁定状态 from 沿连线能去的下一个锁定状态（按工作流顺序第一个）。两级锁定的白板（进行中 → 测试中 → 待审核）上，
    /// 刚领到的卡连不到交审状态：持有者先 `board move` 到这里，再交审（default/main#542）
    pub fn next_lock(&self, from: &str) -> Option<&Status> {
        if !self.is_lock(from) {
            return None;
        }
        self.0.iter().find(|s| s.lock && s.key != from && self.has_edge(from, &s.key))
    }
    /// 交审前先移到下一个锁定状态的提示：「下一步是锁定状态「测试中」：先 board move 1 测试中，到那里再交审」。
    /// 只在 from 认不出交审状态、又连着下一个锁定状态时有
    pub fn next_lock_hint(&self, id: i64, from: &str) -> Option<String> {
        if self.review_after(from).is_some() {
            return None;
        }
        let s = self.next_lock(from)?;
        // 命令里写名称；名称带空白时写标识，复制出去的命令不会断开
        let arg = if s.name.trim().is_empty() || s.name.contains(char::is_whitespace) { &s.key } else { &s.name };
        Some(format!("下一步是锁定状态「{}」：先 board move {id} {arg}，到那里再交审", s.name))
    }
    /// `board submit` 从 from 认不出交审状态时的拒绝原因（`FORBIDDEN_COLUMN`）：连着下一个锁定状态时先移过去；
    /// 真的没有交审状态时请人标出来、这一次先 giveup
    pub fn no_review_reason(&self, id: i64, from: &str) -> String {
        match self.next_lock_hint(id, from) {
            Some(hint) => format!("#{id} 在「{}」，{hint}", self.name(from)),
            None => format!(
                "#{id} 在「{}」，没有连到交审状态，能去：{}。这块白板还没有标出交审状态：请人在状态设置里给等人复盘的那个状态打开「交审状态」（都没打开时按名称认，名称里带「审核」「review」这类词）；这一次先用 board giveup {id} 交给人，评论里写明已经做完、推到了哪个提交",
                self.name(from),
                self.outs(from)
            ),
        }
    }
    /// 从锁定状态 from 连出去、名称里带 words 的状态里按工作流顺序排在最前面的一个（错误节点不算）
    fn after(&self, from: &str, words: &[&str]) -> Option<&Status> {
        let s = self.get(from)?;
        s.to.iter().filter_map(|k| self.get(k)).find(|t| !t.claim && !t.fin && !t.lock && !t.err && words_in(t, words))
    }
    fn role_of(&self, key: &str, words: &[&str]) -> bool {
        let Some(s) = self.get(key) else { return false };
        !s.claim && !s.lock && !s.fin && !s.err && words_in(s, words) && self.0.iter().any(|l| l.lock && l.to.iter().any(|t| t == key))
    }
}

/// 交审状态名称里的关键词（board-skills「认出角色」：等人审核的状态）
const REVIEW_WORDS: [&str; 4] = ["审核", "审查", "评审", "review"];
/// 需要人处理的状态名称里的关键词（board-skills「认出角色」：等人处理的状态）
const HUMAN_WORDS: [&str; 7] = ["人工", "人处理", "人确认", "需人", "check", "manual", "human"];

/// 不是可领取、锁定、终点、错误节点的状态：只有这样的状态能当交审状态、需要人处理的状态
fn plain(s: &Status) -> bool {
    !s.claim && !s.lock && !s.fin && !s.err
}

fn words_in(s: &Status, words: &[&str]) -> bool {
    let (name, key) = (s.name.to_lowercase(), s.key.to_lowercase());
    words.iter().any(|w| name.contains(w) || key.contains(w))
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ActorKind {
    Human,
    Agent,
    System,
}

impl ActorKind {
    pub fn as_str(self) -> &'static str {
        match self {
            ActorKind::Human => "human",
            ActorKind::Agent => "agent",
            ActorKind::System => "system",
        }
    }
    pub fn parse(s: &str) -> ActorKind {
        match s {
            "agent" => ActorKind::Agent,
            "system" => ActorKind::System,
            _ => ActorKind::Human,
        }
    }
}

/// agent 名字最长多少个字符（PRD §3）
pub const AGENT_NAME_MAX: usize = 48;

/// agent 名字的格式说明（`USAGE` 的原因里用）
pub const AGENT_NAME_SHAPE: &str =
    "格式是 <运行环境>/<模型>，需要时加 -<后缀>；两段都只能用小写字母、数字、. 和 -，并以字母或数字开头，只有一个 /，总长不超过 48 个字符，例如 claude/opus-5.5、dsh/deepseek-v4.1-flash、claude/opus-5.5-login";

/// agent 名字的格式（PRD §3）：`<运行环境>/<模型>`，需要时加 `-<后缀>`，例如 `claude/opus-5.5`、
/// `claude/opus-5.5-login`。不合格式时返回原因（含格式说明）
pub fn check_agent_name(name: &str) -> Result<(), String> {
    let ok_part = |s: &str| {
        s.chars().next().is_some_and(|c| c.is_ascii_lowercase() || c.is_ascii_digit())
            && s.chars().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '.' || c == '-')
    };
    if name.chars().count() > AGENT_NAME_MAX {
        return Err(format!("名字「{name}」超过 {AGENT_NAME_MAX} 个字符：{AGENT_NAME_SHAPE}"));
    }
    match name.split_once('/') {
        Some((env, model)) if ok_part(env) && ok_part(model) => Ok(()),
        _ => Err(format!("名字「{name}」格式不对：{AGENT_NAME_SHAPE}")),
    }
}

/// 谁在操作：界面上是人，CLI 是 agent，超时释放、心跳中断、定时派发是系统（文本里显示成 board）
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Actor {
    pub kind: ActorKind,
    pub name: String,
    /// 跑在哪个 agent 里：从名字表按 `name` 带出来，界面画头像用。没有记录、旧数据或旧服务端没有这个字段时为空
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub agent: Option<String>,
}

impl Actor {
    pub fn human() -> Self {
        Actor { kind: ActorKind::Human, name: String::new(), agent: None }
    }
    pub fn agent(name: impl Into<String>) -> Self {
        Actor { kind: ActorKind::Agent, name: name.into(), agent: None }
    }
    pub fn system() -> Self {
        Actor { kind: ActorKind::System, name: String::new(), agent: None }
    }
    pub fn is_agent(&self) -> bool {
        self.kind == ActorKind::Agent
    }
    pub fn is_human(&self) -> bool {
        self.kind == ActorKind::Human
    }
    /// 在文本（动态、CLI 输出）里怎么称呼。系统身份就是 board 本身，界面上用同一个词（web 的 SYSTEM_NAME）
    pub fn display(&self) -> &str {
        match self.kind {
            ActorKind::Human => "人",
            // 系统身份带名字的（「定时建卡」）显示名字，其余是 board 本身
            ActorKind::System if !self.name.is_empty() => &self.name,
            ActorKind::System => "board",
            ActorKind::Agent => &self.name,
        }
    }
}

/// 变更来自哪里：界面 / CLI / 系统（超时扫描）
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Via {
    Ui,
    Cli,
    System,
}

impl Via {
    pub fn as_str(self) -> &'static str {
        match self {
            Via::Ui => "ui",
            Via::Cli => "cli",
            Via::System => "system",
        }
    }
    pub fn parse(s: &str) -> Via {
        match s {
            "cli" => Via::Cli,
            "system" => Via::System,
            _ => Via::Ui,
        }
    }
}

/// 一次写操作的来源。client 是界面窗口的标识，用于让窗口忽略自己触发的高亮
#[derive(Debug, Clone)]
pub struct Origin {
    pub via: Via,
    pub client: Option<String>,
}

impl Origin {
    pub fn ui(client: Option<String>) -> Self {
        Origin { via: Via::Ui, client }
    }
    pub fn cli() -> Self {
        Origin { via: Via::Cli, client: None }
    }
    pub fn system() -> Self {
        Origin { via: Via::System, client: None }
    }
}

/// 工作区里项目、白板上的 `pos`：原来是无限画布上节点的位置，项目页换成提交时间轴后不再保存，固定是 `{x: 0, y: 0}`。
/// 只为旧版 CLI 留着：它反序列化工作区时这一项必须有（没有就整个 `/api/workspace` 读不出来）；新版不读，旧版都升级后再删
#[derive(Debug, Clone, Copy, Default, PartialEq, Serialize)]
pub struct OldPos {
    x: f64,
    y: f64,
}

/// 已定位的白板
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BoardRef {
    pub id: i64,
    pub project: String,
    pub key: String,
}

impl BoardRef {
    pub fn path(&self) -> String {
        format!("{}/{}", self.project, self.key)
    }
}

/* ------------------------------- 快照 ------------------------------- */

/// 各状态的卡片数（键是状态标识，含 `inbox`；`later` 是「未整理」里收到「稍后再做」的条目，
/// `split` 是已经拆出卡片后隐藏的原条目，两者都不算在 `inbox` 里，也不重复计算）
pub type Counts = BTreeMap<String, i64>;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Label {
    pub id: i64,
    pub name: String,
    pub color: String,
    /// 项目内使用这个标签的卡片数
    pub uses: i64,
    /// 仅人可打：只有人能在界面上给已有卡片加、去，agent 加、去时被拒绝（USAGE）；agent 建卡时可以带上。旧数据默认 false（agent 可打）
    #[serde(rename = "humanOnly", default)]
    pub human_only: bool,
    /// 优先：不带 ID 领取（和定时领取）时，带这个标签的卡片先被领取。旧数据默认 false
    #[serde(default)]
    pub priority: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BoardInfo {
    pub key: String,
    pub path: String,
    pub name: String,
    pub desc: String,
    /// 白板说明（Markdown，可以为空）
    #[serde(default)]
    pub readme: String,
    /// 所在项目的代码仓库地址（git 远端，例如 `git@github.com:o/r.git`）；空表示没设。旧服务端没有这一项。
    /// 仓库设在项目上（[`ProjectInfo::repo`]），这里带一份给只看白板的地方用（PRD §4）
    #[serde(default)]
    pub repo: String,
    /// 所在项目的集成分支；空表示按原来的规则（AGENTS.md / CLAUDE.md，没写就用远端默认分支）。旧服务端没有这一项
    #[serde(default)]
    pub branch: String,
    /// 见 [`OldPos`]
    #[serde(skip_deserializing)]
    pub pos: OldPos,
    pub created_at: i64,
    pub updated_at: i64,
    pub counts: Counts,
    /// 工作流（不含布局）
    pub statuses: Vec<Status>,
    /// 正在这块白板上工作的 agent（按工作流和状态内顺序）
    pub holders: Vec<String>,
    /// 定时建卡（PRD §4「定时建卡」）。旧服务端没有这一项
    #[serde(default)]
    pub card_crons: Vec<crate::card_crons::CardCron>,
    /// 参与自动领取（PRD §9.1「自动领取」）：关掉后机器不会自动领这块白板的卡，手动派发照常。旧服务端没有这一项
    #[serde(default = "yes")]
    pub auto: bool,
}

fn yes() -> bool {
    true
}

/// 仓库地址最长多少个字符
pub const REPO_MAX: usize = 500;
/// 集成分支名最长多少个字符（git 的分支名实际上限远大于这个数）
pub const BRANCH_MAX: usize = 200;

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ProjectInfo {
    pub key: String,
    pub name: String,
    pub desc: String,
    pub color: String,
    /// 见 [`OldPos`]
    #[serde(skip_deserializing)]
    pub pos: OldPos,
    pub created_at: i64,
    pub labels: Vec<Label>,
    /// 隐藏的标签：名称匹配任一条正则（不区分大小写）的标签不出现在侧栏、提示词菜单、标签选择器里（default/main#324）。
    /// 旧库、新建的项目默认 `^v\d`（版本标签）；旧服务端没有这个字段，界面按默认处理
    #[serde(default = "default_hidden_labels")]
    pub hidden_labels: Vec<String>,
    /// 代码仓库地址（git 远端）；空表示没设。一个项目一个仓库，项目下所有白板共用：提交号、`gh#123` 变链接和
    /// 给机器克隆（`<工作空间>/<项目>`）都用它（PRD §4）。旧服务端没有这一项（那时设在白板上）
    #[serde(default)]
    pub repo: String,
    /// 集成分支；空表示按原来的规则（AGENTS.md / CLAUDE.md，没写就用远端默认分支）。旧服务端没有这一项
    #[serde(default)]
    pub branch: String,
    /// 项目目录：每台机器上这个项目的目录是 `<工作空间>/<项目目录>`；空表示用项目标识（PRD §4，#488）。旧服务端没有这一项
    #[serde(default)]
    pub dir: String,
    /// 不在左侧项目面板显示（默认 false＝显示）；有搜索词或它是当前项目时仍然显示（default/main#610）
    #[serde(default)]
    pub hidden: bool,
    pub boards: Vec<BoardInfo>,
}

/// 项目默认隐藏的标签：版本标签（v0.1.24 这类，里程碑按它认版本）
pub fn default_hidden_labels() -> Vec<String> {
    vec![r"^v\d".to_string()]
}

/// 隐藏规则最多几条、每条最长几个字符
pub const HIDDEN_LABELS_MAX: usize = 20;
pub const HIDDEN_LABEL_LEN: usize = 100;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Workspace {
    pub rev: i64,
    pub now: i64,
    pub projects: Vec<ProjectInfo>,
    /// 在线的 agent（所有白板，按名字排序）
    #[serde(default)]
    pub agents: Vec<AgentInfo>,
    /// 机器（board host，按名字排序）
    #[serde(default)]
    pub hosts: Vec<crate::hosts::HostInfo>,
    /// 排队和正在跑的派发（按创建先后）
    #[serde(default)]
    pub dispatches: Vec<crate::hosts::Dispatch>,
    /// 机器对话（hosts/chat.rs，最近有动静的在前）
    #[serde(default)]
    pub chats: Vec<crate::hosts::Chat>,
    /// 接不了的「机器 × 白板」和原因（`fit.rs`）：界面照着禁用、显示，不自己再算
    #[serde(default)]
    pub blocks: Vec<crate::fit::Block>,
    /// 每块白板「跑第一张卡」还差什么（`firstrun.rs`）：界面照着画清单，不自己再算。旧版服务端没有
    #[serde(default)]
    pub checklist: Vec<crate::firstrun::Checklist>,
    /// 调度的全局设置：领取规则、兜底、服务端现在的时间（`sched.rs`）
    #[serde(default)]
    pub sched: crate::sched::Sched,
    /// 单个附件的大小上限（字节）：设置页改过的，没改过时是服务端启动时的配置，所以由 board-server 填。界面上传前按它检查；旧版服务端没有
    #[serde(default, rename = "maxFileBytes", skip_serializing_if = "Option::is_none")]
    pub max_file_bytes: Option<u64>,
}

/// 一个在线的 agent（PRD §3）：名字最近一次心跳在 50 秒以内
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AgentInfo {
    pub name: String,
    /// 这个名字跑在哪个 agent 里（claude、dsh、codex …）：名字本身不再带 agent 标识，界面靠它画图标。
    /// 旧格式（`<agent 标识>-<机器名>/<模型名>`）解析不出、`--as` 自己起的名字里也没有时为空，界面退回字母头像
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub agent: Option<String>,
    /// 首次 check 的时间
    pub checked_at: i64,
    /// 最近一次心跳（check 也算一次）
    pub beat_at: i64,
    /// 在哪台机器上 check 的（机器的 id）；认不出（那台电脑没跑 board host）时为空
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub host_id: Option<i64>,
    /// board host 派发时生成的名字；不是的话是人自己开的会话
    #[serde(default)]
    pub dispatched: bool,
    /// 它持有的卡片（每块白板最多一张；可能没有）
    pub cards: Vec<HeldCard>,
    /// 会话标识：只在新版 CLI check 成功时返回一次，之后 agent 级心跳和 final 都要带上
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub session: Option<String>,
    /// 名字由服务端按机器设置生成时（`board check --agent <标识>`）才有：名字里的模型和这台机器、这个 agent
    /// 现在的设置一致。对不上（机器改名了、模型不是这个）时，之后的心跳会按设置算出的名字换过去
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub modeled: Option<bool>,
}

/// agent 持有的一张卡片：白板路径加上卡片本身
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct HeldCard {
    pub board: String,
    #[serde(flatten)]
    pub card: Card,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Card {
    pub id: i64,
    pub title: String,
    pub body: String,
    /// 状态标识；「未整理」是 `inbox`
    pub column: String,
    pub holder: Option<String>,
    /// 持有者跑在哪个 agent 里：从名字表里带出来，界面画持有者的图标用（新名字不再带 agent 标识）。
    /// 持有者没有记录、旧服务端没有这个字段时为空，界面按旧格式从名字解析
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub holder_agent: Option<String>,
    pub claimed_at: Option<i64>,
    /// 最近一次心跳（发了 final 之后是 final 的时间）；还没开始心跳时为空
    pub beat_at: Option<i64>,
    /// 这一次的开始时间（第一次心跳）；没有进行中的一次时为空
    pub run_started_at: Option<i64>,
    /// 已经结束的各次耗时之和（毫秒），不含进行中的这一次。每一次先截断到整秒再相加，
    /// 等于动态里逐次记的耗时之和（PRD §8 规则 6），所以总是整秒
    pub work_ms: i64,
    /// 做过几次（含进行中的这一次）
    pub runs: i64,
    /// 其中几次是异常退出
    pub runs_lost: i64,
    /// 收到的心跳总次数（各次之和，含 final）
    #[serde(default)]
    pub beats: i64,
    /// 最近一次领取结束的时间（final、心跳中断、释放都算）；没有结束过的领取时为空。评论、编辑、移动不影响它
    #[serde(default)]
    pub finished_at: Option<i64>,
    /// 领取它时所在的可领取状态；释放后回到这里（PRD §8 规则 7）
    #[serde(default)]
    pub claimed_from: Option<String>,
    /// 标签 ID（属于白板所在的项目）
    pub labels: Vec<i64>,
    pub created_at: i64,
    pub updated_at: i64,
    /// 移入现在这个状态的时间（新建、移动、领取、释放都算；同一状态里调整顺序不算）。旧服务端没有这个字段
    #[serde(default)]
    pub moved_at: i64,
    pub created_by: Actor,
    /// 评论数
    pub comments: i64,
    /// 人看过这一条的时间（PRD §10.5）：「未整理」里 agent 记下、还没被人看过的条目算「新」。
    /// 人展开过、在详情里打开过、编辑过、整理过、合并过都算看过。旧服务端没有这个字段
    #[serde(default)]
    pub seen_at: Option<i64>,
    /// 拆自：同一块白板上另一张卡的编号（`board new --from`）。原卡删除、永久删除后照样留着编号。旧服务端没有这个字段
    #[serde(default)]
    pub split_from: Option<i64>,
    /// 复制自：同一块白板上另一张卡的编号（界面「复制为新卡片」，仅人）。原卡删除、永久删除后照样留着编号。旧服务端没有这个字段
    #[serde(default)]
    pub copied_from: Option<i64>,
    /// 「稍后再做」（default/main#303）：人把「未整理」里的这一条先收起来的时间；NULL = 没收起。
    /// 收起的条目不在「未整理」的列表里显示，状态、位置、标签、描述、评论都不动；离开「未整理」时清掉。旧服务端没有这个字段
    #[serde(default)]
    pub later_at: Option<i64>,
    /// 拆解过（default/main#735）：第一次有卡 `--from` 它建出来的时间；没拆过为空。「未整理」里拆解过的原条目一直隐藏
    /// （并进拆出的那组），删掉拆出的卡也不变，只有「撤销拆解」（[`crate::engine::Cmd::Unsplit`]）清掉。旧服务端没有这个字段
    #[serde(default)]
    pub split_at: Option<i64>,
    /// 锁定（default/main#805）：人锁住「未整理」里这一条的时间；NULL = 没锁。锁着时对所有人和 agent 只读（PRD §8 规则 14），
    /// 只有人能解锁。旧服务端没有这个字段
    #[serde(default)]
    pub locked_at: Option<i64>,
}

impl Card {
    /// 「未整理」里收进分组、不在界面的未整理列表里直接显示的条目（default/main#773）：收到「稍后再做」的是 [`LATER`]，
    /// 拆解过的原条目是 [`SPLIT`]；两者都有时算 [`LATER`]，和 `counts` 的口径一致。不在「未整理」、或直接显示的为 None
    pub fn inbox_group(&self) -> Option<&'static str> {
        if self.column != INBOX {
            None
        } else if self.later_at.is_some() {
            Some(LATER)
        } else if self.split_at.is_some() {
            Some(SPLIT)
        } else {
            None
        }
    }
}

impl BoardSnapshot {
    /// 去掉「未整理」里收进分组的条目（「稍后再做」「已拆分」，见 [`Card::inbox_group`]），`cols` 和 `cards` 都去掉。
    /// 给 agent 的快照用（default/main#789）：agent 看到的「未整理」和界面上直接显示的一样。要在清空 `cards` 之前调
    pub fn hide_grouped_inbox(&mut self) {
        let hidden: Vec<i64> = self.cards.values().filter(|c| c.inbox_group().is_some()).map(|c| c.id).collect();
        for id in &hidden {
            self.cards.remove(id);
        }
        if let Some(ids) = self.cols.get_mut(INBOX) {
            ids.retain(|id| !hidden.contains(id));
        }
    }
}

/// 「未整理」里分组的名称：[`LATER`]「稍后再做」、[`SPLIT`]「已拆分」
pub fn inbox_group_name(key: &str) -> &'static str {
    if key == LATER { "稍后再做" } else { "已拆分" }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Activity {
    /// 编号：所有卡片共用一个序列，只增不减，删掉的不再用；后加到这张卡片上的总比已有的大（合并进来的评论也换新编号），
    /// `board wait --after` 靠它接着读
    pub id: i64,
    pub at: i64,
    pub actor: Actor,
    /// comment | system
    pub kind: String,
    pub action: String,
    pub text: String,
    /// 评论被作者修改过时，最后一次修改的时间
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub edited_at: Option<i64>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CardDetail {
    #[serde(flatten)]
    pub card: Card,
    pub activity: Vec<Activity>,
    /// 附件（PRD §5）
    #[serde(default)]
    pub attachments: Vec<crate::files::Attachment>,
    /// 拆出：「拆自」是这张的卡片（不含回收站里的），按编号。旧服务端没有这个字段
    #[serde(default, rename = "splitInto")]
    pub split_into: Vec<i64>,
    /// 复制为：「复制自」是这张的卡片（不含回收站里的），按编号。旧服务端没有这个字段
    #[serde(default, rename = "copiedInto")]
    pub copied_into: Vec<i64>,
}


/// 卡片命令（`POST /api/cmd`）、读一张卡（`GET /api/card`）、`board next` 的返回：卡片详情，加上它所在白板的工作流、
/// 仓库这些（`board`）。命令行画输出要用，有了它就不用先取一次白板快照，读写一张卡只发一个请求（default/main#549）。
/// 旧服务端的返回里没有 `board`
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CardResp {
    #[serde(flatten)]
    pub detail: CardDetail,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub board: Option<BoardBrief>,
}

impl std::ops::Deref for CardResp {
    type Target = CardDetail;
    fn deref(&self) -> &CardDetail {
        &self.detail
    }
}

/// 卡片所在的白板：命令行画输出用到的那部分（白板快照 brief 里的）
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct BoardBrief {
    /// 规范路径（请求里可以只写项目标识）
    pub path: String,
    /// 服务端执行这次请求的时间（写命令就是写入的时间）
    pub now: i64,
    pub statuses: Vec<Status>,
    #[serde(default)]
    pub repo: String,
    #[serde(default)]
    pub branch: String,
    /// 这次请求新领取了这张卡（领取、`board start`）；只是读、或者卡片本来就由自己持有时为 false
    #[serde(default)]
    pub claimed_now: bool,
    /// 所在项目的标签：卡片带了标签时才有（命令行写标签名、是否优先用）
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub labels: Vec<Label>,
}

/// 回收站里的一张卡片（PRD §8 规则 10）：字段与卡片相同，另外记下删除的时间、谁删的、删除前在哪个状态、排在第几位
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TrashCard {
    #[serde(flatten)]
    pub card: Card,
    /// 删除的时间
    pub deleted_at: i64,
    /// 删除的人
    pub deleted_by: Actor,
    /// 删除前所在的状态（工作流状态或 `inbox`）
    pub col: String,
    /// 删除前在状态里的名次（从 0 数，只算没进回收站的卡片）；恢复时排回这个名次
    pub pos: i64,
    /// 删除前领取它的那个可领取状态（被删时还被持有的才有）：恢复后回到这里，而不是首个可领取状态。
    /// 卡片本身的 `claimedFrom` 在删除时已被清空，这里另起名字，免得和它的 JSON 字段撞上
    #[serde(default)]
    pub held_from: Option<String>,
}

/// 全局事件流里的一条（界面的「最近动态」与跨窗口高亮用）
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Event {
    pub id: i64,
    pub board: String,
    pub card_id: i64,
    pub title: String,
    pub at: i64,
    pub actor: Actor,
    pub op: String,
    pub text: String,
    pub via: Via,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub client: Option<String>,
}

/// 每个状态里的卡片 ID（按顺序；键是状态标识，含 `inbox`）
pub type Cols = BTreeMap<String, Vec<i64>>;

/// 一块白板的完整状态（不含每张卡片的动态，详情另取）
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BoardSnapshot {
    pub rev: i64,
    pub now: i64,
    pub path: String,
    /// 工作流（按顺序，含布局）
    pub statuses: Vec<Status>,
    pub cols: Cols,
    pub cards: BTreeMap<i64, Card>,
    /// 终点状态默认只带最近移入的 FINAL_RECENT 张（cols、cards 里都没有更早的）：状态 → 省略的张数。
    /// 取全量（full）或没有省略时为空；旧服务端没有这个字段
    #[serde(default)]
    pub omitted: BTreeMap<String, usize>,
    /// 拆出的卡被上面的省略挡在快照外的原条目：原条目 ID → 省略掉的拆出卡张数（不含回收站里的）。
    /// 界面靠快照里的「拆自」算拆成了几张、能不能撤销拆解，拆出的卡全在被省略的终点状态里时就认不出，要看这里
    /// （default/main#534；隐藏原条目现在看卡片的 split_at，旧服务端靠它）。取全量或没有省略时为空；旧服务端没有这个字段
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub split_omitted: BTreeMap<i64, usize>,
    /// 最近的事件（新的在后）
    pub log: Vec<Event>,
    /// 白板设置里「保存布局」存下的布局（只含现在还在的状态）；没保存过为空。旧服务端没有这个字段
    #[serde(default)]
    pub saved_layout: Option<BTreeMap<String, Tile>>,
    /// 保留顺序：开着时界面上每个状态块按自己的排序依据（Status.order）显示，拖动只换状态、不改顺序；
    /// 关着时拖到哪就在哪，顺序按拖动的结果保存。旧服务端没有这个字段（当作关着）
    #[serde(default)]
    pub keep_sorted: bool,
    /// 回收站里的张数（PRD §8 规则 10、§10.3 侧栏「回收站 · N」）。旧服务端没有这个字段
    #[serde(default)]
    pub trash: i64,
    /// 所在项目的代码仓库地址（空表示没设）：评论里的提交号、`gh#123` 按它变成链接（PRD §4）。旧服务端没有这个字段
    #[serde(default)]
    pub repo: String,
    /// 所在项目的集成分支（空表示按仓库的 AGENTS.md / CLAUDE.md，没写就用远端默认分支）。旧服务端没有这个字段
    #[serde(default)]
    pub branch: String,
    /// 所在项目的标签：只有请求带 `labels=1` 时才有（命令行用：一个请求拿到工作流和标签，不用再取整个工作区）。
    /// 界面的标签在工作区里，不带这个参数；旧服务端没有这个字段
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub labels: Option<Vec<Label>>,
}

/// 白板快照里每个终点状态默认带的张数（最近移入的，也就是最下面的几张）；更早的按需取全量
pub const FINAL_RECENT: usize = 50;
