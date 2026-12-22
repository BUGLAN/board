/* ==========================================================================
   20 间主题办公室（default/main#775）：墙、地板、窗外、摆件、桌椅和飘着的东西。位置都由 plan.ts 算，这里只管长什么样
   颜色只写白天的；晚上自动压暗，'!' 开头的是会发光的，晚上不变
   ========================================================================== */
import { DESK_R, DOOR_R, FLOOR, FRONT, FRONT_END, HALL, LEAD_R, RUG_R, SOFA_R, TRAY_R, WALL_R, type Plan, type SlotKey } from './plan';

/** 跟人一起按前后排序画的东西：y 是脚底 */
export interface Prop { y: number; draw: (g: CanvasRenderingContext2D, night: boolean, t: number) => void }

type G = CanvasRenderingContext2D;
export type P = (x: number, y: number, w: number, h: number, c: string) => void;

const mixed = new Map<string, string>();
function dark(c: string): string {
  let v = mixed.get(c);
  if (!v) {
    const n = parseInt(c.slice(1), 16);
    const k = 0.52;
    const m = [(n >> 16) & 255, (n >> 8) & 255, n & 255].map((q, i) => Math.round(q * (1 - k) + [22, 24, 62][i] * k));
    v = `rgb(${m.join(',')})`;
    mixed.set(c, v);
  }
  return v;
}
export const painter = (g: G, night: boolean): P => (x, y, w, h, c) => {
  g.fillStyle = c[0] === '!' ? c.slice(1) : night && c.length === 7 ? dark(c) : c;
  g.fillRect(Math.round(x), Math.round(y), Math.round(w), Math.round(h));
};

/* ---------------- 地板 ---------------- */
type Fill = (p: P, x: number, y: number, w: number, h: number) => void;
const cut = (p: P, X: number, Y: number, W: number, H: number): P => (x, y, w, h, c) => {
  const x1 = Math.max(X, x);
  const y1 = Math.max(Y, y);
  const x2 = Math.min(X + W, x + w);
  const y2 = Math.min(Y + H, y + h);
  if (x2 > x1 && y2 > y1) p(x1, y1, x2 - x1, y2 - y1, c);
};
const F = {
  wood: (a: string, b: string, step = 10): Fill => (p, x, y, w, h) => {
    const q = cut(p, x, y, w, h);
    q(x, y, w, h, a);
    for (let j = 0; j * step < h; j++) {
      q(x, y + j * step, w, 1, b);
      for (let i = ((j * 67) % 130) + 10; i < w; i += 130) q(x + i, y + j * step, 1, step, b);
    }
  },
  tiles: (a: string, b: string, s = 16): Fill => (p, x, y, w, h) => {
    const q = cut(p, x, y, w, h);
    q(x, y, w, h, a);
    for (let j = 0; j * s < h; j++) for (let i = j % 2; i * s < w; i += 2) q(x + i * s, y + j * s, s, s, b);
  },
  tatami: (a: string, b: string, e: string): Fill => (p, x, y, w, h) => {
    const q = cut(p, x, y, w, h);
    q(x, y, w, h, a);
    for (let j = 0; j * 2 < h; j++) q(x, y + j * 2, w, 1, b);
    for (let j = 0; j * 34 < h; j++) {
      q(x, y + j * 34, w, 2, e);
      for (let i = (j % 2) * 34; i < w; i += 68) q(x + i, y + j * 34, 2, 34, e);
    }
  },
  /** 方石板：不错缝（错缝会看成竖着的砖墙），深浅不一，偶尔两块连成一块 */
  stone: (a: string, b: string, c: string): Fill => (p, x, y, w, h) => {
    const q = cut(p, x, y, w, h);
    q(x, y, w, h, b);
    const s = 19;
    for (let j = 0; j * s < h; j++)
      for (let i = 0; i * s < w; i++) {
        const k = (i * 7 + j * 13 + i * j) % 9;
        q(x + i * s, y + j * s, k === 4 ? s : s - 1, k === 7 ? s : s - 1, k < 3 ? c : a);
        if (k === 1) q(x + i * s + 5, y + j * s + 6, 5, 1, b);
        if (k === 5) q(x + i * s + 10, y + j * s + 11, 1, 4, b);
      }
  },
  metal: (a: string, b: string, l: string): Fill => (p, x, y, w, h) => {
    const q = cut(p, x, y, w, h);
    q(x, y, w, h, a);
    for (let j = 0; j * 28 < h; j++)
      for (let i = 0; i * 40 < w; i++) {
        q(x + i * 40, y + j * 28, 40, 1, b);
        q(x + i * 40, y + j * 28, 1, 28, b);
        q(x + i * 40 + 3, y + j * 28 + 3, 2, 2, b);
        q(x + i * 40 + 35, y + j * 28 + 23, 2, 2, b);
        if ((i + j * 2) % 5 === 0) q(x + i * 40 + 12, y + j * 28 + 13, 16, 2, l);
      }
  },
  grid: (a: string, l: string): Fill => (p, x, y, w, h) => {
    p(x, y, w, h, a);
    for (let j = 0; j * 17 < h; j++) p(x, y + j * 17, w, 1, l);
    for (let i = 0; i * 17 < w; i++) p(x + i * 17, y, 1, h, l);
  },
  /** 沙、草、雪、云：底色加散点 */
  soft: (a: string, b: string, c: string): Fill => (p, x, y, w, h) => {
    const q = cut(p, x, y, w, h);
    q(x, y, w, h, a);
    for (let i = 0; i < (w * h) / 130; i++) {
      const u = (i * 73.7) % w;
      const v = (i * 41.3 + ((i * i) % 17)) % h;
      q(x + u, y + v, 3, 1, i % 3 ? b : c);
      if (i % 4 === 0) q(x + u + 1, y + v - 1, 1, 1, i % 3 ? b : c);
    }
  },
  carpet: (a: string, b: string, c: string): Fill => (p, x, y, w, h) => {
    const q = cut(p, x, y, w, h);
    q(x, y, w, h, a);
    for (let j = 0; j * 20 < h; j++)
      for (let i = 0; i * 24 < w; i++) {
        const X = x + i * 24 + (j % 2) * 12 + 6;
        const Y = y + j * 20 + 6;
        q(X - 1, Y - 3, 3, 7, b);
        q(X - 3, Y - 1, 7, 3, b);
        q(X, Y, 1, 1, c);
      }
  },
  marble: (a: string, b: string, c: string): Fill => (p, x, y, w, h) => {
    const q = cut(p, x, y, w, h);
    q(x, y, w, h, a);
    for (let j = 0; j * 30 < h; j++)
      for (let i = 0; i * 30 < w; i++) {
        q(x + i * 30, y + j * 30, 30, 1, b);
        q(x + i * 30, y + j * 30, 1, 30, b);
        for (let k = 0; k < 7; k++) q(x + i * 30 + 6 + k * 2, y + j * 30 + 8 + k + ((i + j) % 3) * 3, 3, 1, b);
        q(x + i * 30 - 2, y + j * 30 - 2, 5, 5, c);
      }
  },
};

/* ---------------- 墙 ---------------- */
const W = {
  plain: (a: string): Fill => (p, x, y, w, h) => p(x, y, w, h, a),
  stripe: (a: string, b: string, s = 12): Fill => (p, x, y, w, h) => {
    p(x, y, w, h, a);
    for (let i = 0; i < w; i += s * 2) p(x + i, y, Math.min(s, w - i), h, b);
  },
  brick: (a: string, b: string): Fill => (p, x, y, w, h) => {
    const q = cut(p, x, y, w, h);
    q(x, y, w, h, a);
    for (let j = 0; j * 7 < h; j++) {
      q(x, y + j * 7, w, 1, b);
      for (let i = (j % 2) * 8; i < w; i += 16) q(x + i, y + j * 7, 1, 7, b);
    }
  },
  panel: (a: string, b: string, l?: string): Fill => (p, x, y, w, h) => {
    p(x, y, w, h, a);
    for (let i = 0; i < w; i += 45) {
      p(x + i, y, 2, h, b);
      p(x + i + 6, y + 8, 34, 1, b);
      p(x + i + 6, y + h - 16, 34, 1, b);
      if (l) p(x + i + 20, y + h - 13, 8, 2, l);
    }
  },
  shoji: (a: string, b: string): Fill => (p, x, y, w, h) => {
    p(x, y, w, h, a);
    for (let i = 0; i < w; i += 15) p(x + i, y, 1, h, b);
    for (let j = 6; j < h; j += 18) p(x, y + j, w, 1, b);
    for (let i = 0; i < w; i += 60) p(x + i, y, 3, h, b);
  },
  log: (a: string, b: string, c: string): Fill => (p, x, y, w, h) => {
    for (let j = 0; j < h; j += 12) {
      p(x, y + j, w, 12, a);
      p(x, y + j + 9, w, 3, b);
      p(x, y + j + 1, w, 2, c);
    }
  },
  dots: (a: string, b: string): Fill => (p, x, y, w, h) => {
    p(x, y, w, h, a);
    for (let j = 0; j * 10 < h - 6; j++) for (let i = 0; i * 14 < w; i++) p(x + i * 14 + (j % 2) * 7 + 3, y + j * 10 + 4, 3, 3, b);
  },
  books: (a: string, b: string): Fill => (p, x, y, w, h) => {
    const q = cut(p, x, y, w, h);
    q(x, y, w, h, a);
    const cs = ['#a33b32', '#3c5aa8', '#c08a34', '#2f7a5c', '#d8c7a4', '#6f4f8f'];
    for (let j = 0; j * 18 < h; j++) {
      q(x, y + j * 18 + 15, w, 3, b);
      for (let i = 0; i * 5 < w; i++) {
        const bh = 9 + ((i * 7 + j * 5) % 5);
        if ((i + j * 3) % 11) q(x + i * 5, y + j * 18 + 15 - bh, 4, bh, cs[(i * 5 + j * 2) % 6]);
      }
    }
  },
  glass: (a: string, b: string, leaf: string): Fill => (p, x, y, w, h) => {
    p(x, y, w, h, a);
    for (let i = 0; i < w; i += 36) {
      for (let k = 0; k < 4; k++) p(x + i + 5 + k * 7, y + h - 14 - ((i + k * 5) % 13), 5, 22, leaf);
      p(x + i, y, 3, h, b);
      p(x + i + 8, y + 6, 2, 26, '#ffffff66');
    }
    p(x, y + 30, w, 2, b);
  },
};

