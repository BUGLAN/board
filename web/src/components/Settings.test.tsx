/* 设置 → 附件：单个附件上限。失焦或回车保存，Esc 只取消这一次输入；不合规的标红、不发请求；没存上时输入留着 */
import { act } from 'react';
import { createRoot } from 'react-dom/client';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import { workspace } from '../../test/fixtures';
import { refresh, useData } from '../store/data';
import { SettingsPage } from './Settings';

(globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;

const MB = 1024 * 1024;
let host: HTMLDivElement;
let root: ReturnType<typeof createRoot>;
let max: number;
let sent: unknown[];
let fail: boolean;

beforeEach(async () => {
  max = 100 * MB;
  sent = [];
  fail = false;
  vi.stubGlobal(
    'fetch',
    vi.fn(async (url: string, init?: RequestInit) => {
      if (init?.method === 'PATCH') {
        const body = JSON.parse(String(init.body)) as { maxFileMb: number };
        sent.push([url, body]);
        if (fail) return new Response(JSON.stringify({ error: { code: 'INTERNAL', message: '写不进去' } }), { status: 500 });
        max = body.maxFileMb * MB;
        return new Response(JSON.stringify({ maxFileBytes: max }));
      }
      return new Response(JSON.stringify(String(url).startsWith('/api/workspace') ? { ...workspace(), maxFileBytes: max } : {}));
    }),
  );
  // 从（假的）服务端取一次：补丁撤掉后回到的是取来的数据，不是上一个用例留下的
  await act(async () => void (await refresh()));
  host = document.createElement('div');
  document.body.appendChild(host);
  root = createRoot(host);
  await act(async () => root.render(<SettingsPage />));
});

afterEach(() => {
  act(() => root.unmount());
  host.remove();
  useData.setState({ ws: null });
  vi.unstubAllGlobals();
});

const input = () => host.querySelector<HTMLInputElement>('input[aria-label="单个附件上限（MB）"]')!;
const type = (v: string) =>
  act(() => {
    input().focus();
    Object.getOwnPropertyDescriptor(HTMLInputElement.prototype, 'value')!.set!.call(input(), v);
    input().dispatchEvent(new Event('input', { bubbles: true }));
  });
const press = (key: string) =>
  act(async () => {
    input().dispatchEvent(new KeyboardEvent('keydown', { key, bubbles: true }));
    await new Promise(r => setTimeout(r, 20));
  });

describe('单个附件上限', () => {
  it('回车保存，工作区的上限跟着变', async () => {
    expect(input().value).toBe('100');
    type('2048');
    await press('Enter');
    expect(sent).toEqual([['/api/settings', { maxFileMb: 2048 }]]);
    expect(input().value).toBe('2048');
    expect(useData.getState().ws?.maxFileBytes).toBe(2048 * MB);
  });

  it('Esc 取消；没改、超出范围、不是整数的不发请求', async () => {
    type('500');
    await press('Escape');
    expect(input().value).toBe('100');
    for (const bad of ['9', '10241', '', '1.5', 'abc']) {
      type(bad);
      await press('Enter');
      expect([input().value, input().getAttribute('aria-invalid')]).toEqual([bad, 'true']);
    }
    type('100');
    await press('Enter');
    expect(input().getAttribute('aria-invalid')).toBe('false');
    expect(sent).toEqual([]);
  });

  it('没存上：输入留在框里，上限回到原来的', async () => {
    fail = true;
    type('300');
    await press('Enter');
    expect(sent.length).toBe(1);
    expect(input().value).toBe('300');
    expect(useData.getState().ws?.maxFileBytes).toBe(100 * MB);
  });
});
