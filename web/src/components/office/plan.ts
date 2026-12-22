/* ==========================================================================
   像素办公室的摆法和走路路线（default/main#775）。纯函数：只看机器的工位数和团队，不碰画布
   从上到下：后墙（挂白板）、每台机器一间房、前墙（过道处开门）、门厅
   - mac 4 位 + mini 6 位、一个团队时和选定的原型逐格相同；别的组合按同样的规矩排，房间不够宽就加宽整个画面
   - 走路只走三种地方：工位那一排 → 房间里的过道 → 门厅的横向通道，再竖着走到要去的点
   ========================================================================== */
import type { OfficeHost, OfficePlan } from './model';

export interface Pt { x: number; y: number }

/** 要去、所在的地方。摆法变了坐标会变，地方不变 */
export type Place =
  | { k: 'seat'; host: number; i: number }
  | { k: 'queue'; i: number }
  | { k: 'lead'; team: number }
  /** 主控台前面：成员交结果时站的位置，左右各一个 */
  | { k: 'desk'; team: number; side: 0 | 1 }
  | { k: 'door' }
  | { k: 'review' }
  | { k: 'human' };

/** 摆件的位置：每间主题房间给每个字母配了一件东西（rooms.ts 的 items） */
export type SlotKey = 'a' | 'b' | 'c' | 'd' | 'e' | 'f' | 'g' | 'h' | 'j' | 'k' | 'l' | 'm';
export interface Slot extends Pt { key: SlotKey }

export interface RoomBox {
  /** 没有机器时有一间空房间，host 为空 */
  host: number | null;
  /** 和隔壁共用一堵墙，墙的中线在 x0、x1 上；最外面两边是画面的边 */
  x0: number;
  x1: number;
  seats: Pt[];
  /** 过道的中线，前墙在这里开门 */
  aisles: number[];
  /** 第几个工位走哪条过道 */
  aisleOf: number[];
}

export interface LeadDesk extends Pt {
  /** 没有团队时放一张空的主控台 */
  team: number | null;
}

export interface Plan extends OfficePlan {
  rooms: RoomBox[];
  leads: LeadDesk[];
  queue: Pt[];
  door: Pt;
  /** 待审核、需要人处理：站的位置；台子在它们上方 40 格 */
  review: Pt;
  human: Pt;
  /** 两张台子之间的竖向通道：直着走上去会穿过台子 */
  between: number;
  slots: Slot[];
  sofas: Pt[];
}

/** 后墙为了挂白板加高的部分 */
const D = 44;
/** 房间地板从这里开始 */
export const FLOOR = 56 + D;
/** 前墙的上边、下边 */
export const FRONT = 224 + D;
export const FRONT_END = 242 + D;
/** 门厅地板从这里开始 */
export const HALL = 226 + D;
/** 门厅的横向通道 */
export const LANE = 250 + D;
/** 门洞、隔墙的一半宽 */
export const DOOR_R = 18;
export const WALL_R = 6;
/** 桌子（主控台宽一些）、地毯、沙发、台子的一半宽 */
export const DESK_R = 25;
export const LEAD_R = 33;
export const RUG_R = 68;
export const SOFA_R = 52;
export const TRAY_R = 21;
/** 摆件按这么宽留位置 */
export const ITEM_R = 15;
/** 走路的人脚下的一半宽 */
export const FOOT_R = 9;

const MIN_W = 540;
const H = 350 + D;
/** 两排工位的脚底；只有一排时放在中间 */
const ROWS = [134 + D, 210 + D];
const ONE_ROW = 172 + D;
/** 每个团队在门厅占的宽度 */
const TEAM_W = 144;
/** 门厅最多画几个排队的人 */
export const QUEUE = 4;

/** 一排 cols 个工位的房间：第一个工位离左边多远、工位间距、最后一个离右边多远。
    两列、三列的数取自原型；更多列时间距收紧一点，免得画面太宽、人变得太小 */
function sizes(cols: number) {
  if (cols === 1) return { first: 54, pitch: 0, end: 96 };
  if (cols === 2) return { first: 62, pitch: 86, end: 64 };
  return { first: 50, pitch: cols === 3 ? 104 : 90, end: 70 };
}
const colsOf = (seats: number) => Math.ceil(seats / 2);
function naturalWidth(seats: number): number {
  const c = colsOf(seats);
  const s = sizes(c);
  return s.first + s.pitch * (c - 1) + s.end;
}

