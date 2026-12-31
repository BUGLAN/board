import { describe, expect, it } from 'vitest';
import { agentIdFor, agentIdOf, agentMark, agentMarkOf, agentUsable, agentWhy, blockOf, canJoin, cardDispatch, joinEvent, cardJoins, dispatchedCards, dispatchRoute, joinBlock, kindWord, missWord, boardHosts, boardTakers, hostWords, dirFresh, hostDirFor, hostLoad, hostNameError, inSession, installCommand, isLocalHost, RESULT, resultOf, SELFTEST_STALE_MS, selftestBusy, selftestLive, selftestState, selftestWhole, queueReason, sessionGroups, sessionQueue, sessionRunning, sessionSlots, skillGaps, sourceOf, quotaWords, whenWords, authWords } from './hosts';
import type { Dispatch, HostAgent, HostInfo, Status, Workspace } from './types';

const agent = (id: string, x: Partial<HostAgent> = {}): HostAgent => ({ id, name: id, version: '1', found: true, ...x });
const host = (agents: HostAgent[]): HostInfo => ({
  id: 1,
  name: 'mac',
  os: 'macOS',
  version: '0.1.15',
  agents,
  envs: [{ id: 'pwsh', name: 'PowerShell 7' }, { id: 'wsl:Ubuntu', name: 'WSL（Ubuntu）' }] as HostInfo['envs'],
  dirs: [],
  max: 1,
  paused: false,
  agent: null,
  round: false,
  online: true,
  beatAt: 0,
  offAt: null,
});

describe('skillGaps（看不到 board-skills 的 agent 分组）', () => {
  it('能一键装的列出目录（去重），WSL 里的和不认识的只能手动装', () => {
    const h = host([
      agent('claude', { env: 'pwsh', no_skill: '~/.claude/skills/board-skills' }),
      agent('dsh', { env: 'pwsh', no_skill: '~/.agents/skills/board-skills' }),
      agent('codex', { env: 'wsl:Ubuntu', no_skill: 'WSL（Ubuntu）里的 $CODEX_HOME/skills/board-skills' }),
      agent('mine', { no_skill: '~/.mine/skills/board-skills' }),
      agent('ok'),
      agent('gone', { found: false, no_skill: '~/.x' }),
    ]);
    const g = skillGaps(h);
    expect(g.missing.map(a => a.id)).toEqual(['claude', 'dsh', 'codex', 'mine']);
    expect(g.auto.map(a => a.id)).toEqual(['claude', 'dsh']);
    expect(g.manual.map(a => a.id)).toEqual(['codex', 'mine']);
    expect(g.dirs).toEqual(['~/.claude/skills', '~/.agents/skills']);
    expect(g.manualPlaces).toEqual(['WSL（Ubuntu）里的 $CODEX_HOME/skills/board-skills', '~/.mine/skills/board-skills']);
    expect(g.places.slice(0, 2)).toEqual(['~/.claude/skills/board-skills', '~/.agents/skills/board-skills']);
  });

  it('都看得到时没有缺口', () => {
    expect(skillGaps(host([agent('claude')])).missing).toEqual([]);
  });
});

describe('isLocalHost（看的是不是本机桌面端跑的 board host）', () => {
  const h = host([]);
  it('配置的机器名为空时按默认名比，没在跑不算', () => {
    expect(isLocalHost(h, { running: true, name: '', defaultName: 'mac' })).toBe(true);
    expect(isLocalHost(h, { running: true, name: ' mac ', defaultName: 'other' })).toBe(true);
    expect(isLocalHost(h, { running: true, name: 'win', defaultName: 'mac' })).toBe(false);
    expect(isLocalHost(h, { running: false, name: '', defaultName: 'mac' })).toBe(false);
    expect(isLocalHost(h, null)).toBe(false);
  });
});

const disp = (id: number, x: Partial<Dispatch> = {}): Dispatch =>
  ({
    id,
    board: 'default/main',
    card: id,
    title: `卡${id}`,
    hostId: 1,
    host: 'mac',
    agent: 'claude',
    agentLabel: 'Claude Code',
    name: null,
    source: 'cron',
    by: { kind: 'system', name: '系统' },
    state: 'queued',
    result: null,
    createdAt: 0,
    startedAt: null,
    endedAt: null,
    stopBy: null,
    beatAt: null,
    ...x,
  }) as Dispatch;

