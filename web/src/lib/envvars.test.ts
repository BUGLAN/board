import { describe, expect, it } from 'vitest';
import { envError, envKeyError, envMask, groupEnv, looksSecret, missingEnv, neededBy } from './envvars';
import type { EnvVar, SkillInfo } from './types';

const v = (key: string, project = '', x: Partial<EnvVar> = {}): EnvVar => ({ key, project, value: 'v', secret: false, updatedAt: 1, by: 'buglan', ...x });
const skill = (name: string, env: SkillInfo['env']): SkillInfo => ({ name, version: 'abc', size: 1, files: 1, updatedAt: 1, by: 'b', source: 'mbp', env });

describe('共用环境变量', () => {
  it('名字的规则和服务端一致', () => {
    expect(envKeyError('FOO_TOKEN')).toBeNull();
    expect(envKeyError('_x1')).toBeNull();
    expect(envKeyError('')).toBe('名字不能空');
    for (const bad of ['1FOO', 'FOO-BAR', 'FOO BAR', '名字']) expect(envKeyError(bad)).toContain('字母');
    expect(envKeyError('BOARD_URL')).toContain('Board 自己用的');
    expect(envKeyError('board')).toContain('Board 自己用的');
    expect(envKeyError('Path')).toContain('系统变量');
    expect(looksSecret('SENTRY_AUTH_TOKEN') && looksSecret('api_key') && !looksSecret('SENTRY_ORG')).toBe(true);
  });

  it('校验：同一范围不能重名，密钥改的时候留空保留原值，新加的要填值', () => {
    const list = [v('ORG'), v('API_TOKEN', '', { value: null, secret: true, tail: '6789' })];
    expect(envError({ key: 'ORG', project: '', value: 'x', secret: false }, list, null)).toContain('已经有全局的');
    expect(envError({ key: 'ORG', project: 'web', value: 'x', secret: false }, list, null)).toBeNull();
    expect(envError({ key: 'NEW', project: '', value: '', secret: true }, list, null)).toBe('值不能空');
    expect(envError({ key: 'API_TOKEN', project: '', value: '', secret: true }, list, list[1])).toBeNull();
    expect(envError({ key: 'API_TOKEN', project: '', value: '', secret: false }, list, list[1])).toBe('值不能空');
    expect(envMask(list[1])).toBe('••••6789');
    expect(envMask(list[0])).toBe('v');
  });

  it('按名字分组：全局那项 + 各项目的覆盖', () => {
    const g = groupEnv([v('ORG', 'web'), v('URL'), v('ORG'), v('ORG', 'app')]);
    expect(g.map(x => [x.key, x.global?.project ?? null, x.overrides.map(o => o.project)])).toEqual([
      ['ORG', '', ['web', 'app']],
      ['URL', '', []],
    ]);
    expect(groupEnv([v('ONLY', 'web')])[0].global).toBeNull();
  });

  it('skills 要、哪里都还没配的：合并同名，任何范围配了就不算缺', () => {
    const skills = [skill('sentry', [{ name: 'SENTRY_AUTH', secret: true, help: 'primaryEnv' }, { name: 'SENTRY_ORG' }]), skill('alerts', [{ name: 'SENTRY_AUTH', secret: true }]), skill('plain', undefined)];
    expect(missingEnv(skills, [v('SENTRY_ORG', 'web')])).toEqual([{ name: 'SENTRY_AUTH', secret: true, help: 'primaryEnv', skills: ['sentry', 'alerts'] }]);
    expect(missingEnv(skills, [v('SENTRY_ORG'), v('SENTRY_AUTH')])).toEqual([]);
    expect(neededBy(skills, 'SENTRY_AUTH')).toEqual(['sentry', 'alerts']);
  });
});
