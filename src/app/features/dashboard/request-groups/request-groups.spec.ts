import { Component, signal } from '@angular/core';
import { ComponentFixture, TestBed } from '@angular/core/testing';
import { TranslocoService } from '@jsverse/transloco';
import { provideTaiga, TuiRoot } from '@taiga-ui/core';
import { ConfigService } from '../../../core/ipc/config';
import { collection, fakeConfig, project, request } from '../../../core/ipc/config.fixture';
import { MoveLauncher } from '../../project-tree/move-launcher';
import { scopeTree } from '../../project-tree/node-tree';
import { ProjectActions } from '../../project-tree/project-actions';
import { RequestLauncher } from '../../requests/request-launcher';
import { Workspace } from '../../workspace/workspace';
import { type RequestGroup, requestGroups } from '../board';
import { RequestGroups } from './request-groups';

const NODES = [
  collection('c1', 'Users', 'p1'),
  request('r1', 'Health', 'p1'),
  request('r2', 'Get user', 'p1', 'c1'),
  request('r3', 'Create user', 'p1', 'c1', { method: 'POST' }),
];
const groups = signal<RequestGroup[]>([]);
let removed = 0;

@Component({
  imports: [RequestGroups, TuiRoot],
  template:
    '<tui-root><app-request-groups [groups]="groups()" [nested]="true" (lastRemoved)="onLast()" /></tui-root>',
})
class Shell {
  protected readonly groups = groups;
  protected onLast(): void {
    removed++;
  }
}

describe('RequestGroups', () => {
  let fixture: ComponentFixture<Shell>;
  const actions = { deleteRequest: vi.fn(() => Promise.resolve(true)) };
  const byId = (id: string): HTMLElement | null =>
    document.body.querySelector<HTMLElement>(`[data-testid="${id}"]`);
  const settle = async () => {
    await fixture.whenStable();
    await new Promise((r) => setTimeout(r));
    await fixture.whenStable();
  };

  beforeEach(async () => {
    removed = 0;
    const config = fakeConfig();
    config.projects.set([project('p1', 'Payments')]);
    config.nodes.set(NODES);
    await TestBed.configureTestingModule({
      imports: [Shell],
      providers: [
        provideTaiga(),
        { provide: ConfigService, useValue: config },
        { provide: Workspace, useValue: { byKey: () => null } },
        { provide: RequestLauncher, useValue: { open: vi.fn() } },
        { provide: ProjectActions, useValue: actions },
        { provide: MoveLauncher, useValue: { openDialog: vi.fn() } },
      ],
    }).compileComponents();
    TestBed.inject(TranslocoService);
    groups.set(requestGroups(scopeTree(NODES, 'p1'), 'Payments', false));
    fixture = TestBed.createComponent(Shell);
    await settle();
  });

  it('renders one section per container with level 3 headings when nested', () => {
    const top = byId('request-group-Payments')!;
    expect(top.querySelector('h2')?.textContent?.trim()).toBe('Payments (top level)');
    expect(top.querySelector('h2')?.getAttribute('aria-level')).toBe('3');
    expect(byId('request-group-Payments/Users')?.querySelectorAll('app-request-card').length).toBe(
      2,
    );
  });

  it('focuses the card that takes the place of a deleted one', async () => {
    groups.update((list) => list.map((g) => ({ ...g })));
    byId('card-request-menu-Get user')!.click();
    await settle();
    byId('menu-delete')!.click();
    groups.set(
      requestGroups(
        scopeTree(
          NODES.filter((n) => n.id !== 'r2'),
          'p1',
        ),
        'Payments',
        false,
      ),
    );
    await settle();
    expect(document.activeElement).toBe(byId('card-request-open-Create user'));
    expect(removed).toBe(0);
  });
});