describe('会话里排着的派发', () => {
  // 会话 #10：第 1 张在跑，#11、#12 排在会话里；#20 是普通排队（等空位）
  const run = disp(10, { state: 'running', name: 'claude-mac/opus-5.5', session: 10, seq: 1, total: 3 });
  const q1 = disp(11, { session: 10, seq: 2, total: 3 });
  const q2 = disp(12, { session: 10, seq: 3, total: 3 });
  const plain = disp(20, { source: 'manual' });
  const ws = { hosts: [host([])], dispatches: [run, q1, q2, plain] } as unknown as Workspace;

  it('认得出来：排队中、session 不是自己；旧版服务端没有 session 时都不是', () => {
    expect([run, q1, q2, plain].map(inSession)).toEqual([false, true, true, false]);
    expect(inSession(disp(30, { session: 30 }))).toBe(false);
  });

  it('排队原因写「会话第 N/M 张」，普通排队照旧', () => {
    expect(queueReason(host([]), q1)).toBe('会话第 2/3 张');
    expect(queueReason(host([]), plain)).toBe('等空位');
    expect(queueReason(undefined, q2)).toBe('会话第 3/3 张');
  });

  it('机器的排队不含会话里排着的；会话排着的按顺序列出，能找到会话正在做的那张', () => {
    const load = hostLoad(ws, host([]));
    expect(load.running.map(d => d.id)).toEqual([10]);
    expect(load.queued.map(d => d.id)).toEqual([20]);
    expect(sessionQueue(ws, 10).map(d => d.id)).toEqual([11, 12]);
    expect(sessionQueue(ws, undefined)).toEqual([]);
    expect(sessionRunning(ws, q2)?.card).toBe(10);
  });
});

describe('目录（boardHosts、dirFresh、hostDirFor）', () => {
  it('boardHosts：配了工作空间的机器都算有这块白板的目录（目录由工作空间派生）', () => {
    const ws = {
      projects: [{ key: 'p', boards: [{ path: 'p/a' }] }],
      hosts: [
        { ...host([]), name: 'mac', workspace: { path: '~/repo' }, dirs: [{ board: 'p/a', path: '~/a' }] },
        { ...host([]), id: 2, name: 'win', os: 'Windows 11', workspace: { path: 'C:\\repo' }, dirs: [] },
        { ...host([]), id: 3, name: 'none', workspace: null, dirs: [] },
      ],
    } as unknown as Workspace;
    expect(boardHosts(ws, 'p/a').map(x => [x.h.name, x.d.path])).toEqual([
      ['mac', '~/a'],
      ['win', 'C:\\repo\\p'],
    ]);
    // 配了工作空间的机器都有任意白板的目录（所在项目的 <工作空间>/<项目>）
    expect(boardHosts(ws, 'p/b').map(x => [x.h.name, x.d.path])).toEqual([
      ['mac', '~/repo/p'],
      ['win', 'C:\\repo\\p'],
    ]);
  });

  it('dirFresh：按这次上线的时间判断，上线之前检查的不算数，两次检查之间一直算（board host 每 5 分钟检查一次目录）', () => {
    // 上线以后 4 分半没再检查（心跳一直在）：上一次的结果照样算，不再半分钟一过就不显示
    const h = { ...host([]), onlineAt: 1_000_000, beatAt: 1_270_000 };
    expect(dirFresh(h, { board: 'p/a', path: '~/a', status: 'not_git', checkedAt: 1_000_000 })).toBe(true);
    expect(dirFresh(h, { board: 'p/a', path: '~/a', status: 'not_git', checkedAt: 1_010_000 })).toBe(true);
    // 这次上线之前（掉线、重启之前）的结果：不算（等它重新上报）
    expect(dirFresh(h, { board: 'p/a', path: '~/a', status: 'missing', checkedAt: 999_999 })).toBe(false);
    // 旧版 board host 没报检查时间、旧版服务端没给上线时间：照旧算
    expect(dirFresh(h, { board: 'p/a', path: '~/a', status: 'missing' })).toBe(true);
    expect(dirFresh({ ...h, onlineAt: undefined }, { board: 'p/a', path: '~/a', status: 'missing', checkedAt: 500_000 })).toBe(true);
    expect(dirFresh({ ...h, onlineAt: null }, { board: 'p/a', path: '~/a', status: 'missing', checkedAt: 500_000 })).toBe(true);
  });

  it('hostDirFor：机器报过的用报的，没报过的按工作空间派生（分隔符跟着系统走）', () => {
    expect(hostDirFor({ ...host([]), workspace: { path: '/srv/repo/' } }, 'p/a')?.path).toBe('/srv/repo/p');
    expect(hostDirFor({ ...host([]), os: 'Windows 11', workspace: { path: 'C:\\repo' } }, 'p/a')?.path).toBe('C:\\repo\\p');
    // `--dir p=<路径>` 指定整个项目；旧写法 `--dir p/a=<路径>` 只管那一块
    const o = { ...host([]), workspace: { path: '/srv/repo', overrides: [{ board: 'p', path: '/x/p' }, { board: 'q/a', path: '/old/qa' }] } };
    expect(hostDirFor(o, 'p/a')).toMatchObject({ path: '/x/p', fixed: true });
    expect(hostDirFor(o, 'q/a')).toMatchObject({ path: '/old/qa', fixed: true });
    expect(hostDirFor(o, 'q/b')).toMatchObject({ path: '/srv/repo/q', fixed: false });
    expect(hostDirFor({ ...host([]), workspace: null }, 'p/a')).toBeUndefined();
  });
});

