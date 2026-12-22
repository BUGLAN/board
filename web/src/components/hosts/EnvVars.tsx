/* ==========================================================================
   Agent tab「共用配置」组的环境变量一节（board_core::envvars）：派发时带给 agent 和它执行的命令
   - 一个名字一行：全局的值（密钥只写末尾 4 位）、哪些项目单独配了（胶囊，悬停看值）、哪些 skill 声明要它、修改全局那项；
     点一行展开每一项（全局、各项目）：值、更新时间和谁改的、修改、删掉，最下面「给某个项目单独配」
   - 最上面一条：skills 在 SKILL.md 里声明要、哪里都还没配的，点「填」直接加（只是提示，缺了派发照跑）
   - 添加 / 修改在居中弹窗里：名字、范围（全局 / 某个项目）、值和「密钥」开关；名字像密钥、skill 声明是密钥的默认打开
   保存、删除要等服务端：按钮转圈、禁用直到返回（optimistic(null, …)）；失败时表单留着，人填的不丢
   ========================================================================== */
import { useState } from 'react';
import { api } from '../../lib/api';
import { envError, envMask, groupEnv, helpOf, looksSecret, missingEnv, neededBy, type EnvDraft } from '../../lib/envvars';
import { since } from '../../lib/hosts';
import type { EnvVar, SkillInfo } from '../../lib/types';
import { cx } from '../../lib/util';
import { optimistic, useData } from '../../store/data';
import { confirm, toast, toastError } from '../../store/ui';
import { SecTitle } from '../agent/SecTitle';
import { EmptyState, Tip, useNow } from '../bits';
import { Icon } from '../Icon';
import { FormField, FormFoot, FormModal, FormSec } from './FormModal';
import { HowTip } from './SyncBits';
import { useRemoteList } from './useRemoteList';

const HOW =
  'board host 每次派发现取这个项目的，设在 agent 进程上，agent 执行的命令都能读到；不写进机器上的任何配置。机器的 shell 启动脚本里设了同名的，以这里为准。' +
  '密钥只存在服务端，派发日志里遮掉。dsh 会去掉名字像密钥的变量，它执行的命令拿不到。';

/** 正在编辑：draft 是表单，old 是改的那项（新加时为空） */
type Edit = { draft: EnvDraft; old: EnvVar | null };

