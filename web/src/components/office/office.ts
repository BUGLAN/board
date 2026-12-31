/* ==========================================================================
   像素办公室的引擎（default/main#775）：按 model.ts 的状态摆人、演动作，画到画布上
   - 每个人有一个「该在的地方」（home）：工位、门厅排队的位置、门外，只由最新状态决定，所以同样的状态同步多少次都一样
   - 一次性的事（交审、派活、提问……）是一段动作，排在这个人自己的队里，演完再回该在的地方
   - 位置和路线由 plan.ts 算，房间的样子在 rooms.ts，人物在 sprites.ts。推进（sync、step）不碰画布，能单独测试
   - 时间只来自 step(dt)，不用随机数：同样的输入得到同样的画面
   ========================================================================== */
import type { OfficeActor, OfficeEngine, OfficeEvent, OfficeState, OfficeTeam, OfficeWorker } from './model';
import { exists, makePlan, QUEUE, route, same, spot, type Place, type Plan, type Pt } from './plan';
import { air, chair, desk, paintRoom, ROOMS, roomProps, type Prop } from './rooms';
import { FOOT, lid, sprite, SW, type Dir, type Pose } from './sprites';

/** 走多快（格/秒） */
const SPEED = 78;
/** 一步最多推进这么久：一次推进很长时间时拆开，动作之间的先后不会乱 */
const TICK = 0.1;
/** 两个人进门至少隔这么久，不会叠着走进来 */
const DOOR_GAP = 0.7;
/** 一个人最多排着几段动作：再多就只演最后一段，不越积越慢 */
const BACKLOG = 3;
const BUBBLE_MAX = 24;
const FLY = 1.1;

/** 一段动作由几步组成 */
type Step =
  /** 走到一个地方。返回空：没有地方可去，跳过 */
  | { go: () => Place | null; carry?: boolean }
  /** 停一会儿。toLead：侧身对着主控 */
  | { wait: number; pose?: Pose; smoke?: boolean; toLead?: boolean }
  | { run: () => void };

interface Person extends OfficeActor {
  /** 最新状态。主控没有 */
  w: OfficeWorker | null;
  /** 所在团队。派送的没有；团队散了、人还没走出门时也是空，不能再找主控 */
  team: number | null;
  /** 让每个人眨眼、打字的节奏错开 */
  n: number;
  /** 在不在画面里：门外的、门厅排不下的不画 */
  on: boolean;
  /** 所在的地方；在走路时是要去的地方 */
  place: Place | null;
  path: Pt[];
  dir: Dir;
  carry: boolean;
  /** 分到的工位，一直占着，直到状态不再需要或者下班离开 */
  seat: { k: 'seat'; host: number; i: number } | null;
  steps: Step[];
  queue: Step[][];
  /** 现在这一步还要停多久 */
  left: number | null;
  /** 主控的反应：不进动作队列，几个成员同时找它也不排队 */
  react: { pose: Pose; until: number } | null;
  bubbleUntil: number;
  /** 说过「领到」的那张卡 */
  told: string;
  /** 状态里已经没有了：演完手上的动作就走 */
  gone: boolean;
}
interface Paper { a: Person; b: Person; t: number; c: string }
interface Fx { x: number; y: number; t: number; kind: 'smoke' | 'spark' | 'poof' }

const hash = (s: string) => [...s].reduce((n, c) => (n * 31 + c.charCodeAt(0)) % 997, 7);
/** 要不要工位。成员派了活、机器还没开始时也坐在自己的工位上 */
const needsSeat = (w: OfficeWorker) => w.host !== null && (w.kind === 'member' || w.state !== 'queued');
const leadKey = (team: number) => `t:${team}`;

export function createOffice(room: number, reduced: boolean): OfficeEngine {
  return new Office(room, reduced);
}

class Office implements OfficeEngine {
  plan: Plan = makePlan([], []);
  papers: Paper[] = [];
  fx: Fx[] = [];
  private t = 0;
  private people = new Map<string, Person>();
  /** 没有工位的人，按先来后到；前几个站在门厅里 */
  private line: Person[] = [];
  private planKey = '';
  private doorAt = 0;
  private props: Prop[] = [];
  /** 上一次同步里有谁：事件只能是这次或上次还在的人的 */
  private known = new Set<string>();

