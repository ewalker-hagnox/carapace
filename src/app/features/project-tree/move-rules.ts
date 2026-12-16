import type { ConfigNode, Project, RequestNode, VariableView } from '../../core/ipc/config.models';
import { activeEnvironment } from '../../shared/environment-kind';
import { lookupVariable, undefinedReferences, variableLayers } from '../../shared/template';
import { draftReferences } from '../requests/request-preview';
import { uiText } from '../../shared/ui-text';
import {
  byName,
  canMoveInto,
  containerPath,
  hostsOf,
  requestsOf,
  sameContainer,
  scopeLabel,
  scopeName,
  scopeTree,
  type Container,
  type TreeItem,
} from './node-tree';

export interface MoveTarget {
  readonly container: Container;
  /** Scope name first: `['Payments', 'Backend']`; Home is `Home` whatever the language. */
  readonly path: readonly string[];
  /** As shown: "Payments / Backend", "Accueil (racine)". */
  readonly text: string;
  readonly current: boolean;
}

export interface MoveTargetGroup {
  readonly label: string;
  readonly targets: readonly MoveTarget[];
}

/** Every container `node` may go to, grouped by scope (Home first), its own subtree left out. */
export function moveTargets(
  nodes: readonly ConfigNode[],
  projects: readonly Project[],
  node: ConfigNode,
): MoveTargetGroup[] {
  const group = (projectId: string | null): MoveTargetGroup => {
    const name = scopeName(projects, projectId);
    const label = scopeLabel(projects, projectId);
    const targets: MoveTarget[] = [];
    const add = (parentId: string | null, path: readonly string[]): void => {
      const container = { projectId, parentId };
      if (canMoveInto(nodes, node, container) && parentId !== node.id) {
        const text =
          path.length === 1
            ? uiText('projectTree.topLevel', { scope: label })
            : [label, ...path.slice(1)].join(' / ');
        targets.push({ container, path, text, current: sameContainer(container, node) });
      }
    };
    const walk = (items: readonly TreeItem[], path: readonly string[]): void => {
      for (const item of items) {
        if (item.kind === 'collection' && item.id !== node.id) {
          const childPath = [...path, item.collection.name];
          add(item.id, childPath);
          walk(item.children, childPath);
        }
      }
    };
    add(null, [name]);
    walk(scopeTree(nodes, projectId), [name]);
    return { label, targets };
  };
  return [null, ...[...projects].sort(byName).map((p) => p.id)].map(group);
}

export interface CrossScopeWarning {
  /** Notification title in the Move dialog. */
  readonly title: string;
  /** Confirm label for a drop. */
  readonly question: string;
  readonly body: string;
  /** "Not defined in Payments: db_host.", "Not defined in Payments (Prod): db_host." or empty. */
  readonly missing: string;
  /**
   * Only requests move: they hold no connection or saved secret, so the dialog informs instead of
   * warning, a drop is not confirmed and the move can be undone.
   */
  readonly info: boolean;
}

/** What changes when `node` leaves its scope for `target`'s; null within a scope. */
export function crossScopeWarning(
  nodes: readonly ConfigNode[],
  projects: readonly Project[],
  globals: readonly VariableView[],
  node: ConfigNode,
  target: Container,
): CrossScopeWarning | null {
  if (node.projectId === target.projectId) {
    return null;
  }
  const hosts = hostsOf(nodes, node);
  const project = target.projectId ? projects.find((p) => p.id === target.projectId) : null;
  const requests = requestsOf(nodes, node);
  if (!hosts.length && requests.length) {
    return requestMoveInfo(node, requests, project ?? null, globals);
  }
  const key = `${node.kind === 'host' ? 'host' : 'collection'}To${project ? 'Project' : 'Home'}`;
  const body = uiText(`projectTree.move.warning.${key}`, {
    name: node.name,
    project: project?.name,
    count: hosts.length,
  });
  const undefinedNames = undefinedReferences(hosts, globals, project ?? null);
  const environment = activeEnvironment(project);
  const scope = project
    ? environment
      ? uiText('environments.scopeIn', { scope: project.name, env: environment.name })
      : project.name
    : uiText('common.home');
  const missing = undefinedNames.length
    ? uiText('projectTree.move.warning.missing', {
        scope,
        names: undefinedNames.join(', '),
      })
    : '';
  const direction = !project ? 'out' : node.projectId ? 'other' : 'into';
  return {
    title: uiText(`projectTree.move.warning.title.${direction}`),
    question: uiText(`projectTree.move.warning.question.${direction}`),
    body,
    missing,
    info: false,
  };
}

function scopeText(project: Project | null): string {
  const environment = activeEnvironment(project);
  return project
    ? environment
      ? uiText('environments.scopeIn', { scope: project.name, env: environment.name })
      : project.name
    : uiText('common.home');
}

function requestMoveInfo(
  node: ConfigNode,
  requests: readonly RequestNode[],
  project: Project | null,
  globals: readonly VariableView[],
): CrossScopeWarning {
  const layers = variableLayers(globals, project);
  const names = new Set(requests.flatMap((r) => draftReferences(r)));
  const undefinedNames = [...names]
    .filter((name) => !lookupVariable(layers, name))
    .sort((a, b) => a.localeCompare(b));
  const target = project?.name ?? uiText('common.home');
  const direction = !project ? 'out' : node.projectId ? 'other' : 'into';
  return {
    title: uiText(`projectTree.move.warning.title.${direction}`),
    question: uiText(`projectTree.move.warning.question.${direction}`),
    body: uiText('requests.move.info', { name: node.name, target }),
    missing: undefinedNames.length
      ? uiText('projectTree.move.warning.missing', {
          scope: scopeText(project),
          names: undefinedNames.join(', '),
        })
      : '',
    info: true,
  };
}

/**
 * Where a moved node went, for the toast: "Payments (top level)" for a scope root, the path below
 * the scope within one ("Backend / Legacy"), the scope first across scopes ("Home / Lab").
 */
export function moveDestination(
  nodes: readonly ConfigNode[],
  projects: readonly Project[],
  target: Container,
  crossScope: boolean,
): string {
  const [scope, ...below] = containerPath(nodes, projects, target);
  if (!below.length) {
    return uiText('projectTree.topLevel', { scope });
  }
  return (crossScope ? [scope, ...below] : below).join(' / ');
}
