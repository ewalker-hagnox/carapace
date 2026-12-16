import { TestBed } from '@angular/core/testing';
import { clearMocks, mockIPC } from '@tauri-apps/api/mocks';
import type { RequestDefinition } from './config.models';
import { HttpService } from './http';
import { IpcError } from './ipc-error';

const draft: RequestDefinition = {
  method: 'GET',
  url: 'https://${api}/users',
  query: [{ name: 'limit', value: '10', enabled: true }],
  headers: [],
  body: { kind: 'none' },
  auth: { kind: 'bearer', token: '${token}' },
  settings: { followRedirects: true, timeoutSecs: 30 },
};

describe('HttpService', () => {
  let service: HttpService;
  let calls: { cmd: string; args: unknown }[];
  let handler: (cmd: string) => unknown;

  beforeEach(() => {
    calls = [];
    handler = () => null;
    mockIPC((cmd, args) => {
      calls.push({ cmd, args });
      return handler(cmd);
    });
    service = TestBed.inject(HttpService);
  });

  afterEach(() => clearMocks());

  it('sends the draft with the environment and the send id', async () => {
    handler = () => ({ responseId: 'r1', status: 200 });
    const result = await service.send('q1', draft, 'e1', 's1');
    expect(result.responseId).toBe('r1');
    expect(calls).toEqual([
      {
        cmd: 'send_request',
        args: { requestId: 'q1', draft, environmentId: 'e1', sendId: 's1' },
      },
    ]);
  });

  it('maps a send error to an IpcError with its code', async () => {
    handler = () => {
      throw { code: 'tls', message: 'Untrusted', key: 'errors.http.tls.untrusted' };
    };
    const error = await service.send('q1', draft, null, 's1').catch((e: unknown) => e);
    expect(error).toBeInstanceOf(IpcError);
    expect((error as IpcError).code).toBe('tls');
    expect((error as IpcError).key).toBe('errors.http.tls.untrusted');
  });

  it('cancels, drops and saves by id, and never throws on cancel or drop', async () => {
    handler = (cmd) => {
      if (cmd === 'save_response_body') {
        return 'users-200.json';
      }
      throw { code: 'io', message: 'x' };
    };
    await expect(service.cancel('s1')).resolves.toBeUndefined();
    await expect(service.drop('r1')).resolves.toBeUndefined();
    await expect(service.saveBody('r1')).resolves.toBe('users-200.json');
    expect(calls.map((c) => [c.cmd, c.args])).toEqual([
      ['cancel_request', { sendId: 's1' }],
      ['drop_response', { responseId: 'r1' }],
      ['save_response_body', { responseId: 'r1' }],
    ]);
  });
});