  constructor(
    private room: number,
    private reduced: boolean,
  ) {
    this.setRoom(room);
  }

  get actors(): readonly OfficeActor[] {
    return [...this.people.values()].filter(p => p.on);
  }
  get waiting() {
    return Math.max(0, this.line.length - QUEUE);
  }
  get busy() {
    return this.papers.length > 0 || this.fx.length > 0 || [...this.people.values()].some(p => p.on && p.path.length > 0);
  }

  get leaving() {
    return new Set([...this.people.values()].flatMap(p => (p.gone ? (p.w?.host ?? []) : [])));
  }

  setRoom(i: number) {
    if (!ROOMS[i]) throw new Error(`没有第 ${i} 间办公室`);
    this.room = i;
    this.props = roomProps(ROOMS[i], this.plan);
  }

  /* ---------------- 同步 ---------------- */

  sync(state: OfficeState, events: OfficeEvent[], instant = false) {
    this.check(state, events);
    if (instant) {
      this.papers = [];
      this.fx = [];
      for (const p of this.people.values()) {
        if (p.gone) this.people.delete(p.key);
        this.drop(p);
        p.bubble = undefined;
        p.react = null;
        // 不占着旧位置，下面重新摆
        if (p.kind !== 'lead') p.place = null;
        p.path = [];
      }
    }
    this.leads(state.teams);
    this.workers(state, instant);
    this.replan(state);
    this.lineUp();
    this.giveSeats();
    for (const p of this.people.values()) {
      if (p.kind === 'lead' || (!instant && !(p.on && !p.place))) continue;
      // 直接摆到位：刚打开，或者原来站的地方随摆法一起没了
      const h = this.home(p);
      if (h) this.put(p, h);
      else p.on = false;
      if (instant) {
        this.dress(p);
        p.told = p.ref;
      }
    }
    if (!instant) for (const e of events) this.play(e);
    this.papers = this.papers.filter(f => this.people.has(f.a.key) && this.people.has(f.b.key));
  }

  /** 数据不对就在改动任何东西之前抛错，画面停在上一次的样子 */
  private check(state: OfficeState, events: OfficeEvent[]) {
    const keys = new Set<string>();
    for (const w of state.workers) {
      if (keys.has(w.key)) throw new Error(`同一个人出现了两次：${w.key}`);
      keys.add(w.key);
      if (w.host === null && w.state !== 'queued') throw new Error(`${w.key} 在干活，但没有机器`);
      if (needsSeat(w) && !state.hosts.some(h => h.id === w.host)) throw new Error(`${w.key} 所在的机器 ${w.host} 没有房间`);
      if (w.kind === 'member' && !state.teams.some(t => t.id === w.team)) throw new Error(`成员 ${w.key} 的团队 ${w.team} 不在`);
    }
    for (const e of events) if (!keys.has(e.key) && !this.known.has(e.key)) throw new Error(`事件 ${e.type} 说的人不在：${e.key}`);
    this.known = keys;
  }

  private leads(teams: OfficeTeam[]) {
    for (const p of this.people.values()) if (p.kind === 'lead' && !teams.some(t => leadKey(t.id) === p.key)) this.people.delete(p.key);
    for (const t of teams) {
      const key = leadKey(t.id);
      let p = this.people.get(key);
      if (!p) {
        p = this.person(key, 'lead', t.id);
        p.on = true;
        p.place = { k: 'lead', team: t.id };
        this.people.set(key, p);
        // 坐标在 replan 里填：新团队一定会改变摆法
      }
      Object.assign(p, { character: t.character, agent: t.agent, label: '主控', color: t.color });
    }
  }

