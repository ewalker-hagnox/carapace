import {
  Component,
  computed,
  ElementRef,
  inject,
  input,
  output,
  signal,
  viewChild,
} from '@angular/core';
import { TranslocoPipe } from '@jsverse/transloco';
import { TuiButton, TuiDataList, TuiDropdown, TuiHint, TuiLink, TuiTitle } from '@taiga-ui/core';
import { TuiBadge, TuiStatus } from '@taiga-ui/kit';
import { TuiCardLarge, TuiHeader } from '@taiga-ui/layout';
import { ConfigService } from '../../../core/ipc/config';
import type { RequestNode } from '../../../core/ipc/config.models';
import { LanguageService } from '../../../core/i18n/language';
import { activeEnvironment } from '../../../shared/environment-kind';
import { MethodBadge } from '../../../shared/method-badge/method-badge';
import { variableLayers } from '../../../shared/template';
import { uiText } from '../../../shared/ui-text';
import { MoveLauncher } from '../../project-tree/move-launcher';
import { ProjectActions } from '../../project-tree/project-actions';
import { RequestLauncher } from '../../requests/request-launcher';
import { definitionOf, formatDuration, statusAppearance } from '../../requests/request-model';
import { previewRequest } from '../../requests/request-preview';
import { Workspace } from '../../workspace/workspace';

interface CardMenuEntry {
  readonly id: string;
  readonly label: string;
  readonly icon: string;
  readonly separated?: boolean;
  readonly run: () => void;
}

type LastSend =
  | {
      readonly kind: 'done';
      readonly status: string;
      readonly appearance: string;
      readonly ms: string;
      readonly time: string;
    }
  | { readonly kind: 'note' | 'failed'; readonly text: string; readonly time: string };

let cards = 0;

/** A request on a dashboard: method, resolved URL and the last response of its open tab. */
@Component({
  imports: [
    MethodBadge,
    TranslocoPipe,
    TuiBadge,
    TuiButton,
    TuiCardLarge,
    TuiDataList,
    TuiDropdown,
    TuiHeader,
    TuiHint,
    TuiLink,
    TuiStatus,
    TuiTitle,
  ],
  selector: 'app-request-card',
  styleUrl: './request-card.scss',
  templateUrl: './request-card.html',
  host: { '(keydown)': 'onKeydown($event)' },
})
export class RequestCard {
  private readonly config = inject(ConfigService);
  private readonly workspace = inject(Workspace);
  private readonly launcher = inject(RequestLauncher);
  private readonly actions = inject(ProjectActions);
  private readonly moves = inject(MoveLauncher);
  private readonly language = inject(LanguageService);

  readonly request = input.required<RequestNode>();
  /** Emitted once the request is deleted from this card's menu. */
  readonly deleted = output<RequestNode>();

  private readonly menuButton = viewChild.required<ElementRef<HTMLElement>>('menuButton');
  private readonly nameLink = viewChild.required<ElementRef<HTMLElement>>('nameLink');

  protected readonly nameId = `request-card-${++cards}`;
  protected readonly menuOpen = signal(false);

  private readonly project = computed(() => {
    const projectId = this.request().projectId;
    return projectId ? this.config.findProject(projectId) : null;
  });

  /** Resolved in the UI like the tab's preview line; secret values come out masked. */
  protected readonly url = computed(() => {
    const request = this.request();
    if (!request.url.trim()) {
      return { ok: false, missing: false, text: uiText('requests.dashboard.noUrl') };
    }
    const preview = previewRequest(
      definitionOf(request),
      variableLayers(this.config.variables(), this.project()),
    );
    if (preview.state === 'missing') {
      const env = activeEnvironment(this.project());
      const names = preview.missing.join(', ');
      return {
        ok: false,
        missing: true,
        text: env
          ? uiText('requests.preview.missingIn', { env: env.name, names })
          : uiText('requests.preview.missing', { names }),
      };
    }
    return { ok: true, missing: false, text: preview.url || request.url };
  });

  /**
   * The last send of the open tab, this session only (nothing is kept across restarts): the status
   * of a response, else how the send ended.
   */
  protected readonly last = computed<LastSend | null>(() => {
    const doc = this.workspace.byKey(`request:${this.request().id}`)?.request;
    if (!doc) {
      return null;
    }
    const locale = this.language.locale();
    const format = (at: Date | null) =>
      at ? new Intl.DateTimeFormat(locale, { timeStyle: 'short' }).format(at) : '';
    const result = doc.result();
    switch (doc.phase()) {
      case 'done':
        return result
          ? {
              kind: 'done',
              status: `${result.status} ${result.reason}`.trim(),
              appearance: statusAppearance(result.status),
              ms: formatDuration(result.durationMs, locale),
              time: format(doc.sentAt()),
            }
          : null;
      case 'sending':
        return { kind: 'note', text: uiText('requests.tab.sending'), time: '' };
      case 'cancelled':
        return {
          kind: 'note',
          text: uiText('requests.response.cancelled'),
          time: format(doc.attemptedAt()),
        };
      case 'error': {
        const failure = doc.failure();
        return failure
          ? {
              kind: 'failed',
              text: uiText('requests.tab.failed', { reason: failure.title }),
              time: format(doc.attemptedAt()),
            }
          : null;
      }
      default:
        return null;
    }
  });

  protected readonly menuEntries = computed<CardMenuEntry[]>(() => {
    const request = this.request();
    return [
      {
        id: 'menu-open-request',
        label: uiText('requests.menu.open'),
        icon: '@tui.square-arrow-out-up-right',
        run: () => this.open(),
      },
      {
        id: 'menu-duplicate',
        label: uiText('requests.menu.duplicate'),
        icon: '@tui.copy',
        run: () => void this.actions.duplicateRequest(request),
      },
      {
        id: 'menu-edit',
        label: uiText('requests.menu.rename'),
        icon: '@tui.pencil',
        run: () => this.actions.renameRequest(request, { sidebarFocus: false }),
      },
      {
        id: 'menu-move',
        label: uiText('requests.menu.move'),
        icon: '@tui.folder-input',
        run: () => void this.moves.openDialog(request),
      },
      {
        id: 'menu-delete',
        label: uiText('requests.menu.delete'),
        icon: '@tui.trash',
        separated: true,
        run: () => void this.remove(request),
      },
    ];
  });

  focus(): void {
    this.nameLink().nativeElement.focus();
  }

  protected open(): void {
    void this.launcher.open(this.request().id);
  }

  protected run(entry: CardMenuEntry): void {
    this.menuOpen.set(false);
    this.menuButton().nativeElement.focus();
    entry.run();
  }

  protected onKeydown(event: KeyboardEvent): void {
    const plain = !event.ctrlKey && !event.altKey && !event.metaKey;
    if (
      plain &&
      ((event.key === 'F10' && event.shiftKey) || (event.key === 'ContextMenu' && !event.shiftKey))
    ) {
      event.preventDefault();
      this.menuOpen.set(true);
    }
  }

  private async remove(request: RequestNode): Promise<void> {
    if (await this.actions.deleteRequest(request, { sidebarFocus: false })) {
      this.deleted.emit(request);
    }
  }
}
