/* Agent tab 各节的标题：一块图标牌 + 名字。十节用同一个，标题才落在同一个位置、长一个样子 */
import type { ReactNode } from 'react';
import { Icon, type IconName } from '../Icon';

export function SecTitle({ icon, children }: { icon: IconName; children: ReactNode }) {
  return (
    <h2 className="ag-h">
      <span className="lx-tile" aria-hidden="true">
        <Icon name={icon} />
      </span>
      {children}
    </h2>
  );
}
