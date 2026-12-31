/* 引擎：状态和事件怎么变成人的位置和动作。不碰画布 */
import { beforeAll, describe, expect, it, vi } from 'vitest';
import type { OfficeActor, OfficeEngine, OfficeEvent, OfficeHost, OfficeState, OfficeTeam, OfficeWorker } from './model';
import { createOffice } from './office';
import { FLOOR, LANE, type Plan } from './plan';

const host = (id: number, seats: number): OfficeHost => ({ id, name: `h${id}`, seats });
const team = (id: number): OfficeTeam => ({ id, name: `团队 ${id}`, character: 'claude', agent: 'claude', host: 'h1', color: '#ffcf3f' });
const person = (n: number, o: Partial<OfficeWorker> = {}): OfficeWorker => ({
  key: `s:${n}`, kind: 'dispatch', character: 'deepseek', label: 'DeepSeek', agent: 'dsh', role: '', host: null, state: 'queued', work: 'edit',
  job: { ref: `#${n}`, title: '卡' }, foreign: false, since: n, ...o,
});
const on = (n: number, h: number, o: Partial<OfficeWorker> = {}) => person(n, { host: h, state: 'working', ...o });
const member = (n: number, h: number, o: Partial<OfficeWorker> = {}) => person(n, { key: `m:${n}`, kind: 'member', host: h, team: 1, state: 'idle', job: null, ...o });
const state = (workers: OfficeWorker[], hosts = [host(1, 4), host(2, 6)], teams: OfficeTeam[] = []): OfficeState => ({ hosts, workers, teams });

const plan = (e: OfficeEngine) => e.plan as Plan;
const get = (e: OfficeEngine, key: string) => e.actors.find(a => a.key === key);
const xy = (a: OfficeActor | undefined) => a && [a.x, a.y];
/** 坐在哪个工位：`机器-第几个`；不在工位上为空 */
function seat(e: OfficeEngine, key: string): string | null {
  const a = get(e, key);
  if (!a) return null;
  for (const r of plan(e).rooms) {
    const i = r.seats.findIndex(s => s.x === a.x && s.y === a.y);
    if (i >= 0) return `${r.host}-${i}`;
  }
  return null;
}
/** 看得见的一切：人、位置、气泡 */
const picture = (e: OfficeEngine) => JSON.stringify([e.actors.map(a => [a.key, a.x, a.y, a.ref, a.label, a.foreign, a.bubble]), e.waiting, e.busy]);
function open(s: OfficeState, reduced = false) {
  const e = createOffice(0, reduced);
  e.sync(s, [], true);
  return e;
}
/** 推进到都演完为止，最多 s 秒。动作中间会站着停几秒，连着 6 秒没人动才算完 */
function settle(e: OfficeEngine, s = 60) {
  let quiet = 0;
  for (let i = 0; i < s * 10; i++) {
    e.step(0.1);
    quiet = e.busy ? 0 : quiet + 1;
    if (quiet > 60) return;
  }
  throw new Error(`${s} 秒后还有人在走`);
}
/** 推进到 ok 为止，返回用了几秒 */
function until(e: OfficeEngine, ok: () => boolean, s = 40): number {
  for (let i = 0; i < s * 20; i++) {
    if (ok()) return i / 20;
    e.step(0.05);
  }
  throw new Error(`${s} 秒内没等到`);
}

/** jsdom 没有画布：给一支什么都不画的笔，只看画的时候会不会出错 */
const pen = new Proxy({}, { get: (_, k) => (k === 'getImageData' ? () => ({ data: [] }) : k === 'createRadialGradient' ? () => ({ addColorStop() {} }) : () => {}), set: () => true }) as unknown as CanvasRenderingContext2D;
const draw = (e: OfficeEngine) => e.draw(pen, true, null);
beforeAll(() => {
  const spy = vi.spyOn(HTMLCanvasElement.prototype, 'getContext').mockReturnValue(pen as never);
  return () => spy.mockRestore();
});