  private workers(state: OfficeState, instant: boolean) {
    const now = new Map(state.workers.map(w => [w.key, w]));
    for (const p of this.people.values()) {
      if (p.kind === 'lead' || now.has(p.key)) continue;
      if (instant || !p.on) {
        this.people.delete(p.key);
        continue;
      }
      p.gone = true;
      // 团队散了：剩下的动作都要对着主控演，没得演了
      if (p.kind === 'member' && !state.teams.some(t => t.id === p.team)) {
        this.drop(p);
        p.team = null;
      }
    }
    for (const w of [...state.workers].sort((a, b) => a.since - b.since)) {
      let p = this.people.get(w.key);
      if (!p) {
        p = this.person(w.key, w.kind, w.team ?? null);
        p.w = w;
        this.dress(p);
        this.people.set(w.key, p);
      }
      // 问题有答复了，或者不等了：问句不再挂着
      if (p.w!.state === 'asking' && w.state !== 'asking' && p.bubble?.tone === 'ask') p.bubble = undefined;
      p.w = w;
      p.team = w.team ?? null;
      p.gone = false;
      p.label = w.label;
      p.character = w.character;
      p.agent = w.agent;
      p.color = state.teams.find(t => t.id === w.team)?.color;
      if (p.seat && !(needsSeat(w) && p.seat.host === w.host)) p.seat = null;
    }
  }

  private person(key: string, kind: Person['kind'], team: number | null): Person {
    return {
      key, kind, team, w: null, character: 'other', agent: '', label: '', ref: '', foreign: false, x: 0, y: 0,
      n: hash(key), on: false, place: null, path: [], dir: 'front', carry: false, seat: null,
      steps: [], queue: [], left: null, react: null, bubbleUntil: 0, told: '', gone: false,
    };
  }

  /** 机器、工位、团队变了就重排，人直接到新位置（走过去会穿墙） */
  private replan(state: OfficeState) {
    // 排队的成员也占一个工位，机器报的数没算上他们时补足
    const hosts = state.hosts.map(h => ({ ...h, seats: Math.max(h.seats, state.workers.filter(w => needsSeat(w) && w.host === h.id).length) }));
    const key = JSON.stringify([hosts.map(h => [h.id, h.seats]), state.teams.map(t => t.id)]);
    if (key === this.planKey) return;
    this.planKey = key;
    this.plan = makePlan(hosts, state.teams);
    this.props = roomProps(ROOMS[this.room], this.plan);
    for (const p of this.people.values()) {
      if (p.seat && !exists(this.plan, p.seat)) p.seat = null;
      if (!p.on || !p.place) continue;
      if (exists(this.plan, p.place)) this.put(p, p.place);
      else if (p.gone) this.people.delete(p.key);
      else {
        this.drop(p);
        p.place = null;
        p.path = [];
      }
    }
  }

  private lineUp() {
    this.line = this.line.filter(p => this.people.get(p.key) === p && !p.gone && !p.seat);
    for (const p of this.people.values()) if (p.kind !== 'lead' && !p.gone && !p.seat && !this.line.includes(p)) this.line.push(p);
  }

  /** 有空工位就分给等着的人。上一个人还没走开（在冒烟、在收拾）的工位不算空 */
  private giveSeats() {
    for (const p of [...this.line]) {
      if (!needsSeat(p.w!)) continue;
      const host = p.w!.host!;
      const seats = this.plan.rooms.find(r => r.host === host)!.seats;
      const all = [...this.people.values()];
      const i = seats.findIndex((_, k) => {
        const s: Place = { k: 'seat', host, i: k };
        return !all.some(q => same(q.seat, s) || (q.on && same(q.place, s)));
      });
      if (i < 0) continue;
      p.seat = { k: 'seat', host, i };
      this.line.splice(this.line.indexOf(p), 1);
    }
  }

  /* ---------------- 动作 ---------------- */

