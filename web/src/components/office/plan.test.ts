/* 摆法和路线：任意机器、团队组合下，东西不重叠、都在画面里，走路不穿过工位、墙和台子 */
import { describe, expect, it } from 'vitest';
import type { OfficeHost } from './model';
import { DESK_R, DOOR_R, exists, FLOOR, FOOT_R, FRONT, FRONT_END, HALL, ITEM_R, LANE, LEAD_R, makePlan, QUEUE, route, same, SOFA_R, spot, TRAY_R, WALL_R, type Place, type Plan, type Pt } from './plan';

const hosts = (...seats: number[]): OfficeHost[] => seats.map((n, i) => ({ id: i + 1, name: `h${i + 1}`, seats: n }));
const teams = (n: number) => Array.from({ length: n }, (_, i) => ({ id: 100 + i }));

interface Rect { x1: number; y1: number; x2: number; y2: number; what: string; seat?: string }
const at = (what: string, p: Pt, r: number, up: number, down: number): Rect => ({ what, x1: p.x - r, x2: p.x + r, y1: p.y - up, y2: p.y + down });
const hit = (a: Rect, b: Rect) => a.x1 < b.x2 && b.x1 < a.x2 && a.y1 < b.y2 && b.y1 < a.y2;

/** 占地方的东西：桌子连椅子、摆件的底座、沙发、台子 */
const things = (p: Plan): Rect[] => [
  ...p.rooms.flatMap(r => r.seats.flatMap((s, i) => [{ ...at(`工位 ${r.host}-${i}`, s, DESK_R, 32, 6), seat: `${r.host}-${i}` }])),
  ...p.leads.map(l => at(`主控台 ${l.team}`, l, LEAD_R, 32, 6)),
  ...p.slots.map(s => at(`摆件 ${s.key} (${s.x},${s.y})`, s, ITEM_R, 4, 1)),
  ...p.sofas.map(s => at(`沙发 (${s.x},${s.y})`, s, SOFA_R, 19, 3)),
  ...[p.review, p.human].map(q => at(`台子 ${q.x}`, { x: q.x, y: q.y - 40 }, TRAY_R, 20, 2)),
];
const walls = (p: Plan): Rect[] => {
  const out: Rect[] = p.rooms.slice(1).map(r => ({ what: `隔墙 ${r.x0}`, x1: r.x0 - WALL_R, x2: r.x0 + WALL_R, y1: FLOOR, y2: HALL }));
  let x = 0;
  for (const a of [...p.rooms.flatMap(r => r.aisles), p.W + DOOR_R]) {
    out.push({ what: `前墙 ${x}`, x1: x, x2: a - DOOR_R, y1: FRONT, y2: FRONT_END });
    x = a + DOOR_R;
  }
  return out;
};
const places = (p: Plan): Place[] => [
  { k: 'door' },
  { k: 'review' },
  { k: 'human' },
  ...p.queue.map((_, i): Place => ({ k: 'queue', i })),
  ...p.leads.filter(l => l.team !== null).flatMap((l): Place[] => [{ k: 'desk', team: l.team!, side: 0 }, { k: 'desk', team: l.team!, side: 1 }]),
  ...p.rooms.flatMap(r => r.seats.map((_, i): Place => ({ k: 'seat', host: r.host!, i }))),
];

function checkLayout(p: Plan) {
  const all = things(p);
  const bad: string[] = [];
  all.forEach((a, i) => {
    if (a.x1 < 0 || a.x2 > p.W || a.y1 < FLOOR || a.y2 > p.H) bad.push(`${a.what} 出了画面`);
    for (const b of all.slice(i + 1)) if (hit(a, b)) bad.push(`${a.what} 和 ${b.what} 重叠`);
    // 摆件按最宽的留了位置，底座本身窄一些，允许贴着墙
    const thin = a.what.startsWith('摆件') ? { ...a, x1: a.x1 + 3, x2: a.x2 - 3 } : a;
    for (const w of walls(p)) if (hit(thin, w)) bad.push(`${a.what} 压着${w.what}`);
  });
  for (const w of walls(p)) if (w.x2 <= w.x1) bad.push(`${w.what} 的门洞连在一起了`);
  expect(bad).toEqual([]);
}

