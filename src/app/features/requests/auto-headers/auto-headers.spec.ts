import { TestBed } from '@angular/core/testing';
import { provideTaiga } from '@taiga-ui/core';
import type { RequestDefinition } from '../../../core/ipc/config.models';
import { UpdateStore } from '../../updates/update-store';
import { AutoHeaders, automaticHeaders } from './auto-headers';

type Draft = Pick<RequestDefinition, 'headers' | 'body' | 'auth'>;

const draft = (extra: Partial<Draft> = {}): Draft => ({
  headers: [],
  body: { kind: 'none' },
  auth: { kind: 'none' },
  ...extra,
});

const names = (d: Draft) => automaticHeaders(d, null, '0.4.0').map((h) => h.name);

describe('automaticHeaders', () => {
  it('lists the headers every request gets', () => {
    expect(automaticHeaders(draft(), 'https://api.example.com:8443/users?id=1', '0.4.0')).toEqual([
      { name: 'Host', value: 'api.example.com:8443', hint: null, overridden: false },
      { name: 'User-Agent', value: 'Carapace/0.4.0', hint: null, overridden: false },
      { name: 'Accept', value: '*/*', hint: null, overridden: false },
      { name: 'Accept-Encoding', value: 'gzip, deflate', hint: null, overridden: false },
    ]);
  });

  it('says where Host comes from when the URL does not resolve, and drops an unknown version', () => {
    const [host, agent] = automaticHeaders(draft(), null, null);
    expect(host).toEqual({ name: 'Host', value: null, hint: 'host', overridden: false });
    expect(agent.value).toBe('Carapace');
    expect(automaticHeaders(draft(), 'not a url', null)[0].hint).toBe('host');
  });

  it('derives Content-Type from the body kind and adds Content-Length with a body', () => {
    const type = (body: Draft['body']) =>
      automaticHeaders(draft({ body }), null, null).find((h) => h.name === 'Content-Type')?.value;
    expect(type({ kind: 'json', text: '{}' })).toBe('application/json');
    expect(type({ kind: 'form', fields: [] })).toBe('application/x-www-form-urlencoded');
    expect(type({ kind: 'multipart', parts: [] })).toBe('multipart/form-data');
    expect(type({ kind: 'raw', text: 'a', contentType: ' text/csv ' })).toBe('text/csv');
    expect(type({ kind: 'raw', text: 'a', contentType: '' })).toBe('text/plain');
    expect(names(draft())).not.toContain('Content-Length');
    const length = automaticHeaders(draft({ body: { kind: 'json', text: '' } }), null, null).at(-1);
    expect(length).toEqual({
      name: 'Content-Length',
      value: null,
      hint: 'length',
      overridden: false,
    });
  });

  it('follows the order of the backend', () => {
    expect(
      names(draft({ auth: { kind: 'bearer', token: null }, body: { kind: 'json', text: '' } })),
    ).toEqual([
      'Host',
      'User-Agent',
      'Accept',
      'Accept-Encoding',
      'Authorization',
      'Content-Type',
      'Content-Length',
    ]);
  });

  it('masks Authorization when the request has auth', () => {
    const auth = automaticHeaders(
      draft({ auth: { kind: 'bearer', token: '${api_token}' } }),
      null,
      null,
    ).find((h) => h.name === 'Authorization');
    expect(auth?.value).toBe('••••••');
    expect(names(draft())).not.toContain('Authorization');
  });

  it('marks a header the request sets itself, ignoring case and disabled rows', () => {
    const list = automaticHeaders(
      draft({
        headers: [
          { name: ' user-agent ', value: 'curl/8', enabled: true },
          { name: 'Accept', value: 'application/json', enabled: false },
        ],
      }),
      null,
      null,
    );
    expect(list.filter((h) => h.overridden).map((h) => h.name)).toEqual(['User-Agent']);
  });

  it('never marks Content-Length replaced: the send refuses a user one', () => {
    const list = automaticHeaders(
      draft({
        body: { kind: 'json', text: '{}' },
        headers: [
          { name: 'Content-Length', value: '2', enabled: true },
          { name: 'content-type', value: 'application/merge-patch+json', enabled: true },
        ],
      }),
      null,
      null,
    );
    expect(list.filter((h) => h.overridden).map((h) => h.name)).toEqual(['Content-Type']);
  });
});

describe('AutoHeaders', () => {
  async function setup(d: Draft, url: string | null = null): Promise<HTMLElement> {
    TestBed.configureTestingModule({ providers: [provideTaiga()] });
    TestBed.inject(UpdateStore).state.set({ current: '0.4.0' } as never);
    const fixture = TestBed.createComponent(AutoHeaders);
    fixture.componentRef.setInput('draft', d);
    fixture.componentRef.setInput('url', url);
    await fixture.whenStable();
    return fixture.nativeElement as HTMLElement;
  }

  it('is closed by default and shows the count', async () => {
    const el = await setup(draft({ body: { kind: 'json', text: '{}' } }));
    const toggle = el.querySelector<HTMLButtonElement>('[data-testid="req-headers-auto"]')!;
    expect(toggle.textContent?.trim()).toBe('Automatic headers (6)');
    expect(el.querySelector('[data-testid="req-header-auto-Host"]')).toBeNull();
  });

  it('lists the rows when opened and marks the replaced ones', async () => {
    const el = await setup(
      draft({ headers: [{ name: 'accept', value: 'text/html', enabled: true }] }),
      'https://api.example.com/users',
    );
    el.querySelector<HTMLButtonElement>('[data-testid="req-headers-auto"]')!.click();
    await new Promise((r) => setTimeout(r));
    TestBed.tick();
    const row = (name: string) =>
      el.querySelector<HTMLElement>(`[data-testid="req-header-auto-${name}"]`)!;
    expect(el.textContent).toContain(
      'A header you add with the same name replaces the automatic one.',
    );
    expect(row('Host').textContent).toContain('api.example.com');
    expect(row('User-Agent').textContent).toContain('Carapace/0.4.0');
    expect(row('Accept').dataset['overridden']).toBe('true');
    expect(row('Accept').textContent).toContain('Replaced');
    expect(row('Host').dataset['overridden']).toBe('false');
  });
});
