/* ==========================================================================
   「可视化」后墙上的白板（default/main#775）：一个状态一列，贴着真实的卡片。只画，不取数据
   - 有人在做的卡贴着它的头像和正在做什么；鼠标指着卡，办公室里对应的人亮起来，反过来也一样（lit）
   - 卡片换了列就从原来的位置飞过去：办公室里的人把活交出去，墙上看得到它去了哪一列
   飞的是一张残影（直接加在墙上、不归 React 管），真卡片在新位置先藏着，落地时换过来。
   残影记在 flights 里：卡又换了列、从墙上消失、组件卸载时都由 land 收走，不会留下
   ========================================================================== */
import { useLayoutEffect, useRef, type CSSProperties } from 'react';
import { statusColor } from '../../lib/schema';
import type { Status } from '../../lib/types';
import { cx, reduceMotion } from '../../lib/util';

export interface WallCard {
  id: number;
  title: string;
  /** 正在做它的人：头像（data URL）、名字、在做什么（在读、排队中、去交审……）、对应 OfficeWorker.key；bad 时文字用警示色 */
  who?: { key: string; face: string; name: string; text: string; bad?: boolean };
}
export interface WallColumn {
  status: Status;
  /** 这一列的总数（含没下载的更早的卡） */
  count: number;
  cards: WallCard[];
}

const FLY_MS = 720;
/** 飞到一半时抬高多少 */
const LIFT = 14;

/** 一张卡片在墙上的位置（相对墙的左上角） */
interface Spot {
  col: string;
  x: number;
  y: number;
  w: number;
  h: number;
}
interface Flight {
  col: string;
  ghost: HTMLElement;
  card: HTMLElement;
  anim: Animation;
}
interface Scrolls {
  /** 整面墙横向滚到哪 */
  x: number;
  /** 每一列竖向滚到哪 */
  y: Map<string, number>;
}

