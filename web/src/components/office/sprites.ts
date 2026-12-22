/* ==========================================================================
   像素小人（default/main#775）：照原作者的设定重画成 58×64 的像素图，服装不改。
   形象不是本项目原创，不适用仓库的 MIT 许可，来源和许可见同目录 CREDITS.md：
   - DeepSeek 鲸鱼娘：原角色「溟月」© 上善无形，女仆装版 © ZipZipPipe，CC BY-NC-SA 4.0（这里的像素图同样按 CC BY-NC-SA 4.0）
   - Claude、GPT：© ZipZipPipe「AI娘化」，需署名、不可商用
   - 「其他模型」是自己画的
   画的时候以 x = 0 为中线、y = 52 为脚底；上面留 7 行给呆毛和龙角
   ========================================================================== */
import type { Character } from './model';

export type Dir = 'front' | 'left' | 'right' | 'back';
export type Pose = 'stand' | 'walk' | 'type' | 'read' | 'hand' | 'cheer' | 'carry' | 'sleep' | 'faint' | 'snack';

export const SW = 58;
export const SH = 64;
const OY = 7;
export const FOOT = 52 + OY;
const CX = 29;

interface Look {
  hair: string; hairD: string; hairL: string; tip: string;
  eye: string; eyeD: string; eyeL: string;
  sleeve: string; sleeveD: string; cuff: string;
  line: string;
  /** 刘海：从 x = -11 到 10 每一列垂到哪一行 */
  bang: number[];
  /** 后发垂到哪一行、多宽；鬓角垂到哪一行 */
  back: number; backW: number; lock: number;
}

const SKIN = '#ffe3d0';
const SKIN_D = '#f5bfa4';

export const LOOK: Record<Character, Look> = {
  deepseek: {
    hair: '#4459b6', hairD: '#32428f', hairL: '#8ea6ee', tip: '#6fa8e2',
    eye: '#4b8fe0', eyeD: '#1f2f70', eyeL: '#a8dcff',
    sleeve: '#2c3266', sleeveD: '#1f234c', cuff: '#ffffff', line: '#161a3a',
    bang: [19, 19, 18, 17, 16, 17, 18, 17, 16, 17, 19, 19, 17, 16, 17, 18, 17, 16, 17, 18, 19, 19], back: 43, backW: 14, lock: 33,
  },
  claude: {
    hair: '#e0713a', hairD: '#b04e20', hairL: '#ffb083', tip: '#e98a50',
    eye: '#d98324', eyeD: '#5f2c12', eyeL: '#ffd37a',
    sleeve: '#fbf3e8', sleeveD: '#dcccba', cuff: '#8a5a3c', line: '#3a1c12',
    bang: [20, 20, 19, 18, 18, 17, 17, 18, 17, 16, 15, 16, 17, 17, 18, 17, 17, 18, 18, 19, 20, 20], back: 47, backW: 14, lock: 37,
  },
  gpt: {
    hair: '#f1eefb', hairD: '#bfb5de', hairL: '#ffffff', tip: '#d6ccf0',
    eye: '#8f82bd', eyeD: '#4a3f74', eyeL: '#ddd3fa',
    sleeve: '#f7f4ff', sleeveD: '#cbc0e6', cuff: '#a99bd0', line: '#3a3159',
    bang: [20, 20, 19, 18, 17, 18, 18, 17, 18, 19, 20, 19, 18, 17, 18, 18, 17, 17, 18, 19, 20, 20], back: 45, backW: 13, lock: 34,
  },
  other: {
    hair: '#8b6b9c', hairD: '#64487a', hairL: '#b99acb', tip: '#8b6b9c',
    eye: '#7a4fa0', eyeD: '#3d2454', eyeL: '#d8b4f2',
    sleeve: '#f2c14e', sleeveD: '#cf9a2c', cuff: '#ffffff', line: '#2c2036',
    bang: [18, 18, 17, 16, 16, 17, 17, 16, 15, 15, 16, 17, 17, 16, 16, 17, 16, 16, 16, 17, 18, 18], back: 25, backW: 12, lock: 23,
  },
};

type P = (x: number, y: number, c: string, w?: number, h?: number) => void;

function layer() {
  const c = document.createElement('canvas');
  c.width = SW;
  c.height = SH;
  const g = c.getContext('2d', { willReadFrequently: true })!;
  g.translate(0, OY);
  const p: P = (x, y, col, w = 1, h = 1) => {
    g.fillStyle = col;
    g.fillRect(CX + x, y, w, h);
  };
  return { c, g, p };
}

