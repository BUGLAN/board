/* ==========================================================================
   任务下发（board host）：机器、派发的小工具（任务下发需求 §八）
   ========================================================================== */
import claudeIcon from '../assets/agents/claude.png';
import dshIcon from '../assets/agents/dsh.png';
import codexIcon from '../assets/agents/codex.svg';
import type { AgentMotion } from './agent-motion';
import { ALL_DAY, winWords } from './sched';
import type { AgentAuth, AgentQuota, BoardInfo, Dispatch, DispatchResult, HostAgent, HostBlock, HostDir, HostInfo, SelfTestAsk, Status, Workspace } from './types';
import { metaColor, skillHome } from './agentMeta';
import { agentColor, agentGlyph, hhmm } from './util';

/** agent 标记：已知的几种用它们自己的 logo（取自各自的应用和官网）和主色；其他按标识取两个字母和颜色 */
export interface AgentMark {
  short: string;
  color: string;
  /** logo 本身，透明底（头像位里直接画它，不套圆底，default/main#357） */
  icon?: string;
  /** 单色 logo：用遮罩画，颜色跟主题走（--agent-ink），深浅主题都看得清 */
  mono?: boolean;
  /** logo 在头像位里占的比例（默认 1）：按各自的留白和分量调，几个放在一起看上去一样大 */
  scale?: number;
  /** 签名动作（lib/agent-motion.ts）：hover 时做一次，出现、换人时用进场版，在线干活时隔一会儿做一次 */
  motion?: AgentMotion;
}

/** 认识的 agent 怎么画：两个字母、logo、动作。主色不在这里：用内置 agent 的说明里的（agentMeta.ts） */
const MARKS: Record<string, Omit<AgentMark, 'color'>> = {
  // Claude Code 的像素标志 Clawd（取自 Claude Code VS Code 扩展的 resources/clawd.svg，裁掉透明边后画成 64×64），不是 Claude 桌面应用的图标。
  // 动作：像素小人蹦一下
  claude: { short: 'CC', icon: claudeIcon, scale: 1.04, motion: 'hop' },
  // DeepSeek Harness 应用图标里的鲸鱼：原图是白底圆角方块，抠成透明底的单色图案（256×189）。动作：摆尾往前游
  dsh: { short: 'DS', icon: dshIcon, mono: true, scale: 1.08, motion: 'swim' },
  // Codex 的云形终端标志（取自 lobe-icons 的 static-svg/icons/codex.svg，和 Codex 官方应用里的一致）：单色路径，用它的主色填满。
  // 动作：云飘起来晃一晃
  codex: { short: 'CX', icon: codexIcon, scale: 0.94, motion: 'float' },
};

/** 已知的 agent 标识（`MARKS` 的键）：识别 agent 名字用 */
export const AGENT_IDS: readonly string[] = Object.keys(MARKS);

export function agentMark(id: string): AgentMark {
  const m = MARKS[id];
  const color = metaColor(id) ?? agentColor(id);
  return m ? { ...m, color } : { short: id.slice(0, 2).toUpperCase(), color };
}

/**
 * 把 agent 名字解析成 agent 标识：名字的格式是 `<标识>-<机器名>/<模型名>`（机器名可能带 `-2` 这类序号，`/` 之前也可能只有标识本身），
 * 服务端不传标识时靠它认出是哪个 agent、画它自己的图标。认不出返回 null（调用方退回字母头像）。
 *
 * 只看第一个 `/` 之前的部分（模型名不影响）：第一段是 `<标识>-<机器名>`，机器名里允许 `.`、`-`，
 * 标识在第一个 `-` 之前；`codex/codex` 这样没有机器名的就是标识本身。拿不准时按已知标识表反过来匹配：
 * 这一部分以某个已知标识开头、紧跟 `-` 或整体就是它，就认作这个标识（`claude-mac-2` → `claude`）。
 */
export function agentIdOf(name: string | null | undefined): string | null {
  const head = String(name ?? '').trim().split('/')[0].trim().toLowerCase();
  if (!head) return null;
  // 第一段就是标识或 `<标识>-<机器名>`：已知标识里最长的先试（以后有名字互相是前缀的标识也不认错）
  for (const id of [...AGENT_IDS].sort((a, b) => b.length - a.length))
    if (head === id || head.startsWith(`${id}-`)) return id;
  return null;
}

