import { Component, input, output } from '@angular/core';
import { type ComponentFixture, TestBed } from '@angular/core/testing';
import { provideRouter } from '@angular/router';
import { TranslocoService } from '@jsverse/transloco';
import { provideTaiga, TuiNotificationService, TuiRoot } from '@taiga-ui/core';
import { of } from 'rxjs';
import { ConfigService } from '../../../core/ipc/config';
import {
  environment,
  fakeConfig,
  type FakeConfig,
  project,
  request,
} from '../../../core/ipc/config.fixture';
import type { RequestDefinition, VariableView } from '../../../core/ipc/config.models';
import type { HttpResult } from '../../../core/ipc/http';
import { IpcError } from '../../../core/ipc/ipc-error';
import { CodeFrame } from '../code-frame/code-frame';
import { EnvironmentActions } from '../../environments/environment-actions';
import { RequestBody } from '../request-body/request-body';
import { RequestDoc } from '../request-doc';
import { ResponseView } from '../response-view/response-view';
import { defaultSplit, RequestPanel } from './request-panel';

/** Rust never sends a secret value; this one only proves nothing would print it. */
const NEVER_SHOWN = 'value-that-must-not-render';

@Component({
  selector: 'app-code-frame',
  template: '',
  host: { '[attr.data-testid]': 'testId()' },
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

function plain(name: string, value: string): VariableView {
  return { name, kind: 'plain', value, hasValue: true };
}

function result(): HttpResult {
  return {
    responseId: 'resp-1',
    status: 201,
    reason: 'Created',
    httpVersion: 'HTTP/1.1',
    durationMs: 80,
    sizes: { headers: 64, body: 0, received: 0 },
    headers: [],
    body: { kind: 'empty' },
    redactedNames: [],
    sent: {
      method: 'POST',
      url: 'https://api.test/users',
      headers: [],
      bodyPreview: null,
      secrets: [],
    },
    redirects: [],
    droppedAuthHosts: [],
    environment: { id: 'e1', name: 'Prod', kind: 'production' },
  };
}

let doc: RequestDoc;

@Component({
  imports: [RequestPanel, TuiRoot],
  template: '<tui-root><app-request-panel [doc]="doc" /></tui-root>',
})
class Shell {
  protected readonly doc = doc;
}

// The panel renders every Taiga section at once; on a busy machine that outlasts 5 s.
describe('RequestPanel', { timeout: 20_000 }, () => {
  let fixture: ComponentFixture<Shell>;
  let config: FakeConfig;
  const http = {
    send: vi.fn<
      (
        id: string,
        draft: RequestDefinition,
        env: string | null,
        sendId: string,
      ) => Promise<HttpResult>
    >(),
    cancel: vi.fn(() => Promise.resolve()),
    drop: vi.fn(() => Promise.resolve()),
    saveBody: vi.fn(),
  };
  const alerts = { open: vi.fn(() => of(undefined)) };
  const environments = { openVariables: vi.fn(() => Promise.resolve()) };
  const byId = <T extends HTMLElement = HTMLElement>(id: string): T | null =>
    document.body.querySelector<T>(`[data-testid="${id}"]`);
  const text = (id: string) => byId(id)?.textContent?.replace(/\s+/g, ' ').trim();
  const settle = async () => {
    for (let i = 0; i < 3; i++) {
      await fixture.whenStable();
      await new Promise((r) => setTimeout(r));
    }
  };
  const typeUrl = async (value: string) => {
    const url = byId<HTMLInputElement>('req-url')!;
    url.value = value;
    url.dispatchEvent(new Event('input'));
    await settle();
  };
  const key = (target: HTMLElement, key: string) =>
    target.dispatchEvent(new KeyboardEvent('keydown', { key, ctrlKey: true, bubbles: true }));

  async function setup(definition: Partial<RequestDefinition> = {}): Promise<void> {
    config = fakeConfig();
    config.variables.set([
      plain('base_url', 'https://api.test'),
      { name: 'api_token', kind: 'secret', value: NEVER_SHOWN, hasValue: true },
    ]);
    config.projects.set([
      project('p1', 'Payments', {
        environments: [environment('e1', 'Prod', 'production', [plain('user', 'deploy')])],
        activeEnvironmentId: 'e1',
      }),
    ]);
    const node = request('r1', 'Create user', 'p1', null, {
      method: 'POST',
      url: '${base_url}/users',
      ...definition,
    });
    config.nodes.set([node]);
    doc = new RequestDoc({ config, http }, node);
    TestBed.configureTestingModule({
      imports: [Shell],
      providers: [
        provideTaiga(),
        provideRouter([]),
        { provide: ConfigService, useValue: config },
        { provide: EnvironmentActions, useValue: environments },
        { provide: TuiNotificationService, useValue: alerts },
      ],
    });
    for (const component of [RequestBody, ResponseView]) {
      TestBed.overrideComponent(component, {
        remove: { imports: [CodeFrame] },
        add: { imports: [StubCodeFrame] },
      });
    }
    TestBed.inject(TranslocoService);
    fixture = TestBed.createComponent(Shell);
    await settle();
  }

  beforeEach(() => vi.clearAllMocks());

  it('picks the method from the menu', async () => {
    await setup();
    const method = byId('req-method')!;
    expect(method.querySelector('[data-testid="method-badge"]')?.getAttribute('data-method')).toBe(
      'POST',
    );
    method.click();
    await settle();
    expect(byId('req-method-POST')?.getAttribute('aria-checked')).toBe('true');
    byId('req-method-DELETE')!.click();
    await settle();
    expect(doc.draft().method).toBe('DELETE');
    expect(method.querySelector('[data-testid="method-badge"]')?.getAttribute('data-method')).toBe(
      'DELETE',
    );
  });

  it('splits the typed URL into the draft URL and the query rows', async () => {
    await setup();
    expect(byId<HTMLInputElement>('req-url')!.value).toBe('${base_url}/users');
    await typeUrl('${base_url}/users?page=2&sort=name');
    expect(doc.draft().url).toBe('${base_url}/users');
    expect(doc.draft().query).toEqual([
      { name: 'page', value: '2', enabled: true },
      { name: 'sort', value: 'name', enabled: true },
    ]);
    expect(byId<HTMLInputElement>('req-param-key-1')!.value).toBe('sort');
    expect(byId('req-tab-params')?.textContent).toContain('2');
    expect(text('req-preview')).toContain('https://api.test/users?page=2&sort=name');
    expect(byId('req-preview')?.getAttribute('data-state')).toBe('ok');
  });

  it('rebuilds the URL from the params table', async () => {
    await setup({ query: [{ name: 'page', value: '2', enabled: true }] });
    expect(byId<HTMLInputElement>('req-url')!.value).toBe('${base_url}/users?page=2');
    byId('req-param-enabled-0')!.click();
    await settle();
    expect(byId<HTMLInputElement>('req-url')!.value).toBe('${base_url}/users');
  });

  it('sends the draft in the active environment and shows the response', async () => {
    await setup();
    http.send.mockResolvedValue(result());
    const send = byId('req-send')!;
    expect(send.getAttribute('aria-label')).toBe('Send in Prod, Production');
    send.click();
    await settle();
    expect(http.send).toHaveBeenCalledWith('r1', doc.draft(), 'e1', expect.any(String));
    expect(byId('response')?.getAttribute('data-state')).toBe('done');
    expect(text('resp-status')).toBe('201 Created');
  });

  it('turns Send into Cancel while sending', async () => {
    await setup();
    http.send.mockReturnValue(new Promise(() => undefined));
    const send = byId('req-send')!;
    expect(send.getAttribute('data-sending')).toBe('false');
    send.click();
    await settle();
    expect(send.getAttribute('data-sending')).toBe('true');
    expect(send.textContent?.trim()).toBe('Cancel');
    expect(byId('response')?.getAttribute('data-state')).toBe('sending');

    send.click();
    await settle();
    const sendId = http.send.mock.calls[0][3];
    expect(http.cancel).toHaveBeenCalledWith(sendId);
    expect(http.send).toHaveBeenCalledOnce();
    expect(send.getAttribute('data-sending')).toBe('false');
    expect(send.textContent?.trim()).toBe('Send');
    expect(byId('response')?.getAttribute('data-state')).toBe('cancelled');
  });

  it('sends on Ctrl+Enter and ignores it while sending', async () => {
    await setup();
    http.send.mockReturnValue(new Promise(() => undefined));
    key(byId('req-url')!, 'Enter');
    await settle();
    key(byId('req-url')!, 'Enter');
    await settle();
    expect(http.send).toHaveBeenCalledOnce();
  });

  it('saves on Ctrl+S', async () => {
    await setup();
    const update = vi.spyOn(config, 'updateRequest');
    expect(byId<HTMLButtonElement>('req-save')!.disabled).toBe(true);
    await typeUrl('${base_url}/accounts');
    expect(byId<HTMLButtonElement>('req-save')!.disabled).toBe(false);
    key(byId('req-url')!, 's');
    await settle();
    expect(update).toHaveBeenCalledWith('r1', doc.draft());
    expect(doc.dirty()).toBe(false);
    // Announced politely, never a toast (spec H5).
    expect(alerts.open).not.toHaveBeenCalled();
    const live = byId('req-saved')!;
    expect(live.getAttribute('role')).toBe('status');
    expect(live.textContent?.trim()).toBe('Saved');
    expect(byId<HTMLButtonElement>('req-save')!.disabled).toBe(true);
    await typeUrl('${base_url}/people');
    expect(live.textContent?.trim()).toBe('');
  });

  it('keeps a failed save in a notification under the bar', async () => {
    await setup();
    vi.spyOn(config, 'updateRequest').mockRejectedValue(
      new IpcError('invalid_input', 'The URL is too long.'),
    );
    await typeUrl('${base_url}/accounts');
    byId('req-save')!.click();
    await settle();
    expect(byId('req-save-error')?.getAttribute('role')).toBe('alert');
    expect(byId('req-saved')?.textContent?.trim()).toBe('');
    expect(doc.dirty()).toBe(true);
  });

  it('puts the count or kind after each section label, spelled out for screen readers', async () => {
    await setup({
      query: [
        { name: 'a', value: '1', enabled: true },
        { name: 'b', value: '2', enabled: false },
      ],
      headers: [{ name: 'X-A', value: '1', enabled: true }],
      body: { kind: 'json', text: '{}' },
      auth: { kind: 'bearer', token: '${api_token}' },
    });
    expect(text('req-tab-params')).toBe('Params 1');
    expect(byId('req-tab-headers')?.getAttribute('aria-label')).toBe('Headers, 1 enabled');
    expect(text('req-tab-body')).toBe('Body JSON');
    expect(byId('req-tab-auth')?.getAttribute('aria-label')).toBe('Auth, Bearer');
    expect(byId('req-tab-settings')?.getAttribute('aria-label')).toBe('Settings');
    expect(byId('req-tab-params')?.querySelector('.count')?.textContent).toBe('1');
  });

  it('keeps the environment marker on the resolved line only', async () => {
    await setup();
    expect(byId('req-preview-env')).not.toBeNull();
    await typeUrl('${base_url}/users/${user_id}');
    expect(byId('req-preview')?.getAttribute('data-state')).toBe('missing');
    expect(byId('req-preview-env')).toBeNull();
    expect(text('req-preview')).toContain('Missing in Prod: user_id');
  });

  it('defaults the split to 40 % on short windows and 45 % above', () => {
    expect(defaultSplit(800)).toBe(0.4);
    expect(defaultSplit(720)).toBe(0.4);
    expect(defaultSplit(801)).toBe(0.45);
  });

  it('asks for a URL instead of sending an empty one', async () => {
    await setup({ url: '' });
    expect(byId('req-preview')).toBeNull();
    byId('req-send')!.click();
    await settle();
    expect(text('req-url-error')).toBe('Enter a URL.');
    expect(http.send).not.toHaveBeenCalled();
    await typeUrl('https://api.test');
    expect(byId('req-url-error')).toBeNull();
  });

  it('lists missing variables and opens the active environment to add them', async () => {
    await setup({ url: '${base_url}/users/${user_id}' });
    const preview = byId('req-preview')!;
    expect(preview.getAttribute('data-state')).toBe('missing');
    expect(preview.textContent).toContain('Missing in Prod: user_id');
    const add = byId('req-preview-add')!;
    expect(add.textContent?.trim()).toBe('Add to Prod');
    add.click();
    await settle();
    expect(environments.openVariables).toHaveBeenCalledWith('p1', 'env:e1', ['user_id']);

    byId('req-send')!.click();
    await settle();
    expect(http.send).not.toHaveBeenCalled();
    expect(byId('response')?.getAttribute('data-code')).toBe('missing_variables');
  });

  it('never puts a secret value in the page', async () => {
    await setup({
      query: [{ name: 'key', value: '${api_token}', enabled: true }],
      headers: [{ name: 'Authorization', value: 'Bearer ${api_token}', enabled: true }],
      auth: { kind: 'bearer', token: '${api_token}' },
    });
    expect(text('req-preview')).toContain('https://api.test/users?key=••••••');
    const page = () => [
      document.body.textContent ?? '',
      ...[...document.body.querySelectorAll('input')].map((i) => i.value),
    ];
    for (const section of ['params', 'headers', 'auth']) {
      byId(`req-tab-${section}`)!.click();
      await settle();
      expect(doc.section()).toBe(section);
      if (section === 'headers') {
        byId('req-headers-auto')!.click();
        await settle();
        expect(byId('req-header-auto-Authorization')?.dataset['overridden']).toBe('true');
        expect(byId('req-header-auto-Host')?.textContent).toContain('api.test');
      }
      for (const shown of page()) {
        expect(shown).not.toContain(NEVER_SHOWN);
      }
    }
    expect(byId<HTMLInputElement>('req-auth-token')!.value).toBe('${api_token}');
  });
});