/** 左右对称的一行一行：从 y 开始，每行半宽 */
function rows(p: P, y: number, half: number[], c: string, dx = 0) {
  half.forEach((h, i) => h > 0 && p(dx - h, y + i, c, h * 2));
}

/** 给不透明的部分描一圈 1 像素的边 */
function outline(g: CanvasRenderingContext2D, color: string) {
  const d = g.getImageData(0, 0, SW, SH);
  const a = d.data;
  const solid = (x: number, y: number) => x >= 0 && y >= 0 && x < SW && y < SH && a[(y * SW + x) * 4 + 3] > 0;
  const hit: [number, number][] = [];
  for (let y = 0; y < SH; y++)
    for (let x = 0; x < SW; x++)
      if (!solid(x, y) && (solid(x - 1, y) || solid(x + 1, y) || solid(x, y - 1) || solid(x, y + 1))) hit.push([x, y]);
  g.fillStyle = color;
  for (const [x, y] of hit) g.fillRect(x, y, 1, 1);
}

const NAVY = '#2c3266';
const NAVY_D = '#1f234c';
const GOLD = '#d9b46a';
const mir = (s: number, x: number, w: number) => (s < 0 ? -x - w : x);

function tail(p: P, m: Character, f: number) {
  const s = f % 2 ? 1 : 0;
  if (m === 'deepseek') {
    // 藏青鲸尾，肚皮一侧发白，尾叶上翘
    p(9, 43, NAVY, 6, 5);
    p(9, 48, '#c9d3f2', 6, 1);
    p(14, 41, NAVY, 5, 6);
    p(15, 47, '#c9d3f2', 3, 1);
    p(18, 35 - s, NAVY, 4, 9);
    p(18, 44, '#c9d3f2', 2, 2);
    p(20, 42, '#c9d3f2', 1, 2);
    p(20, 31 - s, NAVY, 3, 5);
    p(16, 26 - s, '#3a4488', 3, 3);
    p(17, 28 - s, '#3a4488', 4, 3);
    p(15, 25 - s, '#3a4488', 2, 2);
    p(22, 28 - s, '#3a4488', 3, 3);
    p(24, 26 - s, '#3a4488', 3, 3);
    p(26, 25 - s, '#3a4488', 1, 2);
  }
  if (m === 'gpt') {
    // 淡紫龙尾，鳞片格纹
    const a = '#cabdea';
    const b = '#a08fce';
    p(9, 45, a, 8, 5);
    p(16, 42, a, 5, 7);
    p(20, 37, a, 4, 9);
    p(22, 31 - s, a, 3, 8);
    p(24, 28 - s, a, 2, 5);
    p(25, 26 - s, '#efe9ff', 1, 3);
    for (const [x, y] of [[11, 46], [13, 48], [15, 46], [17, 44], [18, 47], [20, 45], [21, 41], [22, 39], [23, 43], [23, 35], [24, 32]]) p(x, y, b);
  }
}

/** 龙翼：在头发后面，从肩膀向两边撑开 */
function wings(p: P, f: number) {
  const d = f % 2 ? 1 : 0;
  for (const s of [-1, 1]) {
    const w = (x: number, y: number, c: string, n: number, h = 1) => p(mir(s, x, n), y + d, c, n, h);
    // 翼膜
    w(12, 27, '#dfd6f7', 13, 5);
    w(15, 24, '#dfd6f7', 9, 3);
    w(18, 21, '#dfd6f7', 6, 3);
    w(12, 32, '#cfc3ee', 4, 4);
    w(17, 32, '#cfc3ee', 4, 3);
    w(22, 32, '#cfc3ee', 3, 3);
    // 翼骨
    w(11, 26, '#a493d4', 4, 2);
    w(14, 23, '#a493d4', 3, 3);
    w(17, 20, '#a493d4', 3, 3);
    w(20, 18, '#a493d4', 3, 3);
    w(23, 19, '#a493d4', 2, 3);
    w(25, 22, '#a493d4', 1, 9);
    w(20, 21, '#b9abdf', 1, 11);
    w(16, 25, '#b9abdf', 1, 7);
  }
}

