/* ==========================================================================
   白板页「可视化」（default/main#775）：白板变成一间像素办公室
   - 有人时只画有人的机器，全都没人才画全部在线的；每台机器一间房、每个会话位一个工位；一个会话是一个人（派送的、人在终端里自己开的都算），长相由模型决定，名牌带卡片编号
   - 自己开的会话不占会话位；认不出在哪台机器的坐在「本地会话」
   - 后墙是按状态分列的白板（Wall）：白板设置里可以让某些状态不显示
   - 团队：主控坐主控台，派活、提问、交结果、验收都有动作
   - 只做显示：不改任何数据。画面由 office.ts 画在画布上，名牌、气泡、牌子、墙用 DOM，文字清楚、能点能聚焦
   - 每次打开随机一间房（rooms.ts），不和上一间相同
   ========================================================================== */
import { useEffect, useLayoutEffect, useMemo, useRef, useState } from 'react';
import { openCard, openOtherCard } from '../../lib/actions';
import { api } from '../../lib/api';
import { agentMark } from '../../lib/hosts';
import { statusRoles } from '../../lib/review';
import { statusColor, type FlowQ } from '../../lib/schema';
import { shownCols } from '../../lib/sort';
import type { BoardSnapshot, Label, Status } from '../../lib/types';
import { cx, isImeKey, pref, reduceMotion } from '../../lib/util';
import { colCount, onRuns, serverNow, useData } from '../../store/data';
import { openSession, overlayOpen, toastError, useUI } from '../../store/ui';
import { useNow } from '../bits';
import { Icon, type IconName } from '../Icon';
import { characterOf, doingText, LOCAL_ROOM, usedSeats } from './feed';
import type { OfficeActor, OfficeWorker } from './model';
import { createOffice } from './office';
import { pickRoom, ROOMS } from './rooms';
import { face } from './sprites';
import { OfficeSync, type Snapshot } from './sync';
import { Wall, type WallCard, type WallColumn } from './Wall';

/** 打开一次换一间；上一间记在本机，刷新、重开都算 */
function nextRoom(): number {
  const r = pickRoom(pref.get<number | null>('officeRoom', null));
  pref.set('officeRoom', r);
  return r;
}

const isNight = () => document.documentElement.dataset.scheme === 'dark';
function useNight() {
  const [night, set] = useState(isNight);
  useEffect(() => {
    const m = new MutationObserver(() => set(isNight()));
    m.observe(document.documentElement, { attributes: true, attributeFilter: ['data-scheme'] });
    return () => m.disconnect();
  }, []);
  return night;
}

/** 办公室多大：白板页里 | 铺满窗口（盖住顶栏和侧栏）| 全屏 */
type Size = 'off' | 'page' | 'screen';
/** 按钮点一下换到下一种：图标和文字写的是点了会怎样 */
const NEXT: Record<Size, { icon: IconName; label: string; title: string }> = {
  off: { icon: 'spread', label: '铺满窗口', title: '铺满窗口' },
  page: { icon: 'fit', label: '全屏', title: '全屏（Esc 还原）' },
  screen: { icon: 'shrink', label: '退出全屏', title: '退出全屏（Esc）' },
};

/** 全屏的是整个页面，办公室再盖住顶栏和侧栏（.of-root.is-full）：只全屏办公室的话，点开的卡片详情、过程弹窗在它外面，看不到。
    全屏时 Esc 由浏览器处理，这里只跟着 fullscreenchange 走；铺满窗口时自己听 Esc。
    free：没有别的东西要先用 Esc 关 */
