import { computed, signal, type WritableSignal } from '@angular/core';
import type { ConfigService } from '../../core/ipc/config';
import type {
  EnvironmentKind,
  HttpMethod,
  RequestAuth,
  RequestBody,
  RequestBodyKind,
  RequestDefinition,
  RequestNode,
  RequestRow,
  RequestSettings,
} from '../../core/ipc/config.models';
import type { HttpResult, HttpService } from '../../core/ipc/http';
import { IpcError } from '../../core/ipc/ipc-error';
import { activeEnvironment } from '../../shared/environment-kind';
import { errorText } from '../../shared/save-error';
import { variableLayers, type VariableLayers } from '../../shared/template';
import {
  REQUEST_IDLE,
  REQUEST_SENDING,
  requestFailed,
  type TabStatus,
} from '../workspace/tab-status';
import { definitionOf, emptyBody, sameDefinition } from './request-model';
import { previewRequest } from './request-preview';
import { responseError } from './response-error';
import { joinUrl, mergeQuery, splitUrl } from './url-params';

export type SendPhase = 'idle' | 'sending' | 'done' | 'cancelled' | 'error';
export type RequestSection = 'params' | 'headers' | 'body' | 'auth' | 'settings';
export type ResponseTab = 'body' | 'headers' | 'request';

export interface SendEnvironment {
  readonly id: string;
  readonly name: string;
  readonly kind: EnvironmentKind;
}

export interface RequestDocDeps {
  readonly config: Pick<
    ConfigService,
    'findRequest' | 'findProject' | 'variables' | 'updateRequest'
  >;
  readonly http: Pick<HttpService, 'send' | 'cancel' | 'drop' | 'saveBody'>;
}

let sends = 0;

function sendId(): string {
  return globalThis.crypto?.randomUUID?.() ?? `send-${Date.now()}-${++sends}`;
}

/**
 * One request tab: the saved definition, the draft being edited and the last response. The draft
 * lives as long as the tab; only Save writes it. Bodies of other kinds are kept until Save, so
 * switching the body kind back restores them.
 */
export class RequestDoc {
  readonly id: string;
  readonly saved: WritableSignal<RequestDefinition>;
  readonly draft: WritableSignal<RequestDefinition>;
  /** What the URL field shows: the stored URL with the enabled query rows. */
  readonly urlText: WritableSignal<string>;
  readonly phase = signal<SendPhase>('idle');
  readonly result = signal<HttpResult | null>(null);
  readonly error = signal<IpcError | null>(null);
  /** The environment the last send went to, for the sending line and the response meta. */
  readonly sentIn = signal<SendEnvironment | null>(null);
  readonly sentAt = signal<Date | null>(null);
  /** When the last send was started, whatever its outcome (dashboard cards). */
  readonly attemptedAt = signal<Date | null>(null);
  readonly elapsed = signal(0);
  readonly saving = signal(false);
  /** A save of this tab wrote the definition at least once (drives the "Saved" announcement). */
  readonly savedOnce = signal(false);
  readonly saveError = signal<string | null>(null);
  readonly urlError = signal<string | null>(null);
  readonly section = signal<RequestSection>('params');
  readonly responseTab = signal<ResponseTab>('body');
  readonly pretty = signal(true);
  readonly wrap = signal(true);
  readonly expanded = signal(false);

  readonly node = computed<RequestNode | null>(() => this.deps.config.findRequest(this.id));
  readonly name = computed(() => this.node()?.name ?? this.fallbackName);
  readonly projectId = computed(() => this.node()?.projectId ?? null);
  readonly project = computed(() => {
    const id = this.projectId();
    return id ? this.deps.config.findProject(id) : null;
  });
  readonly environment = computed(() => activeEnvironment(this.project()));
  readonly layers = computed<VariableLayers>(() =>
    variableLayers(this.deps.config.variables(), this.project()),
  );
  readonly preview = computed(() => previewRequest(this.draft(), this.layers()));
  readonly dirty = computed(() => !sameDefinition(this.draft(), this.saved()));
  readonly modified = this.dirty;
  /** Title and detail of the last send's error, in the environment it was sent in. */
  readonly failure = computed(() => {
    const error = this.error();
    return error
      ? responseError(error, {
          env: this.sentIn()?.name ?? null,
          home: !this.projectId(),
          timeoutSecs: this.draft().settings.timeoutSecs,
        })
      : null;
  });
  readonly status = computed<TabStatus>(() => {
    if (this.phase() === 'sending') {
      return REQUEST_SENDING;
    }
    const failure = this.failure();
    return this.phase() === 'error' && failure ? requestFailed(failure.title) : REQUEST_IDLE;
  });

  private readonly bodies = new Map<RequestBodyKind, RequestBody>();
  private currentSend: string | null = null;
  private timer: ReturnType<typeof setInterval> | null = null;
  private disposed = false;
  private readonly fallbackName: string;

  constructor(
    private readonly deps: RequestDocDeps,
    node: RequestNode,
  ) {
    this.id = node.id;
    this.fallbackName = node.name;
    const definition = definitionOf(node);
    this.saved = signal(definition);
    this.draft = signal(structuredClone(definition));
    this.urlText = signal(joinUrl(definition.url, definition.query));
  }

