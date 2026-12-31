/* ==========================================================================
   界面状态：活动栏 Tab、侧栏、筛选、各种弹窗与浮层、toast、高亮
   ========================================================================== */
import { create } from 'zustand';
import type { ApiError } from '../lib/api';
import { initialTabOf, syncUrl } from '../lib/route';
import { isTab, TAB_ORDER, type Tab } from '../lib/tabs';
import type { ColumnKey, Dispatch, Label } from '../lib/types';
import { pref } from '../lib/util';

/** 一张可以放大查看的图片 */
export interface ImageRef {
  src: string;
  alt: string;
}
export { TAB_ORDER, isTab, type Tab };

export interface Toast {
  id: number;
  type: 'error' | 'success' | 'info';
  title: string;
  text?: string;
  code?: string;
  duration: number;
  action?: { label: string; fn: () => void };
}

export interface ConfirmReq {
  title: string;
  /** 说明文字：换行按段落显示（多行用 \n 分隔），长的内容（目录列表之类）不撑破弹窗、在框里滚动 */
  text: string;
  /** 正文按 Markdown 显示（「发现新版本」的更新说明来自 CHANGELOG）；默认按纯文本，换行照原样显示 */
  markdown?: boolean;
  ok?: string;
  /** 取消按钮的文字，默认「取消」 */
  cancel?: string;
  icon?: ConfirmIcon;
  /** warn：要人确认时把风险说清楚（黄色图标，而不是默认的红色危险图标） */
  tone?: 'danger' | 'warn';
  /** 确认框里的一个勾选项（移除机器时「同时吊销它用的令牌」）：勾没勾由 confirmCheck 返回；why 有值时不能勾，写明原因 */
  check?: { label: string; why?: string; box: { checked: boolean } };
  resolve: (v: boolean) => void;
}

export interface FormField {
  name: string;
  label: string;
  hint?: string;
  /** markdown：多行编辑框，能粘贴、拖入图片和文件（上传到 board 这块白板） */
  type?: 'text' | 'key' | 'color' | 'select' | 'markdown';
  /** markdown 字段的附件传到哪块白板 */
  board?: string;
  value?: string;
  placeholder?: string;
  /** 输入框最多多少字；默认 60，标识（key）固定 32 */
  maxLength?: number;
  required?: boolean;
  readonly?: boolean;
  /** 标识自动跟随这个字段，直到用户手动修改 */
  from?: string;
  auto?: (src: string, v: Record<string, string>) => string;
  validate?: (value: string, v: Record<string, string>) => string | null;
  options?: { value: string; label: string }[];
}

export interface FormCfg {
  title: string;
  subtitle?: string;
  submit?: string;
  fields: FormField[];
  preview?: 'project' | 'board' | 'edit-board';
  previewData?: Record<string, string>;
  /** 打开时定位到这个字段（默认第一个可编辑的） */
  focus?: string;
  onSubmit: (v: Record<string, string>) => Promise<void>;
}

export interface PickerReq {
  rect: DOMRect;
  project: string;
  selected: number[];
  onToggle: (id: number, on: boolean) => void | Promise<void>;
  /** 给了就只在这些标签里选（不取 project 的标签），也不能新建、管理：例如机器的领取规则，标签来自几个项目、按名称对应 */
  labels?: Label[];
}

/** 确认框的图标：默认的危险动作图标（trash 等）；update 是「发现新版本」，主按钮用品牌色、不是危险动作 */
export type ConfirmIcon = 'trash' | 'tag' | 'reset' | 'logout' | 'key' | 'unlock' | 'alert' | 'host' | 'update';

export interface CtxReq {
  /** prompts：白板页头的「提示词」菜单，id 是白板路径；
      move：卡片详情底部的「移动到」，id 是卡片编号；bulk-move：白板批量条的「移动到」（移动选中的卡片，id 不用）；select：选择框的选项；
      tabs：手机底栏「更多」里的 Tab（id 不用） */
  kind: 'project' | 'board' | 'prompts' | 'move' | 'bulk-move' | 'select' | 'tabs';
  id: string;
  x: number;
  y: number;
  /** 从按钮弹出时右对齐（select 左对齐，至少和选择框一样宽） */
  anchor?: DOMRect;
  /** select：选择框（components/bits Select）点开的选项列表，id 是那个选择框的标识 */
  items?: { value: string; label: string; disabled?: boolean }[];
  value?: string;
  pick?: (value: string) => void;
}

export interface Flash {
  key: number;
  color: string;
  label: string;
}