describe('同步', () => {
  it('刚打开：直接摆到位，没有人在走', () => {
    const e = open(state([on(1, 1), on(2, 2), person(3), member(4, 2)], undefined, [team(1)]));
    expect([seat(e, 's:1'), seat(e, 's:2'), seat(e, 'm:4')]).toEqual(['1-0', '2-0', '2-1']);
    expect(xy(get(e, 's:3'))).toEqual([76, 356]);
    expect(get(e, 't:1')).toMatchObject({ kind: 'lead', label: '主控', x: 292, y: 348 });
    expect(e.busy).toBe(false);
    expect(get(e, 's:1')!.bubble).toBeUndefined();
  });

  it('同样的状态再同步多少次，画面不变', () => {
    const s = state([on(1, 1), on(2, 2), person(3), person(4), member(5, 2, { state: 'asking' })], undefined, [team(1)]);
    const e = open(s);
    const was = picture(e);
    const p = e.plan;
    for (let i = 0; i < 5; i++) e.sync(structuredClone(s), []);
    expect(picture(e)).toBe(was);
    expect(e.plan).toBe(p);
    e.step(3);
    e.sync(s, [], true);
    expect(picture(e)).toBe(was);
  });

  it('走到一半再同步同样的状态：接着走，结果和没同步的一样', () => {
    const a = open(state([]));
    const b = open(state([]));
    const s = state([on(1, 1), person(2)]);
    a.sync(s, []);
    b.sync(s, []);
    for (let i = 0; i < 60; i++) {
      a.step(0.1);
      b.step(0.1);
      b.sync(structuredClone(s), []);
      expect(picture(b)).toBe(picture(a));
    }
  });

  it('数据不对就抛错，画面停在上一次的样子', () => {
    const e = open(state([on(1, 1)]));
    const was = picture(e);
    expect(() => e.sync(state([on(1, 9)]), [])).toThrow('没有房间');
    expect(() => e.sync(state([on(1, 1), on(1, 1)]), [])).toThrow('出现了两次');
    expect(() => e.sync(state([person(1, { state: 'working' })]), [])).toThrow('没有机器');
    expect(() => e.sync(state([member(2, 1)]), [])).toThrow('团队 1 不在');
    expect(() => e.sync(state([on(1, 1)]), [{ type: 'say', key: 's:77', text: '?' }])).toThrow('s:77');
    expect(picture(e)).toBe(was);
  });

  it('没有机器：空房间，排队的人在门厅', () => {
    const e = open(state([person(1)], []));
    expect(plan(e).rooms).toHaveLength(1);
    expect(xy(get(e, 's:1'))).toEqual([76, 356]);
  });
});

