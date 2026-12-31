/* ==========================================================================
   卡片详情（PRD §10.8）
   桌面：居中弹窗 920×640，左内容 / 右动态；手机：底部 sheet，可下拉关闭
   ========================================================================== */
import { useCallback, useEffect, useLayoutEffect, useRef, useState, type SetStateAction } from 'react';
import { create } from 'zustand';
import { cardBack, cardFwd, copyCardPrompt, LOCKED_TIP, openLink, setLock, triage } from '../lib/actions';
import { fileSize, stillUploading, useAttach } from '../lib/attach';
import { canJoin, cardDispatch, dispatchRoute } from '../lib/hosts';
import { detailPrompt } from '../lib/prompt';
import { api, ApiError } from '../lib/api';
import { cardUrl } from '../lib/route';
import { dismissScrollbars, scrollSilently } from '../lib/scrollbars';
import { deleteCards } from '../lib/trash';
import { backTo, BEAT_MISSES, BEAT_MS, boardFlow, timing } from '../lib/schema';
import type { Activity, Attachment, Card, CardDetail as Detail } from '../lib/types';
import { accel, BACK_KEY, actorName, agentColor, agentInk, ago, autosize, clock, commentPlaceholder, copyText, cx, dateTime, FWD_KEY, hhmm, isImeKey, isMac, isMobile, replay, since } from '../lib/util';
import { addLabel, canCardBack, canCardFwd, closeDetail, editCard, exec, isSettled, movePatch, omittedIn, openDetail, removeComment, removeLabel, sendComment, serverNow, useCardBusy, useCurrent, useData, useOnline, useSending } from '../store/data';
import { closeCtx, confirm, openCopy, openCtx, openDispatch, openImage, openPicker, openTextFile, openVideo, overlayOpen, toast, toastError, useUI } from '../store/ui';
import { isTextFile } from '../lib/textFile';
import { isVideoFile } from '../lib/videoFile';
import { ActorAvatar, AgentAvatar, Avatar, DescTabs, LabelChip, Markdown, Tip, useNow } from './bits';
import { RunPill } from './Card';
import { Skeleton, SkeletonText } from './Skeleton';
import { DispatchHistory, DispatchNote, JoinNotes } from './hosts/Dispatch';
import { CardNext } from './profiles/Next';
import { TaskBody } from './TaskBody';
import { Icon, type IconName } from './Icon';

const NO_IDS: number[] = [];

const ACT_ICON: Record<string, IconName> = {
  create: 'sparkle', edit: 'edit', move: 'move', reorder: 'reorder', claim: 'claim', renew: 'renew', timeout: 'timer', release: 'unlock', label: 'tag',
  beat: 'timer', lost: 'alert', dispatch: 'dispatch', merge: 'merge', copy: 'copy', lock: 'lock', unlock: 'unlock',
};

export function CardDetail() {
  const id = useData(s => s.detailId);
  const detail = useData(s => s.detail);
  const detailError = useData(s => s.detailError);
  const board = useData(s => s.board);
  const summary = id != null ? board?.cards[id] : undefined;
  // 详情（动态、附件）还在路上：标题、标签、ID、描述先用摘要显示，动态和附件放骨架
  const loading = id != null && !(detail && detail.id === id) && !detailError;
  // 详情还没取回来时先用白板上的摘要
  const live: Detail | null = detail && detail.id === id ? detail : summary ? { ...summary, activity: [] } : null;
  const last = useRef<Detail | null>(null);
  if (live) last.current = live;
  const card = live ?? last.current;
  const on = id != null && !!live;
  const drawer = useRef<HTMLElement>(null);
  const [sheetY, setSheetY] = useState<number | null>(null);

  // 卡片被删除（例如在另一个窗口）：关闭。终点状态更早的卡片本来就不在快照里（omitted），以取回的详情为准；
  // 它被删掉时由刷新取详情得到 NOT_FOUND 关闭（store/data.ts load）
  const outside = !!detail && detail.id === id && omittedIn(board, detail.column) > 0;
  useEffect(() => {
    if (id != null && board && !board.cards[id] && !loading && !outside) closeDetail();
  }, [id, board, loading, outside]);

  useEffect(() => {
    if (!on) setSheetY(null);
  }, [on]);

  // 打开详情时把白板上正显示着的滚动条撤掉：滚动条层在白板之上，会画在弹窗上面
  useLayoutEffect(() => {
    if (on) dismissScrollbars();
  }, [on]);

  // 手机：下拉关闭
  const grab = useRef<{ y0: number; t0: number; dy: number } | null>(null);
  const onPointerDown = (e: React.PointerEvent) => {
    if (!isMobile()) return;
    const t = e.target as HTMLElement;
    if (!t.closest('.drawer-grab, .d-head') || t.closest('button')) return;
    grab.current = { y0: e.clientY, t0: performance.now(), dy: 0 };
    drawer.current?.setPointerCapture(e.pointerId);
    drawer.current?.classList.add('dragging');
  };
  const onPointerMove = (e: React.PointerEvent) => {
    if (!grab.current) return;
    grab.current.dy = Math.max(0, e.clientY - grab.current.y0);
    setSheetY(grab.current.dy);
  };
  const onPointerUp = () => {
    const g = grab.current;
    if (!g) return;
    grab.current = null;
    drawer.current?.classList.remove('dragging');
    const v = g.dy / Math.max(1, performance.now() - g.t0);
    if (g.dy > 140 || v > 0.6) closeDetail();
    else setSheetY(0);
  };

  return (
    <>
      <div className={cx('scrim', on && 'on')} onClick={closeDetail} />
      <aside
        ref={drawer}
        className={cx('drawer', on && 'on')}
        role="dialog"
        aria-modal="true"
        aria-label={card ? `#${card.id} ${card.title}` : '卡片详情'}
        aria-hidden={!on}
        style={sheetY != null ? { ['--sheet-y' as string]: `${sheetY}px` } : undefined}
        onPointerDown={onPointerDown}
        onPointerMove={onPointerMove}
        onPointerUp={onPointerUp}
        onPointerCancel={onPointerUp}
      >
        <div className="drawer-grab">
          <i />
        </div>
        {card && <Body key={card.id} card={card} on={on} loading={loading} error={detailError} />}
      </aside>
    </>
  );
}

