import { NgTemplateOutlet } from '@angular/common';
import {
  Component,
  computed,
  effect,
  inject,
  input,
  signal,
  untracked,
  viewChild,
} from '@angular/core';
import { TranslocoPipe } from '@jsverse/transloco';
import { TuiTable } from '@taiga-ui/addon-table';
import { TuiItem } from '@taiga-ui/cdk';
import {
  TuiButton,
  TuiDataList,
  TuiDialogService,
  TuiDropdown,
  TuiHint,
  TuiIcon,
  TuiNotification,
  TuiTitle,
} from '@taiga-ui/core';
import { TuiSkeleton, TuiTabs, TuiTabsWithMore } from '@taiga-ui/kit';
import { TuiHeader } from '@taiga-ui/layout';
import { ConfigService } from '../../../core/ipc/config';
import type { EnvironmentView, VariableScope } from '../../../core/ipc/config.models';
import { ContextMenuTarget } from '../../../shared/context-menu/context-menu-target';
import { isMenuKey, openContextMenuAt } from '../../../shared/context-menu/context-menu';
import { EnvMarker } from '../../../shared/env-marker/env-marker';
import { kindLabel, sortEnvironments } from '../../../shared/environment-kind';
import { VARIABLE_NAME } from '../../../shared/template';
import { uiText } from '../../../shared/ui-text';
import {
  environmentGaps,
  type LayerHint,
  layerHints,
  type NamedKind,
  suggestedKind,
  variablesOverview,
} from '../../../shared/variable-overview';
import {
  EnvironmentActions,
  environmentLayer,
  type VariablesLayer,
} from '../../environments/environment-actions';
import { monoParts } from '../../project-tree/text-parts';
import { confirmDiscard } from '../discard-confirm';
import type { LeaveGuarded } from '../unsaved-changes-guard';
import { VariablesEditor } from '../variables-editor/variables-editor';
import { type OverviewAdd, VariablesOverview } from '../variables-overview/variables-overview';

type Layer =
  | { readonly id: 'overview'; readonly kind: 'overview' }
  | { readonly id: 'project'; readonly kind: 'project' }
  | { readonly id: VariablesLayer; readonly kind: 'environment'; readonly env: EnvironmentView };

const OVERVIEW: Layer = { id: 'overview', kind: 'overview' };
const PROJECT: Layer = { id: 'project', kind: 'project' };

function isPlainKey(event: KeyboardEvent): boolean {
  return !event.ctrlKey && !event.altKey && !event.metaKey && !event.shiftKey;
}

/**
 * `/projects/:projectId/variables`: the layers of a project's variables (Overview, Project, one
 * per environment), picked with the `layer` query param; `add=a,b` appends rows to that layer.
 */
@Component({
  imports: [
    ContextMenuTarget,
    EnvMarker,
    NgTemplateOutlet,
    TranslocoPipe,
    TuiButton,
    TuiDataList,
    TuiDropdown,
    TuiHeader,
    TuiHint,
    TuiIcon,
    TuiItem,
    TuiNotification,
    TuiSkeleton,
    TuiTable,
    TuiTabs,
    TuiTitle,
    VariablesEditor,
    VariablesOverview,
  ],
  selector: 'app-project-variables',
  styleUrl: './project-variables.scss',
  templateUrl: './project-variables.html',
})
export class ProjectVariables implements LeaveGuarded {
  private readonly config = inject(ConfigService);
  private readonly actions = inject(EnvironmentActions);
  private readonly dialogs = inject(TuiDialogService);

  readonly projectId = input.required<string>();
  /** Query param: `overview`, `project` or `env:<id>`; unknown or absent picks the default. */
  readonly layer = input<string>();
  /** Query param: comma-separated names to append to the layer. */
  readonly add = input<string>();

  private readonly editor = viewChild(VariablesEditor);
  private readonly strip = viewChild(TuiTabsWithMore);

  protected readonly loaded = this.config.loaded;
  protected readonly project = computed(() => this.config.findProject(this.projectId()));
  protected readonly environments = computed(() =>
    sortEnvironments(this.project()?.environments ?? []),
  );
  /** Hosts and requests of the project: both use its variables. */
  private readonly hosts = computed(() => [
    ...this.config.hosts().filter((h) => h.projectId === this.projectId()),
    ...this.config.requests().filter((r) => r.projectId === this.projectId()),
  ]);

  /** Overview first when the project has environments; then Project, then each environment. */
  protected readonly layers = computed<readonly Layer[]>(() => {
    const envs = this.environments().map((env): Layer => ({
      id: environmentLayer(env.id),
      kind: 'environment',
      env,
    }));
    return envs.length ? [OVERVIEW, PROJECT, ...envs] : [PROJECT];
  });
  protected readonly current = computed(
    () => this.layers().find((l) => l.id === this.layer()) ?? this.layers()[0],
  );
  protected readonly activeIndex = computed(() => this.layers().indexOf(this.current()));
  protected readonly environment = computed(() => {
    const current = this.current();
    return current.kind === 'environment' ? current.env : null;
  });

  protected readonly scope = computed<VariableScope | null>(() => {
    const projectId = this.projectId();
    const current = this.current();
    if (current.kind === 'environment') {
      return { kind: 'environment', projectId, environmentId: current.env.id };
    }
    return current.kind === 'project' ? { kind: 'project', projectId } : null;
  });
  protected readonly variables = computed(
    () => this.environment()?.variables ?? this.project()?.variables ?? [],
  );

