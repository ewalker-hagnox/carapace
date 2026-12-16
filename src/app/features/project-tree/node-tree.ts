import type {
  Collection,
  ConfigNode,
  Host,
  Project,
  RequestNode,
} from '../../core/ipc/config.models';
import { uiText } from '../../shared/ui-text';

/** Home's name in test ids and data; `scopeLabel` is the one shown. */
export const HOME = 'Home';

const collator = new Intl.Collator(undefined, { numeric: true, sensitivity: 'base' });

export function byName<T extends { readonly name: string }>(a: T, b: T): number {
  return collator.compare(a.name, b.name);
}

/** Where a node lives: a scope (`projectId`, null for Home) and a collection in it, or its root. */
export interface Container {
  readonly projectId: string | null;
  readonly parentId: string | null;
}

export interface TreeCollection {
  readonly kind: 'collection';
  readonly id: string;
  readonly collection: Collection;
  readonly children: readonly TreeItem[];
}

export interface TreeHost {
  readonly kind: 'host';
  readonly id: string;
  readonly host: Host;
}

export interface TreeRequest {
  readonly kind: 'request';
  readonly id: string;
  readonly request: RequestNode;
}

export type TreeItem = TreeCollection | TreeHost | TreeRequest;

/** Collections first, then hosts, then requests, each sorted by name. */
export function scopeTree(nodes: readonly ConfigNode[], projectId: string | null): TreeItem[] {
  const children = new Map<string | null, ConfigNode[]>();
  for (const node of nodes) {
    if (node.projectId === projectId) {
      const list = children.get(node.parentId) ?? [];
      list.push(node);
      children.set(node.parentId, list);
    }
  }
  const build = (parentId: string | null, seen: ReadonlySet<string>): TreeItem[] => {
    const list = [...(children.get(parentId) ?? [])].sort(byName);
    const collections = list
      .filter((n): n is Collection => n.kind === 'collection' && !seen.has(n.id))
      .map<TreeItem>((collection) => ({
        kind: 'collection',
        id: collection.id,
        collection,
        children: build(collection.id, new Set([...seen, collection.id])),
      }));
    const hosts = list
      .filter((n): n is Host => n.kind === 'host')
      .map<TreeItem>((host) => ({ kind: 'host', id: host.id, host }));
    const requests = list
      .filter((n): n is RequestNode => n.kind === 'request')
      .map<TreeItem>((request) => ({ kind: 'request', id: request.id, request }));
    return [...collections, ...hosts, ...requests];
  };
  return build(null, new Set());
}

/** The collections above a node, outermost first. */
export function ancestors(nodes: readonly ConfigNode[], nodeId: string): Collection[] {
  const byId = new Map(nodes.map((n) => [n.id, n]));
  const path: Collection[] = [];
  let parentId = byId.get(nodeId)?.parentId ?? null;
  while (parentId) {
    const parent = byId.get(parentId);
    if (parent?.kind !== 'collection' || path.includes(parent)) {
      break;
    }
    path.unshift(parent);
    parentId = parent.parentId;
  }
  return path;
}

/** Every node below a collection, at any depth (the collection itself excluded). */
export function descendants(nodes: readonly ConfigNode[], collectionId: string): ConfigNode[] {
  const found: ConfigNode[] = [];
  const queue = [collectionId];
  const seen = new Set(queue);
  while (queue.length) {
    const parentId = queue.shift();
    for (const node of nodes) {
      if (node.parentId === parentId && !seen.has(node.id)) {
        seen.add(node.id);
        found.push(node);
        if (node.kind === 'collection') {
          queue.push(node.id);
        }
      }
    }
  }
  return found;
}

/** The host itself, or every host inside the collection. */
export function hostsOf(nodes: readonly ConfigNode[], node: ConfigNode): Host[] {
  if (node.kind === 'host') {
    return [node];
  }
  return descendants(nodes, node.id).filter((n): n is Host => n.kind === 'host');
}

/** Every request inside the collection, at any depth. */
export function requestsOf(nodes: readonly ConfigNode[], node: ConfigNode): RequestNode[] {
  if (node.kind === 'request') {
    return [node];
  }
  if (node.kind === 'host') {
    return [];
  }
  return descendants(nodes, node.id).filter((n): n is RequestNode => n.kind === 'request');
}

export interface Counts {
  readonly collections: number;
  readonly hosts: number;
  readonly requests?: number;
}

