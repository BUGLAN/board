/* ==========================================================================
   「共用配置」的 MCP 服务器一节（PRD §10.16「共用配置」）
   - 一个服务器一行：名称、类型、命令和参数（或地址）、同步给谁（agent 图标）、各台机器的胶囊（一台一个，合成这台机器上各 agent 的状态）、修改、删除；
     点一行展开环境变量 / 请求头（密钥只写末尾 4 位）；版本太旧、不按请求同步的机器在列表下面一句话说完
   - 添加 / 修改在居中弹窗里：名称、类型（本地命令 stdio：命令、参数、环境变量；远程 HTTP：地址、请求头）、同步给（所有支持的 agent / 只给哪几个）。
     值可以标成「密钥」：保存后只显示末尾 4 位，修改时留空保留原值
   - 桌面端「从本机导入」：读出这台电脑上各 agent 已经配好的，勾选后加进来（名字像密钥的值标成密钥）
   保存、删除、导入要等服务端：按钮转圈、禁用直到返回（optimistic(null, …)）；失败时表单留着，人填的不丢
   ========================================================================== */
import { useState } from 'react';
import { api } from '../../lib/api';
import { since } from '../../lib/hosts';
import { useAgentMeta } from '../../lib/agentMeta';
import { blankMcp, maskOf, mcpError, toSave } from '../../lib/mcp';
import { mcpSync } from '../../lib/syncPills';
import { localMcp, shell } from '../../lib/platform';
import type { HostInfo, McpServer, McpVar } from '../../lib/types';
import { cx } from '../../lib/util';
import { optimistic, useData } from '../../store/data';
import { confirm, toast, toastError } from '../../store/ui';
import { SecTitle } from '../agent/SecTitle';
import { EmptyState, Tip, useNow } from '../bits';
import { Icon } from '../Icon';
import { AgentIcon } from './bits';
import { ChipInput } from './ChipInput';
import { FormField, FormFoot, FormModal, FormSec, FormTile } from './FormModal';
import { HostSyncPills, HowTip, OldHostsNote } from './SyncBits';
import { useRemoteList } from './useRemoteList';

/** 支持 MCP 同步的内置 agent、不支持的，和它们的名称（内置 agent 的说明，agentMeta.ts；取到服务端的就换上） */
function useMcpAgents() {
  const list = useAgentMeta(x => x.list);
  const nameOf = (id: string) => list.find(m => m.id === id)?.name ?? id;
  return { mcp: list.filter(m => m.mcp).map(m => m.id), off: list.filter(m => !m.mcp).map(m => m.id), nameOf };
}