describe('sessionSlots（会话弹窗取回来之前已经知道的几张）', () => {
  // 会话 #10 一共 3 张：第 1 张做完了（「最近」里带来的），第 2 张在跑、第 3 张排着（推送里的）
  const a = disp(10, { state: 'done', result: 'review', session: 10, seq: 1, total: 3 });
  const b = disp(11, { state: 'running', session: 10, seq: 2, total: 3 });
  const c = disp(12, { state: 'queued', session: 10, seq: 3, total: 3 });
  const other = disp(20, { state: 'running', session: 20, seq: 1, total: 1 });

  it('按 seq 放好位置，不是这个会话的不要；推送里的盖掉打开时带来的旧数据', () => {
    const stale = { ...b, state: 'queued' as const };
    const s = sessionSlots(10, [a, stale], [other, b, c]);
    expect(s.map(d => d?.id)).toEqual([10, 11, 12]);
    expect(s[1]?.state).toBe('running');
  });

  it('只知道一部分：一共几张取 total，不知道的位置是 null（画骨架）', () => {
    expect(sessionSlots(10, [b], []).map(d => d?.id ?? null)).toEqual([null, 11, null]);
    // total 比 seq 小（之后又排进来的）按 seq 算
    expect(sessionSlots(10, [disp(13, { session: 10, seq: 4, total: 3 })], []).length).toBe(4);
  });

  it('一张都不知道时为空；排得再多也最多先画 20 张', () => {
    expect(sessionSlots(10, undefined, [other])).toEqual([]);
    expect(sessionSlots(10, [disp(10, { session: 10, seq: 1, total: 99 })], []).length).toBe(20);
  });

  it('旧版服务端没有 session、seq：认自己的 ID，只列出知道的', () => {
    const old = disp(7, { state: 'done' });
    expect(sessionSlots(7, [old], [])).toEqual([old]);
  });
});

describe('sessionGroups（机器详情「最近」按会话合成一行）', () => {
  const d = (id: number, session: number, endedAt: number) => ({ id, session, endedAt, createdAt: 0, card: id }) as unknown as Dispatch;
  it('同一个会话的合成一组，按最近一张结束的时间排；单独的一张自己一组', () => {
    // 最近的在前：会话 1 做了 1、2、3，会话 4 只做了 4
    const g = sessionGroups([d(3, 1, 30), d(4, 4, 25), d(2, 1, 20), d(1, 1, 10)]);
    expect(g.map(x => [x.session, x.t, x.list.map(y => y.id)])).toEqual([
      [1, 30, [3, 2, 1]],
      [4, 25, [4]],
    ]);
    // 旧版服务端没有 session：按自己的 ID
    expect(sessionGroups([{ id: 7, endedAt: 1, createdAt: 0 } as unknown as Dispatch]).map(x => x.session)).toEqual([7]);
  });
});