function useSize(free: () => boolean) {
  const [size, set] = useState<Size>('off');
  useEffect(() => {
    const sync = () => set(s => (document.fullscreenElement ? 'screen' : s === 'screen' ? 'off' : s));
    document.addEventListener('fullscreenchange', sync);
    return () => {
      document.removeEventListener('fullscreenchange', sync);
      // 办公室没了（换白板、窗口窄成手机布局）：不把别的页面留在全屏里
      if (document.fullscreenElement) document.exitFullscreen().catch(toastError);
    };
  }, []);
  const ok = useRef(free);
  ok.current = free;
  useEffect(() => {
    if (size !== 'page') return;
    // 捕获阶段：赶在弹窗、详情自己处理 Esc 之前看它们开没开着，不会关掉弹窗的同时也还原
    const key = (e: KeyboardEvent) => {
      if (e.key !== 'Escape' || isImeKey(e) || !ok.current()) return;
      e.preventDefault();
      e.stopPropagation();
      set('off');
    };
    window.addEventListener('keydown', key, true);
    return () => window.removeEventListener('keydown', key, true);
  }, [size]);
  const next = () => {
    if (size === 'off') set('page');
    else if (size === 'screen') document.exitFullscreen().catch(toastError);
    else
      document.documentElement.requestFullscreen().catch(e => {
        toastError(e);
        // 这个浏览器不让全屏：还原，免得这个按钮怎么点都回不去
        set('off');
      });
  };
  return [size, next] as const;
}

/** 画面缩小到这个倍数以下字和人就看不清了：再窄就横向滚动 */
const MIN_ZOOM = 1.25;

interface Props {
  board: BoardSnapshot;
  f: FlowQ;
  labels: Label[];
  /** 侧栏筛选、标签命中没有；没在筛选时为空 */
  hit: ((id: number) => boolean) | null;
}

/** 挂上以后再抽房间：抽签要记下「上一间」，放在渲染里的话，被 React 丢弃重来的那次会白抽一间，就可能连着两次相同 */
export function OfficeView(props: Props) {
  const [room, setRoom] = useState<number | null>(null);
  useLayoutEffect(() => setRoom(nextRoom()), []);
  return room == null ? <div className="of-root" aria-busy="true" /> : <Office {...props} room={room} />;
}

