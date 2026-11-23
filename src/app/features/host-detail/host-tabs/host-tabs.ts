import { NgTemplateOutlet } from '@angular/common';
import { Component, computed, inject, input } from '@angular/core';
import { RouterLink } from '@angular/router';
import { TranslocoPipe, TranslocoService } from '@jsverse/transloco';
import { TuiButton, TuiCell, TuiHint, TuiIcon, TuiLoader, TuiTitle } from '@taiga-ui/core';
import { TuiStatus } from '@taiga-ui/kit';
import { TuiBlockStatus, TuiHeader } from '@taiga-ui/layout';
import { ConfigService } from '../../../core/ipc/config';
import type { EnvironmentView, Host } from '../../../core/ipc/config.models';
import { hostTarget } from '../../../core/ipc/connection';
import { SshService } from '../../../core/ipc/ssh';
import {
  type DeletedEnvironment,
  DeletedEnvironments,
} from '../../../shared/deleted-environments/deleted-environments';
import { EnvMarker } from '../../../shared/env-marker/env-marker';
import { compareEnvironments, findEnvironment } from '../../../shared/environment-kind';
import { uiText } from '../../../shared/ui-text';
import { HostConnector } from '../../host-connection/host-connector';
import { HostLauncher } from '../../host-connection/host-launcher';
import { tabTestSuffix } from '../../workspace/tab-strip/tab-strip';
import { statusWord } from '../../workspace/tab-status';
import { tabLabel } from '../../workspace/tab-titles';
import { Workspace, type WorkspaceTab } from '../../workspace/workspace';

/** The tabs of one connection of the host. */
interface TabGroup {
  readonly environmentId: string | null;
  readonly environment: EnvironmentView | null;
  readonly deletedEnvironment: DeletedEnvironment | null;
  readonly tabs: readonly WorkspaceTab[];
  /** Set for an open connection of another environment than the active one: it gets a Disconnect. */
  readonly disconnect: { readonly connectionId: string; readonly label: string } | null;
}

/** The host page's list of the host's workspace tabs, with New terminal and Files. */
@Component({
  imports: [
    EnvMarker,
    NgTemplateOutlet,
    RouterLink,
    TuiBlockStatus,
    TuiButton,
    TuiCell,
    TuiHeader,
    TuiHint,
    TuiIcon,
    TuiLoader,
    TuiStatus,
    TuiTitle,
    TranslocoPipe,
  ],
  selector: 'app-host-tabs',
  templateUrl: './host-tabs.html',
  styleUrl: './host-tabs.scss',
})
export class HostTabs {
  private readonly workspace = inject(Workspace);
  private readonly launcher = inject(HostLauncher);
  private readonly transloco = inject(TranslocoService);
  private readonly config = inject(ConfigService);
  private readonly ssh = inject(SshService);
  private readonly connector = inject(HostConnector);
  private readonly deleted = inject(DeletedEnvironments);

  readonly host = input.required<Host>();
  /** Connect stays the page's only primary action while the host is disconnected. */
  readonly connected = input(false);

  protected readonly tabs = computed(() => this.workspace.ofHost(this.host().id));
  private readonly project = computed(() => {
    const projectId = this.host().projectId;
    return projectId ? this.config.findProject(projectId) : null;
  });
  /** One group per connection, the active environment's first, in strip order inside each. */
  protected readonly groups = computed<TabGroup[]>(() => {
    const project = this.project();
    const active = project?.activeEnvironmentId ?? null;
    const byEnv = new Map<string | null, WorkspaceTab[]>();
    for (const tab of this.tabs()) {
      byEnv.set(tab.environmentId, [...(byEnv.get(tab.environmentId) ?? []), tab]);
    }
    const groups = [...byEnv].map(([environmentId, tabs]): TabGroup => {
      const environment = findEnvironment(project, environmentId);
      const { connectionId } = hostTarget(this.host(), project, environmentId);
      // A deleted environment's connection is being closed: no Disconnect for it.
      const open =
        environmentId !== active &&
        (!environmentId || !!environment) &&
        this.ssh.stateOf(connectionId) === 'connected';
      const name = environment?.name ?? uiText('environments.none');
      return {
        environmentId,
        environment,
        deletedEnvironment: environment ? null : this.deleted.find(environmentId),
        tabs,
        disconnect: open
          ? { connectionId, label: uiText('environments.disconnectIn', { env: name }) }
          : null,
      };
    });
    return groups.sort((a, b) => {
      if ((a.environmentId === active) !== (b.environmentId === active)) {
        return a.environmentId === active ? -1 : 1;
      }
      if (!a.environment || !b.environment) {
        return Number(!!a.environment) - Number(!!b.environment);
      }
      return compareEnvironments(a.environment, b.environment);
    });
  });
  protected readonly newAppearance = computed(() => (this.connected() ? 'primary' : 'secondary'));

  protected suffix(tab: WorkspaceTab, group: TabGroup): string {
    const env = group.environment ?? group.deletedEnvironment;
    return tabTestSuffix(tab, this.host().name, env?.name ?? null);
  }

  protected disconnect(connectionId: string): void {
    void this.connector.disconnect(connectionId);
  }

  protected label(tab: WorkspaceTab): string {
    return tabLabel(tab);
  }

  protected aria(tab: WorkspaceTab): string {
    const modified = tab.modified();
    const readOnly = tab.readOnly();
    const variant =
      modified && readOnly
        ? 'modifiedReadOnly'
        : modified
          ? 'modified'
          : readOnly
            ? 'readOnly'
            : 'plain';
    return this.transloco.translate(`hostDetail.tabs.aria.${variant}`, {
      label: tabLabel(tab),
      status: statusWord(tab.status()),
    });
  }

  protected newTerminal(): void {
    void this.launcher.newTerminal(this.host());
  }

  protected openFiles(): void {
    void this.launcher.openFiles(this.host());
  }

  protected activate(event: Event, tab: WorkspaceTab): void {
    event.preventDefault();
    void this.workspace.activate(tab);
  }
}