/* ---------------- 窗外 ---------------- */
type View = (p: P, x: number, y: number, w: number, h: number, n: boolean) => void;
const stars = (p: P, x: number, y: number, w: number, h: number, k = 9) => {
  for (let i = 0; i < k; i++) p(x + 2 + ((i * 37) % (w - 4)), y + 2 + ((i * 23) % (h - 6)), 1, 1, '!#eef0ff');
};
const V: Record<string, View> = {
  sky(p, x, y, w, h, n) {
    p(x, y, w, h, '#a5dcf7');
    p(x, y + h * 0.6, w, h * 0.4, '#c9ecfb');
    if (n) return stars(p, x, y, w, h);
    p(x + 4, y + 14, 14, 4, '#ffffff');
    p(x + 7, y + 11, 8, 3, '#ffffff');
    p(x + 15, y + 27, 12, 3, '#ffffff');
  },
  sakura(p, x, y, w, h, n) {
    V.sky(p, x, y, w, h, n);
    p(x + w - 9, y + 12, 3, h - 12, '#6b4636');
    p(x + w - 18, y + 4, 18, 10, '#f7a8c4');
    p(x + w - 22, y + 9, 14, 7, '#ffc4d8');
    p(x + w - 12, y + 15, 12, 6, '#ffc4d8');
    p(x, y + h - 7, w, 7, '#9ccf7a');
  },
  sea(p, x, y, w, h) {
    p(x, y, w, h, '#1f7fb8');
    p(x, y + h * 0.5, w, h * 0.5, '#155f97');
    p(x + 5, y, 4, h, '#4fa8d855');
    p(x + 16, y, 6, h, '#4fa8d844');
    p(x + 6, y + 12, 8, 4, '#ffb347');
    p(x + 14, y + 11, 3, 6, '#ff8f2e');
    p(x + 7, y + 13, 1, 1, '#1a1a2e');
    p(x + 17, y + 27, 7, 3, '#ffe066');
    p(x + 15, y + 26, 2, 5, '#f2c230');
    p(x + 3, y + h - 10, 3, 10, '#2f9e6e');
    p(x + 9, y + h - 14, 3, 14, '#3cb37d');
  },
  space(p, x, y, w, h) {
    p(x, y, w, h, '!#0b0f2a');
    stars(p, x, y, w, h, 16);
    p(x + 10, y + 16, 14, 14, '!#e08a4a');
    p(x + 12, y + 14, 10, 18, '!#e08a4a');
    p(x + 11, y + 20, 13, 3, '!#f6c08a');
    p(x + 5, y + 23, 24, 2, '!#d8c9f2');
  },
  neon(p, x, y, w, h) {
    p(x, y, w, h, '!#1a1038');
    for (const [a, b, c] of [[0, 24, '!#3b1f6b'], [8, 32, '!#2a1650'], [16, 20, '!#4a2480'], [23, 29, '!#33195e']] as const) p(x + a, y + h - b, 8, b, c);
    for (let i = 0; i < 12; i++) p(x + 1 + ((i * 11) % (w - 3)), y + h - 4 - ((i * 7) % 24), 2, 1, i % 2 ? '!#3df5ff' : '!#ff4fd8');
    p(x + 18, y + 5, 7, 7, '!#ffd1f3');
  },
  snow(p, x, y, w, h, n) {
    p(x, y, w, h, '#bcd3e6');
    if (n) stars(p, x, y, w, h, 6);
    for (let k = 0; k < 14; k++) p(x + 15 - k, y + 14 + k, k * 2 + 1, 1, k < 5 ? '#ffffff' : '#8aa6bf');
    p(x, y + h - 13, w, 13, '#f4f9ff');
    for (const a of [4, 23]) for (let k = 0; k < 4; k++) p(x + a - k, y + h - 24 + k * 4, k * 2 + 2, 4, '#3f7a5c');
  },
  beach(p, x, y, w, h, n) {
    p(x, y, w, h * 0.55, n ? '#a5dcf7' : '#8fd8f5');
    if (n) stars(p, x, y, w, h * 0.5, 6);
    else p(x + 19, y + 5, 7, 7, '!#fff1a8');
    p(x, y + h * 0.5, w, h * 0.28, '#2fa9c9');
    p(x + 3, y + h * 0.6, 9, 1, '#d6f6ff');
    p(x + 16, y + h * 0.67, 10, 1, '#d6f6ff');
    p(x, y + h * 0.78, w, h * 0.22, '#f3dca2');
  },
  forest(p, x, y, w, h, n) {
    p(x, y, w, h, '#bfe3b4');
    if (n) stars(p, x, y, w, h, 5);
    for (const [a, c] of [[2, '#3f7a4a'], [12, '#55985c'], [22, '#34693f']] as const) {
      p(x + a + 2, y + 8, 2, h - 8, '#5d4030');
      p(x + a - 2, y + 4, 10, 16, c);
      p(x + a, y + 1, 6, 4, c);
    }
    p(x, y + h - 6, w, 6, '#6fae5c');
  },
  sunset(p, x, y, w, h) {
    ['#f7b267', '#f79d65', '#f4845f', '#c9577a', '#7a4988'].forEach((c, i) => p(x, y + ((4 - i) * h) / 5, w, h / 5 + 1, c));
    p(x + 9, y + h - 20, 12, 10, '!#ffe9a8');
    p(x, y + h - 9, w, 9, '#4a2f55');
  },
  maple(p, x, y, w, h, n) {
    p(x, y, w, h, '#f6d9a8');
    if (n) stars(p, x, y, w, h, 6);
    p(x + 6, y + 10, 3, h - 10, '#5d4030');
    p(x, y + 3, 17, 12, '#d8492f');
    p(x + 3, y + 13, 12, 5, '#ef7b35');
    p(x + 19, y + 14, 11, 9, '#f0a03a');
    p(x + 23, y + 22, 2, h - 22, '#5d4030');
    p(x, y + h - 5, w, 5, '#c9793a');
  },
  desert(p, x, y, w, h, n) {
    p(x, y, w, h, '#ffd89a');
    if (n) stars(p, x, y, w, h);
    else p(x + 20, y + 4, 7, 7, '!#fff3c0');
    for (let k = 0; k < 15; k++) p(x + 13 - k, y + 16 + k, k * 2 + 1, 1, '#e0a552');
    for (let k = 0; k < 15; k++) p(x + 14, y + 16 + k, k, 1, '#c78a3b');
    p(x, y + h - 13, w, 13, '#efc078');
  },
  stained(p, x, y, w, h) {
    const cs = ['!#d8483f', '!#3f6fd8', '!#e8b23a', '!#3aa66b', '!#8a4fc0'];
    p(x, y, w, h, '#2b2438');
    for (let j = 0; j * 8 < h - 3; j++) for (let i = 0; i * 7 < w - 4; i++) p(x + 1 + i * 7, y + 1 + j * 8, 6, 7, cs[(i * 2 + j * 3) % 5]);
    p(x + w / 2 - 1, y, 2, h, '#2b2438');
  },
  clouds(p, x, y, w, h, n) {
    p(x, y, w, h, '#8cc8ff');
    if (n) stars(p, x, y, w, h);
    for (const [a, b, c] of [[2, 10, 16], [14, 19, 14], [0, 28, 20], [10, 36, 20]] as const) {
      p(x + a, y + b, Math.min(c, w - a), 5, '#ffffff');
      p(x + a + 3, y + b - 3, 8, 3, '#ffffff');
    }
  },
  spooky(p, x, y, w, h) {
    p(x, y, w, h, '#4b2a6b');
    p(x + 9, y + 7, 13, 13, '!#ffdf8a');
    p(x + 11, y + 5, 9, 17, '!#ffdf8a');
    p(x + 3, y + 24, 7, 2, '#17101f');
    p(x + 5, y + 23, 3, 4, '#17101f');
    p(x + 20, y + 28, 7, 2, '#17101f');
    p(x + 22, y + 27, 3, 4, '#17101f');
    p(x, y + h - 7, w, 7, '#1f1430');
    p(x + 4, y + h - 13, 5, 7, '#1f1430');
  },
  candy(p, x, y, w, h, n) {
    p(x, y, w, h, '#ffd9ec');
    if (n) stars(p, x, y, w, h, 6);
    p(x, y + h - 14, w, 14, '#b7f0d8');
    p(x + 5, y + h - 30, 2, 18, '#ffffff');
    p(x + 1, y + h - 38, 10, 10, '#ff8fb8');
    p(x + 4, y + h - 35, 4, 4, '#ffffff');
    p(x + 19, y + h - 24, 2, 12, '#ffffff');
    p(x + 16, y + h - 31, 8, 8, '#8fd0ff');
  },
  blinds(p, x, y, w, h) {
    p(x, y, w, h, '#1b2a3a');
    for (let j = 0; j < h; j += 4) p(x, y + j, w, 2, '#38506b');
    for (let i = 0; i < 5; i++) p(x + 3 + i * 5, y + h - 9, 3, 2, i % 2 ? '!#3df58a' : '!#4fc3ff');
  },
  city(p, x, y, w, h, n) {
    p(x, y, w, h, '#a5dcf7');
    for (const [a, b, c] of [[0, 20, '#7f97b5'], [9, 30, '#96adc8'], [19, 24, '#6f88a8']] as const) {
      p(x + a, y + h - b, 9, b, c);
      for (let k = 0; k < b / 6 - 1; k++) for (const q of [2, 5]) p(x + a + q, y + h - b + 3 + k * 6, 2, 3, n ? '!#ffd97a' : '#cfe0f0');
    }
  },
};

type Shape = 'rect' | 'round' | 'arch';
function win(p: P, x: number, y: number, w: number, h: number, n: boolean, view: View, frame: string, shape: Shape) {
  if (shape === 'round') {
    const cy = y + h / 2;
    p(x - 3, cy - 13, w + 6, 26, frame);
    p(x + 1, cy - 18, w - 2, 36, frame);
    view(p, x, y + 6, w, h - 12, n);
    for (const [a, b] of [[x, y + 6], [x + w - 4, y + 6], [x, y + h - 10], [x + w - 4, y + h - 10]]) p(a, b, 4, 4, frame);
    return;
  }
  p(x - 3, y - 3, w + 6, h + 6, frame);
  view(p, x, y, w, h, n);
  if (shape === 'arch') {
    p(x, y, 6, 3, frame);
    p(x + w - 6, y, 6, 3, frame);
    p(x, y + 3, 3, 3, frame);
    p(x + w - 3, y + 3, 3, 3, frame);
  }
  p(x + w / 2 - 1, y, 2, h, frame);
  if (shape === 'rect') p(x, y + h / 2 - 1, w, 2, frame);
  p(x - 5, y + h + 3, w + 10, 2, frame);
}

/* ---------------- 摆件：底边中点在 (x, y)，每块写 [左, 离底多高, 宽, 高, 颜色] ---------------- */
type Item = (p: P, x: number, y: number, t: number) => void;
type Block = readonly [number, number, number, number, string];
const at = (p: P, x: number, y: number, b: readonly Block[]) => b.forEach(([dx, up, w, h, c]) => p(x + dx, y - up, w, h, c));
const it = (...b: Block[]): Item => (p, x, y) => at(p, x, y, b);
const on = (t: number, k: number, d = 2) => Math.floor(t * 1.6 + k) % d === 0;

