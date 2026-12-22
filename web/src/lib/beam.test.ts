import { afterEach, describe, expect, it } from 'vitest';
import { aimBeam } from './beam';

afterEach(() => document.body.replaceChildren());

const at = (el: HTMLElement, left: number, top: number) => {
  el.getBoundingClientRect = () => ({ left, top }) as DOMRect;
  return el;
};

describe('aimBeam：鼠标在面板里的位置', () => {
  it('套着的面板各写各的相对位置，外面的元素不动', () => {
    document.body.innerHTML = '<main><section class="lx-beam"><div class="lx-beam"><b>x</b></div></section></main>';
    const outer = at(document.querySelector<HTMLElement>('section')!, 100, 50);
    const inner = at(document.querySelector<HTMLElement>('div')!, 120, 80);
    aimBeam(document.querySelector('b'), 150, 100);
    expect([outer.style.getPropertyValue('--bx'), outer.style.getPropertyValue('--by')]).toEqual(['50px', '50px']);
    expect([inner.style.getPropertyValue('--bx'), inner.style.getPropertyValue('--by')]).toEqual(['30px', '20px']);
    expect(document.querySelector('main')!.getAttribute('style')).toBeNull();
  });

  it('不在面板上、没有元素时什么都不做', () => {
    document.body.innerHTML = '<p>x</p>';
    aimBeam(document.querySelector('p'), 1, 2);
    aimBeam(null, 1, 2);
    expect(document.querySelector('p')!.getAttribute('style')).toBeNull();
  });
});