function headgear(p: P, m: Character, dx: number, back: boolean, f: number) {
  if (m === 'deepseek') {
    // 弯月呆毛
    p(dx, 0, '#32428f', 2, 3);
    p(dx - 1, -2, '#4459b6', 3, 2);
    p(dx - 4, -4, '#4459b6', 4, 2);
    p(dx - 8, -4, '#4459b6', 4, 2);
    p(dx - 10, -3, '#4459b6', 2, 2);
    p(dx - 11, -1, '#32428f', 1, 2);
    // 白色荷叶边头带
    const W = '#ffffff';
    const w = '#c5cfee';
    p(dx - 6, 3, W, 12, 2);
    for (const s of [-1, 1]) {
      for (const [x, y, n] of [[6, 4, 3], [8, 5, 2], [9, 6, 2], [10, 7, 2], [11, 8, 2], [11, 9, 2], [12, 10, 1]]) p(mir(s, x, n) + dx, y, W, n);
      for (const [x, y] of [[7, 5], [9, 7], [10, 8], [11, 10]]) p(mir(s, x, 1) + dx, y, w);
    }
    for (const x of [-5, -2, 1, 4]) p(dx + x, 3, w);
    // 鲸鳍耳：藏青，向外下垂，底下一道白荷叶边；上面扎浅蓝蝴蝶结
    const d = f % 2 ? 1 : 0;
    for (const s of [-1, 1]) {
      const q = (x: number, y: number, c: string, n: number, h = 1) => p(mir(s, x, n) + dx, y, c, n, h);
      q(11, 14, NAVY, 3, 3);
      q(13, 15, NAVY, 3, 3);
      q(16, 16 + d, NAVY, 2, 3);
      q(18, 18 + d, NAVY, 2, 1);
      q(12, 17, '#e6ecff', 2);
      q(14, 18, '#e6ecff', 2);
      q(16, 19 + d, '#e6ecff', 2);
      q(11, 11, '#6fb2ee', 2, 3);
      q(14, 11, '#6fb2ee', 2, 3);
      q(13, 12, '#3f78c4', 1);
    }
  }
  if (m === 'claude') {
    // 向日葵发饰，下面黑缎带和流苏
    const x = (back ? -13 : 8) + dx;
    p(x, 7, '#a8431a', 5, 7);
    p(x - 1, 8, '#a8431a', 7, 5);
    p(x + 1, 7, '#ee8f4a', 1, 7);
    p(x + 3, 7, '#ee8f4a', 1, 7);
    p(x - 1, 9, '#ee8f4a', 7, 1);
    p(x - 1, 11, '#ee8f4a', 7, 1);
    p(x + 1, 9, '#7a2d10', 3, 3);
    p(x + 2, 10, '#ffd68a', 1, 1);
    p(x + 1, 14, '#262024', 5, 2);
    p(x + 1, 16, '#262024', 2, 3);
    p(x + 4, 16, '#262024', 2, 2);
    p(x + 3, 16, '#fbf3e8', 1, 6);
    p(x + 5, 18, '#fbf3e8', 1, 4);
    p(x + 3, 21, GOLD, 1, 1);
    p(x + 5, 21, GOLD, 1, 1);
  }
  if (m === 'gpt') {
    // 盘起来的淡紫龙角、尖耳、两侧银色绳结
    p(dx - 1, 2, '#d6ccf0', 1, 3);
    p(dx, 1, '#d6ccf0', 3, 1);
    for (const s of [-1, 1]) {
      const q = (x: number, y: number, c: string, n: number, h = 1) => p(mir(s, x, n) + (back ? 0 : dx), y, c, n, h);
      q(5, 3, '#b3a5dc', 5, 3);
      q(8, 0, '#cabdea', 4, 4);
      q(10, -3, '#cabdea', 3, 4);
      q(8, -5, '#cabdea', 4, 2);
      q(6, -4, '#efe9ff', 2, 2);
      q(7, 3, '#8f80bf', 4);
      q(9, 1, '#8f80bf', 3);
      q(10, -1, '#8f80bf', 3);
      q(10, -3, '#8f80bf', 2);
      if (!back) {
        q(11, 18, SKIN, 3, 2);
        q(14, 17, SKIN, 2);
      }
      q(10, 11, '#8a7fae', 3, 3);
      q(11, 12, '#f1eefb', 1);
    }
  }
  if (m === 'other') {
    // 头戴耳机
    p(dx - 10, 4, '#3b3f50', 20, 1);
    p(dx - 13, 14, '#f2c14e', 3, 6);
    p(dx + 10, 14, '#f2c14e', 3, 6);
    p(dx - 12, 7, '#3b3f50', 1, 7);
    p(dx + 11, 7, '#3b3f50', 1, 7);
  }
}

