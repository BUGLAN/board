/* ==========================================================================
   「可视化」的取数（default/main#775）：工作区一变、有新的过程事件时，把要的东西取齐，整理好交给像素引擎
   - 工作区（store 里已经有）带着机器和没结束的派发；活跃的团队、最近的工具调用另外取，各是一个轻接口
   - 派发结束后就不在工作区里了，怎么结束的（交审、做不下去、异常退出）按卡片取一次派发记录
   - 自己开的会话没有派发记录：手上的卡没了，取一次这张卡，看它去了哪一列
   - 一次只取一轮：取的过程中又变了，取完再来一轮，不会有旧结果盖住新结果
   - 页面看不见时不取；切回来直接摆成现在的样子，不补演中间的事
   ========================================================================== */
import type { AgentInfo, CardDetail, Dispatch, RunActivity, Team, Workspace } from '../../lib/types';
import { crowded, dropEvent, droppedCards, endedRuns, endEvent, occupied, officeState, sayOf, sessionKey, sessionOf, teamEvents } from './feed';
import type { OfficeEngine, OfficeEvent, OfficeState } from './model';

export interface Source {
  teams(): Promise<Team[]>;
  activity(): Promise<RunActivity[]>;
  cardDispatches(board: string, card: number): Promise<Dispatch[]>;
  card(board: string, card: number): Promise<CardDetail>;
}

/** 整理好的一份：界面画墙上的头像、机器牌子用 */
export interface Snapshot {
  state: OfficeState;
  teams: Team[];
  /** 取不到团队或工具调用（派送照常显示），或者画面更新不了的原因 */
  error: string | null;
}

/** 工作区变了：稍等一下，把连着的几次推送合成一轮 */
const WS_DELAY = 150;
/** 过程事件来得很密（每个工具调用一次）：最多这么久取一次 */
const RUN_DELAY = 1500;
/** 同一个人两句话至少隔这么久 */
const SAY_GAP = 5000;

const why = (e: unknown) => (e instanceof Error ? e.message : String(e));

export class OfficeSync {
  private ws: Workspace | null = null;
  private path = '';
  private runs: Dispatch[] = [];
  private agents: AgentInfo[] = [];
  private peak = new Map<number, number>();
  /** 没人了、等画面静下来再收的房间 */
  private closing = new Set<number>();
  private teams: Team[] = [];
  private acts = new Map<number, RunActivity>();
  private said = new Map<number, number>();
  /** 下一轮直接摆到位：第一次、换了白板、切回标签页 */
  private instant = true;
  private need = { teams: true, activity: true };
  private busy = false;
  private again = false;
  private timer = 0;
  private due = Infinity;
  private stopped = false;
  private last: Snapshot = { state: { hosts: [], workers: [], teams: [] }, teams: [], error: null };

  constructor(
    private engine: OfficeEngine,
    private src: Source,
    private done: (s: Snapshot) => void,
    private now: () => number = Date.now,
  ) {}

  /** 工作区或当前白板变了 */
  push(ws: Workspace, path: string) {
    if (path !== this.path) this.instant = true;
    this.ws = ws;
    this.path = path;
    this.need = { teams: true, activity: true };
    this.plan(this.instant ? 0 : WS_DELAY);
  }

  /** 这几个派发有新的过程事件 */
  ran(ids: number[]) {
    if (!this.ws?.dispatches?.some(d => ids.includes(d.id))) return;
    this.need.activity = true;
    this.plan(RUN_DELAY);
  }

  /** 切回标签页：中间发生的不补演 */
  resume() {
    this.instant = true;
    if (this.ws) this.push(this.ws, this.path);
  }

  /** 画面走了一步：有该收的房间，等离场的都走出画面、也没有人在走，再重排一次。
      重排时正在走的人会直接到终点，别的房间的人离场到一半也会跟着消失，所以要等全部静下来。不用重新取数 */
  stepped() {
    if (!this.closing.size || this.engine.busy || this.engine.leaving.size) return;
    this.closing.clear();
    this.plan(0);
  }

  stop() {
    this.stopped = true;
    clearTimeout(this.timer);
  }

  private plan(ms: number) {
    const at = this.now() + ms;
    if (this.stopped || document.hidden || at >= this.due) return;
    clearTimeout(this.timer);
    this.due = at;
    this.timer = window.setTimeout(() => {
      this.due = Infinity;
      // 画面更新不了（引擎发现数据对不上）：停在上一次的样子，把原因写出来，不能悄悄停住
      this.run().catch(e => this.stopped || this.done({ ...this.last, error: `画面没更新：${why(e)}` }));
    }, ms);
  }

