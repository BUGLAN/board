/* 「可视化」的取数（default/main#775）：什么时候取、取几次、演什么 */
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import type { AgentInfo, CardDetail, Dispatch, RunActivity, Team, Workspace } from '../../lib/types';
import type { OfficeEngine, OfficeEvent } from './model';
import { OfficeSync, type Snapshot } from './sync';

const run = (id: number, x: Partial<Dispatch> = {}) =>
  ({ id, board: 'p/main', card: id, title: 't', hostId: 1, host: 'a', agent: 'claude', agentLabel: 'C', state: 'running', result: null, createdAt: 1, startedAt: 2, session: id, ...x }) as unknown as Dispatch;
const ws = (...dispatches: Dispatch[]) => ({ hosts: [{ id: 1, name: 'a', max: 2, online: true, agents: [] }], projects: [{ boards: [{ path: 'p/main', statuses }] }], dispatches }) as unknown as Workspace;
const statuses = [
  { key: 'todo', name: '待办', claim: true, to: ['doing'] },
  { key: 'doing', name: '进行中', lock: true, to: ['review'] },
  { key: 'review', name: '待审核', to: [] },
];
const mine = (name: string, ...cards: number[]) => ({ name, agent: 'claude', checkedAt: 1, beatAt: 1, dispatched: false, cards: cards.map(id => ({ id, board: 'p/main', title: `卡 ${id}` })) }) as unknown as AgentInfo;
const on = (...agents: AgentInfo[]) => ({ ...ws(), agents }) as Workspace;

let calls: { events: OfficeEvent[]; instant: boolean; keys: string[]; seats: number[] }[];
let snaps: Snapshot[];
let teams: Team[];
let acts: RunActivity[];
let record: Dispatch[];
let place: CardDetail;
let hidden: boolean;
const src = { teams: vi.fn(async () => teams), activity: vi.fn(async () => acts), cardDispatches: vi.fn(async (_b: string, _c: number) => record), card: vi.fn(async (_b: string, _c: number) => place) };
const make = () => {
  const engine = { sync: (s, events, instant) => void calls.push({ events, instant: !!instant, keys: s.workers.map(w => w.key), seats: s.hosts.map(h => h.seats) }) } as Pick<OfficeEngine, 'sync'> as OfficeEngine;
  return new OfficeSync(engine, src, s => snaps.push(s));
};
const go = (ms: number) => vi.advanceTimersByTimeAsync(ms);

beforeEach(() => {
  vi.useFakeTimers({ now: 1_000_000 });
  calls = [];
  snaps = [];
  teams = [];
  acts = [];
  record = [];
  hidden = false;
  vi.spyOn(document, 'hidden', 'get').mockImplementation(() => hidden);
  Object.values(src).forEach(f => f.mockClear());
});
afterEach(() => {
  vi.useRealTimers();
  vi.restoreAllMocks();
});