describe('添加机器：一行安装命令', () => {
  const base = { origin: 'https://board.example.com', token: 'bd_abc', name: 'devbox' };
  it('macOS / Linux：curl | sh，带令牌、机器名、工作空间、--service', () => {
    expect(installCommand({ ...base, os: 'unix', workspace: '~/repo' })).toBe(
      'curl -fsSL https://board.example.com/install.sh | sh -s -- --token bd_abc --name devbox --workspace ~/repo --service',
    );
  });
  it('路径里有空格、引号时加引号；还没填工作空间时不带', () => {
    const c = installCommand({ ...base, os: 'unix', workspace: "/srv/my repo/it's" });
    expect(c).toContain(`--workspace '/srv/my repo/it'\\''s' --service`);
    expect(installCommand({ ...base, os: 'unix', workspace: '  ' })).not.toContain('--workspace');
  });
  it('Windows：一行 PowerShell', () => {
    expect(installCommand({ ...base, os: 'windows', workspace: "D:\\it's" })).toBe(
      "& ([scriptblock]::Create((irm 'https://board.example.com/install.ps1'))) -Token 'bd_abc' -Name 'devbox' -Workspace 'D:\\it''s' -Service",
    );
  });
  it('机器名的规则和服务端一致', () => {
    expect(hostNameError('devbox-1.lan')).toBeNull();
    expect(hostNameError('')).toBeTruthy();
    expect(hostNameError('DevBox')).toBeTruthy();
    expect(hostNameError('-x')).toBeTruthy();
    expect(hostNameError('a'.repeat(25))).toBeTruthy();
  });
});

describe('自检', () => {
  const now = 1_800_000_000_000;
  const h = (x: Partial<HostInfo> = {}): HostInfo => ({ ...host([agent('claude'), agent('codex', { name: 'Codex' })]), online: true, ...x }) as HostInfo;
  it('没有请求时没有状态；正在做、等上线、过期分别写明', () => {
    expect(selftestState(h({ selftest: { asks: [], items: [] } }), now)).toBeNull();
    const ask = { id: 3, by: 'octocat', at: now - 10_000 };
    expect(selftestState(h({ selftest: { asks: [ask], items: [] } }), now)).toMatchObject({ tone: 'busy', agents: [] });
    expect(selftestBusy(h({ selftest: { asks: [ask], items: [] } }), now)).toBe(true);
    expect(selftestState(h({ selftest: { asks: [{ ...ask, agent: 'claude' }], items: [] } }), now)?.text).toContain('自检 claude');
    expect(selftestState(h({ online: false, selftest: { asks: [ask], items: [] } }), now)).toMatchObject({ tone: 'warn', text: '等机器上线后自检' });
    expect(selftestState(h({ selftest: { asks: [{ ...ask, git: true }], items: [] } }), now)).toMatchObject({ tone: 'busy', text: '正在重新拉取：检查每块白板能不能推送' });
    const old = { ...ask, at: now - SELFTEST_STALE_MS };
    expect(selftestState(h({ selftest: { asks: [old], items: [] } }), now)?.text).toContain('没做完');
    expect(selftestBusy(h({ selftest: { asks: [old], items: [] } }), now)).toBe(false);
  });
  it('几个 agent 同时自检（#487）：按 agent 判断忙不忙，状态里列出在查的几个', () => {
    const asks = [
      { id: 4, agent: 'claude', by: 'octocat', at: now - 5_000 },
      { id: 5, agent: 'codex', by: 'octocat', at: now - 1_000 },
    ];
    const x = h({ selftest: { asks, items: [] } });
    expect(selftestBusy(x, now, 'claude')).toBe(true);
    expect(selftestBusy(x, now, 'codex')).toBe(true);
    expect(selftestBusy(x, now, 'dsh')).toBe(false);
    expect(selftestBusy(x, now)).toBe(true);
    expect(selftestWhole(x, now)).toBe(false);
    expect(selftestState(x, now)).toMatchObject({ tone: 'busy', agents: ['claude', 'codex'] });
    expect(selftestState(x, now)?.text).toContain('自检 claude、Codex');
    expect(selftestLive(x, now).map(a => a.id)).toEqual([4, 5]);
    // 整台机器在查：每个 agent 都不能单查
    const whole = h({ selftest: { asks: [{ id: 6, by: 'octocat', at: now }], items: [] } });
    expect(selftestBusy(whole, now, 'dsh')).toBe(true);
    expect(selftestWhole(whole, now)).toBe(true);
    // 过期的不算
    const stale = h({ selftest: { asks: [{ ...asks[0], at: now - SELFTEST_STALE_MS }, asks[1]], items: [] } });
    expect(selftestBusy(stale, now, 'claude')).toBe(false);
    expect(selftestState(stale, now)?.agents).toEqual(['codex']);
  });
});