export interface DragUI {
  id: number;
  fromCol: ColumnKey;
  /** 预览中卡片所在的位置（不合法时回到原位） */
  col: ColumnKey;
  index: number;
  /** 指针下的列 */
  over: ColumnKey | null;
  valid: boolean;
  veto: { title: string; message: string; code: string } | null;
  /** 已经松手、幽灵正飞向落点：状态块不再冻结尺寸，和幽灵同时补间到落位后的位置（default/main#419） */
  dropping?: boolean;
}

/** 机器页的三个视图：总览 / 对比 / 接单（sched）。共用配置、领取规则在 Agent tab；以前记住的「共用配置」回到总览 */
export type HostsView = 'racks' | 'compare' | 'sched';
function initialHostsView(): HostsView {
  const v = pref.get<string>('hosts.view', 'racks');
  return v === 'compare' || v === 'sched' ? v : 'racks';
}

interface UIState {
  tab: Tab;
  side: boolean;
  filter: string;
  /** 侧栏选中的标签（ID）：卡片带其中任一个就算命中；与 filter 同时生效 */
  labelSel: number[];
  creator: { open: boolean; column: 'todo' | 'inbox'; seq: number };
  palette: { open: boolean; prefill: string };
  switcher: boolean;
  confirm: ConfirmReq | null;
  form: FormCfg | null;
  labelsOf: string | null;
  picker: PickerReq | null;
  ctx: CtxReq | null;
  toasts: Toast[];
  flashes: Record<number, Flash>;
  drag: DragUI | null;
  /** 已经松手、幽灵还在飞，又被下一次拖动顶出 drag 的卡片：落位之前照旧画在落点（占位），见 startDrag */
  landing: DragUI[];
  /** 定位到卡片；pulse 为 false 时只滚过去，不放光环（刚在本窗口新建的卡片） */
  reveal: { id: number; key: number; pulse: boolean } | null;
  reject: { col: ColumnKey; key: number } | null;
  /** 放大查看的图片（附件）：同一张卡片 / 同一条动态里的全部图片，index 是正在看的那张 */
  image: { list: ImageRef[]; index: number } | null;
  /** 查看文本类附件（default/main#287）：链接、文件名 */
  textFile: { url: string; name: string } | null;
  /** 正在播放的视频附件（附件列表点开的） */
  video: { url: string; name: string } | null;
  /** 打开的白板设置（居中弹窗）：白板路径；focus 是要定位到的状态（点状态块标题上的排序标记打开时） */
  boardSettings: { path: string; focus?: string } | null;
  /** 打开的项目设置（居中弹窗）：项目标识 */
  projectSettings: string | null;
  /** 打开的定时建卡（居中弹窗）：白板路径 */
  cardCrons: string | null;
  /** 打开的机器详情：机器名；'new' 是「添加机器」 */
  host: string | null;
  /** 打开机器详情时要直接到的页签（从供应商卡片点进来到 agent 页）；弹窗用过就清掉 */
  hostTab: 'overview' | 'chats' | 'agents' | 'settings' | null;
  /** 机器 Tab 主区：总览、对比、共用配置（选过的记在本机） */
  hostsView: HostsView;
  /** 卡片详情里的「派发」对话框，或白板批量条的「派送」：卡片编号 */
  /** move：改派这条还在排队的派发（派发 ID），不是新派 */
  dispatchOf: { cards: number[]; move?: number; join?: boolean } | null;
  /** 卡片详情里的「复制为新卡片」面板：原卡编号（PRD §10.8） */
  copyOf: number | null;
  /** 打开的「会话」弹窗：会话里任一次派发的 ID；card 是要定位到的那张卡 */
  session: SessionReq | null;
  /** 打开的复盘台（PRD §10.14）：当前白板上哪几个状态；mode 是复盘（交审）还是处理（需要人处理） */
  review: { cols: string[]; mode: 'review' | 'human' } | null;
  /** 手机白板页的底部抽屉：筛选框、标签、正在工作、最近动态（桌面端在侧栏里） */
  boardSheet: boolean;
}

const initialTab = (): Tab => initialTabOf(location.pathname, location.search, pref.get<Tab>('tab', 'board'));

/** 侧栏展开 / 收起按 Tab 各记一份：切到别的 Tab 再切回来，恢复上次的选择 */
const sides = (): Partial<Record<Tab, boolean>> => pref.get('sides', {});
/** 窗口窄于 1200px 时，没记过的 Tab 默认收起侧栏（default/main#756） */
const NARROW = '(max-width: 1199.98px)';
const narrow = () => typeof window !== 'undefined' && !!window.matchMedia?.(NARROW).matches;
const sideOf = (tab: Tab) => sides()[tab] ?? !narrow();