function Body({ card: c, on, loading, error }: { card: Detail; on: boolean; loading: boolean; error: string | null }) {
  const board = useData(s => s.board);
  // 「创建于」「最近更新」只到分钟：30 秒更新一次。关着时（留着上一张卡，给关闭动画用）不更新：
  // 以前每秒都重渲染一次整块详情和全部动态，手机上一直耗电（#698）。每秒走的耗时在 ClaimPart 里自己计
  const now = useNow(on ? 30_000 : null);
  const bodyRef = useRef<HTMLDivElement>(null);
  const mainRef = useRef<HTMLDivElement>(null);
  // 「未整理」里锁定的条目（default/main#805）：整张只读，人也一样，先解锁
  const frozen = !!c.lockedAt;
  const locked = !!c.holder || frozen;
  const f = boardFlow(board);
  // 人能从任意没被领取的状态派发（#498）：不在可领取状态的一步进锁定状态排队
  const route = dispatchRoute(f.list, c.column, c.holder);
  // 这张卡片有还没确认的修改时，头部显示「保存中」，对它的修改都禁用，保存完再改
  const saving = useCardBusy(c.id);
  const dispatched = useData(s => cardDispatch(s.ws, s.path, c.id));
  const list = board?.cols[c.column] ?? [];
  const i = list.indexOf(c.id);
  const skipped = omittedIn(board, c.column);

  // 打开时把焦点放到详情本身（tabIndex -1，不画焦点框），避免误触快捷键输入；不放在关闭按钮上：
  // 用链接打开、页面上还没有鼠标操作时，程序设置的焦点也会画出 :focus-visible 的框（default/main#752）。按 Tab 进入详情里的控件
  useEffect(() => {
    if (!on) return;
    const t = setTimeout(() => bodyRef.current?.focus({ preventScroll: true }), 60);
    return () => clearTimeout(t);
  }, [on]);

  // 打开时左栏回到顶部（和右栏定位到最新一样是程序化滚动，不该冒出滚动条）
  useLayoutEffect(() => {
    if (!on) return;
    scrollSilently(mainRef.current, () => {
      if (mainRef.current) mainRef.current.scrollTop = 0;
    });
  }, [on]);

  const step = (d: number) => {
    const next = i < 0 ? undefined : list[i + d];
    if (next == null) {
      bodyRef.current?.querySelector('.d-nav')?.animate([{ transform: 'none' }, { transform: `translateY(${d * 3}px)` }, { transform: 'none' }], { duration: 220 });
      return;
    }
    (document.activeElement as HTMLElement | null)?.blur?.(); // 先提交正在编辑的标题
    navDir = d;
    openLink(useData.getState().path, next);
  };

  // 详情里的快捷键：↑↓ / K J 切换，⌘← / ⌘→ 返回、前进，C 复制为提示词，L 加标签，⌘⇧C / Ctrl⇧C 复制链接
  useEffect(() => {
    if (!on) return;
    const key = (e: KeyboardEvent) => {
      const mod = e.metaKey || e.ctrlKey;
      if (mod && e.shiftKey && !e.altKey && e.key.toLowerCase() === 'c') {
        e.preventDefault();
        copyLink();
        return;
      }
      if (isImeKey(e)) return;
      const t = e.target as HTMLElement;
      const typing = !!t.closest?.('input, textarea, [contenteditable]');
      // 返回 / 前进：和浏览器一样，macOS 上是 ⌘[ ⌘]，Windows / Linux 上是 Alt+← / Alt+→（#684）。macOS 的 Option+← / → 是
      // 按词移动光标（加 Shift 是选词），不当成返回 / 前进
      const altNav = !isMac && e.altKey && !mod && !e.shiftKey && (e.key === 'ArrowLeft' || e.key === 'ArrowRight');
      const modNav = mod && !e.shiftKey && !e.altKey && (e.key === '[' || e.key === ']');
      if (altNav || modNav) {
        e.preventDefault();
        // 在输入框里不换卡（写到一半的内容会丢），只挡住浏览器自己的后退 / 前进
        if (typing) return;
        if (e.key === 'ArrowLeft' || e.key === '[') cardBack();
        else cardFwd();
        return;
      }
      if (mod || e.altKey) return;
      if (typing) return;
      // 焦点在播放器上时，方向键是它的快进、音量
      if (t.closest?.('video') && e.key.startsWith('Arrow')) return;
      // 菜单（「移动到」、右键菜单）、弹窗打开时只作用于它们：名单和全局快捷键共用 overlayOpen
      if (overlayOpen()) return;
      const k = e.key.toLowerCase();
      if (k === 'c') {
        e.preventDefault();
        copyCardPrompt(c);
      } else if (k === 'l') {
        e.preventDefault();
        bodyRef.current?.querySelector<HTMLElement>('[data-label-picker]')?.click();
      } else if (e.key === 'ArrowUp' || k === 'k') {
        e.preventDefault();
        step(-1);
      } else if (e.key === 'ArrowDown' || k === 'j') {
        e.preventDefault();
        step(1);
      }
    };
    document.addEventListener('keydown', key);
    return () => document.removeEventListener('keydown', key);
  });

  useLayoutEffect(() => {
    if (navDir && bodyRef.current)
      bodyRef.current.animate([{ transform: `translateY(${navDir * 10}px)`, opacity: 0.3 }, { transform: 'none', opacity: 1 }], {
        duration: 280,
        easing: 'cubic-bezier(.16,1,.3,1)',
      });
    navDir = 0;
  }, []);

  // 列变化时列标签闪一下
  const pill = useRef<HTMLSpanElement>(null);
  const prevCol = useRef(c.column);
  useEffect(() => {
    if (prevCol.current !== c.column) replay(pill.current, 'changed');
    prevCol.current = c.column;
  }, [c.column]);

  // 手机（底部 sheet）上顶栏只放图标：「复制链接」「复制为提示词」收进「更多」菜单
  const mobile = isMobile();
  const [more, setMore] = useState(false);
  useEffect(() => {
    if (!mobile) setMore(false);
  }, [mobile]);

  /** 复制这张卡片的完整网址（发给别人、收藏、写进别的卡片） */
  const copyLink = () => {
    const url = cardUrl(useData.getState().path, c.id);
    void copyText(url).then(ok =>
      toast(ok ? { type: 'success', title: '已复制链接', text: url, duration: 2400 } : { type: 'error', title: '复制失败', text: url, duration: 8000 }),
    );
  };

  /** 点编号复制这张卡片的引用（`<项目>/<白板>#<ID>`，例如 default/main#298）：只给提示，不加额外样式 */
  const copyRef = () => {
    const ref = `${useData.getState().path}#${c.id}`;
    void copyText(ref).then(ok =>
      toast(ok ? { type: 'success', title: `已复制 ${ref}`, duration: 1800 } : { type: 'error', title: '复制失败', text: ref, duration: 8000 }),
    );
  };

  const creator = c.createdBy;
  const canBack = canCardBack();
  const canFwd = canCardFwd();
  return (
    <div className="drawer-body" ref={bodyRef} tabIndex={-1}>
      <div className="d-head">
        <button type="button" className="d-id" title="点击复制卡片引用" onClick={copyRef}>
          #{c.id}
        </button>
        <span className="d-col" ref={pill} data-col={c.column} style={{ ['--c' as string]: f.color(c.column) }}>
          <i />
          <span>{f.name(c.column)}</span>
        </span>
        {/* 上一张 / 下一张：手机上顶栏放不下，CSS 整组藏了（display:none）。藏起来的按钮不能还能 Tab 到、被读屏读到，
            所以手机上整组 inert + aria-hidden 一起移出焦点序列（↑↓ / K J 手机上用不上，详情里靠左右滑） */}
        <span className="d-nav" inert={mobile || undefined} aria-hidden={mobile || undefined}>
          <Tip text="上一张  ↑ / K">
            <button aria-label="上一张" className="icon-btn sm" type="button" disabled={i <= 0} onClick={() => step(-1)}>
              <Icon name="chevUp" />
            </button>
          </Tip>
          {/* 快照省略了更早的卡片（可能夹在中间）时整个状态里的位置算不出来，只显示总数 */}
          <span className="d-pos mono">{i < 0 ? '' : skipped ? `共 ${list.length + skipped}` : `${i + 1} / ${list.length}`}</span>
          <Tip text="下一张  ↓ / J">
            <button aria-label="下一张" className="icon-btn sm" type="button" disabled={i < 0 || i >= list.length - 1} onClick={() => step(1)}>
              <Icon name="chevDown" />
            </button>
          </Tip>
        </span>
        <span className={cx('d-saving', saving && 'on')} role="status" aria-live="polite">
          <i aria-hidden="true" />
          {saving ? '保存中' : ''}
        </span>
        {/* 返回 / 前进只在有历史时显示，只有一个能用时只显示那一个（default/main#752）；⌘[ ⌘] 不变 */}
        {(canBack || canFwd) && (
          <span className="d-jump">
            {canBack && (
              <Tip text={`返回  ${BACK_KEY}`}>
                <button aria-label="返回" className="icon-btn sm" type="button" data-tip-align="start" onClick={cardBack}>
                  <Icon name="chevLeft" />
                </button>
              </Tip>
            )}
            {canFwd && (
              <Tip text={`前进  ${FWD_KEY}`}>
                <button aria-label="前进" className="icon-btn sm" type="button" data-tip-align="start" onClick={cardFwd}>
                  <Icon name="chevRight" />
                </button>
              </Tip>
            )}
          </span>
        )}
        <span className="spacer" />
        {mobile ? (
          // 手机上顶栏只放得下图标：这两件事收进「更多」菜单，菜单项带文字；点菜单外的地方关掉
          <span className="d-more">
            <button
              aria-label="更多"
              aria-haspopup="menu"
              aria-expanded={more}
              className="icon-btn"
              type="button"
              data-tip="更多"
              data-tip-align="end"
              onClick={() => setMore(v => !v)}
            >
              <Icon name="more" />
            </button>
            {more && (
              <>
                <span className="d-more-back" aria-hidden="true" onClick={() => setMore(false)} />
                <div className="menu d-more-menu" role="menu" aria-label="更多操作">
                  <button
                    role="menuitem"
                    type="button"
                    onClick={() => {
                      setMore(false);
                      copyLink();
                    }}
                  >
                    <Icon name="clip" />
                    复制链接
                  </button>
                  <button
                    role="menuitem"
                    type="button"
                    onClick={() => {
                      setMore(false);
                      copyCardPrompt(c);
                    }}
                  >
                    <Icon name="prompt" />
                    复制为提示词
                  </button>
                </div>
              </>
            )}
          </span>
        ) : (
          <>
            <Tip text={`复制链接  ${accel('C', true)}`}>
              <button className="btn sm ghost d-prompt d-link" type="button" data-tip-align="end" onClick={copyLink}>
                <Icon name="clip" />
                复制链接
              </button>
            </Tip>
            <Tip text={`复制 ${detailPrompt(useData.getState().path, c)}  C`}>
              <button className="btn sm ghost d-prompt" type="button" data-tip-align="end" onClick={() => copyCardPrompt(c)}>
                <Icon name="prompt" />
                复制为提示词
              </button>
            </Tip>
          </>
        )}
        <Tip text="关闭  esc">
          <button aria-label="关闭" className="icon-btn" type="button" data-act="close" data-tip-align="end" onClick={closeDetail}>
            <Icon name="close" />
          </button>
        </Tip>
      </div>      <div className="d-grid">
        <div className="d-left">
          <div className="d-main" ref={mainRef}>
            <section className="d-section" style={{ ['--i' as string]: 0 }}>
              <TitleEditor card={c} locked={locked} busy={saving} />
              <div className="d-meta">
                <span>
                  由 <b>{actorName(creator)}</b> 创建于 <b>{ago(c.createdAt, now)}</b>
                </span>
                <span>
                  最近更新 <b>{ago(c.updatedAt, now)}</b>
                </span>
              </div>
              <CardLabels card={c} saving={saving} />
              <SplitLinks card={c} />
            </section>
            <CardNext card={c.id} live={on} />
            <DispatchNote board={useData.getState().path} card={c.id} live={on} />
            <JoinNotes board={useData.getState().path} card={c.id} live={on} />
            <DispatchHistory board={useData.getState().path} card={c.id} />
            <ClaimPart card={c} on={on} busy={saving} />
            <section className="d-section" data-part="desc" style={{ ['--i' as string]: 2 }}>
              <DescEditor card={c} locked={locked} busy={saving} />
            </section>
            {!!c.attachments?.length && <Attachments list={c.attachments} />}
            {/* 描述里引用了附件：附件列表多半不空，先占位 */}
            {loading && c.body.includes('/api/files/') && <AttachmentsSkeleton />}
          </div>
          {/* 底部操作栏（不跟内容滚，描述再长也一直看得到）：左边删除（不可恢复写在二次确认框里），右边「移动到」（拖拽的快捷方式） */}
          <div className="d-actions">
            <Tip text={frozen ? LOCKED_TIP : ''}>
              <button
                className="btn sm danger d-del"
                type="button"
                aria-label="删除卡片"
                disabled={saving || frozen}
                onClick={async () => {
                  const yes = await confirm({
                    title: `删除 #${c.id}？`,
                    text: `「${c.title}」会移进回收站（「未整理 → 回收站」），随时可以恢复；永久删除前评论和附件都还在。`,
                    ok: '删除',
                  });
                  if (!yes) return;
                  closeDetail();
                  // 当帧从白板上拿掉；提示里可以「撤销」（= 从回收站恢复）
                  await deleteCards([c.id], { titles: { [c.id]: c.title } });
                }}
              >
                <Icon name="trash" />
                <span>删除卡片</span>
              </button>
            </Tip>
            {/* 复制为新卡片（PRD §10.8）：换个做法从头来，新卡不带这张的动态、领取、wip。会在原卡上记一条动态，锁定时也不行 */}
            <Tip text={frozen ? LOCKED_TIP : ''}>
              <button className="btn sm d-copy" type="button" aria-label="复制为新卡片" disabled={saving || frozen} onClick={() => openCopy(c.id)}>
                <Icon name="copy" />
                <span className="d-copy-t">复制为新卡片</span>
              </button>
            </Tip>
            {/* 「未整理」里的条目：拆解（派给 agent，不领取、不移动它，拆出的卡记回未整理） */}
            <Tip
              text={
                frozen
                  ? LOCKED_TIP
                  : dispatched
                  ? '已经派发过了：在上面取消派发或停止'
                  : c.column === 'inbox'
                    ? '派给一台机器上的 agent 拆成几张能直接做的卡（够小的整理成一张），记到未整理、挂在这条下面'
                    : !route
                      ? '正在被领取的卡片不能派发'
                      : route.from
                        ? `派给一台机器上的 agent：从「${route.from.name}」直接进「${route.into?.name}」排队，不经过可领取状态`
                        : '派给一台机器上的 agent'
              }
            >
              <button
                className="btn sm d-move"
                type="button"
                disabled={saving || frozen || !route || !!dispatched}
                onClick={() => openDispatch(c.id)}
              >
                <Icon name="dispatch" />
                {c.column === 'inbox' ? '拆解' : '派发'}
              </button>
            </Tip>
            {/* 邀请别的会话加入这张卡（default/main#803）：有人持有、已经派发过也能邀请，不改变卡片 */}
            {canJoin(f.list, c.column) && (
              <Tip text="请另一台机器或另一个角色的 agent 加入这张卡，不影响持有者">
                <button className="btn sm d-join" type="button" aria-label="邀请协作" disabled={saving} onClick={() => openDispatch(c.id, { join: true })}>
                  <Icon name="user" />
                  <span>
                    邀请<i>协作</i>
                  </span>
                </button>
              </Tip>
            )}
            <Tip text={frozen ? LOCKED_TIP : ''}>
              <button
                className="btn sm"
                type="button"
                aria-haspopup="menu"
                disabled={saving || frozen}
                onClick={e => {
                  const open = useUI.getState().ctx;
                  if (open?.kind === 'move' && open.id === String(c.id)) return closeCtx();
                  openCtx({ kind: 'move', id: String(c.id), x: 0, y: 0, anchor: e.currentTarget.getBoundingClientRect() });
                }}
              >
                <Icon name="move" />
                移动到
              </button>
            </Tip>
          </div>
        </div>
        <ActivityPart card={c} on={on} loading={loading} error={error} />
      </div>
    </div>
  );
}
let navDir = 0;