describe('派送', () => {
  it('从大门进来，到门厅排队，轮到了走到空工位坐下', () => {
    const e = open(state([on(9, 1)]));
    e.sync(state([on(9, 1), person(10)]), []);
    e.step(0.05);
    expect(get(e, 's:10')!.x).toBeLessThan(20);
    expect(e.busy).toBe(true);
    settle(e);
    expect(xy(get(e, 's:10'))).toEqual([76, 356]);
    e.sync(state([on(9, 1), on(10, 1)]), []);
    settle(e);
    expect(seat(e, 's:10')).toBe('1-1');
    expect(e.busy).toBe(false);
  });

  it('坐下时说领到哪张卡，几秒后消失', () => {
    const e = open(state([]));
    e.sync(state([on(3, 1)]), []);
    until(e, () => seat(e, 's:3') !== null && !!get(e, 's:3')!.bubble);
    expect(get(e, 's:3')!.bubble!.text).toBe('领到 #3');
    e.step(4);
    expect(get(e, 's:3')!.bubble).toBeUndefined();
  });

  it('门厅只画前 4 个，其余计入 waiting；前面的走了，后面的往前挪', () => {
    const e = open(state([1, 2, 3, 4, 5, 6].map(n => person(n))));
    expect(e.actors.map(a => a.key)).toEqual(['s:1', 's:2', 's:3', 's:4']);
    expect(e.waiting).toBe(2);
    e.sync(state([on(1, 1), ...[2, 3, 4, 5, 6].map(n => person(n))]), []);
    settle(e);
    expect(e.waiting).toBe(1);
    expect(['s:2', 's:3', 's:4', 's:5'].map(k => get(e, k)!.x)).toEqual([76, 118, 160, 202]);
    expect(get(e, 's:6')).toBeUndefined();
  });

  it('别人来去，自己的工位不变', () => {
    const e = open(state([on(1, 1), on(2, 1), on(3, 1)]));
    expect(seat(e, 's:3')).toBe('1-2');
    e.sync(state([on(3, 1)]), []);
    settle(e);
    expect(seat(e, 's:3')).toBe('1-2');
    e.sync(state([on(4, 1), on(3, 1), on(5, 1)]), []);
    settle(e);
    expect([seat(e, 's:3'), seat(e, 's:4'), seat(e, 's:5')]).toEqual(['1-2', '1-0', '1-1']);
  });

  it('交审后没有下一张：走到待审核的台子放下，再出门', () => {
    const e = open(state([on(1, 1)]));
    e.sync(state([]), [{ type: 'end', key: 's:1', outcome: 'review', last: true }]);
    until(e, () => get(e, 's:1')!.x === 498 && get(e, 's:1')!.y === 386);
    expect(get(e, 's:1')!.ref).toBe('#1');
    until(e, () => !get(e, 's:1'));
    settle(e);
    expect(e.actors).toEqual([]);
  });

  it('同一个会话接着做下一张：交完回到原来的工位，名牌这时才换', () => {
    const e = open(state([on(8, 1), on(1, 1)]));
    expect(seat(e, 's:1')).toBe('1-0');
    e.sync(state([on(8, 1), on(1, 1, { job: { ref: '#2', title: '' } })]), [{ type: 'end', key: 's:1', outcome: 'review', last: false }]);
    until(e, () => get(e, 's:1')!.x === 498);
    expect(get(e, 's:1')!.ref).toBe('#1');
    until(e, () => seat(e, 's:1') === '1-0' && !!get(e, 's:1')!.bubble);
    expect(get(e, 's:1')).toMatchObject({ ref: '#2', bubble: { text: '领到 #2' } });
  });

  it('做不下去：走到「需要人处理」的台子', () => {
    const e = open(state([on(1, 2)]));
    e.sync(state([]), [{ type: 'end', key: 's:1', outcome: 'stuck', last: true }]);
    e.step(0.1);
    expect(get(e, 's:1')!.bubble).toEqual({ text: '做不下去，交给人', tone: 'bad' });
    until(e, () => get(e, 's:1')!.x === 424 && get(e, 's:1')!.y === 386);
    until(e, () => !get(e, 's:1'));
  });

  it('异常退出：在工位上冒烟，然后消失，不走路；这期间工位不给别人', () => {
    const one = [host(1, 1)];
    const e = open(state([on(1, 1)], one));
    e.sync(state([on(2, 1)], one), [{ type: 'end', key: 's:1', outcome: 'crashed', last: true }]);
    for (let i = 0; i < 45; i++) {
      e.step(0.1);
      expect(seat(e, 's:1')).toBe('1-0');
      expect(seat(e, 's:2')).toBeNull();
    }
    until(e, () => !get(e, 's:1'));
    settle(e);
    expect(seat(e, 's:2')).toBe('1-0');
  });

  it('离场的人走出画面之前，报出他原来在哪台机器', () => {
    for (const outcome of ['review', 'crashed', 'gone'] as const) {
      const e = open(state([on(1, 1), on(2, 2)]));
      expect([...e.leaving]).toEqual([]);
      e.sync(state([on(2, 2)]), [{ type: 'end', key: 's:1', outcome, last: true }]);
      until(e, () => {
        expect([...e.leaving]).toEqual(get(e, 's:1') ? [1] : []);
        return !get(e, 's:1');
      });
      // 收了那间房，剩下的人还坐着
      e.sync(state([on(2, 2)], [host(2, 6)]), []);
      expect(seat(e, 's:2')).toBe('2-0');
    }
  });

  it('异常退出但会话还在：缓过来接着坐着', () => {
    const e = open(state([on(1, 1)]));
    e.sync(state([on(1, 1)]), [{ type: 'end', key: 's:1', outcome: 'crashed', last: false }]);
    settle(e);
    expect(seat(e, 's:1')).toBe('1-0');
  });

  it('停止、额度用完：直接离开；没有 end 就消失的也走出门', () => {
    for (const events of [[{ type: 'end', key: 's:1', outcome: 'gone', last: true }], [{ type: 'end', key: 's:1', outcome: 'quota', last: true }], []] as OfficeEvent[][]) {
      const e = open(state([on(1, 1)]));
      e.sync(state([]), events);
      const seen: number[] = [];
      until(e, () => {
        const a = get(e, 's:1');
        if (a) seen.push(a.x);
        return !a;
      });
      expect(seen.at(-1)).toBeLessThan(25);
      expect(Math.max(...seen)).toBeLessThan(300);
    }
  });

  it('排在后面、没进门的人被取消：不演，直接没了', () => {
    const all = [1, 2, 3, 4, 5].map(n => person(n));
    const e = open(state(all));
    e.sync(state(all.slice(0, 4)), [{ type: 'end', key: 's:5', outcome: 'gone', last: true }]);
    settle(e);
    expect(e.actors).toHaveLength(4);
    expect(e.waiting).toBe(0);
  });

  it('走到门口又回来的人（漏了一次同步）：重新坐下', () => {
    const e = open(state([on(1, 1)]));
    e.sync(state([]), []);
    e.step(3);
    e.sync(state([on(1, 1)]), []);
    settle(e);
    expect(seat(e, 's:1')).toBe('1-0');
  });

  it('在做别的白板的卡：标出来', () => {
    expect(get(open(state([on(1, 1, { foreign: true })])), 's:1')!.foreign).toBe(true);
  });
});

