/* 锁定的条目（default/main#805）：留在列表里、看得到锁；勾选、全选、整组勾选跳过它；行上和展开后的操作都不能点，只有「解锁」能点 */
import { act } from 'react';
import { createRoot } from 'react-dom/client';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import { snapshot, workspace } from '../../test/fixtures';
import { vetoFor } from '../lib/drag';
import { boardFlow } from '../lib/schema';
import { useData } from '../store/data';
import { useUI } from '../store/ui';
import { CardDetail } from './CardDetail';
import { InboxPage, useInbox } from './Inbox';

(globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;

let host: HTMLDivElement;
let root: ReturnType<typeof createRoot>;
const board = (locked: number[]) => snapshot('p/a', { inbox: [1, 2, 3], todo: [4] }, [1, 2, 3].map(id => ({ id, lockedAt: locked.includes(id) ? 100 : null })));
const row = (id: number) => host.querySelector<HTMLElement>(`[data-ib="${id}"]`)!;
const button = (el: ParentNode, name: string) => [...el.querySelectorAll('button')].find(b => (b.getAttribute('aria-label') ?? b.textContent?.trim()) === name)!;
const checked = () => [...useInbox.getState().checked].sort();

beforeEach(() => {
  vi.stubGlobal('ResizeObserver', class { observe() {} disconnect() {} });
  host = document.createElement('div');
  document.body.appendChild(host);
  root = createRoot(host);
  useData.setState({ ws: workspace(), path: 'p/a', board: board([2]), detail: null, detailId: null } as never);
  useUI.setState({ filter: '' });
  useInbox.setState({ checked: [], open: null, view: 'list', page: 'inbox', group: 'time', src: null });
  act(() => root.render(<InboxPage />));
});

afterEach(() => {
  act(() => root.unmount());
  host.remove();
  document.body.innerHTML = '';
  vi.unstubAllGlobals();
});

describe('「未整理」列表', () => {
  it('锁着的还在原来的位置、照样计数，收起时有锁', () => {
    expect([...host.querySelectorAll<HTMLElement>('[data-ib]')].map(r => r.dataset.ib)).toEqual(['3', '2', '1']);
    expect(host.querySelector('.ib-total')?.textContent).toBe('3');
    expect(host.querySelectorAll('.ib-t .ib-lock').length).toBe(1);
    expect(row(2).querySelector('.ib-t .ib-lock')).toBeTruthy();
  });

  it('⌘A、整组勾选、点它的勾选框都勾不上；勾着的时候被锁上就去掉', () => {
    act(() => void document.dispatchEvent(new KeyboardEvent('keydown', { key: 'a', metaKey: true, bubbles: true })));
    expect(checked()).toEqual([1, 3]);
    act(() => useInbox.setState({ checked: [] }));
    act(() => host.querySelector<HTMLElement>('.ib-gh .ib-check')!.click());
    expect(checked()).toEqual([1, 3]);
    act(() => row(2).querySelector<HTMLElement>('.ib-check')!.click());
    expect(checked()).toEqual([1, 3]);
    act(() => useData.setState({ board: board([2, 3]) }));
    expect(checked()).toEqual([1]);
  });

  it('展开后除了「解锁」「打开详情」都不能点，悬停写明原因', () => {
    act(() => useInbox.setState({ open: 2 }));
    const edit = row(2).querySelector('.ib-edit')!;
    for (const b of [...row(2).querySelectorAll<HTMLButtonElement>('.ib-acts button'), ...edit.querySelectorAll<HTMLButtonElement>('button')]) {
      const name = b.getAttribute('aria-label') ?? b.textContent!.trim();
      if (['解锁', '打开详情'].includes(name)) expect(b.disabled, name).toBe(false);
      else expect([b.disabled, b.dataset.tip], name).toEqual([true, '已锁定，请先解锁']);
    }
    expect(edit.querySelector<HTMLTextAreaElement>('.d-title')!.readOnly).toBe(true);
    // 没锁的照常
    expect(button(row(1), '锁定').disabled).toBe(false);
    expect(button(row(1), '删除').disabled).toBe(false);
  });
});

it('详情：锁着时评论、附件、底部的操作都不能用，可以解锁', () => {
  useData.setState({ detailId: 2, detail: { ...board([2]).cards[2], activity: [], attachments: [] } } as never);
  act(() => root.render(<CardDetail />));
  for (const name of ['删除卡片', '复制为新卡片', '拆解', '移动到', '添加标签', '添加附件', '发送评论']) expect(button(host, name).disabled, name).toBe(true);
  expect(host.querySelector<HTMLTextAreaElement>('[aria-label="评论"]')!.readOnly).toBe(true);
  expect(button(host, '解锁').disabled).toBe(false);
});

it('移动的预判：锁着的哪都不能去', () => {
  const b = board([2]);
  expect(vetoFor(b.cards[2], 'todo', boardFlow(b))?.code).toBe('CARD_LOCKED');
  expect(vetoFor(b.cards[1], 'todo', boardFlow(b))).toBeNull();
});
