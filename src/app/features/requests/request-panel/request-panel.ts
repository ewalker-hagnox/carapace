import { Component, computed, ElementRef, inject, input, signal, viewChild } from '@angular/core';
import { FormsModule } from '@angular/forms';
import { Router } from '@angular/router';
import { TranslocoPipe } from '@jsverse/transloco';
import { TuiResizable, TuiResizer } from '@taiga-ui/cdk';
import {
  TuiButton,
  TuiDataList,
  TuiDropdown,
  TuiHint,
  TuiIcon,
  TuiInput,
  TuiLabel,
  TuiLink,
  TuiNotification,
  TuiTextfield,
} from '@taiga-ui/core';
import { TuiButtonSelect, TuiChevron, TuiSwitch, TuiTabs } from '@taiga-ui/kit';
import type { HttpMethod, RequestRow } from '../../../core/ipc/config.models';
import { EnvMarker } from '../../../shared/env-marker/env-marker';
import { kindLabel } from '../../../shared/environment-kind';
import { MethodBadge } from '../../../shared/method-badge/method-badge';
import { uiText } from '../../../shared/ui-text';
import { EnvironmentActions, environmentLayer } from '../../environments/environment-actions';
import { AutoHeaders } from '../auto-headers/auto-headers';
import { KvTable } from '../kv-table/kv-table';
import { RequestAuth } from '../request-auth/request-auth';
import { RequestBody } from '../request-body/request-body';
import type { RequestDoc, RequestSection } from '../request-doc';
import { enabledRows, HTTP_METHODS, TIMEOUT_MAX, TIMEOUT_MIN } from '../request-model';
import { ResponseView } from '../response-view/response-view';

const SECTIONS: readonly RequestSection[] = ['params', 'headers', 'body', 'auth', 'settings'];
const SPLIT_KEY = 'carapace.requestSplit';
/** Short windows give the response the larger part (decided 2026-11-28); a stored ratio wins. */
export function defaultSplit(windowHeight = globalThis.innerHeight ?? 1000): number {
  return windowHeight <= 800 ? 0.4 : 0.45;
}

function readSplit(): number {
  try {
    const value = Number(localStorage.getItem(SPLIT_KEY));
    return value > 0.1 && value < 0.9 ? value : defaultSplit();
  } catch {
    return defaultSplit();
  }
}

function writeSplit(value: number | null): void {
  try {
    if (value === null) {
      localStorage.removeItem(SPLIT_KEY);
    } else {
      localStorage.setItem(SPLIT_KEY, String(value));
    }
  } catch {
    // Blocked storage: the split is only kept for this run.
  }
}

/** The content of a request tab (spec S3): request bar, preview, sections, response. */
@Component({
  imports: [
    AutoHeaders,
    EnvMarker,
    FormsModule,
    KvTable,
    MethodBadge,
    RequestAuth,
    RequestBody,
    ResponseView,
    TranslocoPipe,
    TuiButton,
    TuiButtonSelect,
    TuiChevron,
    TuiDataList,
    TuiDropdown,
    TuiHint,
    TuiIcon,
    TuiInput,
    TuiLabel,
    TuiLink,
    TuiNotification,
    TuiResizable,
    TuiResizer,
    TuiSwitch,
    TuiTabs,
    TuiTextfield,
  ],
  selector: 'app-request-panel',
  styleUrl: './request-panel.scss',
  templateUrl: './request-panel.html',
  host: {
    'data-testid': 'request',
    '(keydown)': 'onKeydown($event)',
  },
})
export class RequestPanel {
  private readonly environments = inject(EnvironmentActions);
  private readonly router = inject(Router);
  private readonly host = inject<ElementRef<HTMLElement>>(ElementRef).nativeElement;
  private readonly url = viewChild<ElementRef<HTMLInputElement>>('url');

  readonly doc = input.required<RequestDoc>();

  protected readonly methods = HTTP_METHODS;
  protected readonly timeoutMin = TIMEOUT_MIN;
  protected readonly timeoutMax = TIMEOUT_MAX;
  protected readonly placeholderRef = '${base_url}';
  /** Share of the panel the request sections take, remembered app-wide. */
  protected readonly split = signal(readSplit());

