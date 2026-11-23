import { TranslocoService } from '@jsverse/transloco';
import { signal } from '@angular/core';
import { type ComponentFixture, TestBed } from '@angular/core/testing';
import { provideRouter } from '@angular/router';
import { provideTaiga } from '@taiga-ui/core';
import { ConfigService } from '../../../core/ipc/config';
import { environment, fakeConfig, host, project } from '../../../core/ipc/config.fixture';
import { SshService } from '../../../core/ipc/ssh';
import { fakeSsh } from '../../../core/ipc/ssh.fixture';
import type { ConnectionState } from '../../../core/ipc/ssh.models';
import { HostConnector } from '../../host-connection/host-connector';
import { HostLauncher } from '../../host-connection/host-launcher';
import { Workspace } from '../../workspace/workspace';
import { HostTabs } from './host-tabs';

describe('HostTabs', () => {
  let fixture: ComponentFixture<HostTabs>;
  const launcher = { newTerminal: vi.fn(), openFiles: vi.fn() };
  const vps = host('h1', 'vps');
  const byId = (id: string): HTMLElement | null =>
    (fixture.nativeElement as HTMLElement).querySelector(`[data-testid="${id}"]`);

  beforeEach(() => {
    vi.clearAllMocks();
    TestBed.configureTestingModule({
      imports: [HostTabs],
      providers: [
        provideTaiga(),
        // The tab links also navigate through their routerLink; an unmatched URL would reject
        // after the test has torn the injector down.
        provideRouter([{ path: 'tabs/:tabId', children: [] }]),
        { provide: HostLauncher, useValue: launcher },
      ],
    });
  });

  async function setup(connected: boolean): Promise<void> {
    fixture = TestBed.createComponent(HostTabs);
    fixture.componentRef.setInput('host', vps);
    fixture.componentRef.setInput('connected', connected);
    await fixture.whenStable();
  }

  it('offers New terminal and Files when the host has no tab', async () => {
    await setup(false);
    expect(byId('host-tabs-empty')?.textContent).toContain(
      'Open a terminal or the files of this host. It connects first if needed.',
    );
    expect(byId('host-new-terminal')?.getAttribute('data-appearance')).toBe('secondary');
    byId('host-new-terminal')!.click();
    byId('host-open-files')!.click();
    expect(launcher.newTerminal).toHaveBeenCalledWith(vps);
    expect(launcher.openFiles).toHaveBeenCalledWith(vps);
  });

  it('lists the tabs in strip order with their state and activates one on click', async () => {
    const workspace = TestBed.inject(Workspace);
    const activate = vi.spyOn(workspace, 'activate').mockResolvedValue(true);
    workspace.add({
      key: 'terminal:h1:2',
      kind: 'terminal',
      hostId: 'h1',
      label: 'Terminal 2',
      status: signal({ kind: 'ended' as const, word: 'Session ended' }),
    });
    const edit = workspace.add({
      key: 'edit:h1:/a',
      kind: 'edit',
      hostId: 'h1',
      label: 'nginx.conf',
      path: '/a',
      status: signal({ kind: 'lost' as const, word: 'Connection lost' }),
      modified: signal(true),
      readOnly: signal(true),
    });
    await setup(true);
    expect(byId('host-tabs-empty')).toBeNull();
    expect(byId('host-new-terminal')?.getAttribute('data-appearance')).toBe('primary');
    expect(byId('host-tab-vps-terminal-2')?.textContent).toContain('Terminal 2');
    const link = byId('host-tab-vps-edit-nginx.conf')!;
    expect(link.getAttribute('aria-label')).toBe(
      'nginx.conf — Connection lost, modified, read-only',
    );
    expect(link.textContent).toContain('Modified');
    link.click();
    expect(activate).toHaveBeenCalledWith(edit);
    await fixture.whenStable();
  });

  it('groups the tabs by connection, the active environment first, with a Disconnect for others', async () => {
    const web = host('h2', 'web', 'p1');
    const config = fakeConfig();
    config.projects.set([
      project('p1', 'Shop', {
        environments: [
          environment('dev', 'Dev', 'development'),
          environment('prod', 'Prod', 'production'),
        ],
        activeEnvironmentId: 'prod',
      }),
    ]);
    config.nodes.set([web]);
    const states = signal<Record<string, ConnectionState>>({
      'h2:dev': 'connected',
      'h2:prod': 'connected',
    });
    const connector = { disconnect: vi.fn() };
    TestBed.overrideProvider(ConfigService, { useValue: config });
    TestBed.overrideProvider(SshService, { useValue: fakeSsh(states) });
    TestBed.overrideProvider(HostConnector, { useValue: connector });
    const workspace = TestBed.inject(Workspace);
    const tab = (environmentId: string, n: number) =>
      workspace.add({
        key: `terminal:h2:${environmentId}:${n}`,
        kind: 'terminal',
        hostId: 'h2',
        environmentId,
        label: `Terminal ${n}`,
        status: signal({ kind: 'connected' as const, word: 'Connected' }),
      });
    tab('dev', 1);
    tab('prod', 2);
    fixture = TestBed.createComponent(HostTabs);
    fixture.componentRef.setInput('host', web);
    fixture.componentRef.setInput('connected', true);
    await fixture.whenStable();
    const ids = [
      ...(fixture.nativeElement as HTMLElement).querySelectorAll(
        '[data-testid^="host-tab-"], [data-testid^="host-tabs-disconnect"]',
      ),
    ].map((e) => e.getAttribute('data-testid'));
    expect(ids).toEqual([
      'host-tab-web@Prod-terminal-2',
      'host-tab-web@Dev-terminal-1',
      'host-tabs-disconnect-Dev',
    ]);
    expect(
      byId('host-tab-web@Dev-terminal-1')?.querySelector('[data-testid="env-marker"]')?.textContent,
    ).toContain('Dev');
    byId('host-tabs-disconnect-Dev')!.click();
    expect(connector.disconnect).toHaveBeenCalledWith('h2:dev');
  });

  it('keeps the ended tabs of a deleted environment, without marker or Disconnect', async () => {
    const web = host('h2', 'web', 'p1');
    const config = fakeConfig();
    config.projects.set([
      project('p1', 'Shop', {
        environments: [environment('prod', 'Prod', 'production')],
        activeEnvironmentId: 'prod',
      }),
    ]);
    config.nodes.set([web]);
    // The backend's close event has not arrived yet: the state still says connected.
    const states = signal<Record<string, ConnectionState>>({ 'h2:dev': 'connected' });
    TestBed.overrideProvider(ConfigService, { useValue: config });
    TestBed.overrideProvider(SshService, { useValue: fakeSsh(states) });
    TestBed.overrideProvider(HostConnector, { useValue: { disconnect: vi.fn() } });
    TestBed.inject(Workspace).add({
      key: 'terminal:h2:dev:1',
      kind: 'terminal',
      hostId: 'h2',
      environmentId: 'dev',
      label: 'Terminal 1',
      status: signal({ kind: 'ended' as const, word: 'Disconnected' }),
    });
    fixture = TestBed.createComponent(HostTabs);
    fixture.componentRef.setInput('host', web);
    fixture.componentRef.setInput('connected', false);
    await fixture.whenStable();
    const row = byId('host-tab-web-terminal-1')!;
    expect(row.querySelector('[data-testid="env-marker"]')).toBeNull();
    expect(row.querySelector('._ended')?.textContent).toContain('Terminal 1');
    expect(
      (fixture.nativeElement as HTMLElement).querySelector('[data-testid^="host-tabs-disconnect"]'),
    ).toBeNull();
  });

  it('renders in French', async () => {
    TestBed.inject(TranslocoService).setActiveLang('fr');
    await setup(false);
    expect(byId('host-tabs-empty')?.textContent).toContain('Aucun onglet ouvert');
    expect(byId('host-new-terminal')?.textContent).toContain('Nouveau terminal');
  });
});