  /** The URL field changed: the stored URL and the enabled query rows follow it. */
  setUrlText(text: string): void {
    this.urlText.set(text);
    this.urlError.set(null);
    const { base, rows } = splitUrl(text);
    this.draft.update((d) => ({ ...d, url: base, query: mergeQuery(d.query, rows) }));
  }

  /** The Params table changed: the URL field is rebuilt from it. */
  setQuery(query: RequestRow[]): void {
    this.draft.update((d) => ({ ...d, query }));
    const next = joinUrl(this.draft().url, query);
    if (next !== this.urlText()) {
      this.urlText.set(next);
    }
  }

  setMethod(method: HttpMethod): void {
    this.draft.update((d) => ({ ...d, method }));
  }

  setHeaders(headers: RequestRow[]): void {
    this.draft.update((d) => ({ ...d, headers }));
  }

  setBody(body: RequestBody): void {
    this.draft.update((d) => ({ ...d, body }));
  }

  /** Each kind keeps what was typed in it until Save. */
  setBodyKind(kind: RequestBodyKind): void {
    const current = this.draft().body;
    if (current.kind === kind) {
      return;
    }
    this.bodies.set(current.kind, current);
    this.setBody(this.bodies.get(kind) ?? emptyBody(kind));
  }

  setAuth(auth: RequestAuth): void {
    this.draft.update((d) => ({ ...d, auth }));
  }

  setSettings(settings: RequestSettings): void {
    this.draft.update((d) => ({ ...d, settings }));
  }

  /** Ignored while sending. The empty URL and missing variables stop it before any network call. */
  async send(): Promise<void> {
    if (this.phase() === 'sending' || this.disposed) {
      return;
    }
    const draft = this.draft();
    if (!draft.url.trim()) {
      this.urlError.set('requests.bar.urlRequired');
      return;
    }
    this.urlError.set(null);
    this.attemptedAt.set(new Date());
    const environment = this.environment();
    this.sentIn.set(
      environment ? { id: environment.id, name: environment.name, kind: environment.kind } : null,
    );
    this.release();
    this.error.set(null);
    const missing = this.preview().missing;
    if (missing.length) {
      this.fail(
        new IpcError('missing_variables', `${missing.join(', ')} not defined`, {
          params: { names: missing.join(', '), count: missing.length },
        }),
      );
      return;
    }
    const id = sendId();
    this.currentSend = id;
    this.phase.set('sending');
    this.startTimer();
    try {
      const result = await this.deps.http.send(
        this.id,
        structuredClone(draft),
        environment?.id ?? null,
        id,
      );
      if (this.currentSend !== id || this.disposed) {
        void this.deps.http.drop(result.responseId);
        return;
      }
      this.result.set(result);
      this.sentAt.set(new Date());
      this.phase.set('done');
    } catch (err) {
      if (this.currentSend !== id) {
        return;
      }
      const error = err instanceof IpcError ? err : new IpcError('unknown', 'Unexpected error');
      if (error.code === 'cancelled') {
        this.phase.set('cancelled');
      } else {
        this.fail(error);
      }
    } finally {
      if (this.currentSend === id) {
        this.currentSend = null;
        this.stopTimer();
      }
    }
  }

  /** The send answers `cancelled`; the state changes at once so the button reads Send again. */
  cancel(): void {
    const id = this.currentSend;
    if (!id) {
      return;
    }
    this.currentSend = null;
    this.stopTimer();
    this.phase.set('cancelled');
    void this.deps.http.cancel(id);
  }

  /** Resolves false when Rust refused the draft; the reason is in `saveError`. */
  async save(): Promise<boolean> {
    if (!this.dirty()) {
      return true;
    }
    if (this.saving()) {
      return false;
    }
    const draft = structuredClone(this.draft());
    this.saving.set(true);
    this.saveError.set(null);
    try {
      await this.deps.config.updateRequest(this.id, draft);
      this.saved.set(draft);
      this.savedOnce.set(true);
      this.bodies.clear();
      return true;
    } catch (err) {
      this.saveError.set(errorText(err));
      return false;
    } finally {
      this.saving.set(false);
    }
  }

  /** Rust writes the bytes as received; resolves the file name, null when the picker was closed. */
  saveBody(): Promise<string | null> {
    const result = this.result();
    return result ? this.deps.http.saveBody(result.responseId) : Promise.resolve(null);
  }

  /** Closing the tab: a send in flight is cancelled and the kept response released. */
  dispose(): void {
    if (this.disposed) {
      return;
    }
    this.cancel();
    this.release();
    this.disposed = true;
  }

  private fail(error: IpcError): void {
    this.error.set(error);
    this.phase.set('error');
  }

  /** A newer send replaces the response, so Rust can free the one it kept. */
  private release(): void {
    const previous = this.result();
    if (previous) {
      this.result.set(null);
      void this.deps.http.drop(previous.responseId);
    }
  }

  private startTimer(): void {
    const start = Date.now();
    this.elapsed.set(0);
    this.timer = setInterval(() => this.elapsed.set(Date.now() - start), 100);
  }

  private stopTimer(): void {
    if (this.timer !== null) {
      clearInterval(this.timer);
      this.timer = null;
    }
  }
}
