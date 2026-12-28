/* 附件上限（default/main#790）：存在服务端，界面从工作区的 maxFileBytes 读 */
import { act, createRef, useState } from 'react';
import { createRoot } from 'react-dom/client';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import { workspace } from '../../test/fixtures';
import { useData } from '../store/state';
import { useUI } from '../store/ui';
import { api } from './api';
import { useAttach } from './attach';
import type { Attachment } from './types';

(globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;

const MB = 1024 * 1024;
let host: HTMLDivElement;
let root: ReturnType<typeof createRoot>;
let attach: ReturnType<typeof useAttach>;

function Box() {
  const [, setValue] = useState('');
  attach = useAttach({ board: 'p/a', card: 1, setValue, textarea: createRef<HTMLTextAreaElement>() });
  return <button title={`附件${attach.limit}`} />;
}

const sized = (name: string, size: number) => {
  const f = new File(['a'], name);
  Object.defineProperty(f, 'size', { value: size });
  return f;
};
const drop = (...files: File[]) =>
  act(async () => attach.handlers.onDrop({ preventDefault() {}, dataTransfer: { files } } as never));
const render = (max?: number) => {
  useData.setState({ ws: { ...workspace(), maxFileBytes: max } });
  act(() => root.render(<Box />));
};
const title = () => host.querySelector('button')!.title;

beforeEach(() => {
  vi.spyOn(api, 'upload').mockImplementation(async (_b, _c, f) => ({ markdown: `[${f.name}](/api/files/1)` }) as Attachment);
  useUI.setState({ toasts: [] });
  host = document.createElement('div');
  document.body.appendChild(host);
  root = createRoot(host);
});

afterEach(() => {
  act(() => root.unmount());
  host.remove();
  useData.setState({ ws: null });
  vi.restoreAllMocks();
});

describe('附件上限', () => {
  it('按服务端配置的上限：刚好等于的上传，超过的提示、不上传', async () => {
    render(100 * MB);
    expect(title()).toBe('附件（≤ 100 MB）');
    await drop(sized('ok.zip', 100 * MB), sized('big.zip', 100 * MB + 1));
    expect(vi.mocked(api.upload).mock.calls.map(c => c[2].name)).toEqual(['ok.zip']);
    expect(useUI.getState().toasts.map(t => t.title)).toEqual(['附件不能超过 100 MB']);
  });

  it('服务端改了上限：提示和检查跟着变', async () => {
    render(100 * MB);
    act(() => useData.setState({ ws: { ...workspace(), maxFileBytes: 2 * MB } }));
    expect(title()).toBe('附件（≤ 2 MB）');
    await drop(sized('a.zip', 3 * MB));
    expect(api.upload).not.toHaveBeenCalled();
  });

  it('视频能上传；别的类型照样拒绝', async () => {
    render(100 * MB);
    await drop(sized('录屏.mp4', MB), sized('IMG_1.MOV', MB), sized('a.webm', MB), sized('a.exe', MB));
    expect(vi.mocked(api.upload).mock.calls.map(c => c[2].name)).toEqual(['录屏.mp4', 'IMG_1.MOV', 'a.webm']);
    expect(useUI.getState().toasts.map(t => t.title)).toEqual(['不支持这种文件']);
  });

  it('旧服务端没给上限：不在本地猜，交给服务端检查', async () => {
    render(undefined);
    expect(title()).toBe('附件');
    await drop(sized('a.zip', 300 * MB));
    expect(api.upload).toHaveBeenCalledTimes(1);
  });
});