/** 衣服。b：走路时上下颠一像素；back：背面 */
function outfit(p: P, m: Character, b: number, back: boolean) {
  const R = (y: number, h: number[], c: string) => rows(p, y + b, h, c);
  const q = (x: number, y: number, c: string, w = 1, h = 1) => p(x, y + b, c, w, h);
  if (m === 'deepseek') {
    const W = '#ffffff';
    const w = '#bcc8ec';
    // 裙底白荷叶边、藏青裙、中间一片宝蓝、金线
    R(45, [13, 13], W);
    for (let x = -13; x < 13; x += 2) q(x, 46, w);
    R(34, [6, 7, 8, 9, 10, 10, 11, 11, 12, 12, 12], NAVY);
    for (const x of [-8, 7]) q(x, 37, NAVY_D, 1, 8);
    R(43, [12], GOLD);
    if (back) {
      R(26, [3, 6, 6, 6, 6, 6, 5, 5], NAVY);
      return;
    }
    R(40, [5, 6, 6, 6, 6], '#4360c4');
    for (const x of [-4, -1, 2]) q(x, 41, '#6d86de', 1, 4);
    q(-7, 36, GOLD, 1, 7);
    q(6, 36, GOLD, 1, 7);
    q(-12, 43, GOLD, 24);
    // 裙角的小蝴蝶结
    for (const x of [-9, 6]) {
      q(x, 41, '#f1d9a0');
      q(x + 2, 41, '#f1d9a0');
      q(x + 1, 42, '#f1d9a0');
    }
    // 上身：白色褶边前襟、两条背带、领结、腰封金扣
    R(26, [3, 6, 6, 6, 6, 6], NAVY);
    q(-3, 28, W, 6, 4);
    q(-1, 30, '#8f9ccc', 2);
    q(-6, 27, W, 2, 4);
    q(4, 27, W, 2, 4);
    q(-6, 28, w);
    q(5, 28, w);
    q(-6, 30, w);
    q(5, 30, w);
    q(-4, 26, NAVY_D, 3, 2);
    q(1, 26, NAVY_D, 3, 2);
    q(-1, 26, '#6fb2ee', 2, 2);
    q(-2, 28, NAVY_D, 1, 2);
    q(1, 28, NAVY_D, 1, 2);
    q(-5, 32, NAVY_D, 10, 2);
    q(-3, 32, GOLD);
    q(2, 32, GOLD);
    // 椭圆白围裙，荷叶边，右下角绣一条小鲸鱼
    R(34, [5, 5, 6, 6, 6, 6, 5, 4], W);
    for (const [x, y] of [[-5, 34], [4, 34], [-6, 36], [5, 36], [-6, 38], [5, 38], [-5, 40], [4, 40], [-3, 41], [-1, 41], [1, 41], [3, 41]]) q(x, y, w);
    q(0, 38, '#3f55b0', 3, 2);
    q(3, 38, '#3f55b0');
    q(4, 37, '#3f55b0');
    q(1, 36, '#6fb2ee');
    return;
  }
  if (m === 'claude') {
    const I = '#fbf3e8';
    const i = '#dcccba';
    const K = '#262024';
    const O = '#d9642b';
    // 象牙白荷叶边裙底、长裙
    R(46, [14, 14, 14], I);
    for (let x = -14; x < 14; x += 2) q(x, 48, i);
    R(34, [6, 7, 8, 9, 10, 10, 11, 11, 12, 12, 13, 13, 13], I);
    if (back) {
      R(26, [3, 6, 7, 7, 6, 6, 5, 5], I);
      // 背后垂到裙摆的两条黑缎带
      q(-2, 38, O, 4, 5);
      q(-6, 38, K, 4, 8);
      q(2, 38, K, 4, 8);
      q(-6, 45, GOLD, 4);
      q(2, 45, GOLD, 4);
      return;
    }
    for (const x of [-4, -1]) q(x, 36, i, 1, 9);
    // 两侧掀起，露出黑色衬裙，金边
    for (let y = 40; y <= 46; y++) {
      const h = [10, 11, 11, 12, 12, 13, 13][y - 40];
      const t = Math.max(7, 12 - Math.floor((y - 39) * 0.9));
      if (h < t) continue;
      q(-h, y, K, h - t + 1);
      q(t - 1, y, K, h - t + 1);
      q(-t, y, GOLD);
      q(t - 1, y, GOLD);
    }
    q(-13, 45, GOLD, 6);
    q(7, 45, GOLD, 6);
    q(-11, 43, O, 2, 1);
    q(9, 43, O, 2, 1);
    // 橙色斜襟
    for (let y = 34; y <= 44; y++) q(1, y, O, 2 + Math.floor((y - 34) / 3));
    q(1, 45, GOLD, 5);
    for (const [x, y] of [[-6, 45], [-4, 44], [-3, 45], [-1, 44], [0, 45]]) q(x, y, '#eba277');
    // 腰两侧的向日葵和黑蝴蝶结
    for (const x of [-9, 6]) {
      q(x, 36, O, 3, 3);
      q(x + 1, 37, '#ffd68a');
      q(x - 1, 39, K, 2, 2);
      q(x + 2, 39, K, 2, 2);
      q(x + 1, 39, K, 1, 3);
    }
    // 上身：高领、向日葵胸针、黑色领巾、荷叶边、黑束腰金扣
    R(25, [3, 5, 7, 7, 7, 6], I);
    q(-5, 30, i, 10);
    q(-1, 28, K, 2, 3);
    q(-2, 28, K, 1, 2);
    q(1, 28, K, 1, 2);
    q(-2, 26, '#a8431a', 4, 2);
    q(-1, 26, '#ffd68a', 2, 1);
    q(-5, 31, K, 10, 3);
    q(-3, 32, GOLD);
    q(2, 32, GOLD);
    q(-5, 34, GOLD, 4);
    q(3, 34, GOLD, 2);
    return;
  }
  if (m === 'gpt') {
    const W = '#fdfbff';
    const w = '#d3c8ee';
    const S = '#8a7fae';
    // 拖地白裙，荷叶边垂褶，银链和绳结
    R(46, [13, 14, 14], w);
    for (let x = -14; x < 14; x += 3) q(x, 48, W, 2);
    R(34, [6, 7, 8, 9, 9, 10, 11, 11, 12, 12, 13, 13], W);
    for (const [x, y] of [[-7, 38], [-3, 36], [2, 38], [6, 38], [-10, 42], [9, 42]]) q(x, y, w, 1, 46 - y);
    R(26, [2, 5, 5, 5, 5, 5, 5, 5], W);
    if (back) return;
    q(-2, 25, W, 4, 1);
    q(-1, 27, '#b3a5dc', 2, 3);
    q(-4, 31, w, 8);
    q(-6, 33, S, 12, 1);
    for (const x of [-5, -2, 1]) q(x, 34, S);
    q(3, 33, S, 4, 4);
    q(4, 34, W, 2, 2);
    q(4, 37, S, 1, 5);
    q(6, 37, S, 1, 3);
    for (const [x, y] of [[-10, 42], [7, 42], [-1, 43]]) {
      q(x, y, S, 3, 3);
      q(x + 1, y + 1, W);
    }
    return;
  }
  // 其他模型：黄卫衣、灰百褶裙
  R(35, [6, 7, 8, 8, 9, 9, 9, 10], '#4b5163');
  for (const x of [-5, -1, 3]) q(x, 36, '#343848', 1, 7);
  q(-10, 42, '#ffffff', 20);
  R(26, [3, 5, 6, 6, 6, 6, 6, 6, 6], '#f2c14e');
  q(-6, 31, '#cf9a2c', 12);
  if (!back) {
    q(-2, 28, '#ffffff', 1, 4);
    q(1, 28, '#ffffff', 1, 4);
  }
}

