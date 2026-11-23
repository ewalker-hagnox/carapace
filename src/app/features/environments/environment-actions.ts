import { inject, Service, signal } from '@angular/core';
import { Router } from '@angular/router';
import { TuiDialogService, TuiNotificationService } from '@taiga-ui/core';
import { PolymorpheusComponent } from '@taiga-ui/polymorpheus';
import { firstValueFrom } from 'rxjs';
import { ConfigService } from '../../core/ipc/config';
import type { EnvironmentKind, EnvironmentView, Project } from '../../core/ipc/config.models';
import { EditedFiles } from '../../core/ipc/edited-files';
import { ExternalEditsIpc } from '../../core/ipc/external-edits';
import { SshService } from '../../core/ipc/ssh';
import { DeletedEnvironments } from '../../shared/deleted-environments/deleted-environments';
import { confirmDestructive } from '../../shared/destructive-confirm/confirm-destructive';
import { notifyError } from '../../shared/save-error';
import { uiText } from '../../shared/ui-text';
import { deleteLines } from '../external-editor/edited-view';
import type { EnvironmentDialogData } from './environment-dialog/environment-dialog';

/** The Variables tab layer of an environment, "overview" or "project". */
export type VariablesLayer = 'overview' | 'project' | `env:${string}`;

export function environmentLayer(environmentId: string): VariablesLayer {
  return `env:${environmentId}`;
}

/** A layer the Variables tab opens on after a create or a duplicate. */
export interface OpenedEnvironment {
  readonly environmentId: string;
  /** A new, empty environment: "Add variable" takes the focus. */
  readonly focusAdd: boolean;
  /** A copy whose secret variables came without values. */
  readonly secretsNotCopied: boolean;
}

/**
 * Create, edit, duplicate, delete and activate the environments of a project. Shared by the header
 * selector and the project's Variables tab.
 */
@Service()
export class EnvironmentActions {
  private readonly config = inject(ConfigService);
  private readonly ssh = inject(SshService);
  private readonly external = inject(ExternalEditsIpc);
  private readonly edited = inject(EditedFiles);
  private readonly deleted = inject(DeletedEnvironments);
  private readonly dialogs = inject(TuiDialogService);
  private readonly alerts = inject(TuiNotificationService);
  private readonly router = inject(Router);

  /** Set before the Variables tab opens on a new layer; the tab consumes and clears it. */
  readonly opened = signal<OpenedEnvironment | null>(null);

  /** Opens the Variables tab on the new environment; the active environment does not change. */
  async create(project: Project): Promise<EnvironmentView | null> {
    const created = await this.openDialog(uiText('environments.dialog.title.create'), {
      mode: 'create',
      projectName: project.name,
      initial: null,
      save: (name, kind) => this.config.createEnvironment(project.id, name, kind),
    });
    if (created) {
      this.opened.set({ environmentId: created.id, focusAdd: true, secretsNotCopied: false });
      await this.openVariables(project.id, environmentLayer(created.id));
    }
    return created;
  }

  async edit(project: Project, env: EnvironmentView): Promise<EnvironmentView | null> {
    return this.openDialog(uiText('environments.dialog.title.edit'), {
      mode: 'edit',
      projectName: project.name,
      initial: env,
      save: (name, kind) => this.config.updateEnvironment(project.id, env.id, name, kind),
    });
  }

  /** Secret variables are copied by name only; opens the Variables tab on the copy. */
  async duplicate(project: Project, env: EnvironmentView): Promise<EnvironmentView | null> {
    const created = await this.openDialog(
      uiText('environments.dialog.title.duplicate', { name: env.name }),
      {
        mode: 'duplicate',
        projectName: project.name,
        initial: {
          name: uiText('environments.dialog.copyName', { name: env.name }),
          kind: env.kind,
        },
        save: (name, kind: EnvironmentKind) =>
          this.config.duplicateEnvironment(project.id, env.id, name, kind),
      },
    );
    if (created) {
      this.opened.set({
        environmentId: created.id,
        focusAdd: false,
        secretsNotCopied: env.variables.some((v) => v.kind === 'secret'),
      });
      await this.openVariables(project.id, environmentLayer(created.id));
    }
    return created;
  }

  /**
   * Confirms first; the backend closes its connections, stops its external edits and forgets its
   * secrets. Its tabs stay, ended, naming it; they cannot reconnect or save.
   */
  async delete(project: Project, env: EnvironmentView): Promise<boolean> {
    const connections = this.ssh
      .connected()
      .filter((c) => c.environmentId === env.id)
      .map((c) => c.connectionId);
    const affected = await this.external
      .affected({ kind: 'environment', id: env.id })
      .catch(() => []);
    const content = [
      uiText('environments.delete.content', { name: env.name, count: env.variables.length }),
      connections.length
        ? uiText('environments.delete.connections', { count: connections.length })
        : '',
    ]
      .filter(Boolean)
      .join(' ');
    const confirmed = await confirmDestructive(this.dialogs, uiText('environments.delete.label'), {
      content: content + deleteLines(affected),
      yes: uiText('common.delete'),
      no: uiText('common.cancel'),
    });
    if (!confirmed) {
      return false;
    }
    try {
      await this.config.deleteEnvironment(project.id, env.id);
    } catch (err) {
      notifyError(this.alerts, err, uiText('environments.delete.failed'));
      return false;
    }
    this.deleted.add(env.id, env);
    // Applied at once: the backend's own events for these follow, with the same result.
    connections.forEach((id) => this.ssh.ended(id, 'user'));
    this.edited.remove(
      this.edited
        .files()
        .filter((f) => f.environmentId === env.id)
        .map((f) => f.id),
    );
    return true;
  }

  /** Never touches open connections. Resolves false (after a toast) when the choice was not saved. */
  async makeActive(project: Project, environmentId: string | null): Promise<boolean> {
    if (project.activeEnvironmentId === environmentId) {
      return true;
    }
    try {
      await this.config.setActiveEnvironment(project.id, environmentId);
      return true;
    } catch (err) {
      notifyError(this.alerts, err, uiText('environments.select.notChanged'));
      return false;
    }
  }

  openVariables(
    projectId: string,
    layer: VariablesLayer,
    add: readonly string[] = [],
  ): Promise<boolean> {
    return this.router.navigate(['/projects', projectId, 'variables'], {
      queryParams: { layer, add: add.length ? add.join(',') : null },
    });
  }

  private async openDialog(
    label: string,
    data: EnvironmentDialogData,
  ): Promise<EnvironmentView | null> {
    const { EnvironmentDialog } = await import('./environment-dialog/environment-dialog');
    return firstValueFrom(
      this.dialogs.open<EnvironmentView | null>(new PolymorpheusComponent(EnvironmentDialog), {
        label,
        size: 's',
        data,
      }),
      { defaultValue: null },
    );
  }
}