/* 线上报过：整页变成「界面出错了」，原因是 Cannot read properties of undefined (reading 'color')。
   表里查不到结果（服务端先上线、界面还是旧版）时 resultOf 以前返回 undefined，调用方取 .color 就崩了 */
describe('派发结果的样子（查不到时兜底）', () => {
  const d = (x: Partial<Dispatch>) => ({ result: null, source: 'cron', ...x }) as Dispatch;
  it('认识的每个结果都有名称和颜色', () => {
    for (const k of Object.keys(RESULT)) {
      const r = resultOf(d({ result: k as Dispatch['result'] }));
      expect(r.color).toBeTruthy();
      expect(r.label).toBeTruthy();
    }
  });
  it('还没结束的（结果是 null）按「已结束」画', () => {
    expect(resultOf(d({ result: null }))).toEqual({ label: '已结束', color: 'var(--text-3)' });
  });
  it('查不到的结果不返回 undefined：取 .color、.label 都不崩', () => {
    const r = resultOf(d({ result: 'brand-new-result' as Dispatch['result'] }));
    expect(r).toEqual({ label: '已结束', color: 'var(--text-3)' });
    expect(r.color).toBeTruthy();
  });
  it('查不到的来源也不返回 undefined（只画文字）', () => {
    expect(sourceOf(d({ source: 'cron' }))).toBe('定时');
    expect(sourceOf(d({ source: 'brand-new-source' as Dispatch['source'] }))).toBe('派发');
  });
});

describe('按 agent 名字认出标识（agentIdOf）', () => {
  it('`<标识>-<机器名>/<模型名>`：取第一个 `/` 之前、第一个 `-` 之前的部分', () => {
    expect(agentIdOf('dsh-win/deepseek-v4.1-flash')).toBe('dsh');
    expect(agentIdOf('claude-mac-2/claude-opus-4')).toBe('claude');
    expect(agentIdOf('codex-win/codex')).toBe('codex');
    // 机器名里带 `.`、`-`；模型名里有什么都不影响
    expect(agentIdOf('dsh-win-2.lan/deepseek-v4.1-flash-4')).toBe('dsh');
  });

  it('没有机器名、只有 `<标识>/<模型名>`（codex/codex）', () => {
    expect(agentIdOf('codex/codex')).toBe('codex');
    expect(agentIdOf('dsh/anything')).toBe('dsh');
  });

  it('认不出、空名字返回 null，不报错', () => {
    expect(agentIdOf('alpha')).toBeNull();
    expect(agentIdOf('我的助手')).toBeNull();
    expect(agentIdOf('my-dsh/1')).toBeNull();
    expect(agentIdOf('pi/pi')).toBeNull(); // pi 已经不是内置 agent
    expect(agentIdOf('')).toBeNull();
    expect(agentIdOf(null)).toBeNull();
    expect(agentIdOf(undefined)).toBeNull();
    expect(agentIdOf('   ')).toBeNull();
    expect(agentIdOf('/x')).toBeNull();
  });

  it('大小写、两边的空格不影响', () => {
    expect(agentIdOf(' DSH-win/DeepSeek ')).toBe('dsh');
    expect(agentIdOf('Claude/opus')).toBe('claude');
  });

  it('服务端带了 agent 标识时优先用它：新名字 <机器名>/<模型名>-<强度> 里没有标识也画得出来', () => {
    expect(agentIdFor('win/opus-5.5-high', 'claude')).toBe('claude');
    expect(agentIdFor('win/opus-5.5-high', null)).toBeNull();
    expect(agentIdFor('dsh-win/deepseek-v4.1-flash', 'codex')).toBe('codex');
    const mark = agentMarkOf('win/opus-5.5-high', 'claude');
    expect(mark.icon).toBe(agentMark('claude').icon);
    expect(mark.color).toBe(agentMark('claude').color);
  });

  it('agentMarkOf：认得出用它的图标，认不出按名字退回字母头像（和 Avatar 的首字母一样），不出现空图标', () => {
    const dsh = agentMark('dsh');
    expect(agentMarkOf('dsh-win/deepseek-v4.1-flash').icon).toBe(dsh.icon);
    expect(agentMarkOf('dsh-win/deepseek-v4.1-flash').color).toBe(dsh.color);
    // Codex 现在有自己的图标
    expect(agentMark('codex').icon).toBeTruthy();
    expect(agentMarkOf('codex-win/codex').icon).toBe(agentMark('codex').icon);
    const free = agentMarkOf('alpha');
    expect(free.icon).toBeUndefined();
    // 和 Avatar 的 agentGlyph 一样：alpha 是希腊字母 α
    expect(free.short).toBe('α');
    const mine = agentMarkOf('我的助手');
    expect(mine.icon).toBeUndefined();
    expect(mine.short).toBe('我');
  });
});

