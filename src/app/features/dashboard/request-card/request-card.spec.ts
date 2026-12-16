import { Component, signal } from '@angular/core';
import { ComponentFixture, TestBed } from '@angular/core/testing';
import { provideTaiga, TuiRoot } from '@taiga-ui/core';
import { ConfigService } from '../../../core/ipc/config';
import { environment, fakeConfig, project, request } from '../../../core/ipc/config.fixture';
import type { RequestNode } from '../../../core/ipc/config.models';
import type { HttpResult } from '../../../core/ipc/http';
import { IpcError } from '../../../core/ipc/ipc-error';
import { MoveLauncher } from '../../project-tree/move-launcher';
import { ProjectActions } from '../../project-tree/project-actions';
import { RequestLauncher } from '../../requests/request-launcher';
import { responseError } from '../../requests/response-error';
import { Workspace } from '../../workspace/workspace';
import { RequestCard } from './request-card';

const card = signal<RequestNode>(
  request('r1', 'Get user', 'p1', null, { url: 'https://${api_host}/users' }),
);
const deleted: RequestNode[] = [];

@Component({
  imports: [RequestCard, TuiRoot],
  template:
    '<tui-root><app-request-card [request]="request()" (deleted)="onDeleted($event)" /></tui-root>',
})
class Shell {
  protected readonly request = card;
  protected onDeleted(request: RequestNode): void {
    deleted.push(request);
  }
}

describe('RequestCard', () => {
  let fixture: ComponentFixture<Shell>;
  let config: ReturnType<typeof fakeConfig>;
  const result = signal<Partial<HttpResult> | null>(null);
  const sentAt = signal<Date | null>(null);
  const phase = signal<string>('idle');
  const failure = signal<unknown>(null);
  const attemptedAt = signal<Date | null>(null);
  const doc = { result, sentAt, phase, failure, attemptedAt };
  const tabs = signal<Record<string, unknown>>({});
  const workspace = { byKey: (key: string) => tabs()[key] ?? null };
  const launcher = { open: vi.fn() };
  const actions = {
    duplicateRequest: vi.fn(),
    renameRequest: vi.fn(),
    deleteRequest: vi.fn(() => Promise.resolve(true)),
  };
  const moves = { openDialog: vi.fn() };
  const byId = (id: string): HTMLElement | null =>
    document.body.querySelector<HTMLElement>(`[data-testid="${id}"]`);
  const settle = async () => {
    await fixture.whenStable();
    await new Promise((r) => setTimeout(r));
    await fixture.whenStable();
  };

  beforeEach(async () => {
    vi.clearAllMocks();
    deleted.length = 0;
    result.set(null);
    sentAt.set(null);
    phase.set('idle');
    failure.set(null);
    attemptedAt.set(null);
    tabs.set({});
    card.set(request('r1', 'Get user', 'p1', null, { url: 'https://${api_host}/users' }));
    config = fakeConfig();
    config.projects.set([
      project('p1', 'Payments', {
        variables: [{ name: 'api_host', kind: 'plain', value: 'api.example.com', hasValue: true }],
      }),
    ]);
    await TestBed.configureTestingModule({
      imports: [Shell],
      providers: [
        provideTaiga(),
        { provide: ConfigService, useValue: config },
        { provide: Workspace, useValue: workspace },
        { provide: RequestLauncher, useValue: launcher },
        { provide: ProjectActions, useValue: actions },
        { provide: MoveLauncher, useValue: moves },
      ],
    }).compileComponents();
    fixture = TestBed.createComponent(Shell);
    await settle();
  });

  it('shows the method, the name, the resolved URL and Not sent yet', () => {
    expect(byId('card-request-Get user')?.querySelector('[data-method]')?.textContent).toBe('GET');
    expect(byId('card-request-url-Get user')?.textContent).toBe('https://api.example.com/users');
    expect(byId('card-request-url-Get user')?.classList).toContain('mono');
    expect(byId('card-request-status-Get user')?.textContent?.trim()).toBe('Not sent yet');
    expect(byId('card-request-Get user')?.getAttribute('aria-labelledby')).toBe(
      byId('card-request-open-Get user')!.id,
    );
  });

  it('opens the tab from the name', () => {
    byId('card-request-open-Get user')!.click();
    expect(launcher.open).toHaveBeenCalledWith('r1');
  });

  it('names the variables missing in the active environment', async () => {
    config.projects.set([
      project('p1', 'Payments', {
        environments: [environment('prod', 'Prod', 'production')],
        activeEnvironmentId: 'prod',
      }),
    ]);
    await settle();
    const url = byId('card-request-url-Get user')!;
    expect(url.textContent).toBe('Missing in Prod: api_host');
    expect(url.classList).toContain('_missing');
  });

  it('shows the last response of the open tab', async () => {
    tabs.set({ 'request:r1': { request: doc } });
    result.set({ status: 404, reason: 'Not Found', durationMs: 124 });
    sentAt.set(new Date(2026, 10, 27, 14, 2));
    phase.set('done');
    await settle();
    const meta = byId('card-request-status-Get user')!;
    const badge = meta.querySelector('[tuiBadge]');
    expect(badge?.textContent?.trim()).toBe('404 Not Found');
    expect(badge?.getAttribute('data-appearance')).toBe('warning');
    expect(badge?.hasAttribute('tuiStatus')).toBe(true);
    expect(meta.textContent).toContain('124 ms');
  });

  it('says how a send without a response ended instead of Not sent yet', async () => {
    tabs.set({ 'request:r1': { request: doc } });
    failure.set(responseError(new IpcError('timeout', 'slow', { params: { seconds: 1 } })));
    attemptedAt.set(new Date(2026, 10, 27, 14, 2));
    phase.set('error');
    await settle();
    const meta = byId('card-request-status-Get user')!;
    expect(meta.textContent).toContain('Failed: No response within 1 s');
    expect(meta.textContent).not.toContain('Not sent yet');
    expect(meta.querySelector('[tuiBadge]')).toBeNull();

    phase.set('cancelled');
    await settle();
    expect(meta.textContent).toContain('Request cancelled.');
  });

  it('says when the saved request has no URL yet', async () => {
    card.set(request('r1', 'Get user', 'p1', null, { url: '' }));
    await settle();
    const url = byId('card-request-url-Get user')!;
    expect(url.textContent).toBe('No URL yet');
    expect(url.classList).not.toContain('mono');
    expect(url.classList).not.toContain('_missing');
  });

  it('runs the menu entries', async () => {
    byId('card-request-menu-Get user')!.click();
    await settle();
    byId('menu-duplicate')!.click();
    expect(actions.duplicateRequest).toHaveBeenCalledWith(card());

    byId('card-request-menu-Get user')!.click();
    await settle();
    byId('menu-move')!.click();
    expect(moves.openDialog).toHaveBeenCalledWith(card());

    byId('card-request-menu-Get user')!.click();
    await settle();
    byId('menu-delete')!.click();
    await settle();
    expect(actions.deleteRequest).toHaveBeenCalledWith(card(), { sidebarFocus: false });
    expect(deleted).toEqual([card()]);
  });

  it('opens the menu with Shift+F10', async () => {
    byId('card-request-open-Get user')!.dispatchEvent(
      new KeyboardEvent('keydown', { key: 'F10', shiftKey: true, bubbles: true }),
    );
    await settle();
    expect(byId('menu-open-request')).not.toBeNull();
  });
});
