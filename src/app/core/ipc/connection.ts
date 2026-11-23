/** A connection is a host in one environment of its project, or in none (always none at Home). */
export interface ConnectionTarget {
  readonly projectId: string | null;
  readonly hostId: string;
  readonly environmentId: string | null;
  readonly connectionId: string;
}

/**
 * The backend's id of the connection, known before connecting so tabs and states can be keyed by it;
 * the host id alone without an environment, so those connections keep their old ids.
 */
export function connectionId(hostId: string, environmentId: string | null = null): string {
  return environmentId ? `${hostId}:${environmentId}` : hostId;
}

export function connectionTarget(
  projectId: string | null,
  hostId: string,
  environmentId: string | null = null,
): ConnectionTarget {
  return { projectId, hostId, environmentId, connectionId: connectionId(hostId, environmentId) };
}

/**
 * The target of a host in `environmentId`, or by default in the active environment of `project`
 * (the host's project, null at Home).
 */
export function hostTarget(
  host: { readonly id: string; readonly projectId: string | null },
  project: { readonly activeEnvironmentId: string | null } | null,
  environmentId: string | null = project?.activeEnvironmentId ?? null,
): ConnectionTarget {
  return connectionTarget(host.projectId, host.id, host.projectId ? environmentId : null);
}