function box(h: OfficeHost, x0: number, x1: number): RoomBox {
  const cols = colsOf(h.seats);
  const s = sizes(cols);
  const extra = x1 - x0 - naturalWidth(h.seats);
  // 房间比需要的宽：先把工位拉开一些，剩下的左右平分
  const pitch = s.pitch + (cols > 1 ? Math.min(60, Math.floor(extra / cols)) : 0);
  const first = x0 + s.first + Math.floor((extra - (pitch - s.pitch) * (cols - 1)) / 2);
  const xs = Array.from({ length: cols }, (_, i) => first + pitch * i);
  // 相邻两列共用中间的过道；只有一列时过道在右边
  const aisles = cols === 1 ? [first + 45] : xs.slice(1).map(x => x - pitch / 2);
  const seats = Array.from({ length: h.seats }, (_, i) => ({ x: xs[i % cols], y: h.seats === 1 ? ONE_ROW : ROWS[Math.floor(i / cols)] }));
  return { host: h.id, x0, x1, seats, aisles, aisleOf: seats.map((_, i) => aisles[Math.min(i % cols, aisles.length - 1)]) };
}

/** 补进空地的摆件只用每间主题房间都配了的字母。a 不用：万圣夜的 a 是挂在墙角的蜘蛛网 */
const BACK: SlotKey[] = ['b', 'd', 'c', 'f'];
const FREE: SlotKey[] = ['h', 'k', 'j', 'm'];

/** 房间里的摆件：靠后墙一排，前墙内侧一排，都让开工位和过道 */
function roomSlots(r: RoomBox, i: number, W: number, slots: Slot[], sofas: Pt[]) {
  const odd = i % 2 === 1;
  const left = r.x0 === 0 ? 17 : r.x0 + 22;
  const right = r.x1 === W ? W - 17 : r.x1 - 18;
  const back: Slot[] = [{ x: left, y: (r.x0 === 0 ? 86 : 83) + D, key: r.x0 === 0 ? 'a' : 'c' }];
  // 过道尽头对着后墙的地方
  const ends: SlotKey[] = odd ? ['d', 'e', 'b'] : ['b', 'd', 'c'];
  if (r.host !== null) r.aisles.forEach((x, k) => back.push({ x, y: 83 + D, key: ends[k % 3] }));
  let n = i;
  if (r.x1 === W) back.push({ x: right, y: 86 + D, key: 'f' });
  // 靠隔墙的右上角：窄房间不放，最后一个工位右边有空才放
  else if (r.x1 - back[back.length - 1].x > 110) back.push({ x: right, y: 83 + D, key: BACK[n++ % BACK.length] });
  slots.push(...back);
  // 拉宽了的房间后墙会空出一大截：补上，但不躲在人的头后面
  const stops = [...back.map(s => s.x), ...(r.x1 === W ? [] : [r.x1])];
  stops.slice(1).forEach((x, k) => {
    const gap = x - stops[k];
    const more = Math.ceil(gap / 110) - 1;
    for (let j = 1; j <= more; j++) {
      const at = Math.round(stops[k] + (gap * j) / (more + 1));
      if (!r.seats.some(s => Math.abs(s.x - at) < DESK_R + ITEM_R - 5)) slots.push({ x: at, y: 83 + D, key: BACK[n++ % BACK.length] });
    }
  });

  // 前墙内侧：工位和过道以外的空地
  const y = 218 + D;
  const from = Math.min(r.x1, ...r.seats.map(s => s.x - DESK_R));
  const to = Math.max(r.x0, ...r.seats.map(s => s.x + DESK_R), ...r.aisles.map(x => x + DOOR_R - 3));
  const spans: [number, number, SlotKey][] = r.host === null
    ? [[r.x0, r.aisles[0] - DOOR_R, 'g'], [r.aisles[0] + DOOR_R, r.x1, 'j']]
    : [[r.x0, from, odd ? 'm' : 'g'], [to, r.x1, r.x1 === W ? 'j' : 'h']];
  spans.forEach(([a, b, key], side) => {
    const x = side ? right : left;
    if (side ? x - ITEM_R < a : x + ITEM_R > b) return;
    slots.push({ x, y, key });
    // 还剩一大块：摆一张沙发当休息角，两边放点东西
    const [u, v] = side ? [a, x - ITEM_R] : [x + ITEM_R, b];
    if (v - u < SOFA_R * 2 + 16) return;
    const c = Math.round((u + v) / 2);
    sofas.push({ x: c, y: ONE_ROW + 4 });
    if (v - u >= SOFA_R * 2 + ITEM_R * 4 + 16)
      for (const s of [-1, 1]) slots.push({ x: c + s * (SOFA_R + ITEM_R + 4), y: ONE_ROW + 4, key: FREE[n++ % FREE.length] });
  });
}

