/* 「可视化」的数据整理（default/main#775）：派发、团队、工具调用 → 像素引擎认的样子 */
import { describe, expect, it } from 'vitest';
import type { Dispatch, HostInfo, RunActivity, Team, TeamMember, TeamTask, Workspace } from '../../lib/types';
import { characterOf, doingText, endedRuns, endEvent, memberState, officeState, sayOf, shortModel, teamEvents, usedSeats, workOf } from './feed';

const host = (id: number, name: string, max: number, x: Partial<HostInfo> = {}) => ({ id, name, max, online: true, agents: [], ...x }) as unknown as HostInfo;
const run = (id: number, x: Partial<Dispatch> = {}) =>
  ({ id, board: 'p/main', card: id * 10, title: `卡 ${id}`, hostId: 1, host: 'a', agent: 'claude', agentLabel: 'Claude Code', state: 'running', result: null, createdAt: 1000, startedAt: 2000, session: id, ...x }) as unknown as Dispatch;
const ws = (hosts: HostInfo[], dispatches: Dispatch[]) => ({ hosts, dispatches }) as unknown as Workspace;
const task = (id: number, state: TeamTask['state'], x: Partial<TeamTask> = {}): TeamTask => ({ id, version: 1, state, text: `任务 ${id}`, last: `任务 ${id}`, card: null, ...x });
const member = (id: number, t: TeamTask | null, x: Partial<TeamMember> = {}): TeamMember => ({ id, name: `m${id}`, hostId: 1, host: 'a', agent: 'codex', profileName: '写代码', model: '', effort: '', running: t?.state === 'running', task: t, ...x });
const team = (id: number, members: TeamMember[], messages: Team['messages'] = []): Team => ({ id, name: `队 ${id}`, harness: 'claude', host: 'a', project: null, members, messages });
const none = new Map<number, RunActivity>();
const state = (w: Workspace, teams: Team[] = [], activity = none) => officeState({ ws: w, path: 'p/main', activity, teams });

describe('长相和名字', () => {
  it('先看模型名是哪家的，和跑在哪个 agent 里无关', () => {
    expect(characterOf('deepseek-v4', 'claude')).toBe('deepseek');
    expect(characterOf('vendor/claude-opus-5', 'dsh')).toBe('claude');
    expect(characterOf('gpt-5.2-codex', 'claude')).toBe('gpt');
    expect(characterOf('o4-mini', 'claude')).toBe('gpt');
  });
  it('模型名看不出来（中转起的别名、没填）时按 agent，agent 也不认识才是「其他」', () => {
    expect(characterOf('group/x1', 'dsh')).toBe('deepseek');
    expect(characterOf('group/x1', 'codex')).toBe('gpt');
    expect(characterOf('', 'claude')).toBe('claude');
    expect(characterOf('foo-2', 'mycli')).toBe('other');
  });
  it('名牌去掉供应商前缀', () => {
    expect(shortModel('group/x-1')).toBe('x-1');
    expect(shortModel('opus-5')).toBe('opus-5');
  });
});

describe('在做什么', () => {
  it('工具分成读、改、跑', () => {
    expect([workOf('Read'), workOf('grep'), workOf('WebFetch'), workOf('apply_patch'), workOf('bash'), workOf('没见过的')]).toEqual(['read', 'read', 'read', 'edit', 'run', 'run']);
  });
  it('气泡：文件只写文件名（两种分隔符），命令原样，说不清的不冒泡', () => {
    expect(sayOf({ tool: 'Read', args: '/a/b/flow.rs' })).toBe('读 flow.rs');
    expect(sayOf({ tool: 'Edit', args: 'C:\\x\\Card.tsx' })).toBe('改 Card.tsx');
    expect(sayOf({ tool: 'Bash', args: 'cargo test' })).toBe('跑 cargo test');
    expect(sayOf({ tool: 'Read', args: '' })).toBe('');
    expect(sayOf({ tool: 'TodoWrite', args: 'x' })).toBe('');
  });
});

describe('派送', () => {
  it('在跑的坐到那台机器，排队的还没开始；别的白板的卡写全路径、标成 foreign', () => {
    const s = state(ws([host(1, 'a', 2), host(2, 'b', 3)], [run(1), run(2, { state: 'queued', hostId: 0, host: '', startedAt: null }), run(3, { board: 'q/dev', hostId: 2, host: 'b' })]));
    expect(s.workers.map(w => [w.key, w.state, w.host, w.job?.ref, w.foreign])).toEqual([
      ['s:1', 'working', 1, '#10', false],
      ['s:2', 'queued', null, '#20', false],
      ['s:3', 'working', 2, 'q/dev#30', true],
    ]);
    expect(s.hosts).toEqual([{ id: 1, name: 'a', seats: 2 }, { id: 2, name: 'b', seats: 3 }]);
  });
  it('同一个会话排着几张卡只是一个人，手上是正在跑的那张', () => {
    const s = state(ws([host(1, 'a', 2)], [run(5, { session: 4 }), run(6, { session: 4, state: 'queued' })]));
    expect(s.workers).toHaveLength(1);
    expect(s.workers[0]).toMatchObject({ key: 's:4', state: 'working', job: { card: 50 } });
  });
  it('会话的上一张刚结束、下一张还没开始：人还在工位上，不回门厅排队', () => {
    expect(state(ws([host(1, 'a', 2)], [run(6, { session: 4, state: 'queued' })])).workers[0]).toMatchObject({ key: 's:4', state: 'working', host: 1 });
  });
  it('姿势用最近一次工具调用；派发没带模型时用机器上报的', () => {
    const h = host(1, 'a', 2, { agents: [{ id: 'claude', model: 'opus-5' }] as unknown as HostInfo['agents'] });
    const s = state(ws([h], [run(1)]), [], new Map([[1, { dispatch: 1, session: 1, tool: 'Edit', args: 'x', at: 1 }]]));
    expect(s.workers[0]).toMatchObject({ work: 'edit', label: 'opus-5', character: 'claude' });
  });
  it('掉线的机器没人就不画；手上还有人的、被移除的留着房间', () => {
    const s = state(ws([host(1, 'a', 2, { online: false }), host(2, 'b', 2, { online: false })], [run(1), run(3, { hostId: 9, host: '旧机器' })]));
    expect(s.hosts).toEqual([{ id: 1, name: 'a', seats: 2 }, { id: 9, name: '旧机器', seats: 1 }]);
  });
  it('正在跑的比上限多（刚把上限调小）：工位按人数给', () => {
    expect(state(ws([host(1, 'a', 1)], [run(1), run(2)])).hosts[0].seats).toBe(2);
  });
});