  protected readonly sectionIndex = computed(() => SECTIONS.indexOf(this.doc().section()));
  protected readonly sending = computed(() => this.doc().phase() === 'sending');
  protected readonly environment = computed(() => this.doc().environment());
  protected readonly preview = computed(() => this.doc().preview());
  protected readonly envName = computed(() => this.environment()?.name ?? null);
  /** "in No environment" only in a project that has environments; nothing at Home. */
  protected readonly showNoEnvironment = computed(
    () => !this.environment() && !!this.doc().project()?.environments.length,
  );
  protected readonly sendLabel = computed(() => {
    const env = this.environment();
    return env
      ? uiText('requests.bar.sendIn', { env: env.name, kind: kindLabel(env.kind) })
      : uiText('requests.bar.sendNone');
  });
  protected readonly sendHint = computed(() => {
    const env = this.environment();
    return env
      ? uiText('requests.bar.sendHint', { env: env.name })
      : uiText('requests.bar.sendHintNone');
  });
  /**
   * Each section label with the secondary word that says what is set ("Params 1", "Body JSON",
   * "Auth Bearer"); the accessible name spells it out ("Headers, 3 enabled", "Auth, Bearer").
   */
  protected readonly tabs = computed(() => {
    const draft = this.doc().draft();
    const enabled = (rows: readonly RequestRow[]) => {
      const count = enabledRows(rows).length;
      return count
        ? { detail: String(count), spoken: uiText('requests.sections.enabled', { count }) }
        : null;
    };
    const kind = (key: string | null) => {
      const word = key ? uiText(key) : '';
      return word ? { detail: word, spoken: word } : null;
    };
    const details: Record<RequestSection, { detail: string; spoken: string } | null> = {
      params: enabled(draft.query),
      headers: enabled(draft.headers),
      body: kind(draft.body.kind === 'none' ? null : `requests.body.kind.${draft.body.kind}`),
      auth: kind(draft.auth.kind === 'none' ? null : `requests.auth.kind.${draft.auth.kind}`),
      settings: null,
    };
    return SECTIONS.map((section) => {
      const label = uiText(`requests.sections.${section}`);
      const extra = details[section];
      return {
        section,
        label,
        detail: extra?.detail ?? '',
        aria: extra ? uiText('requests.sections.aria', { label, detail: extra.spoken }) : label,
      };
    });
  });
  /** "Saved", announced through the visually hidden live region; no toast (spec H5). */
  protected readonly savedText = computed(() => {
    const doc = this.doc();
    return doc.savedOnce() && !doc.dirty() && !doc.saving() ? uiText('requests.bar.saved') : '';
  });
  protected readonly addLabel = computed(() => {
    const env = this.environment();
    if (!this.doc().projectId()) {
      return uiText('requests.preview.addToGlobal');
    }
    return env
      ? uiText('requests.preview.addTo', { env: env.name })
      : uiText('requests.preview.addToProject');
  });
  protected readonly timeoutError = computed(() => {
    const value = this.doc().draft().settings.timeoutSecs;
    return Number.isInteger(value) && value >= TIMEOUT_MIN && value <= TIMEOUT_MAX
      ? null
      : uiText('requests.settings.timeoutRange');
  });
  protected readonly urlScheme = computed(() => {
    const url = this.doc().draft().url.trim();
    return url && !/^(https?:\/\/|\$\{)/i.test(url) ? uiText('requests.bar.urlScheme') : null;
  });

  focus(): void {
    this.url()?.nativeElement.focus();
  }

  protected setUrl(text: string): void {
    this.doc().setUrlText(text);
  }

  protected setMethod(method: HttpMethod): void {
    this.doc().setMethod(method);
  }

  protected setSection(index: number): void {
    this.doc().section.set(SECTIONS[index] ?? 'params');
  }

  protected setQuery(rows: RequestRow[]): void {
    this.doc().setQuery(rows);
  }

  protected setHeaders(rows: RequestRow[]): void {
    this.doc().setHeaders(rows);
  }

  protected setRedirects(followRedirects: boolean): void {
    const settings = this.doc().draft().settings;
    this.doc().setSettings({ ...settings, followRedirects });
  }

  protected setTimeout(value: string): void {
    const settings = this.doc().draft().settings;
    this.doc().setSettings({ ...settings, timeoutSecs: Number(value) });
  }

  protected sendOrCancel(): void {
    if (this.sending()) {
      this.doc().cancel();
    } else {
      void this.send();
    }
  }

  protected save(): void {
    void this.doc().save();
  }

  protected onSizeChange([, height]: readonly [number, number]): void {
    const total = this.host.querySelector<HTMLElement>('.split')?.clientHeight ?? 0;
    if (total > 0) {
      const ratio = Math.min(0.85, Math.max(0.15, height / total));
      this.split.set(ratio);
      writeSplit(ratio);
    }
  }

  protected resetSplit(): void {
    const ratio = defaultSplit();
    this.split.set(ratio);
    writeSplit(null);
    // The resizer writes the height in px while dragging; the binding only changes on a new ratio.
    const top = this.host.querySelector<HTMLElement>('[tuiResizable]');
    if (top) {
      top.style.height = `${ratio * 100}%`;
    }
  }

  /** "Add to Prod" and "Open Prod variables": the layer the active environment edits. */
  protected openVariables(names: readonly string[]): void {
    const doc = this.doc();
    const projectId = doc.projectId();
    if (!projectId) {
      void this.router.navigate(['/variables']);
      return;
    }
    const env = doc.sentIn() ?? this.environment();
    void this.environments.openVariables(
      projectId,
      env ? environmentLayer(env.id) : 'project',
      names,
    );
  }

  /** Ctrl+Enter and Ctrl+S anywhere in the tab; CodeMirror handles its own at a higher priority. */
  protected onKeydown(event: KeyboardEvent): void {
    const mod = (event.ctrlKey || event.metaKey) && !event.altKey;
    if (!mod || event.defaultPrevented) {
      return;
    }
    if (event.key === 'Enter') {
      event.preventDefault();
      void this.send();
    } else if (event.key.toLowerCase() === 's' && !event.shiftKey) {
      event.preventDefault();
      this.save();
    }
  }

  private async send(): Promise<void> {
    await this.doc().send();
  }
}