describe('能不能接（服务端算好，界面照着用）', () => {
  const mac = { ...host([agent('claude')]), workspace: { path: '/w' } } as HostInfo;
  const win = { ...host([agent('claude', { tripped: true }), agent('codex', { found: false, env: 'pwsh' })]), id: 2, name: 'win', workspace: { path: 'D:\\w' } } as HostInfo;
  const ws = (blocks?: Workspace['blocks']): Workspace => ({ rev: 1, now: 0, projects: [], hosts: [mac, win], blocks });

  it('blockOf：按机器和白板找原因；别的白板、旧版服务端（没有这一项）都当能接', () => {
    const w = ws([{ host: 'mac', board: 'a/main', code: 'BOARD_NOT_ON_HOST', why: '/w/a 不是 git 仓库' }]);
    expect(blockOf(w, 'mac', 'a/main')?.why).toBe('/w/a 不是 git 仓库');
    expect(blockOf(w, 'mac', 'a/docs')).toBeUndefined();
    expect(blockOf(w, 'win', 'a/main')).toBeUndefined();
    expect(blockOf(ws(), 'mac', 'a/main')).toBeUndefined();
    expect(blockOf(null, 'mac', 'a/main')).toBeUndefined();
  });

  it('agent 能用 = 找到了命令，并且没有因为连续异常退出暂停；用不了时写明原因', () => {
    expect(win.agents.map(agentUsable)).toEqual([false, false]);
    expect(agentWhy(win, win.agents[0])).toContain('暂停接单');
    expect(agentWhy(win, win.agents[1])).toBe('在PowerShell 7里没找到命令');
    expect(agentWhy(mac, mac.agents[0])).toBe('');
  });

  it('装了 agent、启动环境里缺 Node.js（npx）：用不了，原因写缺什么、怎么办（#458）', () => {
    const a = agent('claude', { found: false, env: 'pwsh', version: '2.1.326', missing: 'Node.js（npx）' });
    expect(agentUsable(a)).toBe(false);
    expect(agentWhy(win, a)).toBe('在PowerShell 7里缺 Node.js（npx）：装上后在机器详情「设置」里点「重新检查」');
    expect(missWord(a)).toBe('缺 Node.js（npx）');
    expect(missWord({ missing: null })).toBe('没找到');
  });

  it('boardTakers：接得了这块白板、又有能用的 agent 的机器；boardHosts 每行带上接不了的原因', () => {
    expect(boardTakers(ws([]), 'a/main').map(h => h.name)).toEqual(['mac']);
    const blocked = ws([{ host: 'mac', board: 'a/main', code: 'BOARD_NOT_ON_HOST', why: '/w/a 不是 git 仓库' }]);
    expect(boardTakers(blocked, 'a/main')).toEqual([]);
    expect(boardHosts(blocked, 'a/main').map(x => [x.h.name, x.block?.why])).toEqual([
      ['mac', '/w/a 不是 git 仓库'],
      ['win', undefined],
    ]);
  });
});

describe('任意机器的派发', () => {
  const d = (x: Partial<Dispatch>): Dispatch => ({ id: 1, board: 'a/main', card: 1, title: '', hostId: 0, host: '', agent: '', agentLabel: '机器的默认 agent', state: 'queued', createdAt: 0, ...x }) as Dispatch;

  it('还没挑到机器：机器写「任意机器」，排队原因写在等一台能接的机器，不当成机器已移除', () => {
    const waiting = d({ any: true });
    expect(hostWords(waiting)).toBe('任意机器');
    expect(queueReason(undefined, waiting)).toBe('等一台能接的机器');
  });

  it('挑到机器之后和指定机器的派发一样显示', () => {
    const got = d({ any: true, hostId: 1, host: 'mac' });
    expect(hostWords(got)).toBe('mac');
    expect(queueReason(host([]), got)).toBe('等空位');
    expect(queueReason(undefined, d({ host: 'gone', hostId: 9 }))).toBe('机器已移除');
  });
});