  private play(e: OfficeEvent) {
    const p = this.people.get(e.key);
    // 还在门外就结束了（排队时取消、来去太快）：没人看见他，不演
    if (!p || (e.type === 'end' && !p.on)) return;
    const home: Step = { go: () => this.home(p) };
    const say = (text: string, s?: number, tone?: 'ask' | 'bad' | 'ok'): Step => ({ run: () => this.say(p, text, s, tone) });
    switch (e.type) {
      case 'say':
        return this.say(p, e.text);
      case 'fail':
        return this.say(p, e.text, 4, 'bad');
      case 'end':
        switch (e.outcome) {
          case 'review':
            return this.act(p, [
              say('做完了，交审', 2.6, 'ok'),
              { go: () => ({ k: 'review' }), carry: true },
              { run: () => this.burst(p.x + 14, p.y - 26, 'spark') },
              { wait: 1.4, pose: 'cheer' },
            ]);
          case 'stuck':
            return this.act(p, [say('做不下去，交给人', 3, 'bad'), { go: () => ({ k: 'human' }), carry: true }, { wait: 1.8, pose: 'sleep' }]);
          case 'crashed':
            return this.act(p, [
              home,
              say('异常退出', 5, 'bad'),
              { wait: 5, pose: 'faint', smoke: true },
              {
                run: () => {
                  // 会话还在（接着做下一张）就缓过来，不消失
                  if (!p.gone) return;
                  this.burst(p.x, p.y - 26, 'poof');
                  this.people.delete(p.key);
                },
              },
            ]);
          case 'quota':
            return this.act(p, [say('额度用完了', 3, 'bad'), { wait: 1.2 }]);
          case 'gone':
            return;
        }
        break;
      case 'assign': {
        const lead = this.leadOf(p);
        return this.act(p, [
          home,
          {
            run: () => {
              lead.react = { pose: 'hand', until: this.t + 1.4 };
              this.say(lead, e.text);
              this.fly(lead, p, p.color!);
            },
          },
          { wait: FLY },
          say('收到', 1.8),
        ]);
      }
      case 'ask': {
        const lead = this.leadOf(p);
        return this.act(p, [home, say(e.text, 6, 'ask'), { wait: 0.6, pose: 'hand' }, { run: () => this.fly(p, lead, '#ff8fa3') }, { wait: FLY, pose: 'hand' }]);
      }
      case 'report': {
        const lead = this.leadOf(p);
        let to: Place | undefined;
        return this.act(p, [
          { go: () => (to ??= this.deskSide(p)), carry: true },
          {
            run: () => {
              this.say(p, e.text || '结果在这');
              lead.react = { pose: 'read', until: this.t + 2.4 };
            },
          },
          { wait: 2.5, pose: 'carry', toLead: true },
        ]);
      }
      case 'accept': {
        const lead = this.leadOf(p);
        return this.act(p, [
          {
            run: () => {
              lead.react = { pose: 'cheer', until: this.t + 1.3 };
              this.say(lead, '通过', 2.2, 'ok');
              this.burst(p.x, p.y - 40, 'spark');
            },
          },
          { wait: 1.3, pose: 'cheer' },
        ]);
      }
    }
  }

  private leadOf(p: Person): Person {
    const lead = p.team === null ? undefined : this.people.get(leadKey(p.team));
    if (!lead) throw new Error(`${p.key} 没有主控，演不了团队的动作`);
    return lead;
  }

  /** 主控台前左右各站一个人；都有别人时站右边。自己已经站在那儿就不挪 */
  private deskSide(p: Person): Place {
    const team = p.team!;
    if (p.place?.k === 'desk') return p.place;
    const free = ([0, 1] as const).find(side => ![...this.people.values()].some(q => same(q.place, { k: 'desk', team, side })));
    return { k: 'desk', team, side: free ?? 0 };
  }

  private act(p: Person, steps: Step[]) {
    p.queue.push(steps);
    if (p.queue.length <= BACKLOG) return;
    // 跟不上了：中间的不演，把正在走的路走完，直接演最后一段
    this.drop(p);
    p.queue = [steps];
    if (p.path.length) this.put(p, p.place!);
  }
  private drop(p: Person) {
    p.steps = [];
    p.queue = [];
    p.left = null;
  }

  private say(p: Person, text: string, s = 3, tone?: 'ask' | 'bad' | 'ok') {
    const chars = [...text.replace(/\s+/g, ' ').trim()];
    if (!chars.length) return;
    p.bubble = { text: chars.length > BUBBLE_MAX ? `${chars.slice(0, BUBBLE_MAX).join('')}…` : chars.join(''), tone };
    p.bubbleUntil = this.t + s;
  }
  private fly(a: Person, b: Person, c: string) {
    if (!this.reduced) this.papers.push({ a, b, t: 0, c });
  }
  private burst(x: number, y: number, kind: Fx['kind']) {
    if (!this.reduced) this.fx.push({ x, y, t: 0, kind });
  }

