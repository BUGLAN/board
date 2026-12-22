/* 白板页「可视化」的界面（default/main#775）：墙上放哪些列、谁贴在哪张卡上、名牌和牌子、点一个人；画面本身由 office.ts 画，这里换成假的 */
import { act } from 'react';
import { createRoot, type Root } from 'react-dom/client';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import { flowOf } from '../../lib/schema';
import type { BoardSnapshot, Card, Status, Workspace } from '../../lib/types';
import { pref } from '../../lib/util';
import { useData } from '../../store/data';
import { useUI } from '../../store/ui';
import type { OfficeActor, OfficeEngine, OfficeState } from './model';
import { OfficeView, wallColumns } from './OfficeView';
import { toggleOffice, useOffice } from './toggle';

const fake = vi.hoisted(() => ({ actors: [] as unknown[], synced: [] as unknown[], waiting: 0 }));
// jsdom 没有画布，头像画不出来
vi.mock('./sprites', () => ({ face: () => 'data:,' }));
vi.mock('./office', () => ({
  createOffice: (): OfficeEngine =>
    ({
      plan: { W: 540, H: 394, wall: { x: 50, y: 7, w: 440, h: 84 }, plates: [{ kind: 'host', x: 44, y: 270, host: 1 }, { kind: 'review', x: 498, y: 304 }, { kind: 'human', x: 424, y: 304 }, { kind: 'queue', x: 100, y: 304 }] },
      get actors() {
        return fake.actors as OfficeActor[];
      },
      get waiting() {
        return fake.waiting;
      },
      busy: false,
      leaving: new Set<number>(),
      setRoom: () => {},
      sync: (s: OfficeState) => void fake.synced.push(s),
      step: () => {},
      paint: () => {},
      draw: () => {},
      head: (a: OfficeActor) => ({ x: a.x, y: a.y - 55 }),
    }) as OfficeEngine,
}));
vi.mock('../../lib/api', async orig => {
  const real = await orig<typeof import('../../lib/api')>();
  return { ...real, api: { ...real.api, teams: async () => [], activity: async () => [], cardDispatches: async () => [] } };
});

const st = (key: string, name: string, x: Partial<Status> = {}): Status => ({ key, name, color: 'todo', claim: false, lock: false, final: false, layout: null, to: [], ...x });
const statuses = [st('todo', '待办', { claim: true, to: ['doing'] }), st('doing', '进行中', { lock: true, to: ['review', 'err'] }), st('review', '待审核', { review: true }), st('err', '错误', { error: true }), st('done', '已完成', { final: true })];
const card = (id: number, column: string, x: Partial<Card> = {}) => ({ id, title: `卡 ${id}`, column, holder: null, labels: [], ...x }) as unknown as Card;
const board = (x: Partial<BoardSnapshot> = {}): BoardSnapshot =>
  ({ path: 'p/main', statuses, cols: { todo: [1], doing: [2, 3], review: [4], err: [], done: [] }, cards: { 1: card(1, 'todo'), 2: card(2, 'doing'), 3: card(3, 'doing', { holder: 'mbp/opus-5-high', holderAgent: 'claude' }), 4: card(4, 'review') }, omitted: { done: 7 }, log: [], ...x }) as unknown as BoardSnapshot;
const worker = { key: 's:9', kind: 'dispatch', character: 'gpt', label: 'gpt-5', agent: 'codex', role: '修 bug', host: 1, state: 'working', work: 'edit', job: { ref: '#2', title: '卡 2', board: 'p/main', card: 2 }, foreign: false, since: 0 } as const;

describe('墙上的列', () => {
  it('白板设置里不显示的状态没有列，其他按工作流顺序；数量含没下载的更早的卡', () => {
    const b = board({ statuses: statuses.map(s => (s.key === 'err' ? { ...s, officeHidden: true } : s)) });
    expect(wallColumns(b, [], null, []).map(c => [c.status.name, c.count])).toEqual([['待办', 1], ['进行中', 2], ['待审核', 1], ['已完成', 7]]);
  });
  it('派送在做的卡带上那个人；不是派送的（人在终端里开的会话）照样写是谁', () => {
    const doing = wallColumns(board(), [], null, [worker])[1].cards;
    expect(doing.map(c => [c.id, c.who?.key, c.who?.name, c.who?.text])).toEqual([[2, 's:9', 'gpt-5', '在改'], [3, 'h:mbp/opus-5-high', 'mbp/opus-5-high', '在做']]);
  });
  it('别的白板上同一个编号的卡不会贴错人', () => {
    const other = { ...worker, foreign: true, job: { ...worker.job, board: 'q/dev' } };
    expect(wallColumns(board(), [], null, [other])[1].cards[0].who).toBeUndefined();
  });
  it('侧栏筛选时只留命中的卡，数量不变', () => {
    const c = wallColumns(board(), [], id => id === 3, [])[1];
    expect([c.count, c.cards.map(x => x.id)]).toEqual([2, [3]]);
  });
});

