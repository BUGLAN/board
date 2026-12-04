/* ==========================================================================
   共用环境变量（board_core::envvars）：界面上用到的纯函数
   - 名字的规则（和服务端一致）、名字像密钥的默认标成密钥
   - 列表按名字分组：全局那项 + 各项目的覆盖
   - skills 声明要、哪里都还没配的（Hermes 的 required_environment_variables、OpenClaw 的 metadata.openclaw.requires.env，服务端解析好放在 SkillInfo.env）
   ========================================================================== */
import type { EnvVar, SkillInfo } from './types';

/** 系统变量：在这里改会让 shell、agent 找不到命令或用户目录（和服务端 envvars.rs 的 SYSTEM 一致） */
const SYSTEM = ['PATH', 'HOME', 'SHELL', 'USER', 'LOGNAME', 'PWD', 'TMPDIR', 'WSLENV', 'USERPROFILE', 'SYSTEMROOT', 'COMSPEC', 'PATHEXT'];

/** 名字不对时返回原因（和服务端 check_key 一致） */
export function envKeyError(key: string): string | null {
  if (!key) return '名字不能空';
  if (!/^[A-Za-z_][A-Za-z0-9_]*$/.test(key) || key.length > 128) return '名字只能用字母、数字、_，不能以数字开头';
  const up = key.toUpperCase();
  if (up === 'BOARD' || up.startsWith('BOARD_')) return 'BOARD、BOARD_ 开头的是 Board 自己用的';
  if (SYSTEM.includes(up)) return `${key} 是系统变量，不能在这里改`;
  return null;
}

/** 名字像密钥：新加时默认打开「密钥」（和服务端 skills::looks_secret 一致） */
export const looksSecret = (key: string) => /KEY|TOKEN|SECRET|PASSWORD|PASSWD|CREDENTIAL/i.test(key);

/** 显示的值：密钥只给末尾 4 位 */
export const envMask = (v: Pick<EnvVar, 'secret' | 'tail' | 'value'>) => (v.secret ? `••••${v.tail ?? ''}` : (v.value ?? ''));

export interface EnvDraft {
  key: string;
  project: string;
  value: string;
  secret: boolean;
}

/** 表单的校验：不对时返回原因。`editing` 是改已有的那项（密钥留空 = 保留原值） */
export function envError(d: EnvDraft, list: EnvVar[], editing: EnvVar | null): string | null {
  const bad = envKeyError(d.key);
  if (bad) return bad;
  if (!editing && list.some(x => x.key === d.key && x.project === d.project)) return d.project ? `这个项目里已经单独配了 ${d.key}：点它修改` : `已经有全局的 ${d.key} 了：点它修改`;
  if (!d.value && !(d.secret && editing?.secret)) return '值不能空';
  return null;
}

/** 一个名字一组：全局那项（可能没有）+ 各项目的覆盖。按名字排 */
export function groupEnv(list: EnvVar[]): { key: string; global: EnvVar | null; overrides: EnvVar[] }[] {
  const keys = [...new Set(list.map(x => x.key))].sort();
  return keys.map(key => ({ key, global: list.find(x => x.key === key && !x.project) ?? null, overrides: list.filter(x => x.key === key && x.project) }));
}

/** 哪些 skill 声明要这个变量 */
export const neededBy = (skills: SkillInfo[], key: string) => skills.filter(s => s.env?.some(e => e.name === key)).map(s => s.name);

/** skills 声明要、全局和任何项目里都还没配的：名字、是否像密钥、说明、哪些 skill 要 */
export function missingEnv(skills: SkillInfo[], list: EnvVar[]): { name: string; secret: boolean; help: string; skills: string[] }[] {
  const out: { name: string; secret: boolean; help: string; skills: string[] }[] = [];
  for (const s of skills) {
    for (const e of s.env ?? []) {
      if (list.some(x => x.key === e.name)) continue;
      const had = out.find(x => x.name === e.name);
      if (had) had.skills.push(s.name);
      else out.push({ name: e.name, secret: !!e.secret, help: e.help ?? '', skills: [s.name] });
    }
  }
  return out;
}

/** skill 对这个变量的说明（第一个声明它的、写了说明的） */
export const helpOf = (skills: SkillInfo[], key: string) => skills.flatMap(s => s.env ?? []).find(e => e.name === key && e.help)?.help ?? '';