const I: Record<string, Item> = {
  plant: it([-5, 8, 10, 8, '#c9693f'], [-6, 9, 12, 2, '#e08655'], [-1, 17, 2, 8, '#3c7a4a'], [-8, 18, 6, 4, '#4fa35f'], [2, 20, 7, 4, '#4fa35f'], [-5, 23, 6, 4, '#3f8c50'], [0, 26, 5, 4, '#5cb56c']),
  tall: it([-6, 9, 12, 9, '#e9e2d2'], [-7, 10, 14, 2, '#ffffff'], [-1, 26, 2, 16, '#3c7a4a'], [-9, 20, 7, 4, '#4fa35f'], [2, 22, 8, 4, '#3f8c50'], [-8, 27, 7, 4, '#5cb56c'], [1, 30, 7, 4, '#4fa35f'], [-3, 34, 5, 4, '#5cb56c']),
  shelf: it([-15, 28, 30, 28, '#7a5236'], [-13, 26, 26, 10, '#4f3322'], [-13, 13, 26, 10, '#4f3322'], [-12, 25, 3, 9, '#d8573c'], [-8, 24, 3, 8, '#4d6bfe'], [-4, 25, 3, 9, '#f0b04a'], [2, 23, 3, 7, '#10a37f'], [7, 25, 3, 9, '#e8dcc6'], [-12, 12, 3, 9, '#8b6b9c'], [-7, 11, 3, 8, '#e8dcc6'], [-1, 12, 3, 9, '#d8573c'], [5, 11, 6, 8, '#f0b04a']),
  cooler: it([-6, 18, 12, 18, '#e6ebf2'], [-5, 30, 10, 12, '#9fd8f5'], [-3, 33, 6, 3, '#6fb8e0'], [-3, 14, 2, 3, '#2f7df0'], [1, 14, 2, 3, '#d8573c'], [-4, 9, 8, 1, '#b9c3d2']),
  bonsai: it([-9, 5, 18, 5, '#3d5a80'], [-10, 6, 20, 2, '#54749e'], [-1, 14, 3, 9, '#6b4636'], [1, 16, 6, 2, '#6b4636'], [-9, 20, 11, 6, '#3f8c50'], [2, 21, 10, 5, '#4fa35f'], [-4, 25, 9, 5, '#5cb56c']),
  sakura: it([-2, 20, 4, 20, '#6b4636'], [-7, 18, 5, 2, '#6b4636'], [-13, 30, 14, 10, '#f7a8c4'], [-4, 36, 14, 12, '#ffc4d8'], [3, 27, 11, 9, '#f7a8c4'], [-9, 26, 3, 2, '#ffffff'], [3, 32, 3, 2, '#ffffff'], [8, 24, 2, 2, '#ffffff']),
  paperlamp: it([-7, 28, 14, 26, '!#ffeec2'], [-8, 29, 16, 2, '#4a3427'], [-8, 3, 16, 3, '#4a3427'], [-1, 28, 1, 26, '#c9a56a'], [-7, 15, 14, 1, '#c9a56a']),
  screen: it([-15, 28, 30, 28, '#5b3a29'], [-13, 26, 8, 24, '#fbf5e6'], [-4, 26, 8, 24, '#fbf5e6'], [5, 26, 8, 24, '#fbf5e6'], [-11, 14, 4, 2, '#d8573c'], [-2, 19, 4, 3, '#e58aa6'], [7, 12, 5, 2, '#7f9c6a']),
  coral: it([-3, 12, 5, 12, '#ff7a8a'], [-10, 20, 4, 14, '#ff7a8a'], [-8, 10, 6, 3, '#ff7a8a'], [4, 24, 4, 18, '#ff9f6b'], [1, 10, 4, 3, '#ff9f6b'], [9, 16, 3, 8, '#ff9f6b'], [-13, 25, 3, 7, '#ff9caa'], [-5, 24, 3, 12, '#ff9caa'], [-12, 2, 25, 2, '#e8d29a']),
  chest: it([-12, 10, 24, 10, '#8a5a34'], [-13, 17, 26, 7, '#a8713f'], [-13, 11, 26, 2, '#e0b13f'], [-2, 13, 4, 5, '#ffd76a'], [-9, 20, 5, 3, '!#ffd76a'], [-2, 21, 5, 3, '!#ff8fb0'], [5, 20, 4, 3, '!#8fe0ff'], [-12, 3, 24, 1, '#5f3b20']),
  kelp: it([-7, 32, 3, 32, '#2f9e6e'], [-9, 27, 3, 4, '#3cb37d'], [-4, 20, 3, 4, '#3cb37d'], [0, 24, 3, 24, '#3cb37d'], [3, 18, 3, 4, '#2f9e6e'], [6, 36, 3, 36, '#2b8a60'], [4, 30, 2, 4, '#3cb37d'], [9, 22, 2, 4, '#3cb37d']),
  anchor: it([-1, 30, 3, 27, '#8d9bb0'], [-4, 34, 9, 5, '#8d9bb0'], [-2, 33, 5, 3, '#4a5a70'], [-8, 24, 17, 3, '#8d9bb0'], [-11, 9, 4, 5, '#8d9bb0'], [8, 9, 4, 5, '#8d9bb0'], [-8, 5, 17, 4, '#8d9bb0'], [-1, 3, 3, 3, '#8d9bb0']),
  console: (p, x, y, t) => {
    at(p, x, y, [[-15, 18, 30, 18, '#5a6580'], [-15, 28, 30, 11, '#76839f'], [-12, 26, 24, 7, '!#12304a'], [-15, 18, 30, 1, '#a9b6cf']]);
    for (let i = 0; i < 6; i++) p(x - 12 + i * 4, y - 14, 2, 2, on(t, i, 3) ? '!#ff5f6b' : i % 2 ? '!#3df58a' : '!#ffd34f');
    p(x - 10 + ((t * 5) % 18), y - 24, 3, 2, '!#5ff0ff');
  },
  robot: (p, x, y, t) => {
    at(p, x, y, [[-7, 3, 4, 3, '#59647c'], [3, 3, 4, 3, '#59647c'], [-8, 16, 16, 13, '#cfd8e6'], [-6, 28, 12, 11, '#e6ecf5'], [-1, 32, 2, 4, '#8d9bb0'], [-11, 14, 3, 8, '#8d9bb0'], [8, 14, 3, 8, '#8d9bb0'], [-3, 12, 6, 5, '!#4fc3ff']]);
    p(x - 2, y - 34, 4, 3, on(t, 0) ? '!#ff5f6b' : '#8a3038');
    if (on(t, 1, 5)) p(x - 4, y - 22, 8, 1, '#1a2438');
    else at(p, x, y, [[-4, 24, 3, 3, '!#1f6bff'], [1, 24, 3, 3, '!#1f6bff']]);
  },
  telescope: it([-1, 20, 2, 20, '#6a7488'], [-8, 6, 3, 6, '#6a7488'], [5, 6, 3, 6, '#6a7488'], [-6, 10, 12, 2, '#6a7488'], [-10, 25, 14, 6, '#dfe6f0'], [4, 29, 9, 7, '#f0a03a'], [-13, 23, 3, 4, '#59647c']),
  planet: it([-1, 8, 2, 8, '#8a6a3a'], [-7, 2, 14, 2, '#8a6a3a'], [-8, 26, 16, 14, '#4a90d9'], [-6, 28, 12, 18, '#4a90d9'], [-5, 25, 7, 5, '#57b36a'], [1, 17, 5, 4, '#57b36a'], [9, 24, 1, 12, '#c9a24a']),
  candles: (p, x, y, t) => {
    at(p, x, y, [[-1, 24, 2, 22, '#c9a24a'], [-7, 2, 14, 2, '#c9a24a'], [-9, 21, 18, 2, '#c9a24a'], [-9, 27, 3, 6, '#fbf5e6'], [-1, 30, 3, 6, '#fbf5e6'], [7, 27, 3, 6, '#fbf5e6']]);
    const k = on(t * 2, 0) ? 1 : 0;
    at(p, x, y, [[-9, 31 + k, 2, 4, '!#ffc83d'], [0, 34 + (1 - k), 2, 4, '!#ffc83d'], [7, 31 + k, 2, 4, '!#ffc83d']]);
  },
  books: it([-10, 4, 20, 4, '#a33b32'], [-8, 8, 18, 4, '#3c5aa8'], [-10, 12, 16, 4, '#c08a34'], [-6, 16, 15, 4, '#2f7a5c'], [-7, 20, 13, 4, '#6f4f8f'], [7, 3, 2, 2, '#fbf5e6'], [6, 7, 3, 2, '#fbf5e6'], [5, 15, 3, 2, '#fbf5e6']),
  crystal: it([-9, 6, 18, 6, '#6a4a86'], [-7, 8, 14, 2, '#c9a24a'], [-7, 21, 14, 11, '!#a98bff'], [-5, 24, 10, 16, '!#a98bff'], [-4, 21, 3, 4, '!#f2ecff'], [1, 14, 4, 2, '!#7a5be0']),
  neon: (p, x, y, t) => {
    at(p, x, y, [[-14, 29, 28, 20, '#17122b'], [-1, 9, 2, 9, '#4a4070'], [-7, 1, 14, 1, '#4a4070']]);
    const a = on(t, 0, 4) ? '!#7a2a68' : '!#ff4fd8';
    at(p, x, y, [[-11, 26, 22, 1, a], [-11, 13, 22, 1, a], [-11, 26, 1, 14, a], [10, 26, 1, 14, a], [-8, 21, 2, 7, '!#3df5ff'], [-3, 21, 2, 7, '!#3df5ff'], [-6, 23, 3, 2, '!#3df5ff'], [-6, 18, 3, 1, '!#3df5ff'], [2, 23, 6, 2, '!#3df5ff'], [2, 16, 6, 2, '!#3df5ff'], [4, 21, 2, 5, '!#3df5ff']]);
  },
  vending: (p, x, y, t) => {
    at(p, x, y, [[-10, 34, 20, 34, '#2f6fd8'], [-8, 31, 13, 20, '!#dff4ff'], [6, 27, 3, 6, '!#ffd34f'], [-8, 7, 13, 4, '#17305e'], [-10, 34, 20, 2, '#6fa0ee']]);
    ['#d8573c', '#3ddc97', '#f0b04a', '#8b6b9c', '#4d6bfe', '#ff8fb8'].forEach((c, i) => p(x - 7 + (i % 3) * 4, y - 29 + Math.floor(i / 3) * 9, 3, 6, c));
    if (on(t, 0, 4)) p(x + 6, y - 19, 3, 2, '!#ff5f6b');
  },
  arcade: (p, x, y, t) => {
    at(p, x, y, [[-9, 34, 18, 34, '#3b2a78'], [-9, 34, 18, 6, '!#ff4f9a'], [-7, 26, 14, 11, '!#10142e'], [-10, 14, 20, 4, '#5a45a8'], [-5, 17, 2, 3, '#d8573c'], [2, 15, 2, 2, '!#ffd34f'], [5, 15, 2, 2, '!#3df58a'], [-4, 8, 8, 5, '#241a52']]);
    const k = Math.floor(t * 3) % 8;
    at(p, x, y, [[-6 + k, 24, 3, 2, '!#ffd34f'], [3 - (k % 5), 20, 2, 2, '!#5ff0ff'], [-6, 17, 12, 1, '!#3df58a']]);
  },
  mushroom: it([-2, 10, 5, 10, '#f6ead2'], [-9, 18, 19, 8, '#d8483f'], [-6, 21, 13, 4, '#d8483f'], [-6, 17, 3, 3, '#ffffff'], [2, 19, 3, 3, '#ffffff'], [6, 14, 2, 2, '#ffffff'], [9, 6, 3, 6, '#f6ead2'], [7, 10, 7, 4, '#e8873a']),
  stump: it([-11, 11, 22, 11, '#7a5236'], [-13, 3, 26, 3, '#7a5236'], [-11, 14, 22, 5, '#d9b27c'], [-6, 13, 12, 3, '#b98d5b'], [-2, 12, 4, 1, '#d9b27c'], [-9, 9, 2, 6, '#5f3e28'], [5, 8, 2, 6, '#5f3e28'], [7, 18, 5, 5, '#4fa35f']),
  jar: it([-6, 17, 12, 17, '#bfe0d8'], [-5, 20, 10, 3, '#8a5a34'], [-3, 12, 2, 2, '!#fff07a'], [2, 8, 2, 2, '!#fff07a'], [-1, 5, 2, 2, '!#fff07a'], [-5, 15, 1, 12, '#ffffff88']),
  xmas: (p, x, y, t) => {
    at(p, x, y, [[-3, 5, 6, 5, '#6b4636'], [-13, 14, 26, 9, '#2f7a4a'], [-10, 22, 20, 8, '#36895a'], [-7, 29, 14, 7, '#2f7a4a'], [-4, 35, 8, 6, '#36895a'], [-2, 40, 4, 5, '!#ffd34f']]);
    [[-10, 10], [-3, 12], [6, 9], [-6, 19], [3, 18], [-3, 26], [2, 32]].forEach(([a, b], i) => p(x + a, y - b, 2, 2, on(t, i, 3) ? '!#ffe9a8' : i % 2 ? '!#ff5f6b' : '!#5ff0ff'));
  },
  gifts: it([-13, 12, 14, 12, '#d8483f'], [-7, 12, 2, 12, '#ffd76a'], [-13, 7, 14, 2, '#ffd76a'], [-9, 15, 3, 3, '#ffd76a'], [-5, 15, 3, 3, '#ffd76a'], [2, 9, 11, 9, '#3f8fd8'], [7, 9, 2, 9, '#ffffff'], [2, 5, 11, 1, '#ffffff'], [-6, 21, 10, 6, '#4fa35f'], [-2, 21, 2, 6, '#ffffff']),
  fire: (p, x, y, t) => {
    at(p, x, y, [[-15, 28, 30, 28, '#a8604a'], [-17, 30, 34, 4, '#8a4a38'], [-9, 18, 18, 18, '#2b1a18'], [-13, 22, 3, 2, '#c98068'], [9, 14, 4, 2, '#c98068'], [-13, 9, 3, 2, '#c98068'], [-7, 3, 14, 3, '#6b4636']]);
    const k = Math.floor(t * 5) % 3;
    at(p, x, y, [[-5, 9 + k, 4, 7 + k, '!#ff8a2b'], [0, 12 - k, 5, 10 - k, '!#ff6a1f'], [-2, 8, 4, 5, '!#ffd34f']]);
  },
  snowman: it([-8, 12, 16, 12, '#ffffff'], [-6, 21, 12, 10, '#ffffff'], [-5, 24, 10, 3, '#ffffff'], [-6, 27, 12, 2, '#2a2e38'], [-4, 33, 8, 7, '#2a2e38'], [-3, 20, 2, 2, '#2a2e38'], [2, 20, 2, 2, '#2a2e38'], [0, 18, 4, 2, '#f08a3a'], [-6, 14, 12, 2, '#d8483f'], [3, 13, 3, 5, '#d8483f'], [-1, 9, 2, 2, '#2a2e38']),
  palm: it([-1, 14, 4, 14, '#a8784a'], [0, 26, 4, 13, '#b98a58'], [-13, 31, 14, 4, '#3f9e54'], [2, 31, 13, 4, '#4fb565'], [-9, 36, 11, 5, '#4fb565'], [2, 36, 10, 5, '#3f9e54'], [-14, 28, 4, 4, '#3f9e54'], [12, 28, 3, 4, '#4fb565'], [0, 28, 3, 3, '#7a4a2a'], [4, 27, 3, 3, '#7a4a2a']),
  parasol: it([-1, 26, 2, 26, '#e8dcc6'], [-14, 28, 28, 5, '#ff7a6b'], [-10, 32, 20, 4, '#ff7a6b'], [-5, 35, 10, 3, '#ff7a6b'], [-7, 28, 5, 5, '#ffffff'], [3, 28, 5, 5, '#ffffff'], [-3, 35, 5, 3, '#ffffff'], [-9, 3, 18, 3, '#4fc3e0']),
  surf: it([-5, 34, 9, 32, '#ffd34f'], [-4, 37, 7, 3, '#ffd34f'], [-2, 36, 3, 34, '#ff7a6b'], [-4, 2, 7, 2, '#ffd34f'], [6, 28, 8, 26, '#4fc3e0'], [7, 31, 6, 3, '#4fc3e0'], [6, 18, 8, 4, '#ffffff']),
  castle: it([-13, 10, 26, 10, '#e8c988'], [-13, 18, 7, 9, '#f3dca2'], [6, 18, 7, 9, '#f3dca2'], [-4, 22, 8, 13, '#f3dca2'], [-13, 20, 2, 2, '#f3dca2'], [-8, 20, 2, 2, '#f3dca2'], [6, 20, 2, 2, '#f3dca2'], [11, 20, 2, 2, '#f3dca2'], [-2, 7, 4, 7, '#a8854a'], [0, 30, 1, 8, '#6b4636'], [1, 30, 6, 4, '#ff5f6b']),
  cane: it([-7, 26, 4, 26, '#ffffff'], [-7, 30, 11, 4, '#ffffff'], [1, 28, 4, 8, '#ffffff'], [-7, 24, 4, 4, '#ff5f7d'], [-7, 16, 4, 4, '#ff5f7d'], [-7, 8, 4, 4, '#ff5f7d'], [-3, 30, 4, 4, '#ff5f7d'], [1, 24, 4, 4, '#ff5f7d'], [7, 13, 2, 13, '#ffffff'], [3, 21, 10, 9, '#8fd0ff'], [6, 19, 4, 4, '#ffffff']),
  donut: it([-12, 16, 24, 16, '#e0a860'], [-10, 22, 20, 8, '#ff8fb8'], [-12, 17, 24, 6, '#ff8fb8'], [-3, 15, 6, 6, '#a8703a'], [-8, 20, 3, 1, '#ffffff'], [4, 21, 3, 1, '#8fe0ff'], [7, 16, 1, 3, '#ffe66a'], [-10, 15, 1, 3, '#8fe0ff'], [0, 21, 2, 1, '#ffe66a']),
  cupcake: it([-8, 12, 16, 12, '#c98a5a'], [-6, 12, 2, 12, '#a86c40'], [-1, 12, 2, 12, '#a86c40'], [4, 12, 2, 12, '#a86c40'], [-10, 18, 20, 6, '#fff0f6'], [-7, 23, 14, 5, '#ffd0e2'], [-4, 27, 8, 4, '#fff0f6'], [-2, 31, 4, 4, '#e0384f']),
  cakes: it([-15, 14, 30, 14, '#8a5a44'], [-15, 28, 30, 14, '#dff0f5'], [-15, 28, 30, 2, '#c98068'], [-15, 21, 30, 1, '#ffffff'], [-12, 26, 7, 4, '#ff8fb8'], [-3, 26, 6, 4, '#fff3d0'], [5, 26, 7, 4, '#8a5a34'], [-11, 19, 6, 4, '#a5e0b0'], [-2, 19, 6, 4, '#ffb347'], [6, 19, 6, 4, '#ff8fb8'], [-15, 15, 30, 2, '#c98068'], [-10, 9, 20, 5, '#ffe6ef']),
  coffee: (p, x, y, t) => {
    at(p, x, y, [[-13, 12, 26, 12, '#7a4a38'], [-13, 14, 26, 2, '#e8dcc6'], [-8, 29, 16, 15, '#c94a4a'], [-6, 26, 12, 4, '#f2e9dc'], [-3, 20, 6, 6, '#2a2028'], [-1, 17, 3, 3, '#ffffff'], [9, 18, 4, 4, '#ffffff']]);
    const k = Math.floor(t * 3) % 4;
    p(x + 10, y - 21 - k, 1, 2, '#ffffffaa');
    p(x + 12, y - 22 - ((k + 2) % 4), 1, 2, '#ffffffaa');
  },
  menu: it([-9, 28, 18, 24, '#6b4636'], [-7, 26, 14, 19, '#2f4a40'], [-5, 24, 8, 1, '#fff3d0'], [-5, 21, 10, 1, '#ffb8cf'], [-5, 18, 7, 1, '#fff3d0'], [-5, 15, 9, 1, '#fff3d0'], [-10, 5, 2, 5, '#6b4636'], [8, 5, 2, 5, '#6b4636'], [-3, 11, 6, 3, '#ffb8cf']),
  locker: it([-14, 30, 28, 30, '#7fa6bd'], [-14, 30, 28, 1, '#b5d0df'], [-5, 30, 1, 30, '#56788c'], [4, 30, 1, 30, '#56788c'], [-12, 27, 5, 1, '#56788c'], [-12, 25, 5, 1, '#56788c'], [-3, 27, 5, 1, '#56788c'], [-3, 25, 5, 1, '#56788c'], [6, 27, 5, 1, '#56788c'], [6, 25, 5, 1, '#56788c'], [-7, 16, 1, 3, '#f0b04a'], [2, 16, 1, 3, '#f0b04a'], [11, 16, 1, 3, '#f0b04a']),
  bag: it([-8, 16, 16, 16, '#c0392b'], [-6, 19, 12, 4, '#a82f23'], [-3, 22, 6, 3, '#7a2119'], [-6, 9, 12, 7, '#d9584a'], [-1, 8, 2, 2, '#ffd76a'], [10, 24, 3, 24, '#d9b27c'], [9, 6, 5, 6, '#3c5aa8']),
  torii: it([-11, 28, 4, 28, '#d8432f'], [7, 28, 4, 28, '#d8432f'], [-16, 34, 32, 4, '#d8432f'], [-17, 36, 34, 3, '#2a2028'], [-12, 25, 24, 3, '#d8432f'], [-2, 30, 4, 5, '#2a2028'], [-11, 3, 4, 3, '#2a2028'], [7, 3, 4, 3, '#2a2028']),
  stonelamp: it([-7, 4, 14, 4, '#8f949e'], [-3, 14, 6, 10, '#a9aeb8'], [-7, 17, 14, 3, '#8f949e'], [-5, 24, 10, 7, '#a9aeb8'], [-3, 23, 6, 5, '!#ffd97a'], [-9, 28, 18, 4, '#8f949e'], [-5, 31, 10, 3, '#a9aeb8'], [-1, 34, 2, 3, '#8f949e']),
  maple: it([-2, 20, 4, 20, '#5d4030'], [-13, 28, 13, 10, '#d8492f'], [-5, 35, 14, 12, '#ef7b35'], [3, 26, 12, 9, '#d8492f'], [-10, 30, 3, 2, '#f6b13a'], [4, 31, 3, 2, '#f6b13a'], [-11, 1, 4, 1, '#ef7b35'], [6, 1, 4, 1, '#d8492f']),
  flowers: it([-14, 9, 28, 9, '#a8713f'], [-14, 9, 28, 2, '#c98a5a'], [-12, 15, 24, 6, '#4fa35f'], [-11, 20, 5, 5, '#ff8fb8'], [-3, 22, 5, 5, '#ffd34f'], [6, 20, 5, 5, '#b98cff'], [-9, 18, 1, 1, '#ffffff'], [-1, 20, 1, 1, '#a8713f'], [8, 18, 1, 1, '#ffffff'], [-6, 16, 3, 3, '#ff5f6b'], [2, 16, 3, 3, '#ffffff']),
  can: it([-7, 13, 12, 13, '#4fb0c9'], [-7, 15, 12, 2, '#7fd0e4'], [5, 12, 4, 2, '#4fb0c9'], [8, 16, 4, 5, '#4fb0c9'], [-11, 14, 4, 2, '#4fb0c9'], [-11, 14, 2, 9, '#4fb0c9'], [-9, 6, 2, 2, '#4fb0c9']),
  sunflower: it([-1, 24, 2, 24, '#3f8c50'], [1, 14, 7, 4, '#4fa35f'], [-8, 10, 7, 4, '#4fa35f'], [-7, 34, 14, 12, '#ffc52e'], [-5, 36, 10, 16, '#ffc52e'], [-3, 32, 6, 8, '#7a4a20'], [8, 20, 1, 18, '#3f8c50'], [5, 27, 8, 8, '#ffc52e'], [7, 25, 4, 4, '#7a4a20']),
  torch: (p, x, y, t) => {
    at(p, x, y, [[-2, 22, 4, 22, '#5d4030'], [-5, 3, 10, 3, '#3b3f50'], [-5, 24, 10, 4, '#3b3f50']]);
    const k = Math.floor(t * 5) % 3;
    at(p, x, y, [[-4, 31, 8, 7, '!#ff7a1f'], [-2, 36 - k, 5, 6, '!#ff9a2b'], [-2, 30, 4, 5, '!#ffe066']]);
  },
  banner: it([-9, 38, 18, 2, '#c9a24a'], [-8, 36, 16, 26, '#8a2f3f'], [-8, 10, 5, 4, '#8a2f3f'], [3, 10, 5, 4, '#8a2f3f'], [-3, 29, 6, 8, '#e0b84f'], [-5, 27, 10, 3, '#e0b84f'], [-1, 20, 2, 4, '#e0b84f']),
  armor: it([-5, 12, 4, 12, '#8d9bb0'], [1, 12, 4, 12, '#8d9bb0'], [-7, 24, 14, 13, '#b5c1d2'], [-10, 24, 4, 5, '#dbe3ee'], [6, 24, 4, 5, '#dbe3ee'], [-4, 32, 8, 8, '#b5c1d2'], [-3, 29, 6, 2, '#1a1f2e'], [-1, 36, 3, 4, '#d8483f'], [10, 34, 2, 34, '#a8713f'], [9, 38, 4, 5, '#dbe3ee']),
  gold: it([-13, 5, 26, 5, '!#f2b92e'], [-9, 9, 19, 5, '!#ffd34f'], [-5, 13, 11, 5, '!#f2b92e'], [-2, 15, 4, 3, '!#ffe89a'], [-9, 7, 3, 3, '!#ff5f8a'], [5, 8, 3, 3, '!#5fd0ff'], [0, 12, 3, 3, '!#6be08a']),
  column: it([-8, 4, 16, 4, '#e8e2d4'], [-6, 32, 12, 28, '#ffffff'], [-4, 32, 1, 28, '#d6cfbe'], [-1, 32, 1, 28, '#d6cfbe'], [2, 32, 1, 28, '#d6cfbe'], [-9, 36, 18, 4, '#e0b84f'], [-7, 3, 14, 1, '#e0b84f']),
  cloud: it([-14, 8, 28, 8, '#ffffff'], [-10, 13, 12, 6, '#ffffff'], [-1, 16, 11, 9, '#ffffff'], [-12, 2, 24, 2, '#cfe4f7'], [0, 14, 3, 2, '#eaf5ff']),
  harp: it([-9, 3, 18, 3, '#e0b84f'], [-8, 30, 3, 28, '#e0b84f'], [-8, 33, 15, 4, '#e0b84f'], [5, 30, 3, 8, '#e0b84f'], [3, 22, 3, 8, '#e0b84f'], [-1, 14, 4, 11, '#e0b84f'], [-4, 28, 1, 24, '#fff3d0'], [-1, 28, 1, 14, '#fff3d0'], [2, 28, 1, 8, '#fff3d0']),
  cactus: it([-3, 30, 7, 30, '#4f9a5a'], [-11, 22, 4, 9, '#4f9a5a'], [-11, 15, 9, 4, '#4f9a5a'], [8, 26, 4, 9, '#4f9a5a'], [3, 19, 9, 4, '#4f9a5a'], [-1, 27, 1, 22, '#7fc187'], [-2, 33, 5, 3, '#ff8fb8'], [-9, 1, 18, 1, '#c78a3b']),
  urn: it([-6, 4, 12, 4, '#b5622f'], [-9, 18, 18, 14, '#d07a3f'], [-6, 22, 12, 4, '#b5622f'], [-8, 25, 16, 3, '#d07a3f'], [-9, 14, 18, 3, '#2f7f8f'], [-7, 13, 2, 1, '#ffd76a'], [-1, 13, 2, 1, '#ffd76a'], [5, 13, 2, 1, '#ffd76a']),
  sphinx: it([-14, 6, 28, 6, '#d9a95a'], [-14, 13, 20, 7, '#e8bd72'], [2, 26, 12, 14, '#e8bd72'], [0, 28, 16, 4, '#2f7f8f'], [0, 24, 3, 10, '#2f7f8f'], [13, 24, 3, 10, '#2f7f8f'], [5, 21, 2, 2, '#4a3020'], [10, 21, 2, 2, '#4a3020'], [6, 17, 5, 1, '#a8713f'], [7, 31, 2, 3, '#ffd76a']),
  pumpkin: it([-12, 13, 24, 13, '#e8782a'], [-9, 16, 18, 3, '#e8782a'], [-5, 16, 2, 15, '#c45f1a'], [4, 16, 2, 15, '#c45f1a'], [-1, 20, 3, 4, '#4f7a3a'], [-8, 11, 4, 4, '!#ffe066'], [4, 11, 4, 4, '!#ffe066'], [-7, 5, 14, 3, '!#ffe066'], [-3, 5, 2, 1, '#e8782a'], [2, 4, 2, 1, '#e8782a']),
  tomb: it([-8, 22, 16, 22, '#8f949e'], [-6, 25, 12, 3, '#8f949e'], [-11, 3, 22, 3, '#5f7a4a'], [-4, 19, 8, 1, '#5b606c'], [-1, 22, 2, 9, '#5b606c'], [-5, 10, 10, 1, '#5b606c'], [6, 18, 2, 12, '#b5bac4']),
  cauldron: (p, x, y, t) => {
    at(p, x, y, [[-10, 15, 20, 11, '#2a2a38'], [-12, 17, 24, 3, '#45455c'], [-7, 4, 14, 3, '#2a2a38'], [-10, 2, 4, 2, '#45455c'], [6, 2, 4, 2, '#45455c'], [-9, 19, 18, 3, '!#7bea4f']]);
    for (let i = 0; i < 3; i++) p(x - 7 + i * 6, y - 22 - ((t * 5 + i * 4) % 9), 2, 2, '!#a6ff7a');
  },
  web: it([-14, 38, 28, 1, '#cfcfe0'], [-14, 38, 1, 24, '#cfcfe0'], [-10, 34, 1, 14, '#cfcfe0'], [-10, 34, 16, 1, '#cfcfe0'], [-6, 30, 1, 7, '#cfcfe0'], [-6, 30, 8, 1, '#cfcfe0'], [6, 37, 1, 12, '#cfcfe0'], [4, 25, 5, 4, '#2a2028'], [3, 24, 7, 1, '#2a2028']),
  rack: (p, x, y, t) => {
    at(p, x, y, [[-11, 38, 22, 38, '#1f2530'], [-11, 38, 22, 1, '#4a5568']]);
    for (let j = 0; j < 6; j++) {
      p(x - 9, y - 35 + j * 6, 18, 4, '#36404f');
      for (let i = 0; i < 4; i++) p(x - 7 + i * 3, y - 34 + j * 6, 2, 1, on(t, i * 3 + j * 5, 3) ? '!#4fc3ff' : i % 2 ? '!#3df58a' : '#22402f');
      p(x + 6, y - 34 + j * 6, 2, 1, on(t, j, 4) ? '!#ffb84f' : '#4a3a20');
    }
  },
  cables: it([-12, 6, 24, 6, '#36404f'], [-10, 8, 4, 2, '!#4fc3ff'], [-2, 8, 4, 2, '!#ffb84f'], [6, 8, 4, 2, '!#3df58a'], [-9, 14, 2, 6, '#4fc3ff'], [-1, 18, 2, 10, '#ffb84f'], [7, 13, 2, 5, '#3df58a'], [-9, 14, 8, 2, '#4fc3ff'], [-1, 18, 12, 2, '#ffb84f']),
  claw: (p, x, y, t) => {
    at(p, x, y, [[-12, 36, 24, 36, '#ff7aa8'], [-10, 32, 20, 18, '!#e8fbff'], [-12, 36, 24, 3, '#ffd34f'], [-10, 12, 20, 2, '#d8487a'], [-8, 9, 6, 6, '#7a2a48'], [5, 10, 2, 2, '!#ffd34f'], [-9, 18, 6, 4, '#8fd0ff'], [-3, 19, 6, 5, '#ffd34f'], [4, 18, 5, 4, '#a5e0b0']]);
    const k = Math.abs(((t * 4) % 24) - 12);
    at(p, x, y, [[-7 + k, 32, 1, 5, '#8d9bb0'], [-8 + k, 27, 3, 2, '#8d9bb0']]);
  },
  sofaS: it([-13, 13, 26, 13, '#4d82c0'], [-13, 18, 26, 6, '#3f6fa8'], [-15, 14, 4, 14, '#5b93d4'], [11, 14, 4, 14, '#5b93d4']),
};