/** 走过的地方：脚底扫过的长条。每一段都要是横的或竖的 */
function swept(from: Pt, path: Pt[], bad: string[]): Rect[] {
  const out: Rect[] = [];
  let a = from;
  for (const b of path) {
    if (a.x !== b.x && a.y !== b.y) bad.push(`(${a.x},${a.y}) → (${b.x},${b.y}) 斜着走`);
    out.push({ what: '', x1: Math.min(a.x, b.x) - FOOT_R, x2: Math.max(a.x, b.x) + FOOT_R, y1: Math.min(a.y, b.y) - 2, y2: Math.max(a.y, b.y) + 1 });
    a = b;
  }
  return out;
}
/** 走错的地方。要检查几十万条路线：这里只收集，一种组合断言一次（逐条断言要十几秒） */
function routeFaults(p: Plan, from: Pt, to: Pt, own: string[], solid: Rect[]): string[] {
  const at = `(${from.x},${from.y}) → (${to.x},${to.y})`;
  const bad: string[] = [];
  const path = route(p, from, to);
  const end = path.at(-1) ?? from;
  if (end.x !== to.x || end.y !== to.y) bad.push(`${at} 停在了 (${end.x},${end.y})`);
  for (const s of swept(from, path, bad)) {
    if (s.x1 < 0 || s.x2 > p.W || s.y2 > p.H) bad.push(`${at} 走出了画面`);
    for (const r of solid) if (hit(s, r) && !(r.seat && own.includes(r.seat))) bad.push(`${at} 穿过${r.what}`);
  }
  return bad;
}
const seatOf = (a: Place) => (a.k === 'seat' ? [`${a.host}-${a.i}`] : []);

/** 固定种子的伪随机 */
const lcg = (seed: number) => () => (seed = (seed * 1103515245 + 12345) % 2147483648) / 2147483648;
function combos(): [number[], number][] {
  const out: [number[], number][] = [[[], 0], [[], 2], [[4, 6], 1], [[8, 8, 4], 2], [[2], 1], [[12, 1, 20], 4], [Array(8).fill(8), 4], [Array(8).fill(1), 0]];
  for (let a = 1; a <= 9; a++) for (let t = 0; t <= 4; t++) out.push([[a], t]);
  for (let a = 1; a <= 8; a++) for (let b = 1; b <= 8; b++) out.push([[a, b], (a + b) % 5]);
  const r = lcg(7);
  for (let i = 0; i < 150; i++) out.push([Array.from({ length: 3 + Math.floor(r() * 6) }, () => 1 + Math.floor(r() * 8)), Math.floor(r() * 5)]);
  return out;
}

describe('摆法', () => {
  it('mac 4 位、mini 6 位、一个团队：和原型一样', () => {
    const p = makePlan(hosts(4, 6), teams(1));
    expect([p.W, p.H]).toEqual([540, 394]);
    expect(p.wall).toEqual({ x: 50, y: 7, w: 440, h: 84 });
    expect(p.rooms.map(r => r.seats.map(s => [s.x, s.y]))).toEqual([
      [[62, 178], [148, 178], [62, 254], [148, 254]],
      [[262, 178], [366, 178], [470, 178], [262, 254], [366, 254], [470, 254]],
    ]);
    expect(p.rooms.map(r => r.aisles)).toEqual([[105], [314, 418]]);
    expect(p.rooms[1].aisleOf).toEqual([314, 418, 418, 314, 418, 418]);
    expect(p.leads).toEqual([{ team: 100, x: 292, y: 348 }]);
    expect(spot(p, { k: 'desk', team: 100, side: 0 })).toEqual({ x: 346, y: 356 });
    expect([p.door, p.review, p.human]).toEqual([{ x: 14, y: 350 }, { x: 498, y: 386 }, { x: 424, y: 386 }]);
    expect(p.queue.map(q => [q.x, q.y])).toEqual([[76, 356], [118, 356], [160, 356], [202, 374]]);
    expect(p.sofas).toEqual([{ x: 108, y: 385 }]);
    expect(Object.fromEntries(p.slots.map(s => [s.key, [s.x, s.y]]))).toEqual({
      a: [17, 130], b: [105, 127], c: [234, 127], d: [314, 127], e: [418, 127], f: [523, 130],
      g: [17, 262], h: [194, 262], j: [523, 262], k: [386, 326], l: [386, 390], m: [22, 390],
    });
    expect(p.plates.slice(0, 4)).toEqual([
      { kind: 'host', x: 44, w: 87, y: 270, host: 1 },
      { kind: 'host', x: 366, w: 68, y: 270, host: 2 },
      { kind: 'review', x: 498, y: 304 },
      { kind: 'human', x: 424, y: 304 },
    ]);
  });

  it('任意组合：工位、摆件、台子、墙互不重叠，都在画面里', () => {
    for (const [seats, t] of combos()) {
      const p = makePlan(hosts(...seats), teams(t));
      expect(p.rooms.map(r => r.seats.length), String(seats)).toEqual(seats.length ? seats : [0]);
      expect(p.W).toBeGreaterThanOrEqual(540);
      // 房间首尾相接，撑满整个宽度
      expect(p.rooms[0].x0).toBe(0);
      expect(p.rooms.at(-1)!.x1).toBe(p.W);
      p.rooms.slice(1).forEach((r, i) => expect(r.x0).toBe(p.rooms[i].x1));
      expect(p.leads.map(l => l.team)).toEqual(t ? teams(t).map(x => x.id) : [null]);
      expect(p.plates.filter(x => x.kind === 'host').map(x => x.host)).toEqual(seats.map((_, i) => i + 1));
      checkLayout(p);
    }
  });

  it('机器的牌子挂在自己那间的前墙上，按最宽算也不挡门、不出房间、不压主控的名牌', () => {
    for (const [seats, t] of combos()) {
      const p = makePlan(hosts(...seats), teams(t));
      for (const x of p.plates.filter(q => q.kind === 'host')) {
        const r = p.rooms.find(q => q.host === x.host)!;
        const [a, b] = [x.x - x.w! / 2, x.x + x.w! / 2];
        const at = `${seats} · ${t} 个团队 · 机器 ${x.host}`;
        // 取整差一格不算
        expect(a >= r.x0 - 1 && b <= r.x1 + 1, at).toBe(true);
        for (const d of r.aisles) expect(b <= d - DOOR_R + 1 || a >= d + DOOR_R - 1, at).toBe(true);
        for (const l of p.leads) expect(b <= l.x - 27 || a >= l.x + 27, at).toBe(true);
        expect(x.w, at).toBeGreaterThan(24);
      }
    }
  });

  it('8 个工位的房间中间那段墙很窄：牌子换到宽的一段，写得下机器名', () => {
    const p = makePlan(hosts(2, 6, 4, 8), teams(1));
    expect(p.plates.find(x => x.host === 4)!.w).toBeGreaterThanOrEqual(64);
  });

  it('工位数不对就报错', () => {
    expect(() => makePlan(hosts(0), [])).toThrow('工位数不对');
  });
});

