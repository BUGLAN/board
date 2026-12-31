/* 「邀请协作」（default/main#803）：卡片详情里的入口、每个加入者一行、各停各的，和两种对话框里能选谁 */
import { act } from 'react';
import { createRoot } from 'react-dom/client';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import { snapshot, status, workspace } from '../../../test/fixtures';
import { cardDispatch } from '../../lib/hosts';
import type { Dispatch, HostInfo } from '../../lib/types';
import { useData } from '../../store/data';
import { settleConfirm, useUI } from '../../store/ui';
import { CardDetail } from '../CardDetail';
import { DispatchDialog, DispatchHistory, DispatchNote, JoinNotes } from './Dispatch';
import { Rack } from './HostsPage';

const calls = vi.hoisted(() => ({ join: vi.fn(), dispatch: vi.fn(), cancel: vi.fn(), history: [] as unknown[] }));
vi.mock('../../lib/api', async orig => {
  const real = await orig<typeof import('../../lib/api')>();
  return {
    ...real,
    api: {
      ...real.api,
      join: (...a: unknown[]) => calls.join(...a),
      dispatch: (...a: unknown[]) => calls.dispatch(...a),
      cancelDispatch: (id: number) => calls.cancel(id),
      cardDispatches: async () => calls.history,
      providers: async () => ({ providers: [], meta: [] }),
    },
  };
});
// 补丁当帧叠上，不走写队列
vi.mock('../../store/data', async orig => {
  const real = await orig<typeof import('../../store/data')>();
  return {
    ...real,
    optimistic: async (patch: { ws?: (w: unknown) => unknown } | null, req: () => Promise<unknown>) => {
      if (patch?.ws) real.useData.setState(s => ({ ws: patch.ws!(s.ws) }) as never);
      return req();
    },
    refresh: async () => undefined,
  };
});

(globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;

const NOW = Date.now();
const disp = (id: number, over: Partial<Dispatch> = {}): Dispatch => ({
  id, board: 'p/a', card: 2, title: '卡片 2', hostId: 1, host: 'mac', agent: 'claude', agentLabel: 'Claude Code', name: `mac/opus-${id}`, source: 'manual',
  by: { kind: 'human', name: '人' }, state: 'running', result: null, createdAt: NOW - 60_000, startedAt: NOW - 30_000, endedAt: null, stopBy: null, beatAt: NOW, session: id, seq: 1, total: 1, kind: '', ...over,
});
const join = (id: number, over: Partial<Dispatch> = {}) => disp(id, { kind: 'join', ...over });
const machine = (id: number, name: string, over: Partial<HostInfo> = {}): HostInfo => ({
  id, name, os: 'macOS', version: '0.1.75', agents: [{ id: 'claude', name: 'Claude Code', version: '1', found: true }], dirs: [], max: 3, paused: false, agent: 'claude', round: false,
  online: true, beatAt: NOW, offAt: null, workspace: { path: '/w' }, fits: [{ profile: 'p1', ok: true }], join: true, ...over,
});
const PROFILE = { id: 'p1', name: '审查', agent: 'claude', provider: '', model: '', effort: '', note: '', only: [] };
const FLOW = [
  status('todo', { claim: true, to: ['doing'] }),
  status('doing', { lock: true, to: ['review'] }),
  status('review', { to: ['done'] }),
  status('done', { final: true }),
];

let host: HTMLDivElement;
let root: ReturnType<typeof createRoot>;
const render = (el: React.ReactElement) => act(async () => root.render(el));
const click = (el: Element) => act(async () => (el as HTMLElement).click());
const button = (el: ParentNode, text: string) => [...el.querySelectorAll('button')].find(b => b.textContent?.trim() === text);
const load = (dispatches: Dispatch[], hosts = [machine(1, 'mac')], profiles = [PROFILE], column = 'doing') =>
  useData.setState({
    ws: workspace({ hosts, dispatches, sched: { minute: 0, rules: [], profiles } }),
    path: 'p/a',
    board: { ...snapshot('p/a', { [column]: [2] }, [{ id: 2, holder: column === 'doing' ? 'mbp/me' : null }]), statuses: FLOW },
    saving: {},
    pending: {},
  } as never);
const notes = (
  <>
    <DispatchNote board="p/a" card={2} />
    <JoinNotes board="p/a" card={2} />
  </>
);

beforeEach(() => {
  if (!Element.prototype.animate) Object.defineProperty(Element.prototype, 'animate', { configurable: true, value: () => ({ cancel() {}, finished: Promise.resolve() }) });
  host = document.body.appendChild(document.createElement('div'));
  root = createRoot(host);
  calls.join.mockReset();
  calls.dispatch.mockReset();
  calls.cancel.mockReset().mockResolvedValue({});
  calls.history = [];
  useUI.setState({ dispatchOf: null, session: null, confirm: null, toasts: [] });
});
afterEach(() => {
  act(() => root.unmount());
  document.body.innerHTML = '';
  useUI.setState({ dispatchOf: null, session: null, confirm: null, toasts: [] });
  useData.setState({ ws: null, board: null, detail: null, detailId: null });
});

describe('每个加入者一行', () => {
  const rows = () => [...host.querySelectorAll('[data-part="joins"] .dispatch-note')];

  it('普通派发和两个加入者各画各的；排队、在跑、正在停止都写明，写角色名', async () => {
    load([disp(1), join(3, { state: 'queued', startedAt: null, name: null, profileName: '审查' }), join(2, { profileName: '验证', stopBy: '人' })]);
    await render(notes);
    expect(host.querySelectorAll('[data-part="dispatch"] .dispatch-note')).toHaveLength(1);
    expect(host.querySelector('[data-part="dispatch"] b')?.textContent).toBe('在跑 → mac · Claude Code');
    expect(host.querySelector('[data-part="joins"] .d-label')?.textContent).toBe('协作 2');
    expect(rows().map(r => r.querySelector('b')?.textContent)).toEqual(['正在停止 → mac · 验证', '排队 → mac · 审查']);
    // 已经在停的不能再停；排队的能取消，不能改派
    expect([...rows()[0].querySelectorAll('button')].map(b => b.textContent)).toEqual(['会话']);
    expect([...rows()[1].querySelectorAll('button')].map(b => b.textContent)).toEqual(['取消邀请']);
  });

  it('「会话」打开的是那一个加入者的', async () => {
    load([disp(1), join(2), join(3)]);
    await render(notes);
    await click(button(rows()[1], '会话')!);
    expect(useUI.getState().session).toMatchObject({ id: 3, card: 2 });
  });

  it('停止其中一个：只标它正在停止，普通派发和另一个不动；确认框写明不影响卡片', async () => {
    load([disp(1), join(2), join(3)]);
    await render(notes);
    await click(button(rows()[0], '停止')!);
    expect(useUI.getState().confirm).toMatchObject({ title: '停止 #2 的这个协作会话？' });
    expect(useUI.getState().confirm!.text).toContain('卡片、持有者和其他会话不受影响');
    await act(async () => settleConfirm(true));
    expect(calls.cancel.mock.calls).toEqual([[2]]);
    expect(useData.getState().ws!.dispatches!.map(d => [d.id, d.stopBy])).toEqual([[1, null], [2, '你'], [3, null]]);
  });

  it('取消排队的邀请：只去掉它，卡片排队中的普通派发和卡片的位置都不动', async () => {
    load([disp(1, { state: 'queued' }), join(2, { state: 'queued' })]);
    await render(notes);
    await click(button(rows()[0], '取消邀请')!);
    expect(calls.cancel.mock.calls).toEqual([[2]]);
    expect(useData.getState().ws!.dispatches!.map(d => d.id)).toEqual([1]);
    expect(useData.getState().board!.cols.doing).toEqual([2]);
    expect(cardDispatch(useData.getState().ws, 'p/a', 2)?.id).toBe(1);
  });

  it('派发记录：标出协作、拆解，普通派发不标；结果照实写', async () => {
    load([]);
    const end = { state: 'done' as const, endedAt: NOW };
    calls.history = [
      join(5, { ...end, result: 'joined', profileName: '审查' }),
      join(4, { ...end, result: 'stopped' }),
      join(3, { ...end, result: 'crashed' }),
      disp(2, { ...end, result: 'split', kind: 'split' }),
      disp(1, { ...end, result: 'review' }),
      join(6),
    ];
    await render(<DispatchHistory board="p/a" card={2} />);
    const got = [...host.querySelectorAll('.dh-row')].map(r => [r.querySelector('.pfx-tag')?.textContent, r.querySelector('em')?.textContent]);
    expect(got).toEqual([['协作', '协作结束'], ['协作', '已停止'], ['协作', '异常退出'], ['拆解', '已拆解'], [undefined, '已交审']]);
    expect(host.querySelector('.dh-where')?.textContent).toBe('mac · 审查');
  });
});

describe('卡片详情的入口', () => {
  const open = async (column: string) => {
    const b = useData.getState().board!;
    useData.setState({ detailId: 2, detail: { ...b.cards[2], column, activity: [] } } as never);
    await render(<CardDetail />);
    return host.querySelector<HTMLButtonElement>('[aria-label="邀请协作"]');
  };

  it('进行中、有人持有、已有普通派发和加入者时照样能邀请', async () => {
    load([disp(1), join(2)]);
    const b = await open('doing');
    expect(b?.disabled).toBe(false);
    await click(b!);
    expect(useUI.getState().dispatchOf).toMatchObject({ cards: [2], join: true });
  });

  it('只有加入者时，普通派发的按钮不会变成「已经派发过了」', async () => {
    load([join(2)], undefined, undefined, 'todo');
    await open('todo');
    expect(button(host, '派发')?.disabled).toBe(false);
  });

  it('「未整理」和终点状态里没有', async () => {
    load([], undefined, undefined, 'done');
    expect(await open('done')).toBeNull();
    load([], undefined, undefined, 'inbox');
    expect(await open('inbox')).toBeNull();
  });
});

describe('邀请协作对话框', () => {
  const show = async () => {
    useUI.setState({ dispatchOf: { cards: [2], join: true } });
    await render(<DispatchDialog />);
  };
  const submit = () => click(host.querySelector('.btn.brand')!);

  it('选角色和机器；旧版的不能选，原因在悬停提示里；没有模式选择，也不看规则', async () => {
    load([disp(1)], [machine(1, 'mac'), machine(2, 'old', { join: undefined }), machine(3, 'nofit', { fits: [{ profile: 'p1', ok: false, why: '没装 Claude Code' }] })]);
    await show();
    expect(host.querySelector('h3')?.childNodes[0].textContent).toBe('邀请协作 #2');
    expect(host.querySelector('.pfz-card')?.textContent).toBe('#2');
    const row = (name: string) => [...host.querySelectorAll<HTMLButtonElement>('.pfz-host:not(.pfz-any)')].find(b => b.querySelector('b')?.textContent === name)!;
    expect(row('mac').disabled).toBe(false);
    expect(row('old').disabled).toBe(true);
    expect(row('old').title).toContain('board 版本太旧，不会接协作邀请');
    expect(row('nofit').title).toBe('nofit：没装 Claude Code');
    calls.join.mockResolvedValue(join(9, { state: 'queued' }));
    await click(row('mac'));
    await submit();
    expect(calls.join.mock.calls).toEqual([['p/a', 2, 'mac', undefined, 'p1']]);
    expect(calls.dispatch).not.toHaveBeenCalled();
    expect(useUI.getState().dispatchOf).toBeNull();
    expect(useUI.getState().toasts.at(-1)?.title).toBe('已邀请 mac · 审查 协作 #2');
  });

  it('不选机器就是任意机器；失败时对话框留着，原因写在底栏', async () => {
    load([]);
    await show();
    calls.join.mockRejectedValue(Object.assign(new Error('mac 的 board 要升级'), { code: 'AGENT_NOT_ON_HOST' }));
    await submit();
    expect(calls.join.mock.calls).toEqual([['p/a', 2, '', undefined, 'p1']]);
    expect(useUI.getState().dispatchOf).not.toBeNull();
    expect(host.querySelector('.pfd-say')?.textContent).toBe('mac 的 board 要升级');
    expect(useUI.getState().toasts.at(-1)).toMatchObject({ type: 'error', title: '没有邀请成功', text: 'mac 的 board 要升级' });
  });

  it('一台会接的都没有：角色不能选，发不出去', async () => {
    load([], [machine(2, 'old', { join: false })]);
    await show();
    expect(host.querySelector<HTMLButtonElement>('.pfz-prof')?.disabled).toBe(true);
    expect(host.querySelector<HTMLButtonElement>('.btn.brand')?.disabled).toBe(true);
    expect(host.querySelector('.pfd-say')?.textContent).toContain('要升级 board');
  });

  it('还没有角色：选机器和 agent，旧版的同样不能选', async () => {
    load([], [machine(1, 'mac'), machine(2, 'old', { join: false })], []);
    await show();
    expect(host.querySelector('.dlg-ttl')?.textContent).toBe('邀请协作 #2');
    const old = [...host.querySelectorAll<HTMLButtonElement>('.dp-host')].find(b => b.textContent?.includes('old'))!;
    expect(old.disabled).toBe(true);
    expect(old.querySelector('em')?.title).toContain('不会接协作邀请');
    calls.join.mockResolvedValue(join(9));
    await submit();
    expect(calls.join.mock.calls).toEqual([['p/a', 2, 'mac', 'claude']]);
  });
});

describe('机器页', () => {
  it('加入者占一个会话位，标明是协作', async () => {
    const h = machine(1, 'mac');
    const ds = [disp(1), join(2, { beatAt: null }), join(3, { state: 'queued' })];
    load(ds, [h]);
    await render(<Rack h={h} ws={useData.getState().ws} now={NOW} index={0} />);
    expect(host.querySelector('.hp-rack-load')?.textContent).toBe('2/3');
    expect([...host.querySelectorAll('.hp-sess.on')].map(x => x.querySelector('.pfx-tag')?.textContent)).toEqual([undefined, '协作']);
    // 它不持有卡片，没有持有者的心跳可写
    expect(host.textContent).not.toContain('还没有心跳');
    expect(host.querySelector('.hp-lane.queued .pfx-tag')?.textContent).toBe('协作');
  });
});