function Office({ board, f, labels, hit, room }: Props & { room: number }) {
  const [engine] = useState(() => createOffice(room, reduceMotion()));
  const [snap, setSnap] = useState<Snapshot | null>(null);
  const night = useNight();
  const ws = useData(s => s.ws)!;
  const path = board.path;

  /* ---------- 取数 ---------- */
  const sync = useRef<OfficeSync | null>(null);
  useEffect(() => {
    const s = new OfficeSync(engine, api, setSnap);
    sync.current = s;
    const off = onRuns(ids => s.ran(ids));
    const vis = () => !document.hidden && s.resume();
    document.addEventListener('visibilitychange', vis);
    return () => {
      s.stop();
      off();
      document.removeEventListener('visibilitychange', vis);
    };
  }, [engine]);
  useEffect(() => sync.current!.push(ws, path), [ws, path]);

  /* ---------- 大小 ---------- */
  const wrap = useRef<HTMLDivElement>(null);
  const [box, setBox] = useState({ w: 0, h: 0 });
  useLayoutEffect(() => {
    const el = wrap.current!;
    const read = () => setBox({ w: el.clientWidth, h: el.clientHeight });
    read();
    const o = new ResizeObserver(read);
    o.observe(el);
    return () => o.disconnect();
  }, []);
  const plan = engine.plan;
  const z = Math.max(MIN_ZOOM, Math.floor(Math.min(box.w / plan.W, box.h / plan.H) * 50) / 50);

  /* ---------- 画布和名牌 ---------- */
  const canvas = useRef<HTMLCanvasElement>(null);
  const tags = useRef<HTMLDivElement>(null);
  const hover = useRef<string | null>(null);
  const [lit, setLit] = useState<string | null>(null);
  const [sel, setSel] = useState<string | null>(null);
  const point = (key: string | null) => {
    hover.current = key;
    setLit(key);
  };
  // 白板页藏着时（切到别的 Tab）也不画
  const shown = useUI(s => s.tab === 'board');
  const bg = useMemo(() => {
    const c = document.createElement('canvas');
    c.width = plan.W;
    c.height = plan.H;
    engine.paint(c.getContext('2d')!, night);
    return c;
  }, [engine, plan, night]);
  useEffect(() => {
    if (!shown || !box.w) return;
    const c = canvas.current!;
    // 先按整数倍画大，再由浏览器缩到要的大小：像素格均匀，任意窗口大小都铺得满
    const scale = Math.ceil(z * (devicePixelRatio || 1) - 0.01);
    c.width = plan.W * scale;
    c.height = plan.H * scale;
    const g = c.getContext('2d')!;
    const layer = tags.current!;
    const els = new Map<string, TagEl>();
    let timer = 0;
    let last = performance.now();
    const frame = () => {
      const now = performance.now();
      // 切走再回来、调试器停住：一步最多走 0.2 秒，不会瞬移
      engine.step(Math.min(0.2, (now - last) / 1000));
      sync.current!.stepped();
      last = now;
      g.setTransform(scale, 0, 0, scale, 0, 0);
      g.imageSmoothingEnabled = false;
      g.drawImage(bg, 0, 0);
      engine.draw(g, night, hover.current);
      const alive = new Set<string>();
      for (const a of engine.actors) {
        alive.add(a.key);
        let t = els.get(a.key);
        if (!t) {
          t = makeTag(a, { click: () => setSel(k => (k === a.key ? null : a.key)), hover: on => point(on ? a.key : null) });
          els.set(a.key, t);
          layer.appendChild(t.el);
        }
        t.update(a, engine.head(a), z);
      }
      for (const [k, t] of els)
        if (!alive.has(k)) {
          t.el.remove();
          els.delete(k);
        }
      timer = window.setTimeout(frame, engine.busy ? 33 : 125);
    };
    const vis = () => {
      clearTimeout(timer);
      last = performance.now();
      if (!document.hidden) frame();
    };
    document.addEventListener('visibilitychange', vis);
    vis();
    return () => {
      clearTimeout(timer);
      document.removeEventListener('visibilitychange', vis);
      layer.replaceChildren();
    };
  }, [engine, plan, z, bg, night, shown, box.w]);

  /* ---------- 墙上的白板 ---------- */
  const columns = useMemo(() => wallColumns(board, labels, hit, snap?.state.workers ?? []), [board, labels, hit, snap]);

  /* ---------- 牌子 ---------- */
  const roles = useMemo(() => statusRoles(f.list), [f]);
  const byRole = (human: boolean) => f.list.find(s => !s.officeHidden && (human ? s.error || roles.human.has(s.key) : roles.review.has(s.key)));
  const plateOf = (p: (typeof plan.plates)[number]) => {
    if (p.kind === 'host') {
      if (p.host === LOCAL_ROOM) return { text: snap?.state.hosts.find(x => x.id === LOCAL_ROOM)?.name, n: `${snap?.state.workers.filter(w => w.host === LOCAL_ROOM).length ?? 0}` };
      const h = ws.hosts?.find(x => x.id === p.host);
      const name = h?.name ?? snap?.state.hosts.find(x => x.id === p.host)?.name;
      return { text: name, n: `${usedSeats(ws, snap?.teams ?? [], p.host!)}/${h?.max ?? 0}` };
    }
    if (p.kind === 'queue') return engine.waiting ? { text: '还在排队', n: `${engine.waiting}` } : null;
    const s = byRole(p.kind === 'human');
    return s ? { text: s.name, n: `${colCount(board, s.key)}`, color: statusColor(s.color) } : null;
  };

  const who = engine.actors.find(a => a.key === sel) ?? null;
  // Esc 先关弹窗、卡片详情、点开的信息卡，最后才还原
  const [size, nextSize] = useSize(() => shown && !who && !overlayOpen() && useData.getState().detailId == null);
  const next = NEXT[size];
  return (
    <div className={cx('of-root', size !== 'off' && 'is-full', size === 'page' && 'is-page')}>
      <div className="of-wrap" ref={wrap} style={{ ['--of-bg' as string]: night ? `color-mix(in srgb, ${ROOMS[room].skirt} 48%, #16183e)` : ROOMS[room].skirt }}>
        <div className="of-stage" style={{ width: plan.W * z, height: plan.H * z }}>
          <canvas ref={canvas} style={{ width: plan.W * z, height: plan.H * z }} role="img" aria-label={`像素办公室：${ROOMS[room].name}`} />
          {/* 不同白板的卡片编号会重复：换白板时重新挂，免得同号的卡被当成换了列飞过去 */}
          <Wall
            key={path}
            rect={{ left: plan.wall.x * z, top: plan.wall.y * z, width: plan.wall.w * z, height: plan.wall.h * z }}
            columns={columns}
            lit={lit}
            onHover={point}
            onOpen={openCard}
          />
          {plan.plates.map((p, i) => {
            const t = plateOf(p);
            return (
              t && (
                <span key={i} className={cx('of-plate', t.color && 'is-status')} title={p.w ? t.text : undefined} style={{ left: p.x * z, top: p.y * z, maxWidth: p.w && p.w * z, ['--c' as string]: t.color }}>
                  <span>{t.text}</span>
                  <b>{t.n}</b>
                </span>
              )
            );
          })}
          <div className="of-tags" ref={tags} />
          {who && <Info a={who} w={snap?.state.workers.find(x => x.key === who.key)} snap={snap!} at={engine.head(who)} z={z} width={plan.W * z} height={plan.H * z} close={() => setSel(null)} />}
        </div>
      </div>
      <button type="button" className="of-full" title={next.title} aria-label={next.label} onClick={nextSize}>
        <Icon name={next.icon} />
      </button>
      {snap?.error && (
        <div className="of-error" role="status">
          {snap.error}
        </div>
      )}
    </div>
  );
}