  protected readonly overview = computed(() => {
    const project = this.project();
    return project ? variablesOverview(this.config.variables(), project, this.hosts()) : null;
  });

  protected readonly hints = computed(() => {
    const project = this.project();
    const current = this.current();
    if (!project || current.kind === 'overview') {
      return new Map<string, string>();
    }
    const hints = layerHints(this.config.variables(), project, { kind: current.kind });
    return new Map([...hints].map(([name, hint]) => [name, hintText(hint)]));
  });

  protected readonly gaps = computed(() => {
    const project = this.project();
    const env = this.environment();
    return project && env
      ? environmentGaps(this.config.variables(), project, env.id, this.hosts())
      : null;
  });

  protected readonly prefill = computed<readonly NamedKind[]>(() => {
    const project = this.project();
    if (!project || !this.scope()) {
      return [];
    }
    const names = (this.add() ?? '')
      .split(',')
      .map((name) => name.trim())
      .filter((name) => VARIABLE_NAME.test(name));
    return [...new Set(names)].map((name) => ({
      name,
      kind: suggestedKind(name, this.config.variables(), project, this.hosts()),
    }));
  });

  /** "Host fields use them as ${name}. Project variables win over global ones." */
  protected readonly description = computed(() =>
    monoParts('variables.page.projectWins', { example: '${name}' }),
  );

  /** The environment whose copy came without secret values, until its layer is saved. */
  private readonly secretsNotCopied = signal<string | null>(null);
  protected readonly showDuplicateNotice = computed(
    () => !!this.environment() && this.secretsNotCopied() === this.environment()?.id,
  );

  protected readonly headerMenuOpen = signal(false);
  /** The environment tab a context menu is about. */
  protected readonly menuEnvironment = signal<EnvironmentView | null>(null);

  constructor() {
    effect(() => {
      const opened = this.actions.opened();
      const env = this.environment();
      const editor = this.editor();
      if (!opened || !env || !editor || opened.environmentId !== env.id) {
        return;
      }
      untracked(() => {
        this.actions.opened.set(null);
        this.secretsNotCopied.set(opened.secretsNotCopied ? env.id : null);
        if (opened.focusAdd) {
          editor.focusAdd();
        }
      });
    });
  }

  async canLeave(): Promise<boolean> {
    return !this.editor()?.dirty() || confirmDiscard(this.dialogs);
  }

  protected kindWord(env: EnvironmentView): string {
    return kindLabel(env.kind);
  }

  protected readonly noop = (): void => undefined;

  /** Tabs Taiga moved into More. */
  protected hiddenCount(): number {
    const strip = this.strip();
    return strip ? this.layers().filter((_, i) => strip.shouldShow(i)).length : 0;
  }

  protected async select(index: number): Promise<void> {
    const target = this.layers()[index];
    if (!target || target === this.current()) {
      return;
    }
    if (!(await this.open(target.id))) {
      this.strip()?.activeItemIndex.set(this.activeIndex());
    }
  }

  protected open(layer: VariablesLayer, add: readonly string[] = []): Promise<boolean> {
    return this.actions.openVariables(this.projectId(), layer, add);
  }

  protected onOverviewAdd({ name, layer }: OverviewAdd): void {
    void this.open(layer, [name]);
  }

  protected onSaved(): void {
    this.secretsNotCopied.set(null);
  }

  protected newEnvironment(): void {
    const project = this.project();
    if (project) {
      void this.actions.create(project);
    }
  }

  protected makeActive(env: EnvironmentView): void {
    const project = this.project();
    if (project) {
      void this.actions.makeActive(project, env.id);
    }
  }

  protected edit(env: EnvironmentView): void {
    this.headerMenuOpen.set(false);
    const project = this.project();
    if (project) {
      void this.actions.edit(project, env);
    }
  }

  protected duplicate(env: EnvironmentView): void {
    this.headerMenuOpen.set(false);
    const project = this.project();
    if (project) {
      void this.actions.duplicate(project, env);
    }
  }

  protected remove(env: EnvironmentView): void {
    this.headerMenuOpen.set(false);
    const project = this.project();
    if (project) {
      void this.actions.delete(project, env);
    }
  }

  protected onContextTarget(row: HTMLElement | null): void {
    this.headerMenuOpen.set(false);
    const id = row?.dataset['env'];
    this.menuEnvironment.set(this.environments().find((e) => e.id === id) ?? null);
  }

  protected onTabKeydown(event: KeyboardEvent, env: EnvironmentView): void {
    if (event.key === 'F2' && isPlainKey(event)) {
      event.preventDefault();
      this.edit(env);
    } else if (event.key === 'Delete' && isPlainKey(event)) {
      event.preventDefault();
      this.remove(env);
    } else if (isMenuKey(event)) {
      event.preventDefault();
      openContextMenuAt(event.currentTarget as HTMLElement);
    }
  }
}

function hintText(hint: LayerHint): string {
  switch (hint.kind) {
    case 'overridesProject':
      return uiText('variables.hints.overridesProject');
    case 'overridesGlobal':
      return uiText('variables.hints.overridesGlobal');
    case 'overriddenIn':
      return uiText('variables.hints.overriddenIn', {
        names: hint.environments.map((e) => e.name).join(', '),
      });
  }
}