  private async run() {
    if (this.busy) {
      this.again = true;
      return;
    }
    this.busy = true;
    try {
      do {
        this.again = false;
        await this.once();
      } while (this.again && !this.stopped);
    } finally {
      this.busy = false;
    }
  }

  private async once() {
    const { ws, path, instant, need } = this;
    if (!ws) return;
    this.instant = false;
    this.need = { teams: false, activity: false };
    const ds = ws.dispatches ?? [];
    const ended = instant ? [] : endedRuns(this.runs, ds);
    const online = ws.agents ?? [];
    const dropped = instant ? [] : droppedCards(this.agents, online);
    const running = ds.some(d => d.state === 'running');
    const cards = Promise.allSettled(dropped.map(d => this.src.card(d.board, d.card)));
    const [teams, acts, ...results] = await Promise.allSettled([
      need.teams ? this.src.teams() : Promise.resolve(this.teams),
      need.activity && running ? this.src.activity() : Promise.resolve(running ? [...this.acts.values()] : []),
      ...ended.map(d => this.src.cardDispatches(d.board, d.card)),
    ]);
    const places = await cards;
    if (this.stopped) return;
    const failed = [teams, acts].find(r => r.status === 'rejected');
    // 没取到的下一轮再取
    if (teams.status === 'rejected') this.need.teams = true;
    if (acts.status === 'rejected') this.need.activity = true;
    const nextTeams = teams.status === 'fulfilled' ? teams.value : this.teams;
    const nextActs = acts.status === 'fulfilled' ? new Map(acts.value.map(a => [a.dispatch, a])) : this.acts;

    const events: OfficeEvent[] = [];
    ended.forEach((d, i) => {
      const r = results[i];
      const result = r.status === 'fulfilled' ? r.value.find(x => x.id === d.id)?.result : null;
      // 查不到结果（卡片连同派发记录被删了）：没有这一段可演，人直接走
      if (result) events.push(endEvent(d, result, ds));
    });
    const statuses = new Map(ws.projects.flatMap(p => p.boards.map(b => [b.path, b.statuses] as const)));
    const seen = new Set(this.last.state.workers.map(w => w.key));
    dropped.forEach((d, i) => {
      const r = places[i];
      const flow = statuses.get(d.board);
      // 卡片、白板被删了：没有这一段可演；算在团队成员头上的会话没有单独的人
      if (r.status === 'fulfilled' && flow && seen.has(sessionKey(d.name))) events.push(dropEvent(d, r.value, flow));
    });
    const feed = { ws, path, activity: nextActs, teams: nextTeams };
    const workers = officeState(feed).workers;
    const now = new Set(workers.map(w => w.key));
    const here = occupied(workers);
    // 这一轮才走的，加上之前走的、还没收房间的
    const leaving = new Set(instant ? [] : [...this.closing, ...this.engine.leaving, ...occupied(this.last.state.workers.filter(w => !now.has(w.key)))]);
    for (const h of this.peak.keys()) if (instant || !(here.has(h) || leaving.has(h))) this.peak.delete(h);
    const state = officeState({ ...feed, peak: this.peak, leaving: this.last.state.hosts.filter(h => leaving.has(h.id)) });
    this.closing = new Set([...leaving].filter(h => !here.has(h)));
    for (const [h, n] of crowded(state.workers)) this.peak.set(h, Math.max(n, this.peak.get(h) ?? 0));
    if (!instant) {
      events.push(...teamEvents(this.teams, nextTeams));
      // 工具调用取得比工作区晚，可能带着工作区里还没有的会话：等下一轮工作区来了再说
      for (const a of nextActs.values()) {
        const text = sayOf(a);
        const old = this.acts.get(a.dispatch);
        if (!text || !now.has(`s:${a.session}`) || (old && old.at >= a.at) || this.now() - (this.said.get(a.session) ?? 0) < SAY_GAP) continue;
        this.said.set(a.session, this.now());
        events.push({ type: 'say', key: `s:${a.session}`, text });
      }
    }
    this.runs = ds;
    this.agents = online;
    this.teams = nextTeams;
    this.acts = nextActs;
    const alive = new Set(ds.map(sessionOf));
    for (const s of this.said.keys()) if (!alive.has(s)) this.said.delete(s);

    this.engine.sync(state, events, instant);
    this.last = { state, teams: nextTeams, error: failed?.status === 'rejected' ? `团队和过程取不到：${why(failed.reason)}` : null };
    this.done(this.last);
  }
}
