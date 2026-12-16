import { Component, computed, inject, input, linkedSignal, viewChild } from '@angular/core';
import { TranslocoPipe } from '@jsverse/transloco';
import { TuiButton } from '@taiga-ui/core';
import { TuiSkeleton } from '@taiga-ui/kit';
import { TuiBlockStatus, TuiCardLarge } from '@taiga-ui/layout';
import { ConfigService } from '../../../core/ipc/config';
import { uiText } from '../../../shared/ui-text';
import { countRequests, filterRequestGroups, requestGroups } from '../../dashboard/board';
import { HostsToolbar } from '../../dashboard/hosts-toolbar/hosts-toolbar';
import { RequestGroups } from '../../dashboard/request-groups/request-groups';
import { scopeTree } from '../../project-tree/node-tree';
import { ProjectActions } from '../../project-tree/project-actions';
import { RequestLauncher } from '../../requests/request-launcher';

/** The project dashboard's Requests tab: requests as cards grouped by collection, with search. */
@Component({
  imports: [
    HostsToolbar,
    RequestGroups,
    TranslocoPipe,
    TuiBlockStatus,
    TuiButton,
    TuiCardLarge,
    TuiSkeleton,
  ],
  selector: 'app-project-requests',
  styleUrl: './project-requests.scss',
  templateUrl: './project-requests.html',
})
export class ProjectRequests {
  private readonly config = inject(ConfigService);
  private readonly actions = inject(ProjectActions);
  private readonly launcher = inject(RequestLauncher);

  readonly projectId = input.required<string>();

  private readonly toolbar = viewChild(HostsToolbar);
  protected readonly placeholders = [1, 2, 3];

  protected readonly query = linkedSignal({ source: this.projectId, computation: () => '' });

  protected readonly loaded = this.config.loaded;
  private readonly project = computed(() => this.config.findProject(this.projectId()));
  private readonly nodes = computed(() =>
    this.config.nodes().filter((n) => n.projectId === this.projectId()),
  );
  private readonly groups = computed(() =>
    requestGroups(scopeTree(this.nodes(), this.projectId()), this.project()?.name ?? '', false),
  );
  private readonly total = computed(() => countRequests(this.groups()));
  protected readonly empty = computed(() => this.total() === 0);
  protected readonly trimmedQuery = computed(() => this.query().trim());
  protected readonly visible = computed(() => filterRequestGroups(this.groups(), this.query()));
  /** "3 of 3 requests", shown even without a search (spec S8). */
  protected readonly count = computed(() =>
    uiText('requests.dashboard.count', {
      shown: countRequests(this.visible()),
      total: this.total(),
    }),
  );

  protected newRequest(): void {
    this.actions.addRequest({ projectId: this.projectId(), parentId: null });
  }

  protected openFirst(): void {
    const request = this.visible()[0]?.requests[0];
    if (request) {
      void this.launcher.open(request.id);
    }
  }

  protected clearSearch(): void {
    this.query.set('');
    this.toolbar()?.focus();
  }

  protected focusSearch(): void {
    this.toolbar()?.focus();
  }
}