export const useUI = create<UIState>(() => ({
  tab: initialTab(),
  side: sideOf(initialTab()),
  filter: '',
  labelSel: [],
  creator: { open: false, column: 'todo', seq: 0 },
  palette: { open: false, prefill: '' },
  switcher: false,
  confirm: null,
  form: null,
  labelsOf: null,
  picker: null,
  ctx: null,
  toasts: [],
  flashes: {},
  drag: null,
  landing: [],
  reveal: null,
  reject: null,
  image: null,
  textFile: null,
  video: null,
  boardSettings: null,
  projectSettings: null,
  cardCrons: null,
  host: null,
  hostTab: null,
  hostsView: initialHostsView(),
  dispatchOf: null,
  copyOf: null,
  session: null,
  review: null,
  boardSheet: false,
}));

const set = useUI.setState;
// 按地址定下的初始 Tab 也记下来（和 setTab 一样）：不然记住的 Tab 会过期，下次打开根路径时回到很久以前的 Tab（default/main#749）
pref.set('tab', useUI.getState().tab);
const get = useUI.getState;

/* ------------------------------ Tab / 侧栏 ------------------------------ */

export function setTab(tab: Tab, { toggle = false } = {}) {
  const prev = get().tab;
  if (toggle && prev === tab && !window.matchMedia('(max-width: 760px)').matches) {
    setSide(!get().side);
    return;
  }
  if (prev === tab) return;
  const side = sideOf(tab);
  const changed = side !== get().side;
  set({ tab, side });
  pref.set('tab', tab);
  // 地址栏带着当前白板和 Tab：刷新后回到同一个页面
  syncUrl();
  if (changed) notifyResize();
}

/** 展开 / 收起当前 Tab 的侧栏，并记住 */
export function setSide(open: boolean) {
  if (open === get().side) return;
  set({ side: open });
  pref.set('sides', { ...sides(), [get().tab]: open });
  notifyResize();
}

const notifyResize = () => setTimeout(() => window.dispatchEvent(new Event('resize')), 440);

// 窗口宽度跨过 1200px 时，当前 Tab 没记过侧栏状态就跟着变
if (typeof window !== 'undefined' && window.matchMedia) {
  window.matchMedia(NARROW).addEventListener?.('change', () => {
    const side = sideOf(get().tab);
    if (side === get().side) return;
    set({ side });
    notifyResize();
  });
}

export const setFilter = (filter: string) => set({ filter });
// 选中、取消时换一个新数组（取消时元素变了），侧栏按 labelSel 过滤标签（lib/sidebarLabels.ts）拿它当 useMemo 的依赖
export const toggleLabelSel = (id: number) =>
  set(s => (s.labelSel.some(x => x === id) ? { labelSel: s.labelSel.filter(x => x !== id) } : { labelSel: [...s.labelSel, id] }));
export const setBoardSheet = (open: boolean) => set({ boardSheet: open });
export const clearLabelSel = () => set(s => (s.labelSel.length ? { labelSel: [] } : s));

/* ------------------------------ 弹窗 ------------------------------ */

export const openCreator = (column: 'todo' | 'inbox' = get().tab === 'inbox' ? 'inbox' : 'todo') =>
  set(s => ({ creator: { open: true, column, seq: s.creator.seq + 1 } }));
export const closeCreator = () => set(s => ({ creator: { ...s.creator, open: false } }));

/** 放大查看图片。list 是可以左右切换的同组图片（附件列表、同一段 Markdown 里的图片），不给就只看这一张 */
export const openImage = (src: string, alt = '', list?: ImageRef[]) => {
  const all = list?.length ? list : [{ src, alt }];
  const i = all.findIndex(x => x.src === src);
  set({ image: i < 0 ? { list: [{ src, alt }], index: 0 } : { list: all, index: i } });
};
/** 上一张 / 下一张：到第一张、最后一张时停住（按钮禁用），不循环 */
export const stepImage = (d: -1 | 1) =>
  set(s => {
    if (!s.image) return {};
    const index = s.image.index + d;
    return index < 0 || index >= s.image.list.length ? {} : { image: { ...s.image, index } };
  });