/** 服务端带的 agent 标识优先；旧服务端、旧数据没有时按名字的旧格式解析 */
export function agentIdFor(name: string | null | undefined, agent?: string | null): string | null {
  const explicit = String(agent ?? '').trim().toLowerCase();
  return explicit || agentIdOf(name);
}

/** 按显式标识（没有时按名字的旧格式）取 agent 标记：认得出就用它的图标，认不出退回按名字算的字母头像 */
export function agentMarkOf(name: string, agent?: string | null): AgentMark {
  const id = agentIdFor(name, agent);
  return id ? agentMark(id) : { short: agentGlyph(name), color: agentColor(name) };
}

export const RESULT: Record<DispatchResult, { label: string; color: string }> = {
  review: { label: '已交审', color: 'var(--c-done)' },
  stuck: { label: '做不下去', color: 'var(--warn)' },
  crashed: { label: '异常退出', color: 'var(--danger)' },
  stopped: { label: '已停止', color: 'var(--text-3)' },
  timeout: { label: '超时', color: 'var(--danger)' },
  canceled: { label: '已取消', color: 'var(--text-3)' },
  lost: { label: '机器掉线', color: 'var(--danger)' },
  unclaimed: { label: '没领到', color: 'var(--text-3)' },
  split: { label: '已拆解', color: 'var(--c-done)' },
  // agent 判过：这一条本身够小、已经能直接做，没建卡（default/main#306）
  fine: { label: '不用拆', color: 'var(--text-3)' },
  // 旧版服务端记的结果，照样显示
  nosplit: { label: '没拆出卡', color: 'var(--warn)' },
  // 订阅账号的额度用完（#668）：不算异常退出，卡片回到待办
  quota: { label: '额度用完', color: 'var(--warn)' },
  // 加入协作的会话正常参与完退出（default/main#803）
  joined: { label: '协作结束', color: 'var(--c-done)' },
};

/** 拆解「未整理」里的条目的派发（不领取、不移动它，PRD §9.1） */
export const isSplit = (d: Pick<Dispatch, 'kind'>) => d.kind === 'split';

/** 加入一张卡的协作（default/main#803）：不领取、不移动卡片，和普通派发互不影响，但一样占机器的一个会话位 */
export const isJoin = (d: Pick<Dispatch, 'kind'>) => d.kind === 'join';

/** 派发是哪一种，界面上的叫法 */
export const kindWord = (d: Pick<Dispatch, 'kind'>) => (isJoin(d) ? '协作' : isSplit(d) ? '拆解' : '派发');

/** 动态是不是加入协作的：它和普通派发记的是同一种动态（op 是 dispatch），按服务端写的开头认，返回短叫法；不是时为空 */
export function joinEvent(ev: { op: string; text: string }): string | null {
  if (ev.op !== 'dispatch') return null;
  if (/^邀请.*加入协作/.test(ev.text)) return '邀请协作';
  if (ev.text.startsWith('取消了协作邀请')) return '取消协作邀请';
  // 「协作邀请：」是派给任意机器的邀请分到（或收回自）一台机器
  return /^(协作开始|协作结束|停止协作|协作邀请)/.exec(ev.text)?.[1] ?? null;
}

/** 这台机器接不了协作邀请的原因；能接时为空 */
export const joinBlock = (h: Pick<HostInfo, 'join'>): string => (h.join ? '' : 'board 版本太旧，不会接协作邀请：升级这台机器的 board 后再选');

/** 邀请没成功时提示的标题：错误码的通用标题（「卡片不在可领取状态」「机器上没有这种 agent」）说的是派发，对不上；原因在正文里 */
export const JOIN_FAILED = '没有邀请成功';

/** 这个状态里的卡能不能邀请别的会话协作：「未整理」和终点状态里的不能；有没有人持有、有没有派发都行 */
export const canJoin = (statuses: Status[], column: string) => {
  const s = statuses.find(x => x.key === column);
  return column !== 'inbox' && !!s && !s.final;
};

