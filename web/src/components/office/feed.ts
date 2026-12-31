/* ==========================================================================
   「可视化」的数据（default/main#775）：把工作区里的机器和派发、最近的工具调用、活跃的团队，整理成像素引擎认的样子（model.ts）。
   全是纯函数，取数和订阅在 useOffice.ts
   - 一个派送的会话是一个人：同一个 agent 进程用 board next 接着做几张卡，人不换（key 用会话标识）
   - 人在终端里自己开的会话（/board-skills）没有派发，按在线的 agent 名字认：名字在线就有这个人，手上的卡是它持有的那张
   - 团队没有「发生了什么」的接口，只有现在的样子：派活、验收这些一次性的事由前后两次对比得出（teamEvents）
   ========================================================================== */
import { builtinName } from '../../lib/agentMeta';
import { isJoin } from '../../lib/hosts';
import { toolKind } from '../../lib/runEvents';
import { statusRoles } from '../../lib/review';
import type { AgentInfo, CardDetail, Dispatch, DispatchResult, HeldCard, HostInfo, RunActivity, Status, Team, TeamMember, Workspace } from '../../lib/types';
import type { Character, OfficeEvent, OfficeHost, OfficeJob, OfficeState, OfficeWorker, Outcome, Work, WorkerState } from './model';

/* ---------------- 长相 ---------------- */

const BY_MODEL: [Character, RegExp][] = [
  ['deepseek', /deepseek/i],
  ['claude', /claude|opus|sonnet|haiku|fable/i],
  ['gpt', /gpt|codex|(^|[/_-])o\d/i],
];
/** 模型名看不出是哪家的（中转、自己起的别名）：按它跑在哪个 agent 里 */
const BY_AGENT: Record<string, Character> = { dsh: 'deepseek', claude: 'claude', codex: 'gpt' };

export function characterOf(model: string, agent: string): Character {
  return BY_MODEL.find(([, re]) => re.test(model))?.[0] ?? BY_AGENT[agent] ?? 'other';
}

/** 名牌上的模型名：去掉供应商、分组前缀（`group/x-1` → `x-1`） */
export const shortModel = (model: string) => model.split('/').pop()!.trim();

/* ---------------- 在做什么 ---------------- */

export function workOf(tool: string): Work {
  const k = toolKind(tool);
  return k === 'edit' ? 'edit' : k === 'read' || k === 'search' || k === 'web' ? 'read' : 'run';
}

const base = (p: string) => p.trim().replace(/[\\/]+$/, '').split(/[\\/]/).pop() ?? '';

/** 气泡里的一句话：「读 flow.rs」「跑 cargo test」。说不清的（待办、不认识的工具）返回空，不冒泡 */
export function sayOf(a: Pick<RunActivity, 'tool' | 'args'>): string {
  const args = a.args.trim();
  switch (toolKind(a.tool)) {
    case 'read':
      return args ? `读 ${base(args)}` : '';
    case 'search':
      return args ? `搜 ${args}` : '';
    case 'edit':
      return args ? `改 ${base(args)}` : '';
    case 'shell':
      return args ? `跑 ${args}` : '';
    case 'web':
      return '查网页';
    case 'task':
      return '派子 agent';
    default:
      return '';
  }
}

/* ---------------- 派送 ---------------- */

/** 会话标识：旧服务端没有 session 时一张卡一个会话 */
export const sessionOf = (d: Dispatch) => d.session ?? d.id;
const dispatchKey = (d: Dispatch) => `s:${sessionOf(d)}`;

function jobOf(board: string, card: number, title: string, path: string): OfficeJob {
  return { ref: board === path ? `#${card}` : `${board}#${card}`, title, board, card };
}

/** 机器上报的、这个 agent 配置文件里现在的模型 */
const hostModel = (hosts: HostInfo[], host: number | undefined, agent: string) => hosts.find(h => h.id === host)?.agents.find(a => a.id === agent)?.model || '';
/** 派发没带模型（按机器上 agent 自己的配置跑）时，用这台机器上报的 */
const modelOf = (d: Dispatch, hosts: HostInfo[]) => d.model || hostModel(hosts, d.hostId, d.agent);

