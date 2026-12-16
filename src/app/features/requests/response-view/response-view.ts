import { Component, computed, inject, input, output } from '@angular/core';
import { TranslocoPipe } from '@jsverse/transloco';
import { TuiTable } from '@taiga-ui/addon-table';
import {
  TuiButton,
  TuiHint,
  TuiLink,
  TuiLoader,
  TuiNotification,
  TuiNotificationService,
  TuiTitle,
} from '@taiga-ui/core';
import { TuiBadge, TuiSegmented, TuiStatus, TuiTabs } from '@taiga-ui/kit';
import { TuiBlockStatus } from '@taiga-ui/layout';
import { LanguageService } from '../../../core/i18n/language';
import { IpcError } from '../../../core/ipc/ipc-error';
import { textOf } from '../../../shared/backend-text';
import { EnvMarker } from '../../../shared/env-marker/env-marker';
import { escapeHtml } from '../../../shared/path-breaks';
import { notifyError, sentence } from '../../../shared/save-error';
import { uiText } from '../../../shared/ui-text';
import { formatSize } from '../../files/file-list';
import { CodeFrame } from '../code-frame/code-frame';
import type { RequestDoc, ResponseTab } from '../request-doc';
import {
  formatDuration,
  isJsonType,
  PRETTY_LIMIT,
  prettyResponse,
  statusAppearance,
  statusClass,
} from '../request-model';

const TABS: readonly ResponseTab[] = ['body', 'headers', 'request'];

/** The response region of a request tab: every send state, then the body, headers and as sent. */
@Component({
  imports: [
    CodeFrame,
    EnvMarker,
    TranslocoPipe,
    TuiBadge,
    TuiBlockStatus,
    TuiButton,
    TuiHint,
    TuiLink,
    TuiLoader,
    TuiNotification,
    TuiSegmented,
    TuiStatus,
    TuiTable,
    TuiTabs,
    TuiTitle,
  ],
  selector: 'app-response-view',
  styleUrl: './response-view.scss',
  templateUrl: './response-view.html',
  host: {
    role: 'region',
    'data-testid': 'response',
    '[attr.aria-labelledby]': 'headingId',
    '[attr.data-state]': 'doc().phase()',
    '[attr.data-code]': "doc().phase() === 'error' ? doc().error()?.code : null",
  },
})
export class ResponseView {
  private readonly alerts = inject(TuiNotificationService);
  private readonly language = inject(LanguageService);

  readonly doc = input.required<RequestDoc>();
  /** "Open Prod variables" in a missing-variables or secret-not-set state. */
  readonly openVariables = output<readonly string[]>();