/** 自适应高度的输入框：宽度变了（拖动左右分栏、窗口缩放）也重新算高度，免得多出来的行被截掉。
    on：输入框不是一直在的（例如描述只在编辑时才有）时，传一个随之变化的值 */
function useRefit(ref: React.RefObject<HTMLTextAreaElement | null>, on?: unknown) {
  useEffect(() => {
    const el = ref.current;
    if (!el || typeof ResizeObserver === 'undefined') return;
    let w = el.clientWidth;
    const ro = new ResizeObserver(() => {
      if (el.clientWidth === w) return;
      w = el.clientWidth;
      autosize(el);
    });
    ro.observe(el);
    return () => ro.disconnect();
  }, [ref, on]);
}

/** 没保存的标题、描述：「白板路径#卡片」→ 草稿。编辑到一半卡片被 agent 领取（锁住）时存下、再次编辑时先恢复；
    换卡（详情整块卸载重建）时编辑中的描述也存在这里，回来时直接带着进编辑（#682）。key 在编辑器挂载时取定 */
const drafts = new Map<string, { title?: string; body?: string }>();
const draftKey = (id: number) => `${useData.getState().path}#${id}`;
function takeDraft(k: string, field: 'title' | 'body'): string | undefined {
  const d = drafts.get(k);
  const v = d?.[field];
  if (d && v != null) {
    delete d[field];
    if (d.title == null && d.body == null) drafts.delete(k);
  }
  return v;
}
function putDraft(k: string, field: 'title' | 'body', text: string) {
  drafts.set(k, { ...drafts.get(k), [field]: text });
}
/** 评论框里没发出去的内容：「白板路径#卡片」→ 文字。换卡再回来、发送失败时（不管评论框还在不在）都在这里（#682） */
const useCommentDrafts = create<Record<string, string>>(() => ({}));
function setCommentDraft(k: string, v: SetStateAction<string>) {
  useCommentDrafts.setState(s => {
    const next = typeof v === 'function' ? v(s[k] ?? '') : v;
    const out = { ...s };
    if (next) out[k] = next;
    else delete out[k];
    return out;
  }, true);
}
/** 存草稿并提示（人输入的内容不能丢）：提示里可以复制 */
function keepDraft(c: Card, field: 'title' | 'body', text: string) {
  putDraft(draftKey(c.id), field, text);
  toast({
    type: 'info',
    title: c.lockedAt ? `#${c.id} 已锁定` : `#${c.id} 被 ${c.holder ?? 'agent'} 领取了`,
    text: `没保存的${field === 'title' ? '标题' : '描述'}存成了草稿：${c.lockedAt ? '解锁' : '释放'}后再编辑会恢复`,
    duration: 12000,
    action: {
      label: '复制',
      fn: () => void copyText(text).then(ok => toast({ type: ok ? 'success' : 'error', title: ok ? '已复制草稿' : '复制失败' })),
    },
  });
}

