import { signal } from '@angular/core';
import { TestBed } from '@angular/core/testing';
import { TuiNotificationService } from '@taiga-ui/core';
import { PolymorpheusComponent } from '@taiga-ui/polymorpheus';
import { of } from 'rxjs';
import { ConfigService } from '../../core/ipc/config';
import { environment } from '../../core/ipc/config.fixture';
import type { AuthMethod, Host, Project, ResolvedHost } from '../../core/ipc/config.models';
import { type ConnectionTarget, connectionTarget } from '../../core/ipc/connection';
import { IpcError } from '../../core/ipc/ipc-error';
import { type ConnectHandlers, SshService } from '../../core/ipc/ssh';
import type { Credential, HostKeyChanged } from '../../core/ipc/ssh.models';
import { CredentialPrompter } from '../credential-dialog/credential-prompter';
import { HostKeyPrompter } from '../host-key-dialog/host-key-prompter';
import { EnvironmentActions } from '../environments/environment-actions';
import { HostConnector } from './host-connector';
import type { MissingVariablesData } from './missing-variables/missing-variables';

interface MissingToast {
  readonly label: string;
  readonly data: MissingVariablesData;
}

describe('HostConnector', () => {
  const ssh = {
    connect:
      vi.fn<
        (
          target: ConnectionTarget,
          handlers: ConnectHandlers,
          credential?: Credential,
        ) => Promise<unknown>
      >(),
    disconnect: vi.fn(() => Promise.resolve()),
    replaceHostKey: vi.fn(() => Promise.resolve()),
  };
  const prompter = { ask: vi.fn(), confirmReplace: vi.fn() };
  const alerts = { open: vi.fn(() => of(undefined)) };
  const credentials = { ask: vi.fn<CredentialPrompter['ask']>() };
  const projects = signal<Project[]>([]);
  const hosts = signal<Host[]>([]);
  const resolved: ResolvedHost = {
    hostname: '127.0.0.1',
    port: 2223,
    username: 'carapace',
    keyPath: '/home/me/.ssh/id_enc',
    missing: [],
    errors: [],
  };
  const resolveHost = vi.fn(() => Promise.resolve(resolved));
  const environments = { openVariables: vi.fn(() => Promise.resolve(true)) };
  const withHost = (auth: AuthMethod): void => {
    projects.set([
      { id: 'p1', name: 'P', variables: [], environments: [], activeEnvironmentId: null },
    ]);
    hosts.set([
      {
        kind: 'host',
        id: 'h1',
        projectId: 'p1',
        parentId: null,
        name: 'web',
        hostname: '${host}',
        port: '${port}',
        username: '${user}',
        auth,
      },
    ]);
  };
  const fail = (code: 'secret_required' | 'invalid_passphrase' | 'auth_failed'): IpcError =>
    new IpcError(code, 'safe message');
  const target = connectionTarget('p1', 'h1');
  let connector: HostConnector;

  const changed: HostKeyChanged = {
    kind: 'hostKeyChanged',
    hostname: 'h',
    port: 22,
    algorithm: 'ssh-ed25519',
    fingerprint: 'SHA256:new',
    knownFingerprints: ['SHA256:old'],
  };

  beforeEach(() => {
    vi.clearAllMocks();
    withHost({ kind: 'password', password: null });
    ssh.connect.mockResolvedValue({ connectionId: 'h1', state: 'connected' });
    resolveHost.mockResolvedValue(resolved);
    TestBed.configureTestingModule({
      providers: [
        { provide: SshService, useValue: ssh },
        { provide: HostKeyPrompter, useValue: prompter },
        { provide: TuiNotificationService, useValue: alerts },
        { provide: CredentialPrompter, useValue: credentials },
        { provide: EnvironmentActions, useValue: environments },
        {
          provide: ConfigService,
          useValue: {
            projects,
            resolveHost,
            findProject: (id: string) => projects().find((p) => p.id === id) ?? null,
            findHost: (id: string) => {
              const host = hosts().find((h) => h.id === id);
              return host ? { project: projects()[0], host } : null;
            },
          },
        },
      ],
    });
    connector = TestBed.inject(HostConnector);
  });

  it('connects the target with the host key prompter as decider', async () => {
    prompter.ask.mockResolvedValue(true);
    await connector.connect(target);
    const handlers = ssh.connect.mock.calls[0][1];
    expect(ssh.connect.mock.calls[0][0]).toBe(target);
    await expect(handlers.decide({} as never)).resolves.toBe(true);
    expect(prompter.ask).toHaveBeenCalledOnce();
  });

  it('notifies the backend message as-is, including missing variables', async () => {
    ssh.connect.mockRejectedValue(new IpcError('missing_variables', 'Missing variables: host'));
    await connector.connect(target);
    expect(alerts.open).toHaveBeenCalledWith(expect.stringContaining('Missing variables: host. '), {
      label: 'Missing variables',
      appearance: 'negative',
    });
    expect(credentials.ask).not.toHaveBeenCalled();
  });

  it('names only the missing variables under the "Missing variables" title', async () => {
    ssh.connect.mockRejectedValue(
      new IpcError('missing_variables', 'missing variables: host, port', {
        key: 'errors.config.missingVariables',
        params: { names: 'host, port' },
      }),
    );
    await connector.connect(target);
    await vi.waitFor(() => expect(alerts.open).toHaveBeenCalled());
    const [, options] = alerts.open.mock.calls[0] as unknown as [unknown, MissingToast];
    // The link is the next step: the toast must not close before it can be reached.
    expect(options).toMatchObject({
      label: 'Missing variables',
      appearance: 'negative',
      autoClose: 0,
      closable: true,
    });
    expect(options.data.text).toBe('host, port: define them in the global or project variables.');
    expect(options.data.link).toBe('Open project variables');
    options.data.open();
    expect(environments.openVariables).toHaveBeenCalledWith('p1', 'project', ['host', 'port']);
  });

  it('names the environment the variables are missing in, and links to its layer', async () => {
    projects.update(([p]) => [
      { ...p, environments: [environment('e2', 'Prod', 'production')], activeEnvironmentId: 'e2' },
    ]);
    ssh.connect.mockRejectedValue(
      new IpcError('missing_variables', 'missing variables: db_host', {
        key: 'errors.config.missingVariables',
        params: { names: 'db_host' },
      }),
    );
    await connector.connect(connectionTarget('p1', 'h1', 'e2'));
    await vi.waitFor(() => expect(alerts.open).toHaveBeenCalled());
    const [content, options] = alerts.open.mock.calls[0] as unknown as [unknown, MissingToast];
    expect(content).toBeInstanceOf(PolymorpheusComponent);
    expect(options).toMatchObject({
      label: 'Missing variables in Prod',
      autoClose: 0,
      closable: true,
    });
    expect(options.data.text).toBe(
      'db_host is not defined in Prod, the project or global variables.',
    );
    expect(options.data.link).toBe('Open Prod variables');
    options.data.open();
    expect(environments.openVariables).toHaveBeenCalledWith('p1', 'env:e2', ['db_host']);
  });

  it('keeps the plain missing-variables toast of a Home host open until closed', async () => {
    ssh.connect.mockRejectedValue(
      new IpcError('missing_variables', 'missing variables: host', {
        key: 'errors.config.missingVariables',
        params: { names: 'host' },
      }),
    );
    await connector.connect(connectionTarget(null, 'home-host'));
    await vi.waitFor(() => expect(alerts.open).toHaveBeenCalled());
    expect(alerts.open).toHaveBeenCalledWith(expect.stringContaining('host'), {
      label: 'Missing variables',
      appearance: 'negative',
      autoClose: 0,
      closable: true,
    });
  });

  it('does not notify host_key_changed, the dialog covers it', async () => {
    ssh.connect.mockRejectedValue(new IpcError('host_key_changed', 'changed'));
    await connector.connect(target);
    expect(alerts.open).not.toHaveBeenCalled();
  });

  it('replaces the stored key of the connection only when confirmed, and never reconnects', async () => {
    prompter.confirmReplace.mockResolvedValue(true);
    await connector.connect(target);
    ssh.connect.mock.calls[0][1].changed(changed);
    await vi.waitFor(() => expect(ssh.replaceHostKey).toHaveBeenCalledWith('h1', 'SHA256:new'));
    expect(ssh.connect).toHaveBeenCalledOnce();
  });

  it('keeps the stored key when the replacement is declined', async () => {
    prompter.confirmReplace.mockResolvedValue(false);
    await connector.connect(target);
    ssh.connect.mock.calls[0][1].changed(changed);
    await vi.waitFor(() => expect(prompter.confirmReplace).toHaveBeenCalled());
    expect(ssh.replaceHostKey).not.toHaveBeenCalled();
  });

  it('disconnects a connection', async () => {
    await connector.disconnect('h1');
    expect(ssh.disconnect).toHaveBeenCalledWith('h1');
  });

  describe('credential prompt', () => {
    it('prompts with the resolved target on secret_required and retries', async () => {
      ssh.connect.mockRejectedValueOnce(fail('secret_required'));
      credentials.ask.mockResolvedValueOnce({ secret: 'pw', remember: false });
      await connector.connect(target);
      expect(resolveHost).toHaveBeenCalledWith('h1', null);
      expect(credentials.ask).toHaveBeenCalledWith('Password', {
        kind: 'password',
        subject: 'carapace@127.0.0.1:2223',
        error: null,
      });
      expect(ssh.connect).toHaveBeenCalledTimes(2);
      expect(ssh.connect.mock.calls[0][2]).toBeUndefined();
      expect(ssh.connect.mock.calls[1][2]).toEqual({ secret: 'pw', remember: false });
      expect(alerts.open).not.toHaveBeenCalled();
    });

    it('falls back to the templates when resolving fails', async () => {
      resolveHost.mockRejectedValueOnce(new IpcError('not_found', 'x'));
      ssh.connect.mockRejectedValueOnce(fail('secret_required'));
      credentials.ask.mockResolvedValueOnce(null);
      await connector.connect(target);
      expect(credentials.ask.mock.calls[0][1].subject).toBe('${user}@${host}:${port}');
    });

    it('stops when the prompt is cancelled', async () => {
      ssh.connect.mockRejectedValue(fail('secret_required'));
      credentials.ask.mockResolvedValue(null);
      await connector.connect(target);
      expect(ssh.connect).toHaveBeenCalledOnce();
      expect(alerts.open).not.toHaveBeenCalled();
    });

    it('re-prompts with an error line on auth_failed for a password host', async () => {
      ssh.connect.mockRejectedValueOnce(fail('auth_failed'));
      ssh.connect.mockRejectedValueOnce(fail('auth_failed'));
      credentials.ask.mockResolvedValueOnce({ secret: 'bad', remember: true });
      credentials.ask.mockResolvedValueOnce(null);
      await connector.connect(target);
      expect(credentials.ask).toHaveBeenCalledTimes(2);
      expect(credentials.ask.mock.calls[0][1].error).toBeTruthy();
      expect(ssh.connect).toHaveBeenCalledTimes(2);
    });

    it('asks for the passphrase of the resolved key path', async () => {
      withHost({ kind: 'key', keyPath: '~/.ssh/${key}', passphrase: null });
      ssh.connect.mockRejectedValueOnce(fail('secret_required'));
      ssh.connect.mockRejectedValueOnce(fail('invalid_passphrase'));
      credentials.ask.mockResolvedValueOnce({ secret: 'wrong', remember: false });
      credentials.ask.mockResolvedValueOnce({ secret: 'right', remember: true });
      await connector.connect(target);
      expect(credentials.ask.mock.calls[0]).toEqual([
        'Key passphrase',
        { kind: 'passphrase', subject: '/home/me/.ssh/id_enc', error: null },
      ]);
      expect(credentials.ask.mock.calls[1][1].error).toBeTruthy();
      expect(ssh.connect.mock.calls[2][2]).toEqual({ secret: 'right', remember: true });
    });

    it('notifies auth_failed on a key host without prompting', async () => {
      withHost({ kind: 'key', keyPath: '~/.ssh/id', passphrase: null });
      ssh.connect.mockRejectedValue(fail('auth_failed'));
      await connector.connect(target);
      expect(credentials.ask).not.toHaveBeenCalled();
      expect(alerts.open).toHaveBeenCalledWith(expect.stringContaining('Safe message. '), {
        label: 'Connection failed',
        appearance: 'negative',
      });
    });

    it('notifies instead of prompting for an agent host or an unknown host', async () => {
      withHost({ kind: 'agent' });
      ssh.connect.mockRejectedValue(fail('secret_required'));
      await connector.connect(target);
      await connector.connect(connectionTarget('p1', 'missing'));
      expect(credentials.ask).not.toHaveBeenCalled();
      expect(alerts.open).toHaveBeenCalledTimes(2);
    });
  });
});