  private static next = 0;
  protected readonly headingId = `response-title-${ResponseView.next++}`;
  protected readonly result = computed(() => this.doc().result());
  /** "Headers 12" with the count in secondary text; aria "Headers, 12". */
  protected readonly tabViews = computed(() => {
    const headers = this.result()?.headers.length ?? 0;
    return TABS.map((id) => {
      const label = uiText(`requests.response.tabs.${id}`);
      const detail = id === 'headers' ? String(headers) : '';
      return {
        id,
        label,
        detail,
        aria: detail ? uiText('requests.sections.aria', { label, detail }) : label,
      };
    });
  });
  protected readonly tabIndex = computed(() => TABS.indexOf(this.doc().responseTab()));
  protected readonly elapsed = computed(() =>
    formatDuration(this.doc().elapsed(), this.language.locale()),
  );
  protected readonly status = computed(() => {
    const result = this.result();
    return result
      ? {
          text: `${result.status} ${result.reason}`.trim(),
          appearance: statusAppearance(result.status),
          class: statusClass(result.status),
        }
      : null;
  });
  protected readonly time = computed(() => {
    const result = this.result();
    return result ? formatDuration(result.durationMs, this.language.locale()) : '';
  });
  protected readonly size = computed(() => {
    const result = this.result();
    return result ? formatSize(result.sizes.body, this.language.locale()) : '';
  });
  protected readonly sizeHint = computed(() => {
    const result = this.result();
    const locale = this.language.locale();
    return result
      ? uiText('requests.response.sizeHint', {
          body: formatSize(result.sizes.body, locale),
          headers: formatSize(result.sizes.headers, locale),
        })
      : '';
  });
  protected readonly sentAt = computed(() => {
    const at = this.doc().sentAt();
    const locale = this.language.locale();
    return at
      ? {
          time: new Intl.DateTimeFormat(locale, { timeStyle: 'medium' }).format(at),
          full: new Intl.DateTimeFormat(locale, {
            dateStyle: 'medium',
            timeStyle: 'medium',
          }).format(at),
        }
      : null;
  });
  protected readonly announce = computed(() => {
    const status = this.status();
    if (!status || this.doc().phase() !== 'done') {
      return '';
    }
    const env = this.result()?.environment?.name;
    return env
      ? uiText('requests.response.announce', { status: status.text, ms: this.time(), env })
      : uiText('requests.response.announceNone', { status: status.text, ms: this.time() });
  });
  /** JSON is pretty-printed up to 1 MiB; above, or for other types, Raw only. */
  protected readonly canPretty = computed(() => {
    const body = this.result()?.body;
    if (body?.kind !== 'text') {
      return false;
    }
    return (
      body.shownBytes <= PRETTY_LIMIT && (isJsonType(body.contentType) || this.parsed() !== null)
    );
  });
  private readonly parsed = computed(() => {
    const body = this.result()?.body;
    return body?.kind === 'text' && body.shownBytes <= PRETTY_LIMIT
      ? prettyResponse(body.text)
      : null;
  });
  protected readonly prettyShown = computed(() => this.canPretty() && this.doc().pretty());
  protected readonly bodyText = computed(() => {
    const body = this.result()?.body;
    if (body?.kind !== 'text') {
      return '';
    }
    return this.prettyShown() ? (this.parsed() ?? body.text) : body.text;
  });
  protected readonly truncated = computed(() => {
    const body = this.result()?.body;
    if (body?.kind !== 'text' || (!body.truncated && !body.stoppedAtCap)) {
      return null;
    }
    const locale = this.language.locale();
    return {
      text: uiText('requests.response.truncated', {
        shown: formatSize(body.shownBytes, locale),
        total: formatSize(body.totalBytes, locale),
      }),
      stopped: body.stoppedAtCap
        ? uiText('requests.response.stopped', { cap: formatSize(body.totalBytes, locale) })
        : '',
    };
  });
  protected readonly binary = computed(() => {
    const body = this.result()?.body;
    return body?.kind === 'binary'
      ? uiText('requests.response.binaryText', {
          type: body.contentType ?? uiText('requests.response.unknownType'),
          size: formatSize(body.totalBytes, this.language.locale()),
        })
      : null;
  });
  /** Repeated header names get `-2`, `-3` in their test id. */
  protected readonly headers = computed(() => {
    const seen = new Map<string, number>();
    return (this.result()?.headers ?? []).map(([name, value]) => {
      const key = name.toLowerCase();
      const n = (seen.get(key) ?? 0) + 1;
      seen.set(key, n);
      return { name, value, id: n > 1 ? `${key}-${n}` : key };
    });
  });
  protected readonly redirects = computed(() => {
    const result = this.result();
    if (!result?.redirects.length) {
      return '';
    }
    const chain = [
      ...result.redirects.map((r) => `${r.status} ${r.url}`),
      String(result.status),
    ].join(' → ');
    return uiText('requests.response.sent.redirects', {
      count: result.redirects.length,
      chain,
    });
  });
  protected readonly secrets = computed(() => {
    const list = (this.result()?.sent.secrets ?? []).map((s) =>
      uiText('requests.response.sent.secretAt', {
        name: s.name,
        where: uiText(`requests.response.sent.where.${s.where}`),
      }),
    );
    return list.length ? uiText('requests.response.sent.secrets', { list: list.join(', ') }) : '';
  });
  protected readonly errorView = computed(() => this.doc().failure());
  protected readonly openLabel = computed(() => {
    const doc = this.doc();
    const env = doc.sentIn()?.name;
    if (!doc.projectId()) {
      return uiText('requests.error.openGlobal');
    }
    return env ? uiText('requests.error.openEnv', { env }) : uiText('requests.error.openProject');
  });

  protected selectTab(index: number): void {
    this.doc().responseTab.set(TABS[index] ?? 'body');
  }

  protected setPretty(pretty: boolean): void {
    this.doc().pretty.set(pretty);
  }

  protected toggleWrap(): void {
    this.doc().wrap.update((w) => !w);
  }

  protected toggleExpanded(): void {
    this.doc().expanded.update((e) => !e);
  }

  protected onOpenVariables(): void {
    const error = this.doc().error();
    const params = error?.params ?? {};
    const raw = params['names'] ?? params['name'];
    const names = Array.isArray(raw)
      ? raw.filter((n): n is string => typeof n === 'string')
      : typeof raw === 'string'
        ? raw.split(',').map((n) => n.trim())
        : [];
    this.openVariables.emit(names.filter(Boolean));
  }

  protected async copy(): Promise<void> {
    try {
      await navigator.clipboard.writeText(this.bodyText());
      this.alerts.open(uiText('requests.response.copied'), { appearance: 'positive' }).subscribe();
    } catch (err) {
      notifyError(this.alerts, err, uiText('requests.response.copyFailed'));
    }
  }

  protected async saveBody(): Promise<void> {
    try {
      const file = await this.doc().saveBody();
      if (!file) {
        return;
      }
      const body = this.result()?.body;
      const text =
        body && body.kind !== 'empty' && body.stoppedAtCap
          ? uiText('requests.response.savedTruncated', {
              file,
              size: formatSize(body.totalBytes, this.language.locale()),
            })
          : uiText('requests.response.saved', { file });
      this.alerts.open(escapeHtml(text), { appearance: 'positive' }).subscribe();
    } catch (err) {
      const label = uiText('requests.response.saveFailed');
      // The generic not_found step ("deleted or moved, refresh") would mislead: only a new send helps.
      if (err instanceof IpcError && err.key === 'errors.http.responseGone') {
        this.alerts
          .open(escapeHtml(sentence(textOf(err))), { label, appearance: 'negative' })
          .subscribe();
        return;
      }
      notifyError(this.alerts, err, label);
    }
  }
}
