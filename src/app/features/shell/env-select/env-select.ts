import { LiveAnnouncer } from '@angular/cdk/a11y';
import { Component, computed, inject, input, signal } from '@angular/core';
import { TranslocoPipe } from '@jsverse/transloco';
import { TuiButton, TuiDataList, TuiDropdown } from '@taiga-ui/core';
import { TuiChevron, TuiStatus } from '@taiga-ui/kit';
import { ConfigService } from '../../../core/ipc/config';
import type { EnvironmentView, Project } from '../../../core/ipc/config.models';
import { SshService } from '../../../core/ipc/ssh';
import { EnvMarker } from '../../../shared/env-marker/env-marker';
import { activeEnvironment, kindLabel, sortEnvironments } from '../../../shared/environment-kind';
import { uiText } from '../../../shared/ui-text';
import { EnvironmentActions } from '../../environments/environment-actions';

/** Header selector of the active environment of the current project. */
@Component({
  imports: [EnvMarker, TranslocoPipe, TuiButton, TuiChevron, TuiDataList, TuiDropdown, TuiStatus],
  selector: 'app-env-select',
  styleUrl: './env-select.scss',
  templateUrl: './env-select.html',
})
export class EnvSelect {
  private readonly config = inject(ConfigService);
  private readonly ssh = inject(SshService);
  private readonly actions = inject(EnvironmentActions);
  private readonly announcer = inject(LiveAnnouncer);

  readonly project = input.required<Project>();

  protected readonly open = signal(false);
  protected readonly disabled = this.config.loading;
  protected readonly environments = computed(() => sortEnvironments(this.project().environments));
  protected readonly active = computed(() => activeEnvironment(this.project()));
  protected readonly ariaLabel = computed(() => {
    const env = this.active();
    return env
      ? uiText('environments.select.label', { name: env.name, kind: env.kind })
      : uiText('environments.select.labelNone');
  });
  private readonly openCounts = computed(() => {
    const counts = new Map<string, number>();
    for (const { environmentId } of this.ssh.connected()) {
      if (environmentId) {
        counts.set(environmentId, (counts.get(environmentId) ?? 0) + 1);
      }
    }
    return counts;
  });

  protected kind(env: EnvironmentView): string {
    return kindLabel(env.kind);
  }

  protected connections(env: EnvironmentView): number {
    return this.openCounts().get(env.id) ?? 0;
  }

  protected connectionsLabel(env: EnvironmentView): string {
    return uiText('shell.projectSelect.openConnections', { count: this.connections(env) });
  }

  protected isActive(env: EnvironmentView | null): boolean {
    return (env?.id ?? null) === this.project().activeEnvironmentId;
  }

  protected async choose(env: EnvironmentView | null): Promise<void> {
    this.open.set(false);
    if (this.isActive(env)) {
      return;
    }
    if (await this.actions.makeActive(this.project(), env?.id ?? null)) {
      void this.announcer.announce(
        env
          ? uiText('environments.select.announce', { name: env.name })
          : uiText('environments.select.announceNone'),
        'polite',
      );
    }
  }

  protected create(): void {
    this.open.set(false);
    void this.actions.create(this.project());
  }

  protected manage(): void {
    this.open.set(false);
    void this.actions.openVariables(this.project().id, 'overview');
  }
}