/** 主控头顶的名牌和前墙一样高，左右各占这么宽 */
const LEAD_TAG_R = 28;
/** 牌子至少要这么宽才写得下一般的机器名 */
const PLATE_MIN = 64;

/** 机器名的牌子挂在中间那段前墙上，不挡门；那里太窄（工位多、门多）、或者被主控的名牌占了时，换到空得最宽的一段 */
function hostPlate(r: RoomBox, W: number, leads: LeadDesk[]): { x: number; w: number } {
  const edges = [r.x0 === 0 ? 0 : r.x0 + WALL_R, ...r.aisles.flatMap(x => [x - DOOR_R, x + DOOR_R]), r.x1 === W ? W : r.x1 - WALL_R];
  const walls = Array.from({ length: edges.length / 2 }, (_, i) => [edges[i * 2], edges[i * 2 + 1]]);
  const free = walls.map(([a, b]) => {
    // 主控从左到右排，一个个切掉
    const parts: number[][] = [];
    let at = a;
    for (const l of leads) {
      if (l.x + LEAD_TAG_R <= at || l.x - LEAD_TAG_R >= b) continue;
      if (l.x - LEAD_TAG_R > at) parts.push([at, l.x - LEAD_TAG_R]);
      at = l.x + LEAD_TAG_R;
    }
    if (at < b) parts.push([at, b]);
    return parts;
  });
  const mid = Math.floor(r.aisles.length / 2);
  const whole = free[mid].length === 1 && free[mid][0][0] === walls[mid][0] && free[mid][0][1] === walls[mid][1];
  const [a, b] = whole && walls[mid][1] - walls[mid][0] >= PLATE_MIN ? walls[mid] : free.flat().reduce((m, q) => (q[1] - q[0] > m[1] - m[0] ? q : m));
  return { x: Math.round((a + b) / 2), w: Math.floor(b - a) };
}

export function makePlan(hosts: OfficeHost[], teams: { id: number }[]): Plan {
  for (const h of hosts) if (!Number.isInteger(h.seats) || h.seats < 1) throw new Error(`机器 ${h.name} 的工位数不对：${h.seats}`);
  const nat = hosts.map(h => naturalWidth(h.seats));
  const sum = nat.reduce((a, b) => a + b, 0);
  const desks = Math.max(1, teams.length);
  const W = Math.max(MIN_W, sum, MIN_W + TEAM_W * (desks - 1));

  let acc = 0;
  const cuts = [0, ...nat.map(n => Math.round(((acc += n) * W) / sum))];
  const rooms = hosts.length ? hosts.map((h, i) => box(h, cuts[i], cuts[i + 1])) : [{ host: null, x0: 0, x1: W, seats: [], aisles: [W / 2], aisleOf: [] }];

  // 门厅：左边大门、排队的地方和沙发，右边两张台子，中间平分给各个主控台
  const y = 304 + D;
  const hall: [number, number] = [220, W - 176];
  const step = (hall[1] - hall[0]) / desks;
  const leads: LeadDesk[] = Array.from({ length: desks }, (_, i) => ({ team: teams[i]?.id ?? null, x: Math.round(hall[0] + step * (i + 0.5)), y }));

  const slots: Slot[] = [{ x: W - 154, y: 282 + D, key: 'k' }, { x: W - 154, y: 346 + D, key: 'l' }, { x: 22, y: 346 + D, key: 'm' }];
  const sofas: Pt[] = [{ x: 108, y: 341 + D }];
  rooms.forEach((r, i) => roomSlots(r, i, W, slots, sofas));
  // 画面加宽以后主控台两边会空出来
  const rugs = leads.map(l => [l.x - RUG_R, l.x + RUG_R]);
  const stops = [[0, 216], ...rugs, [W - 172, W]];
  let n = 0;
  stops.slice(1).forEach(([b], k) => {
    const a = stops[k][1];
    const c = Math.round((a + b) / 2);
    const w = b - a;
    if (w >= SOFA_R * 2 + 16) sofas.push({ x: c, y: 341 + D });
    else if (w >= ITEM_R * 2 + 8) slots.push({ x: c, y: 282 + D, key: FREE[n++ % FREE.length] }, { x: c, y: 346 + D, key: FREE[n++ % FREE.length] });
    if (w >= SOFA_R * 2 + ITEM_R * 4 + 16) for (const s of [-1, 1]) slots.push({ x: c + s * (SOFA_R + ITEM_R + 4), y: 341 + D, key: FREE[n++ % FREE.length] });
  });

  return {
    W,
    H,
    wall: { x: 50, y: 7, w: W - 100, h: 84 },
    plates: [
      ...rooms.filter(r => r.host !== null).map(r => ({ kind: 'host' as const, ...hostPlate(r, W, leads), y: HALL, host: r.host! })),
      { kind: 'review', x: W - 42, y: 260 + D },
      { kind: 'human', x: W - 116, y: 260 + D },
      { kind: 'queue', x: 202, y: 334 + D },
    ],
    rooms,
    leads,
    door: { x: 14, y: 306 + D },
    queue: [{ x: 76, y: 312 + D }, { x: 118, y: 312 + D }, { x: 160, y: 312 + D }, { x: 202, y: 330 + D }],
    review: { x: W - 42, y: 342 + D },
    human: { x: W - 116, y: 342 + D },
    between: W - 79,
    slots,
    sofas,
  };
}