/** 卡片的标签：可以去掉，「添加标签」打开项目的标签选择器。卡片详情和「未整理」页的展开行共用。
    saving：这张卡片在保存中，× 和「添加标签」先不能点 */
export function CardLabels({ card: c, saving }: { card: Card; saving: boolean }) {
  const cur = useCurrent();
  const labels = cur?.project.labels ?? [];
  const locked = !!c.lockedAt;
  // 正在加上的标签（pending 态）
  const pendingIds = useData(s => s.pending[`${s.path}#${c.id}`]) ?? NO_IDS;
  const onLabels = (anchor: HTMLElement) =>
    cur &&
    openPicker({
      rect: anchor.getBoundingClientRect(),
      project: cur.project.key,
      selected: c.labels,
      onToggle: async (id, add) => {
        try {
          await (add ? addLabel(c.id, id) : removeLabel(c.id, id));
        } catch (e) {
          toastError(e);
        }
      },
    });
  return (
    <div className="d-labels">
      {/* 按项目里标签的顺序排，与侧栏、卡片上一致 */}
      {labels
        .filter(l => c.labels.includes(l.id))
        .map(l => (
          <LabelChip
            key={l.id}
            label={l}
            pending={pendingIds.includes(l.id)}
            removeDisabled={saving || locked}
            onRemove={async () => {
              try {
                await removeLabel(c.id, l.id);
              } catch (e) {
                toastError(e);
              }
            }}
          />
        ))}
      <Tip text={locked ? LOCKED_TIP : ''}>
        <button type="button" className="lb-add" aria-label="添加标签" data-label-picker disabled={saving || locked} onClick={e => onLabels(e.currentTarget)}>
          <Icon name="tag" />
          {c.labels.length ? '' : '添加标签'}
        </button>
      </Tip>
    </div>
  );
}

/** 标题：失焦或回车时保存（当帧生效，被拒绝时改回来并提示）。卡片详情和「未整理」页的展开行共用。
    busy：这张卡片在保存中，先不能改（只读），保存完再改 */
export function TitleEditor({ card: c, locked, busy }: { card: Card; locked: boolean; busy: boolean }) {
  const ref = useRef<HTMLTextAreaElement>(null);
  useRefit(ref);
  const [v, setV] = useState(c.title);
  const editing = useRef(false);
  useEffect(() => {
    if (!editing.current) setV(c.title);
  }, [c.title]);
  // 改到一半被领取：改过的存成草稿，输入框回到已保存的标题
  const latest = useRef(v);
  latest.current = v;
  useEffect(() => {
    if (!locked || !editing.current) return;
    editing.current = false;
    const t = latest.current.trim();
    if (t && t !== c.title) keepDraft(c, 'title', latest.current);
    setV(c.title);
    ref.current?.blur();
  }, [locked]); // eslint-disable-line react-hooks/exhaustive-deps
  useLayoutEffect(() => autosize(ref.current), [v]);
  useEffect(() => {
    const t = requestAnimationFrame(() => autosize(ref.current));
    return () => cancelAnimationFrame(t);
  }, []);
  const commit = async () => {
    editing.current = false;
    const t = v.trim();
    if (locked || t === c.title) return;
    if (!t) {
      // 空标题服务端会拒绝：不发请求，直接改回去
      replay(ref.current, 'invalid');
      setV(c.title);
      return;
    }
    try {
      // 当帧生效（白板上的卡片一起变），被拒绝时改回来并提示。
      // 输入框不在这里改回：补丁撤掉后 c.title 变回去，上面的 effect 会跟着改；之后又改过一次时它停在那一次的值
      await exec({ op: 'edit', id: c.id, title: t }, editCard(c.id, { title: t }));
    } catch (e) {
      toastError(e);
      replay(ref.current, 'invalid');
    }
  };
  return (
    <textarea
      ref={ref}
      className="d-title"
      rows={1}
      maxLength={200}
      spellCheck={false}
      readOnly={locked || busy}
      value={v}
      aria-label="标题"
      data-tip={c.lockedAt ? LOCKED_TIP : undefined}
      onFocus={() => {
        if (locked || busy) return;
        editing.current = true;
        const d = takeDraft(draftKey(c.id), 'title');
        if (d != null) setV(d);
      }}
      onChange={e => setV(e.target.value)}
      onBlur={commit}
      onKeyDown={e => {
        // 输入法回车上屏、Esc 取消组字：不提交、不还原（#684）
        if (isImeKey(e)) return;
        if (e.key === 'Enter') {
          e.preventDefault();
          ref.current?.blur();
        }
        if (e.key === 'Escape') {
          e.stopPropagation();
          setV(c.title);
          editing.current = false;
          requestAnimationFrame(() => ref.current?.blur());
        }
      }}
    />
  );
}

/** 卡片的全部附件：图片缩略图点开放大，视频点开播放，文本类文件点开查看（default/main#287），其余文件点击下载 */
function Attachments({ list }: { list: Attachment[] }) {
  // 图片附件可以在放大查看时左右切换
  const images = list.filter(a => a.image).map(a => ({ src: a.url, alt: a.name }));
  /** 在界面里打开的（视频、文本）；其余是空的，点了下载 */
  const opener = (a: Attachment) =>
    isVideoFile(a.name, a.mime) ? { label: `播放 ${a.name}`, icon: 'play' as const, open: () => openVideo(a.url, a.name) }
    : isTextFile(a.name, a.mime) ? { label: `查看 ${a.name}`, icon: 'file' as const, open: () => openTextFile(a.url, a.name) }
    : null;
  return (
    <section className="d-section" data-part="files" style={{ ['--i' as string]: 3 }}>
      <div className="d-label">
        附件 <span className="count">{list.length}</span>
      </div>
      <ul className="att-list">
        {list.map(a => {
          const own = a.image ? null : opener(a);
          return (
            <li key={a.id}>
              {a.image ? (
                <button className="att-thumb" type="button" aria-label={`查看 ${a.name}`} onClick={() => openImage(a.url, a.name, images)}>
                  <img src={a.url} alt="" loading="lazy" />
                </button>
              ) : own ? (
                <button className="att-thumb file" type="button" aria-label={own.label} onClick={own.open}>
                  <Icon name={own.icon} />
                </button>
              ) : (
                <span className="att-thumb file">
                  <Icon name="file" />
                </span>
              )}
              <a
                className="att-name"
                href={a.url}
                download={a.name}
                title={own?.label ?? `下载 ${a.name}`}
                onClick={e => {
                  // 视频、文本类文件在界面里打开；带修饰键时照旧下载
                  if (!own || e.button !== 0 || e.metaKey || e.ctrlKey || e.shiftKey || e.altKey) return;
                  e.preventDefault();
                  own.open();
                }}
              >
                {a.name}
              </a>
              <span className="att-meta">
                {fileSize(a.size)} · {actorName(a.createdBy)}
              </span>
            </li>
          );
        })}
      </ul>
    </section>
  );
}