describe('团队', () => {
  const hosts = [host(1, 4), host(2, 6)];
  const with1 = (o: Partial<OfficeWorker> = {}) => state([member(1, 1, o)], hosts, [team(1)]);

  it('派活：主控说话，任务单飞到成员，成员收到', () => {
    const e = open(with1());
    e.sync(with1({ state: 'working' }), [{ type: 'assign', key: 'm:1', text: '补单元测试' }]);
    e.step(0.1);
    expect(get(e, 't:1')!.bubble!.text).toBe('补单元测试');
    expect(e.busy).toBe(true);
    until(e, () => get(e, 'm:1')!.bubble?.text === '收到');
    settle(e);
    expect(e.busy).toBe(false);
    expect(seat(e, 'm:1')).toBe('1-0');
  });

  it('新成员：先走到工位坐下，再接任务', () => {
    const e = open(state([], hosts, [team(1)]));
    e.sync(with1({ state: 'working' }), [{ type: 'assign', key: 'm:1', text: '查依赖' }]);
    until(e, () => !!get(e, 't:1')!.bubble);
    expect(seat(e, 'm:1')).toBe('1-0');
  });

  it('提问：成员的问句一直挂到有答复', () => {
    const e = open(with1({ state: 'working' }));
    e.sync(with1({ state: 'asking' }), [{ type: 'ask', key: 'm:1', text: '要兼容旧版吗？' }]);
    e.step(1);
    expect(get(e, 'm:1')!.bubble).toEqual({ text: '要兼容旧版吗？', tone: 'ask' });
    e.sync(with1({ state: 'working' }), [{ type: 'assign', key: 'm:1', text: '要' }]);
    expect(get(e, 'm:1')!.bubble).toBeUndefined();
  });

  it('交结果：走到主控面前，再回工位；验收两人都高兴', () => {
    const e = open(with1({ state: 'working' }));
    e.sync(with1({ state: 'review' }), [{ type: 'report', key: 'm:1', text: '' }]);
    until(e, () => get(e, 'm:1')!.x === 346 && get(e, 'm:1')!.y === 356);
    until(e, () => get(e, 'm:1')!.bubble?.text === '结果在这');
    settle(e);
    expect(seat(e, 'm:1')).toBe('1-0');
    e.sync(with1(), [{ type: 'accept', key: 'm:1' }]);
    e.step(0.1);
    expect(get(e, 't:1')!.bubble).toEqual({ text: '通过', tone: 'ok' });
    expect(e.busy).toBe(true);
  });

  it('两个成员同时交结果：站在主控台两边', () => {
    const s = (st: OfficeWorker['state']) => state([member(1, 1, { state: st }), member(2, 1, { state: st })], hosts, [team(1)]);
    const e = open(s('working'));
    e.sync(s('review'), [{ type: 'report', key: 'm:1', text: 'a' }, { type: 'report', key: 'm:2', text: 'b' }]);
    const seen = new Set<string>();
    for (let i = 0; i < 150; i++) {
      e.step(0.05);
      const [a, b] = [get(e, 'm:1')!, get(e, 'm:2')!];
      if (a.y === 356 && b.y === 356) seen.add(`${a.x},${b.x}`);
    }
    expect([...seen]).toEqual(['346,238']);
  });

  it('失败：成员冒气泡，不动', () => {
    const e = open(with1({ state: 'working' }));
    e.sync(with1(), [{ type: 'fail', key: 'm:1', text: '跑不起来' }]);
    expect(get(e, 'm:1')!.bubble).toEqual({ text: '跑不起来', tone: 'bad' });
    expect(e.busy).toBe(false);
  });

  it('多个团队：各有各的主控台，成员找自己的主控', () => {
    const s = (st: OfficeWorker['state']) => state([member(1, 1, { state: st }), member(2, 2, { state: st, team: 2 })], hosts, [team(1), team(2)]);
    const e = open(s('working'));
    const leads = plan(e).leads;
    expect(leads.map(l => l.team)).toEqual([1, 2]);
    expect(e.plan.W).toBeGreaterThan(540);
    e.sync(s('review'), [{ type: 'report', key: 'm:2', text: '好了' }]);
    until(e, () => get(e, 'm:2')!.x === leads[1].x + 54 && get(e, 'm:2')!.y === 356);
    expect(seat(e, 'm:1')).toBe('1-0');
  });

  it('团队散了：主控不在了，成员走出门；演到一半的动作不再演', () => {
    const e = open(with1({ state: 'working' }));
    e.sync(with1({ state: 'review' }), [{ type: 'report', key: 'm:1', text: '好了' }, { type: 'accept', key: 'm:1' }]);
    e.step(2);
    e.sync(state([], hosts, []), []);
    expect(get(e, 't:1')).toBeUndefined();
    settle(e);
    expect(e.actors).toEqual([]);
  });

  it('团队散了、画面还没往前走就要画（摆法变了会马上重画）：坐着的成员不再连线，不出错', () => {
    const e = open(with1({ state: 'working' }));
    draw(e);
    e.sync(state([], hosts, []), []);
    expect(seat(e, 'm:1')).toBe('1-0');
    expect(() => draw(e)).not.toThrow();
  });

  it('团队散了又回来（漏了一次同步）：成员还没走就接着坐下，照样能演', () => {
    const e = open(with1({ state: 'working' }));
    e.sync(state([], hosts, []), []);
    e.step(0.5);
    e.sync(with1({ state: 'working' }), [{ type: 'ask', key: 'm:1', text: '用哪个？' }]);
    settle(e);
    draw(e);
    expect(seat(e, 'm:1')).toBe('1-0');
  });
});

