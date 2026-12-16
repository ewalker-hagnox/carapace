import { inject, Service } from '@angular/core';
import { ConfigService } from '../../core/ipc/config';
import type { RequestNode } from '../../core/ipc/config.models';
import { HttpService } from '../../core/ipc/http';
import { uiText } from '../../shared/ui-text';
import { MoveLauncher } from '../project-tree/move-launcher';
import { ancestors } from '../project-tree/node-tree';
import { ProjectActions } from '../project-tree/project-actions';
import { SidebarState } from '../sidebar/sidebar-state';
import { Workspace, type WorkspaceTab } from '../workspace/workspace';
import type { TabMenuEntry } from '../workspace/workspace-actions';
import { RequestDoc } from './request-doc';

export function requestTabKey(requestId: string): string {
  return `request:${requestId}`;
}

/** Opens request tabs; loaded with the first one, so the request model stays out of the shell. */
@Service()
export class RequestDocs {
  private readonly workspace = inject(Workspace);
  private readonly config = inject(ConfigService);
  private readonly http = inject(HttpService);
  private readonly actions = inject(ProjectActions);
  private readonly moves = inject(MoveLauncher);
  private readonly sidebar = inject(SidebarState);

  /** Added right after the active tab, so it lands next to what the user was looking at. */
  open(node: RequestNode): WorkspaceTab {
    const existing = this.workspace.byKey(requestTabKey(node.id));
    if (existing) {
      return existing;
    }
    const doc = new RequestDoc({ config: this.config, http: this.http }, node);
    return this.workspace.add({
      key: requestTabKey(node.id),
      kind: 'request',
      hostId: node.id,
      label: node.name,
      status: doc.status,
      modified: doc.modified,
      request: doc,
      after: this.workspace.active(),
      exitRoute: () => {
        const projectId = doc.projectId();
        return projectId ? ['/projects', projectId, 'requests'] : ['/'];
      },
      menu: () => this.menu(node.id),
      dispose: () => doc.dispose(),
    });
  }

  /** The request's own tab menu entries (spec S2); here so the shell does not carry them. */
  private menu(requestId: string): TabMenuEntry[] {
    const request = this.config.findRequest(requestId);
    if (!request) {
      return [];
    }
    return [
      {
        id: 'tab-menu-rename',
        label: uiText('requests.menu.rename'),
        icon: '@tui.pencil',
        separated: true,
        run: () => this.actions.renameRequest(request, { sidebarFocus: false }),
      },
      {
        id: 'tab-menu-duplicate',
        label: uiText('requests.menu.duplicate'),
        icon: '@tui.copy',
        run: () => void this.actions.duplicateRequest(request),
      },
      {
        id: 'tab-menu-move',
        label: uiText('requests.menu.move'),
        icon: '@tui.folder-input',
        run: () => void this.moves.openDialog(request),
      },
      {
        id: 'tab-menu-reveal',
        label: uiText('requests.menu.reveal'),
        icon: '@tui.list-tree',
        run: () => {
          this.sidebar.expand(ancestors(this.config.nodes(), request.id).map((c) => c.id));
          this.sidebar.focus(request.id);
        },
      },
      {
        id: 'tab-menu-delete',
        label: uiText('requests.menu.delete'),
        icon: '@tui.trash',
        separated: true,
        run: () => void this.actions.deleteRequest(request, { sidebarFocus: false }),
      },
    ];
  }
}