/* ---------------- 墙上的卡片 ---------------- */

/** 每个要显示的状态一列，顺序和白板上看到的一样；正在做、排队的卡带上是谁（加入协作的不算在做它） */
export function wallColumns(board: BoardSnapshot, labels: Label[], hit: Props['hit'], workers: OfficeWorker[]): WallColumn[] {
  const by = new Map<number, OfficeWorker>();
  for (const w of workers) if (w.job?.card && w.job.board === board.path && !w.join) by.set(w.job.card, w);
  const cols = shownCols(board, labels, serverNow());
  const card = (id: number): WallCard => {
    const c = board.cards[id];
    const w = by.get(id);
    if (w) return { id, title: c.title, who: { key: w.key, face: face(w.character), name: w.label, text: doingText(w) } };
    // 名字已经下线、卡片还没释放的几秒：办公室里没有这个人了，卡上照样写是谁
    if (c.holder) return { id, title: c.title, who: { key: `h:${c.holder}`, face: face(characterOf(c.holder, c.holderAgent ?? '')), name: c.holder, text: '在做' } };
    return { id, title: c.title };
  };
  return board.statuses
    .filter((s: Status) => !s.officeHidden)
    .map(s => ({ status: s, count: colCount(board, s.key), cards: (cols[s.key] ?? []).filter(id => board.cards[id] && (!hit || hit(id))).map(card) }));
}

/* ---------------- 名牌、气泡 ---------------- */

interface TagEl {
  el: HTMLElement;
  update(a: OfficeActor, head: { x: number; y: number }, z: number): void;
}