function dispatchWorkers(ds: Dispatch[], hosts: HostInfo[], act: Map<number, RunActivity>, path: string): OfficeWorker[] {
  const groups = new Map<number, Dispatch[]>();
  for (const d of ds) {
    const s = sessionOf(d);
    const g = groups.get(s);
    if (g) g.push(d);
    else groups.set(s, [d]);
  }
  return [...groups].map(([s, g]) => {
    const running = g.find(d => d.state === 'running');
    // 会话的第一张已经结束、下一张还没开始的空档：人还坐在工位上，不回门厅排队
    const between = !running && g.every(d => d.id !== s);
    const d = running ?? g[0];
    const model = modelOf(d, hosts);
    const a = running && act.get(running.id);
    return {
      key: `s:${s}`,
      kind: 'dispatch',
      character: characterOf(model, d.agent),
      label: shortModel(model) || d.agentLabel || builtinName(d.agent),
      agent: d.agent,
      role: d.profileName ?? '',
      host: d.hostId || null,
      state: running || between ? 'working' : 'queued',
      work: a ? workOf(a.tool) : 'read',
      job: jobOf(d.board, d.card, d.title, path),
      foreign: d.board !== path,
      ...(isJoin(d) && { join: true }),
      since: d.startedAt ?? d.createdAt,
    };
  });
}

/* ---------------- 自己开的会话 ---------------- */

/** 认不出机器的会话（那台电脑没跑 board host）都坐这一间。机器的编号从 1 开始，不会撞上 */
export const LOCAL_ROOM = 0;
const LOCAL_NAME = '本地会话';

export const sessionKey = (name: string) => `a:${name}`;
/** 手上的卡：每块白板最多一张，先看当前白板的 */
const heldOf = (a: AgentInfo, path: string): HeldCard | undefined => a.cards.find(c => c.board === path) ?? a.cards[0];

function sessionWorkers(agents: AgentInfo[], hosts: HostInfo[], teams: Team[], path: string): OfficeWorker[] {
  // 团队成员按 board-skills 领了他那张卡：已经有这个人了，不再多画一个
  const taken = new Set(teams.flatMap(t => t.members.flatMap(m => m.task?.card ?? [])));
  return agents
    .filter(a => !a.dispatched && !a.cards.some(c => taken.has(`${c.board}#${c.id}`)))
    .map(a => {
      const c = heldOf(a, path);
      const agent = a.agent ?? '';
      const model = hostModel(hosts, a.hostId, agent);
      const label = shortModel(model) || (agent ? builtinName(agent) : a.name);
      return {
        key: sessionKey(a.name),
        kind: 'session',
        character: characterOf(model || a.name, agent),
        label,
        agent,
        // 名牌上已经是名字的不再写一遍
        role: label === a.name ? '' : a.name,
        host: hosts.some(h => h.id === a.hostId) ? a.hostId! : LOCAL_ROOM,
        state: c ? 'working' : 'idle',
        // 过程不上传，只知道在做
        work: 'edit',
        job: c ? jobOf(c.board, c.id, c.title, path) : null,
        foreign: !!c && c.board !== path,
        since: c ? (c.runStartedAt ?? c.claimedAt ?? a.checkedAt) : a.checkedAt,
      };
    });
}

/** 上次还在手上、这次不在了的卡；名字下线了、卡还没来得及释放的也算 */
export interface Dropped {
  name: string;
  board: string;
  card: number;
  /** 这个会话也走了 */
  last: boolean;
}
export function droppedCards(prev: AgentInfo[], next: AgentInfo[]): Dropped[] {
  const now = new Map(next.map(a => [a.name, a]));
  return prev.flatMap(a => {
    if (a.dispatched) return [];
    const b = now.get(a.name);
    return a.cards.filter(c => !b?.cards.some(x => x.board === c.board && x.id === c.id)).map(c => ({ name: a.name, board: c.board, card: c.id, last: !b }));
  });
}

const PLACED = new Set(['move', 'claim', 'release', 'lost', 'timeout']);

/** 没有派发结果可查：看卡片现在在哪一列、最后一次是怎么动的 */
export function dropEvent(d: Dropped, card: CardDetail, statuses: Status[]): OfficeEvent {
  const how = card.activity.filter(x => PLACED.has(x.action)).at(-1)?.action;
  const roles = statusRoles(statuses);
  const outcome: Outcome =
    how === 'lost' || card.holder === d.name
      ? 'crashed'
      : roles.human.has(card.column)
        ? 'stuck'
        : roles.review.has(card.column) || statuses.some(s => s.key === card.column && s.final)
          ? 'review'
          : 'gone';
  return { type: 'end', key: sessionKey(d.name), outcome, last: d.last };
}

/* ---------------- 团队 ---------------- */