/** 表里查不到时用的样子：服务端先上线、界面还是旧版时，可能发来这里还不认识的结果
    （和 board-core 的 result_words 一样，查不到按「已结束」画，不整页崩） */
const UNKNOWN: { label: string; color: string } = { label: '已结束', color: 'var(--text-3)' };

/** 结果的样子（名称、颜色）：查不到时兜底，绝不返回 undefined */
export const resultOf = (d: Dispatch): { label: string; color: string } => (d.result ? RESULT[d.result] ?? UNKNOWN : UNKNOWN);

export const SOURCE: Record<Dispatch['source'], string> = { manual: '手动', cron: '定时', schedule: '定时建卡' };

/** 派发的来源；查不到时同 resultOf 兜底（只画文字） */
export const sourceOf = (d: Pick<Dispatch, 'source'>): string => SOURCE[d.source] ?? '派发';

export type HostState = 'full' | 'busy' | 'idle' | 'paused' | 'off';

/** 状态胶囊：满载 / 在跑 / 空闲 / 暂停接单 / 离线 */
export function hostState(h: HostInfo, running: number): { key: HostState; label: string; color: string } {
  if (!h.online) return { key: 'off', label: '离线', color: 'var(--text-3)' };
  if (h.paused) return { key: 'paused', label: '暂停接单', color: 'var(--warn)' };
  if (running >= h.max) return { key: 'full', label: '满载', color: 'var(--c-doing)' };
  if (running > 0) return { key: 'busy', label: '在跑', color: 'var(--c-done)' };
  return { key: 'idle', label: '空闲', color: 'var(--c-review)' };
}

export type OsKind = 'mac' | 'win' | 'linux';
export const osKind = (os: string): OsKind => (/mac|darwin|os x/i.test(os) ? 'mac' : /windows/i.test(os) ? 'win' : 'linux');

/** 一块白板的设置（工作区里找） */
export const boardOf = (ws: Workspace | null, path: string): BoardInfo | undefined =>
  ws?.projects.flatMap(p => p.boards).find(b => b.path === path);

/** 机器上报的目录状态是不是新的：board host 每 5 分钟重新检查一次目录，两次检查之间沿用上次的结果。这次上线（重连、
    重启）之前检查的不算数，不拿掉线之前的旧结果说事；没报检查时间（旧版 board host）、服务端没给上线时间（旧版服务端）时照旧算 */
export const dirFresh = (h: HostInfo, d: HostDir) => d.checkedAt == null || !h.onlineAt || d.checkedAt >= h.onlineAt;

/** 一块白板在一台机器上的目录：所在项目的 `<工作空间>/<项目>`（`--dir` 单独指定的用指定的路径，机器报过就用它报的） */
export function hostDirFor(h: HostInfo, path: string): HostDir | undefined {
  const known = h.dirs.find(x => x.board === path);
  if (known) return known;
  const project = path.split('/')[0];
  const o = h.workspace?.overrides?.find(x => x.board === path) ?? h.workspace?.overrides?.find(x => x.board === project);
  if (o) return { board: path, path: o.path, fixed: true };
  const ws = h.workspace?.path?.trim();
  if (!ws) return undefined;
  return { board: path, path: workspacePath(ws, path, h.os), fixed: false };
}

/** 工作空间里一块白板的目录：它所在项目的 `<工作空间>/<项目>`（一个项目一个仓库，项目下的白板共用）；
    分隔符跟着机器系统走，工作空间末尾的分隔符去掉 */
export function workspacePath(workspace: string, board: string, os: string): string {
  const base = workspace.trim().replace(/[\\/]+$/, '');
  const sep = osKind(os) === 'win' ? '\\' : '/';
  return base + sep + board.trim().split('/')[0];
}

/** 这台机器接不了这块白板的卡时的原因。服务端算好放在工作区数据里（fit.rs：没有工作空间、目录不对），
    界面只照着禁用、显示，不自己再判断一遍；旧版服务端没有这一项时一律当能接，由派发时服务端拒绝 */
export const blockOf = (ws: Workspace | null, host: string, path: string): HostBlock | undefined =>
  ws?.blocks?.find(b => b.host === host && b.board === path);

/** 能派给这个 agent：找到了命令，也没有因为连续异常退出暂停接单 */
export const agentUsable = (a: HostAgent) => a.found && !a.tripped;