/** 每帧要跟着人走，直接改 DOM，不经过 React。文字只在变了时才写 */
function makeTag(a: OfficeActor, on: { click(): void; hover(on: boolean): void }): TagEl {
  const el = document.createElement('div');
  const bubble = document.createElement('span');
  bubble.className = 'of-bubble';
  const name = document.createElement('span');
  name.className = 'of-name';
  const icon = agentMark(a.agent).icon;
  if (icon) {
    const i = document.createElement('img');
    i.src = icon;
    i.alt = '';
    name.append(i);
  }
  const label = document.createElement('span');
  const ref = document.createElement('i');
  name.append(label, ref);
  const hit = document.createElement('button');
  hit.type = 'button';
  hit.className = 'of-hit';
  hit.onclick = on.click;
  hit.onpointerenter = hit.onfocus = () => on.hover(true);
  hit.onpointerleave = hit.onblur = () => on.hover(false);
  el.append(bubble, name, hit);
  const write = (n: HTMLElement, text: string) => {
    if (n.textContent !== text) n.textContent = text;
    n.hidden = !text;
  };
  return {
    el,
    update(a, head, z) {
      el.className = cx('of-tag', `is-${a.kind}`, a.foreign && 'is-foreign');
      if (a.color) el.style.setProperty('--team', a.color);
      el.style.transform = `translate(${Math.round(head.x * z)}px, ${Math.round(head.y * z)}px)`;
      // 靠前的人的名牌压在靠后的上面，说话的在最上面
      el.style.zIndex = String(Math.round(a.y) + (a.bubble ? 1000 : 0));
      write(label, a.label);
      write(ref, a.ref);
      write(bubble, a.bubble?.text ?? '');
      bubble.dataset.tone = a.bubble?.tone ?? '';
      const aria = `${a.label} ${a.ref}`.trim();
      if (hit.getAttribute('aria-label') !== aria) hit.setAttribute('aria-label', aria);
      hit.style.width = `${34 * z}px`;
      hit.style.height = `${50 * z}px`;
    },
  };
}

/* ---------------- 点一个人 ---------------- */

const mins = (ms: number) => (ms < 60e3 ? '刚开始' : ms < 3600e3 ? `${Math.floor(ms / 60e3)} 分钟` : `${Math.floor(ms / 3600e3)} 小时 ${Math.floor((ms % 3600e3) / 60e3)} 分钟`);

function Info({ a, w, snap, at, z, width, height, close }: { a: OfficeActor; w?: OfficeWorker; snap: Snapshot; at: { x: number; y: number }; z: number; width: number; height: number; close(): void }) {
  const now = useNow(30_000);
  useEffect(() => {
    const key = (e: KeyboardEvent) => e.key === 'Escape' && close();
    window.addEventListener('keydown', key);
    return () => window.removeEventListener('keydown', key);
  });
  const team = a.kind === 'lead' ? snap.state.teams.find(t => `t:${t.id}` === a.key) : w?.team != null ? snap.state.teams.find(t => t.id === w.team) : undefined;
  const mark = agentMark(a.agent);
  const host = team && a.kind === 'lead' ? team.host : snap.state.hosts.find(h => h.id === w?.host)?.name;
  const line = [w?.role, team && `团队 ${team.name}`, host, w && w.kind !== 'member' && w.state === 'working' ? mins(now - w.since) : ''].filter(Boolean).join(' · ');
  // 在画面右半边时往左开，不出界
  const left = at.x * z > width * 0.6;
  const job = w?.job;
  return (
    <div className="of-info" role="dialog" aria-label={a.label} style={{ [left ? 'right' : 'left']: (left ? width - at.x * z : at.x * z) + 22 * z, top: Math.min(Math.max(8, at.y * z), height - 150) }}>
      <header>
        <b>{a.label}</b>
        {w && <span className="of-act">{doingText(w)}</span>}
        <button type="button" aria-label="关闭" onClick={close}>
          ×
        </button>
      </header>
      <p>
        {mark.icon && <img src={mark.icon} alt="" />}
        {line}
      </p>
      {job && (
        <button type="button" className="of-job" disabled={!job.card} onClick={() => (job.board === useData.getState().path ? openCard(job.card!) : void openOtherCard(job.board!, job.card!))}>
          {job.ref && <i>{job.ref}</i>}
          {job.title.replace(/`/g, '')}
        </button>
      )}
      {w?.kind === 'dispatch' && w.state === 'working' && (
        <button type="button" className="btn sm" onClick={() => openSession({ id: Number(w.key.slice(2)), card: job?.card })}>
          看过程
        </button>
      )}
    </div>
  );
}
