/* Agent →「共用配置」的环境变量一节：按名字列、项目覆盖的胶囊、skills 要还没配的那一条，点「填」加一个、保存发给服务端 */
import { act } from 'react';
import { createRoot } from 'react-dom/client';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import { useData } from '../../store/data';
import type { Workspace } from '../../lib/types';
import { EnvVarsSection } from './EnvVars';

(globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;

let host: HTMLDivElement;
let root: ReturnType<typeof createRoot>;

beforeEach(() => {
  host = document.createElement('div');
  document.body.appendChild(host);
  root = createRoot(host);
});

afterEach(() => {
  act(() => root.unmount());
  host.remove();
    vi.unstubAllGlobals();
  useData.setState({ ws: null });
});

const json = (body: unknown) => new Response(JSON.stringify(body), { status: 200, headers: { 'content-type': 'application/json' } });

describe('环境变量一节', () => {
  it('列出全局的值和项目覆盖，标出 skills 要还没配的，填了以后发给服务端', async () => {
    const ws = { rev: 1, now: 0, projects: [{ key: 'web', name: '官网', desc: '', color: '#000', createdAt: 0, labels: [], boards: [{ key: 'main', name: 'main', path: 'web/main', statuses: [] }] }], hosts: [], dispatches: [] } as unknown as Workspace;
    useData.setState({ ws });
    let vars = [
      { key: 'ORG', project: '', value: 'acme', secret: false, updatedAt: 1, by: 'buglan' },
      { key: 'ORG', project: 'web', value: 'acme-web', secret: false, updatedAt: 1, by: 'buglan' },
      { key: 'API_TOKEN', project: '', value: null, secret: true, tail: '6789', updatedAt: 1, by: 'buglan' },
    ];
    const posted: unknown[] = [];
    vi.stubGlobal(
      'fetch',
      vi.fn(async (url: string, init?: RequestInit) => {
        if (url.endsWith('/api/skills')) return json([{ name: 'figma', version: 'a', size: 1, files: 1, updatedAt: 1, by: 'b', source: 'mbp', env: [{ name: 'FIGMA_TOKEN', secret: true, help: 'primaryEnv' }, { name: 'ORG' }] }]);
        if (url.endsWith('/api/env') && init?.method === 'POST') {
          const body = JSON.parse(String(init.body));
          posted.push(body);
          vars = [...vars, { ...body, value: null, tail: 'kP9z', updatedAt: 2, by: 'buglan' }];
          return json(vars[vars.length - 1]);
        }
        if (url.endsWith('/api/env')) return json(vars);
        // 写操作成功后 store 会重取工作区
        if (url.includes('/api/workspace')) return json({ ...ws, rev: 2 });
        if (url.includes('/api/hosts')) return json({ hosts: [] });
        return json({});
      }),
    );

    await act(async () => root.render(<EnvVarsSection />));
    await act(async () => {});

    const rows = [...host.querySelectorAll<HTMLElement>('.sy-env .sy-item')];
    expect(rows.map(r => r.querySelector('.ev-key')?.textContent)).toEqual(['API_TOKEN', 'ORG']);
    expect(rows[0].querySelector('.ev-val')?.textContent).toBe('••••6789');
    expect(rows[1].querySelector('.ev-chip.over')?.textContent).toBe('官网');
    expect(rows[1].textContent).toContain('figma');
    // FIGMA_TOKEN：figma 声明要、哪里都没配
    const miss = host.querySelector<HTMLButtonElement>('.ev-miss-i');
    expect(miss?.textContent).toContain('FIGMA_TOKEN');

    await act(async () => miss!.click());
    const modal = document.querySelector<HTMLElement>('.fm[role="dialog"]')!;
    expect(modal).toBeTruthy();
    expect(modal.querySelector<HTMLButtonElement>('.fm-secret')?.getAttribute('aria-pressed')).toBe('true');
    const value = modal.querySelector<HTMLInputElement>('input[aria-label="值"]')!;
    await act(async () => {
      const set = Object.getOwnPropertyDescriptor(HTMLInputElement.prototype, 'value')!.set!;
      set.call(value, 'figd_123kP9z');
      value.dispatchEvent(new Event('input', { bubbles: true }));
    });
    const save = [...modal.querySelectorAll<HTMLButtonElement>('button')].find(b => b.textContent?.trim() === '保存')!;
    await act(async () => save.click());
    // 保存要等服务端：写队列跑完、重新取列表
    for (let i = 0; i < 5; i++) await act(async () => new Promise(r => setTimeout(r, 0)));
    expect(posted).toEqual([{ key: 'FIGMA_TOKEN', project: '', value: 'figd_123kP9z', secret: true }]);
    expect(host.querySelector('.ev-miss')).toBeNull();
  });
});
