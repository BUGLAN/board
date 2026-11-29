/* 卡片详情开关后的移动端滚动（default/main#637）：关着的遮罩和抽屉不留下全屏模糊合成层 */
import { readFileSync } from 'node:fs';
import { pathToFileURL } from 'node:url';
import { describe, expect, it } from 'vitest';

const css = readFileSync(new URL('./overlays.css', pathToFileURL(__filename)), 'utf8');

/** 从 start 起取一个花括号块（含外层的花括号） */
const block = (src: string, start: number) => {
  const open = src.indexOf('{', start);
  let depth = 0;
  for (let i = open; i < src.length; i++) {
    if (src[i] === '{') depth++;
    else if (src[i] === '}' && --depth === 0) return src.slice(open, i + 1);
  }
  throw new Error('花括号不配对');
};

const rule = (selector: string) => block(css, css.indexOf(selector));

describe('卡片详情关掉后不留模糊层', () => {
  it('遮罩关着时隐藏；开着、关着都只压暗、不模糊（default/main#752）', () => {
    const off = rule('.scrim {');
    expect(off).toMatch(/visibility: hidden/);
    expect(off).toMatch(/background: var\(--scrim\)/);
    expect(off).not.toMatch(/backdrop-filter/);
    expect(off).toMatch(/visibility 0s linear var\(--dur-3\)/);

    const on = rule('.scrim.on {');
    expect(on).toMatch(/visibility: visible/);
    expect(on).not.toMatch(/backdrop-filter/);
    expect(on).toMatch(/visibility 0s[;}]/);
  });

  it('命令面板、对话框的遮罩用同一个令牌，不模糊（default/main#752）', () => {
    for (const sel of ['.palette-wrap {', '.dialog-wrap {']) {
      expect(rule(sel)).toMatch(/background: var\(--scrim\)/);
      expect(rule(sel)).not.toMatch(/backdrop-filter/);
    }
  });

  it('抽屉关着时没有 backdrop-filter，打开才建模糊层', () => {
    expect(rule('.drawer {')).toMatch(/backdrop-filter: none/);

    const on = rule('.drawer.on {');
    expect(on).toMatch(/backdrop-filter: blur\(28px\) saturate\(1\.5\)/);
  });
});