/** 额度窗口的叫法（Agent SDK 的 rateLimitType） */
const QUOTA_WINDOWS: Record<string, string> = {
  five_hour: '5 小时',
  seven_day: '7 天',
  seven_day_opus: '7 天 · Opus',
  seven_day_sonnet: '7 天 · Sonnet',
  seven_day_overage_included: '7 天（含超额）',
  overage: '超额用量',
};

/** 时间点：今天的写「15:00」，别的日子写「11-26 15:00」 */
export function whenWords(t: number, now: number) {
  const d = new Date(t);
  const same = d.toDateString() === new Date(now).toDateString();
  return same ? hhmm(t) : `${String(d.getMonth() + 1).padStart(2, '0')}-${String(d.getDate()).padStart(2, '0')} ${hhmm(t)}`;
}

/** 身份的种类怎么说（#667） */
const AUTH_KINDS: Record<string, string> = { account: '订阅', api_key: 'API key', gateway: '网关', external: '云服务商', none: '没登录', unknown: '不知道' };

/** agent 自己用的身份，一句话（#667）：「Claude Max · 订阅 · 邮箱」（#669）「Anthropic API key（ANTHROPIC_API_KEY）」「Custom model gateway（my_codex）· 网关」「没登录」 */
export function authWords(a: AgentAuth): string {
  const kind = AUTH_KINDS[a.kind] ?? a.kind;
  if (a.kind === 'none') return '没登录';
  if (a.kind === 'unknown') return a.label ? `不知道（${a.label}）` : '不知道';
  const name = `${a.label || kind}${a.detail ? `（${a.detail}）` : ''}`;
  // 名字里已经有种类（「Anthropic API key」）就不再重复
  const words = name.toLowerCase().includes(kind.toLowerCase()) ? name : `${name} · ${kind}`;
  const email = a.email?.trim();
  return email ? `${words} · ${email}` : words;
}

/** 最近一次看到的额度，一句话（#668）：「5 小时窗口用了 91% · 15:00 重置」「额度用完 · 15:00 恢复」；
 *  带着两个窗口时「5 小时用了 43% · 本周用了 58%」 */
export function quotaWords(q: AgentQuota, now: number): string {
  const reset = q.resetsAt ? whenWords(q.resetsAt, now) : null;
  if (q.exhausted || q.status === 'rejected') return `额度用完${reset ? ` · ${reset} 恢复` : ''}`;
  const wins = (q.windows ?? []).filter(w => w.used != null && (w.key === 'five_hour' || w.key === 'seven_day'));
  if (wins.length) return wins.map(w => `${w.key === 'five_hour' ? '5 小时' : '本周'}用了 ${w.used}%`).join(' · ');
  const win = q.window ? `${QUOTA_WINDOWS[q.window] ?? q.window}窗口` : '额度';
  const used = q.used != null ? `用了 ${q.used}%` : '还能用';
  return `${win}${used}${reset ? ` · ${reset} 重置` : ''}`;
}

/** 没找到时的那几个字：装了 agent、启动环境里缺 ACP 入口要的命令时是「缺 Node.js（npx）」（#458），否则「没找到」 */
export const missWord = (a: { missing?: string | null }) => (a.missing ? `缺 ${a.missing}` : '没找到');

/** agent 用不了的原因（派发对话框里的提示）；能用时为空 */
export function agentWhy(h: HostInfo, a: HostAgent): string {
  if (!a.found && a.missing) return `${a.env ? `在${envName(h, a.env)}里` : ''}缺 ${a.missing}：装上后在机器详情「设置」里点「重新检查」`;
  if (!a.found) return a.env ? `在${envName(h, a.env)}里没找到命令` : '这台机器上没找到命令';
  if (a.tripped) return '连续 3 次异常退出，已经暂停接单：修好后在机器详情里点「恢复」';
  return '';
}

/** 配了工作空间的每台机器，带它在这块白板上的目录，和接不了时的原因（`block`） */
export function boardHosts(ws: Workspace | null, path: string) {
  return hostsOf(ws).flatMap(h => {
    const d = hostDirFor(h, path);
    return d ? [{ h, d, block: blockOf(ws, h.name, path) }] : [];
  });
}

