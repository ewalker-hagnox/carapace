import { Component, computed, inject, input, signal } from '@angular/core';
import { toSignal } from '@angular/core/rxjs-interop';
import { NavigationEnd, Router, RouterLink, RouterLinkActive, RouterOutlet } from '@angular/router';
import { filter, map } from 'rxjs';
import { TuiButton, TuiDataList, TuiDropdown, TuiHint, TuiTitle } from '@taiga-ui/core';
import { TuiSkeleton, TuiTabs } from '@taiga-ui/kit';
import { TuiBlockStatus, TuiHeader } from '@taiga-ui/layout';
import { TranslocoPipe } from '@jsverse/transloco';
import { ConfigService } from '../../../core/ipc/config';
import { SshService } from '../../../core/ipc/ssh';
import { connectedCounts } from '../../../shared/connection-status';
import { statsText } from '../../dashboard/board';
import { DataTransferActions } from '../../data-transfer/data-transfer-actions';
import { EnvironmentActions } from '../../environments/environment-actions';
import { countNodes } from '../../project-tree/node-tree';
import { ProjectActions } from '../../project-tree/project-actions';
import { errorText } from '../../../shared/save-error';

/** `/projects/:projectId`: the project dashboard, its header and the Hosts / Requests / Variables tabs. */
@Component({
  imports: [
    RouterLink,
    RouterLinkActive,
    RouterOutlet,
    TuiBlockStatus,
    TuiButton,
    TuiDataList,
    TuiDropdown,
    TuiHeader,
    TuiHint,
    TuiSkeleton,
    TuiTabs,
    TuiTitle,
    TranslocoPipe,
  ],
  selector: 'app-project-home',
  templateUrl: './project-home.html',
  styleUrl: './project-home.scss',
})
export class ProjectHome {
  private readonly config = inject(ConfigService);
  private readonly ssh = inject(SshService);
  private readonly actions = inject(ProjectActions);
  private readonly transfer = inject(DataTransferActions);
  private readonly environments = inject(EnvironmentActions);
  private readonly router = inject(Router);

  readonly projectId = input.required<string>();

  protected readonly menuOpen = signal(false);
  protected readonly loaded = this.config.loaded;
  protected readonly project = computed(() => this.config.findProject(this.projectId()));
  protected readonly notFound = computed(() => !this.project() && this.config.loaded());
  protected readonly loadError = computed(() => {
    const err = this.config.loadError();
    return err && !this.config.loaded() ? errorText(err) : null;
  });
  private readonly nodes = computed(() =>
    this.config.nodes().filter((n) => n.projectId === this.projectId()),
  );
  protected readonly empty = computed(() => this.nodes().length === 0);
  protected readonly hasRequests = computed(() => this.nodes().some((n) => n.kind === 'request'));

  private readonly url = toSignal(
    this.router.events.pipe(
      filter((e) => e instanceof NavigationEnd),
      map(() => this.router.url),
    ),
    { initialValue: this.router.url },
  );
  /** The header's primary button follows the tab (spec S8). */
  protected readonly onRequests = computed(() => this.url().split(/[?#]/)[0].endsWith('/requests'));

  protected readonly stats = computed(() => {
    const counts = countNodes(this.nodes());
    const connected =
      connectedCounts(this.config.hosts(), this.ssh.connected()).get(this.projectId()) ?? 0;
    return statsText({ ...counts, connected });
  });

  protected newHost(): void {
    this.actions.addHost({ projectId: this.projectId(), parentId: null });
  }

  protected newRequest(): void {
    this.actions.addRequest({ projectId: this.projectId(), parentId: null });
  }

  protected newRequestFromMenu(): void {
    this.menuOpen.set(false);
    this.newRequest();
  }

  protected newCollection(): void {
    this.menuOpen.set(false);
    this.actions.addCollection({ projectId: this.projectId(), parentId: null });
  }

  protected newEnvironment(): void {
    this.menuOpen.set(false);
    const project = this.project();
    if (project) {
      void this.environments.create(project);
    }
  }

  protected rename(): void {
    this.menuOpen.set(false);
    const project = this.project();
    if (project) {
      this.actions.renameProject(project);
    }
  }

  protected exportProject(): void {
    this.menuOpen.set(false);
    void this.transfer.exportData({ kind: 'project', projectId: this.projectId() });
  }

  protected remove(): void {
    this.menuOpen.set(false);
    const project = this.project();
    if (project) {
      void this.actions.deleteProject(project);
    }
  }

  protected retry(): void {
    // A failure stays visible through `loadError`.
    this.config.load().catch(() => undefined);
  }
}