const clamp = (v: number, lo: number, hi: number) => Math.min(Math.max(v, lo), Math.max(lo, hi));
/** 标题里的反引号是 Markdown 的行内代码标记，便利贴上只画文字 */
const plain = (title: string) => title.replace(/`/g, '');

export function Wall({
  rect,
  columns,
  lit,
  onHover,
  onOpen,
}: {
  /** 位置和大小，单位 px */
  rect: { left: number; top: number; width: number; height: number };
  columns: WallColumn[];
  /** 鼠标指着的人：他的卡亮起来 */
  lit: string | null;
  onHover(key: string | null): void;
  onOpen(id: number): void;
}) {
  const wall = useRef<HTMLDivElement>(null);
  const cols = useRef<HTMLDivElement>(null);
  const flights = useRef(new Map<number, Flight>());
  /** 上一次更新时每张卡在哪；scrolled 是那时滚到哪，now 是现在滚到哪：两次更新之间人滚动过，要减掉差值才是眼前的位置 */
  const spots = useRef(new Map<number, Spot>());
  const scrolled = useRef<Scrolls>({ x: 0, y: new Map() });
  const now = useRef<Scrolls>({ x: 0, y: new Map() });
  /** 鼠标正指着的卡 */
  const over = useRef<{ el: HTMLElement; id: number; key: string } | null>(null);

  const land = (id: number) => {
    const f = flights.current.get(id);
    if (!f) return;
    flights.current.delete(id);
    f.anim.cancel();
    f.ghost.remove();
    f.card.style.visibility = '';
  };

  useLayoutEffect(() => {
    const root = wall.current!;
    const o = root.getBoundingClientRect();
    const lists = new Map([...root.querySelectorAll<HTMLElement>('[data-col]')].map(el => [el.dataset.col!, el.querySelector<HTMLElement>('.of-list')!]));
    const next = new Map<number, Spot>();
    const els = new Map<number, HTMLElement>();
    for (const [col, list] of lists)
      for (const el of list.querySelectorAll<HTMLElement>('[data-card]')) {
        const r = el.getBoundingClientRect();
        const id = Number(el.dataset.card);
        next.set(id, { col, x: r.left - o.left, y: r.top - o.top, w: r.width, h: r.height });
        els.set(id, el);
      }

    /** 滚出可见区的位置收到那一列的边缘：残影不会从墙外面飞进来 */
    const visible = (s: Spot): { x: number; y: number } => {
      const b = lists.get(s.col)?.getBoundingClientRect();
      const top = b ? b.top - o.top : 0;
      const bottom = b ? b.bottom - o.top : o.height;
      return { x: clamp(s.x, 0, o.width - s.w), y: clamp(s.y, top, bottom - s.h) };
    };

    const from = new Map<number, { x: number; y: number }>();
    for (const [id, s] of spots.current) {
      const to = next.get(id);
      if (!to || to.col === s.col) continue;
      const dy = (now.current.y.get(s.col) ?? 0) - (scrolled.current.y.get(s.col) ?? 0);
      from.set(id, visible({ ...s, x: s.x - (now.current.x - scrolled.current.x), y: s.y - dy }));
    }
    // 还在飞的卡又换了列：从残影现在的位置接着飞；已经不在墙上的，残影一起收走
    for (const [id, f] of [...flights.current]) {
      if (next.get(id)?.col === f.col) continue;
      const r = f.ghost.getBoundingClientRect();
      if (next.has(id)) from.set(id, { x: r.left - o.left, y: r.top - o.top });
      land(id);
    }

    // 看不见的标签页里动画不走，回来时会一起落地：不如不飞
    if (!reduceMotion() && !document.hidden)
      for (const [id, a] of from) {
        const s = next.get(id)!;
        const card = els.get(id)!;
        const b = visible(s);
        const ghost = card.cloneNode(true) as HTMLElement;
        ghost.removeAttribute('data-card');
        ghost.removeAttribute('title');
        ghost.setAttribute('aria-hidden', 'true');
        ghost.tabIndex = -1;
        ghost.classList.add('of-fly');
        ghost.style.cssText = `left:${a.x}px;top:${a.y}px;width:${s.w}px`;
        // 残影不在列里，拿不到那一列的状态色
        ghost.style.setProperty('--c', card.closest<HTMLElement>('[data-col]')!.style.getPropertyValue('--c'));
        root.appendChild(ghost);
        card.style.visibility = 'hidden';
        const [dx, dy] = [b.x - a.x, b.y - a.y];
        const anim = ghost.animate(
          [
            { transform: 'none' },
            { transform: `translate(${dx / 2}px, ${dy / 2 - LIFT}px) rotate(-4deg) scale(1.08)`, offset: 0.5 },
            { transform: `translate(${dx}px, ${dy}px)` },
          ],
          { duration: FLY_MS, easing: 'cubic-bezier(.4, 0, .2, 1)' },
        );
        anim.onfinish = () => land(id);
        flights.current.set(id, { col: s.col, ghost, card, anim });
      }

    spots.current = next;
    const at = (): Scrolls => ({ x: cols.current!.scrollLeft, y: new Map([...lists].map(([k, el]) => [k, el.scrollTop])) });
    scrolled.current = at();
    now.current = at();
  }, [columns, rect.left, rect.top, rect.width, rect.height]);

  useLayoutEffect(
    () => () => {
      for (const id of [...flights.current.keys()]) land(id);
    },
    [],
  );

  // 指着的卡被移走、换了人做：元素没了不会再有离开事件，这里补上，免得办公室里的人一直亮着
  useLayoutEffect(() => {
    const h = over.current;
    if (!h) return;
    const key = h.el.isConnected ? columns.flatMap(c => c.cards).find(c => c.id === h.id)?.who?.key : undefined;
    if (key === h.key) return;
    over.current = key ? { ...h, key } : null;
    onHover(key ?? null);
  });

  return (
    <div className="of-wall" ref={wall} role="group" aria-label="墙上的白板" style={rect}>
      <div className="of-cols" ref={cols} onScroll={e => (now.current.x = e.currentTarget.scrollLeft)}>
        {columns.map(({ status: s, count, cards }) => (
          <section
            key={s.key}
            data-col={s.key}
            className={cx(s.lock && 'is-doing', !cards.length && 'is-empty')}
            style={{ '--c': statusColor(s.color) } as CSSProperties}
            aria-label={s.name}
          >
            <h3>
              <span>{s.name}</span>
              <b>{count}</b>
            </h3>
            <div className="of-list" data-scrollbar="none" onScroll={e => now.current.y.set(s.key, e.currentTarget.scrollTop)}>
              {cards.map(({ id, title, who }) => (
                <button
                  key={id}
                  type="button"
                  data-card={id}
                  className={cx(who && 'has-who', who && who.key === lit && 'is-on')}
                  title={plain(title)}
                  onClick={() => onOpen(id)}
                  onPointerEnter={e => {
                    if (!who) return;
                    over.current = { el: e.currentTarget, id, key: who.key };
                    onHover(who.key);
                  }}
                  onPointerLeave={() => {
                    over.current = null;
                    onHover(null);
                  }}
                >
                  {who && <img src={who.face} alt={who.name} />}
                  <span>
                    <i>
                      #{id}
                      {who && <em className={cx(who.bad && 'is-bad')}>{who.text}</em>}
                    </i>
                    {plain(title)}
                  </span>
                </button>
              ))}
            </div>
          </section>
        ))}
      </div>
    </div>
  );
}