describe('气泡', () => {
  it('最多 24 个字，新的顶掉旧的', () => {
    const s = state([on(1, 1)]);
    const e = open(s);
    e.sync(s, [{ type: 'say', key: 's:1', text: '一二三四五六七八九十'.repeat(3) }]);
    expect(get(e, 's:1')!.bubble!.text).toBe('一二三四五六七八九十一二三四五六七八九十一二三四…');
    e.sync(s, [{ type: 'say', key: 's:1', text: '读\n flow.rs' }]);
    expect(get(e, 's:1')!.bubble!.text).toBe('读 flow.rs');
    expect(e.busy).toBe(false);
  });
});

describe('事件积压', () => {
  it('一下子来很多段动作：跳过中间的，很快演完', () => {
    const s = state([member(1, 1, { state: 'review' })], undefined, [team(1)]);
    const e = open(s);
    e.sync(s, Array.from({ length: 30 }, (): OfficeEvent => ({ type: 'report', key: 'm:1', text: '好了' })));
    e.step(1);
    expect(until(e, () => seat(e, 'm:1') === '1-0' && !e.busy)).toBeLessThan(25);
  });

  it('一直来也不越积越慢：停下后很快回到工位', () => {
    const s = state([on(1, 1)]);
    const e = open(s);
    for (let i = 0; i < 200; i++) {
      e.sync(s, [{ type: 'end', key: 's:1', outcome: i % 2 ? 'stuck' : 'review', last: false }]);
      e.step(1);
    }
    expect(until(e, () => seat(e, 's:1') === '1-0' && !e.busy, 90)).toBeLessThan(70);
  });
});