export const closeImage = () => set({ image: null });
/** 在界面里查看文本类附件（lib/textFile 判断哪些算），不下载 */
export const openTextFile = (url: string, name: string) => set({ textFile: { url, name } });
export const closeTextFile = () => set({ textFile: null });
/** 播放视频附件（lib/videoFile 判断哪些算） */
export const openVideo = (url: string, name: string) => set({ video: { url, name } });
export const closeVideo = () => set({ video: null });
export const openPalette = (prefill = '') => set({ palette: { open: true, prefill } });
export const closePalette = () => set(s => ({ palette: { ...s.palette, open: false } }));

export const openSwitcher = () => set({ switcher: true });
export const closeSwitcher = () => set({ switcher: false });

/** 已经打开、正等着的确认框；后来的排在后面，前一个 settle 之后才显示 */
const confirmQueue: ConfirmReq[] = [];

export function confirm(req: Omit<ConfirmReq, 'resolve'>): Promise<boolean> {
  return new Promise(resolve => {
    confirmQueue.push({ ...req, resolve });
    if (confirmQueue.length === 1) set({ confirm: confirmQueue[0] });
  });
}
/** 带一个勾选项的确认框：返回点没点确认、勾没勾 */
export async function confirmCheck(req: Omit<ConfirmReq, 'resolve' | 'check'> & { check: { label: string; why?: string } }) {
  const box = { checked: false };
  const ok = await confirm({ ...req, check: { ...req.check, box } });
  return { ok, checked: ok && box.checked && !req.check.why };
}
export function settleConfirm(v: boolean) {
  const c = get().confirm;
  if (!c) return;
  c.resolve(v);
  confirmQueue.shift();
  set({ confirm: confirmQueue[0] ?? null });
}

export const openForm = (form: FormCfg) => set({ form });
export const closeForm = () => set({ form: null });

export const manageLabels = (project: string) => set({ labelsOf: project, picker: null });
export const closeLabels = () => set({ labelsOf: null });

export const openPicker = (req: PickerReq) => set({ picker: req });
export const updatePicker = (selected: number[]) => set(s => (s.picker ? { picker: { ...s.picker, selected } } : {}));
export const closePicker = () => set({ picker: null });

/** 打开 / 关掉（null）机器详情；tab 是要直接到的页签（不给时换机器留着原来的页签） */
export const openHost = (name: string | null, tab?: UIState['hostTab']) => set({ host: name, hostTab: tab ?? null });
/** 机器 Tab 主区切到总览、对比或共用配置 */
export const setHostsView = (v: HostsView) => {
  pref.set('hosts.view', v);
  set({ hostsView: v });
};
/** 打开「派发」对话框；move 是改派这条排队的派发，join 是邀请一个会话加入这张卡的协作 */
export const openDispatch = (card: number | null, { move, join }: { move?: number; join?: boolean } = {}) =>
  set({ dispatchOf: card == null ? null : { cards: [card], move, join } });
/** 批量派送：选中的卡片一起去排队；不可派的在对话框里说明并跳过 */
export const openDispatchMany = (cards: number[]) => {
  const list = [...new Set(cards.filter(id => id > 0))];
  set({ dispatchOf: list.length ? { cards: list } : null });
};
/** 打开「会话」弹窗：id 是会话里任一次派发，card 是要定位到的卡；known 是打开它的那一行已经有的派发（这个会话的），
    取回来之前头部、卡片列表、各段标题先按它画，只有输出画骨架 */
export interface SessionReq {
  id: number;
  card?: number;
  known?: Dispatch[];
}
/** 打开 / 关掉（null）「会话」弹窗 */
export const openSession = (req: SessionReq | null) => set({ session: req });
export const openReview = (req: { cols: string[]; mode: 'review' | 'human' } | null) => set({ review: req });

export const openCtx = (req: CtxReq) => set({ ctx: req });
export const closeCtx = () => set({ ctx: null });

/** 打开 / 关掉（null）白板设置；focus：定位到这个状态的排序依据 */
export const openBoardSettings = (path: string | null, focus?: string) => set({ boardSettings: path ? { path, focus } : null });
/** 打开 / 关掉（null）项目设置 */
export const openProjectSettings = (project: string | null) => set({ projectSettings: project });
/** 打开 / 关掉（null）一块白板的定时建卡 */
export const openCardCrons = (path: string | null) => set({ cardCrons: path });


/** 打开 / 关掉（null）「复制为新卡片」面板 */
export const openCopy = (card: number | null) => set({ copyOf: card });

