/* 鼠标那束光打在面板上（样式在 styles/lit.css 的 .lx-beam）：把鼠标在面板里的位置写进 --bx / --by。
   由背景的 Atmosphere（App.tsx）每帧调一次，全界面只有一个 pointermove 监听 */

/** over 是鼠标下面的元素：找到它所在的面板（可以套着：面板里的小面板），各自写位置 */
export function aimBeam(over: EventTarget | null, x: number, y: number) {
  let el = over instanceof Element ? over.closest<HTMLElement>('.lx-beam') : null;
  while (el) {
    const r = el.getBoundingClientRect();
    el.style.setProperty('--bx', `${Math.round(x - r.left)}px`);
    el.style.setProperty('--by', `${Math.round(y - r.top)}px`);
    el = el.parentElement?.closest<HTMLElement>('.lx-beam') ?? null;
  }
}
