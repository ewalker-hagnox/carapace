import { Component, input, output } from '@angular/core';
import { type ComponentFixture, TestBed } from '@angular/core/testing';
import { By } from '@angular/platform-browser';
import { TranslocoService } from '@jsverse/transloco';
import { provideTaiga, TuiNotificationService } from '@taiga-ui/core';
import { of } from 'rxjs';
import {
  environment,
  fakeConfig,
  type FakeConfig,
  project,
  request,
} from '../../../core/ipc/config.fixture';
import type { HttpResult } from '../../../core/ipc/http';
import { IpcError } from '../../../core/ipc/ipc-error';
import { CodeFrame } from '../code-frame/code-frame';
import { RequestDoc } from '../request-doc';
import { ResponseView } from './response-view';

/** Stands in for the CodeMirror frame: holds what the view binds. */
@Component({
  selector: 'app-code-frame',
  template: '',
  host: { '[attr.data-testid]': 'testId()', '[attr.data-language]': 'language()' },
})
class StubCodeFrame {
  readonly text = input('');
  readonly language = input('plain');
  readonly readOnly = input(false);
  readonly wrap = input(true);
  readonly label = input('');
  readonly testId = input('code-frame');
  readonly template = input(false);
  readonly textChange = output<string>();
  readonly send = output<void>();
  readonly save = output<void>();
  readonly toggleWrap = output<void>();
}

const PROD = { id: 'e1', name: 'Prod', kind: 'production' } as const;

function result(extra: Partial<HttpResult> = {}): HttpResult {
  return {
    responseId: 'resp-1',
    status: 200,
    reason: 'OK',
    httpVersion: 'HTTP/1.1',
    durationMs: 124,
    sizes: { headers: 120, body: 2048, received: 2048 },
    headers: [
      ['content-type', 'application/json'],
      ['set-cookie', 'a=1'],
      ['set-cookie', 'b=2'],
    ],
    body: {
      kind: 'text',
      text: '{"id":1}',
      contentType: 'application/json',
      shownBytes: 8,
      totalBytes: 8,
      truncated: false,
      stoppedAtCap: false,
    },
    redactedNames: [],
    sent: {
      method: 'GET',
      url: 'https://api.test/users?key=••••••',
      headers: [{ name: 'Authorization', value: 'Bearer ••••••', automatic: false }],
      bodyPreview: null,
      secrets: [
        { name: 'api_key', where: 'query' },
        { name: 'api_token', where: 'auth' },
      ],
    },
    redirects: [],
    droppedAuthHosts: [],
    environment: PROD,
    ...extra,
  };
}

let doc: RequestDoc;
const opened: (readonly string[])[] = [];

@Component({
  imports: [ResponseView],
  template: '<app-response-view [doc]="doc" (openVariables)="opened.push($event)" />',
})
class Shell {
  protected readonly doc = doc;
  protected readonly opened = opened;
}

