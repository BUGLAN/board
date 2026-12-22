/* ==========================================================================
   「可视化」的数据（default/main#775）：把工作区里的机器和派发、最近的工具调用、活跃的团队，整理成像素引擎认的样子（model.ts）。
   全是纯函数，取数和订阅在 useOffice.ts
   - 一个派送的会话是一个人：同一个 agent 进程用 board next 接着做几张卡，人不换（key 用会话标识）
   - 团队没有「发生了什么」的接口，只有现在的样子：派活、验收这些一次性的事由前后两次对比得出（teamEvents）
   ========================================================================== */
import { builtinName } from '../../lib/agentMeta';
import { toolKind } from '../../lib/runEvents';
import type { Dispatch, DispatchResult, HostInfo, RunActivity, Team, TeamMember, Workspace } from '../../lib/types';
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

/** 派发没带模型（按机器上 agent 自己的配置跑）时，用这台机器上报的 */
function modelOf(d: Dispatch, hosts: HostInfo[]): string {
  return d.model || hosts.find(h => h.id === d.hostId)?.agents.find(a => a.id === d.agent)?.model || '';
}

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
      since: d.startedAt ?? d.createdAt,
    };
  });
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
}

export function officeState({ ws, path, activity, teams }: Feed): OfficeState {
  const hosts = ws.hosts ?? [];
  const workers = [...dispatchWorkers(ws.dispatches ?? [], hosts, activity, path), ...teams.flatMap(t => t.members.map(m => memberWorker(t, m, path)))];
  // 在线的机器都有一间房；掉线、被移除但手上还有人的也留着，人才有地方坐
  const seated = (id: number) => workers.filter(w => w.host === id && w.state !== 'queued').length;
  const rooms: OfficeHost[] = hosts.filter(h => h.online || seated(h.id) > 0).map(h => ({ id: h.id, name: h.name, seats: Math.max(h.max, seated(h.id)) }));
  for (const d of ws.dispatches ?? [])
    if (d.hostId && seated(d.hostId) > 0 && !rooms.some(r => r.id === d.hostId)) rooms.push({ id: d.hostId, name: d.host, seats: seated(d.hostId) });
  for (const t of teams)
    for (const m of t.members) if (!rooms.some(r => r.id === m.hostId)) rooms.push({ id: m.hostId, name: m.host, seats: Math.max(1, seated(m.hostId)) });
  return {
    hosts: rooms,
    workers,
    teams: teams.map(t => ({ id: t.id, name: t.name, character: characterOf('', t.harness), agent: t.harness, host: t.host, color: TEAM_COLORS[t.id % TEAM_COLORS.length] })),
  };
}

/** 一台机器上正在占用会话位的人数：派送的会话加上正在跑的团队成员（待命的成员坐在工位上，但不占位） */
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
};

/** left：这个会话还有没有别的派发（有就是接着做下一张，人不下班） */
export function endEvent(d: Dispatch, result: DispatchResult, left: Dispatch[]): OfficeEvent {
  return { type: 'end', key: dispatchKey(d), outcome: OUTCOME[result], last: !left.some(x => sessionOf(x) === sessionOf(d)) };
}

/* ---------------- 墙上的卡片：谁在做、在做什么 ---------------- */

const WORK_TEXT: Record<Work, string> = { read: '在读', edit: '在改', run: '在跑命令' };
const STATE_TEXT: Record<Exclude<WorkerState, 'working'>, string> = { queued: '排队中', idle: '待命', asking: '等主控答复', review: '等验收' };

export const doingText = (w: Pick<OfficeWorker, 'state' | 'work' | 'kind'>) =>
  w.state !== 'working' ? STATE_TEXT[w.state] : w.kind === 'member' ? '在干活' : WORK_TEXT[w.work];
