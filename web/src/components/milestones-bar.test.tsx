import { act } from 'react';
import { createRoot } from 'react-dom/client';
import { afterEach, beforeEach, describe, expect, it } from 'vitest';
import type { Summary } from '../lib/milestones';
import { Bar } from './Milestones';

(globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;

let host: HTMLDivElement;
let root: ReturnType<typeof createRoot>;

beforeEach(() => {
  host = document.createElement('div');
  document.body.appendChild(host);
  root = createRoot(host);
});

afterEach(() => {
  act(() => root.unmount());
  host.remove();
});

const sum = (done: number, review: number, todo: number): Summary => ({
  total: done + review + todo,
  done,
  pct: 0,
  byStatus: [
    ...(done ? [{ name: '已完成', color: 'done', role: 'done' as const, n: done }] : []),
    ...(review ? [{ name: '待审核', color: 'review', role: 'review' as const, n: review }] : []),
    ...(todo ? [{ name: '待办', color: 'todo', role: 'todo' as const, n: todo }] : []),
  ],
});

describe('里程碑进度条只按完成比例画实色（default/main#754）', () => {
  it('0 张完成：没有实色段，待审核是浅色段', () => {
    act(() => root.render(<Bar s={sum(0, 3, 8)} />));
    expect(host.querySelector('.msp-bar-done')).toBeNull();
    const rev = host.querySelector<HTMLElement>('.msp-bar-review')!;
    expect(rev.style.width).toBe(`${(3 / 11) * 100}%`);
    expect(host.querySelectorAll('.msp-bar > i')).toHaveLength(1);
  });

  it('完成的比例是实色段的宽度，待办不画', () => {
    act(() => root.render(<Bar s={sum(5, 0, 5)} />));
    expect(host.querySelector<HTMLElement>('.msp-bar-done')!.style.width).toBe('50%');
    expect(host.querySelector('.msp-bar-review')).toBeNull();
  });
});