export function McpSection({ hosts }: { hosts: HostInfo[] }) {
  const { mcp, nameOf } = useMcpAgents();
  const ws = useData(s => s.ws);
  const now = useNow(10000);
  const { list, err, refresh: load } = useRemoteList(() => api.mcp(), ws);
  const [open, setOpen] = useState<string | null>(null);
  // 正在编辑的：null 没有；name 为空串是新加
  const [edit, setEdit] = useState<{ s: McpServer; editing: boolean } | null>(null);
  const [busy, setBusy] = useState<string | null>(null);
  const [importing, setImporting] = useState<{ agent: string; server: McpServer; on: boolean }[] | null>(null);
  const save = async () => {
    if (!edit || !list) return;
    const why = mcpError(edit.s, list.map(x => x.name), edit.editing);
    if (why) {
      toast({ type: 'error', title: '没有保存', text: why });
      return;
    }
    setBusy('save');
    try {
      const out = await optimistic(null, () => api.putMcp(toSave(edit.s)));
      setEdit(null);
      setOpen(out.name);
      await load();
      toast({ type: 'success', title: `已保存 ${out.name}`, text: '在线的机器马上同步', duration: 2000 });
    } catch (e) {
      toastError(e);
    } finally {
      setBusy(null);
    }
  };
  const remove = async (s: McpServer) => {
    const ok = await confirm({
      title: `删掉 MCP 服务器 ${s.name}？`,
      text: '各台机器上由同步加进 agent 配置的这一项会被删掉；agent 里用户自己加的不受影响。',
      ok: '删掉',
      icon: 'trash',
      tone: 'warn',
    });
    if (!ok) return;
    setBusy(`rm:${s.name}`);
    try {
      await optimistic(null, () => api.removeMcp(s.name));
      await load();
    } catch (e) {
      toastError(e);
    } finally {
      setBusy(null);
    }
  };
  const startImport = async () => {
    setBusy('scan');
    try {
      const found = await localMcp();
      if (!found) {
        toast({ type: 'info', title: '这个版本的桌面端不能导入', text: '更新桌面端后再试' });
        return;
      }
      if (!found.length) {
        toast({ type: 'info', title: '这台电脑上没找到 MCP 服务器', text: '看的是 Claude Code、Codex 的用户级配置' });
        return;
      }
      const have = new Set(list?.map(x => x.name));
      setImporting(found.map(f => ({ ...f, on: !have.has(f.server.name) })));
    } finally {
      setBusy(null);
    }
  };
  const doImport = async () => {
    if (!importing) return;
    const pick = importing.filter(x => x.on);
    // 同名的只导第一个
    const seen = new Set<string>();
    setBusy('import');
    let n = 0;
    try {
      for (const p of pick) {
        if (seen.has(p.server.name)) continue;
        seen.add(p.server.name);
        await optimistic(null, () => api.putMcp(toSave({ ...p.server, agents: [] })));
        n++;
      }
      setImporting(null);
      await load();
      toast({ type: 'success', title: `导入了 ${n} 个 MCP 服务器`, text: '密钥只显示末尾 4 位；在线的机器马上同步', duration: 2400 });
    } catch (e) {
      toastError(e);
      await load();
    } finally {
      setBusy(null);
    }
  };

  const old = hosts.filter(h => !h.sync?.able);
  const startEdit = (s: McpServer) => setEdit({ s: { ...s, env: s.env.map(v => ({ ...v, value: v.secret ? '' : v.value })), headers: s.headers.map(v => ({ ...v, value: v.secret ? '' : v.value })) }, editing: true });

  return (
    <section className="sc sc-mcp ag-panel lx-panel lx-beam">
      <div className="sc-head">
        <div>
          <SecTitle icon="bolt">MCP 服务器</SecTitle>
          <p>
            机器选了「用服务器的」，board host 把这里的 MCP 服务器写进 Claude Code、Codex 的用户级配置（dsh 不支持）。{' '}
            <HowTip tip="agent 里已有同名的换成这里的，原来的值存进 ~/.board/host/ 下的备份文件。值可以标成密钥：只存在服务端，界面上只显示末尾 4 位，完整值只发给 board host。" />
          </p>
        </div>
        <div className="sc-acts">
          {shell === 'desktop' && (
            <Tip text="读出这台电脑上各 agent 已经配好的 MCP 服务器，勾选后加进来">
              <button className={cx('btn sm', busy === 'scan' && 'is-busy')} type="button" disabled={!!busy} onClick={() => void startImport()} data-tip-align="end">
                <Icon name="download" />
                从本机导入
              </button>
            </Tip>
          )}
          <button className="btn sm" type="button" disabled={!!busy || !!edit} onClick={() => setEdit({ s: blankMcp(), editing: false })}>
            <Icon name="plus" />
            添加
          </button>
        </div>
      </div>
      {err && <p className="hp-note lh-warn">取不到 MCP 配置：{err}</p>}
      {edit && (
        <McpForm value={edit.s} editing={edit.editing} busy={busy === 'save'} existing={list?.map(x => x.name) ?? []} onChange={s => setEdit({ ...edit, s })} onSave={() => void save()} onCancel={() => setEdit(null)} />
      )}
      {importing && (
        <div className="sc-import">
          <b>这台电脑上找到 {importing.length} 个</b>
          {importing.map((f, i) => (
            <label key={`${f.agent}:${f.server.name}`} className="sc-import-row">
              <input type="checkbox" checked={f.on} onChange={e => setImporting(importing.map((x, j) => (j === i ? { ...x, on: e.currentTarget.checked } : x)))} />
              <AgentIcon id={f.agent} />
              <b>{f.server.name}</b>
              <code>{f.server.kind === 'http' ? f.server.url : [f.server.command, ...f.server.args].join(' ')}</code>
              {list?.some(x => x.name === f.server.name) && <em>共用配置里已有同名：会换成这个</em>}
              {[...f.server.env, ...f.server.headers].some(v => v.secret) && <em>密钥：{[...f.server.env, ...f.server.headers].filter(v => v.secret).map(v => v.key).join('、')}</em>}
            </label>
          ))}
          <div className="lh-actions">
            <button className="btn sm ghost" type="button" disabled={busy === 'import'} onClick={() => setImporting(null)}>
              取消
            </button>
            <button className={cx('btn sm brand', busy === 'import' && 'is-busy')} type="button" disabled={!!busy || !importing.some(x => x.on)} onClick={() => void doImport()}>
              导入所选
            </button>
          </div>
        </div>
      )}
      {!list && !err && <p className="hp-note">正在读取…</p>}
      {list && !list.length && !edit && (
        <EmptyState
          icon={<Icon name="terminal" />}
          text="还没有 MCP 服务器"
          action={
            <button className="btn sm" type="button" disabled={!!busy} onClick={() => setEdit({ s: blankMcp(), editing: false })}>
              <Icon name="plus" />
              添加
            </button>
          }
        />
      )}
      {list && list.length > 0 && (
        <div className="sy-list sy-mcp">
          {list.map(s => {
            const sync = mcpSync(hosts, s, now);
            const on = open === s.name;
            const vars = [...s.env, ...s.headers];
            const cmd = s.kind === 'http' ? s.url : [s.command, ...s.args].join(' ');
            return (
              <div key={s.name} className={cx('sy-item', on && 'open')}>
                <div className="sy-row">
                  <button type="button" className="sy-toggle" aria-expanded={on} onClick={() => setOpen(on ? null : s.name)}>
                    <Icon name="chevRight" />
                    <b>{s.name}</b>
                    <span className="sc-fixed">{s.kind === 'http' ? 'HTTP' : 'stdio'}</span>
                  </button>
                  <code className="sy-cmd" title={cmd}>
                    {cmd}
                  </code>
                  <Tip text={s.agents.length ? `只同步给 ${s.agents.map(nameOf).join('、')}` : `同步给所有支持的 agent（${mcp.map(nameOf).join('、')}）`}>
                    <span className="sy-who">
                      {(s.agents.length ? s.agents : mcp).map(a => (
                        <AgentIcon key={a} id={a} />
                      ))}
                    </span>
                  </Tip>
                  <HostSyncPills list={sync} />
                  <span className="sy-acts">
                    <Tip text="修改">
                      <button className="icon-btn sm" type="button" aria-label={`修改 ${s.name}`} disabled={!!busy || !!edit} onClick={() => startEdit(s)}>
                        <Icon name="edit" />
                      </button>
                    </Tip>
                    <Tip text="删掉">
                      <button className={cx('icon-btn sm rm', busy === `rm:${s.name}` && 'is-busy')} type="button" aria-label={`删掉 ${s.name}`} data-tip-align="end" disabled={!!busy} onClick={() => void remove(s)}>
                        <Icon name="trash" />
                      </button>
                    </Tip>
                  </span>
                </div>
                {on && (
                  <div className="sy-detail">
                    {s.updatedAt ? (
                      <p className="sy-upd">
                        {since(s.updatedAt, now)}更新{s.by ? ` · ${s.by}` : ''}
                      </p>
                    ) : null}
                    {vars.length > 0 && (
                      <div className="sy-vars">
                        <span>{s.kind === 'http' ? '请求头' : '环境变量'}</span>
                        {vars.map(v => (
                          <code key={v.key}>
                            {v.key}={v.secret ? <em>{maskOf(v)}</em> : v.value}
                            {v.secret && <Icon name="lock" />}
                          </code>
                        ))}
                      </div>
                    )}
                  </div>
                )}
              </div>
            );
          })}
        </div>
      )}
      <OldHostsNote hosts={old} what=" MCP" />
    </section>
  );
}