/** 描述：预览 / 编辑，编辑时可以粘贴截图、拖入文件。卡片详情和「未整理」页的展开行共用 */
export function DescEditor({ card: c, locked, busy }: { card: Card; locked: boolean; busy: boolean }) {
  // 换卡前没保存的描述（卸载时存的草稿）：能编辑时直接带着进编辑；被领取、保存中时先留着，再点编辑时恢复
  const [start] = useState(() => {
    const key = draftKey(c.id);
    const d = locked || busy ? undefined : drafts.get(key)?.body;
    return { key, draft: d != null && d.trim() !== c.body.trim() ? d : undefined, take: !locked && !busy };
  });
  const [mode, setMode] = useState<'view' | 'edit'>(start.draft != null ? 'edit' : 'view');
  const [v, setV] = useState(start.draft ?? c.body);
  const ta = useRef<HTMLTextAreaElement>(null);
  const path = useData(s => s.path);
  const repo = useData(s => s.board?.repo);
  const attach = useAttach({ board: path, card: c.id, setValue: setV, textarea: ta });
  useRefit(ta, mode);
  useLayoutEffect(() => {
    if (start.draft != null) autosize(ta.current);
  }, [start]);
  // 卸载（换卡、收起展开行）时还在编辑、改过了：存成草稿，回来时还在。挂载时取走草稿（内容已经在输入框里）
  const live = useRef({ mode, v, body: c.body });
  live.current = { mode, v, body: c.body };
  const alive = useRef(true);
  useEffect(() => {
    alive.current = true;
    if (start.take) takeDraft(start.key, 'body');
    return () => {
      alive.current = false;
      const x = live.current;
      if (x.mode === 'edit' && x.v.trim() !== x.body.trim()) putDraft(start.key, 'body', x.v);
    };
  }, [start]);
  useEffect(() => {
    if (!locked || mode !== 'edit') return;
    // 编辑到一半被领取：改过的存成草稿（释放后再编辑时恢复），不丢
    if (v.trim() !== c.body.trim()) keepDraft(c, 'body', v);
    setMode('view');
  }, [locked, mode]); // eslint-disable-line react-hooks/exhaustive-deps
  const edit = () => {
    if (locked || busy) return;
    setV(takeDraft(start.key, 'body') ?? c.body);
    setMode('edit');
    requestAnimationFrame(() => {
      const t = ta.current;
      if (!t) return;
      autosize(t);
      t.focus();
      t.setSelectionRange(t.value.length, t.value.length);
    });
  };
  const save = async () => {
    if (stillUploading(attach.busy)) return;
    const body = v.trim();
    // 当帧切回预览、显示新描述；被拒绝时改回来并回到编辑，草稿还在
    setMode('view');
    if (body === c.body) return;
    try {
      await exec({ op: 'edit', id: c.id, body }, editCard(c.id, { body }));
    } catch (e) {
      toastError(e);
      // 已经换走了：存成草稿，回来时带着进编辑
      if (!alive.current) putDraft(start.key, 'body', v);
      else setMode(m => (m === 'view' ? 'edit' : m));
    }
  };
  return (
    <>
      <div className="d-label">
        描述
        {!locked && (
          <DescTabs
            mode={mode}
            setMode={m => (m === 'edit' ? edit() : setMode('view'))}
            modes={[
              ['view', '预览'],
              ['edit', '编辑'],
            ]}
          />
        )}
      </div>
      <div>
        {mode === 'edit' ? (
          <div className={cx('desc-edit', attach.over && 'drop-on')}>
            <textarea
              ref={ta}
              {...attach.handlers}
              className="textarea"
              spellCheck={false}
              placeholder="支持 Markdown：验收标准、相关链接…"
              value={v}
              onChange={e => {
                setV(e.target.value);
                autosize(e.target);
              }}
              onKeyDown={e => {
                // Esc 取消拼错的拼音时不能把整段没保存的描述丢掉（#684）
                if (isImeKey(e)) return;
                if (e.key === 'Enter' && (e.metaKey || e.ctrlKey)) {
                  e.preventDefault();
                  save();
                }
                if (e.key === 'Escape') {
                  e.stopPropagation();
                  setMode('view');
                }
              }}
            />
            <div className="row">
              <span className="hint">Markdown · 可粘贴截图 · {accel('↵')} 保存 · esc 取消</span>
              <button className="btn sm ghost" type="button" title={`附件${attach.limit}`} onClick={attach.pick}>
                <Icon name="clip" />
                {attach.busy ? '上传中…' : '附件'}
              </button>
              {attach.fileInput}
              <button className="btn sm ghost" type="button" onClick={() => setMode('view')}>
                取消
              </button>
              <button className="btn sm primary" type="button" onClick={save}>
                保存
              </button>
            </div>
          </div>
        ) : c.body ? (
          // 不响应双击：人常在这里选中文字阅读，双击进入编辑容易误触（进入编辑只用「编辑」按钮）
          <div className={cx('desc-view', locked && 'locked')}>
            <TaskBody card={c} repo={repo} locked={locked || busy} />
          </div>
        ) : (
          <div className={cx('desc-view empty', locked && 'locked')} onClick={edit}>
            <Icon name="edit" />
            {locked ? '没有描述' : '添加描述…（支持 Markdown）'}
          </div>
        )}
      </div>
    </>
  );
}

/** 拆自 #5 / 拆出 #6 #7、复制自 #8 / 复制为 #9：拆出、复制为的按编号，白板上的（实时）和详情里服务端给的（含快照省略的）合在一起 */
function SplitLinks({ card: c }: { card: Detail }) {
  const kids = useData(s => s.board?.cards);
  const into = [...new Set([...(c.splitInto ?? []), ...Object.values(kids ?? {}).filter(x => x.splitFrom === c.id).map(x => x.id)])].sort((a, b) => a - b);
  // 复制自 / 复制为（PRD §10.8）：同一行，规则同拆自 / 拆出
  const copies = [...new Set([...(c.copiedInto ?? []), ...Object.values(kids ?? {}).filter(x => x.copiedFrom === c.id).map(x => x.id)])].sort(
    (a, b) => a - b,
  );
  if (c.splitFrom == null && !into.length && c.copiedFrom == null && !copies.length) return null;
  return (
    <div className="d-splits">
      {c.splitFrom != null && (
        <span>
          拆自 <SplitRef id={c.splitFrom} />
        </span>
      )}
      {into.length > 0 && (
        <span>
          拆出
          {into.map(id => (
            <SplitRef key={id} id={id} />
          ))}
        </span>
      )}
      {c.copiedFrom != null && (
        <span>
          复制自 <SplitRef id={c.copiedFrom} />
        </span>
      )}
      {copies.length > 0 && (
        <span>
          复制为
          {copies.map(id => (
            <SplitRef key={id} id={id} />
          ))}
        </span>
      )}
    </div>
  );
}

function SplitRef({ id }: { id: number }) {
  const title = useData(s => s.board?.cards[id]?.title);
  return (
    <Tip text={title ?? ''}>
      <button type="button" className="d-ref" onClick={() => void openSplitRef(id)}>
        #{id}
      </button>
    </Tip>
  );
}

/** 打开「拆自」「拆出」的那张：在白板上就直接换过去；不在（终点状态里省略的、回收站里的、永久删除的）先问服务端，
 *  删掉了的提示「在回收站里」或「不存在」，不报错 */
async function openSplitRef(id: number) {
  const { path, board } = useData.getState();
  if (board?.cards[id]) return openLink(path, id);
  try {
    await api.card(path, id);
    openLink(path, id);
  } catch (e) {
    if (!(e instanceof ApiError) || e.code !== 'NOT_FOUND') {
      toastError(e);
      return;
    }
    const trash = await api.trash(path).catch(() => []);
    if (trash.some(t => t.id === id)) toast({ type: 'info', title: `#${id} 在回收站里`, text: '在「未整理 → 回收站」里可以恢复它' });
    else toast({ type: 'info', title: `#${id} 不存在`, text: '已经永久删除了' });
  }
}

