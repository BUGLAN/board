/* 白板设置「可视化」一节（default/main#775）：一个状态一个胶囊，点一下切换墙上显不显示；是设置项，当帧生效、连点合并、失败退回 */
import { act } from 'react';
import { createRoot } from 'react-dom/client';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import { FLOW, snapshot, workspace } from '../../test/fixtures';
import type { BoardSnapshot } from '../lib/types';
import { refresh, useData } from '../store/data';
import { openBoardSettings } from '../store/ui';
import { BoardSettings } from './BoardSettings';

(globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;

let host: HTMLDivElement;
let root: ReturnType<typeof createRoot>;
let sent: { method: string; path: string; body: unknown }[];
let fail: boolean;
/** 服务端存着的白板：PATCH 成功后跟着变，刷新拿到的就是改过的 */
let server: BoardSnapshot;

class NoResize {
  observe() {}
  unobserve() {}
  disconnect() {}
}

beforeEach(async () => {
  vi.useFakeTimers();
  vi.stubGlobal('ResizeObserver', NoResize);
  sent = [];
  fail = false;
  server = snapshot('p/a', { todo: [1] });
  vi.stubGlobal(
    'fetch',
    vi.fn(async (url: string, init?: RequestInit) => {
      const method = init?.method ?? 'GET';
      const path = String(url).split('?')[0];
      if (method !== 'GET') {
        const body = JSON.parse(String(init!.body));
        sent.push({ method, path, body });
        if (fail) return new Response(JSON.stringify({ error: { code: 'BAD', message: '没存上' } }), { status: 400 });
        const key = path.split('/').pop();
        server = { ...server, rev: server.rev + 1, statuses: server.statuses.map(s => (s.key === key ? { ...s, ...body } : s)) };
      }
      return new Response(JSON.stringify(path === '/api/workspace' ? workspace() : path === '/api/board' ? server : null), { status: 200 });
    }),
  );
  host = document.createElement('div');
  document.body.appendChild(host);
  root = createRoot(host);
  // 走一遍真的刷新：补丁叠在刷新拿到的数据上，直接 setState 的话撤补丁时会退到上一个用例
  useData.setState({ path: 'p/a' });
  await act(async () => void (await refresh()));
  await act(async () => root.render(<BoardSettings path="p/a" />));
  act(() => openBoardSettings('p/a'));
});

afterEach(async () => {
  await act(async () => void (await vi.runOnlyPendingTimersAsync()));
  act(() => root.unmount());
  host.remove();
  act(() => openBoardSettings(null));
  useData.setState({ ws: null, board: null });
  vi.unstubAllGlobals();
  vi.useRealTimers();
});

const pills = () => [...document.querySelectorAll<HTMLButtonElement>('.bs-vis-b')];
const pill = (name: string) => pills().find(b => b.textContent === name)!;
const shown = () => pills().filter(b => b.getAttribute('aria-pressed') === 'true').map(b => b.textContent);
const wait = (ms: number) => act(async () => void (await vi.advanceTimersByTimeAsync(ms)));
const all = FLOW.map(s => s.name);

describe('白板设置：可视化', () => {
  it('每个状态一个胶囊，默认都显示；这一节没有说明文字', () => {
    const sec = document.querySelector('.bs-vis')!.closest('.d-section')!;
    expect(sec.querySelector('.d-label')?.textContent).toBe('可视化');
    expect(shown()).toEqual(all);
    expect(sec.textContent).toBe(`可视化${all.join('')}`);
  });

  it('点一下当帧变成不显示，别的胶囊不禁用；请求发给这个状态，刷新后还是不显示', async () => {
    act(() => pill('rework').click());
    expect(shown()).toEqual(all.filter(n => n !== 'rework'));
    expect(pills().some(b => b.disabled)).toBe(false);
    await wait(400);
    expect(sent).toEqual([{ method: 'PATCH', path: '/api/flow/p/a/rework', body: { officeHidden: true } }]);
    expect(shown()).toEqual(all.filter(n => n !== 'rework'));
    act(() => pill('rework').click());
    expect(shown()).toEqual(all);
    await wait(400);
    expect(sent.at(-1)?.body).toEqual({ officeHidden: false });
  });

  it('同一个状态连点只发最后一次；不同状态各发各的', async () => {
    act(() => pill('rework').click());
    act(() => pill('done').click());
    act(() => pill('rework').click());
    act(() => pill('rework').click());
    await wait(400);
    expect(sent.map(s => [s.path.split('/').pop(), s.body]).sort()).toEqual([
      ['done', { officeHidden: true }],
      ['rework', { officeHidden: true }],
    ]);
    expect(shown()).toEqual(all.filter(n => n !== 'rework' && n !== 'done'));
  });

  it('没存上：退回显示，胶囊旁边画出没保存上', async () => {
    fail = true;
    act(() => pill('rework').click());
    expect(shown()).not.toContain('rework');
    await wait(400);
    expect(shown()).toEqual(all);
    expect(pill('rework').parentElement!.querySelector('.hp-sync')?.getAttribute('data-s')).toBe('failed');
  });
});