describe('机器增减', () => {
  it('加一台机器：画面加宽，人还在自己的工位，不用走', () => {
    const e = open(state([on(1, 1), on(2, 2)]));
    e.sync(state([on(1, 1), on(2, 2)], [host(3, 8), host(1, 4), host(2, 6)]), []);
    expect(e.plan.W).toBeGreaterThan(540);
    expect([seat(e, 's:1'), seat(e, 's:2')]).toEqual(['1-0', '2-0']);
    expect(e.busy).toBe(false);
  });

  it('走到一半摆法变了：直接到要去的地方', () => {
    const e = open(state([]));
    e.sync(state([on(1, 1)]), []);
    e.step(1);
    e.sync(state([on(1, 1)], [host(1, 8)]), []);
    expect(seat(e, 's:1')).toBe('1-0');
  });

  it('工位变少：坐在被撤掉的工位上的人换到空的，不抢座', () => {
    const six = [1, 2, 3, 4, 5, 6].map(n => on(n, 1));
    const e = open(state(six, [host(1, 6)]));
    e.sync(state([six[0], six[4], six[5]], [host(1, 3)]), []);
    settle(e);
    expect([seat(e, 's:1'), seat(e, 's:5'), seat(e, 's:6')].sort()).toEqual(['1-0', '1-1', '1-2']);
  });

  it('机器没了：上面的人跟着没了；还在排队的留在门厅', () => {
    const e = open(state([on(1, 1), on(2, 2), person(3)]));
    e.sync(state([on(1, 1), person(3)], [host(1, 4)]), []);
    settle(e);
    expect(e.actors.map(a => a.key).sort()).toEqual(['s:1', 's:3']);
  });

  it('换了机器的人还没离开原来的工位：别人不分到那里，这时摆法变了也不叠在一起', () => {
    const hosts = [host(1, 1), host(2, 1)];
    const workers = [on(1, 2), on(2, 1)];
    const e = open(state([on(1, 1)], hosts));
    e.sync(state(workers, hosts), [{ type: 'end', key: 's:1', outcome: 'quota', last: false }]);
    // 等到第二个人进了门、正往里走
    e.step(1);
    e.sync(state(workers, [...hosts, host(3, 4)]), []);
    expect([seat(e, 's:1'), seat(e, 's:2')]).toEqual(['1-0', null]);
    settle(e);
    expect([seat(e, 's:1'), seat(e, 's:2')]).toEqual(['2-0', '1-0']);
  });

  it('排队的成员也有工位：机器报的数没算上时多摆一个', () => {
    const e = open(state([on(1, 1), member(2, 1, { state: 'queued' })], [host(1, 1)], [team(1)]));
    expect([seat(e, 's:1'), seat(e, 'm:2')]).toEqual(['1-0', '1-1']);
  });

  it('切回标签页：不演，直接摆成现在的样子', () => {
    const e = open(state([on(1, 1), on(2, 1)]));
    e.sync(state([on(2, 1)]), [{ type: 'end', key: 's:1', outcome: 'review', last: true }]);
    e.step(1);
    e.sync(state([on(2, 1), on(3, 1), person(4)]), [], true);
    expect(e.busy).toBe(false);
    expect(e.actors.map(a => a.key).sort()).toEqual(['s:2', 's:3', 's:4']);
    expect([seat(e, 's:2'), seat(e, 's:3')]).toEqual(['1-1', '1-0']);
  });
});