function ClaimPart({ card: c, on, busy }: { card: Card; on: boolean; busy: boolean }) {
  const start = boardFlow(useData(s => s.board)).home?.name ?? '待办';
  const online = useOnline();
  // 有人在做：这一次的耗时每秒走；没人在做时只有「结束于 N 分钟前」，30 秒更新一次；详情关着时不更新
  const now = useNow(on ? (c.holder ? 1000 : 30_000) : null);
  const splitting = useData(s => !!cardDispatch(s.ws, s.path, c.id));
  if (c.column === 'inbox') {
    const locked = !!c.lockedAt;
    return (
      <section className="d-section" data-part="claim" style={{ ['--i' as string]: 1 }}>
        <div className="inbox-note">
          <div className="in-ic">
            <Icon name={locked ? 'lock' : 'inbox'} />
          </div>
          <div>
            <b>{locked ? '已锁定' : '未整理的条目'}</b>
            <span>{locked ? '留在「未整理」里，解锁后才能修改和移动。' : `还没放上白板，agent 不会领取。补充好标题和描述后整理到「${start}」。`}</span>
          </div>
          <div className="in-acts">
            {!locked && (
              <button
                className="btn sm primary"
                type="button"
                disabled={busy}
                onClick={async () => {
                  const result = await triage(useData.getState().path, c.id);
                  if (result.failed[0]) {
                    toastError(result.failed[0].error);
                    return;
                  }
                  if (result.ok.length) toast({ type: 'success', title: `#${c.id} 已整理到「${start}」`, text: `放在「${start}」最下面，可以拖动调整优先级。`, duration: 2400 });
                }}
              >
                整理到{start}
                <Icon name="move" />
              </button>
            )}
            {/* 收起的、拆解过的不在列表里，不能锁 */}
            {(locked || (!c.laterAt && !c.splitAt)) && (
              <Tip text={locked ? '' : splitting ? '还在拆：先停止' : '留在列表里，解锁前不能修改和移动'}>
                <button className="btn sm" type="button" disabled={busy || (splitting && !locked)} onClick={() => void setLock(c.id, !locked)}>
                  <Icon name={locked ? 'unlock' : 'lock'} />
                  {locked ? '解锁' : '锁定'}
                </button>
              </Tip>
            )}
          </div>
        </div>
      </section>
    );
  }
  const t = timing(c, now, online);
  if (!c.holder) {
    // 做过、现在没人在做：耗时收成一行；没做过的不显示
    if (!t.runs) return null;
    return (
      <section className="d-section" data-part="claim" style={{ ['--i' as string]: 1 }}>
        <RunStats t={t} idle finishedAt={c.finishedAt} now={now} />
      </section>
    );
  }
  return (
    <section className="d-section" data-part="claim" style={{ ['--i' as string]: 1 }}>
      <div className="lock-note" style={{ marginBottom: 10 }}>
        <Icon name="lock" />
        <div>
          「进行中」的卡片只有持有者 <b className="mono">{c.holder}</b> 能编辑和移动。你仍可以评论、加或去标签，或强制释放让它回到待办。
        </div>
      </div>
      <div className={cx('claim-card', t.beat === 'late' && 'late')} style={{ ['--ac' as string]: agentColor(c.holder) }}>
        <AgentAvatar name={c.holder} agentId={c.holderAgent} className="lg" enter />
        <div className="claim-who">
          <b>{c.holder}</b>
          <span>
            领取于 {hhmm(c.claimedAt || c.updatedAt)}
            {c.runStartedAt != null && <> · 第一次心跳 {hhmm(c.runStartedAt)}</>}
          </span>
        </div>
        <div className="claim-big">
          <span>{t.runs > 0 ? `第 ${t.runs} 次` : '本次'}</span>
          <RunPill card={c} now={now} big />
        </div>
        <RunStats t={t} />
        <div className="release">
          <span>
            持有者的后台心跳每 {BEAT_MS / 1000} 秒一次；连续 {BEAT_MISSES} 次没收到，名字离线、判定异常退出，卡片回到领取它时所在的状态
          </span>
          <button
            className="btn sm danger"
            type="button"
            disabled={busy}
            onClick={async () => {
              const holder = c.holder;
              const back = backTo(boardFlow(useData.getState().board), c.claimedFrom);
              // 危险操作：先二次确认，防止误触
              const yes = await confirm({
                title: `强制释放 #${c.id}？`,
                text: `${holder} 的领取会被清空，卡片回到「${back}」最上面。`,
                ok: '强制释放',
                icon: 'unlock',
              });
              if (!yes) return;
              // 当帧回到领取它时所在的状态最上面（服务端的规则），被拒绝时回来并提示
              const to = c.claimedFrom ?? boardFlow(useData.getState().board).home?.key ?? c.column;
              try {
                await exec({ op: 'release', id: c.id }, movePatch(c.id, to, 0, undefined, { holder: null, claimedAt: null, runStartedAt: null }));
                toast({ type: 'success', title: `已强制释放 #${c.id}`, text: `${holder} 的领取已清空，卡片回到「${back}」最上面` });
              } catch (e) {
                toastError(e);
              }
            }}
          >
            <Icon name="unlock" />
            强制释放
          </button>
        </div>
      </div>
    </section>
  );
}

/** 耗时一行：累计 · 领取次数 · 心跳次数 · 异常退出（idle：没人在做时单独显示，前面带计时图标） */
function RunStats({ t, idle, finishedAt, now }: { t: ReturnType<typeof timing>; idle?: boolean; finishedAt?: number | null; now?: number }) {
  return (
    <div className={cx('run-stats', idle && 'idle')}>
      {idle && <Icon name="timer" />}
      <span>
        累计 <b>{clock(t.total)}</b>
      </span>
      <span>
        领取 <b>{t.runs}</b> 次
      </span>
      <span title="各次领取收到的心跳之和（含 final）">
        心跳 <b>{t.beats}</b> 次
      </span>
      <span>
        异常退出 <b className={cx(t.lost > 0 && 'bad')}>{t.lost}</b>
      </span>
      {finishedAt && now != null && (
        <span title={`结束于 ${dateTime(finishedAt)}`}>
          结束于 <b>{since(finishedAt, now)}</b>
        </span>
      )}
    </div>
  );
}

/** 动态骨架：系统事件行和一条评论气泡交替，条数按评论数估计 */
function ActivitySkeleton({ comments }: { comments: number }) {
  const rows = Math.min(6, 2 + comments);
  return (
    <div className="timeline sk-timeline" aria-busy="true" aria-label="正在加载动态">
      {Array.from({ length: rows }, (_, i) => {
        const bubble = comments > 0 && i % 2 === 1;
        return (
          <div key={i} className="tl-item sk-tl" aria-hidden="true">
            <Skeleton w={24} h={24} r={12} />
            {bubble ? (
              <div className="sk-bubble">
                <Skeleton w={88} h={10} />
                <SkeletonText lines={3} h={9} gap={7} last="48%" />
              </div>
            ) : (
              <div className="sk-line">
                <Skeleton w={['72%', '58%', '64%'][i % 3]} h={10} />
              </div>
            )}
          </div>
        );
      })}
    </div>
  );
}

function AttachmentsSkeleton() {
  return (
    <section className="d-section sk-attach" aria-busy="true" aria-label="正在加载附件">
      <Skeleton w={36} h={11} />
      <div className="sk-attach-row">
        <Skeleton w={96} h={72} r={10} />
        <Skeleton w={96} h={72} r={10} />
      </div>
    </section>
  );
}