/* ---------------- 路线 ---------------- */

const seatRoom = (p: Plan, host: number) => p.rooms.find(r => r.host === host);

/** 摆法变了以后这个地方还在不在 */
export function exists(p: Plan, a: Place): boolean {
  if (a.k === 'seat') return a.i < (seatRoom(p, a.host)?.seats.length ?? 0);
  if (a.k === 'lead' || a.k === 'desk') return p.leads.some(l => l.team === a.team);
  return true;
}

export function spot(p: Plan, a: Place): Pt {
  if (!exists(p, a)) throw new Error(`这间办公室里没有这个地方：${JSON.stringify(a)}`);
  switch (a.k) {
    case 'seat': return seatRoom(p, a.host)!.seats[a.i];
    case 'queue': return p.queue[a.i];
    case 'lead': return p.leads.find(l => l.team === a.team)!;
    case 'desk': {
      const l = p.leads.find(q => q.team === a.team)!;
      return { x: l.x + (a.side ? -54 : 54), y: 312 + D };
    }
    default: return p[a.k];
  }
}

export const same = (a: Place | null, b: Place | null) =>
  a === b || (!!a && !!b && a.k === b.k && ['host', 'i', 'team', 'side'].every(k => (a as Record<string, unknown>)[k] === (b as Record<string, unknown>)[k]));

/** 从一个点走到门厅通道要经过的点。人可能正走在半路上（换了目的地），所以按坐标判断在哪一段 */
function access(p: Plan, a: Pt): Pt[] {
  if (a.y === LANE) return [];
  const out: Pt[] = [];
  let x = a.x;
  const r = a.y < LANE ? p.rooms.find(q => a.x >= q.x0 && a.x < q.x1) : undefined;
  if (r && !r.aisles.includes(a.x)) {
    // 在工位那一排：先横着走到这个工位的过道
    const row = r.seats.map((s, i) => ({ d: Math.abs(s.x - a.x), y: s.y, x: r.aisleOf[i] })).filter(s => s.y === a.y);
    x = row.sort((s, t) => s.d - t.d)[0].x;
  } else if (!r && a.y === p.review.y && a.x >= p.human.x) x = p.between;
  if (x !== a.x) out.push({ x, y: a.y });
  out.push({ x, y: LANE });
  return out;
}

/** 从 from 走到 to 依次经过的点（不含 from） */
export function route(p: Plan, from: Pt, to: Pt): Pt[] {
  const a = access(p, from);
  const b = access(p, to);
  // 同一条过道、两张台子之间：不用先回到通道再折返
  while (a.length && b.length && a[a.length - 1].x === b[b.length - 1].x && a[a.length - 1].y === b[b.length - 1].y) {
    a.pop();
    b.pop();
  }
  // 门厅里排队往前挪：沿着排队的那一排过去，不用回到通道（斜着走会踩到沙发）
  const inLine = (q: Pt) => q.y > LANE && q.x >= p.queue[0].x && q.x <= p.queue[QUEUE - 1].x;
  const row = p.queue[0].y;
  const mid = inLine(from) && inLine(to) ? [{ x: from.x, y: row }, { x: to.x, y: row }] : [...a, ...b.reverse()];
  return [...mid, { x: to.x, y: to.y }].filter((q, i, all) => {
    const was = i ? all[i - 1] : from;
    return q.x !== was.x || q.y !== was.y;
  });
}