describe('路线', () => {
  it('任意组合：从大门、各个地方互相走，不穿过工位、墙、摆件和台子', () => {
    for (const [seats, t] of combos()) {
      const p = makePlan(hosts(...seats), teams(t));
      const solid = [...things(p), ...walls(p)];
      const all = places(p);
      // 工位很多时不必两两都走：门厅的地方到所有工位，再加相邻的工位
      const hall = all.filter(a => a.k !== 'seat');
      const desks = all.filter(a => a.k === 'seat');
      const pairs = [...hall.flatMap(a => all.map(b => [a, b])), ...desks.flatMap((a, i) => [...hall, desks[(i + 1) % desks.length], desks[(i * 7 + 3) % desks.length]].map(b => [a, b]))];
      expect(pairs.flatMap(([a, b]) => routeFaults(p, spot(p, a), spot(p, b), [...seatOf(a), ...seatOf(b)], solid)), `${seats} · ${t} 个团队`).toEqual([]);
    }
  });

  it('走到一半换目的地：从任何半路上的点出发都不穿墙', () => {
    for (const [seats, t] of [[[4, 6], 1], [[8, 8, 4], 2], [[1], 0], [[2, 5, 3], 3]] as [number[], number][]) {
      const p = makePlan(hosts(...seats), teams(t));
      const solid = [...things(p), ...walls(p)];
      const all = places(p);
      const bad: string[] = [];
      for (const a of all)
        for (const b of all) {
          let from = spot(p, a);
          for (const q of route(p, from, spot(p, b))) {
            const mid = { x: from.x + (q.x - from.x) * 0.37, y: from.y + (q.y - from.y) * 0.37 };
            for (const c of [all[0], all[1], all.at(-1)!, all[Math.floor(all.length / 2)]]) bad.push(...routeFaults(p, mid, spot(p, c), [...seatOf(a), ...seatOf(b), ...seatOf(c)], solid));
            from = q;
          }
        }
      expect(bad, `${seats} · ${t} 个团队`).toEqual([]);
    }
  });

  it('从工位出来：先到过道，再到门厅通道', () => {
    const p = makePlan(hosts(4, 6), teams(1));
    expect(route(p, p.rooms[1].seats[2], p.door)).toEqual([{ x: 418, y: 178 }, { x: 418, y: LANE }, { x: 14, y: LANE }, { x: 14, y: 350 }]);
    // 同一条过道的两个工位不绕到门厅
    expect(route(p, p.rooms[0].seats[0], p.rooms[0].seats[3])).toEqual([{ x: 105, y: 178 }, { x: 105, y: 254 }, { x: 148, y: 254 }]);
    // 已经在那里
    expect(route(p, p.door, p.door)).toEqual([]);
  });
});

it('地方：摆法变小后不在了的能认出来', () => {
  const p = makePlan(hosts(4), []);
  expect(exists(p, { k: 'seat', host: 1, i: 3 })).toBe(true);
  expect(exists(p, { k: 'seat', host: 1, i: 4 })).toBe(false);
  expect(exists(p, { k: 'seat', host: 2, i: 0 })).toBe(false);
  expect(exists(p, { k: 'desk', team: 1, side: 0 })).toBe(false);
  expect(() => spot(p, { k: 'lead', team: 1 })).toThrow('没有这个地方');
  expect(same({ k: 'desk', team: 1, side: 0 }, { k: 'desk', team: 1, side: 1 })).toBe(false);
  expect(p.queue).toHaveLength(QUEUE);
});