export function EnvVarsSection() {
  const ws = useData(s => s.ws);
  const projects = ws?.projects ?? [];
  const nameOf = (key: string) => projects.find(p => p.key === key)?.name ?? key;
  const now = useNow(10000);
  const { list, err, refresh: load } = useRemoteList(() => api.envVars(), ws);
  const { list: skills } = useRemoteList(() => api.skills(), ws);
  const [open, setOpen] = useState<string | null>(null);
  const [edit, setEdit] = useState<Edit | null>(null);
  const [busy, setBusy] = useState<string | null>(null);
  const lib: SkillInfo[] = skills ?? [];

  const startNew = (key = '', project = '', secret?: boolean) => setEdit({ draft: { key, project, value: '', secret: secret ?? looksSecret(key) }, old: null });
  const startEdit = (v: EnvVar) => setEdit({ draft: { key: v.key, project: v.project, value: v.secret ? '' : (v.value ?? ''), secret: !!v.secret }, old: v });

  const save = async () => {
    if (!edit || !list) return;
    const d = edit.draft;
    if (envError(d, list, edit.old)) return;
    setBusy('save');
    try {
      await optimistic(null, () => api.putEnvVar({ key: d.key, project: d.project, value: d.value ? d.value : null, secret: d.secret }));
      setEdit(null);
      setOpen(d.key);
      await load();
      toast({ type: 'success', title: `已保存 ${d.key}`, text: '下一次派发起带上', duration: 2000 });
    } catch (e) {
      toastError(e);
    } finally {
      setBusy(null);
    }
  };

  const remove = async (v: EnvVar) => {
    const where = v.project ? `项目 ${nameOf(v.project)} 单独配的` : '全局的';
    const ok = await confirm({
      title: `删掉${where} ${v.key}？`,
      text: v.project ? '这个项目以后用全局的值（没有全局的就不带）。' : '以后派发都不带它；项目里单独配的不受影响。',
      ok: '删掉',
      icon: 'trash',
      tone: 'warn',
    });
    if (!ok) return;
    setBusy(`rm:${v.key}:${v.project}`);
    try {
      await optimistic(null, () => api.removeEnvVar(v.key, v.project));
      await load();
    } catch (e) {
      toastError(e);
    } finally {
      setBusy(null);
    }
  };

  const missing = list ? missingEnv(lib, list) : [];
  const groups = list ? groupEnv(list) : [];

  return (
    <section className="sc ag-panel lx-panel lx-beam">
      <div className="sc-head">
        <div>
          <SecTitle icon="braces">环境变量</SecTitle>
          <p>
            派发时带给 agent 和它执行的命令；项目里的同名变量覆盖全局的。 <HowTip tip={HOW} />
          </p>
        </div>
        <div className="sc-acts">
          <button className="btn sm" type="button" disabled={!list || !!busy || !!edit} onClick={() => startNew()}>
            <Icon name="plus" />
            添加
          </button>
        </div>
      </div>
      {err && <p className="hp-note lh-warn">取不到环境变量：{err}</p>}
      {!list && !err && <p className="hp-note">正在读取…</p>}
      {missing.length > 0 && (
        <div className="ev-miss" role="group" aria-label="skills 要、还没配的">
          <Icon name="alert" />
          <span>skills 要、还没配：</span>
          {missing.map(m => (
            <Tip key={m.name} text={`${m.skills.join('、')} 在 SKILL.md 里声明要它${m.help ? `：${m.help}` : ''}`}>
              <button type="button" className="ev-miss-i" disabled={!!busy || !!edit} onClick={() => startNew(m.name, '', m.secret || looksSecret(m.name))}>
                <code>{m.name}</code>
                <small>{m.skills.join('、')}</small>
                <b>填</b>
              </button>
            </Tip>
          ))}
        </div>
      )}
      {list && !groups.length && (
        <EmptyState
          icon={<Icon name="terminal" />}
          text="还没有环境变量"
          action={
            <button className="btn sm" type="button" disabled={!!busy} onClick={() => startNew()}>
              <Icon name="plus" />
              添加
            </button>
          }
        />
      )}
      {groups.length > 0 && (
        <div className="sy-list sy-env">
          {groups.map(g => {
            const on = open === g.key;
            const who = neededBy(lib, g.key);
            const rows = [...(g.global ? [g.global] : []), ...g.overrides];
            const free = projects.filter(p => !g.overrides.some(o => o.project === p.key));
            return (
              <div key={g.key} className={cx('sy-item', on && 'open')}>
                <div className="sy-row">
                  <button type="button" className="sy-toggle" aria-expanded={on} onClick={() => setOpen(on ? null : g.key)}>
                    <Icon name="chevRight" />
                    <b className="ev-key">{g.key}</b>
                  </button>
                  <span className="ev-cell">{g.global ? <EnvValue v={g.global} /> : <span className="ev-none">全局没配</span>}</span>
                  <span className="ev-chips">
                    {g.overrides.map(o => (
                      <Tip key={o.project} text={`项目 ${nameOf(o.project)} 用自己的：${envMask(o)}`}>
                        <span className="ev-chip over">
                          <Icon name="folder" />
                          {nameOf(o.project)}
                        </span>
                      </Tip>
                    ))}
                  </span>
                  <span className="ev-chips">
                    {who.length ? (
                      who.map(n => (
                        <span key={n} className="ev-chip">
                          <Icon name="file" />
                          {n}
                        </span>
                      ))
                    ) : (
                      <span className="ev-none">没有 skill 声明</span>
                    )}
                  </span>
                  <span className="sy-acts">
                    <Tip text={g.global ? '修改全局的值' : '配一个全局的值'}>
                      <button
                        className="icon-btn sm"
                        type="button"
                        aria-label={`修改 ${g.key}`}
                        data-tip-align="end"
                        disabled={!!busy || !!edit}
                        onClick={() => (g.global ? startEdit(g.global) : startNew(g.key, '', rows[0]?.secret))}
                      >
                        <Icon name="edit" />
                      </button>
                    </Tip>
                  </span>
                </div>
                {on && (
                  <div className="sy-detail ev-detail">
                    {rows.map(v => (
                      <div key={v.project} className="ev-line">
                        <span className="ev-scope">{v.project ? `项目 ${nameOf(v.project)}` : '全局'}</span>
                        <EnvValue v={v} />
                        <span className="ev-meta">
                          {since(v.updatedAt, now)}更新{v.by ? ` · ${v.by}` : ''}
                        </span>
                        <span className="ev-acts">
                          <button className="act hp-link" type="button" disabled={!!busy || !!edit} onClick={() => startEdit(v)}>
                            修改
                          </button>
                          <button className={cx('act hp-link', busy === `rm:${v.key}:${v.project}` && 'is-busy')} type="button" disabled={!!busy || !!edit} onClick={() => void remove(v)}>
                            删掉
                          </button>
                        </span>
                      </div>
                    ))}
                    {free.length > 0 && (
                      <div className="ev-foot">
                        <button className="act hp-link" type="button" disabled={!!busy || !!edit} onClick={() => startNew(g.key, free[0].key, rows[0]?.secret)}>
                          <Icon name="plus" />
                          给某个项目单独配
                        </button>
                      </div>
                    )}
                  </div>
                )}
              </div>
            );
          })}
        </div>
      )}
      {edit && list && (
        <EnvForm
          edit={edit}
          list={list}
          skills={lib}
          projects={projects.map(p => ({ key: p.key, name: p.name }))}
          busy={busy === 'save'}
          onChange={draft => setEdit({ ...edit, draft })}
          onSave={() => void save()}
          onCancel={() => setEdit(null)}
        />
      )}
    </section>
  );
}

