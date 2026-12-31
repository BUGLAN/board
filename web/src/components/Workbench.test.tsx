import { act } from 'react';
import { createRoot } from 'react-dom/client';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import { workspace } from '../../test/fixtures';
import { useData } from '../store/data';
import { setSide, setTab, useUI } from '../store/ui';
import { CtxMenu } from './overlays/CtxMenu';
import { ActivityBar, opText, SidePanel } from './Workbench';

(globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;

let host: HTMLDivElement;
let root: ReturnType<typeof createRoot>;

beforeEach(() => {
  host = document.createElement('div');
  document.body.appendChild(host);
  root = createRoot(host);
  const ws = workspace();
  for (const project of ws.projects) {
    for (const board of project.boards) {
      Object.assign(board, { counts: {}, statuses: [], holders: [] });
    }
  }
  useData.setState({ ws, board: null, path: 'p/a', saving: {} } as never);
  useUI.setState({ tab: 'projects', side: true });
});

afterEach(() => {
  act(() => root.unmount());
  host.remove();
  useData.setState({ ws: null });
});

describe('侧栏项目树', () => {
  it('项目下不再重复显示「新建白板」，只列出白板', () => {
    act(() => root.render(<SidePanel />));
    const tree = host.querySelector<HTMLElement>('[data-view="projects"] .side-scroll')!;
    expect(tree.querySelectorAll('.pt-row.brd')).toHaveLength(2);
    expect(tree.querySelector('.pt-row.add')).toBeNull();
    expect(tree.textContent).not.toContain('新建白板');
  });
});

/** 视口：mobile 是手机（≤760px），narrow 是窄于 1200px 的窗口 */
const viewport = (w: number) =>
  vi.stubGlobal('matchMedia', (q: string) => {
    const max = Number(/max-width:\s*([\d.]+)px/.exec(q)?.[1] ?? NaN);
    return {
      matches: w <= max,
      media: q,
      onchange: null,
      addEventListener() {},
      removeEventListener() {},
      addListener() {},
      removeListener() {},
      dispatchEvent: () => false,
    };
  });

describe('手机底栏收成四项加「更多」（default/main#756）', () => {
  afterEach(() => {
    vi.unstubAllGlobals();
    useUI.setState({ ctx: null });
  });

  it('底栏是白板、未整理、大盘、机器和「更多」', () => {
    viewport(390);
    useUI.setState({ tab: 'board' });
    act(() => root.render(<ActivityBar />));
    const names = [...host.querySelectorAll('.ab-item')].map(b => b.getAttribute('aria-label'));
    expect(names).toEqual(['白板', '未整理', '大盘', '机器', '更多']);
  });

  it('点「更多」列出另外四项；当前 Tab 在菜单里时「更多」是选中态，还能切到别的 Tab', () => {
    viewport(390);
    useUI.setState({ tab: 'settings' });
    act(() => root.render(<><ActivityBar /><CtxMenu /></>));
    const more = host.querySelector<HTMLButtonElement>('.ab-more')!;
    expect(more.classList.contains('on')).toBe(true);
    act(() => more.click());
    const items = [...host.querySelectorAll<HTMLButtonElement>('.ctx-tabs button[data-do]')];
    expect(items.map(b => b.textContent)).toEqual(['里程碑', '项目', 'Agent', '设置']);
    expect(host.querySelector('.ctx-tabs button.on')?.textContent).toBe('设置');
    act(() => items[0].click());
    expect(useUI.getState().tab).toBe('milestones');
    expect(host.querySelector('.ctx-tabs')).toBeNull();
    expect(host.querySelector('.ab-more')!.classList.contains('on')).toBe(true);
    act(() => host.querySelector<HTMLButtonElement>('.ab-item[data-tab="board"]')!.click());
    expect(host.querySelector('.ab-more')!.classList.contains('on')).toBe(false);
  });

  it('桌面端活动栏不变：八个 Tab，没有「更多」', () => {
    viewport(1440);
    act(() => root.render(<ActivityBar />));
    expect(host.querySelectorAll('.ab-item')).toHaveLength(8);
    expect(host.querySelector('.ab-more')).toBeNull();
  });
});

describe('窗口窄于 1200px 时侧栏默认收起（default/main#756）', () => {
  afterEach(() => vi.unstubAllGlobals());

  it('没记过的 Tab 在窄窗口里收起，手动展开后记住', () => {
    viewport(1100);
    useUI.setState({ tab: 'projects', side: true });
    setTab('board');
    expect(useUI.getState().side).toBe(false);
    setSide(true);
    setTab('inbox');
    expect(useUI.getState().side).toBe(false);
    setTab('board');
    expect(useUI.getState().side).toBe(true);
  });

  it('宽窗口里没记过的 Tab 照旧展开', () => {
    viewport(1440);
    useUI.setState({ tab: 'projects', side: false });
    setTab('board');
    expect(useUI.getState().side).toBe(true);
  });
});

describe('侧栏最近动态的计时事件（default/main#753）', () => {
  it('beat 写成「开始第 n 次」「结束第 n 次」，不单写「心跳」', () => {
    expect(opText({ op: 'beat', text: '开始第 1 次（第一次心跳；每 10 秒一次，连续 5 次没收到判定异常退出）' })).toBe('开始第 1 次');
    expect(opText({ op: 'beat', text: '结束了心跳，第 2 次耗时 1 分 25 秒' })).toBe('结束第 2 次');
    expect(opText({ op: 'lost', text: '' })).toBe('心跳中断，释放了');
    expect(opText({ op: 'claim', text: '' })).toBe('领取了');
    // 加入协作和普通派发是同一种动态，不写成「派发」（default/main#803）
    expect(opText({ op: 'dispatch', text: '派发给 mac · 实现，派发 1（手动），排队' })).toBe('派发');
    expect(opText({ op: 'dispatch', text: '邀请任意机器 · 审查 加入协作，派发 2（手动），排队' })).toBe('邀请协作');
    expect(opText({ op: 'dispatch', text: '协作开始：mac 上的 Codex 以 mac/codex 加入（派发 2）' })).toBe('协作开始');
    expect(opText({ op: 'dispatch', text: '停止协作：通知 mac 结束 agent 进程' })).toBe('停止协作');
    expect(opText({ op: 'dispatch', text: '协作结束：已停止（派发 2）' })).toBe('协作结束');
    expect(opText({ op: 'dispatch', text: '取消了协作邀请，派发 3' })).toBe('取消协作邀请');
  });
});
