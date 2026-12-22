/* 「可视化」墙上的白板（default/main#775）：列宽的 class、有人和没人的卡、悬停和点开、换列时飞过去的残影会收走 */
import { act } from 'react';
import { createRoot } from 'react-dom/client';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import { status } from '../../../test/fixtures';
import { Wall, type WallCard, type WallColumn } from './Wall';

(globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;

interface FakeAnim {
  onfinish: (() => void) | null;
  cancel: ReturnType<typeof vi.fn>;
}
let host: HTMLDivElement;
let root: ReturnType<typeof createRoot>;
let anims: FakeAnim[];
const onHover = vi.fn();
const onOpen = vi.fn();

const who = { key: 's:1', face: 'data:image/png;base64,AA', name: 'Opus 5.6', text: '在读' };
const a: WallCard = { id: 1, title: '修 `board ls` 的顺序' };
const b: WallCard = { id: 2, title: '在做的卡', who };
const RECT = { left: 10, top: 20, width: 800, height: 180 };

/** 待办、进行中、待审核三列 */
const cols = (todo: WallCard[], doing: WallCard[], review: WallCard[] = []): WallColumn[] => [
  { status: status('todo', { name: '待办', claim: true }), count: todo.length, cards: todo },
  { status: status('doing', { name: '进行中', color: 'doing', lock: true }), count: doing.length, cards: doing },
  { status: status('review', { name: '待审核', color: '#A855F7' }), count: review.length + 30, cards: review },
];
const draw = (columns: WallColumn[], lit: string | null = null) => act(() => root.render(<Wall rect={RECT} columns={columns} lit={lit} onHover={onHover} onOpen={onOpen} />));

const section = (key: string) => host.querySelector<HTMLElement>(`[data-col="${key}"]`)!;
const cardEl = (id: number) => host.querySelector<HTMLButtonElement>(`[data-card="${id}"]`)!;
const ghosts = () => [...document.querySelectorAll<HTMLElement>('.of-fly')];
/** React 的 onPointerEnter / Leave 由 pointerover / out 合成 */
const pointer = (el: Element, type: 'pointerover' | 'pointerout') => act(() => void el.dispatchEvent(new MouseEvent(type, { bubbles: true })));

beforeEach(() => {
  anims = [];
  onHover.mockReset();
  onOpen.mockReset();
  // jsdom 没有 Web Animations
  HTMLElement.prototype.animate = function () {
    const x: FakeAnim = { onfinish: null, cancel: vi.fn() };
    anims.push(x);
    return x as unknown as Animation;
  };
  host = document.createElement('div');
  document.body.appendChild(host);
  root = createRoot(host);
});
afterEach(() => {
  act(() => root.unmount());
  host.remove();
  delete (HTMLElement.prototype as { animate?: unknown }).animate;
  delete document.documentElement.dataset.motion;
});

describe('墙上的白板', () => {
  it('锁定状态宽一些、放两排；没有卡的状态只占标题；标题写名称和总数，用状态色', () => {
    draw(cols([a], [b]));
    expect(section('todo').className).toBe('');
    expect(section('doing').className).toBe('is-doing');
    expect(section('review').className).toBe('is-empty');
    expect([...host.querySelectorAll('h3')].map(h => h.textContent)).toEqual(['待办1', '进行中1', '待审核30']);
    expect(section('doing').style.getPropertyValue('--c')).toBe('var(--c-doing)');
    expect(section('review').style.getPropertyValue('--c')).toBe('#A855F7');
    const wall = host.querySelector<HTMLElement>('.of-wall')!;
    expect([wall.style.left, wall.style.top, wall.style.width, wall.style.height]).toEqual(['10px', '20px', '800px', '180px']);
  });

  it('没人做的卡写编号和标题（去掉反引号）；有人做的贴头像、写在做什么，出错的用警示色', () => {
    draw(cols([a], [b, { id: 3, title: '崩了', who: { ...who, key: 's:2', text: '异常退出', bad: true } }]));
    expect(cardEl(1).textContent).toBe('#1修 board ls 的顺序');
    expect(cardEl(1).title).toBe('修 board ls 的顺序');
    expect(cardEl(1).querySelector('img')).toBeNull();
    expect(cardEl(1).classList.contains('has-who')).toBe(false);
    expect(cardEl(2).classList.contains('has-who')).toBe(true);
    expect(cardEl(2).querySelector('img')?.getAttribute('src')).toBe(who.face);
    expect(cardEl(2).querySelector('img')?.alt).toBe('Opus 5.6');
    expect(cardEl(2).querySelector('em')?.textContent).toBe('在读');
    expect(cardEl(2).querySelector('em')?.className).toBe('');
    expect(cardEl(3).querySelector('em')?.className).toBe('is-bad');
  });

  it('点一下打开卡片；是原生按钮，回车同样打开', () => {
    draw(cols([a], [b]));
    act(() => cardEl(2).click());
    expect(onOpen).toHaveBeenCalledWith(2);
    expect(cardEl(2).tagName).toBe('BUTTON');
    expect(cardEl(2).type).toBe('button');
  });

  it('指着有人做的卡：报出是谁，离开时清掉；没人做的卡不报', () => {
    draw(cols([a], [b]));
    pointer(cardEl(1), 'pointerover');
    expect(onHover).not.toHaveBeenCalled();
    pointer(cardEl(1), 'pointerout');
    onHover.mockReset();
    pointer(cardEl(2), 'pointerover');
    expect(onHover.mock.calls).toEqual([['s:1']]);
    pointer(cardEl(2), 'pointerout');
    expect(onHover.mock.calls).toEqual([['s:1'], [null]]);
  });

  it('指着的卡被移走、换了人做：没有离开事件也要报', () => {
    draw(cols([], [b]));
    pointer(cardEl(2), 'pointerover');
    onHover.mockReset();
    draw(cols([], [{ ...b, who: { ...who, key: 's:9' } }]));
    expect(onHover.mock.calls).toEqual([['s:9']]);
    draw(cols([], []));
    expect(onHover.mock.calls).toEqual([['s:9'], [null]]);
  });

  it('lit：这个人的卡亮起来，别的不亮', () => {
    draw(cols([a], [b]), 's:1');
    expect(cardEl(2).classList.contains('is-on')).toBe(true);
    expect(cardEl(1).classList.contains('is-on')).toBe(false);
    draw(cols([a], [b]), null);
    expect(cardEl(2).classList.contains('is-on')).toBe(false);
  });
});

describe('换列时飞过去', () => {
  it('只有一张残影，真卡片先藏着；飞完残影收走、卡片露出来', () => {
    draw(cols([a], [b]));
    expect(ghosts()).toHaveLength(0);
    draw(cols([], [a, b]));
    expect(ghosts()).toHaveLength(1);
    const g = ghosts()[0];
    expect(g.hasAttribute('data-card')).toBe(false);
    expect(g.getAttribute('aria-hidden')).toBe('true');
    expect(g.tabIndex).toBe(-1);
    expect(g.style.getPropertyValue('--c')).toBe('var(--c-doing)');
    expect(cardEl(1).style.visibility).toBe('hidden');
    act(() => anims[0].onfinish!());
    expect(ghosts()).toHaveLength(0);
    expect(cardEl(1).style.visibility).toBe('');
  });

  it('飞的时候重画（悬停、别的卡变了）：不再多出一张，也不打断', () => {
    draw(cols([a], [b]));
    draw(cols([], [a, b]));
    draw(cols([], [a, b]), 's:1');
    draw(cols([{ id: 7, title: '新来的' }], [a, b]));
    expect(ghosts()).toHaveLength(1);
    expect(anims).toHaveLength(1);
    expect(anims[0].cancel).not.toHaveBeenCalled();
    expect(cardEl(1).style.visibility).toBe('hidden');
  });

  it('飞的时候又换了列：前一张残影收走，只剩新的一张', () => {
    draw(cols([a], [b]));
    draw(cols([], [a, b]));
    draw(cols([], [b], [a]));
    expect(anims[0].cancel).toHaveBeenCalled();
    expect(ghosts()).toHaveLength(1);
    act(() => anims[1].onfinish!());
    expect(ghosts()).toHaveLength(0);
    expect(cardEl(1).style.visibility).toBe('');
  });

  it('飞的时候卡从墙上消失、组件卸载：残影收走，动画取消', () => {
    draw(cols([a], [b]));
    draw(cols([], [a, b]));
    draw(cols([], [b]));
    expect(ghosts()).toHaveLength(0);
    expect(anims[0].cancel).toHaveBeenCalled();
    draw(cols([b], []));
    expect(ghosts()).toHaveLength(1);
    act(() => root.render(null));
    expect(ghosts()).toHaveLength(0);
    expect(anims[1].cancel).toHaveBeenCalled();
  });

  it('原来的位置滚出了可见区：从那一列的边缘飞出', () => {
    // 墙在 (0, 0)、高 180；每一列的可见区是 30–180；卡片高 40，待办那张在 400（要往下滚才看得到）
    const box = (top: number, height: number, left = 0, width = 100) => ({ left, top, width, height, right: left + width, bottom: top + height }) as DOMRect;
    const spy = vi.spyOn(HTMLElement.prototype, 'getBoundingClientRect').mockImplementation(function (this: HTMLElement) {
      if (this.dataset.card) return this.closest('[data-col="todo"]') ? box(400, 40) : box(30, 40, 200);
      return this.classList.contains('of-list') ? box(30, 150) : box(0, 180, 0, 800);
    });
    draw(cols([a], [b]));
    draw(cols([], [a, b]));
    expect(ghosts()[0].style.top).toBe('140px');
    expect(ghosts()[0].style.left).toBe('0px');
    spy.mockRestore();
  });

  it('减弱动效时不飞，直接到位', () => {
    document.documentElement.dataset.motion = 'reduced';
    draw(cols([a], [b]));
    draw(cols([], [a, b]));
    expect(ghosts()).toHaveLength(0);
    expect(anims).toHaveLength(0);
    expect(cardEl(1).style.visibility).toBe('');
  });
});