describe('加入协作的派发（default/main#803）', () => {
  const j2 = disp(12, { card: 5, kind: 'join', state: 'queued' });
  const j1 = disp(11, { card: 5, kind: 'join', state: 'running', session: 11 });
  const main = disp(13, { card: 5, state: 'running', session: 13, kind: '' });
  const ws = (...dispatches: Dispatch[]) => ({ hosts: [host([])], dispatches }) as unknown as Workspace;

  it('不算这张卡的派发：只有加入者时没有，和普通派发同时在时取到的是普通派发', () => {
    expect(cardDispatch(ws(j2, j1), 'default/main', 5)).toBeUndefined();
    expect(cardDispatch(ws(j2, j1, main), 'default/main', 5)?.id).toBe(13);
    expect([...dispatchedCards(ws(j1, j2), 'default/main')]).toEqual([]);
    expect([...dispatchedCards(ws(j1, main), 'default/main')]).toEqual([5]);
  });

  it('cardJoins：只列这张卡的加入者，先邀请的在前', () => {
    expect(cardJoins(ws(j2, main, j1, disp(14, { kind: 'join', card: 6 })), 'default/main', 5).map(d => d.id)).toEqual([11, 12]);
  });

  it('机器的在跑、排队算上它：占一个会话位', () => {
    const load = hostLoad(ws(j1, j2, main), host([]));
    expect([load.running.map(d => d.id), load.queued.map(d => d.id)]).toEqual([[11, 13], [12]]);
  });

  it('叫法、结果；机器没报会接协作邀请就是不会', () => {
    expect([main, disp(1, { kind: 'split' }), j1, disp(1)].map(kindWord)).toEqual(['派发', '拆解', '协作', '派发']);
    expect(resultOf(disp(1, { state: 'done', result: 'joined' })).label).toBe('协作结束');
    expect([joinBlock({ join: true }), !!joinBlock({ join: false }), !!joinBlock({})]).toEqual(['', true, true]);
  });

  it('canJoin：未整理、终点状态、不认识的状态不能邀请，其余都能（含进行中）', () => {
    const st = (key: string, o: Partial<Status> = {}): Status => ({ key, name: key, color: 'todo', claim: false, lock: false, final: false, layout: null, to: [], ...o });
    const flow = [st('todo', { claim: true }), st('doing', { lock: true }), st('review'), st('done', { final: true })];
    expect(['inbox', 'todo', 'doing', 'review', 'done', 'gone'].filter(k => canJoin(flow, k))).toEqual(['todo', 'doing', 'review']);
  });
});

describe('joinEvent（协作的动态和普通派发是同一种，按开头认）', () => {
  it('邀请、分到机器、开始、结束、停止、取消都认得出；普通派发的不算', () => {
    const w = (text: string, op = 'dispatch') => joinEvent({ op, text });
    expect(w('邀请 mbp · 审查（Codex） 加入协作，派发 3（手动），排队')).toBe('邀请协作');
    expect(w('协作邀请：分给 mbp · 审查（能接的机器里空位最多，还有 2 个）')).toBe('协作邀请');
    expect(w('协作开始：mbp 上的 Codex 以 mbp/codex 加入（派发 3）')).toBe('协作开始');
    expect(w('协作结束：机器掉线，超过 50 秒没有收到 mbp 的上报')).toBe('协作结束');
    expect(w('停止协作：通知 mbp 结束 agent 进程')).toBe('停止协作');
    expect(w('取消了协作邀请，派发 3（mbp）')).toBe('取消协作邀请');
    expect(w('任意机器：分给 mbp · 修复')).toBeNull();
    expect(w('派发结束：已停止')).toBeNull();
    expect(w('协作开始之前先说一声', 'comment')).toBeNull();
  });
});