describe('派送的一张卡结束', () => {
  it('只认上次在跑、这次不在的；排队时被取消的不算', () => {
    expect(endedRuns([run(1), run(2), run(3, { state: 'queued' })], [run(2)]).map(d => d.id)).toEqual([1]);
  });
  it('会话还有下一张时不下班', () => {
    expect(endEvent(run(4), 'review', [run(5, { session: 4, state: 'queued' })])).toEqual({ type: 'end', key: 's:4', outcome: 'review', last: false });
    expect(endEvent(run(4), 'timeout', [run(9)])).toEqual({ type: 'end', key: 's:4', outcome: 'crashed', last: true });
  });
});

describe('团队', () => {
  it('任务状态对应人的状态', () => {
    const s = (t: TeamTask | null) => memberState(member(1, t));
    expect([s(null), s(task(1, 'queued')), s(task(1, 'running')), s(task(1, 'waiting')), s(task(1, 'review')), s(task(1, 'done')), s(task(1, 'failed'))]).toEqual(['idle', 'queued', 'working', 'asking', 'review', 'idle', 'idle']);
  });
  it('上一轮还没退出就补充了要求：算在干活；提了问题的即使那一轮还在也算等主控', () => {
    expect(memberState(member(1, task(1, 'queued'), { running: true }))).toBe('working');
    expect(memberState(member(1, task(1, 'waiting'), { running: true }))).toBe('asking');
  });
  it('已移除的成员留下的消息不演', () => {
    const old = { id: 5, member: 99, task: 1, version: 1, kind: 'report', text: 'x', at: 1 };
    expect(teamEvents([team(1, [member(1, null)])], [team(1, [member(1, null)], [old])])).toEqual([]);
  });
  it('成员坐在自己的机器上，待命的也有工位；关联了卡片的带编号', () => {
    const t = team(1, [member(1, task(7, 'running', { card: 'p/main#12' })), member(2, null), member(3, null)]);
    const s = state(ws([host(1, 'a', 1)], [run(1)]), [t]);
    expect(s.hosts[0].seats).toBe(4);
    expect(s.workers.find(w => w.key === 'm:1')).toMatchObject({ kind: 'member', team: 1, character: 'gpt', job: { ref: '#12', card: 12 } });
    expect(s.workers.find(w => w.key === 'm:2')).toMatchObject({ job: null, state: 'idle' });
    expect(s.teams[0]).toMatchObject({ id: 1, character: 'claude', host: 'a' });
  });
  it('占位只算正在跑的：待命的成员坐着，但不占机器的会话位', () => {
    const t = team(1, [member(1, task(7, 'running')), member(2, null)]);
    expect(usedSeats(ws([], [run(1), run(5, { session: 1 }), run(2, { state: 'queued' })]), [t], 1)).toBe(2);
  });
  it('刚打开时没有前一次可比，不演', () => {
    expect(teamEvents(null, [team(1, [member(1, task(1, 'running'))])])).toEqual([]);
  });
  it('派活、补充要求、答复都是主控发的任务单，写最近一轮的正文', () => {
    const a = [team(1, [member(1, null)])];
    const b = [team(1, [member(1, task(1, 'queued'))])];
    const c = [team(1, [member(1, task(1, 'queued', { version: 2, last: '用简单的那种' }))])];
    expect(teamEvents(a, b)).toEqual([{ type: 'assign', key: 'm:1', text: '任务 1' }]);
    expect(teamEvents(b, c)).toEqual([{ type: 'assign', key: 'm:1', text: '用简单的那种' }]);
    expect(teamEvents(c, c)).toEqual([]);
  });
  it('提问、报进度、交结果、失败来自新消息，同一条不重复演', () => {
    const msg = (id: number, kind: string) => ({ id, member: 1, task: 1, version: 1, kind, text: kind, at: 1 });
    const m = [member(1, task(1, 'running'))];
    const a = [team(1, m, [msg(1, 'message')])];
    const b = [team(1, m, [msg(1, 'message'), msg(2, 'question'), msg(3, 'report'), msg(4, 'failed')])];
    expect(teamEvents(a, b).map(e => e.type)).toEqual(['ask', 'report', 'fail']);
    expect(teamEvents(b, b)).toEqual([]);
  });
  it('待验收变成已验收：两个人高兴一下', () => {
    expect(teamEvents([team(1, [member(1, task(1, 'review'))])], [team(1, [member(1, task(1, 'done'))])])).toEqual([{ type: 'accept', key: 'm:1' }]);
  });
});

it('卡片上的状态文字', () => {
  expect(doingText({ kind: 'dispatch', state: 'working', work: 'edit' })).toBe('在改');
  expect(doingText({ kind: 'member', state: 'working', work: 'edit' })).toBe('在干活');
  expect(doingText({ kind: 'dispatch', state: 'queued', work: 'read' })).toBe('排队中');
});
