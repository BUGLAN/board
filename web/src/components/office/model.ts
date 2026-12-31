/* ==========================================================================
   白板页「可视化」的数据约定（default/main#775）
   feed.ts 把工作区、派发、过程事件、团队接口整理成这里的样子；office.ts（像素引擎）只认这里的样子，不碰 store 和接口；
   OfficeView.tsx 把两边接起来，画布之外的名牌、墙上的白板用 DOM 画。
   ========================================================================== */

/** 人物：由模型决定长相；认不出模型时按它跑在哪个 agent 里（characterOf） */
export type Character = 'deepseek' | 'claude' | 'gpt' | 'other';

/** 坐在工位上时在做什么：由最近一次工具调用决定 */
export type Work = 'read' | 'edit' | 'run';

/** 要展示的一台机器（有人时只有有人的，都没人时是全部在线的）：一间房，`seats` 个工位（同时最多几个会话；正在跑的比上限多时按正在跑的数） */
export interface OfficeHost {
  id: number;
  name: string;
  seats: number;
}

/** 手上的活：派送是一张卡，团队任务可能没有卡 */
export interface OfficeJob {
  /** 名牌上的短写：当前白板的卡 `#12`，别的白板的卡 `项目/白板#12`；没有卡的团队任务为空 */
  ref: string;
  title: string;
  /** 能点开的卡片 */
  board?: string;
  card?: number;
}

/** 派送：queued 排队（在门厅等）| working 在工位上做。
    自己开的会话：working 手上有卡 | idle 没有（拆需求、两张卡之间）。
    团队成员：idle 没有任务或已验收 | queued 派了活、机器还没开始 | working | asking 提了问题或停下来等主控 | review 交了结果等主控验收 */
export type WorkerState = 'queued' | 'working' | 'idle' | 'asking' | 'review';

/** 一个人：派送的一个会话（同一个 agent 进程接着做几张卡，人不换）、一个团队成员，或人在终端里自己开的一个会话 */
export interface OfficeWorker {
  /** `s:<会话标识>`、`m:<成员 id>`、`a:<agent 名字>`：同一个人前后两次同步的 key 不变 */
  key: string;
  kind: 'dispatch' | 'member' | 'session';
  character: Character;
  /** 名牌上的名字：模型名，没有模型时是 agent 的名称 */
  label: string;
  /** agent 标识：工位上电脑的样子 */
  agent: string;
  /** 角色名（没有角色时为空）；自己开的会话是它的 agent 名字 */
  role: string;
  /** 在哪台机器（OfficeHost.id）；排队、还没挑到机器时为空 */
  host: number | null;
  state: WorkerState;
  work: Work;
  job: OfficeJob | null;
  /** 在做别的白板的卡：画成半透明 */
  foreign: boolean;
  /** 所在团队（OfficeTeam.id）；派送没有 */
  team?: number;
  /** 加入协作的：人照样坐着，墙上的卡不写成它在做 */
  join?: boolean;
  /** 从什么时候开始的（毫秒） */
  since: number;
}

/** 一个活跃的团队：主控坐在门厅的主控台 */
export interface OfficeTeam {
  id: number;
  name: string;
  character: Character;
  agent: string;
  /** 主控在哪台机器（机器名） */
  host: string;
  /** 小旗、连线、名牌的颜色（#rrggbb） */
  color: string;
}

export interface OfficeState {
  hosts: OfficeHost[];
  workers: OfficeWorker[];
  teams: OfficeTeam[];
}

/** 派送的一张卡怎么结束的：review 交审（含拆解完成）| stuck 做不下去 | crashed 异常退出、超时、机器掉线 | gone 停止、取消、没领到 | quota 额度用完 */
export type Outcome = 'review' | 'stuck' | 'crashed' | 'gone' | 'quota';

/** 两次同步之间发生的一次性的事：引擎演一段动作。key 都是 OfficeWorker.key */
export type OfficeEvent =
  /** 派送的、自己开的会话手上的一张卡结束了。last：这个会话没有下一张（人演完就下班）；不是 last 时演完回到工位 */
  | { type: 'end'; key: string; outcome: Outcome; last: boolean }
  /** 主控派活、补充要求、答复（任务单从主控飞给成员） */
  | { type: 'assign'; key: string; text: string }
  /** 成员提问（飞给主控，成员举手，直到状态不再是 asking） */
  | { type: 'ask'; key: string; text: string }
  /** 成员报进度，或任何人冒一句话（只有气泡） */
  | { type: 'say'; key: string; text: string }
  /** 成员交结果：走到主控面前递过去，回工位等验收 */
  | { type: 'report'; key: string; text: string }
  /** 主控验收通过 */
  | { type: 'accept'; key: string }
  /** 成员这一轮失败或被停止 */
  | { type: 'fail'; key: string; text: string };

/* ---------------- 像素引擎对外的样子（office.ts 实现，OfficeView.tsx 使用） ---------------- */

/** 摆法：由机器数、工位数、团队数算出来，单位是像素格；画布按窗口大小放大 */
export interface OfficePlan {
  W: number;
  H: number;
  /** 后墙上的白板（DOM 盖在上面） */
  wall: { x: number; y: number; w: number; h: number };
  /** 要用 DOM 画的牌子（中点、上边）：机器名和占用、待审核和需要人处理的台子、门厅排不下的人数。
      机器的牌子挂在一段前墙上，w 是这段墙多宽：名字太长时截断，不伸到门洞和隔壁房间 */
  plates: { kind: 'host' | 'review' | 'human' | 'queue'; x: number; y: number; host?: number; w?: number }[];
}

export interface OfficeActor {
  /** OfficeWorker.key；主控是 `t:<团队 id>` */
  key: string;
  kind: OfficeWorker['kind'] | 'lead';
  character: Character;
  agent: string;
  label: string;
  /** 名牌上跟在名字后面的短写（`#12`），没有时为空 */
  ref: string;
  /** 团队颜色；派送没有 */
  color?: string;
  foreign: boolean;
  /** 脚底中点（像素格） */
  x: number;
  y: number;
  /** 头顶的气泡：没有时不画 */
  bubble?: { text: string; tone?: 'ask' | 'bad' | 'ok' };
}

export interface OfficeEngine {
  readonly plan: OfficePlan;
  readonly actors: readonly OfficeActor[];
  /** 门厅排不下、没画出来的排队人数 */
  readonly waiting: number;
  /** 有人在走、任务单在飞、有烟花：界面按 30 帧画，否则 8 帧 */
  readonly busy: boolean;
  /** 状态里已经没有、还没走出画面的人，原来在哪几台机器上 */
  readonly leaving: ReadonlySet<number>;
  /** 换一间（rooms.ts 的下标） */
  setRoom(i: number): void;
  /** 同步到最新状态。instant：不演，直接摆到位（刚打开、切回标签页、机器数变了要重新摆） */
  sync(state: OfficeState, events: OfficeEvent[], instant?: boolean): void;
  /** 过了 dt 秒 */
  step(dt: number): void;
  /** 不动的底：墙、地板、窗、地毯（换房间、摆法、深浅色时重画一次） */
  paint(g: CanvasRenderingContext2D, night: boolean): void;
  /** 会动的：人、桌椅、摆件、任务单、飘着的东西。hover 是鼠标指着的人（描一圈白边） */
  draw(g: CanvasRenderingContext2D, night: boolean, hover: string | null): void;
  /** 名牌、气泡的位置：头顶中点 */
  head(a: OfficeActor): { x: number; y: number };
}
