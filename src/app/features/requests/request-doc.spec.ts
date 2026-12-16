import { TestBed } from '@angular/core/testing';
import { TranslocoService } from '@jsverse/transloco';
import { fakeConfig, project, request } from '../../core/ipc/config.fixture';
import type { Mock } from 'vitest';
import type { HttpResult, HttpService } from '../../core/ipc/http';
import { IpcError } from '../../core/ipc/ipc-error';
import { RequestDoc } from './request-doc';

function deferred<T>() {
  let resolve!: (value: T) => void;
  let reject!: (reason: unknown) => void;
  const promise = new Promise<T>((res, rej) => {
    resolve = res;
    reject = rej;
  });
  return { promise, resolve, reject };
}

const result = (responseId: string) => ({ responseId, status: 200 }) as HttpResult;

describe('RequestDoc', () => {
  let config: ReturnType<typeof fakeConfig>;
  let http: {
    send: Mock<HttpService['send']>;
    cancel: Mock<HttpService['cancel']>;
    drop: Mock<HttpService['drop']>;
    saveBody: Mock<HttpService['saveBody']>;
  };
  let doc: RequestDoc;

  beforeEach(() => {
    TestBed.inject(TranslocoService);
    config = fakeConfig();
    config.projects.set([
      project('p1', 'Payments', {
        variables: [{ name: 'host', kind: 'plain', value: 'api.example.com', hasValue: true }],
      }),
    ]);
    const node = request('r1', 'Get user', 'p1', null, { url: 'https://${host}/users' });
    config.nodes.set([node]);
    http = {
      send: vi.fn<HttpService['send']>(),
      cancel: vi.fn<HttpService['cancel']>(() => Promise.resolve()),
      drop: vi.fn<HttpService['drop']>(() => Promise.resolve()),
      saveBody: vi.fn<HttpService['saveBody']>(() => Promise.resolve('body.json')),
    };
    doc = new RequestDoc({ config, http }, node);
  });

  afterEach(() => doc.dispose());

  it('keeps the URL text and the query rows in step, and tracks dirty state', () => {
    expect(doc.dirty()).toBe(false);
    doc.setUrlText('https://${host}/users?page=2');
    expect(doc.draft().url).toBe('https://${host}/users');
    expect(doc.draft().query).toEqual([{ name: 'page', value: '2', enabled: true }]);
    expect(doc.dirty()).toBe(true);
    doc.setQuery([{ name: 'page', value: '3', enabled: true }]);
    expect(doc.urlText()).toBe('https://${host}/users?page=3');
  });

  it('keeps what was typed in each body kind until Save', () => {
    doc.setBodyKind('json');
    doc.setBody({ kind: 'json', text: '{"a":1}' });
    doc.setBodyKind('raw');
    expect(doc.draft().body.kind).toBe('raw');
    doc.setBodyKind('json');
    expect(doc.draft().body).toEqual({ kind: 'json', text: '{"a":1}' });
  });

  it('stops an empty URL or missing variables before any call', async () => {
    doc.setUrlText('  ');
    await doc.send();
    expect(doc.urlError()).toBe('requests.bar.urlRequired');
    doc.setUrlText('https://${base}/x');
    await doc.send();
    expect(http.send).not.toHaveBeenCalled();
    expect(doc.phase()).toBe('error');
    expect(doc.error()?.code).toBe('missing_variables');
    expect(doc.urlError()).toBeNull();
  });

  it('sends the draft, releases the previous response and ignores Send while sending', async () => {
    http.send.mockResolvedValueOnce(result('a'));
    await doc.send();
    expect(http.send).toHaveBeenCalledWith(
      'r1',
      expect.objectContaining({ url: 'https://${host}/users' }),
      null,
      expect.any(String),
    );
    expect(doc.phase()).toBe('done');
    expect(doc.sentAt()).toBeInstanceOf(Date);

    const next = deferred<HttpResult>();
    http.send.mockReturnValueOnce(next.promise);
    const sending = doc.send();
    expect(http.drop).toHaveBeenCalledWith('a');
    expect(doc.phase()).toBe('sending');
    await doc.send();
    expect(http.send).toHaveBeenCalledTimes(2);
    next.resolve(result('b'));
    await sending;
    expect(doc.result()?.responseId).toBe('b');
  });

  it('cancels at once and drops a result that arrives afterwards', async () => {
    const pending = deferred<HttpResult>();
    http.send.mockReturnValueOnce(pending.promise);
    const sending = doc.send();
    const sendId = http.send.mock.calls[0][3];
    doc.cancel();
    expect(doc.phase()).toBe('cancelled');
    expect(http.cancel).toHaveBeenCalledWith(sendId);
    pending.resolve(result('late'));
    await sending;
    expect(doc.result()).toBeNull();
    expect(http.drop).toHaveBeenCalledWith('late');
  });

  it('shows a cancelled answer as cancelled and other failures as errors', async () => {
    http.send.mockRejectedValueOnce(new IpcError('cancelled', 'cancelled'));
    await doc.send();
    expect(doc.phase()).toBe('cancelled');
    http.send.mockRejectedValueOnce(new IpcError('network', 'refused'));
    await doc.send();
    expect(doc.phase()).toBe('error');
    expect(doc.error()?.code).toBe('network');
  });

  it('keeps when a failed send was attempted and names the failure', async () => {
    expect(doc.attemptedAt()).toBeNull();
    expect(doc.failure()).toBeNull();
    http.send.mockRejectedValueOnce(new IpcError('timeout', 'slow', { params: { seconds: 1 } }));
    await doc.send();
    expect(doc.attemptedAt()).toBeInstanceOf(Date);
    expect(doc.failure()?.title).toBeTruthy();
  });

  it('saves the draft and reports a refusal', async () => {
    expect(await doc.save()).toBe(true);
    expect(doc.savedOnce()).toBe(false);
    doc.setMethod('POST');
    const update = vi.spyOn(config, 'updateRequest');
    expect(await doc.save()).toBe(true);
    expect(doc.savedOnce()).toBe(true);
    expect(update).toHaveBeenCalledWith('r1', expect.objectContaining({ method: 'POST' }));
    expect(doc.dirty()).toBe(false);

    doc.setMethod('PUT');
    update.mockRejectedValueOnce(new IpcError('invalid_input', 'Too many rows.'));
    expect(await doc.save()).toBe(false);
    expect(doc.saveError()).toContain('Too many rows');
    expect(doc.dirty()).toBe(true);
  });

  it('releases the response when disposed', async () => {
    http.send.mockResolvedValueOnce(result('kept'));
    await doc.send();
    doc.dispose();
    expect(http.drop).toHaveBeenCalledWith('kept');
    await doc.send();
    expect(http.send).toHaveBeenCalledTimes(1);
  });
});