/* ---------------- 飘着的东西 ---------------- */
type Air = 'petal' | 'snow' | 'bubble' | 'leaf' | 'firefly' | 'star' | 'ember' | 'data' | 'bat' | 'candy';
export function air(g: G, kind: Air, t: number, W0: number, H0: number) {
  // 画面加宽时按比例多画几个，疏密不变
  const n = Math.round(((kind === 'bat' ? 4 : kind === 'snow' ? 34 : 18) * W0) / 540);
  for (let i = 0; i < n; i++) {
    const a = (i * 97.13) % W0;
    const s = 0.7 + ((i * 7) % 5) * 0.15;
    const fall = 100 + ((i * 61.7 + t * 14 * s) % (H0 - 100));
    const rise = H0 - ((i * 61.7 + t * 16 * s) % (H0 - 100));
    const sway = Math.sin(t * 0.9 + i) * 8;
    const x = (a + W0) % W0;
    const f = (X: number, Y: number, w: number, h: number, c: string) => {
      g.fillStyle = c;
      g.fillRect(Math.round(X), Math.round(Y), w, h);
    };
    if (kind === 'petal') f(x + sway + t * 3 - Math.floor((x + sway + t * 3) / W0) * W0, fall, 3, 2, i % 2 ? '#ffb7ce' : '#ffd6e4');
    if (kind === 'leaf') f(x + sway, fall, 3, 3, ['#e8632f', '#f0a03a', '#c9402a'][i % 3]);
    if (kind === 'snow') f(x + sway * 0.6, fall, i % 3 ? 1 : 2, i % 3 ? 1 : 2, '#ffffff');
    if (kind === 'bubble') {
      const X = x + sway * 0.5;
      const k = 3 + (i % 3);
      f(X + 1, rise, k - 2, 1, '#c9f2ff');
      f(X + 1, rise + k - 1, k - 2, 1, '#c9f2ff');
      f(X, rise + 1, 1, k - 2, '#c9f2ff');
      f(X + k - 1, rise + 1, 1, k - 2, '#c9f2ff');
    }
    if (kind === 'firefly' && Math.sin(t * 2 + i * 1.7) > -0.2) f(x + Math.sin(t * 0.5 + i) * 18, 110 + ((i * 53) % (H0 - 120)) + Math.cos(t * 0.6 + i * 2) * 9, 2, 2, '#f6ff8a');
    if (kind === 'star' && Math.sin(t * 1.5 + i * 2.1) > 0.1) f(x, 105 + ((i * 53) % (H0 - 110)), 1, 1, '#ffffff');
    if (kind === 'ember') f(x + sway * 0.5, rise, 1 + (i % 2), 1 + (i % 2), i % 2 ? '#ffb84f' : '#ff7a2b');
    if (kind === 'data') f(Math.round(x / 9) * 9, fall, 1, 4 + (i % 3) * 2, i % 2 ? '#3df58a88' : '#4fc3ff88');
    if (kind === 'candy') f(x + sway, fall, 2, 2, ['#ff8fb8', '#8fd0ff', '#ffe66a', '#a5e0b0'][i % 4]);
    if (kind === 'bat') {
      const X = (x + t * (16 + i * 5)) % (W0 + 20) - 10;
      const Y = 116 + ((i * 71) % 170) + Math.sin(t * 2 + i) * 8;
      const u = Math.floor(t * 5 + i) % 2;
      f(X, Y, 3, 3, '#1b1226');
      f(X - 4, Y - (u ? 2 : -1), 4, 2, '#1b1226');
      f(X + 3, Y - (u ? 2 : -1), 4, 2, '#1b1226');
    }
  }
}