/** 随机派发、任意机器能挑的机器：接得了这块白板，并且有能用的 agent */
export const boardTakers = (ws: Workspace | null, path: string): HostInfo[] =>
  hostsOf(ws).filter(h => !!hostDirFor(h, path) && !blockOf(ws, h.name, path) && h.agents.some(agentUsable));

/** 启动环境的名称：机器上报的列表里找，找不到时用标识 */
export function envName(h: HostInfo | undefined, id: string | null | undefined): string | null {
  if (!id) return null;
  return h?.envs?.find(e => e.id === id)?.name ?? id;
}

/** 开会话时排进去、等这个会话的 board next 开始的派发：不占空位，不在「排队」里列 */
export const inSession = (d: Dispatch) => d.state === 'queued' && d.session != null && d.session !== d.id;

/** 排队的原因；会话里排着的写「会话第 N/M 张」 */
export function queueReason(h: HostInfo | undefined, d?: Dispatch, block?: HostBlock): string {
  if (d && inSession(d)) return `会话第 ${d.seq ?? '?'}/${d.total ?? '?'} 张`;
  if (d?.any && !d.host) return '等一台能接的机器';
  // 排上之后这台机器接不了这块白板了（目录坏了、拉不到最新代码）：写明原因，人可以改派
  if (block) return `这台机器现在接不了：${block.why}`;
  if (!h) return '机器已移除';
  if (!h.online) return '等机器上线';
  if (h.paused) return '暂停接单';
  return '等空位';
}

/** 派发在哪台机器：「任意机器」的派发还没挑到机器时写「任意机器」 */
export const hostWords = (d: Pick<Dispatch, 'host'>) => d.host || '任意机器';

/* ------------------------------ 接单：自动领 / 只做派给它的 / 暂停 ------------------------------ */

/** 接单三态：自动领 = 不暂停 + 自动接单；只做派给它的 = 不暂停 + 不自动接单；暂停（在跑的做完就是「已排空」） */
export type Accept = 'auto' | 'manual' | 'paused';
export const acceptOf = (h: Pick<HostInfo, 'paused' | 'auto'>): Accept => (h.paused ? 'paused' : h.auto ? 'auto' : 'manual');
export const ACCEPT_WORDS: [Accept, string][] = [
  ['auto', '自动领'],
  ['manual', '只做派给它的'],
  ['paused', '暂停'],
];
/** 改成某一态要存的：暂停只改暂停（自动接单留着，恢复后照旧） */
export const acceptPatch = (v: Accept): { paused: boolean; auto?: boolean } => (v === 'paused' ? { paused: true } : { paused: false, auto: v === 'auto' });

/** 接单的一行摘要：时段、自动领 / 只做派给它的 / 暂停、最多几个会话、一个会话几张 */
export function acceptSummary(h: HostInfo, running: number): string {
  const v = acceptOf(h);
  if (v === 'paused') return running ? `暂停：不启动新的派发，还有 ${running} 个在跑，跑完就是「已排空」` : '暂停：已排空，可以关机或维护';
  const cap = `最多 ${h.max} 个会话 · 一个会话 ${h.perSession ?? 4} 张`;
  if (v === 'manual') return `只做派给它的卡 · ${cap}`;
  return `${winWords(h.windows ?? ALL_DAY)}（服务器时间）自动领${(h.rules?.length ?? 0) === 0 ? '（还没有领取规则，不会自动领）' : ''} · ${cap}`;
}

/** 分钟数写成人看的话：3 小时、1 小时 30 分、20 分钟、不限 */
export function minsWords(n: number): string {
  if (n <= 0) return '不限';
  const h = Math.floor(n / 60);
  const m = n % 60;
  if (h > 0 && m > 0) return `${h} 小时 ${m} 分`;
  return h > 0 ? `${h} 小时` : `${n} 分钟`;
}

/** 自动接单的摘要（「自动接单 · 22:00–08:00」）；没开时为空，不显示占位 */
export const autoSummary = (h: HostInfo) => (h.auto ? `自动接单 · ${winWords(h.windows ?? ALL_DAY)}` : '');

