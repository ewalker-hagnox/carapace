import { Component } from '@angular/core';
import { type ComponentFixture, TestBed } from '@angular/core/testing';
import { TranslocoService } from '@jsverse/transloco';
import { provideTaiga, TuiRoot } from '@taiga-ui/core';
import { ConfigService } from '../../../core/ipc/config';
import {
  environment,
  fakeConfig,
  type FakeConfig,
  project,
  request,
} from '../../../core/ipc/config.fixture';
import type { RequestAuth as Auth, VariableView } from '../../../core/ipc/config.models';
import { RequestDoc } from '../request-doc';
import { RequestAuth } from './request-auth';

/** Rust never sends a secret value; this one only proves nothing would print it. */
const NEVER_SHOWN = 'value-that-must-not-render';

function secret(name: string): VariableView {
  return { name, kind: 'secret', value: null, hasValue: true };
}

let doc: RequestDoc;

@Component({
  imports: [RequestAuth, TuiRoot],
  template: '<tui-root><app-request-auth [doc]="doc" /></tui-root>',
})
class Shell {
  protected readonly doc = doc;
}

describe('RequestAuth', () => {
  let fixture: ComponentFixture<Shell>;
  let config: FakeConfig;
  const http = { send: vi.fn(), cancel: vi.fn(), drop: vi.fn(), saveBody: vi.fn() };
  const byId = <T extends HTMLElement = HTMLElement>(id: string): T | null =>
    document.body.querySelector<T>(`[data-testid="${id}"]`);
  const settle = async () => {
    for (let i = 0; i < 3; i++) {
      await fixture.whenStable();
      await new Promise((r) => setTimeout(r));
    }
  };
  const kind = async (value: string) => {
    byId(`req-auth-kind-${value}`)!.querySelector('input')!.click();
    await settle();
  };

  async function setup(auth: Auth = { kind: 'none' }): Promise<void> {
    config = fakeConfig();
    config.variables.set([
      secret('api_token'),
      { name: 'base_url', kind: 'plain', value: 'https://api.test', hasValue: true },
      { name: 'leaked', kind: 'secret', value: NEVER_SHOWN, hasValue: true },
    ]);
    config.projects.set([
      project('p1', 'Payments', {
        variables: [
          secret('db_password'),
          { name: 'user', kind: 'plain', value: 'deploy', hasValue: true },
        ],
        environments: [environment('e1', 'Prod', 'production', [secret('prod_token')])],
        activeEnvironmentId: 'e1',
      }),
    ]);
    const node = request('r1', 'Get user', 'p1', null, { url: '${base_url}/users', auth });
    config.nodes.set([node]);
    doc = new RequestDoc({ config, http }, node);
    TestBed.configureTestingModule({
      imports: [Shell],
      providers: [provideTaiga(), { provide: ConfigService, useValue: config }],
    });
    TestBed.inject(TranslocoService);
    fixture = TestBed.createComponent(Shell);
    await settle();
  }

  beforeEach(() => vi.clearAllMocks());

  it('says nothing is sent when the kind is None', async () => {
    await setup();
    expect(byId<HTMLInputElement>('req-auth-kind-none')!.querySelector('input')!.checked).toBe(
      true,
    );
    expect(fixture.nativeElement.textContent).toContain('No authentication is sent.');
    expect(byId('req-auth-token')).toBeNull();
    expect(byId('req-auth-required')).toBeNull();
  });

  it('switches the kind and keeps the picked secret between Basic and Bearer', async () => {
    await setup();
    await kind('bearer');
    expect(doc.draft().auth).toEqual({ kind: 'bearer', token: null });
    expect(byId('req-auth-token')).not.toBeNull();
    expect(byId('req-auth-username')).toBeNull();

    doc.setAuth({ kind: 'bearer', token: '${api_token}' });
    await settle();
    await kind('basic');
    expect(doc.draft().auth).toEqual({ kind: 'basic', username: '', password: '${api_token}' });
    expect(byId('req-auth-username')).not.toBeNull();
    expect(byId('req-auth-password')).not.toBeNull();

    await kind('none');
    expect(doc.draft().auth).toEqual({ kind: 'none' });
  });

  it('writes the typed username', async () => {
    await setup({ kind: 'basic', username: '', password: '${db_password}' });
    const input = byId<HTMLInputElement>('req-auth-username')!;
    input.value = 'deploy';
    input.dispatchEvent(new Event('input'));
    await settle();
    expect(doc.draft().auth).toEqual({
      kind: 'basic',
      username: 'deploy',
      password: '${db_password}',
    });
  });

  it('offers only secret variables, as references, and picks one', async () => {
    await setup({ kind: 'bearer', token: null });
    // The label sits outside the small field; the placeholder keeps the body font.
    expect(byId('req-auth-token')!.closest('label[tuiLabel]')?.textContent).toContain('Token');
    expect(byId('req-auth-token')!.classList).not.toContain('mono');
    byId('req-auth-token')!.click();
    await settle();
    const options = [
      ...document.body.querySelectorAll<HTMLElement>('[data-testid^="req-secret-option-"]'),
    ].map((o) => o.dataset['testid']);
    expect(options).toEqual([
      'req-secret-option-api_token',
      'req-secret-option-db_password',
      'req-secret-option-leaked',
      'req-secret-option-prod_token',
    ]);
    expect(byId('req-secret-option-base_url')).toBeNull();
    expect(byId('req-secret-option-user')).toBeNull();
    const token = byId('req-secret-option-api_token')!;
    expect(token.querySelector('.mono')?.textContent?.trim()).toBe('${api_token}');
    expect(token.textContent).toContain('Global');
    expect(byId('req-secret-option-prod_token')?.textContent).toContain('Prod');

    token.click();
    await settle();
    expect(doc.draft().auth).toEqual({ kind: 'bearer', token: '${api_token}' });
    expect(byId<HTMLInputElement>('req-auth-token')!.value).toBe('${api_token}');
    expect(byId('req-auth-token')!.classList).toContain('mono');
    expect(byId('req-auth-required')).toBeNull();
  });

  it('never renders a secret value', async () => {
    await setup({ kind: 'basic', username: 'deploy', password: '${leaked}' });
    byId('req-auth-password')!.click();
    await settle();
    expect(byId('req-secret-option-leaked')).not.toBeNull();
    expect(document.body.textContent).not.toContain(NEVER_SHOWN);
    for (const input of document.body.querySelectorAll('input')) {
      expect(input.value).not.toContain(NEVER_SHOWN);
    }
  });

  it('asks for a secret until one is picked', async () => {
    await setup({ kind: 'bearer', token: null });
    expect(byId('req-auth-required')?.textContent?.trim()).toBe('Pick a secret variable.');
    doc.setAuth({ kind: 'bearer', token: '${api_token}' });
    await settle();
    expect(byId('req-auth-required')).toBeNull();
  });

  it('still shows a picked secret that is no longer defined', async () => {
    await setup({ kind: 'bearer', token: '${old_token}' });
    expect(byId<HTMLInputElement>('req-auth-token')!.value).toBe('${old_token}');
    byId('req-auth-token')!.click();
    await settle();
    expect(byId('req-secret-option-old_token')).not.toBeNull();
  });
});