  /** 名牌上的卡：动作都演完了才换成下一张，交审的路上还是交的那张 */
  private dress(p: Person) {
    if (!p.w) return;
    p.ref = p.w.job?.ref ?? '';
    p.foreign = p.w.foreign;
  }

  /* ---------------- 推进 ---------------- */

  /** 没有动作要演时该在哪。空：门外 */
  private home(p: Person): Place | null {
    if (p.seat) return p.seat;
    const i = this.line.indexOf(p);
    return i >= 0 && i < QUEUE ? { k: 'queue', i } : null;
  }

  private put(p: Person, to: Place) {
    const s = spot(this.plan, to);
    p.on = true;
    p.place = to;
    p.path = [];
    p.x = s.x;
    p.y = s.y;
  }

  /** 往那里走；已经到了返回 true */
  private walk(p: Person, to: Place, carry = false): boolean {
    if (p.on && same(p.place, to)) return !p.path.length;
    if (this.reduced) {
      this.put(p, to);
      return true;
    }
    if (!p.on) {
      if (this.t < this.doorAt) return false;
      this.doorAt = this.t + DOOR_GAP;
      this.put(p, { k: 'door' });
    }
    // 要走的人一离开工位就让出来，后面的人不用等他交完稿子
    if (p.gone && to.k !== 'seat') p.seat = null;
    p.place = to;
    p.carry = carry;
    p.path = route(this.plan, p, spot(this.plan, to));
    return !p.path.length;
  }

  step(dt: number) {
    for (let left = dt; left > 1e-9; left -= TICK) this.tick(Math.min(left, TICK));
  }

  private tick(dt: number) {
    this.t += dt;
    this.giveSeats();
    for (const p of this.people.values()) {
      if (p.bubble && p.bubbleUntil <= this.t) p.bubble = undefined;
      if (p.react && p.react.until <= this.t) p.react = null;
      if (p.kind === 'lead') continue;
      this.perform(p, dt);
      this.move(p, dt);
    }
    for (const f of this.papers) f.t += dt / FLY;
    this.papers = this.papers.filter(f => f.t < 1 && this.people.has(f.a.key) && this.people.has(f.b.key));
    for (const f of this.fx) f.t += dt;
    this.fx = this.fx.filter(f => f.t < 1);
  }

  /** 演到需要等的地方为止 */
  private perform(p: Person, dt: number) {
    for (;;) {
      if (!p.steps.length) {
        const next = p.queue.shift();
        if (!next) return this.rest(p);
        p.steps = next;
      }
      const s = p.steps[0];
      if ('go' in s) {
        const to = s.go();
        if (to && !this.walk(p, to, s.carry)) return;
      } else {
        // 上一段路走完再做
        if (p.path.length) return;
        if ('run' in s) s.run();
        else {
          p.left ??= s.wait;
          if (p.left > 0) {
            if (s.smoke && Math.floor(p.left * 2) !== Math.floor((p.left - dt) * 2)) this.burst(p.x + (Math.floor(p.left * 2) % 3) * 5 - 5, p.y - 30, 'smoke');
            p.left -= dt;
            return;
          }
          p.left = null;
        }
      }
      p.steps.shift();
    }
  }

  /** 没有动作了：回该在的地方 */
  private rest(p: Person) {
    this.dress(p);
    const h = p.gone ? null : this.home(p);
    if (h) {
      if (this.walk(p, h) && h.k === 'seat' && p.kind !== 'member' && p.ref && p.told !== p.ref) {
        p.told = p.ref;
        this.say(p, `领到 ${p.ref}`);
      }
      return;
    }
    // 减弱动效时不走到门口，直接离开
    if (p.on && !this.reduced && !this.walk(p, { k: 'door' })) return;
    p.on = false;
    p.place = null;
    if (p.gone) this.people.delete(p.key);
  }

