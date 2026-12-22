/* 20 间主题房间和随机挑一间 */
import { describe, expect, it } from 'vitest';
import { makePlan } from './plan';
import { pickRoom, ROOMS, roomProps } from './rooms';

describe('ROOMS', () => {
  it('20 间，名字不重复', () => {
    expect(ROOMS).toHaveLength(20);
    expect(new Set(ROOMS.map(r => r.name)).size).toBe(20);
  });

  it('补空地用的位置每间都配了东西（plan.ts 的 BACK、FREE）', () => {
    for (const R of ROOMS) for (const k of ['a', 'b', 'c', 'd', 'f', 'h', 'j', 'k', 'm'] as const) expect(R.items[k], `${R.name} ${k}`).toBeTruthy();
  });

  it('摆件都画得出来，没有写错名字的', () => {
    const plan = makePlan([{ id: 1, name: 'a', seats: 4 }, { id: 2, name: 'b', seats: 6 }], [{ id: 1 }]);
    const g = { fillStyle: '', fillRect() {} } as unknown as CanvasRenderingContext2D;
    for (const R of ROOMS) for (const p of roomProps(R, plan)) p.draw(g, false, 1);
  });
});

describe('pickRoom', () => {
  it('不和上一间相同，每间都能抽到', () => {
    for (let last = 0; last < ROOMS.length; last++) {
      const got = new Set(Array.from({ length: 400 }, (_, i) => pickRoom(last, () => i / 400)));
      expect(got.has(last)).toBe(false);
      expect(got.size).toBe(19);
    }
    expect(new Set(Array.from({ length: 400 }, (_, i) => pickRoom(null, () => i / 400))).size).toBe(20);
  });

  it('连着开很多次，相邻两次都不同', () => {
    let last: number | null = null;
    for (let i = 0; i < 500; i++) {
      const next = pickRoom(last);
      expect(next).not.toBe(last);
      expect(ROOMS[next]).toBeTruthy();
      last = next;
    }
  });
});