describe('办公室', () => {
  let root: Root;
  let box: HTMLElement;
  const draw = async (b = board()) => {
    await act(async () => root.render(<OfficeView board={b} f={flowOf(b.statuses)} labels={[]} hit={null} />));
    await act(async () => void (await vi.advanceTimersByTimeAsync(200)));
  };
  beforeEach(() => {
    vi.useFakeTimers();
    localStorage.clear();
    fake.actors = [{ key: 's:9', kind: 'dispatch', character: 'gpt', agent: 'codex', label: 'gpt-5', ref: '#2', foreign: false, x: 100, y: 200, bubble: { text: '改 Card.tsx' } }];
    fake.synced = [];
    fake.waiting = 0;
    vi.stubGlobal('ResizeObserver', class { observe() {} disconnect() {} });
    vi.spyOn(HTMLElement.prototype, 'clientWidth', 'get').mockReturnValue(1080);
    vi.spyOn(HTMLElement.prototype, 'clientHeight', 'get').mockReturnValue(788);
    vi.spyOn(HTMLCanvasElement.prototype, 'getContext').mockReturnValue(new Proxy({}, { get: () => () => {}, set: () => true }) as never);
    useUI.setState({ tab: 'board' });
    useData.setState({ path: 'p/main', board: board(), ws: { hosts: [{ id: 1, name: '工作站', max: 4, online: true, agents: [] }], dispatches: [{ id: 9, session: 9, board: 'p/main', card: 2, title: '卡 2', hostId: 1, host: '工作站', agent: 'codex', agentLabel: 'Codex', model: 'gpt-5', state: 'running', createdAt: 1, startedAt: 1 }], projects: [] } as unknown as Workspace });
    box = document.body.appendChild(document.createElement('div'));
    root = createRoot(box);
  });
  afterEach(async () => {
    await act(async () => root.unmount());
    box.remove();
    vi.useRealTimers();
    vi.restoreAllMocks();
    vi.unstubAllGlobals();
  });
  const plates = () => [...box.querySelectorAll('.of-plate')].map(p => p.textContent);

  it('名牌、气泡、机器占用；没人排不下时不挂排队的牌子', async () => {
    await draw();
    expect(box.querySelector('.of-tag .of-name')!.textContent).toBe('gpt-5#2');
    expect(box.querySelector('.of-bubble')!.textContent).toBe('改 Card.tsx');
    expect(plates()).toEqual(['工作站1/4', '待审核1', '错误0']);
  });
  it('状态设成不显示时，台子上也不挂它的牌子', async () => {
    await draw(board({ statuses: statuses.map(s => (s.key === 'err' ? { ...s, officeHidden: true } : s)) }));
    expect(plates()).toEqual(['工作站1/4', '待审核1']);
  });
  it('点一个人：写他在做什么，能打开过程；再点一次收起', async () => {
    await draw();
    const hit = box.querySelector<HTMLButtonElement>('.of-hit')!;
    await act(async () => hit.click());
    expect(box.querySelector('.of-info')!.textContent).toContain('卡 2');
    await act(async () => [...box.querySelectorAll<HTMLButtonElement>('.of-info button')].find(b => b.textContent === '看过程')!.click());
    expect(useUI.getState().session).toMatchObject({ id: 9, card: 2 });
    await act(async () => hit.click());
    expect(box.querySelector('.of-info')).toBeNull();
  });
  it('人走了，他的名牌和信息卡一起消失', async () => {
    await draw();
    await act(async () => box.querySelector<HTMLButtonElement>('.of-hit')!.click());
    fake.actors = [];
    await act(async () => useData.setState(s => ({ ws: { ...s.ws!, dispatches: [] } })));
    await act(async () => void (await vi.advanceTimersByTimeAsync(400)));
    expect(box.querySelector('.of-tag')).toBeNull();
    expect(box.querySelector('.of-info')).toBeNull();
  });
  it('放大按钮：全屏整个页面，办公室盖住顶栏；Esc（浏览器退出全屏）后还原，关掉办公室时一起退出', async () => {
    let el: Element | null = null;
    const change = (to: Element | null) => async () => {
      el = to;
      document.dispatchEvent(new Event('fullscreenchange'));
    };
    const enter = vi.fn(change(document.documentElement));
    const exit = vi.fn(change(null));
    Object.defineProperty(document, 'fullscreenElement', { configurable: true, get: () => el });
    Object.assign(document, { exitFullscreen: exit });
    Object.assign(document.documentElement, { requestFullscreen: enter });
    const btn = () => box.querySelector<HTMLButtonElement>('.of-full')!;
    const full = () => box.querySelector('.of-root')!.classList.contains('is-full');
    await draw();
    expect([full(), btn().getAttribute('aria-label')]).toEqual([false, '全屏']);
    await act(async () => btn().click());
    expect([enter.mock.calls.length, full(), btn().getAttribute('aria-label')]).toEqual([1, true, '退出全屏']);
    // Esc 由浏览器处理，页面只收到 fullscreenchange
    await act(change(null));
    expect(full()).toBe(false);
    await act(async () => btn().click());
    await act(async () => btn().click());
    expect([exit.mock.calls.length, full()]).toEqual([1, false]);
    await act(async () => btn().click());
    await act(async () => root.unmount());
    expect([exit.mock.calls.length, el]).toEqual([2, null]);
    root = createRoot(box);
    for (const [o, k] of [[document, 'fullscreenElement'], [document, 'exitFullscreen'], [document.documentElement, 'requestFullscreen']] as const) delete (o as unknown as Record<string, unknown>)[k];
  });
  it('每次打开换一间，不和上一间相同', async () => {
    const seen: number[] = [];
    for (let i = 0; i < 12; i++) {
      await draw();
      seen.push(pref.get('officeRoom', -1));
      await act(async () => root.unmount());
      root = createRoot(box);
    }
    expect(seen.every((r, i) => r >= 0 && r !== seen[i - 1])).toBe(true);
  });
});

it('开没开着记在本机', () => {
  localStorage.clear();
  useOffice.setState({ on: false });
  toggleOffice();
  expect([useOffice.getState().on, pref.get('office', false)]).toEqual([true, true]);
  toggleOffice();
  expect([useOffice.getState().on, pref.get('office', false)]).toEqual([false, false]);
});