export function countNodes(list: readonly ConfigNode[]): Counts {
  const hosts = list.filter((n) => n.kind === 'host').length;
  const requests = list.filter((n) => n.kind === 'request').length;
  return { collections: list.length - hosts - requests, hosts, requests };
}

/** "2 collections, 12 hosts and 5 requests"; a part with 0 is left out. */
export function countText({ collections, hosts, requests = 0 }: Counts): string {
  const parts = [
    collections ? uiText('projectTree.counts.collections', { count: collections }) : '',
    hosts ? uiText('projectTree.counts.hosts', { count: hosts }) : '',
    requests ? uiText('projectTree.counts.requests', { count: requests }) : '',
  ].filter(Boolean);
  if (parts.length < 2) {
    return parts[0] ?? '';
  }
  return uiText('projectTree.counts.list', {
    head: parts.slice(0, -1).join(', '),
    last: parts[parts.length - 1],
  });
}

export function scopeName(projects: readonly Project[], projectId: string | null): string {
  return projectId ? (projects.find((p) => p.id === projectId)?.name ?? '') : HOME;
}

/** The scope name as shown: Home in the interface language. */
export function scopeLabel(projects: readonly Project[], projectId: string | null): string {
  return projectId ? scopeName(projects, projectId) : uiText('common.home');
}

/** Scope label then collection names: `['Payments', 'Backend']`, `['Home']`. */
export function containerPath(
  nodes: readonly ConfigNode[],
  projects: readonly Project[],
  container: Container,
): string[] {
  const names = [scopeLabel(projects, container.projectId)];
  if (container.parentId) {
    names.push(...ancestors(nodes, container.parentId).map((c) => c.name));
    const parent = nodes.find((n) => n.id === container.parentId);
    if (parent) {
      names.push(parent.name);
    }
  }
  return names;
}

export function sameContainer(a: Container, b: Container): boolean {
  return a.projectId === b.projectId && a.parentId === b.parentId;
}

/** Whether `node` may go into `target`: never into itself or one of its descendants. */
export function canMoveInto(
  nodes: readonly ConfigNode[],
  node: ConfigNode,
  target: Container,
): boolean {
  if (node.kind !== 'collection' || !target.parentId) {
    return true;
  }
  if (target.parentId === node.id) {
    return false;
  }
  return !descendants(nodes, node.id).some((n) => n.id === target.parentId);
}

/** Case-insensitive substring on the host name or its raw hostname field. */
export function hostMatches(host: Host, query: string): boolean {
  const q = query.trim().toLowerCase();
  return host.name.toLowerCase().includes(q) || host.hostname.toLowerCase().includes(q);
}

/** Case-insensitive substring on the request name or its raw URL. */
export function requestMatches(request: RequestNode, query: string): boolean {
  const q = query.trim().toLowerCase();
  return request.name.toLowerCase().includes(q) || request.url.toLowerCase().includes(q);
}

/** The items keeping only matching hosts and requests, and the collections above them. */
export function filterTree(
  items: readonly TreeItem[],
  keep: (host: Host) => boolean,
  keepRequest: (request: RequestNode) => boolean = () => false,
): TreeItem[] {
  const result: TreeItem[] = [];
  for (const item of items) {
    if (item.kind === 'host') {
      if (keep(item.host)) {
        result.push(item);
      }
    } else if (item.kind === 'request') {
      if (keepRequest(item.request)) {
        result.push(item);
      }
    } else {
      const children = filterTree(item.children, keep, keepRequest);
      if (children.length) {
        result.push({ ...item, children });
      }
    }
  }
  return result;
}

/** The first host in display order. */
export function firstHost(items: readonly TreeItem[]): Host | null {
  for (const item of items) {
    if (item.kind === 'collection') {
      const found = firstHost(item.children);
      if (found) {
        return found;
      }
    }
  }
  return items.find((i): i is TreeHost => i.kind === 'host')?.host ?? null;
}

/** The first host or request in display order. */
export function firstLeaf(items: readonly TreeItem[]): TreeHost | TreeRequest | null {
  for (const item of items) {
    if (item.kind === 'collection') {
      const found = firstLeaf(item.children);
      if (found) {
        return found;
      }
    }
  }
  return items.find((i): i is TreeHost | TreeRequest => i.kind !== 'collection') ?? null;
}
