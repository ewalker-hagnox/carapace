import { computed, signal } from '@angular/core';
import type {
  Collection,
  ConfigNode,
  DeletedNodes,
  EnvironmentKind,
  EnvironmentView,
  Host,
  MoveResult,
  Project,
  RequestDefinition,
  RequestNode,
  VariableView,
} from './config.models';

export function project(id: string, name: string, extra: Partial<Project> = {}): Project {
  return { id, name, variables: [], environments: [], activeEnvironmentId: null, ...extra };
}

export function environment(
  id: string,
  name: string,
  kind: EnvironmentKind = 'other',
  variables: VariableView[] = [],
): EnvironmentView {
  return { id, name, kind, variables };
}

export function collection(
  id: string,
  name: string,
  projectId: string | null = null,
  parentId: string | null = null,
): Collection {
  return { kind: 'collection', id, name, projectId, parentId };
}

export function host(
  id: string,
  name: string,
  projectId: string | null = null,
  parentId: string | null = null,
): Host {
  return {
    kind: 'host',
    id,
    name,
    projectId,
    parentId,
    hostname: `${name}.example.com`,
    port: '22',
    username: 'deploy',
    auth: { kind: 'agent' },
  };
}

export function request(
  id: string,
  name: string,
  projectId: string | null = null,
  parentId: string | null = null,
  definition: Partial<RequestDefinition> = {},
): RequestNode {
  return {
    kind: 'request',
    id,
    name,
    projectId,
    parentId,
    method: 'GET',
    url: '',
    query: [],
    headers: [],
    body: { kind: 'none' },
    auth: { kind: 'none' },
    settings: { followRedirects: true, timeoutSecs: 30 },
    ...definition,
  };
}

/** Spec fixture: a signal-backed stand-in for `ConfigService`; specs spy on the mutations. */
export function fakeConfig() {
  const projects = signal<Project[]>([]);
  const nodes = signal<ConfigNode[]>([]);
  const variables = signal<VariableView[]>([]);
  const loading = signal(false);
  const loaded = signal(true);
  const loadError = signal<unknown>(null);
  const findNode = (id: string): ConfigNode | null => nodes().find((n) => n.id === id) ?? null;
  const findProject = (id: string): Project | null => projects().find((p) => p.id === id) ?? null;
  return {
    projects,
    nodes,
    variables,
    loading,
    loaded,
    loadError,
    hosts: computed(() => nodes().filter((n): n is Host => n.kind === 'host')),
    requests: computed(() => nodes().filter((n): n is RequestNode => n.kind === 'request')),
    findNode,
    findRequest: (id: string): RequestNode | null => {
      const node = findNode(id);
      return node?.kind === 'request' ? node : null;
    },
    findProject,
    findHost: (id: string) => {
      const node = findNode(id);
      if (node?.kind !== 'host') {
        return null;
      }
      return { project: node.projectId ? findProject(node.projectId) : null, host: node };
    },
    load: (): Promise<void> => Promise.resolve(),
    createProject: (name: string): Promise<Project> => Promise.resolve(project('new', name)),
    renameProject: (): Promise<void> => Promise.resolve(),
    deleteProject: (): Promise<void> => Promise.resolve(),
    createCollection: (
      projectId: string | null,
      parentId: string | null,
      name: string,
    ): Promise<Collection> => Promise.resolve(collection('new', name, projectId, parentId)),
    renameCollection: (id: string, name: string): Promise<Collection> =>
      Promise.resolve({ ...(findNode(id) as Collection), name }),
    deleteCollection: (): Promise<DeletedNodes> =>
      Promise.resolve({ collectionIds: [], hostIds: [] }),
    deleteHost: (): Promise<void> => Promise.resolve(),
    createRequest: (
      projectId: string | null,
      parentId: string | null,
      name: string,
    ): Promise<RequestNode> => {
      const created = request('new-request', name, projectId, parentId);
      nodes.update((list) => [...list, created]);
      return Promise.resolve(created);
    },
    updateRequest: (id: string, definition: RequestDefinition): Promise<RequestNode> => {
      const updated = { ...(findNode(id) as RequestNode), ...definition };
      nodes.update((list) => list.map((n) => (n.id === id ? updated : n)));
      return Promise.resolve(updated);
    },
    renameRequest: (id: string, name: string): Promise<RequestNode> => {
      const renamed = { ...(findNode(id) as RequestNode), name };
      nodes.update((list) => list.map((n) => (n.id === id ? renamed : n)));
      return Promise.resolve(renamed);
    },
    duplicateRequest: (id: string, name: string): Promise<RequestNode> => {
      const copy = { ...(findNode(id) as RequestNode), id: `${id}-copy`, name };
      nodes.update((list) => [...list, copy]);
      return Promise.resolve(copy);
    },
    deleteRequest: (id: string): Promise<void> => {
      nodes.update((list) => list.filter((n) => n.id !== id));
      return Promise.resolve();
    },
    moveNode: (): Promise<MoveResult> => Promise.resolve({ nodes: [], scopeChanged: false }),
    setActiveEnvironment: (projectId: string, environmentId: string | null): Promise<void> => {
      projects.update((list) =>
        list.map((p) => (p.id === projectId ? { ...p, activeEnvironmentId: environmentId } : p)),
      );
      return Promise.resolve();
    },
  };
}

export type FakeConfig = ReturnType<typeof fakeConfig>;