const NO_HOSTS: HostInfo[] = [];
const NO_DISPATCHES: Dispatch[] = [];
export const hostsOf = (ws: Workspace | null) => ws?.hosts ?? NO_HOSTS;
export const dispatchesOf = (ws: Workspace | null) => ws?.dispatches ?? NO_DISPATCHES;

/** 一张卡片排队或正在跑的派发（普通派发、拆解）。加入协作的不算：它不让卡片变成排队、在跑，也不挡住派发，用 cardJoins 取 */
export const cardDispatch = (ws: Workspace | null, board: string, card: number) =>
  dispatchesOf(ws).find(d => d.board === board && d.card === card && !isJoin(d));

/** 一张卡片排队、在跑的协作邀请，先邀请的在前 */
export const cardJoins = (ws: Workspace | null, board: string, card: number) =>
  dispatchesOf(ws)
    .filter(d => d.board === board && d.card === card && isJoin(d))
    .sort((a, b) => a.id - b.id);

/** 一块白板上有普通派发（排队、在跑）的卡片：不能再派、不会被自动领取 */
export const dispatchedCards = (ws: Workspace | null, board: string) => new Set(dispatchesOf(ws).filter(d => d.board === board && !isJoin(d)).map(d => d.card));

/** 一台机器在跑、排队的派发，加入协作的也算（在跑按机器名，排队按机器 ID）；排队不含会话里排着的（它们挂在会话正在跑的那一行下面） */
export function hostLoad(ws: Workspace | null, h: HostInfo) {
  const all = dispatchesOf(ws);
  return {
    running: all.filter(d => d.state === 'running' && d.host === h.name),
    queued: all.filter(d => d.state === 'queued' && d.hostId === h.id && !inSession(d)),
  };
}

/** 一个会话还排着的派发，按排好的顺序 */
export const sessionQueue = (ws: Workspace | null, session: number | undefined) =>
  session == null ? NO_DISPATCHES : dispatchesOf(ws).filter(d => inSession(d) && d.session === session);

/** 会话里排着的派发，它的会话正在跑的那一张（名字、卡片）；会话没在跑时为空 */
export const sessionRunning = (ws: Workspace | null, d: Dispatch) =>
  dispatchesOf(ws).find(x => x.state === 'running' && x.session === d.session);

/** 会话弹窗最多先画几张（排得再多也只占这么多行骨架） */
const SLOTS_MAX = 20;

/** 会话弹窗取回来之前已经知道的派发：打开它的那一行带来的（known），加上推送里这个会话在跑、排着的（live，较新，盖掉前者）。
 *  按会话里的先后排成第 1…N 张，N 取 seq、total 里最大的：知道的放在自己的位置，不知道的是 null（那一行、那一段画骨架）。
 *  一张都不知道时为空（画通用骨架）；旧版服务端没有 seq 时只按先后列出知道的 */
export function sessionSlots(id: number, known: readonly Dispatch[] | undefined, live: readonly Dispatch[]): (Dispatch | null)[] {
  const byId = new Map<number, Dispatch>();
  for (const d of [...(known ?? []), ...live]) if ((d.session || d.id) === id) byId.set(d.id, d);
  const list = [...byId.values()].sort((a, b) => (a.seq ?? 0) - (b.seq ?? 0) || a.id - b.id);
  if (!list.length || list.some(d => d.seq == null || d.seq < 1)) return list;
  const n = Math.min(SLOTS_MAX, Math.max(list.length, ...list.map(d => Math.max(d.seq ?? 1, d.total ?? 1))));
  const slots: (Dispatch | null)[] = Array.from({ length: n }, () => null);
  for (const d of list) if (d.seq! <= n && !slots[d.seq! - 1]) slots[d.seq! - 1] = d;
  return slots;
}

/** 「最近」里同一个会话（同一个 agent 进程）的派发合成一组：按最近一张结束的时间排，组里新的在前 */
export function sessionGroups(list: Dispatch[]) {
  const groups: { session: number; t: number; list: Dispatch[] }[] = [];
  for (const d of list) {
    const key = d.session || d.id;
    const g = groups.find(x => x.session === key);
    if (g) g.list.push(d);
    else groups.push({ session: key, t: d.endedAt ?? d.createdAt, list: [d] });
  }
  return groups;
}

