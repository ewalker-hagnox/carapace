import type { Host, Project, RequestNode, VariableView } from '../../core/ipc/config.models';
import type { ConnectionState } from '../../core/ipc/ssh.models';
import { previewHost, variableLayers } from '../../shared/template';
import { uiText } from '../../shared/ui-text';
import { HOME, type TreeItem } from '../project-tree/node-tree';

/** Hosts held directly by one container (the scope root or a collection), in sidebar order. */
export interface HostGroup {
  readonly id: string;
  /** Collection names below the scope; empty for the scope root. */
  readonly path: readonly string[];
  readonly label: string;
  readonly testId: string;
  readonly hosts: readonly Host[];
}

/** Requests held directly by one container, like `HostGroup`. */
export interface RequestGroup {
  readonly id: string;
  readonly path: readonly string[];
  readonly label: string;
  readonly testId: string;
  readonly requests: readonly RequestNode[];
}

export const ROOT_GROUP = 'root';

interface Group<T> {
  readonly id: string;
  readonly path: readonly string[];
  readonly label: string;
  readonly testId: string;
  readonly items: readonly T[];
}

function containerGroups<T>(
  items: readonly TreeItem[],
  scopeName: string,
  home: boolean,
  prefix: string,
  pick: (item: TreeItem) => T | null,
): Group<T>[] {
  const scope = home ? uiText('common.home') : scopeName;
  const groups: Group<T>[] = [];
  const walk = (list: readonly TreeItem[], id: string, path: readonly string[]): void => {
    const held = list.flatMap((i) => {
      const value = pick(i);
      return value === null ? [] : [value];
    });
    if (held.length) {
      groups.push({
        id,
        path,
        label: path.length ? path.join(' / ') : uiText('projectTree.topLevel', { scope }),
        testId: `${prefix}-${[scopeName, ...path].join('/')}`,
        items: held,
      });
    }
    for (const item of list) {
      if (item.kind === 'collection') {
        walk(item.children, item.id, [...path, item.collection.name]);
      }
    }
  };
  walk(items, ROOT_GROUP, []);
  return groups;
}

/**
 * One group per container holding hosts directly: the root first, then collections depth-first.
 * `scopeName` goes into test ids as is; `home` shows it as Home in the interface language.
 */
export function hostGroups(
  items: readonly TreeItem[],
  scopeName: string,
  home = scopeName === HOME,
): HostGroup[] {
  return containerGroups(items, scopeName, home, 'host-group', (i) =>
    i.kind === 'host' ? i.host : null,
  ).map(({ items: hosts, ...group }) => ({ ...group, hosts }));
}

/** The same groups for requests (`request-group-{scope}/{path}`). */
export function requestGroups(
  items: readonly TreeItem[],
  scopeName: string,
  home = scopeName === HOME,
): RequestGroup[] {
  return containerGroups(items, scopeName, home, 'request-group', (i) =>
    i.kind === 'request' ? i.request : null,
  ).map(({ items: requests, ...group }) => ({ ...group, requests }));
}

/** Requests whose name, raw URL, method or a collection above them contains the query. */
export function filterRequestGroups(
  groups: readonly RequestGroup[],
  query: string,
): RequestGroup[] {
  const q = query.trim().toLowerCase();
  if (!q) {
    return [...groups];
  }
  const result: RequestGroup[] = [];
  for (const group of groups) {
    const inPath = group.path.some((name) => name.toLowerCase().includes(q));
    const requests = group.requests.filter(
      (r) =>
        inPath ||
        r.name.toLowerCase().includes(q) ||
        r.url.toLowerCase().includes(q) ||
        r.method.toLowerCase().includes(q),
    );
    if (requests.length) {
      result.push({ ...group, requests });
    }
  }
  return result;
}

export function countRequests(groups: readonly RequestGroup[]): number {
  return groups.reduce((sum, g) => sum + g.requests.length, 0);
}

export interface BoardFilter {
  readonly query: string;
  readonly connectedOnly: boolean;
}

export interface BoardLookups {
  readonly address: (host: Host) => string;
  readonly connected: (host: Host) => boolean;
}

/**
 * Hosts whose name, resolved address or a collection above them contains the query
 * (case-insensitive), and connected ones only when asked; empty groups are dropped.
 */
export function filterGroups(
  groups: readonly HostGroup[],
  filter: BoardFilter,
  lookups: BoardLookups,
): HostGroup[] {
  const q = filter.query.trim().toLowerCase();
  const result: HostGroup[] = [];
  for (const group of groups) {
    const inPath = !!q && group.path.some((name) => name.toLowerCase().includes(q));
    const hosts = group.hosts.filter(
      (host) =>
        (!filter.connectedOnly || lookups.connected(host)) &&
        (!q ||
          inPath ||
          host.name.toLowerCase().includes(q) ||
          lookups.address(host).toLowerCase().includes(q)),
    );
    if (hosts.length) {
      result.push({ ...group, hosts });
    }
  }
  return result;
}

/** Addresses as the cards show them (UI-side preview) and connection states, for searching. */
export function boardLookups(
  variables: readonly VariableView[],
  projects: readonly Project[],
  states: Readonly<Record<string, ConnectionState>>,
): BoardLookups {
  return {
    address: (host) =>
      previewHost(
        host,
        variableLayers(variables, projects.find((p) => p.id === host.projectId) ?? null),
      ).address,
    connected: (host) => states[host.id] === 'connected',
  };
}

export function countHosts(groups: readonly HostGroup[]): number {
  return groups.reduce((sum, g) => sum + g.hosts.length, 0);
}

export function isFiltering(filter: BoardFilter): boolean {
  return !!filter.query.trim() || filter.connectedOnly;
}

export function projectMatches(project: Project, filter: BoardFilter, connected: number): boolean {
  const q = filter.query.trim().toLowerCase();
  return (!filter.connectedOnly || connected > 0) && project.name.toLowerCase().includes(q);
}

export interface Stats {
  readonly hosts: number;
  readonly requests?: number;
  readonly collections: number;
  readonly connected: number;
  readonly projects?: number;
}

/** "12 hosts · 5 requests · 3 collections · 2 connected"; zero parts are left out. */
export function statsText(stats: Stats): string {
  const part = (key: string, count = 0): string =>
    count ? uiText(`dashboard.stats.${key}`, { count }) : '';
  const parts = [
    stats.hosts || stats.requests ? part('hosts', stats.hosts) : uiText('dashboard.stats.noHosts'),
    part('requests', stats.requests),
    part('collections', stats.collections),
    part('connected', stats.connected),
    part('projects', stats.projects),
  ];
  return parts.filter(Boolean).join(' · ');
}

/** "5 of 12 hosts". */
export function countText(visible: number, total: number): string {
  return uiText('dashboard.count', { visible, total });
}

/** "20 hosts · 4 requests · 2 connected" for a project card. */
export function projectSummary(hosts: number, connected: number, requests = 0): string {
  return [
    hosts || !requests ? uiText('dashboard.stats.hosts', { count: hosts }) : '',
    requests ? uiText('dashboard.stats.requests', { count: requests }) : '',
    connected ? uiText('dashboard.stats.connected', { count: connected }) : '',
  ]
    .filter(Boolean)
    .join(' · ');
}
