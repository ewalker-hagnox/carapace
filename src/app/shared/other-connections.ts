import type { EnvironmentView, Project } from '../core/ipc/config.models';
import type { HostConnection } from '../core/ipc/ssh';
import { compareEnvironments, findEnvironment } from './environment-kind';
import { uiText } from './ui-text';

/** An open connection of a host in an environment other than the one shown. */
export interface OtherConnection {
  readonly connectionId: string;
  readonly environmentId: string | null;
  /** Null for "No environment". */
  readonly environment: EnvironmentView | null;
  readonly name: string;
  /** For test ids: the environment name, `none` without one. */
  readonly key: string;
}

/** The host's open connections outside `shownEnvironmentId`, "No environment" first, then sorted. */
export function otherConnections(
  connections: readonly HostConnection[],
  project: Pick<Project, 'environments'> | null,
  shownEnvironmentId: string | null,
): OtherConnection[] {
  return connections
    .filter((c) => c.state === 'connected' && c.environmentId !== shownEnvironmentId)
    .flatMap((c) => {
      const environment = findEnvironment(project, c.environmentId);
      // A deleted environment's connection is being closed: it is not "No environment".
      if (c.environmentId && !environment) {
        return [];
      }
      return [
        {
          connectionId: c.connectionId,
          environmentId: c.environmentId,
          environment,
          name: environment?.name ?? uiText('environments.none'),
          key: environment?.name ?? 'none',
        },
      ];
    })
    .sort((a, b) =>
      !a.environment || !b.environment
        ? Number(!!a.environment) - Number(!!b.environment)
        : compareEnvironments(a.environment, b.environment),
    );
}