/** 多久之前：3 秒前 / 5 分钟前 / 2 小时前 / 3 天前 */
export function since(t: number, now: number) {
  const s = Math.max(0, Math.round((now - t) / 1000));
  if (s < 60) return `${s} 秒前`;
  if (s < 3600) return `${Math.round(s / 60)} 分钟前`;
  if (s < 86400) return `${Math.round(s / 3600)} 小时前`;
  return `${Math.round(s / 86400)} 天前`;
}

/** agent 在实际用的启动环境里看不到 board-skills 时的提醒（和 board host 终端里那行一致）；看得到、没找到命令、旧版 board host 返回 null */
export function skillMiss(h: HostInfo, a: HostAgent): string | null {
  if (!a.found || !a.no_skill) return null;
  const env = envName(h, a.env);
  return `${a.name}${env ? ` 在${env}里` : ''}看不到 board-skills：派给它的卡片会做不成，先装到 ${a.no_skill}（见 docs/agents.md）`;
}

/** 看不到 board-skills 的 agent 分两组：桌面端能一键装的（在本机、不在 WSL 里、是认识的 agent），和只能手动装的 */
export function skillGaps(h: HostInfo) {
  const missing = h.agents.filter(a => skillMiss(h, a));
  const auto = missing.filter(a => skillHome(a.id) && !a.env?.startsWith('wsl:'));
  const dirs = [...new Set(auto.map(a => skillHome(a.id)!))];
  const manual = missing.filter(a => !auto.includes(a));
  return { missing, auto, manual, dirs, places: places(missing), manualPlaces: places(manual) };
}

/** 该装到哪里，每个 agent 取第一个位置（「~/.claude/skills/board-skills 或 仓库的 …」→ 前半句），去重 */
const places = (as: HostAgent[]) => [...new Set(as.map(a => (a.no_skill ?? '').split(' 或 ')[0]).filter(Boolean))];

/** 本机桌面端跑的 board host 就是这台机器：配置里的机器名（空就是默认的主机名）和机器名一致，并且正在跑 */
export const isLocalHost = (h: HostInfo, local: { running: boolean; name: string; defaultName: string } | null) =>
  !!local?.running && (local.name.trim() || local.defaultName) === h.name;

/* ------------------------------ 添加机器：一行安装命令 ------------------------------ */

/** 机器名的规则（和 board-core 的 check_host_name 一样）：不对时返回原因 */
export function hostNameError(name: string): string | null {
  if (!name) return '填一个机器名';
  if (name.length > 24 || !/^[a-z0-9][a-z0-9.-]*$/.test(name)) return '机器名只能用小写字母、数字、. 和 -，以字母或数字开头，最长 24 个字符';
  return null;
}

const shQuote = (s: string) => (/^[A-Za-z0-9_./:=@%+~-]+$/.test(s) ? s : `'${s.replace(/'/g, `'\\''`)}'`);
const psQuote = (s: string) => `'${s.replace(/'/g, "''")}'`;

/**
 * 「添加机器」给命令行机器的那一行（PRD §10.12）：下载服务端的安装脚本 → 安装 board → board login → board host --install。
 * 一台机器只填一个工作空间（每个项目的目录是 `<工作空间>/<项目>`）。
 * macOS / Linux 是 curl | sh，Windows 是一行 PowerShell；值里有空格、引号时加引号
 */
export function installCommand(o: { origin: string; token: string; name: string; workspace: string; os: 'unix' | 'windows' }): string {
  const ws = o.workspace.trim();
  if (o.os === 'windows') {
    const w = ws ? ` -Workspace ${psQuote(ws)}` : '';
    return `& ([scriptblock]::Create((irm ${psQuote(`${o.origin}/install.ps1`)}))) -Token ${psQuote(o.token)} -Name ${psQuote(o.name)}${w} -Service`;
  }
  const w = ws ? ` --workspace ${shQuote(ws)}` : '';
  return `curl -fsSL ${shQuote(`${o.origin}/install.sh`)} | sh -s -- --token ${shQuote(o.token)} --name ${shQuote(o.name)}${w} --service`;
}

/* ------------------------------ 自检（PRD §10.12「自检」） ------------------------------ */

