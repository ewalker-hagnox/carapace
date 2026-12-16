import { TestBed } from '@angular/core/testing';
import { TranslocoService } from '@jsverse/transloco';
import { IpcError } from '../../core/ipc/ipc-error';
import { responseError } from './response-error';

describe('responseError', () => {
  beforeEach(() => TestBed.inject(TranslocoService));

  it('names the missing variables and the layer to fix them in', () => {
    const error = new IpcError('missing_variables', 'missing', {
      key: 'errors.http.missingVariables',
      params: { names: ['api_host', 'user_id'], env: 'Prod' },
    });
    expect(responseError(error)).toEqual(
      expect.objectContaining({
        title: 'Missing variables in Prod',
        detail: 'api_host, user_id are not defined in Prod, the project or global variables.',
        note: null,
        variables: true,
      }),
    );
    expect(
      responseError(new IpcError('missing_variables', 'm', { params: { names: ['a'] } }), {
        home: true,
      }),
    ).toEqual(
      expect.objectContaining({
        title: 'Missing variables',
        detail: 'a is not defined in the global variables.',
      }),
    );
  });

  it('uses the count the backend sends for the plural', () => {
    const missing = (names: string, count: number) =>
      responseError(
        new IpcError('missing_variables', 'missing', {
          key: 'errors.http.missingVariablesNone',
          params: { names, count },
        }),
      ).detail;
    expect(missing('user_id', 1)).toBe(
      'user_id is not defined in the project or global variables.',
    );
    expect(missing('api_host, user_id', 2)).toContain('api_host, user_id are not defined');
  });

  it('names every secret found in the URL', () => {
    const inUrl = (names: string, count: number) =>
      responseError(
        new IpcError('secret_in_url', 'secret', {
          key: 'errors.http.secretInUrl',
          params: { names, count },
        }),
      ).detail;
    expect(inUrl('api_token', 1)).toBe(
      'The secret api_token is in the URL; use a header or a query parameter. Check the URL and its variables.',
    );
    expect(inUrl('a, b', 2)).toContain('The secrets a, b are in the URL');
  });

  it('points a secret without a value to Variables', () => {
    const error = new IpcError('secret_not_set', 'no value', { params: { name: 'api_token' } });
    expect(responseError(error, { env: 'Dev' })).toEqual(
      expect.objectContaining({
        title: 'Secret not set',
        detail: 'api_token has no value in Dev on this computer.',
        variables: true,
      }),
    );
  });

  it('reads the TLS reason from the key and always adds the verification note', () => {
    const tls = (key: string) =>
      responseError(new IpcError('tls', 'tls', { key, params: { host: 'api.example.com' } }));
    expect(tls('errors.http.tls.expired')).toEqual(
      expect.objectContaining({
        title: 'Secure connection failed',
        detail: 'The certificate of api.example.com has expired.',
        note: 'Carapace always verifies certificates.',
        variables: false,
      }),
    );
    // Host names are cut out so they render in mono.
    expect(tls('errors.http.tls.expired').detailParts).toEqual([
      { text: 'The certificate of ' },
      { text: 'api.example.com', mono: true },
      { text: ' has expired.' },
    ]);
    expect(tls('errors.http.tls.untrusted').detail).toContain('is not trusted');
    expect(tls('errors.http.tls.nameMismatch').detail).toContain('is for another name');
    expect(tls('errors.http.tls.version').detail).toBe(
      'The server does not support a secure TLS version.',
    );
  });

  it('shows the unreachable host in mono', () => {
    const view = responseError(
      new IpcError('network', 'refused', { params: { host: '127.0.0.1:1' } }),
    );
    expect(view.title).toBe('Could not reach 127.0.0.1:1');
    expect(view.titleParts).toEqual([
      { text: 'Could not reach ' },
      { text: '127.0.0.1:1', mono: true },
    ]);
  });

  it('uses the request timeout when the error carries none', () => {
    expect(responseError(new IpcError('timeout', 'slow'), { timeoutSecs: 12 }).title).toBe(
      'No response within 12 s',
    );
    expect(responseError(new IpcError('timeout', 'slow', { params: { seconds: 5 } })).title).toBe(
      'No response within 5 s',
    );
  });

  it('titles the network, redirect, protocol and other failures', () => {
    expect(
      responseError(new IpcError('network', 'refused', { params: { host: 'x.com' } })).title,
    ).toBe('Could not reach x.com');
    expect(responseError(new IpcError('too_many_redirects', 'loop')).title).toBe(
      'Too many redirects',
    );
    expect(responseError(new IpcError('protocol', 'bad')).title).toBe('Invalid response');
    expect(responseError(new IpcError('io', 'disk')).title).toBe('Request failed');
  });
});