describe('dispatchRoute（#498：人从任意没被领取的状态派发）', () => {
  const st = (key: string, name: string, to: string[], o: Partial<Status> = {}): Status => ({ key, name, color: 'todo', claim: false, lock: false, final: false, layout: null, to, ...o });
  const flow: Status[] = [
    st('todo', '待办', ['doing'], { claim: true }),
    st('doing', '进行中', ['review', 's2'], { lock: true }),
    st('review', '待审核', ['s1', 'done']),
    st('s1', '返工', ['doing', 'review'], { claim: true }),
    st('done', '已完成', [], { final: true }),
    st('s2', '错误', [], { error: true }),
  ];

  it('可领取状态照常进它连到的锁定状态', () => {
    expect(dispatchRoute(flow, 'todo')).toMatchObject({ split: false, from: null, into: { key: 'doing' } });
    expect(dispatchRoute(flow, 's1')).toMatchObject({ from: null, into: { key: 'doing' } });
  });

  it('别的状态一步进锁定状态，记着从哪里来', () => {
    for (const k of ['review', 'done', 's2']) {
      expect(dispatchRoute(flow, k)).toMatchObject({ split: false, from: { key: k }, into: { key: 'doing' } });
    }
  });

  it('未整理是拆解；锁定状态、被持有的不能派', () => {
    expect(dispatchRoute(flow, 'inbox')).toEqual({ split: true, from: null, into: null });
    expect(dispatchRoute(flow, 'doing')).toBeNull();
    expect(dispatchRoute(flow, 'review', 'claude/x')).toBeNull();
    expect(dispatchRoute(flow, 'gone')).toBeNull();
  });
});

describe('额度（#668）', () => {
  const now = new Date(2026, 10, 25, 16, 0).getTime();
  const at = (d: number, h: number, m = 0) => new Date(2026, 10, d, h, m).getTime();
  it('Claude：窗口、用了多少、什么时候重置；今天的只写时刻', () => {
    expect(quotaWords({ status: 'allowed_warning', window: 'five_hour', used: 91, resetsAt: at(25, 18), at: now }, now)).toBe('5 小时窗口用了 91% · 18:00 重置');
    expect(quotaWords({ status: 'allowed', window: 'seven_day_opus', used: 40, resetsAt: at(28, 9, 5), at: now }, now)).toBe('7 天 · Opus窗口用了 40% · 11-28 09:05 重置');
    expect(quotaWords({ status: 'allowed', at: now }, now)).toBe('额度还能用');
    // 带着两个窗口：两个都写
    const windows = [
      { key: 'five_hour', used: 43, resetsAt: at(25, 23) },
      { key: 'seven_day', used: 58, resetsAt: at(27, 18) },
    ];
    expect(quotaWords({ status: 'allowed', window: 'five_hour', used: 43, windows, at: now }, now)).toBe('5 小时用了 43% · 本周用了 58%');
  });
  it('用完：写什么时候恢复，没有时间就不写', () => {
    expect(quotaWords({ exhausted: true, status: 'rejected', window: 'five_hour', used: 100, resetsAt: at(26, 2), at: now }, now)).toBe('额度用完 · 11-26 02:00 恢复');
    expect(quotaWords({ exhausted: true, at: now }, now)).toBe('额度用完');
  });
  it('时间点：同一天只写时刻', () => {
    expect(whenWords(at(25, 23, 59), now)).toBe('23:59');
    expect(whenWords(at(26, 0, 1), now)).toBe('11-26 00:01');
  });
});

describe('身份（#667）', () => {
  it('一句话说清是订阅、API key 还是中转', () => {
    expect(authWords({ kind: 'account', label: 'Claude Max', plan: 'max' })).toBe('Claude Max · 订阅');
    expect(authWords({ kind: 'account', label: 'Claude Max', plan: 'max', email: 'someone@example.com' })).toBe('Claude Max · 订阅 · someone@example.com');
    expect(authWords({ kind: 'account', label: 'ChatGPT Plus', email: ' ' })).toBe('ChatGPT Plus · 订阅');
    expect(authWords({ kind: 'api_key', label: 'Anthropic API key', detail: 'ANTHROPIC_API_KEY' })).toBe('Anthropic API key（ANTHROPIC_API_KEY）');
    expect(authWords({ kind: 'gateway', label: 'Custom model gateway', detail: 'my_codex' })).toBe('Custom model gateway（my_codex） · 网关');
    expect(authWords({ kind: 'none', label: 'Not logged in' })).toBe('没登录');
    expect(authWords({ kind: 'unknown', label: '这个版本的 agent 不报身份' })).toBe('不知道（这个版本的 agent 不报身份）');
  });
});
