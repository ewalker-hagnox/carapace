import { Component, signal } from '@angular/core';
import { ComponentFixture, TestBed } from '@angular/core/testing';
import { provideTaiga, TuiRoot } from '@taiga-ui/core';
import { ConfigService } from '../../../core/ipc/config';
import { collection, fakeConfig, host, project, request } from '../../../core/ipc/config.fixture';
import { MoveLauncher } from '../../project-tree/move-launcher';
import { ProjectActions } from '../../project-tree/project-actions';
import { RequestLauncher } from '../../requests/request-launcher';
import { Workspace } from '../../workspace/workspace';
import { ProjectRequests } from './project-requests';

const projectId = signal('p1');

@Component({
  imports: [ProjectRequests, TuiRoot],
  template: '<tui-root><app-project-requests [projectId]="projectId()" /></tui-root>',
})
class Shell {
  protected readonly projectId = projectId;
}

describe('ProjectRequests', () => {
  let fixture: ComponentFixture<Shell>;
  let config: ReturnType<typeof fakeConfig>;
  const actions = { addRequest: vi.fn() };
  const launcher = { open: vi.fn() };
  const byId = <T extends HTMLElement = HTMLElement>(id: string): T | null =>
    document.body.querySelector<T>(`[data-testid="${id}"]`);
  const settle = async () => {
    await fixture.whenStable();
    await new Promise((r) => setTimeout(r));
    await fixture.whenStable();
  };
  const search = async (text: string) => {
    const input = byId<HTMLInputElement>('requests-search')!;
    input.value = text;
    input.dispatchEvent(new Event('input'));
    await settle();
  };
  const cards = () =>
    [...document.body.querySelectorAll('article[data-testid^="card-request-"]')].map((c) =>
      c.getAttribute('data-testid')!.slice('card-request-'.length),
    );

  beforeEach(async () => {
    vi.clearAllMocks();
    projectId.set('p1');
    config = fakeConfig();
    config.projects.set([project('p1', 'Payments'), project('p2', 'Hosts only')]);
    config.nodes.set([
      collection('c1', 'Users', 'p1'),
      request('r1', 'Health', 'p1', null, { url: 'https://example.com/health' }),
      request('r2', 'Get user', 'p1', 'c1'),
      request('r3', 'Create user', 'p1', 'c1', { method: 'POST' }),
      host('h1', 'api', 'p2'),
    ]);
    await TestBed.configureTestingModule({
      imports: [Shell],
      providers: [
        provideTaiga(),
        { provide: ConfigService, useValue: config },
        { provide: ProjectActions, useValue: actions },
        { provide: RequestLauncher, useValue: launcher },
        { provide: Workspace, useValue: { byKey: () => null } },
        { provide: MoveLauncher, useValue: { openDialog: vi.fn() } },
      ],
    }).compileComponents();
    fixture = TestBed.createComponent(Shell);
    await settle();
  });

  it('groups the cards by collection, without the Connected switch', () => {
    expect(byId('request-group-Payments')).not.toBeNull();
    expect(byId('request-group-Payments/Users')).not.toBeNull();
    expect(cards()).toEqual(['Health', 'Create user', 'Get user']);
    expect(byId('hosts-filter-connected')).toBeNull();
    expect(byId('requests-count')?.textContent).toBe('3 of 3 requests');
    expect(byId<HTMLInputElement>('requests-search')?.placeholder).toBe('Search requests');
  });

  it('searches, counts and opens the first match on Enter', async () => {
    await search('post');
    expect(cards()).toEqual(['Create user']);
    expect(byId('requests-count')?.textContent).toBe('1 of 3 requests');
    byId('requests-search')!.dispatchEvent(new KeyboardEvent('keydown', { key: 'Enter' }));
    expect(launcher.open).toHaveBeenCalledWith('r3');
  });

  it('shows the no-match state and clears the search', async () => {
    await search('zzz');
    expect(byId('requests-no-match')?.textContent).toContain('No request matches “zzz”');
    byId('requests-clear-search')!.click();
    await settle();
    expect(cards().length).toBe(3);
    expect(document.activeElement).toBe(byId('requests-search'));
  });

  it('offers New request when the project has none', async () => {
    projectId.set('p2');
    await settle();
    expect(byId('project-no-requests')?.textContent).toContain('No requests yet');
    byId('project-home-new-request')!.click();
    expect(actions.addRequest).toHaveBeenCalledWith({ projectId: 'p2', parentId: null });
  });
});