/** 添加 / 修改：居中弹窗，和模型供应商的表单同一种样子——类型（两块磁贴）、连接（名称；本地命令是命令 + 参数胶囊 + 整条命令的预览，远程 HTTP 是地址）、
 *  环境变量 / 请求头（名字 = 值，「密钥」开关）、同步给（Claude Code、Codex 各一块，全选 = 所有支持的）；底部写会写进哪些 agent。点保存先在界面上校验 */
function McpForm({ value: s, editing, busy, existing, onChange, onSave, onCancel }: { value: McpServer; editing: boolean; busy: boolean; existing: string[]; onChange: (s: McpServer) => void; onSave: () => void; onCancel: () => void }) {
  const [tried, setTried] = useState(false);
  const field = s.kind === 'stdio' ? 'env' : 'headers';
  const vars = s[field];
  const setVars = (vs: McpVar[]) => onChange({ ...s, [field]: vs });
  const why = mcpError(s, existing, editing);
  // 同步给：空 = 所有支持的；全选了也存成空
  const { mcp, off, nameOf } = useMcpAgents();
  const sel: string[] = s.agents.length ? s.agents : mcp;
  const flip = (a: string) => {
    const next = sel.includes(a) ? sel.filter(x => x !== a) : [...sel, a];
    if (!next.length) return;
    onChange({ ...s, agents: next.length === mcp.length ? [] : mcp.filter(x => next.includes(x)) });
  };
  return (
    <FormModal
      title={editing ? `修改 ${s.name}` : '添加 MCP 服务器'}
      onCancel={onCancel}
      foot={
        <FormFoot
          why={why}
          tried={tried}
          busy={busy}
          onCancel={onCancel}
          onSave={() => {
            setTried(true);
            if (!why) onSave();
          }}
          agentsLabel="会写进"
          agents={[...mcp.map(a => ({ id: a, on: sel.includes(a), tip: sel.includes(a) ? `写进 ${nameOf(a)} 的用户级配置` : `不给 ${nameOf(a)}` })), ...off.map(a => ({ id: a, on: false, tip: `${nameOf(a)} 不支持 MCP 同步` }))]}
        />
      }
    >
      <FormSec title="类型">
        <div className="fm-tiles two">
          <FormTile on={s.kind === 'stdio'} mark={<Icon name="terminal" />} title="本地命令（stdio）" desc="每台机器上启动一个命令，例如 npx、uvx" onClick={() => onChange({ ...s, kind: 'stdio' })} />
          <FormTile on={s.kind === 'http'} mark={<Icon name="target" />} title="远程 HTTP" desc="连一个 MCP 地址，可以带请求头" onClick={() => onChange({ ...s, kind: 'http' })} />
        </div>
      </FormSec>
      <FormSec title="连接">
        <div className="fm-fields">
          <FormField label="名称" hint={editing ? '名称不能改' : '字母、数字、_、-；agent 配置里用它'}>
            <input className="input mono" value={s.name} disabled={editing} placeholder="github" spellCheck={false} autoComplete="off" onChange={e => onChange({ ...s, name: e.target.value.trim() })} />
          </FormField>
          {s.kind === 'stdio' ? (
            <FormField label="命令">
              <input className="input mono" value={s.command} placeholder="npx" spellCheck={false} onChange={e => onChange({ ...s, command: e.target.value })} />
            </FormField>
          ) : (
            <FormField label="地址">
              <input className="input mono" value={s.url} placeholder="https://example.com/mcp" spellCheck={false} onChange={e => onChange({ ...s, url: e.target.value })} />
            </FormField>
          )}
        </div>
        {s.kind === 'stdio' && (
          <div className="fm-field">
            <span>参数</span>
            <ChipInput value={s.args} allowSpace onChange={args => onChange({ ...s, args })} placeholder="一个参数一个，回车加，例如 -y、@modelcontextprotocol/server-github" label="参数" />
            {(s.command || s.args.length > 0) && (
              <code className="fm-preview" title="board host 会这样启动它">
                {[s.command, ...s.args.map(a => (/\s/.test(a) ? `"${a}"` : a))].filter(Boolean).join(' ')}
              </code>
            )}
          </div>
        )}
      </FormSec>
      <FormSec
        title={s.kind === 'stdio' ? '环境变量' : '请求头'}
        hint="值可以标成密钥：只存在服务端，界面上只显示末尾 4 位"
        act={
          <button className="act hp-link" type="button" onClick={() => setVars([...vars, { key: '', value: '', secret: false }])}>
            <Icon name="plus" />
            加一个
          </button>
        }
      >
        {vars.length ? (
          <div className="fm-vars">
            {vars.map((v, i) => (
              <div className="fm-var" key={i}>
                <input className="input mono" value={v.key} placeholder={s.kind === 'stdio' ? 'GITHUB_TOKEN' : 'Authorization'} spellCheck={false} aria-label="名字" onChange={e => setVars(vars.map((x, j) => (j === i ? { ...x, key: e.target.value } : x)))} />
                <span className="fm-eq">=</span>
                <input
                  className="input mono"
                  type={v.secret ? 'password' : 'text'}
                  value={v.value ?? ''}
                  placeholder={v.secret && v.tail != null ? `${maskOf(v)}，不改就留空` : '值'}
                  spellCheck={false}
                  autoComplete="off"
                  aria-label="值"
                  onChange={e => setVars(vars.map((x, j) => (j === i ? { ...x, value: e.target.value } : x)))}
                />
                <Tip text="密钥：只存在服务端，界面上只显示末尾 4 位，完整值只发给 board host">
                  <button
                    type="button"
                    className={cx('fm-secret', v.secret && 'on')}
                    aria-pressed={!!v.secret}
                    onClick={() => setVars(vars.map((x, j) => (j === i ? { ...x, secret: !x.secret } : x)))}
                  >
                    <Icon name="lock" />
                    密钥
                  </button>
                </Tip>
                <button className="icon-btn sm" type="button" aria-label="去掉这一行" onClick={() => setVars(vars.filter((_, j) => j !== i))}>
                  <Icon name="close" />
                </button>
              </div>
            ))}
          </div>
        ) : (
          <p className="fm-empty">没有：点右边「加一个」</p>
        )}
      </FormSec>
      <FormSec title="同步给" hint={`都选上 = 所有支持的 agent${off.length ? `（${off.join('、')} 不支持）` : ''}`}>
        <div className="fm-tiles three">
          {mcp.map(a => (
            <FormTile key={a} on={sel.includes(a)} mark={<AgentIcon id={a} />} title={nameOf(a)} desc={sel.includes(a) ? '写进它的用户级配置' : '不给它'} onClick={() => flip(a)} />
          ))}
        </div>
      </FormSec>
    </FormModal>
  );
}
