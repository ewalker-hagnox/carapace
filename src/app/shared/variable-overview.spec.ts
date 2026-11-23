import type { HostInput, Project, VariableView } from '../core/ipc/config.models';
import { environment, project } from '../core/ipc/config.fixture';
import {
  environmentGaps,
  layerHints,
  secretVariableLocations,
  suggestedKind,
  variablesOverview,
} from './variable-overview';

const plain = (name: string, value: string): VariableView => ({
  name,
  kind: 'plain',
  value,
  hasValue: true,
});
const secret = (name: string, hasValue = true): VariableView => ({
  name,
  kind: 'secret',
  value: null,
  hasValue,
});
const hostUsing = (hostname: string, password: string | null = null): HostInput => ({
  name: 'api',
  hostname,
  port: '22',
  username: '${user}',
  auth: { kind: 'password', password },
});

const DEV = environment('e-dev', 'Dev', 'development', [
  plain('db_host', '10.0.1.9'),
  plain('token', 'abc'),
]);
const PROD = environment('e-prod', 'Prod', 'production', [
  plain('db_host', '10.2.0.9'),
  secret('token'),
  secret('db_pw', false),
]);
const STAGING = environment('e-stg', 'Staging', 'staging', [plain('api_port', '9090')]);

function payments(extra: Partial<Project> = {}): Project {
  return project('p1', 'Payments', {
    variables: [plain('api_port', '8080')],
    environments: [PROD, DEV, STAGING],
    ...extra,
  });
}

describe('variablesOverview', () => {
  const global = [plain('user', 'deploy'), plain('unused', 'x')];
  const hosts = [hostUsing('${db_host}', '${db_pw}')];

  it('sorts environments by kind and rows by name', () => {
    const overview = variablesOverview(global, payments(), hosts);
    expect(overview.environments.map((e) => e.name)).toEqual(['Dev', 'Staging', 'Prod']);
    expect(overview.rows.map((r) => r.name)).toEqual([
      'api_port',
      'db_host',
      'db_pw',
      'token',
      'user',
    ]);
  });

  it('lists global names only when a host of the project uses them', () => {
    const rows = variablesOverview(global, payments(), hosts).rows;
    expect(rows.find((r) => r.name === 'unused')).toBeUndefined();
    const user = rows.find((r) => r.name === 'user')!;
    expect(user.usedByHosts).toBe(true);
    expect(user.global).toEqual({ kind: 'value', variable: global[0] });
    expect(user.project).toEqual({ kind: 'inherited', from: 'global', variable: global[0] });
    expect(user.environments.every((c) => c.kind === 'inherited' && c.from === 'global')).toBe(
      true,
    );
  });

  it('inherits the project value where an environment does not define the name', () => {
    const row = variablesOverview(global, payments(), hosts).rows.find(
      (r) => r.name === 'api_port',
    )!;
    expect(row.global).toEqual({ kind: 'none' });
    expect(row.project.kind).toBe('value');
    expect(row.environments.map((c) => c.kind)).toEqual(['inherited', 'value', 'inherited']);
    expect(row.environments[0]).toMatchObject({ from: 'project' });
  });

  it('marks environments missing a name another environment defines', () => {
    const row = variablesOverview(global, payments(), hosts).rows.find(
      (r) => r.name === 'db_host',
    )!;
    expect(row.environments.map((c) => c.kind)).toEqual(['value', 'missing', 'value']);
    // The project is the base layer: a name only environments define is not missing there.
    expect(row.project).toEqual({ kind: 'none' });
  });

  it('marks every column missing for a name hosts use and nothing defines', () => {
    const row = variablesOverview(global, payments(), [hostUsing('${ghost}')]).rows.find(
      (r) => r.name === 'ghost',
    )!;
    expect(row.usedByHosts).toBe(true);
    expect(row.global).toEqual({ kind: 'none' });
    expect(row.project).toEqual({ kind: 'missing' });
    expect(row.environments.every((c) => c.kind === 'missing')).toBe(true);
  });

  it('keeps secret status without values', () => {
    const row = variablesOverview(global, payments(), hosts).rows.find((r) => r.name === 'db_pw')!;
    expect(row.environments[2]).toEqual({ kind: 'value', variable: secret('db_pw', false) });
    expect(row.environments[0].kind).toBe('missing');
  });

  it('reports a kind conflict across layers', () => {
    const rows = variablesOverview(global, payments(), hosts).rows;
    const token = rows.find((r) => r.name === 'token')!;
    expect(token.conflict?.secret).toEqual([{ kind: 'environment', environment: PROD }]);
    expect(token.conflict?.plain).toEqual([{ kind: 'environment', environment: DEV }]);
    expect(rows.find((r) => r.name === 'db_host')!.conflict).toBeNull();
  });

  it('counts the global and project levels in a conflict', () => {
    const p = payments({ variables: [secret('user')] });
    const user = variablesOverview(global, p, hosts).rows.find((r) => r.name === 'user')!;
    expect(user.conflict).toEqual({ secret: [{ kind: 'project' }], plain: [{ kind: 'global' }] });
  });

  it('works for a project without environments', () => {
    const overview = variablesOverview(global, project('p2', 'Lab'), []);
    expect(overview).toEqual({ environments: [], rows: [] });
  });

  it('ignores hosts of Home: only the given hosts count', () => {
    const rows = variablesOverview(global, project('p2', 'Lab'), [hostUsing('${user}')]).rows;
    expect(rows.map((r) => r.name)).toEqual(['user']);
  });
});