describe('取数', () => {
  it('第一次直接摆到位，不演', async () => {
    const s = make();
    s.push(ws(run(1)), 'p/main');
    await go(0);
    expect(calls).toEqual([{ events: [], instant: true, keys: ['s:1'], seats: [2] }]);
  });
  it('没有在跑的派发时不取工具调用', async () => {
    make().push(ws(run(1, { state: 'queued' })), 'p/main');
    await go(0);
    expect(src.activity).not.toHaveBeenCalled();
  });
  it('连着几次推送合成一轮', async () => {
    const s = make();
    s.push(ws(), 'p/main');
    await go(0);
    s.push(ws(run(1)), 'p/main');
    s.push(ws(run(1), run(2)), 'p/main');
    await go(200);
    expect(calls).toHaveLength(2);
    expect(calls[1].keys).toEqual(['s:1', 's:2']);
  });
  it('过程事件很密时最多 1.5 秒取一次，只取工具调用；别的派发的事件不理', async () => {
    const s = make();
    s.push(ws(run(1)), 'p/main');
    await go(0);
    Object.values(src).forEach(f => f.mockClear());
    for (let i = 0; i < 20; i++) {
      s.ran([1]);
      await go(100);
    }
    await go(1500);
    expect(src.activity.mock.calls.length).toBeLessThanOrEqual(2);
    expect(src.teams).not.toHaveBeenCalled();
    src.activity.mockClear();
    s.ran([99]);
    await go(3000);
    expect(src.activity).not.toHaveBeenCalled();
  });
  it('取的过程中又变了：取完再来一轮，最后是最新的', async () => {
    const s = make();
    s.push(ws(run(1)), 'p/main');
    await go(0);
    let free = () => {};
    src.teams.mockImplementationOnce(() => new Promise(r => (free = () => r([]))));
    s.push(ws(run(1), run(2)), 'p/main');
    await go(200);
    s.push(ws(run(3)), 'p/main');
    await go(200);
    free();
    await go(0);
    expect(calls.at(-1)!.keys).toEqual(['s:3']);
  });
  it('页面看不见时不取；切回来直接摆成现在的样子', async () => {
    const s = make();
    s.push(ws(run(1)), 'p/main');
    await go(0);
    hidden = true;
    s.push(ws(), 'p/main');
    await go(5000);
    expect(calls).toHaveLength(1);
    hidden = false;
    s.resume();
    await go(0);
    expect(calls.at(-1)).toMatchObject({ instant: true, events: [], keys: [] });
    expect(src.cardDispatches).not.toHaveBeenCalled();
  });
  it('换了白板直接摆到位', async () => {
    const s = make();
    s.push(ws(run(1)), 'p/main');
    await go(0);
    s.push(ws(run(1)), 'p/dev');
    await go(0);
    expect(calls.at(-1)!.instant).toBe(true);
  });
  it('停了以后不再交给引擎', async () => {
    const s = make();
    s.push(ws(run(1)), 'p/main');
    s.stop();
    await go(1000);
    expect(calls).toHaveLength(0);
  });
});

describe('演什么', () => {
  it('派发结束：按卡片查这一次的结果', async () => {
    const s = make();
    s.push(ws(run(1), run(2)), 'p/main');
    await go(0);
    record = [run(1, { state: 'done', result: 'stuck' })];
    s.push(ws(run(2)), 'p/main');
    await go(200);
    expect(src.cardDispatches).toHaveBeenCalledExactlyOnceWith('p/main', 1);
    expect(calls.at(-1)!.events).toEqual([{ type: 'end', key: 's:1', outcome: 'stuck', last: true }]);
  });
  it('卡片被删了、查不到结果：不演，人直接走', async () => {
    const s = make();
    s.push(ws(run(1)), 'p/main');
    await go(0);
    src.cardDispatches.mockRejectedValueOnce(new Error('卡片不存在'));
    s.push(ws(), 'p/main');
    await go(200);
    expect(calls.at(-1)).toMatchObject({ events: [], keys: [] });
  });
  it('工具调用里有工作区还没有的会话：不替画面里没有的人说话', async () => {
    const s = make();
    s.push(ws(run(1)), 'p/main');
    await go(0);
    acts = [{ dispatch: 7, session: 7, tool: 'Read', args: 'x.rs', at: 9 }];
    s.ran([1]);
    await go(1600);
    expect(calls.at(-1)).toMatchObject({ events: [], keys: ['s:1'] });
  });
  it('有新的工具调用时冒一句，同一个人 5 秒内不连着说', async () => {
    const s = make();
    const act = (at: number, args: string): RunActivity => ({ dispatch: 1, session: 1, tool: 'Read', args, at });
    acts = [act(1, 'a.rs')];
    s.push(ws(run(1)), 'p/main');
    await go(0);
    const said = () => calls.flatMap(c => c.events).map(e => ('text' in e ? e.text : ''));
    acts = [act(2, 'b.rs')];
    s.ran([1]);
    await go(1600);
    acts = [act(3, 'c.rs')];
    s.ran([1]);
    await go(1600);
    expect(said()).toEqual(['读 b.rs']);
    await go(5000);
    acts = [act(4, 'd.rs')];
    s.ran([1]);
    await go(1600);
    expect(said()).toEqual(['读 b.rs', '读 d.rs']);
  });
});

