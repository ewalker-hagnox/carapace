import { Component, signal } from '@angular/core';
import { TestBed } from '@angular/core/testing';
import { provideRouter, Router } from '@angular/router';
import { ConfigService } from '../../core/ipc/config';
import { environment, fakeConfig, host, project } from '../../core/ipc/config.fixture';
import type { ConnectionState, EndReason } from '../../core/ipc/ssh.models';
import { SshService } from '../../core/ipc/ssh';
import type { TerminalTab, TerminalTabState } from '../terminal/terminal-sessions';
import { TerminalSessions } from '../terminal/terminal-sessions';
import { Workspace } from '../workspace/workspace';
import { HostConnector } from './host-connector';
import { HostLauncher } from './host-launcher';

@Component({ template: '' })
class Blank {}

function fakeTab(n: number, connectionId = 'h1'): TerminalTab {
  return {
    key: n,
    n,
    connectionId,
    state: signal<TerminalTabState>('open'),
    reason: signal(null),
  };
}

describe('HostLauncher', () => {
  let launcher: HostLauncher;
  let workspace: Workspace;
  let router: Router;
  const states = signal<Record<string, ConnectionState>>({});
  const endReasons = signal<Record<string, EndReason>>({});
  const ssh = { states, endReasons, stateOf: (id: string) => states()[id] ?? 'idle' };
  const connector = {
    connect: vi.fn((target: { connectionId: string }) => {
      states.update((s) => ({ ...s, [target.connectionId]: 'connected' }));
      return Promise.resolve();
    }),
  };
  let numbers: number;
  const opened: TerminalTab[] = [];
  const sessions = {
    open: vi.fn((connectionId: string) => {
      const tab = fakeTab(++numbers, connectionId);
      opened.push(tab);
      return Promise.resolve(tab);
    }),
    reopen: vi.fn((tab: TerminalTab) => {
      (tab.state as ReturnType<typeof signal<TerminalTabState>>).set('open');
      return Promise.resolve();
    }),
    close: vi.fn(() => Promise.resolve()),
  };
  const api = host('h1', 'api');
  const db = host('h2', 'db');
  const web = host('h3', 'web', 'p1');
  const config = fakeConfig();

  beforeEach(async () => {
    vi.clearAllMocks();
    states.set({});
    endReasons.set({});
    numbers = 0;
    opened.length = 0;
    config.projects.set([
      project('p1', 'Shop', {
        environments: [
          environment('dev', 'Dev', 'development'),
          environment('prod', 'Prod', 'production'),
        ],
        activeEnvironmentId: 'prod',
      }),
    ]);
    config.nodes.set([api, db, web]);
    await import('../terminal/terminal-sessions');
    TestBed.configureTestingModule({
      providers: [
        provideRouter([{ path: '**', component: Blank }]),
        { provide: SshService, useValue: ssh },
        { provide: ConfigService, useValue: config },
        { provide: HostConnector, useValue: connector },
        { provide: TerminalSessions, useValue: sessions },
      ],
    });
    launcher = TestBed.inject(HostLauncher);
    workspace = TestBed.inject(Workspace);
    router = TestBed.inject(Router);
  });

  it('opens the host page', async () => {
    expect(await launcher.open(api)).toBe(true);
    expect(router.url).toBe('/hosts/h1');
    expect(await launcher.open(api)).toBe(true);
  });

  it('openTerminal connects and opens a new terminal tab when the host has none', async () => {
    await launcher.openTerminal(api);
    expect(connector.connect).toHaveBeenCalledWith(expect.objectContaining({ hostId: 'h1' }));
    expect(sessions.open).toHaveBeenCalledWith('h1');
    const [tab] = workspace.tabs();
    expect(tab).toMatchObject({ kind: 'terminal', key: 'terminal:h1:none:1', label: 'Terminal 1' });
    expect(router.url).toBe(`/tabs/${tab.id}`);
    expect(tab.status()).toEqual({ kind: 'connected', word: 'Connected' });
  });

  it('openTerminal focuses the most recently used running terminal without connecting', async () => {
    states.set({ h1: 'connected' });
    await launcher.newTerminal(api);
    await launcher.newTerminal(api);
    const [first] = workspace.tabs();
    await workspace.activate(first);
    await router.navigate(['/']);
    vi.clearAllMocks();
    await launcher.openTerminal(api);
    expect(sessions.open).not.toHaveBeenCalled();
    expect(connector.connect).not.toHaveBeenCalled();
    expect(router.url).toBe(`/tabs/${first.id}`);
  });

  it('openTerminal reopens the most recent ended terminal before opening a new one', async () => {
    states.set({ h1: 'connected' });
    await launcher.newTerminal(api);
    const [tab] = workspace.tabs();
    (opened[0].state as ReturnType<typeof signal<TerminalTabState>>).set('ended');
    states.set({});
    await launcher.openTerminal(api);
    expect(connector.connect).toHaveBeenCalled();
    expect(sessions.reopen).toHaveBeenCalledWith(opened[0]);
    expect(sessions.open).toHaveBeenCalledTimes(1);
    expect(workspace.tabs()).toHaveLength(1);
    expect(router.url).toBe(`/tabs/${tab.id}`);
  });

  it('stays on the host page when the connection does not succeed', async () => {
    connector.connect.mockImplementationOnce(() => Promise.resolve());
    await launcher.openTerminal(api);
    expect(sessions.open).not.toHaveBeenCalled();
    expect(workspace.tabs()).toEqual([]);
    expect(router.url).toBe('/hosts/h1');
  });

  it('newTerminal always opens one and inserts it after the tabs of the same host', async () => {
    states.set({ h1: 'connected', h2: 'connected' });
    await launcher.newTerminal(api);
    await launcher.newTerminal(db);
    await launcher.newTerminal(api);
    expect(workspace.tabs().map((t) => t.key)).toEqual([
      'terminal:h1:none:1',
      'terminal:h1:none:3',
      'terminal:h2:none:2',
    ]);
  });

  it('newTerminal goes through the host page unless a tab of the host is active', async () => {
    states.set({ h1: 'connected' });
    const navigate = vi.spyOn(router, 'navigate');
    await launcher.newTerminal(api);
    expect(navigate).toHaveBeenCalledWith(['/hosts', 'h1']);
    navigate.mockClear();
    await launcher.newTerminal(api);
    expect(navigate).not.toHaveBeenCalledWith(['/hosts', 'h1']);
  });

  it('openFiles focuses or opens the one Files tab without connecting', async () => {
    await launcher.openFiles(api);
    await launcher.openFiles(api);
    expect(connector.connect).not.toHaveBeenCalled();
    const tabs = workspace.tabs();
    expect(tabs).toHaveLength(1);
    expect(tabs[0]).toMatchObject({ kind: 'files', key: 'files:h1:none', label: 'Files' });
    expect(tabs[0].status().word).toBe('Disconnected');
    endReasons.set({ h1: 'lost' });
    expect(tabs[0].status().kind).toBe('lost');
    expect(router.url).toBe(`/tabs/${tabs[0].id}`);
  });

  it('connects in the active environment of the project by default', async () => {
    await launcher.openTerminal(web);
    expect(connector.connect).toHaveBeenCalledWith(
      expect.objectContaining({ hostId: 'h3', environmentId: 'prod', connectionId: 'h3:prod' }),
    );
    expect(sessions.open).toHaveBeenCalledWith('h3:prod');
    expect(workspace.tabs()[0]).toMatchObject({
      key: 'terminal:h3:prod:1',
      environmentId: 'prod',
    });
  });

  it('keeps one terminal and Files tab set per environment of a host', async () => {
    states.set({ 'h3:prod': 'connected', 'h3:dev': 'connected' });
    await launcher.openTerminal(web);
    await launcher.openTerminal(web, 'dev');
    await launcher.openFiles(web, 'dev');
    await launcher.openFiles(web);
    expect(workspace.tabs().map((t) => t.key)).toEqual([
      'terminal:h3:prod:1',
      'terminal:h3:dev:2',
      'files:h3:dev',
      'files:h3:prod',
    ]);
    vi.clearAllMocks();
    await launcher.openTerminal(web, 'dev');
    expect(sessions.open).not.toHaveBeenCalled();
    expect(workspace.active()?.key).toBe('terminal:h3:dev:2');
  });

  it('never uses an environment at Home', async () => {
    states.set({ h1: 'connected' });
    await launcher.newTerminal(api, 'prod');
    expect(sessions.open).toHaveBeenCalledWith('h1');
    expect(workspace.tabs()[0].environmentId).toBeNull();
  });

  it('closing a terminal tab closes its shell but not the connection', async () => {
    states.set({ h1: 'connected' });
    await launcher.newTerminal(api);
    await workspace.remove(workspace.tabs()[0]);
    expect(sessions.close).toHaveBeenCalledWith(opened[0]);
    expect(states()['h1']).toBe('connected');
    expect(router.url).toBe('/hosts/h1');
    expect(workspace.headingFocus()).toBe(true);
  });
});