describe('environmentGaps', () => {
  const global = [plain('user', 'deploy')];

  it('lists names other environments define and nothing below covers', () => {
    const gaps = environmentGaps(global, payments(), 'e-stg', []);
    expect(gaps.others).toEqual([
      { name: 'db_host', kind: 'plain' },
      { name: 'db_pw', kind: 'secret' },
      { name: 'token', kind: 'plain' },
    ]);
    expect(gaps.nowhere).toEqual([]);
  });

  it('leaves out names the project or global level resolves', () => {
    const p = payments({ variables: [plain('db_host', 'shared')] });
    const others = environmentGaps(global, p, 'e-stg', []).others.map((g) => g.name);
    expect(others).not.toContain('db_host');
    expect(environmentGaps(global, payments(), 'e-dev', []).others.map((g) => g.name)).toEqual([
      'db_pw',
    ]);
  });

  it('lists names hosts use that no level defines, secret when used as a password', () => {
    const hosts = [hostUsing('${ghost}', '${vault}'), hostUsing('${user}')];
    expect(environmentGaps(global, payments(), 'e-dev', hosts).nowhere).toEqual([
      { name: 'ghost', kind: 'plain' },
      { name: 'vault', kind: 'secret' },
    ]);
  });

  it('is empty for an unknown environment', () => {
    expect(environmentGaps(global, payments(), 'gone', [hostUsing('${x}')])).toEqual({
      others: [],
      nowhere: [],
    });
  });
});

describe('suggestedKind', () => {
  it('copies the kind from the environments first, then project and global', () => {
    expect(suggestedKind('token', [], payments(), [])).toBe('plain');
    expect(suggestedKind('db_pw', [], payments(), [])).toBe('secret');
    expect(suggestedKind('user', [secret('user')], payments(), [])).toBe('secret');
  });

  it('guesses secret for a name used in a password field, plain otherwise', () => {
    expect(suggestedKind('vault', [], payments(), [hostUsing('h', '${vault}')])).toBe('secret');
    expect(suggestedKind('other', [], payments(), [])).toBe('plain');
  });
});

describe('layerHints', () => {
  it('says what an environment overrides', () => {
    const p = payments({ variables: [plain('api_port', '8080'), plain('user', 'root')] });
    const hints = layerHints([plain('user', 'deploy'), plain('region', 'eu')], p, {
      kind: 'environment',
    });
    expect(hints.get('api_port')).toEqual({ kind: 'overridesProject' });
    expect(hints.get('user')).toEqual({ kind: 'overridesProject' });
    expect(hints.get('region')).toEqual({ kind: 'overridesGlobal' });
    expect(hints.has('db_host')).toBe(false);
  });

  it('says which environments redefine a project variable', () => {
    const p = payments({ variables: [plain('db_host', 'x'), plain('alone', 'y')] });
    const hints = layerHints([], p, { kind: 'project' });
    expect(hints.get('db_host')).toEqual({ kind: 'overriddenIn', environments: [DEV, PROD] });
    expect(hints.has('alone')).toBe(false);
  });
});

describe('secretVariableLocations', () => {
  it('lists each secret with where it is defined', () => {
    const p = payments({ variables: [secret('db_pw')] });
    expect(secretVariableLocations([secret('root_pw'), plain('token', 'x')], p)).toEqual([
      { name: 'db_pw', global: false, project: true, environments: [PROD] },
      { name: 'root_pw', global: true, project: false, environments: [] },
      { name: 'token', global: false, project: false, environments: [PROD] },
    ]);
  });

  it('only sees the global level at Home', () => {
    expect(secretVariableLocations([secret('a')], null)).toEqual([
      { name: 'a', global: true, project: false, environments: [] },
    ]);
  });
});