describe('自己开的会话', () => {
  it('交审：取这张卡看去了哪一列；会话还在就不下班，接着做下一张', async () => {
    const s = make();
    s.push(on(mine('me/a', 1)), 'p/main');
    await go(0);
    place = { id: 1, column: 'review', holder: null, activity: [{ action: 'move' }] } as unknown as CardDetail;
    s.push(on(mine('me/a')), 'p/main');
    await go(200);
    expect(src.card).toHaveBeenCalledExactlyOnceWith('p/main', 1);
    expect(calls.at(-1)).toMatchObject({ events: [{ type: 'end', key: 'a:me/a', outcome: 'review', last: false }], keys: ['a:me/a'] });
    s.push(on(mine('me/a', 2)), 'p/main');
    await go(200);
    expect(calls.at(-1)!.events).toEqual([]);
  });
  it('会话断了：异常退出；人走了工位先留着，重新打开才收', async () => {
    const s = make();
    s.push(on(mine('me/a', 1), mine('me/b')), 'p/main');
    await go(0);
    expect(calls.at(-1)!.seats).toEqual([2, 2]);
    place = { id: 1, column: 'todo', holder: null, activity: [{ action: 'claim' }, { action: 'lost' }] } as unknown as CardDetail;
    s.push(on(mine('me/b')), 'p/main');
    await go(200);
    expect(calls.at(-1)).toMatchObject({ events: [{ type: 'end', key: 'a:me/a', outcome: 'crashed', last: true }], keys: ['a:me/b'], seats: [2, 2] });
    s.resume();
    await go(0);
    expect(calls.at(-1)!.seats).toEqual([2, 1]);
  });
  it('卡片被删了：不演', async () => {
    const s = make();
    s.push(on(mine('me/a', 1)), 'p/main');
    await go(0);
    src.card.mockRejectedValueOnce(new Error('卡片不存在'));
    s.push(on(mine('me/a')), 'p/main');
    await go(200);
    expect(calls.at(-1)).toMatchObject({ events: [], keys: ['a:me/a'] });
  });
});

it('团队取不到：写出原因，派送照常，下一轮再取', async () => {
  const s = make();
  src.teams.mockRejectedValueOnce(new Error('请求失败（404）'));
  s.push(ws(run(1)), 'p/main');
  await go(0);
  expect(snaps.at(-1)!.error).toBe('团队和过程取不到：请求失败（404）');
  expect(calls.at(-1)!.keys).toEqual(['s:1']);
  s.ran([1]);
  await go(1600);
  expect(src.teams).toHaveBeenCalledTimes(2);
  expect(snaps.at(-1)!.error).toBeNull();
});

it('引擎更新不了：写出原因，保留上一次的内容；数据对了以后恢复', async () => {
  let broken = false;
  const engine = { sync: () => { if (broken) throw new Error('机器 9 没有房间'); } } as unknown as OfficeEngine;
  const s = new OfficeSync(engine, src, x => snaps.push(x));
  s.push(ws(run(1)), 'p/main');
  await go(0);
  broken = true;
  s.push(ws(run(1), run(2)), 'p/main');
  await go(200);
  expect(snaps.at(-1)!.error).toBe('画面没更新：机器 9 没有房间');
  expect(snaps.at(-1)!.state.workers.map(w => w.key)).toEqual(['s:1']);
  broken = false;
  s.push(ws(run(2)), 'p/main');
  await go(200);
  expect(snaps.at(-1)!).toMatchObject({ error: null, state: { workers: [{ key: 's:2' }] } });
});
