import { describe, expect, it } from 'vitest';
import { contrast, DARK_FG, labelVars, readableOn } from './contrast';
import { LABEL_COLORS } from './schema';

describe('彩色底上的字色（default/main#750）', () => {
  it('黄色、青色这类亮色上是深色字，深蓝、深紫上是白字', () => {
    expect(readableOn('#EAB308')).toBe(DARK_FG);
    expect(readableOn('#14B8A6')).toBe(DARK_FG);
    expect(readableOn('#1E3A8A')).toBe('#fff');
    expect(readableOn('#4C1D95')).toBe('#fff');
  });

  it('黄色、青色上选出来的字色对比度 ≥ 4.5:1；预设标签色都选到了两种里对比度高的那个', () => {
    for (const c of ['#EAB308', '#14B8A6']) expect(contrast(c, readableOn(c)), c).toBeGreaterThanOrEqual(4.5);
    for (const c of LABEL_COLORS) {
      const fg = readableOn(c) === '#fff' ? '#ffffff' : DARK_FG;
      const other = fg === DARK_FG ? '#ffffff' : DARK_FG;
      expect(contrast(c, fg), c).toBeGreaterThanOrEqual(contrast(c, other));
    }
  });

  it('认不出的颜色用白字；labelVars 同时给 --lc 和 --lc-fg', () => {
    expect(readableOn('var(--x)')).toBe('#fff');
    expect(labelVars('#EAB308')).toEqual({ '--lc': '#EAB308', '--lc-fg': DARK_FG });
  });
});