/* ---------------- 房间 ---------------- */
export interface Room {
  name: string;
  wall: Fill;
  skirt: string;
  left: Fill;
  right: Fill;
  hall: Fill;
  view: keyof typeof V;
  frame: string;
  shape?: Shape;
  /** 隔墙、前墙：亮面、正面、暗边 */
  div: readonly [string, string, string];
  rug: readonly [string, string];
  door: readonly [string, string];
  mat: string;
  /** 工位：桌面、桌沿、桌身 */
  desk: readonly [string, string, string];
  lead: readonly [string, string, string];
  chair: readonly [string, string];
  sofa: readonly [string, string, string];
  /** 每个位置放什么（位置见 plan.ts）：a–f 靠后墙，g–j 在前墙内侧，k–m 在门厅。没写的空着 */
  items: Partial<Record<SlotKey, string>>;
  air?: Air;
}

const OAK = ['#e9c896', '#fbe3ba', '#b98d5b'] as const;
const WALNUT = ['#a9683f', '#c98a5a', '#7f4a2d'] as const;
const WHITE = ['#f4f6fa', '#ffffff', '#c3ccda'] as const;

export const ROOMS: Room[] = [
  { name: '原木办公室', wall: W.plain('#f3e7d3'), skirt: '#dcc7a6', left: F.wood('#dcb98a', '#cfa87a'), right: F.wood('#d3c0a4', '#c6b192'), hall: F.tiles('#dfe5ea', '#d0d8df'), view: 'sky', frame: '#a9825c', div: ['#fff3dd', '#d9c09a', '#b6976b'], rug: ['#e07a5f', '#ec957b'], door: ['#5d4030', '#c9824f'], mat: '#8fb0c9', desk: OAK, lead: WALNUT, chair: ['#3b4256', '#566080'], sofa: ['#3f6fa8', '#345d8f', '#4d82c0'], items: { a: 'tall', b: 'shelf', c: 'plant', d: 'cooler', f: 'shelf', h: 'plant', j: 'plant', k: 'plant', m: 'plant' } },
  { name: '樱花和室', wall: W.shoji('#fbf5e6', '#8a6248'), skirt: '#a8774f', left: F.tatami('#cfd39a', '#c4c98c', '#5d6b3a'), right: F.tatami('#d8d9a4', '#cdcf96', '#5d6b3a'), hall: F.wood('#b9855a', '#a87549', 14), view: 'sakura', frame: '#6b4636', div: ['#f3e2c4', '#a8774f', '#6b4636'], rug: ['#c04a5e', '#e58aa6'], door: ['#4a3427', '#fbf5e6'], mat: '#7f9c6a', desk: ['#a8693f', '#c98a5a', '#7a4a2d'], lead: ['#6b3a2a', '#8f5540', '#4a261c'], chair: ['#c04a5e', '#e58aa6'], sofa: ['#e58aa6', '#c96c8a', '#f2a8bd'], items: { a: 'sakura', b: 'screen', c: 'paperlamp', d: 'bonsai', e: 'screen', f: 'sakura', g: 'paperlamp', h: 'bonsai', j: 'bonsai', k: 'paperlamp', m: 'bonsai' }, air: 'petal' },
  { name: '深海宫殿', wall: W.dots('#2b7fae', '#3f97c4'), skirt: '#1c5f8a', left: F.soft('#e6d3a0', '#d2bb82', '#f4e6bf'), right: F.soft('#dfcb98', '#c9b27a', '#f0e1b6'), hall: F.tiles('#3d93b8', '#3486ab', 18), view: 'sea', frame: '#d8b24a', shape: 'round', div: ['#a5e4ef', '#4fb0c9', '#2b7f9a'], rug: ['#6a4fc0', '#8d74dd'], door: ['#1c5f8a', '#5fc4dc'], mat: '#f2a8bd', desk: ['#f7ddd5', '#ffffff', '#e0a99c'], lead: ['#ffd9a0', '#fff0d0', '#d9964f'], chair: ['#ff8f9c', '#ffb3bc'], sofa: ['#ff8f9c', '#e06f7e', '#ffb3bc'], items: { a: 'kelp', b: 'coral', c: 'kelp', d: 'chest', e: 'coral', f: 'anchor', g: 'coral', h: 'kelp', j: 'kelp', k: 'coral', l: 'chest', m: 'coral' }, air: 'bubble' },
  { name: '太空站', wall: W.panel('#c3ccdb', '#96a2b8', '!#4fc3ff'), skirt: '#7a879f', left: F.metal('#aab5c8', '#8f9bb1', '!#6fd6ff'), right: F.metal('#9fabc0', '#8592a9', '!#ffb84f'), hall: F.metal('#8894ab', '#737f97', '!#6fd6ff'), view: 'space', frame: '#5a6580', shape: 'round', div: ['#e6ecf5', '#a9b6cf', '#5a6580'], rug: ['#2b3a66', '#3d5290'], door: ['#3b4560', '#6f8fc0'], mat: '#ffb84f', desk: WHITE, lead: ['#3d4a6b', '#6f86b8', '#2a3450'], chair: ['#ff8a3a', '#ffb070'], sofa: ['#6a78a0', '#556288', '#8794bb'], items: { a: 'robot', b: 'console', c: 'planet', d: 'telescope', e: 'console', f: 'rack', g: 'planet', h: 'robot', j: 'telescope', k: 'robot', m: 'planet' }, air: 'star' },
  { name: '魔法图书馆', wall: W.books('#4a2f24', '#6b4636'), skirt: '#3b241b', left: F.carpet('#5a3a78', '#7a55a0', '#e0b84f'), right: F.carpet('#4a3a7a', '#6a55a0', '#e0b84f'), hall: F.wood('#7a5236', '#69442b', 12), view: 'stained', frame: '#c9a24a', shape: 'arch', div: ['#a8774f', '#6b4636', '#3b241b'], rug: ['#8a2f4f', '#b5486b'], door: ['#3b241b', '#8a5a34'], mat: '#c9a24a', desk: WALNUT, lead: ['#5a2f3f', '#8a4f60', '#3b1c28'], chair: ['#7a2f4f', '#a84a6b'], sofa: ['#6a3f8f', '#553075', '#8a5ab5'], items: { a: 'candles', b: 'books', c: 'candles', d: 'crystal', e: 'books', f: 'shelf', g: 'books', h: 'candles', j: 'crystal', k: 'planet', l: 'books', m: 'candles' }, air: 'firefly' },
  { name: '赛博霓虹', wall: W.panel('#2c2150', '#453478', '!#ff4fd8'), skirt: '#1c1438', left: F.grid('#241a48', '!#5a2f9a'), right: F.grid('#1c2148', '!#2f5a9a'), hall: F.metal('#2a2350', '#3d3372', '!#3df5ff'), view: 'neon', frame: '!#3df5ff', div: ['!#ff4fd8', '#3b2c70', '#1c1438'], rug: ['#1c1438', '#5a2f9a'], door: ['!#3df5ff', '#2c2150'], mat: '!#ff4fd8', desk: ['#4a3a88', '!#3df5ff', '#2c2150'], lead: ['#6a2f88', '!#ff4fd8', '#3b1c58'], chair: ['#ff4fd8', '#ff9ae8'], sofa: ['#5a2f9a', '#432278', '#7a48c8'], items: { a: 'vending', b: 'neon', c: 'cables', d: 'arcade', e: 'neon', f: 'vending', g: 'rack', h: 'cables', j: 'robot', k: 'robot', m: 'cables' }, air: 'data' },
  { name: '森林树屋', wall: W.log('#a87a4a', '#7f5830', '#c69a66'), skirt: '#5f8c4a', left: F.soft('#8fc06a', '#7aad57', '#a9d683'), right: F.soft('#86b865', '#72a552', '#a2cf7d'), hall: F.wood('#b98d5b', '#a67a49', 14), view: 'forest', frame: '#6b4a2f', shape: 'arch', div: ['#d9b27c', '#8a6238', '#5f4024'], rug: ['#4f8c4a', '#6fae5c'], door: ['#5f4024', '#a87a4a'], mat: '#d8a24a', desk: ['#d9b27c', '#efd2a4', '#8a6238'], lead: ['#8a6238', '#b98d5b', '#5f4024'], chair: ['#5f8c4a', '#86b865'], sofa: ['#8a6238', '#6f4c2a', '#a87a4a'], items: { a: 'mushroom', b: 'stump', c: 'jar', d: 'mushroom', e: 'flowers', f: 'tall', g: 'jar', h: 'mushroom', j: 'stump', k: 'mushroom', l: 'stump', m: 'jar' }, air: 'firefly' },
  { name: '圣诞小屋', wall: W.log('#9a5f3f', '#734228', '#b87a55'), skirt: '#5a3322', left: F.wood('#c08a5a', '#ad7848', 12), right: F.wood('#b88254', '#a57143', 12), hall: F.carpet('#b5303f', '#c94a57', '#ffffff'), view: 'snow', frame: '#ffffff', div: ['#ffffff', '#a86848', '#734228'], rug: ['#2f7a4a', '#4a9a64'], door: ['#5a3322', '#2f7a4a'], mat: '#ffffff', desk: OAK, lead: ['#8a3a30', '#b5584a', '#5f241d'], chair: ['#2f7a4a', '#4a9a64'], sofa: ['#c0392b', '#a02c20', '#d9584a'], items: { a: 'xmas', b: 'fire', c: 'gifts', d: 'snowman', e: 'fire', f: 'xmas', g: 'gifts', h: 'gifts', j: 'snowman', k: 'xmas', l: 'gifts', m: 'gifts' }, air: 'snow' },
  { name: '夏日海滩', wall: W.stripe('#8fdcf0', '#a9e6f5', 14), skirt: '#f3dca2', left: F.soft('#f6e0a8', '#e6c986', '#fff2cc'), right: F.soft('#f3dba0', '#e2c480', '#ffefc4'), hall: F.wood('#d8b98a', '#c4a272', 12), view: 'beach', frame: '#ffffff', div: ['#ffffff', '#6fc7dc', '#3f9ab5'], rug: ['#3fb0c9', '#7fd6e6'], door: ['#3f9ab5', '#ffffff'], mat: '#ff7a6b', desk: ['#fff3d8', '#ffffff', '#4fb8cf'], lead: ['#ff9a7a', '#ffc4ae', '#d8604a'], chair: ['#ffd34f', '#ffe89a'], sofa: ['#ffd34f', '#e8b52e', '#ffe48a'], items: { a: 'palm', b: 'surf', c: 'castle', d: 'parasol', e: 'surf', f: 'palm', g: 'castle', h: 'parasol', j: 'castle', k: 'palm', l: 'castle', m: 'castle' } },
  { name: '糖果屋', wall: W.stripe('#ffd3e4', '#ffe6f0', 10), skirt: '#ff9fc0', left: F.tiles('#fff0d8', '#ffdfb8', 17), right: F.tiles('#d8f5ea', '#bfeadb', 17), hall: F.tiles('#ffe0ee', '#ffcadf', 17), view: 'candy', frame: '#ffffff', shape: 'round', div: ['#ffffff', '#ff9fc0', '#e8749c'], rug: ['#a5e0f5', '#cdf0fb'], door: ['#a8703a', '#e0a860'], mat: '#8fd0ff', desk: ['#ffc4d8', '#ffffff', '#c98a5a'], lead: ['#a5703f', '#c98a5a', '#ff8fb8'], chair: ['#8fd0ff', '#c0e6ff'], sofa: ['#b98cff', '#9a6ee0', '#d0b0ff'], items: { a: 'cane', b: 'donut', c: 'cupcake', d: 'cane', e: 'cupcake', f: 'claw', g: 'donut', h: 'cane', j: 'cupcake', k: 'donut', l: 'cupcake', m: 'donut' }, air: 'candy' },
  { name: '女仆咖啡厅', wall: W.stripe('#fbe9e2', '#f5d6ce', 9), skirt: '#8a5a44', left: F.tiles('#f3dccb', '#e6c3b0', 14), right: F.tiles('#efd5c6', '#e0baa8', 14), hall: F.wood('#a8735a', '#956148', 12), view: 'city', frame: '#8a5a44', shape: 'arch', div: ['#fff6ec', '#c98068', '#8a5a44'], rug: ['#6b3f4f', '#8f5a6c'], door: ['#6b4636', '#e8a5b5'], mat: '#fff6ec', desk: ['#fffaf2', '#ffffff', '#a8604a'], lead: ['#7a4a38', '#a86c54', '#54301f'], chair: ['#e58aa6', '#f7b6c8'], sofa: ['#c9586f', '#a8445a', '#e07a8f'], items: { a: 'menu', b: 'cakes', c: 'flowers', d: 'coffee', e: 'cakes', f: 'coffee', g: 'menu', h: 'flowers', j: 'claw', k: 'menu', m: 'flowers' } },
  { name: '放学后教室', wall: W.plain('#f4f1e2'), skirt: '#8fb58f', left: F.wood('#d9ab6c', '#c99a5a', 8), right: F.wood('#d4a566', '#c49454', 8), hall: F.tiles('#cfe0d4', '#c0d4c7', 20), view: 'sunset', frame: '#dfe5ea', div: ['#ffffff', '#a9c9a9', '#6f9a74'], rug: ['#4a7a5c', '#5f9272'], door: ['#6f9a74', '#f4f1e2'], mat: '#c9b27a', desk: ['#e8b878', '#f8d8a4', '#8d9bb0'], lead: ['#6b7f8f', '#93a8b8', '#495a68'], chair: ['#8d9bb0', '#b5c1d2'], sofa: ['#d9a05a', '#b98040', '#edbd7e'], items: { a: 'locker', b: 'locker', c: 'bag', d: 'planet', e: 'locker', f: 'locker', g: 'bag', h: 'bag', j: 'plant', k: 'planet', m: 'bag' } },
  { name: '红叶神社', wall: W.shoji('#fff3dc', '#b5382a'), skirt: '#b5382a', left: F.stone('#b9b3a6', '#8f8a7f', '#c9c3b6'), right: F.stone('#b5afa2', '#8b867b', '#c5bfb2'), hall: F.soft('#d8b07a', '#c4985f', '#e8632f'), view: 'maple', frame: '#2a2028', div: ['#e85a44', '#c0392b', '#7a2119'], rug: ['#b5382a', '#d8604a'], door: ['#7a2119', '#d8432f'], mat: '#c9c3b6', desk: ['#c9824f', '#e8a873', '#8a4a2c'], lead: ['#b5382a', '#e07a5f', '#6b1c14'], chair: ['#2a2028', '#544658'], sofa: ['#8a5a34', '#6f4526', '#a8713f'], items: { a: 'maple', b: 'torii', c: 'stonelamp', d: 'maple', e: 'torii', f: 'maple', g: 'stonelamp', h: 'stonelamp', j: 'maple', k: 'stonelamp', l: 'bonsai', m: 'stonelamp' }, air: 'leaf' },
  { name: '玻璃花房', wall: W.glass('#d5f0ee', '#ffffff', '#6fae6a'), skirt: '#8fc48a', left: F.tiles('#ddd0b6', '#cfc0a2', 13), right: F.tiles('#d8cbb1', '#cabb9d', 13), hall: F.stone('#c9bfa8', '#a89e88', '#d6cdb8'), view: 'forest', frame: '#ffffff', shape: 'arch', div: ['#ffffff', '#b9dcb0', '#7fae78'], rug: ['#6fae6a', '#93c98c'], door: ['#7fae78', '#d5f0ee'], mat: '#e8a5b5', desk: ['#ffffff', '#ffffff', '#8fc48a'], lead: ['#d9b27c', '#f3d8ac', '#a07a48'], chair: ['#ff9fb8', '#ffc4d4'], sofa: ['#ffffff', '#d6e4d2', '#ffffff'], items: { a: 'sunflower', b: 'flowers', c: 'tall', d: 'sunflower', e: 'flowers', f: 'tall', g: 'flowers', h: 'can', j: 'sunflower', k: 'tall', l: 'can', m: 'flowers' }, air: 'petal' },
  { name: '龙之城堡', wall: W.brick('#8d8fa3', '#6d6f85'), skirt: '#55576b', left: F.stone('#8a8ca0', '#666880', '#9a9cb0'), right: F.stone('#84869a', '#62647a', '#9496aa'), hall: F.stone('#7a7c92', '#585a70', '#8a8ca2'), view: 'stained', frame: '#4a4c60', shape: 'arch', div: ['#b5b7c9', '#7a7c92', '#4a4c60'], rug: ['#8a2f3f', '#b5485a'], door: ['#3b3d50', '#8a5a34'], mat: '#8a2f3f', desk: ['#8a5a3f', '#b5805f', '#5a3828'], lead: ['#c9a24a', '#f2d27a', '#7a2f3f'], chair: ['#5a3f8a', '#7f60b5'], sofa: ['#8a2f3f', '#6b2230', '#a8485a'], items: { a: 'torch', b: 'armor', c: 'torch', d: 'gold', e: 'armor', f: 'torch', g: 'gold', h: 'chest', j: 'gold', k: 'armor', l: 'gold', m: 'chest' }, air: 'ember' },
  { name: '复古游戏厅', wall: W.dots('#4a3088', '#6a4ab5'), skirt: '#ff4f9a', left: F.carpet('#2f2468', '#ff4f9a', '#ffd34f'), right: F.carpet('#24306b', '#3dc8f5', '#ffd34f'), hall: F.tiles('#3b2f78', '#2c225e', 18), view: 'city', frame: '#ffd34f', div: ['!#ffd34f', '#6a4ab5', '#3b2f78'], rug: ['#d8487a', '#ff7aa8'], door: ['#ffd34f', '#ff4f9a'], mat: '#3dc8f5', desk: ['#3dc8f5', '#a5ecff', '#2a5a9a'], lead: ['#ffd34f', '#fff0a8', '#c97a2a'], chair: ['#ff4f9a', '#ff9ac4'], sofa: ['#ff7a3a', '#d95e22', '#ffa06b'], items: { a: 'arcade', b: 'claw', c: 'arcade', d: 'vending', e: 'arcade', f: 'claw', g: 'arcade', h: 'neon', j: 'arcade', k: 'claw', l: 'gifts', m: 'gifts' } },
  { name: '云上神殿', wall: W.panel('#eaf4ff', '#c9def2'), skirt: '#e0c46a', left: F.marble('#d9e5f3', '#c0d1e6', '#dcbf68'), right: F.marble('#d2e0f1', '#b8cbe3', '#dcbf68'), hall: F.soft('#b9d8f6', '#ffffff', '#a4c9ee'), view: 'clouds', frame: '#e0c46a', shape: 'arch', div: ['#ffffff', '#dfe8f2', '#c9a94a'], rug: ['#8fb8e8', '#b8d6f5'], door: ['#c9a94a', '#ffffff'], mat: '#ffffff', desk: ['#ffffff', '#fff6d8', '#d8c07a'], lead: ['#e8cf80', '#fff3c4', '#b8983f'], chair: ['#8fb8e8', '#b8d6f5'], sofa: ['#ffffff', '#d4e6f7', '#ffffff'], items: { a: 'column', b: 'harp', c: 'column', d: 'cloud', e: 'column', f: 'column', g: 'cloud', h: 'cloud', j: 'harp', k: 'column', l: 'cloud', m: 'cloud' }, air: 'star' },
  { name: '沙漠遗迹', wall: W.brick('#e8c78a', '#cfa765'), skirt: '#2f7f8f', left: F.stone('#ecd29c', '#cbaa6c', '#f4deae'), right: F.stone('#e6ca92', '#c4a264', '#efd8a6'), hall: F.soft('#efcf8f', '#dcb76f', '#f9e2b0'), view: 'desert', frame: '#b5813f', div: ['#f9e2b0', '#d9b06a', '#a87f3f'], rug: ['#2f7f8f', '#4fa3b2'], door: ['#a87f3f', '#2f7f8f'], mat: '#c04a3a', desk: ['#f3d9a0', '#fff0c8', '#c08a45'], lead: ['#2f7f8f', '#e0b84f', '#1f5a68'], chair: ['#c04a3a', '#e07a60'], sofa: ['#c9743a', '#a85c28', '#e09458'], items: { a: 'cactus', b: 'sphinx', c: 'urn', d: 'cactus', e: 'sphinx', f: 'urn', g: 'urn', h: 'cactus', j: 'cactus', k: 'urn', l: 'gold', m: 'urn' } },
  { name: '万圣夜', wall: W.stripe('#4a2f6b', '#553878', 8), skirt: '#2a1a40', left: F.wood('#6b4a5a', '#583a4a', 12), right: F.wood('#64465a', '#52374a', 12), hall: F.soft('#5a6a48', '#48573a', '#6d7f58'), view: 'spooky', frame: '#17101f', shape: 'arch', div: ['#8a5ab5', '#4a2f6b', '#2a1a40'], rug: ['#e8782a', '#ff9f4f'], door: ['#17101f', '#6a3f8f'], mat: '#e8782a', desk: ['#7a5468', '#a07a90', '#4a2f40'], lead: ['#2a1a40', '#8a5ab5', '#17101f'], chair: ['#e8782a', '#ffa860'], sofa: ['#3f2a5a', '#2d1c44', '#553a78'], items: { a: 'web', b: 'pumpkin', c: 'candles', d: 'cauldron', e: 'pumpkin', f: 'tomb', g: 'pumpkin', h: 'tomb', j: 'pumpkin', k: 'pumpkin', l: 'tomb', m: 'pumpkin' }, air: 'bat' },
  { name: '服务器机房', wall: W.panel('#3f4a5c', '#556277', '!#3df58a'), skirt: '#28303d', left: F.metal('#5a6678', '#475264', '!#3df58a'), right: F.metal('#556173', '#434e5f', '!#4fc3ff'), hall: F.tiles('#667286', '#5c687b', 20), view: 'blinds', frame: '#28303d', div: ['#8fa0b8', '#556277', '#28303d'], rug: ['#28303d', '#3f4a5c'], door: ['#28303d', '#6f8099'], mat: '#ffb84f', desk: ['#7a879c', '#a9b6cb', '#3f4a5c'], lead: ['#28303d', '#4fc3ff', '#1a2029'], chair: ['#4fc3ff', '#9ae0ff'], sofa: ['#556277', '#434f62', '#6f7d94'], items: { a: 'rack', b: 'rack', c: 'cables', d: 'rack', e: 'rack', f: 'rack', g: 'cables', h: 'rack', j: 'rack', k: 'console', m: 'cables' }, air: 'data' },
];