function eyes(p: P, k: Look, dx: number, mode: 'open' | 'shut' | 'happy' | 'x', side: number) {
  for (const s of [-1, 1]) {
    // 侧过脸时，远的那只眼睛窄一点
    const far = side !== 0 && s === -side;
    const w = far ? 3 : 4;
    const x = (s < 0 ? -7 : 3) + dx + (far && s < 0 ? 1 : 0);
    if (mode === 'shut') {
      p(x, 21, k.eyeD, w, 1);
      p(s < 0 ? x - 1 : x + w, 20, k.eyeD);
      continue;
    }
    if (mode === 'happy') {
      p(x, 21, k.eyeD);
      p(x + 1, 20, k.eyeD, w - 2, 1);
      p(x + w - 1, 21, k.eyeD);
      continue;
    }
    if (mode === 'x') {
      for (let i = 0; i < 3; i++) {
        p(x + i, 19 + i, k.eyeD);
        p(x + 2 - i, 19 + i, k.eyeD);
      }
      continue;
    }
    p(x, 18, k.eyeD, w, 1);
    p(s < 0 ? x - 1 : x + w, 19, k.eyeD);
    p(x, 19, '#ffffff', w, 4);
    const ix = s < 0 ? x + (w - 3) : x;
    p(ix, 19, k.eyeD, 3, 2);
    p(ix, 21, k.eye, 3, 1);
    p(ix, 22, k.eyeL, 3, 1);
    p(ix, 19, '#ffffff', 1, 1);
    p(ix + 2, 21, k.eyeL, 1, 1);
  }
}