/** 几个团队同时在时按编号轮着用 */
export const TEAM_COLORS = ['#ffcf3f', '#6fd6ff', '#ff9ac4', '#9be08a'];

export function memberState(m: TeamMember): WorkerState {
  switch (m.task?.state) {
    case 'queued':
      // 上一轮还没退出就收到了新要求：人还在干活
      return m.running ? 'working' : 'queued';
    case 'running':
      return 'working';
    case 'waiting':
      return 'asking';
    case 'review':
      return 'review';
    default:
      // 没派过活、已验收、失败、取消：在工位上待命
      return 'idle';
  }
}

const memberKey = (id: number) => `m:${id}`;
const REF = /^([^#]+)#(\d+)$/;

function memberWorker(t: Team, m: TeamMember, path: string): OfficeWorker {
  const card = m.task?.card ? REF.exec(m.task.card) : null;
  const job = !m.task ? null : card ? jobOf(card[1], Number(card[2]), m.task.text, path) : { ref: '', title: m.task.text };
  return {
    key: memberKey(m.id),
    kind: 'member',
    character: characterOf(m.model, m.agent),
    label: shortModel(m.model) || builtinName(m.agent),
    agent: m.agent,
    // 主控给成员起的名字和角色都写上：名牌上只有模型名
    role: [m.name, m.profileName].filter(Boolean).join(' · '),
    host: m.hostId,
    state: memberState(m),
    // 团队成员的过程要等一轮结束才上传，中途只知道在干活
    work: 'edit',
    job,
    foreign: !!card && card[1] !== path,
    team: t.id,
    // 团队任务没有记开始时间，界面不显示用了多久
    since: 0,
  };
}

/** 前后两次对比，得出中间发生的事。prev 为空（刚打开）时没有事可演 */
export function teamEvents(prev: Team[] | null, next: Team[]): OfficeEvent[] {
  if (!prev) return [];
  const out: OfficeEvent[] = [];
  for (const t of next) {
    const old = prev.find(x => x.id === t.id);
    const seen = Math.max(0, ...(old?.messages.map(m => m.id) ?? []));
    // 团队是新出现的：它更早的消息也是刚发生的
    const fresh = t.messages.filter(m => m.id > seen);
    for (const m of t.members) {
      const key = memberKey(m.id);
      const was = old?.members.find(x => x.id === m.id)?.task ?? null;
      const is = m.task;
      if (is && (is.id !== was?.id || is.version > was.version)) out.push({ type: 'assign', key, text: is.last });
      for (const x of fresh) {
        if (x.member !== m.id) continue;
        if (x.kind === 'question') out.push({ type: 'ask', key, text: x.text });
        else if (x.kind === 'message' || x.kind === 'waiting') out.push({ type: 'say', key, text: x.text });
        else if (x.kind === 'report') out.push({ type: 'report', key, text: x.text });
        else if (x.kind === 'failed' || x.kind === 'canceled') out.push({ type: 'fail', key, text: x.text });
      }
      if (is?.state === 'done' && was?.id === is.id && was.state !== 'done') out.push({ type: 'accept', key });
    }
  }
  return out;
}

/* ---------------- 合起来 ---------------- */

export interface Feed {
  ws: Workspace;
  /** 当前白板（项目/白板） */
  path: string;
  /** 派发 ID → 最近一次工具调用 */
  activity: Map<number, RunActivity>;
  teams: Team[];
  /** 每间房从有人起最多坐过几个人（自己开的会话不受会话上限管，工位随人数加）：人走了工位留着，房间不会当场缩小、把还在收拾的人挤没 */
  peak?: ReadonlyMap<number, number>;
  /** 离场的动作还没演完的房间，上一次的样子：先留着，也不缩小 */
  leaving?: readonly OfficeHost[];
}

/** 有人的机器：坐着的、待命的，还有排队时已经指定了这台机器的 */
export const occupied = (workers: OfficeWorker[]): Set<number> => new Set(workers.flatMap(w => w.host ?? []));

/** 有自己开的会话的房间，现在坐着几个人 */
export function crowded(workers: OfficeWorker[]): Map<number, number> {
  const out = new Map<number, number>();
  for (const w of workers) if (w.kind === 'session' && w.host != null) out.set(w.host, workers.filter(x => x.host === w.host && x.state !== 'queued').length);
  return out;
}

export function officeState({ ws, path, activity, teams, peak, leaving = [] }: Feed): OfficeState {
  const hosts = ws.hosts ?? [];
  const workers = [
    ...dispatchWorkers(ws.dispatches ?? [], hosts, activity, path),
    ...teams.flatMap(t => t.members.map(m => memberWorker(t, m, path))),
    ...sessionWorkers(ws.agents ?? [], hosts, teams, path),
  ];
  // 有人就只画有人的机器（掉线、被移除的也画，人才有地方坐），一个人都没有才画全部在线的
  const used = new Set([...occupied(workers), ...leaving.map(r => r.id)]);
  const seated = (id: number) => workers.filter(w => w.host === id && w.state !== 'queued').length;
  const kept = (id: number) => leaving.find(r => r.id === id)?.seats ?? 0;
  const rooms: OfficeHost[] = hosts
    .filter(h => (used.size ? used.has(h.id) : h.online))
    .map(h => ({ id: h.id, name: h.name, seats: Math.max(h.max, seated(h.id), peak?.get(h.id) ?? 0, kept(h.id)) }));
  for (const d of ws.dispatches ?? [])
    if (d.hostId && used.has(d.hostId) && !rooms.some(r => r.id === d.hostId)) rooms.push({ id: d.hostId, name: d.host, seats: Math.max(1, seated(d.hostId)) });
  for (const t of teams)
    for (const m of t.members) if (!rooms.some(r => r.id === m.hostId)) rooms.push({ id: m.hostId, name: m.host, seats: Math.max(1, seated(m.hostId)) });
  const local = Math.max(seated(LOCAL_ROOM), peak?.get(LOCAL_ROOM) ?? 0);
  if (local) rooms.push({ id: LOCAL_ROOM, name: LOCAL_NAME, seats: local });
  for (const r of leaving) if (!rooms.some(x => x.id === r.id)) rooms.push(r);
  return {
    hosts: rooms,
    workers,
    teams: teams.map(t => ({ id: t.id, name: t.name, character: characterOf('', t.harness), agent: t.harness, host: t.host, color: TEAM_COLORS[t.id % TEAM_COLORS.length] })),
  };
}

/** 一台机器上正在占用会话位的人数：派送的会话加上正在跑的团队成员（待命的成员、人自己开的会话坐在工位上，但不占位） */
export function usedSeats(ws: Workspace, teams: Team[], host: number): number {
  const sessions = new Set((ws.dispatches ?? []).filter(d => d.state === 'running' && d.hostId === host).map(sessionOf));
  return sessions.size + teams.reduce((n, t) => n + t.members.filter(m => m.running && m.hostId === host).length, 0);
}

/* ---------------- 派送的一张卡结束了 ---------------- */

/** 上次还在跑、这次不在了的派发：结果要另外取（工作区里只有没结束的） */
export function endedRuns(prev: Dispatch[], next: Dispatch[]): Dispatch[] {
  const alive = new Set(next.map(d => d.id));
  return prev.filter(d => d.state === 'running' && !alive.has(d.id));
}

const OUTCOME: Record<DispatchResult, Outcome> = {
  // 拆解「未整理」里的条目没有交审，做完了也算交了活
  review: 'review', split: 'review', fine: 'review',
  stuck: 'stuck',
  crashed: 'crashed', timeout: 'crashed', lost: 'crashed',
  stopped: 'gone', canceled: 'gone', unclaimed: 'gone', nosplit: 'gone',
  quota: 'quota',
  // 协作的参与完就走，没有卡要交
  joined: 'gone',
};

/** left：这个会话还有没有别的派发（有就是接着做下一张，人不下班） */
export function endEvent(d: Dispatch, result: DispatchResult, left: Dispatch[]): OfficeEvent {
  return { type: 'end', key: dispatchKey(d), outcome: OUTCOME[result], last: !left.some(x => sessionOf(x) === sessionOf(d)) };
}

/* ---------------- 墙上的卡片：谁在做、在做什么 ---------------- */

const WORK_TEXT: Record<Work, string> = { read: '在读', edit: '在改', run: '在跑命令' };
const STATE_TEXT: Record<Exclude<WorkerState, 'working'>, string> = { queued: '排队中', idle: '待命', asking: '等主控答复', review: '等验收' };

export const doingText = (w: Pick<OfficeWorker, 'state' | 'work' | 'kind' | 'join'>) =>
  w.state !== 'working' ? STATE_TEXT[w.state] : w.join ? '在协作' : w.kind === 'member' ? '在干活' : w.kind === 'session' ? '在做' : WORK_TEXT[w.work];