function EnvValue({ v }: { v: EnvVar }) {
  return (
    <code className={cx('ev-val', v.secret && 'sec')} title={v.secret ? '密钥：只显示末尾 4 位' : (v.value ?? '')}>
      {envMask(v)}
      {v.secret && <Icon name="lock" />}
    </code>
  );
}

/** 添加 / 修改：名字和范围（修改时不能改）、值和「密钥」开关；点保存先在界面上校验（和服务端一致） */
function EnvForm({
  edit,
  list,
  skills,
  projects,
  busy,
  onChange,
  onSave,
  onCancel,
}: {
  edit: Edit;
  list: EnvVar[];
  skills: SkillInfo[];
  projects: { key: string; name: string }[];
  busy: boolean;
  onChange: (d: EnvDraft) => void;
  onSave: () => void;
  onCancel: () => void;
}) {
  const [tried, setTried] = useState(false);
  const { draft: d, old } = edit;
  const why = envError(d, list, old);
  const who = neededBy(skills, d.key);
  const help = helpOf(skills, d.key);
  const scopeName = d.project ? `项目 ${projects.find(p => p.key === d.project)?.name ?? d.project}` : '全局';
  return (
    <FormModal
      title={old ? `修改 ${d.key}（${scopeName}）` : '添加环境变量'}
      onCancel={onCancel}
      foot={
        <FormFoot
          why={why}
          tried={tried}
          busy={busy}
          onCancel={onCancel}
          note={who.length ? `${who.join('、')} 声明要它` : undefined}
          onSave={() => {
            setTried(true);
            if (!why) onSave();
          }}
        />
      }
    >
      <FormSec title="变量">
        <div className="fm-fields">
          <FormField label="名字" hint={old ? '名字不能改' : help || '字母、数字、_，不以数字开头'}>
            <input
              className="input mono"
              value={d.key}
              disabled={!!old}
              placeholder="FOO_TOKEN"
              spellCheck={false}
              autoComplete="off"
              onChange={e => {
                const key = e.target.value.trim();
                // 还没填值时跟着名字猜要不要标成密钥：名字像密钥、或 skill 声明它是密钥
                const declared = skills.flatMap(s => s.env ?? []).find(x => x.name === key);
                onChange({ ...d, key, secret: d.value ? d.secret : looksSecret(key) || !!declared?.secret });
              }}
            />
          </FormField>
          <FormField label="范围" hint={old ? '范围不能改' : d.project ? '这个项目用它，不用全局的' : '所有项目；项目里单独配的优先'}>
            <select className="input" value={d.project} disabled={!!old} onChange={e => onChange({ ...d, project: e.target.value })}>
              <option value="">全局（所有项目）</option>
              {projects.map(p => (
                <option key={p.key} value={p.key}>
                  只给项目 {p.name}
                </option>
              ))}
            </select>
          </FormField>
        </div>
        <div className="fm-var ev-one">
          <input
            className="input mono"
            type={d.secret ? 'password' : 'text'}
            value={d.value}
            placeholder={d.secret && old?.secret ? `${envMask(old)}，不改就留空` : '值'}
            spellCheck={false}
            autoComplete="off"
            aria-label="值"
            onChange={e => onChange({ ...d, value: e.target.value })}
          />
          <Tip text="密钥：只存在服务端，界面上只显示末尾 4 位，派发日志里遮掉">
            <button type="button" className={cx('fm-secret', d.secret && 'on')} aria-pressed={d.secret} onClick={() => onChange({ ...d, secret: !d.secret })}>
              <Icon name="lock" />
              密钥
            </button>
          </Tip>
        </div>
      </FormSec>
    </FormModal>
  );
}