/** 自检请求多久没做完算作废（和服务端 SELFTEST_STALE_MS 一致）：之后可以重新自检 */
export const SELFTEST_STALE_MS = 15 * 60 * 1000;

/** 还没过期的自检请求（正在做或等着做） */
export const selftestLive = (h: HostInfo, now: number): SelfTestAsk[] => (h.selftest?.asks ?? []).filter(a => now - a.at < SELFTEST_STALE_MS);

/** 自检现在的状态：正在做（整台机器，或同时在查的几个 agent）、等机器上线、过期没做完；没有请求时为 null。
 *  agents：在查的 agent 标识，整台机器时为空 */
export function selftestState(h: HostInfo, now: number): { tone: 'busy' | 'warn'; text: string; agents: string[] } | null {
  const asks = h.selftest?.asks ?? [];
  if (asks.length === 0) return null;
  const name = (id: string) => h.agents.find(x => x.id === id)?.name ?? id;
  const live = selftestLive(h, now);
  if (live.length === 0) {
    const a = asks[asks.length - 1];
    const what = a.agent ? `自检 ${name(a.agent)}` : a.git ? '重新拉取' : '自检';
    return { tone: 'warn', text: `${what}没做完（${since(a.at, now)}请求的）：可以重新自检`, agents: a.agent ? [a.agent] : [] };
  }
  const agents = live.flatMap(a => (a.agent ? [a.agent] : []));
  const whole = live.some(a => !a.agent);
  const git = live.some(a => a.git);
  const what = git ? '重新拉取' : whole ? '自检' : `自检 ${agents.map(name).join('、')}`;
  if (!h.online) return { tone: 'warn', text: `等机器上线后${what}`, agents: whole ? [] : agents };
  if (git) return { tone: 'busy', text: '正在重新拉取：检查每块白板能不能推送', agents: [] };
  const how = whole ? '问每个 agent 一句、检查每个供应商和每块白板' : agents.length > 1 ? '各问一句' : '问它一句';
  return { tone: 'busy', text: `正在${what}：${how}，最长 3 分钟`, agents: whole ? [] : agents };
}

/** 正在做自检（没过期）。不给 agent：有任何请求（这时不能整台自检）；给了：整台机器或这个 agent 正在查（这时不能再单查它，别的 agent 照样能查） */
export const selftestBusy = (h: HostInfo, now: number, agent?: string) =>
  selftestLive(h, now).some(a => agent === undefined || !a.agent || a.agent === agent);

/** 整台机器的自检正在做（没过期） */
export const selftestWhole = (h: HostInfo, now: number) => selftestLive(h, now).some(a => !a.agent);

/** 一张卡怎么派发（和服务端 `dispatch_card_check`、`reserve` 一致，#498） */
export interface DispatchRoute {
  /** 在「未整理」里：派给 agent 拆解，不领取、不移动 */
  split: boolean;
  /** 人从可领取状态以外（待审核、错误节点、终点……）派发：卡片现在的状态；排队时取消派发回到这里 */
  from: Status | null;
  /** 排队时进的锁定状态（拆解时为空） */
  into: Status | null;
}

/**
 * 界面上（人）能不能派发这张卡、怎么派：「未整理」里是拆解；可领取状态照常进它连到的锁定状态；
 * 别的状态一步进首个连到锁定状态的可领取状态领取时会进的那个，中间不在可领取状态里停留（停一下就可能被自动领取领走）。
 * 锁定状态里、被持有的卡片不能派，返回 null
 */
export function dispatchRoute(statuses: Status[], column: string, holder?: string | null): DispatchRoute | null {
  if (column === 'inbox') return { split: true, from: null, into: null };
  const get = (k: string) => statuses.find(s => s.key === k);
  const target = (k: string) => statuses.find(s => s.lock && !!get(k)?.to.includes(s.key)) ?? null;
  const cur = get(column);
  if (!cur || cur.lock || holder) return null;
  if (cur.claim) {
    const into = target(column);
    return into ? { split: false, from: null, into } : null;
  }
  for (const s of statuses) {
    const into = s.claim ? target(s.key) : null;
    if (into) return { split: false, from: cur, into };
  }
  return null;
}
