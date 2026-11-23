import { environment, project } from '../core/ipc/config.fixture';
import type { HostConnection } from '../core/ipc/ssh';
import { otherConnections } from './other-connections';

describe('otherConnections', () => {
  const shop = project('p1', 'Shop', {
    environments: [
      environment('prod', 'Prod', 'production'),
      environment('dev', 'Dev', 'development'),
    ],
    activeEnvironmentId: 'prod',
  });
  const open = (environmentId: string | null): HostConnection => ({
    connectionId: environmentId ? `h1:${environmentId}` : 'h1',
    hostId: 'h1',
    environmentId,
    state: 'connected',
  });

  it('lists the open connections outside the shown environment, none first', () => {
    const list = otherConnections([open('prod'), open('dev'), open(null)], shop, 'prod');
    expect(list.map((c) => c.key)).toEqual(['none', 'Dev']);
    expect(list[0].name).toBe('No environment');
  });

  it('leaves out a connection of a deleted environment', () => {
    expect(otherConnections([open('gone'), open('dev')], shop, 'prod').map((c) => c.key)).toEqual([
      'Dev',
    ]);
  });
});
