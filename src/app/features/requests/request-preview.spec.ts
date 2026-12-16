import { TestBed } from '@angular/core/testing';
import { TranslocoService } from '@jsverse/transloco';
import { request } from '../../core/ipc/config.fixture';
import type { RequestDefinition, VariableView } from '../../core/ipc/config.models';
import type { VariableLayers } from '../../shared/template';
import { definitionOf } from './request-model';
import {
  authSecretNames,
  draftReferences,
  MASK,
  previewRequest,
  referenceHints,
} from './request-preview';

const plain = (name: string, value: string): VariableView => ({
  name,
  kind: 'plain',
  value,
  hasValue: true,
});
const secret = (name: string): VariableView => ({
  name,
  kind: 'secret',
  value: null,
  hasValue: true,
});

const LAYERS: VariableLayers = {
  global: [plain('host', 'global.example.com'), secret('api_token')],
  project: [plain('host', 'api.example.com'), plain('user_id', '42')],
  environment: [plain('user_id', '7')],
};

const draft = (definition: Partial<RequestDefinition>): RequestDefinition =>
  definitionOf(request('r1', 'Get user', 'p1', null, definition));

describe('request-preview', () => {
  beforeEach(() => TestBed.inject(TranslocoService));

  it('resolves the URL and the enabled query rows with the nearest layer', () => {
    const preview = previewRequest(
      draft({
        url: 'https://${host}/users/${user_id}#top',
        query: [
          { name: 'page', value: '2', enabled: true },
          { name: 'off', value: 'x', enabled: false },
          { name: 'flag', value: '', enabled: true },
        ],
      }),
      LAYERS,
    );
    expect(preview).toEqual({
      state: 'ok',
      url: 'https://api.example.com/users/7?page=2&flag#top',
      missing: [],
      error: null,
      secrets: [],
      plainHttpHost: null,
    });
  });

  it('masks secrets in query values and headers, and names the plain HTTP host', () => {
    const preview = previewRequest(
      draft({
        url: 'http://${host}/v1',
        query: [{ name: 'token', value: '${api_token}', enabled: true }],
      }),
      LAYERS,
    );
    expect(preview.url).toBe(`http://api.example.com/v1?token=${MASK}`);
    expect(preview.secrets).toEqual(['api_token']);
    expect(preview.plainHttpHost).toBe('api.example.com');
    expect(
      previewRequest(
        draft({
          url: 'http://localhost:8080/v1',
          headers: [{ name: 'X-Token', value: '${api_token}', enabled: true }],
        }),
        LAYERS,
      ).plainHttpHost,
    ).toBeNull();
  });

  it('refuses a secret in the URL or a query name', () => {
    expect(previewRequest(draft({ url: 'https://x.com/${api_token}' }), LAYERS)).toEqual(
      expect.objectContaining({
        state: 'error',
        error: 'Secret in the URL: api_token. Use a header or a query parameter.',
      }),
    );
    expect(
      previewRequest(
        draft({
          url: 'https://x.com',
          query: [{ name: '${api_token}', value: '1', enabled: true }],
        }),
        LAYERS,
      ).state,
    ).toBe('error');
  });

  it('lists missing names over every field, sorted', () => {
    const preview = previewRequest(
      draft({
        url: 'https://${base}/users',
        headers: [{ name: 'X-Id', value: '${zeta}', enabled: true }],
        body: { kind: 'json', text: '{"a":"${alpha}"}' },
      }),
      LAYERS,
    );
    expect(preview.state).toBe('missing');
    expect(preview.missing).toEqual(['alpha', 'base', 'zeta']);
  });

  it('checks the auth secret field', () => {
    const basic = (password: string) =>
      previewRequest(
        draft({ url: 'https://x.com', auth: { kind: 'basic', username: 'me', password } }),
        LAYERS,
      );
    expect(basic('${api_token}')).toEqual(
      expect.objectContaining({ state: 'ok', secrets: ['api_token'] }),
    );
    expect(basic('').error).toBe('Pick a secret variable.');
    expect(basic('${host}').error).toBe('plain variable host used in a secret field');
    expect(basic('${nothing}').missing).toEqual(['nothing']);
  });

  it('reports empty, invalid and non-HTTP URLs', () => {
    expect(previewRequest(draft({ url: '  ' }), LAYERS).state).toBe('empty');
    expect(previewRequest(draft({ url: 'not a url' }), LAYERS)).toEqual(
      expect.objectContaining({
        state: 'error',
        error: 'Not a valid URL after resolving: not a url',
      }),
    );
    expect(previewRequest(draft({ url: 'ftp://x.com' }), LAYERS).error).toBe(
      'Not a valid URL after resolving: ftp:',
    );
    expect(previewRequest(draft({ url: 'https://${bad name}' }), LAYERS).state).toBe('error');
  });

  it('collects the references of a draft and its auth secret names', () => {
    const definition = draft({
      url: 'https://${host}',
      // A disabled row is not sent, so its references do not count.
      query: [{ name: 'q', value: '${term}', enabled: false }],
      body: { kind: 'form', fields: [{ name: 'f', value: '${field}', enabled: true }] },
      auth: { kind: 'bearer', token: '${api_token}' },
    });
    expect(draftReferences(definition).sort()).toEqual(['api_token', 'field', 'host']);
    expect(authSecretNames(definition)).toEqual(['api_token']);
    expect(authSecretNames(draft({}))).toEqual([]);
  });

  it('describes each reference of a value once, never with a secret value', () => {
    expect(referenceHints('${user_id}-${api_token}-${user_id}-${nope}', LAYERS)).toEqual([
      { name: 'user_id', value: '7', secret: false, layer: 'environment' },
      { name: 'api_token', value: null, secret: true, layer: 'global' },
      { name: 'nope', value: null, secret: false, layer: null },
    ]);
  });
});