/** 有弹窗或浮层打开时，全局快捷键不生效。复盘台、手机上的白板抽屉也算（#684）：复盘台盖在新建弹窗上面，
 *  按 N 打开的新建弹窗看不见，焦点却进了它的标题框，之后按的 A / J / K 都打进这个看不见的框 */
export function overlayOpen() {
  const s = get();
  return !!(
    s.confirm || s.form || s.labelsOf || s.picker || s.ctx || s.palette.open || s.switcher || s.creator.open || s.image || s.textFile || s.video || s.host ||
    s.dispatchOf != null || s.copyOf != null || s.boardSettings || s.projectSettings || s.cardCrons || s.session || s.review != null || s.boardSheet
  );
}

/* ------------------------------ Toast ------------------------------ */

let toastSeq = 0;
export function toast(t: Omit<Toast, 'id' | 'duration'> & { duration?: number }) {
  const id = ++toastSeq;
  const duration = t.duration ?? (t.type === 'error' ? 5200 : 3200);
  set(s => ({ toasts: [...s.toasts, { ...t, id, duration }].slice(-4) }));
  return () => dismissToast(id);
}
export const dismissToast = (id: number) => set(s => ({ toasts: s.toasts.filter(t => t.id !== id) }));

const ERROR_TITLES: Record<string, string> = {
  FORBIDDEN_COLUMN: '不能放到这个状态',
  NOT_HOLDER: '这张卡片正被 agent 持有',
  EMPTY_TITLE: '标题不能为空',
  NOT_FOUND: '卡片不存在',
  BOARD_NOT_FOUND: '白板不存在',
  USAGE: '操作无效',
  NETWORK: '连接失败',
  BUSY: '还在保存',
  NOT_LOGGED_IN: '需要重新登录',
  ALREADY_DISPATCHED: '已经派发过了',
  NO_SUCH_HOST: '机器不存在',
  AGENT_NOT_ON_HOST: '机器上没有这种 agent',
  BOARD_NOT_ON_HOST: '机器没有这块白板的目录',
  NOT_IN_TODO: '卡片不在可领取状态',
  IN_TRASH: '卡片在回收站里',
  CARD_LOCKED: '已锁定',
};
/** 操作被拒绝的提示；extra 可以补充说明或加一个按钮（例如「恢复草稿」） */
export function toastError(err: unknown, extra: Partial<Pick<Toast, 'title' | 'text' | 'action' | 'duration'>> = {}) {
  const e = err as ApiError;
  return toast({ type: 'error', title: ERROR_TITLES[e.code] || '操作被拒绝', code: e.code, text: e.message, ...extra });
}

/* ------------------------------ 高亮 ------------------------------ */

let flashSeq = 0;
export function flash(cardId: number, color: string, label: string) {
  const key = ++flashSeq;
  set(s => ({ flashes: { ...s.flashes, [cardId]: { key, color, label } } }));
  setTimeout(() => {
    set(s => {
      if (s.flashes[cardId]?.key !== key) return {};
      const next = { ...s.flashes };
      delete next[cardId];
      return { flashes: next };
    });
  }, 2600);
}

let revealSeq = 0;
export const reveal = (id: number, pulse = true) => set({ reveal: { id, key: ++revealSeq, pulse } });
export const rejectColumn = (col: ColumnKey) => set({ reject: { col, key: ++revealSeq } });

export const setDrag = (drag: DragUI | null) => set({ drag });

/** 开始拖一张卡片。上一张已经松手、幽灵还在飞（drag.dropping）时，它挪进 landing，和新的 drag 同一次更新：
    落位的补丁要等幽灵落下才叠（lib/drag 的 hold），这期间它在数据里还在原来的块；如果预览跟着被新的 drag 顶掉，
    它会被画回原来的块一下、落位时再换块，换块的落位动画又播一遍（default/main#657） */
export const startDrag = (drag: DragUI) =>
  set(s => {
    const prev = s.drag;
    if (!prev?.dropping || prev.id === drag.id) return { drag };
    return { drag, landing: [...s.landing.filter(l => l.id !== prev.id && l.id !== drag.id), prev] };
  });

/** 这张卡片的幽灵落下了：去掉它的预览。它还是当前的 drag 时清空 drag；已经被下一次拖动顶进 landing 时只从 landing 去掉，
    不碰正在拖的那一张 */
export const endDrop = (id: number) =>
  set(s => {
    if (s.drag?.id === id) return { drag: null };
    return s.landing.some(l => l.id === id) ? { landing: s.landing.filter(l => l.id !== id) } : s;
  });