  private move(p: Person, dt: number) {
    let left = SPEED * dt;
    while (left > 0 && p.path.length) {
      const q = p.path[0];
      const dx = q.x - p.x;
      const dy = q.y - p.y;
      const d = Math.hypot(dx, dy);
      if (d > 0.5) p.dir = Math.abs(dx) >= Math.abs(dy) ? (dx < 0 ? 'left' : 'right') : dy < 0 ? 'back' : 'front';
      if (d > left) {
        p.x += (dx / d) * left;
        p.y += (dy / d) * left;
        return;
      }
      // 坐标取整点：route 靠它判断在哪一段路上
      p.x = q.x;
      p.y = q.y;
      left -= d;
      p.path.shift();
    }
  }

  /* ---------------- 画 ---------------- */

  private sitting(p: Person) {
    return !p.path.length && (p.place?.k === 'seat' || p.place?.k === 'lead');
  }
  head(a: OfficeActor): Pt {
    const p = this.people.get(a.key);
    return { x: a.x, y: a.y - (p && this.sitting(p) ? 63 : 55) };
  }

  private poseOf(p: Person): Pose {
    if (p.path.length) return p.carry ? 'carry' : 'walk';
    if (p.react) return p.react.pose;
    const s = p.steps[0];
    if (s && 'wait' in s && s.pose) return s.pose;
    if (p.kind === 'lead') return this.reduced ? 'type' : (['snack', 'read', 'type'] as const)[Math.floor(this.t / 7) % 3];
    if (p.place?.k !== 'seat') return 'stand';
    switch (p.w!.state) {
      case 'working': return p.w!.work === 'read' ? 'read' : 'type';
      case 'idle': return 'snack';
      case 'asking': return 'hand';
      default: return 'stand';
    }
  }
  private dirOf(p: Person): Dir {
    if (p.path.length) return p.dir;
    const s = p.steps[0];
    if (s && 'wait' in s && s.toLead) return this.leadOf(p).x < p.x ? 'left' : 'right';
    return 'front';
  }

  paint(g: CanvasRenderingContext2D, night: boolean) {
    paintRoom(g, ROOMS[this.room], night, this.plan);
  }

  draw(g: CanvasRenderingContext2D, night: boolean, hover: string | null) {
    const R = ROOMS[this.room];
    const { plan, t } = this;
    const people = [...this.people.values()].filter(p => p.on);
    const items: { y: number; f: () => void }[] = [];

    const work = (x: number, y: number, who: Person | undefined, lead: boolean) => {
      items.push({ y: y - 2, f: () => chair(g, x, y, night, R) });
      items.push({
        y: y + 1,
        f: () => {
          desk(g, x, y, night, R, { lead, team: who?.color });
          lid(g, x, y - 24, who?.agent ?? null);
          if (who && night) glow(g, x, y - 30);
        },
      });
    };
    const seated = people.filter(p => this.sitting(p));
    for (const r of plan.rooms) r.seats.forEach((s, i) => work(s.x, s.y, seated.find(p => same(p.place, { k: 'seat', host: r.host!, i })), false));
    for (const l of plan.leads) work(l.x, l.y, seated.find(p => p.kind === 'lead' && p.team === l.team), true);
    for (const p of this.props) items.push({ y: p.y, f: () => p.draw(g, night, t) });

    for (const p of seated) if (p.team !== null && p.kind === 'member') this.link(g, p);
    for (const p of people) items.push({ y: p.y, f: () => this.drawPerson(g, p, hover === p.key) });
    items.sort((a, b) => a.y - b.y).forEach(i => i.f());

    if (R.air && !this.reduced) air(g, R.air, t, plan.W, plan.H);
    for (const f of this.papers) this.drawPaper(g, f);
    for (const f of this.fx) drawFx(g, f);
  }