/** 随机挑一间，不和上一间相同（last：上一间的下标，第一次打开为空）。上一间由界面记 */
export function pickRoom(last: number | null, rand: () => number = Math.random): number {
  const rest = ROOMS.map((_, i) => i).filter(i => i !== last);
  return rest[Math.floor(rand() * rest.length)];
}

/* ---------------- 画一间 ---------------- */
/** 不动的底 */
export function paintRoom(g: G, R: Room, n: boolean, plan: Plan) {
  const p = painter(g, n);
  const { W: W0, H: H0, wall: B } = plan;
  const top = FLOOR;
  // 相邻两间地板不同，一眼看出是两台机器
  plan.rooms.forEach((r, i) => (i % 2 ? R.right : R.left)(p, r.x0, top, r.x1 - r.x0, HALL - top));
  R.hall(p, 0, HALL, W0, H0 - HALL);
  // 后墙和窗
  R.wall(p, 0, 0, W0, top - 9);
  p(0, top - 9, W0, 9, R.skirt);
  p(0, top - 9, W0, 1, '#ffffff33');
  p(0, top - 2, W0, 2, '#00000030');
  p(0, top, W0, 4, '#00000018');
  for (const x of [9, W0 - 37]) win(p, x, 18, 28, 44, n, V[R.view], R.frame, R.shape ?? 'rect');
  // 大白板
  const { x, y, w, h } = B;
  p(x - 3, y - 2, w + 8, h + 7, '#00000033');
  p(x - 4, y - 4, w + 8, h + 8, R.frame);
  p(x - 4, y - 4, w + 8, 1, '#ffffff55');
  p(x - 1, y - 1, w + 2, h + 2, n ? '!#c9cbdc' : '#fcfdff');
  // 笔槽
  const m0 = x + Math.round(w / 2) - 36;
  p(m0, y + h + 3, 140, 4, R.skirt);
  for (const [k, c] of [[16, '#d8573c'], [34, '#2f7df0'], [52, '#12a06a'], [102, '#2a2e38']] as const) p(m0 + k, y + h + 1, 11, 3, c);
  p(m0 + 76, y + h, 14, 4, '#3b4256');
  // 隔墙、前墙（过道处开门）
  const [l, m, d] = R.div;
  for (const r of plan.rooms.slice(1)) {
    p(r.x0 - WALL_R, top - 9, WALL_R * 2, HALL - top + 9, m);
    p(r.x0 - WALL_R, top - 9, 2, HALL - top + 9, l);
    p(r.x0 + WALL_R - 2, top - 9, 2, HALL - top + 9, d);
  }
  let x0 = 0;
  for (const q of [...plan.rooms.flatMap(r => r.aisles), W0 + DOOR_R]) {
    const u = q - DOOR_R - x0;
    p(x0, FRONT, u, 6, l);
    p(x0, FRONT + 6, u, 9, m);
    p(x0, FRONT + 14, u, 1, d);
    p(x0, FRONT + 15, u, FRONT_END - FRONT - 15, '#00000020');
    x0 = q + DOOR_R;
  }
  // 每个主控台一块地毯；大门
  for (const { x: c, y: b } of plan.leads) {
    p(c - RUG_R, b - 42, RUG_R * 2, 66, R.rug[0]);
    p(c - RUG_R + 4, b - 38, RUG_R * 2 - 8, 58, R.rug[1]);
    p(c - RUG_R + 8, b - 34, RUG_R * 2 - 16, 50, R.rug[0]);
  }
  const e = plan.door.y;
  p(0, e - 34, 8, 46, R.door[0]);
  p(0, e - 31, 5, 40, R.door[1]);
  p(8, e - 26, 34, 30, R.mat);
  p(11, e - 23, 28, 24, '#ffffff30');
}