function ActivityPart({ card: c, on, loading, error }: { card: Detail; on: boolean; loading: boolean; error: string | null }) {
  // 动态的时间只到分钟（「刚刚」「3 分钟前」）：30 秒更新一次，详情关着时不更新
  const now = useNow(on ? 30_000 : null);
  const scroller = useRef<HTMLDivElement>(null);
  const shown = useRef<number | null>(null);
  // 评论框的内容放在模块级草稿里（key 挂载时取定）：换卡再回来还在，发送失败时不管这里卸载没有都存回去
  const [ck] = useState(() => draftKey(c.id));
  const text = useCommentDrafts(s => s[ck] ?? '');
  const setText = useCallback((v: SetStateAction<string>) => setCommentDraft(ck, v), [ck]);
  const ta = useRef<HTMLTextAreaElement>(null);
  const send = useRef<HTMLButtonElement>(null);
  const n = c.activity.length;
  const sending = useSending(c.id);
  const locked = !!c.lockedAt;
  const path = useData(s => s.path);
  const repo = useData(s => s.board?.repo);
  // 输入超过一行后换成「上面输入、下面工具栏」的排法；清空前不换回去，免得宽度变化让它来回跳
  const [multi, setMulti] = useState(false);
  const fit = (el: HTMLTextAreaElement | null) => {
    autosize(el);
    if (!el) return;
    if (!el.value) setMulti(false);
    else if (!multi && el.scrollHeight > ONE_LINE) setMulti(true);
  };
  const attach = useAttach({ board: path, card: c.id, setValue: setText, textarea: ta });
  useRefit(ta);
  const firstNew = shown.current;
  // 这次打开时是不是从骨架开始的
  const wasLoading = useRef(loading);
  if (loading) wasLoading.current = true;

  // 默认显示到最新一条；新动态到来时如果停在底部就跟随
  useLayoutEffect(() => {
    const sc = scroller.current;
    if (!sc || !n) return;
    if (shown.current == null) scrollSilently(sc, () => (sc.scrollTop = sc.scrollHeight));
    else if (n > shown.current && sc.scrollHeight - sc.scrollTop - sc.clientHeight < 160) sc.scrollTo({ top: sc.scrollHeight, behavior: 'smooth' });
    shown.current = n;
  }, [n]);

  // 乐观发送：输入框当帧清空，动态底部先出现「发送中」的气泡；失败时气泡移除、原文回到输入框
  // 高度、单行/多行跟着内容走（打字、粘贴、附件插入的占位文字都会改 text）
  useLayoutEffect(() => fit(ta.current), [text, multi]);

  const submit = () => {
    if (stillUploading(attach.busy)) return;
    const t = text.trim();
    if (locked) return;
    if (!t) {
      ta.current?.focus();
      return;
    }
    setText('');
    send.current?.animate(
      [{ transform: 'rotate(-12deg)' }, { transform: 'translate(18px,-18px) rotate(-12deg)', opacity: 0 }, { transform: 'translate(-10px, 10px)', opacity: 0 }, { transform: 'none', opacity: 1 }],
      { duration: 520, easing: 'cubic-bezier(.16,1,.3,1)' },
    );
    requestAnimationFrame(() => scroller.current?.scrollTo({ top: scroller.current.scrollHeight, behavior: 'smooth' }));
    sendComment(c.id, t).catch(e => {
      // 期间又写了新内容：原文放在前面，两段都留着。已经换走了也写回这张卡的草稿，回来时在评论框里
      setText(cur => (cur.trim() ? `${t}\n\n${cur}` : t));
      toastError(e);
    });
  };

  return (
    <div className="d-side" data-part="activity">
      <SideSplitter />
      <div className="d-label d-side-head">
        动态 {loading ? <Skeleton className="count" w={14} h={10} /> : <span className="count">{n}</span>}
        <span className="act">只能追加</span>
      </div>
      <div className="d-activity" ref={scroller}>
        {loading ? (
          <ActivitySkeleton comments={c.comments} />
        ) : error && !n ? (
          <div className="d-activity-empty" role="alert">
            <b>动态没有加载出来</b>
            <span>{error}</span>
            <button className="btn sm" type="button" onClick={() => openDetail(c.id)}>
              重试
            </button>
          </div>
        ) : !n && !sending.length ? (
          <div className="d-activity-empty">还没有动态</div>
        ) : (
          // 从骨架换成内容时淡入（已缓存的直接显示，不播放）
          <div className={cx('timeline', wasLoading.current && 'sk-swap')}>
            {c.activity.map((a, idx) => (
              <ActivityItem key={a.id} a={a} card={c.id} locked={locked} now={now} fresh={firstNew != null && idx >= firstNew} />
            ))}
            {sending.map(s => (
              <div key={`sending-${s.key}`} className="tl-item mine new sending" aria-busy="true">
                <div>
                  <Avatar actor={ME} />
                </div>
                <div className="tl-bubble">
                  <div className="who">
                    <b>{actorName(ME)}</b>
                    <span className="tl-time sending-tag">
                      <i aria-hidden="true" />
                      发送中
                    </span>
                  </div>
                  <Markdown src={s.text} repo={repo} />
                </div>
              </div>
            ))}
          </div>
        )}
      </div>
      <div className="d-comment">
        <div className={cx('comment-box', multi && 'multi', text.trim() && !locked && 'has-text', attach.over && 'drop-on', locked && 'locked')}>
          <button className="comment-attach" type="button" aria-label="添加附件" title={locked ? LOCKED_TIP : `附件：也可以直接粘贴截图${attach.limit}`} disabled={locked} onClick={attach.pick}>
            <Icon name="clip" />
          </button>
          {attach.fileInput}
          <textarea
            ref={ta}
            {...(locked ? {} : attach.handlers)}
            readOnly={locked}
            data-tip={locked ? LOCKED_TIP : undefined}
            rows={1}
            // 评论里常有代码：关掉拼写检查，macOS 也就不会把 ' " 自动换成弯引号
            spellCheck={false}
            autoCorrect="off"
            autoCapitalize="off"
            placeholder={locked ? LOCKED_TIP : commentPlaceholder()}
            aria-label="评论"
            value={text}
            onChange={e => setText(e.target.value)}
            onKeyDown={e => {
              if (isImeKey(e)) return;
              if (e.key === 'Enter' && (e.metaKey || e.ctrlKey)) {
                e.preventDefault();
                submit();
              }
              if (e.key === 'Escape') {
                e.stopPropagation();
                ta.current?.blur();
              }
            }}
          />
          <button className="comment-send" type="button" aria-label="发送评论" ref={send} disabled={locked} title={locked ? LOCKED_TIP : undefined} onClick={submit}>
            <Icon name="send" />
          </button>
        </div>
      </div>
    </div>
  );
}

/* ------------------------------ 左右栏分隔条 ------------------------------ */

const SIDE_KEY = 'board.detail.side';
const SIDE_MIN = 260;
const SIDE_MAX = 680;
/** 左栏至少留这么宽；和 overlays.css 里 .d-grid 的 clamp 一致 */
const MAIN_MIN = 320;

const savedSide = () => {
  try {
    const v = Number(localStorage.getItem(SIDE_KEY));
    return Number.isFinite(v) && v > 0 ? v : null;
  } catch {
    return null;
  }
};
const saveSide = (v: number | null) => {
  try {
    if (v == null) localStorage.removeItem(SIDE_KEY);
    else localStorage.setItem(SIDE_KEY, String(Math.round(v)));
  } catch {
    /* 忽略 */
  }
};

/** 动态栏左边的分隔条：拖动改右栏宽度（写到 .d-grid 的 --modal-side，记在本机），双击恢复默认。
    宽度范围由 CSS 的 clamp 兜底：窗口变窄时左栏仍至少留 MAIN_MIN */
