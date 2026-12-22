/* 白板页头「提示词」旁边的「可视化」按钮，和它开没开着（default/main#775）。
   和像素办公室本身分开放：办公室按需加载（OfficeView），没打开时不进白板页的包 */
import { create } from 'zustand';
import { cx, pref } from '../../lib/util';
import { Icon } from '../Icon';

/** 开没开着记在本机：刷新、下次打开还是上次的样子 */
export const useOffice = create<{ on: boolean }>(() => ({ on: pref.get('office', false) }));

export const toggleOffice = () => {
  const on = !useOffice.getState().on;
  pref.set('office', on || null);
  useOffice.setState({ on });
};

export function OfficeButton() {
  const on = useOffice(s => s.on);
  return (
    <button className={cx('btn office-btn', on && 'on')} type="button" aria-pressed={on} onClick={toggleOffice}>
      <Icon name="office" />
      可视化
    </button>
  );
}