/** 摆件、沙发、两张台子，跟人一起按前后排序 */
export function roomProps(R: Room, plan: Plan): Prop[] {
  const out: Prop[] = [];
  for (const { x, y, key } of plan.slots) {
    const name = R.items[key];
    if (!name) continue;
    out.push({
      y,
      draw: (g, n, t) => {
        const p = painter(g, n);
        p(x - 10, y - 1, 20, 2, '#00000028');
        I[name](p, x, y, t);
      },
    });
  }
  const [a, b, c] = R.sofa;
  for (const { x, y } of plan.sofas)
    out.push({
      y,
      draw: (g, n) => {
        const p = painter(g, n);
        p(x - 48, y - 15, 96, 14, a);
        p(x - 48, y - 5, 96, 8, b);
        p(x - 1, y - 14, 1, 12, b);
        p(x - SOFA_R, y - 19, 8, 22, c);
        p(x + SOFA_R - 8, y - 19, 8, 22, c);
      },
    });
  // 待审核、需要人处理的台子：人站在前面，把稿子放上去
  for (const [q, color] of [[plan.review, '#1d8fe0'], [plan.human, '#d97a06']] as const) out.push(tray(q.x, q.y - 40, color));
  return out;
}

const tray = (x: number, y: number, c: string): Prop => ({
  y,
  draw: (g, n) => {
    const p = painter(g, n);
    p(x - 20, y - 16, 40, 18, '#6b4a35');
    p(x - TRAY_R, y - 20, TRAY_R * 2, 6, '#a97a52');
    p(x - TRAY_R, y - 20, TRAY_R * 2, 1, '#c99a6c');
    p(x - 12, y - 25, 22, 6, c);
    p(x - 10, y - 28, 18, 5, '#ffffff');
    p(x - 8, y - 30, 18, 4, '#eef3fa');
    p(x - 10, y - 11, 20, 8, '#54392a');
    p(x - 3, y - 8, 6, 2, '#d8b48a');
  },
});