  private drawPerson(g: CanvasRenderingContext2D, p: Person, hover: boolean) {
    const sit = this.sitting(p);
    const pose = this.poseOf(p);
    const speed = pose === 'type' ? 7 : pose === 'walk' || pose === 'carry' ? 8 : 2;
    const f = this.reduced ? 0 : Math.floor(this.t * speed + p.n) % 4;
    const img = sprite({ model: p.character, dir: this.dirOf(p), pose, f: pose === 'stand' ? f % 2 : f, blink: !this.reduced && (this.t + p.n * 1.7) % 4 < 0.14 });
    const x = Math.round(p.x) - SW / 2;
    const y = Math.round(p.y) - FOOT - (sit ? 8 : 0);
    g.save();
    // 在做别的白板的卡
    if (p.foreign) g.globalAlpha = 0.55;
    if (!sit) {
      g.fillStyle = '#00000030';
      g.fillRect(Math.round(p.x) - 9, Math.round(p.y) - 1, 18, 3);
    }
    if (hover) {
      g.shadowColor = '#ffffff';
      g.shadowBlur = 0;
      const k = g.getTransform().a;
      for (const [ox, oy] of [[1, 0], [-1, 0], [0, 1], [0, -1]]) {
        g.shadowOffsetX = ox * k;
        g.shadowOffsetY = oy * k;
        g.drawImage(img, x, y);
      }
      g.shadowColor = 'transparent';
    }
    g.drawImage(img, x, y);
    g.restore();
  }

  /** 主控和成员之间的连线：有任务单在飞时亮起来 */
  private link(g: CanvasRenderingContext2D, p: Person) {
    const lead = this.leadOf(p);
    const hot = this.papers.some(f => f.a === p || f.b === p);
    g.fillStyle = p.color!;
    g.globalAlpha = hot ? 0.95 : 0.4;
    const y0 = lead.y - 4;
    const n = Math.floor(Math.hypot(p.x - lead.x, p.y - y0) / 7);
    const run = this.reduced ? 0 : (this.t * (hot ? 6 : 1.5)) % 1;
    for (let i = 0; i <= n; i++) {
      const k = (i + run) / n;
      if (k <= 1) g.fillRect(Math.round(lead.x + (p.x - lead.x) * k), Math.round(y0 + (p.y - y0) * k), 2, 2);
    }
    g.globalAlpha = 1;
  }

  private drawPaper(g: CanvasRenderingContext2D, f: Paper) {
    const a = this.head(f.a);
    const b = this.head(f.b);
    const e = f.t < 0.5 ? 2 * f.t * f.t : 1 - (2 - 2 * f.t) ** 2 / 2;
    const x = Math.round(a.x + (b.x - a.x) * e);
    const y = Math.round(a.y + 16 + (b.y - a.y) * e - Math.sin(Math.PI * e) * 34);
    g.fillStyle = '#2b2430';
    g.fillRect(x - 6, y - 5, 12, 10);
    g.fillStyle = '#ffffff';
    g.fillRect(x - 5, y - 4, 10, 8);
    g.fillStyle = f.c;
    g.fillRect(x - 5, y - 4, 10, 3);
    g.fillStyle = '#9aa3b5';
    g.fillRect(x - 3, y + 1, 6, 1);
  }
}

/** 晚上电脑屏幕的光 */
function glow(g: CanvasRenderingContext2D, x: number, y: number) {
  const q = g.createRadialGradient(x, y, 2, x, y, 34);
  q.addColorStop(0, 'rgba(190,225,255,.28)');
  q.addColorStop(1, 'rgba(190,225,255,0)');
  g.fillStyle = q;
  g.fillRect(x - 34, y - 34, 68, 68);
}

function drawFx(g: CanvasRenderingContext2D, f: Fx) {
  const k = f.t;
  g.globalAlpha = 1 - k;
  if (f.kind === 'smoke') {
    const s = 4 + Math.round(k * 6);
    g.fillStyle = '#5a5f70';
    g.fillRect(Math.round(f.x - s / 2), Math.round(f.y - 26 - k * 22), s, s);
  } else
    for (let i = 0; i < 10; i++) {
      const an = (i / 10) * Math.PI * 2;
      const d = 6 + k * 22;
      g.fillStyle = f.kind === 'poof' ? '#e6ebf2' : ['#ffd36b', '#3ddc97', '#4db5ff', '#ff8fa3'][i % 4];
      g.fillRect(Math.round(f.x + Math.cos(an) * d), Math.round(f.y + Math.sin(an) * d * 0.8), 3, 3);
    }
  g.globalAlpha = 1;
}