describe('ResponseView', () => {
  let fixture: ComponentFixture<Shell>;
  let config: FakeConfig;
  const http = {
    send: vi.fn(),
    cancel: vi.fn(),
    drop: vi.fn(),
    saveBody: vi.fn<(id: string) => Promise<string | null>>(),
  };
  const alerts = { open: vi.fn(() => of(undefined)) };
  const el = (): HTMLElement => fixture.nativeElement as HTMLElement;
  const byId = <T extends HTMLElement = HTMLElement>(id: string): T | null =>
    el().querySelector<T>(`[data-testid="${id}"]`);
  const text = (id: string) => byId(id)?.textContent?.replace(/\s+/g, ' ').trim();
  const region = () => byId('response')!;
  const settle = async () => {
    await fixture.whenStable();
    await new Promise((r) => setTimeout(r));
    await fixture.whenStable();
  };
  const frame = (testId: string): StubCodeFrame =>
    fixture.debugElement.query(By.css(`[data-testid="${testId}"]`))
      .componentInstance as StubCodeFrame;
  const done = async (extra: Partial<HttpResult> = {}) => {
    doc.result.set(result(extra));
    doc.phase.set('done');
    await settle();
  };

  async function setup(projectId: string | null = 'p1'): Promise<void> {
    config = fakeConfig();
    config.projects.set([
      project('p1', 'Payments', {
        environments: [environment('e1', 'Prod', 'production')],
        activeEnvironmentId: 'e1',
      }),
    ]);
    const node = request('r1', 'Get user', projectId, null, { url: 'https://api.test/users' });
    config.nodes.set([node]);
    doc = new RequestDoc({ config, http }, node);
    TestBed.configureTestingModule({
      imports: [Shell],
      providers: [provideTaiga(), { provide: TuiNotificationService, useValue: alerts }],
    });
    TestBed.overrideComponent(ResponseView, {
      remove: { imports: [CodeFrame] },
      add: { imports: [StubCodeFrame] },
    });
    TestBed.inject(TranslocoService);
    fixture = TestBed.createComponent(Shell);
    await settle();
  }

  beforeEach(() => {
    vi.clearAllMocks();
    opened.length = 0;
  });

  it('starts idle with a hint to send', async () => {
    await setup();
    expect(region().getAttribute('data-state')).toBe('idle');
    expect(region().getAttribute('role')).toBe('region');
    expect(byId('resp-idle')?.querySelector('h3')?.textContent?.trim()).toBe('No response yet');
    expect(byId('resp-status')).toBeNull();
  });

  it('shows the elapsed time and the environment while sending', async () => {
    await setup();
    doc.sentIn.set(PROD);
    doc.elapsed.set(300);
    doc.phase.set('sending');
    await settle();
    expect(region().getAttribute('data-state')).toBe('sending');
    expect(text('resp-elapsed')).toBe('Sending… 300 ms');
    expect(el().querySelector('.sending [data-testid="env-marker"]')).not.toBeNull();
    doc.elapsed.set(1234);
    await settle();
    expect(text('resp-elapsed')).toBe('Sending… 1.2 s');
  });

  it('shows the cancelled state', async () => {
    await setup();
    doc.phase.set('cancelled');
    await settle();
    expect(region().getAttribute('data-state')).toBe('cancelled');
    expect(text('resp-cancelled')).toBe('Request cancelled.');
  });

  it('explains missing variables and opens them with their names', async () => {
    await setup();
    doc.sentIn.set(PROD);
    doc.error.set(
      new IpcError('missing_variables', 'user_id, api_key not defined', {
        params: { names: 'user_id, api_key' },
      }),
    );
    doc.phase.set('error');
    await settle();
    expect(region().getAttribute('data-state')).toBe('error');
    expect(region().getAttribute('data-code')).toBe('missing_variables');
    expect(text('resp-error-title')).toBe('Missing variables in Prod');
    expect(text('resp-error-detail')).toBe(
      'user_id, api_key are not defined in Prod, the project or global variables.',
    );
    const open = byId('resp-error-open-variables')!;
    expect(open.textContent?.trim()).toBe('Open Prod variables');
    open.click();
    expect(opened).toEqual([['user_id', 'api_key']]);
  });

  it('opens the global variables for a Home request whose secret is not set', async () => {
    await setup(null);
    doc.error.set(new IpcError('secret_not_set', 'not set', { params: { name: 'api_token' } }));
    doc.phase.set('error');
    await settle();
    expect(region().getAttribute('data-code')).toBe('secret_not_set');
    expect(text('resp-error-title')).toBe('Secret not set');
    expect(text('resp-error-detail')).toBe('api_token has no value on this computer.');
    const open = byId('resp-error-open-variables')!;
    expect(open.textContent?.trim()).toBe('Open global variables');
    open.click();
    expect(opened).toEqual([['api_token']]);
  });

  it('names an unreachable host in mono, with the link after the subtitle', async () => {
    await setup();
    doc.error.set(new IpcError('network', 'refused', { params: { host: 'api.test:443' } }));
    doc.phase.set('error');
    await settle();
    expect(text('resp-error-title')).toBe('Could not reach api.test:443');
    expect(byId('resp-error-title')?.querySelector('.mono')?.textContent).toBe('api.test:443');
    expect(byId('resp-error-detail')?.closest('[tuiSubtitle]')).not.toBeNull();
  });

  it('puts the variables link in its own line after the subtitle', async () => {
    await setup();
    doc.error.set(new IpcError('secret_not_set', 'not set', { params: { name: 'api_token' } }));
    doc.phase.set('error');
    await settle();
    const link = byId('resp-error-open-variables')!;
    expect(link.closest('[tuiSubtitle]')).toBeNull();
    expect(link.closest('[tuiTitle]')).not.toBeNull();
  });

  it('shows a timeout without a variables link', async () => {
    await setup();
    doc.error.set(new IpcError('timeout', 'timed out'));
    doc.phase.set('error');
    await settle();
    expect(text('resp-error-title')).toBe('No response within 30 s');
    expect(byId('resp-error-open-variables')).toBeNull();
  });

  it('shows the status, time, size and environment of a response', async () => {
    await setup();
    await done();
    expect(region().getAttribute('data-state')).toBe('done');
    expect(region().getAttribute('data-code')).toBeNull();
    const status = byId('resp-status')!;
    expect(status.textContent?.trim()).toBe('200 OK');
    expect(status.getAttribute('data-class')).toBe('2xx');
    expect(text('resp-time')).toBe('124 ms');
    expect(text('resp-size')).toBe('2.0 KiB');
    expect(byId('resp-env')?.querySelector('[data-testid="env-marker"]')).not.toBeNull();
    expect(el().querySelector('.meta')?.textContent?.replace(/\s+/g, ' ').trim()).toMatch(
      /^124 ms ?· ?2\.0 KiB ?· ?in/,
    );
    expect(el().querySelector('[role="status"]')?.textContent?.trim()).toBe(
      '200 OK, 124 ms, in Prod',
    );
  });

  it('classes client and server errors', async () => {
    await setup();
    await done({ status: 404, reason: 'Not Found' });
    expect(byId('resp-status')?.textContent?.trim()).toBe('404 Not Found');
    expect(byId('resp-status')?.getAttribute('data-class')).toBe('4xx');
    await done({ status: 503, reason: '' });
    expect(byId('resp-status')?.textContent?.trim()).toBe('503');
    expect(byId('resp-status')?.getAttribute('data-class')).toBe('5xx');
  });

  it('switches between the body, headers and as-sent tabs', async () => {
    await setup();
    await done();
    expect(byId('resp-tab-headers')?.textContent?.replace(/\s+/g, ' ').trim()).toBe('Headers 3');
    expect(byId('resp-tab-headers')?.getAttribute('aria-label')).toBe('Headers, 3');
    byId('resp-tab-headers')!.click();
    await settle();
    expect(doc.responseTab()).toBe('headers');
    expect(byId('resp-body')).toBeNull();
    expect(byId('resp-headers')).not.toBeNull();
    byId('resp-tab-request')!.click();
    await settle();
    expect(doc.responseTab()).toBe('request');
    expect(byId('resp-sent-url')).not.toBeNull();
    byId('resp-tab-body')!.click();
    await settle();
    expect(doc.responseTab()).toBe('body');
    expect(byId('resp-body')).not.toBeNull();
  });

  it('lists the headers with a suffix for repeated names', async () => {
    await setup();
    doc.responseTab.set('headers');
    await done();
    const rows = [...el().querySelectorAll<HTMLElement>('[data-testid^="resp-header-"]')];
    expect(rows.map((r) => r.dataset['testid'])).toEqual([
      'resp-header-content-type',
      'resp-header-set-cookie',
      'resp-header-set-cookie-2',
    ]);
    const cells = [...byId('resp-header-set-cookie-2')!.querySelectorAll('td')];
    expect(cells.map((c) => c.textContent?.trim())).toEqual(['set-cookie', 'b=2']);
  });

  it('notes the secret names the server sent back', async () => {
    await setup();
    await done({ redactedNames: ['api_token'] });
    expect(text('resp-redacted')).toBe(
      'The server sent back the value of api_token. It is shown as ••••••. Saved bodies contain it.',
    );
  });

  it('shows the request as sent with masked secrets', async () => {
    await setup();
    doc.responseTab.set('request');
    await done();
    expect(text('resp-sent-url')).toBe('GET https://api.test/users?key=•••••• HTTP/1.1');
    expect(byId('resp-sent-headers')?.textContent).toContain('Bearer ••••••');
    expect(text('resp-sent-secrets')).toBe('Secrets used: api_key (query), api_token (auth).');
    expect(byId('resp-sent-body')).toBeNull();
    expect(el().textContent).toContain('No body was sent.');
  });

  it('shows the redirect chain and the sent body', async () => {
    await setup();
    doc.responseTab.set('request');
    await done({
      redirects: [{ status: 301, url: 'https://api.test/v2/users' }],
      droppedAuthHosts: ['cdn.test'],
      sent: { ...result().sent, bodyPreview: '{"name":"${user}"}' },
    });
    expect(text('resp-redirects')).toBe(
      'Redirected once: 301 https://api.test/v2/users → 200. Authorization was not sent to cdn.test.',
    );
    expect(frame('resp-sent-body').text()).toBe('{"name":"${user}"}');
    expect(frame('resp-sent-body').readOnly()).toBe(true);
  });

  it('shows JSON pretty by default and raw on request', async () => {
    await setup();
    await done();
    expect(frame('resp-body').text()).toBe('{\n  "id": 1\n}');
    expect(byId('resp-body')?.getAttribute('data-language')).toBe('json');
    expect(frame('resp-body').readOnly()).toBe(true);
    byId('resp-view-raw')!.querySelector('input')!.click();
    await settle();
    expect(doc.pretty()).toBe(false);
    expect(frame('resp-body').text()).toBe('{"id":1}');
    expect(byId('resp-body')?.getAttribute('data-language')).toBe('plain');
    byId('resp-view-pretty')!.querySelector('input')!.click();
    await settle();
    expect(doc.pretty()).toBe(true);
  });

  it('offers no Pretty view for a text body that is not JSON', async () => {
    await setup();
    await done({
      body: {
        kind: 'text',
        text: 'hello',
        contentType: 'text/plain',
        shownBytes: 5,
        totalBytes: 5,
        truncated: false,
        stoppedAtCap: false,
      },
    });
    expect(byId('resp-view-pretty')).toBeNull();
    expect(frame('resp-body').text()).toBe('hello');
  });

  it('toggles wrap and the expanded layout', async () => {
    await setup();
    await done();
    const wrap = byId('resp-wrap')!;
    // Pretty | Raw and Wrap sit at the end of the response tab row.
    expect(wrap.closest('.tab-row')).not.toBeNull();
    expect(byId('resp-view-pretty')?.closest('.tab-row')).not.toBeNull();
    expect(wrap.getAttribute('aria-keyshortcuts')).toBe('Alt+Z');
    expect(wrap.getAttribute('aria-pressed')).toBe('true');
    wrap.click();
    await settle();
    expect(doc.wrap()).toBe(false);
    expect(wrap.getAttribute('aria-pressed')).toBe('false');
    expect(frame('resp-body').wrap()).toBe(false);
    const expand = byId('resp-expand')!;
    expand.click();
    await settle();
    expect(doc.expanded()).toBe(true);
    expect(expand.getAttribute('aria-pressed')).toBe('true');
  });

  it('shows an empty body without copy or save', async () => {
    await setup();
    await done({ body: { kind: 'empty' } });
    expect(text('resp-no-body')).toBe('No body.');
    expect(byId('resp-copy')).toBeNull();
    expect(byId('resp-save')).toBeNull();
  });

  it('describes a binary body and saves it through the backend', async () => {
    await setup();
    http.saveBody.mockResolvedValue('report.pdf');
    await done({
      body: {
        kind: 'binary',
        contentType: 'application/pdf',
        totalBytes: 2048,
        stoppedAtCap: false,
      },
    });
    expect(byId('resp-binary')?.textContent).toContain(
      'application/pdf, 2.0 KiB. Save it to open it in another app.',
    );
    expect(byId('resp-copy')).toBeNull();
    byId('resp-save')!.click();
    await settle();
    expect(http.saveBody).toHaveBeenCalledWith('resp-1');
    expect(alerts.open).toHaveBeenCalledWith('Saved report.pdf', { appearance: 'positive' });
  });

  it('escapes the saved file name in the toast, which Taiga renders as HTML', async () => {
    await setup();
    http.saveBody.mockResolvedValue('<a href="https://x">x</a>.pdf');
    await done({
      body: { kind: 'binary', contentType: 'application/pdf', totalBytes: 10, stoppedAtCap: false },
    });
    byId('resp-save')!.click();
    await settle();
    expect(alerts.open).toHaveBeenCalledWith(
      'Saved &lt;a href=&quot;https://x&quot;&gt;x&lt;/a&gt;.pdf',
      { appearance: 'positive' },
    );
  });

  it('asks for a new send once the backend dropped the response', async () => {
    await setup();
    http.saveBody.mockRejectedValue(
      new IpcError('not_found', 'the response is no longer available', {
        key: 'errors.http.responseGone',
      }),
    );
    await done({
      body: { kind: 'binary', contentType: 'application/pdf', totalBytes: 10, stoppedAtCap: false },
    });
    byId('resp-save')!.click();
    await settle();
    expect(alerts.open).toHaveBeenCalledWith(
      'The response is no longer available; send the request again.',
      { label: 'Body not saved', appearance: 'negative' },
    );
  });

  it('says when only part of the body is shown', async () => {
    await setup();
    await done({
      body: {
        kind: 'text',
        text: 'abc',
        contentType: 'text/plain',
        shownBytes: 2048,
        totalBytes: 4096,
        truncated: true,
        stoppedAtCap: false,
      },
    });
    expect(text('resp-truncated')).toBe(
      'Showing the first 2.0 KiB of 4.0 KiB. Save the body to get all of it.',
    );
  });
});