/** 工位：桌子（盖住人的下半身）。lead 是主控台，宽一些；team 是团队颜色，插一面小旗 */
export function desk(g: G, x: number, y: number, n: boolean, R: Room, o: { lead?: boolean; team?: string }) {
  const p = painter(g, n);
  const w = (o.lead ? LEAD_R : DESK_R) * 2;
  const [top, edge, front] = o.lead ? R.lead : R.desk;
  p(x - w / 2 + 2, y + 5, w - 4, 3, '#00000033');
  p(x - w / 2, y - 14, w, 7, top);
  p(x - w / 2, y - 14, w, 1, edge);
  p(x - w / 2 + 1, y - 7, w - 2, 13, front);
  p(x - w / 2 + 1, y - 7, w - 2, 1, '#00000030');
  if (o.lead) {
    p(x - 8, y - 4, 16, 7, '#f0b04a');
    p(x - 6, y - 2, 12, 3, front);
  } else {
    p(x - w / 2 + 4, y - 4, 11, 8, '#00000018');
    p(x + w / 2 - 15, y - 4, 11, 8, '#00000018');
  }
  // 杯子
  p(x + w / 2 - 9, y - 18, 5, 5, '#ffffff');
  p(x + w / 2 - 4, y - 17, 1, 3, '#ffffff');
  p(x + w / 2 - 9, y - 13, 5, 1, '#00000022');
  if (o.team) {
    // 团队小旗
    const fx = x - w / 2 + 5;
    p(fx, y - 30, 1, 17, '#5d4030');
    p(fx + 1, y - 30, 8, 5, `!${o.team}`);
    p(fx + 1, y - 26, 8, 1, '#00000030');
  }
}
export function chair(g: G, x: number, y: number, n: boolean, R: Room) {
  const p = painter(g, n);
  p(x - 9, y - 32, 18, 19, R.chair[0]);
  p(x - 8, y - 31, 16, 3, R.chair[1]);
}