function prop(p: P, m: Character, y: number, snack: boolean) {
  if (snack && m === 'deepseek') {
    // 一大碗白米饭
    p(-6, y - 5, '#9fb0d4', 12, 5);
    p(-4, y - 6, '#9fb0d4', 8, 1);
    p(-5, y - 4, '#ffffff', 10, 4);
    p(-3, y - 5, '#ffffff', 6, 1);
    p(-6, y, '#e34b4b', 12, 2);
    p(-5, y + 2, '#c93a3a', 10, 2);
    p(-3, y + 4, '#a92d2d', 6, 1);
  } else if (snack && m === 'claude') {
    // 红茶
    p(-5, y - 2, '#ffffff', 9, 6);
    p(-4, y - 2, '#b5562c', 7, 2);
    p(4, y - 1, '#ffffff', 2, 3);
    p(-7, y + 4, '#f0b04a', 13, 1);
    p(-2, y - 5, '#e9dccb', 1, 2);
    p(1, y - 6, '#e9dccb', 1, 2);
  } else if (snack && m === 'gpt') {
    // 发光的算力芯片
    p(-5, y - 3, '#12151b', 10, 8);
    p(-3, y - 1, '#1fc79c', 6, 4);
    p(-1, y, '#d5fff2', 2, 2);
    for (const i of [-4, -1, 2]) {
      p(i, y - 4, '#c9a65a', 2, 1);
      p(i, y + 5, '#c9a65a', 2, 1);
    }
  } else {
    // 摊开的书
    const c = m === 'claude' ? '#a5402a' : '#4f6db8';
    p(-8, y - 3, c, 16, 8);
    p(-7, y - 3, '#fff8ea', 6, 7);
    p(1, y - 3, '#fff8ea', 6, 7);
    for (const i of [-1, 1, 3]) {
      p(-6, y + i - 1, '#cdbb9d', 4, 1);
      p(2, y + i - 1, '#cdbb9d', 4, 1);
    }
  }
}

const cache = new Map<string, HTMLCanvasElement>();

export interface Draw {
  model: Character;
  dir?: Dir;
  pose?: Pose;
  /** 动作的第几帧（0–3） */
  f?: number;
  blink?: boolean;
  happy?: boolean;
}

