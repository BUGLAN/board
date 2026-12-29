// @vitest-environment jsdom
import { act } from 'react';
import { createRoot, type Root } from 'react-dom/client';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import { useSideSlide } from './App';
import type { Tab } from './store/ui';

(globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;

function Main({ side, tab }: { side: boolean; tab: Tab }) {
  useSideSlide(side, tab);
  return <main id="main" />;
}

describe('侧栏展开时主内容的宽度', () => {
  let root: Root;
  let box: HTMLElement;
  const anims: { onfinish?: () => void }[] = [];
  const show = (side: boolean, tab: Tab) => act(() => root.render(<Main side={side} tab={tab} />));
  const margin = () => document.getElementById('main')!.style.marginRight;

  beforeEach(() => {
    anims.length = 0;
    vi.stubGlobal('matchMedia', () => ({ matches: false, addEventListener() {}, removeEventListener() {} }));
    Element.prototype.getAnimations = () => [];
    Element.prototype.animate = vi.fn(() => {
      const a = {};
      anims.push(a);
      return a as Animation;
    });
    box = document.body.appendChild(document.createElement('div'));
    root = createRoot(box);
  });
  afterEach(() => {
    act(() => root.unmount());
    box.remove();
    vi.unstubAllGlobals();
  });

  it('同一个 Tab 里展开：滑完之前保持原来的宽度', () => {
    show(false, 'board');
    show(true, 'board');
    expect(margin()).toBe('-280px');
    act(() => anims[0].onfinish?.());
    expect(margin()).toBe('');
  });

  it('切到侧栏展开着的 Tab：直接用最终宽度，照样滑入', () => {
    show(false, 'inbox');
    show(true, 'board');
    expect(anims).toHaveLength(1);
    expect(margin()).toBe('');
  });

  it('展开到一半切走：下一页不带着保持宽度的外边距', () => {
    show(false, 'inbox');
    show(true, 'inbox');
    expect(margin()).toBe('-280px');
    show(true, 'board');
    expect(margin()).toBe('');
  });
});
