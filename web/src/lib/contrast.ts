/* 彩色底上的字色（default/main#750）：白字和深色字里选对比度高的那个。
   项目颜色（App 的 --brand-fg）、选中的标签（--lc-fg）都用它 */

/** 深色字：和 tokens.css 里 --brand-fg 的深色一致 */
export const DARK_FG = '#18181A';

/** 相对亮度（WCAG）；不是 #rrggbb（六位）时返回 null */
export function luminance(hex: string): number | null {
  if (!/^#[0-9a-f]{6}$/i.test(hex)) return null;
  const [r, g, b] = [1, 3, 5].map(i => {
    const v = parseInt(hex.slice(i, i + 2), 16) / 255;
    return v <= 0.03928 ? v / 12.92 : ((v + 0.055) / 1.055) ** 2.4;
  });
  return 0.2126 * r + 0.7152 * g + 0.0722 * b;
}

/** 两个颜色的对比度（WCAG），1 ~ 21 */
export function contrast(a: string, b: string): number {
  const la = luminance(a) ?? 0;
  const lb = luminance(b) ?? 0;
  const [hi, lo] = la > lb ? [la, lb] : [lb, la];
  return (hi + 0.05) / (lo + 0.05);
}

/** 这个底色上写白字还是深色字：选对比度高的；认不出的颜色用白字 */
export function readableOn(bg: string): string {
  if (luminance(bg) == null) return '#fff';
  return contrast(bg, '#ffffff') >= contrast(bg, DARK_FG) ? '#fff' : DARK_FG;
}

/** 标签色的 CSS 变量：--lc 是标签色，--lc-fg 是写在实心标签色上的字色 */
export const labelVars = (color: string) => ({ '--lc': color, '--lc-fg': readableOn(color) }) as Record<string, string>;