export function sprite(o: Draw): HTMLCanvasElement {
  const { model: m, dir = 'front', pose = 'stand', f = 0, blink = false, happy = false } = o;
  const key = [m, dir, pose, f, blink, happy].join('|');
  const had = cache.get(key);
  if (had) return had;
  const k = LOOK[m];
  const { c, g, p } = layer();
  const back = dir === 'back';
  const side = dir === 'left' ? -1 : dir === 'right' ? 1 : 0;
  const dx = side * 2; // 五官往走的方向偏
  const bob = pose === 'walk' ? (f % 2 ? 1 : 0) : 0;
  g.translate(0, pose === 'sleep' ? 2 : 0);

  if (m === 'gpt') wings(p, pose === 'walk' ? f : 0);
  if (!back) tail(p, m, f);

  // 后发：分两层，下半截渐变到发梢色，末端分成几绺
  const b = k.back;
  const sway = side ? -side : 0;
  for (let y = 9; y <= b; y++) {
    const t = (y - 9) / (b - 9);
    const w = Math.round(k.backW - (t < 0.25 ? (0.25 - t) * 6 : 0) + (t > 0.55 && m !== 'other' ? Math.sin((t - 0.55) * 6) * 1.2 : 0));
    p(-w + (t > 0.5 ? sway : 0), y, t > 0.78 ? k.tip : k.hairD, w * 2);
  }
  if (m !== 'other') for (const x of [-10, -4, 2, 8]) g.clearRect(CX + x + sway, b - 1, 2, 2);
  if (m === 'deepseek' || m === 'claude')
    for (const s of [-1, 1]) {
      p(mir(s, 14, 2) + sway, b - 12, k.hairD, 2, 5);
      p(mir(s, 15, 2) + sway, b - 7, k.tip, 2, 4);
      p(mir(s, 14, 2) + sway, b - 4, k.tip, 2, 2);
    }

  // 腿、鞋
  const lift = pose === 'walk' ? [0, 2, 0, -2][f % 4] : 0;
  const l1 = lift > 0 ? 1 : 0;
  const l2 = lift < 0 ? 1 : 0;
  const sock = m === 'claude' ? '#f3e8da' : '#ffffff';
  const shoe = { deepseek: NAVY_D, claude: '#e4d3c0', gpt: '#cfc3ee', other: '#2a2d38' }[m];
  const st = side > 0 ? 1 : 0;
  for (const [x, l] of [[-5, l1], [1, l2]]) {
    p(x, 43, sock, 4, 7 - l);
    if (m === 'other') p(x, 43, SKIN, 4, 3);
    p(x - (x < 0 ? 1 : 0) + st, 50 - l, shoe, 5, 2);
    if (m === 'deepseek') p(x, 48 - l, NAVY_D, 4, 1);
    if (m === 'claude') p(x + 1, 49 - l, '#8a4a2c', 2, 2);
  }

  outfit(p, m, bob, back);

  // 手臂
  const sl = k.sleeve;
  const sd = k.sleeveD;
  const arm = (s: number, y0: number, len: number, off = 0) => {
    const x = s < 0 ? -9 - off : 6 + off;
    p(x, y0 + bob, sl, 3, len);
    p(s < 0 ? x : x + 2, y0 + bob, sd, 1, len);
    p(x, y0 + len - 1 + bob, k.cuff, 3, 1);
    if (m === 'claude') {
      p(x, y0 + 3 + bob, GOLD, 3, 1);
      p(x + 1, y0 + 1 + bob, '#d9642b', 1, 1);
    }
    if (m === 'gpt') p(x, y0 + bob, SKIN, 3, 2);
    return x;
  };
  const up = (s: number, wave: number) => {
    const x = s < 0 ? -13 : 10;
    p(s < 0 ? -10 : 7, 26, sl, 3, 4);
    p(x + (s < 0 ? 1 : -1), 22, sl, 3, 5);
    p(x + wave, 17, SKIN, 3, 5);
    p(x + wave, 16, SKIN, 3, 1);
  };
  if (pose === 'hand') {
    const x = arm(-1, 28, 7);
    p(x, 35, SKIN, 3, 2);
  } else if (pose !== 'cheer' && pose !== 'type' && pose !== 'read' && pose !== 'snack' && pose !== 'carry') {
    const sw = pose === 'walk' ? [0, 1, 0, -1][f % 4] : 0;
    const a = arm(-1, 28, 7 + sw);
    p(a, 35 + sw + bob, SKIN, 3, 2);
    const e = arm(1, 28, 7 - sw);
    p(e, 35 - sw + bob, SKIN, 3, 2);
  }

  // 头
  g.translate(0, bob);
  if (!back) {
    rows(p, 11, [9, 10, 10, 10, 10, 10, 10, 10, 10, 10, 10, 10, 9, 8, 7, 5], SKIN);
    p(-5, 26, SKIN_D, 10, 1);
    p(-10, 20, SKIN_D, 1, 3);
    p(9, 20, SKIN_D, 1, 3);
  }
  // 头发：顶、刘海、鬓角
  rows(p, 4, [5, 8, 9, 10, 11, 11, 12, 12, 12, 12], k.hair);
  if (back) {
    rows(p, 14, [12, 12, 12, 12, 12, 12, 12, 12, 12, 12, 11, 11], k.hair);
    for (let y = 26; y <= Math.min(b, 39); y++) p(-11, y, k.hair, 22);
    for (const x of [-8, -3, 2, 7]) p(x, 12, k.hairD, 1, Math.min(b, 38) - 14);
  } else {
    k.bang.forEach((v, i) => {
      const x = i - 11 + dx;
      if (x < -12 || x > 11) return;
      p(x, 12, k.hair, 1, v - 12);
      p(x, v - 1, k.hairD, 1, 1);
    });
    const lock = k.lock;
    p(-12, 13, k.hair, side > 0 ? 4 : 2, lock - 13);
    p(side < 0 ? 8 : 10, 13, k.hair, side < 0 ? 4 : 2, lock - 13);
    p(-12, lock - 3, m === 'other' ? k.hairD : k.tip, 2, 3);
    p(10, lock - 3, m === 'other' ? k.hairD : k.tip, 2, 3);
  }
  // 高光：一圈天使环
  p(-8, 8, k.hairL, 6, 1);
  p(-9, 9, k.hairL, 2, 1);
  p(1, 8, k.hairL, 4, 1);
  p(6, 9, k.hairL, 2, 1);

  if (!back) {
    const mode = pose === 'faint' ? 'x' : pose === 'sleep' || blink ? 'shut' : happy || pose === 'cheer' ? 'happy' : 'open';
    eyes(p, k, dx, mode, side);
    p(-9 + dx, 23, '#ffab9e', 2, 1);
    p(7 + dx, 23, '#ffab9e', 2, 1);
    if (pose === 'hand' || pose === 'cheer') p(-1 + dx, 23, '#b8443c', 2, 2);
    else if (pose === 'faint') p(-2 + dx, 24, '#8c4038', 4, 1);
    else p(-1 + dx, 24, '#b8655a', 2, 1);
    if (m === 'claude' && pose !== 'sleep' && pose !== 'faint') {
      p(-7 + dx, 16, k.hairD, 3, 1);
      p(4 + dx, 16, k.hairD, 3, 1);
    }
  }
  headgear(p, m, back ? 0 : Math.round(dx / 2), back, f);
  g.translate(0, -bob);

  // 在头前面的手和道具
  if (pose === 'hand') up(1, f % 2 ? 1 : 0);
  if (pose === 'cheer') {
    up(1, f % 2 ? 1 : 0);
    up(-1, f % 2 ? -1 : 0);
  }
  if (pose === 'type') {
    const a = f % 2;
    for (const s of [-1, 1]) {
      const x = s < 0 ? -9 : 6;
      p(x, 28, sl, 3, 4);
      p(x + (s < 0 ? 1 : -1), 31 + (s < 0 ? a : 1 - a), SKIN, 3, 2);
    }
  }
  if (pose === 'read' || pose === 'snack' || pose === 'carry') {
    for (const s of [-1, 1]) {
      const x = s < 0 ? -9 : 6;
      p(x, 28 + bob, sl, 3, 5);
    }
    if (pose !== 'carry') {
      prop(p, m, 31 - (f % 2 && pose === 'snack' ? 1 : 0), pose === 'snack');
    } else {
      p(-5, 27 + bob, '#ffffff', 10, 9);
      p(-3, 29 + bob, '#7f8aa3', 6, 1);
      p(-3, 31 + bob, '#7f8aa3', 6, 1);
      p(-3, 33 + bob, '#7f8aa3', 4, 1);
    }
    p(-9, 31 + bob, SKIN, 3, 2);
    p(6, 31 + bob, SKIN, 3, 2);
  }
  if (back) tail(p, m, f);

  g.setTransform(1, 0, 0, 1, 0, 0);
  outline(g, k.line);
  cache.set(key, c);
  return c;
}

