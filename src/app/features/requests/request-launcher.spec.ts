import { TestBed } from '@angular/core/testing';
import { provideRouter } from '@angular/router';
import { TranslocoService } from '@jsverse/transloco';
import { ConfigService } from '../../core/ipc/config';
import { fakeConfig, project, request } from '../../core/ipc/config.fixture';
import { HttpService } from '../../core/ipc/http';
import { Workspace } from '../workspace/workspace';
import { RequestLauncher } from './request-launcher';

describe('RequestLauncher', () => {
  let launcher: RequestLauncher;
  let workspace: Workspace;
  const http = {
    send: vi.fn(),
    cancel: vi.fn(),
    drop: vi.fn(() => Promise.resolve()),
    saveBody: vi.fn(),
  };

  beforeEach(() => {
    vi.clearAllMocks();
    const config = fakeConfig();
    config.projects.set([project('p1', 'Payments')]);
    config.nodes.set([request('r1', 'Get user', 'p1'), request('r2', 'Health', null)]);
    TestBed.configureTestingModule({
      providers: [
        provideRouter([{ path: '**', children: [] }]),
        { provide: ConfigService, useValue: config },
        { provide: HttpService, useValue: http },
      ],
    });
    TestBed.inject(TranslocoService);
    launcher = TestBed.inject(RequestLauncher);
    workspace = TestBed.inject(Workspace);
  });

  it('opens one tab per request and focuses it again on the next open', async () => {
    expect(await launcher.open('r1')).toBe(true);
    const tab = workspace.byKey('request:r1')!;
    expect(tab.kind).toBe('request');
    expect(tab.hostId).toBe('r1');
    expect(tab.request?.name()).toBe('Get user');
    expect(workspace.active()).toBe(tab);
    await launcher.open('r1');
    expect(workspace.tabs().length).toBe(1);
  });

  it('leaves to the project Requests tab, or Home for a Home request', async () => {
    await launcher.open('r1');
    await launcher.open('r2');
    expect(workspace.byKey('request:r1')!.exitRoute()).toEqual(['/projects', 'p1', 'requests']);
    expect(workspace.byKey('request:r2')!.exitRoute()).toEqual(['/']);
  });

  it('gives the tab its own menu entries', async () => {
    await launcher.open('r1');
    expect(
      workspace
        .byKey('request:r1')!
        .menu?.()
        .map((e) => e.id),
    ).toEqual([
      'tab-menu-rename',
      'tab-menu-duplicate',
      'tab-menu-move',
      'tab-menu-reveal',
      'tab-menu-delete',
    ]);
  });

  it('refuses an unknown request', async () => {
    expect(await launcher.open('nope')).toBe(false);
    expect(workspace.tabs()).toEqual([]);
  });
});