it('减弱动效：直接到位，从来不算忙', () => {
  const e = open(state([on(1, 1)], undefined, [team(1)]), true);
  e.sync(state([on(1, 1), person(2), member(3, 1)], undefined, [team(1)]), [{ type: 'assign', key: 'm:3', text: '干活' }, { type: 'end', key: 's:1', outcome: 'review', last: false }]);
  e.step(0.05);
  expect(xy(get(e, 's:2'))).toEqual([76, 356]);
  expect(xy(get(e, 's:1'))).toEqual([498, 386]);
  for (let i = 0; i < 50; i++) {
    expect(e.busy).toBe(false);
    e.step(0.1);
  }
  expect([seat(e, 's:1'), seat(e, 'm:3')]).toEqual(['1-0', '1-1']);
  e.sync(state([], undefined, [team(1)]), []);
  e.step(0.1);
  expect(e.actors.map(a => a.key)).toEqual(['t:1']);
});

it('setRoom：没有这一间就报错', () => {
  expect(() => createOffice(20, false)).toThrow('没有第 20 间');
});

/* ---------------- 长时间随机压力 ---------------- */

/** 固定种子的伪随机 */
const lcg = (seed: number) => () => (seed = (seed * 1103515245 + 12345) % 2147483648) / 2147483648;

/** 随机造状态和事件，像真的服务端那样前后连贯 */
function chaos(seed: number) {
  const r = lcg(seed);
  const int = (n: number) => Math.floor(r() * n);
  const pick = <T,>(a: T[]) => a[int(a.length)];
  let n = 1;
  const s: OfficeState = { hosts: [host(1, 4), host(2, 6)], workers: [], teams: [] };
  const seated = (h: number) => s.workers.filter(w => w.host === h).length;
  const events: OfficeEvent[] = [];
  const drop = (w: OfficeWorker) => (s.workers = s.workers.filter(x => x !== w));
  const act = () => {
    const x = r();
    const runs = s.workers.filter(w => w.kind === 'dispatch' && w.state === 'working');
    const queued = s.workers.filter(w => w.state === 'queued' && w.kind === 'dispatch');
    const members = s.workers.filter(w => w.kind === 'member');
    if (x < 0.22) {
      if (queued.length < 7) s.workers.push(person(n, { since: n++ }));
    } else if (x < 0.42) {
      const h = s.hosts.find(q => seated(q.id) < q.seats);
      if (h && queued.length) Object.assign(queued[0], { host: h.id, state: 'working' });
    } else if (x < 0.62 && runs.length) {
      const w = pick(runs);
      const last = r() < 0.6;
      if (r() < 0.92) events.push({ type: 'end', key: w.key, outcome: pick(['review', 'review', 'stuck', 'crashed', 'gone', 'quota']), last });
      if (last) drop(w);
      else w.job = { ref: `#${n++}`, title: '' };
    } else if (x < 0.66 && queued.length) {
      const w = pick(queued);
      events.push({ type: 'end', key: w.key, outcome: 'gone', last: true });
      drop(w);
    } else if (x < 0.7) {
      if (s.teams.length < 4) s.teams.push(team(n++));
    } else if (x < 0.72 && s.teams.length) {
      const t = pick(s.teams);
      s.teams = s.teams.filter(q => q !== t);
      s.workers = s.workers.filter(w => w.team !== t.id);
      for (let i = events.length - 1; i >= 0; i--) if (events[i].key.startsWith('m:') && !s.workers.some(w => w.key === events[i].key)) events.splice(i, 1);
    } else if (x < 0.78) {
      const h = s.hosts.find(q => seated(q.id) < q.seats);
      if (h && s.teams.length) {
        const w = member(n++, h.id, { team: pick(s.teams).id, state: 'working' });
        s.workers.push(w);
        events.push({ type: 'assign', key: w.key, text: '新活' });
      }
    } else if (x < 0.94 && members.length) {
      const w = pick(members);
      const [type, to] = pick([['assign', 'working'], ['ask', 'asking'], ['report', 'review'], ['accept', 'idle'], ['fail', 'idle'], ['say', 'working']] as const);
      w.state = to;
      events.push({ type, key: w.key, text: '随便说一句' } as OfficeEvent);
    } else if (x < 0.97) {
      if (s.hosts.length < 6) s.hosts.splice(int(s.hosts.length + 1), 0, host(n++, 1 + int(8)));
    } else if (x < 0.985 && s.hosts.length) {
      const h = pick(s.hosts);
      s.hosts = s.hosts.filter(q => q !== h);
      s.workers = s.workers.filter(w => w.host !== h.id);
      for (let i = events.length - 1; i >= 0; i--) if (!s.workers.some(w => w.key === events[i].key)) events.splice(i, 1);
    } else if (s.hosts.length) {
      const h = pick(s.hosts);
      h.seats = Math.max(1, seated(h.id), 1 + int(8));
    }
  };
  return { s, events, act, r, int };
}