function SideSplitter() {
  const ref = useRef<HTMLDivElement>(null);
  const grid = () => ref.current?.closest<HTMLElement>('.d-grid') ?? null;
  const drag = useRef<{ x0: number; w0: number; max: number; w: number } | null>(null);

  useLayoutEffect(() => {
    const v = savedSide();
    if (v != null) grid()?.style.setProperty('--modal-side', `${v}px`);
  }, []);

  const end = (e: React.PointerEvent) => {
    const d = drag.current;
    if (!d) return;
    drag.current = null;
    document.body.classList.remove('is-resizing');
    ref.current?.classList.remove('active');
    try {
      ref.current?.releasePointerCapture(e.pointerId);
    } catch {
      /* 已经释放了 */
    }
    saveSide(d.w);
  };

  return (
    <div
      ref={ref}
      className="d-split"
      role="separator"
      aria-orientation="vertical"
      aria-label="拖动调整动态栏宽度，双击恢复默认"
      title="拖动调整宽度，双击恢复默认"
      onPointerDown={e => {
        if (e.button !== 0) return;
        const g = grid();
        const side = ref.current?.parentElement;
        if (!g || !side) return;
        e.preventDefault();
        e.stopPropagation();
        const w0 = side.getBoundingClientRect().width;
        drag.current = { x0: e.clientX, w0, w: w0, max: Math.max(SIDE_MIN, Math.min(SIDE_MAX, g.clientWidth - MAIN_MIN)) };
        ref.current?.setPointerCapture(e.pointerId);
        ref.current?.classList.add('active');
        document.body.classList.add('is-resizing');
      }}
      onPointerMove={e => {
        const d = drag.current;
        if (!d) return;
        d.w = Math.round(Math.min(d.max, Math.max(SIDE_MIN, d.w0 - (e.clientX - d.x0))));
        grid()?.style.setProperty('--modal-side', `${d.w}px`);
      }}
      onPointerUp={end}
      onPointerCancel={end}
      onDoubleClick={() => {
        grid()?.style.removeProperty('--modal-side');
        saveSide(null);
      }}
    />
  );
}

/** 原地编辑自己发的评论：预填原 Markdown（上次没保存成功时是那次的草稿），⌘↵ 保存、Esc 取消；空内容不能保存。
    保存是乐观的：编辑框当即关闭、气泡显示新内容（「保存中」）；被拒绝时改回来，并带着草稿重新打开编辑框 */
function CommentEditor({ a, card, initial, onDone, onFail }: { a: Activity; card: number; initial: string; onDone: () => void; onFail: (draft: string) => void }) {
  const [draft, setDraft] = useState(initial);
  const ta = useRef<HTMLTextAreaElement>(null);
  const empty = !draft.trim();
  useLayoutEffect(() => autosize(ta.current), [draft]);
  useRefit(ta);
  useEffect(() => {
    const el = ta.current;
    if (!el) return;
    el.focus({ preventScroll: true });
    el.setSelectionRange(el.value.length, el.value.length);
  }, []);
  const save = () => {
    if (empty) {
      toast({ type: 'error', title: '评论内容不能为空', text: '不想要这条评论的话，按 Esc 取消修改' });
      ta.current?.focus();
      return;
    }
    if (draft.trim() === a.text.trim()) return onDone();
    const text = draft;
    onDone();
    exec({ op: 'edit_comment', id: card, activity: a.id, text }, editComment(card, a.id, text.trim())).catch(e => {
      toastError(e);
      onFail(text);
    });
  };
  return (
    <div className={cx('tl-editor', empty && 'empty')}>
      <textarea
        ref={ta}
        value={draft}
        rows={1}
        spellCheck={false}
        autoCorrect="off"
        autoCapitalize="off"
        aria-label="修改评论"
        onChange={e => setDraft(e.target.value)}
        onKeyDown={e => {
          if (isImeKey(e)) return;
          if (e.key === 'Enter' && (e.metaKey || e.ctrlKey)) {
            e.preventDefault();
            save();
          }
          if (e.key === 'Escape') {
            e.stopPropagation();
            onDone();
          }
        }}
      />
      <div className="tl-editor-bar">
        <span className={cx('tl-editor-hint', empty && 'bad')}>{empty ? '评论内容不能为空' : `${accel('↵')} 保存 · Esc 取消`}</span>
        <button className="btn sm ghost" type="button" onClick={onDone}>
          取消
        </button>
        <button className="btn sm primary" type="button" onClick={save} disabled={empty}>
          保存
        </button>
      </div>
    </div>
  );
}

/** 改评论：动态里的这条当帧换成新内容并标「已编辑」，画成保存中 */
const editComment = (card: number, act: number, text: string) => ({
  detail: (d: Detail) => (d.id === card ? { ...d, activity: d.activity.map(x => (x.id === act ? { ...x, text, edited_at: serverNow() } : x)) } : d),
  acts: [act],
});

/** 本窗口发出的评论：发送中气泡的作者 */
const ME: Activity['actor'] = { kind: 'human', name: '' };
/** 评论框一行的高度（line-height 13.5 × 1.5 + 上下内边距 6 × 2），超过就算多行 */
const ONE_LINE = 34;

function ActivityItem({ a, card, locked, now, fresh }: { a: Activity; card: number; locked: boolean; now: number; fresh: boolean }) {
  // 自己发的评论从「发送中」转正：不再播入场动画，只把透明度补回来
  const settled = isSettled(a.id);
  if (settled) fresh = false;
  // 正在编辑时是草稿的初始内容
  const [editing, setEditing] = useState<string | null>(null);
  const saving = useData(s => !!s.saving[`${s.path}@${a.id}`]);
  const repo = useData(s => s.board?.repo);
  const name =
    a.actor.kind === 'agent' ? (
      <b className="agent-name" style={{ color: agentInk(a.actor.name) }}>
        {a.actor.name}
      </b>
    ) : (
      <b>{actorName(a.actor)}</b>
    );
  const time = (
    <span className="tl-time" title={new Date(a.at).toLocaleString()}>
      {ago(a.at, now)}
    </span>
  );
  if (a.kind === 'comment') {
    return (
      <div className={cx('tl-item', a.actor.kind === 'human' && 'mine', fresh && 'new', settled && 'settled', saving && 'sending')} aria-busy={saving || undefined}>
        <div>
          <ActorAvatar actor={a.actor} />
        </div>
        <div className="tl-bubble">
          <div className="who">
            {name}
            {a.actor.kind === 'agent' && (
              <span className="chip" style={{ height: 18, fontSize: 11 }}>
                CLI
              </span>
            )}
            {time}
            {a.edited_at != null && (
              <span className="tl-edited" title={`修改于 ${new Date(a.edited_at).toLocaleString()}`}>
                已编辑
              </span>
            )}
            {saving && (
              <span className="tl-time sending-tag">
                <i aria-hidden="true" />
                保存中
              </span>
            )}
            {a.actor.kind === 'human' && editing == null && !saving && (
              <span className="tl-actions">
                <button className="tl-edit" type="button" aria-label="编辑这条评论" title={locked ? LOCKED_TIP : '编辑'} disabled={locked} onClick={() => setEditing(a.text)}>
                  <Icon name="edit" />
                </button>
                <button
                  className="tl-edit tl-del"
                  type="button"
                  aria-label="删除这条评论"
                  title={locked ? LOCKED_TIP : '删除'}
                  disabled={locked}
                  onClick={async () => {
                    const yes = await confirm({ title: '删除这条评论？', text: '删除后无法恢复。', ok: '删除', icon: 'trash' });
                    if (!yes) return;
                    try {
                      await exec({ op: 'delete_comment', id: card, activity: a.id }, removeComment(card, a.id));
                      toast({ type: 'success', title: '已删除评论' });
                    } catch (e) {
                      toastError(e);
                    }
                  }}
                >
                  <Icon name="trash" />
                </button>
              </span>
            )}
          </div>
          {editing != null ? (
            <CommentEditor a={a} card={card} initial={editing} onDone={() => setEditing(null)} onFail={setEditing} />
          ) : (
            <Markdown src={a.text} repo={repo} />
          )}
        </div>
      </div>
    );
  }
  // 「…，第 N 次耗时 X」从文字里拿出来，做成末尾的耗时标签
  const run = a.text.match(/^(.*?)[，,]\s*第 (\d+) 次耗时(约)? ?([^，]+)(.*)$/);
  return (
    <div className={cx('tl-item', fresh && 'new')}>
      <div className={`tl-icon k-${a.action}`}>
        <Icon name={ACT_ICON[a.action] || 'info'} />
      </div>
      <div className="tl-sys">
        {name} {run ? run[1] + run[5] : a.text} {time}
        {run && (
          <span className={cx('run-chip', a.action === 'lost' && 'bad')}>
            第 {run[2]} 次 · {run[3] ? '约 ' : ''}
            {run[4]}
          </span>
        )}
      </div>
    </div>
  );
}
