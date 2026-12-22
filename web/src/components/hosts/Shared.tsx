/* ==========================================================================
   Agent tab「共用配置」组的 skills 一节（PRD §10.16）：skills 共用库
   - 一个 skill 一行：名称、版本前 7 位、来源和更新时间（board-skills 写「随服务端版本」）、文件数和大小、各台机器的胶囊（一台一个：
     不改 / 正在写入 / 已写入 / 失败，悬停看原因，点了打开那台机器）、删除（board-skills 不能删）
   - 机器在详情「设置」里选 skills 用服务器的还是不改；版本太旧、不按请求同步的机器在列表下面一句话说完
   - 「从机器导入」：选一台机器，列出它各 agent 目录里自己放的 skill，勾选后那台机器的 board host 把它们传进库（SkillImport.tsx）；
     同名的换成新版本，选了「用服务器的」机器马上同步。命令行也能传：board skills push <目录>
   删除要等服务端记下：按钮转圈、禁用直到返回（optimistic(null, …)）；同步的进展按机器上报画
   ========================================================================== */
import { useState } from 'react';
import { api } from '../../lib/api';
import { since } from '../../lib/hosts';
import { skillSync } from '../../lib/syncPills';
import type { HostInfo, SkillInfo } from '../../lib/types';
import { cx } from '../../lib/util';
import { optimistic, useData } from '../../store/data';
import { confirm, toastError } from '../../store/ui';
import { SecTitle } from '../agent/SecTitle';
import { Tip, useNow } from '../bits';
import { Icon } from '../Icon';
import { SkillImportModal } from './SkillImport';
import { HostSyncPills, HowTip, OldHostsNote } from './SyncBits';
import { useRemoteList } from './useRemoteList';

const kb = (n: number) => (n < 1024 ? `${n} B` : n < 1024 * 1024 ? `${Math.ceil(n / 1024)} KB` : `${(n / 1024 / 1024).toFixed(1)} MB`);

export function SharedConfig({ hosts }: { hosts: HostInfo[] }) {
  const ws = useData(s => s.ws);
  const now = useNow(10000);
  const { list: lib, err, refresh: load } = useRemoteList(() => api.skills(), ws);
  const [busy, setBusy] = useState<string | null>(null);
  const [importing, setImporting] = useState(false);
  const remove = async (s: SkillInfo) => {
    const ok = await confirm({
      title: `从库里删掉 ${s.name}？`,
      text: '各台机器上由同步装的那份会被删掉；本机自己放的同名 skill 不受影响。',
      ok: '删掉',
      icon: 'trash',
      tone: 'warn',
    });
    if (!ok) return;
    setBusy(`rm:${s.name}`);
    try {
      await optimistic(null, () => api.removeSkill(s.name));
      await load();
    } catch (e) {
      toastError(e);
    } finally {
      setBusy(null);
    }
  };

  const old = hosts.filter(h => !h.sync?.able);

  return (
    <section className="sc ag-panel lx-panel lx-beam">
      <div className="sc-head">
        <div>
          <SecTitle icon="file">skills</SecTitle>
          <p>
            机器选了「用服务器的」，board host 把这里的 skill 装到它找到的每个 agent 的 skill 目录；board-skills 不管选哪个都装。{' '}
            <HowTip tip="装到 ~/.agents/skills、~/.claude/skills、$CODEX_HOME/skills，WSL 里的也装。本机有同名的、不是 Board 装的，换成库里的，旧的挪进 ~/.board/host/skills-backup/；软链接（开发中的 skill）不碰。命令行：board skills push <目录>" />
          </p>
        </div>
        <div className="sc-acts">
          <Tip text="选一台机器，把它各 agent 目录里自己放的 skill 放进共用库">
            <button className="btn sm" type="button" disabled={!lib} onClick={() => setImporting(true)} data-tip-align="end">
              <Icon name="download" />
              从机器导入
            </button>
          </Tip>
        </div>
      </div>
      {err && <p className="hp-note lh-warn">取不到 skills 库：{err}</p>}
      {!lib && !err && <p className="hp-note">正在读取…</p>}
      {lib && (
        <div className="sy-list">
          {lib.map(s => {
            const list = skillSync(hosts, s, now);
            return (
              <div key={s.name} className="sy-item">
                <div className="sy-row">
                  <span className="sy-toggle">
                    <b>{s.name}</b>
                    <code title={s.version}>{s.version.slice(0, 7)}</code>
                  </span>
                  <span className="sy-meta">
                    {s.builtin ? '随服务端版本' : `${s.source}${s.by && s.by !== s.source ? `（${s.by}）` : ''} · ${since(s.updatedAt, now)}`} · {s.files} 个文件 · {kb(s.size)}
                  </span>
                  <HostSyncPills list={list} />
                  <span className="sy-acts">
                    {!s.builtin && (
                      <Tip text="从库里删掉">
                        <button
                          className={cx('icon-btn sm rm', busy === `rm:${s.name}` && 'is-busy')}
                          type="button"
                          aria-label={`删掉 ${s.name}`}
                          data-tip-align="end"
                          disabled={!!busy}
                          onClick={() => void remove(s)}
                        >
                          <Icon name="trash" />
                        </button>
                      </Tip>
                    )}
                  </span>
                </div>
              </div>
            );
          })}
        </div>
      )}
      {lib && lib.length === 1 && <p className="hp-note sy-after">除了 board-skills 还没有别的：点「从机器导入」，把某台机器上已经在用的 skill 放进来，每台机器都会装上。</p>}
      <OldHostsNote hosts={old} what=" skills" />
      {importing && lib && (
        <SkillImportModal
          hosts={hosts}
          lib={lib}
          onClose={() => {
            setImporting(false);
            void load();
          }}
        />
      )}
    </section>
  );
}