/** 所有人都该在的地方：和状态一一对上 */
function checkRest(e: OfficeEngine, s: OfficeState) {
  const seats = s.workers.filter(w => w.host !== null);
  const wait = s.workers.filter(w => w.host === null);
  const taken = seats.map(w => {
    const at = seat(e, w.key);
    expect(at, `${w.key} 该在机器 ${w.host} 的工位上`).toMatch(new RegExp(`^${w.host}-`));
    return at;
  });
  expect(new Set(taken).size).toBe(taken.length);
  expect(e.waiting).toBe(Math.max(0, wait.length - 4));
  expect(e.actors.filter(a => a.kind !== 'lead')).toHaveLength(seats.length + Math.min(4, wait.length));
  expect(e.actors.filter(a => a.kind === 'lead').map(a => a.key).sort()).toEqual(s.teams.map(t => `t:${t.id}`).sort());
}

describe('随机压力', () => {
  for (const seed of [1, 2, 3, 4, 5, 6])
    it(`种子 ${seed}：25 分钟，没人卡住、抢座、越界，人数对得上`, () => {
      const e = createOffice(0, false);
      const c = chaos(seed);
      e.sync(structuredClone(c.s), [], true);
      const still = new Map<string, { at: string; t: number }>();
      let was: string[] = [];
      let rests = 0;
      let next = 0;
      for (let t = 0; t < 25 * 60; t += 0.1) {
        if (t >= next) {
          for (let i = 0; i <= c.int(3); i++) c.act();
          // 事件由前后两次对比得出：两次之间来了又走的人不会有
          const known = new Set([...was, ...c.s.workers.map(w => w.key)]);
          e.sync(structuredClone(c.s), c.events.splice(0).filter(x => known.has(x.key)), c.r() < 0.01);
          draw(e);
          was = c.s.workers.map(w => w.key);
          // 一阵忙一阵闲；每隔一会儿停够久，看大家是不是都回到了该在的地方
          const quiet = c.r() < 0.03;
          next = t + (quiet ? 90 : c.r() * 4);
          if (quiet) {
            for (let i = 0; i < 880; i++) e.step(0.1);
            t += 88;
            expect(e.busy).toBe(false);
            checkRest(e, c.s);
            rests++;
          }
        }
        e.step(0.1);
        const { W, H } = e.plan;
        const at = new Map<string, string>();
        for (const a of e.actors) {
          if (!(a.x >= 0 && a.x <= W && a.y >= FLOOR && a.y <= H)) throw new Error(`${a.key} 走出了画面：${a.x},${a.y}`);
          const s = seat(e, a.key);
          if (s) {
            if (at.has(s)) throw new Error(`${a.key} 和 ${at.get(s)} 坐在同一个工位 ${s}`);
            at.set(s, a.key);
          }
          // 站在过道、通道里不动就是卡住了：能停下来的地方只有工位、门厅的位置和台子前
          const here = `${a.x},${a.y}`;
          const old = still.get(a.key);
          if (old?.at !== here) still.set(a.key, { at: here, t });
          else if (!s && a.y <= LANE && t - old.t > 1) throw new Error(`${a.key} 卡在 ${here}`);
        }
      }
      expect(rests).toBeGreaterThan(3);
    });
});
