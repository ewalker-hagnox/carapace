import type {
  ConfigNode,
  EnvironmentView,
  Host,
  HttpMethod,
  Project,
  RequestNode,
} from '../../core/ipc/config.models';
import type { DeletedEnvironment } from '../../shared/deleted-environments/deleted-environments';
import { environmentLabel, findEnvironment } from '../../shared/environment-kind';
import { ancestors } from '../project-tree/node-tree';
import { uiText } from '../../shared/ui-text';
import { statusWord } from './tab-status';
import type { WorkspaceTab } from './workspace';

/** The number of a terminal tab, from its key `terminal:{hostId}:{env}:{n}`. */
export function terminalNumber(tab: WorkspaceTab): string | null {
  return tab.kind === 'terminal' ? (/:(\d+)$/.exec(tab.key)?.[1] ?? null) : null;
}

/** "Terminal 2" and "Files" in the active language; an editor tab is its file name. */
export function tabLabel(tab: WorkspaceTab): string {
  if (tab.kind === 'files') {
    return uiText('workspace.tab.files');
  }
  const n = terminalNumber(tab);
  return n === null ? tab.label : uiText('workspace.tab.terminal', { n });
}

export interface TabTitle {
  /** Collections above the host, `a / b`; empty at the scope root. */
  readonly path: string;
  readonly host: string;
  readonly label: string;
  /** The environment of the tab's connection, null for none (or when it no longer exists). */
  readonly environment: EnvironmentView | null;
  /** The tab's environment when it was deleted while the tab was open. */
  readonly deletedEnvironment: DeletedEnvironment | null;
  /** The draft method of a request tab, shown as its badge. */
  readonly method: HttpMethod | null;
  /** `{path} / {host} · {label}`, `{path} / {name}` for a request. */
  readonly title: string;
  /** Scope, path, title, environment, status word, and for editors `host:/path`. */
  readonly hint: string;
  /** Hint plus modified / read-only. */
  readonly aria: string;
}

function parentName(path: string): string {
  const parts = path.split('/').filter(Boolean);
  return parts.length > 1 ? parts[parts.length - 2] : '';
}

/** Titles of all tabs; editors of one host with the same file name show their parent folder. */
export function tabTitles(
  tabs: readonly WorkspaceTab[],
  hosts: readonly Host[],
  projects: readonly Project[],
  nodes: readonly ConfigNode[],
  deleted: ReadonlyMap<string, DeletedEnvironment> = new Map(),
): ReadonlyMap<string, TabTitle> {
  const byId = new Map(hosts.map((h) => [h.id, h]));
  const editorNames = new Map<string, number>();
  for (const tab of tabs) {
    if (tab.kind === 'edit') {
      const key = `${tab.hostId}\n${tab.label}`;
      editorNames.set(key, (editorNames.get(key) ?? 0) + 1);
    }
  }
  const titles = new Map<string, TabTitle>();
  for (const tab of tabs) {
    if (tab.kind === 'request') {
      titles.set(tab.id, requestTitle(tab, projects, nodes));
      continue;
    }
    const host = byId.get(tab.hostId);
    const hostName = host?.name ?? uiText('workspace.tab.unknownHost');
    const repeated = (editorNames.get(`${tab.hostId}\n${tab.label}`) ?? 0) > 1;
    const parent = tab.path ? parentName(tab.path) : '';
    const label =
      tab.kind === 'edit' && repeated && parent ? `${parent}/${tab.label}` : tabLabel(tab);
    const path = host
      ? ancestors(nodes, host.id)
          .map((c) => c.name)
          .join(' / ')
      : '';
    const title = `${path ? `${path} / ` : ''}${hostName} · ${label}`;
    const project = host?.projectId ? projects.find((p) => p.id === host.projectId) : null;
    const scope = !host
      ? ''
      : host.projectId
        ? (project?.name ?? uiText('workspace.tab.unknownProject'))
        : uiText('common.home');
    const environment = findEnvironment(project, tab.environmentId);
    const gone = (!environment && tab.environmentId && deleted.get(tab.environmentId)) || null;
    // "No environment" only where the project has environments: elsewhere it says nothing. A
    // deleted environment is not "none": the tab still names it.
    const envText = environment
      ? environmentLabel(environment)
      : gone
        ? uiText('environments.marker.deleted', { name: gone.name })
        : !tab.environmentId && project?.environments.length
          ? uiText('environments.none')
          : '';
    const where = tab.path ? `, ${hostName}:${tab.path}` : '';
    const status = statusWord(tab.status());
    const hint = `${scope ? `${scope} / ` : ''}${title}${envText ? ` — ${envText}` : ''} — ${status}${where}`;
    const extra = modifiedSuffix(tab);
    titles.set(tab.id, {
      path,
      host: hostName,
      label,
      environment,
      deletedEnvironment: gone,
      method: null,
      title,
      hint,
      aria: `${hint}${extra}`,
    });
  }
  return titles;
}

function modifiedSuffix(tab: WorkspaceTab): string {
  return [
    tab.modified() ? uiText('workspace.tab.modified') : '',
    tab.readOnly() ? uiText('workspace.tab.readOnly') : '',
  ]
    .filter(Boolean)
    .map((part) => `, ${part}`)
    .join('');
}

/** `{scope} / {path} / {method} {name} — {status}`; no environment, the header carries it. */
function requestTitle(
  tab: WorkspaceTab,
  projects: readonly Project[],
  nodes: readonly ConfigNode[],
): TabTitle {
  const node = nodes.find((n): n is RequestNode => n.id === tab.hostId && n.kind === 'request');
  const name = node?.name ?? tab.label;
  const path = node
    ? ancestors(nodes, node.id)
        .map((c) => c.name)
        .join(' / ')
    : '';
  const project = node?.projectId ? projects.find((p) => p.id === node.projectId) : null;
  const scope = !node
    ? ''
    : node.projectId
      ? (project?.name ?? uiText('workspace.tab.unknownProject'))
      : uiText('common.home');
  const title = `${path ? `${path} / ` : ''}${name}`;
  const status = statusWord(tab.status());
  // The draft's method, what Send will use; the sidebar and cards show the saved one (spec S2).
  const method = tab.request?.draft().method ?? node?.method ?? null;
  const hint = `${scope ? `${scope} / ` : ''}${path ? `${path} / ` : ''}${method ? `${method} ` : ''}${name}${status ? ` — ${status}` : ''}`;
  return {
    path,
    host: '',
    label: name,
    environment: null,
    deletedEnvironment: null,
    method,
    title,
    hint,
    aria: `${hint}${modifiedSuffix(tab)}`,
  };
}

/** "nginx.conf (vps), Get user (request)", at most five names, then "and N more". */
export function unsavedNames(
  tabs: readonly WorkspaceTab[],
  hostName: (hostId: string) => string,
): string {
  const names = tabs.map((t) =>
    t.kind === 'request'
      ? uiText('workspace.unsaved.request', { name: t.request?.name() ?? t.label })
      : `${t.label} (${hostName(t.hostId)})`,
  );
  const shown = names.slice(0, 5).join(', ');
  return names.length > 5
    ? uiText('workspace.unsaved.names', { shown, more: names.length - 5 })
    : shown;
}