/* 工位上的 agent 标志：贴在笔记本盖上的小图案，10×7 */
const GLYPH: Record<string, { rows: string[]; c: Record<string, string>; lid: string; lidD: string }> = {
  claude: { rows: ['.oooooo.', '.oxooxo.', 'oooooooo', '.oooooo.', '.o.oo.o.'], c: { o: '#d97757', x: '#2a1712' }, lid: '#f6e7d8', lidD: '#d8bfa6' },
  dsh: { rows: ['.....w.w', '.www..w.', 'wwwwwww.', 'wxwwww..', '.wwww...'], c: { w: '#ffffff', x: '#2440b8' }, lid: '#4d6bfe', lidD: '#3049c9' },
  codex: { rows: ['..ggg...', '.ggggg..', 'gxgggggg', 'ggxgxxgg', '.gggggg.'], c: { g: '#e9fff8', x: '#0d6b52' }, lid: '#10a37f', lidD: '#0a7c60' },
};
/** 别的 agent（服务端可以随时加新的）：没有自己的标志，盖上画一个圆点 */
const PLAIN: (typeof GLYPH)[string] = { rows: ['........', '...oo...', '..oooo..', '..oooo..', '...oo...'], c: { o: '#f4f6fa' }, lid: '#8d9bb0', lidD: '#6a7890' };

/** 桌上的电脑：背面朝外，贴着 agent 的标志。agent 为空是没人用 */
export function lid(g: CanvasRenderingContext2D, x: number, y: number, agent: string | null) {
  if (!agent) {
    // 没人：合着的电脑
    g.fillStyle = '#8b93a5';
    g.fillRect(x - 9, y + 8, 18, 2);
    return;
  }
  const a = GLYPH[agent] ?? PLAIN;
  g.fillStyle = '#20222b';
  g.fillRect(x - 11, y - 1, 22, 12);
  g.fillStyle = a.lid;
  g.fillRect(x - 10, y, 20, 10);
  g.fillStyle = a.lidD;
  g.fillRect(x - 10, y + 9, 20, 1);
  a.rows.forEach((r, j) =>
    [...r].forEach((ch, i) => {
      if (ch === '.') return;
      g.fillStyle = a.c[ch];
      g.fillRect(x - 4 + i, y + 2 + j, 1, 1);
    }),
  );
}

const faces = new Map<Character, string>();
/** 只截头，贴在墙上的卡片上 */
export function face(character: Character): string {
  let u = faces.get(character);
  if (!u) {
    const c = document.createElement('canvas');
    c.width = 28;
    c.height = 26;
    c.getContext('2d')!.drawImage(sprite({ model: character }), -(CX - 14), -(OY + 2));
    faces.set(character, (u = c.toDataURL()));
  }
  return u;
}
