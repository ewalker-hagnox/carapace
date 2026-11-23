import { LiveAnnouncer } from '@angular/cdk/a11y';
import { Component, input, signal } from '@angular/core';
import { ComponentFixture, TestBed } from '@angular/core/testing';
import { provideTaiga, TuiRoot } from '@taiga-ui/core';
import { ConfigService } from '../../../core/ipc/config';
import { environment, fakeConfig, project } from '../../../core/ipc/config.fixture';
import type { Project } from '../../../core/ipc/config.models';
import { SshService } from '../../../core/ipc/ssh';
import { fakeSsh } from '../../../core/ipc/ssh.fixture';
import type { ConnectionState } from '../../../core/ipc/ssh.models';
import { EnvironmentActions } from '../../environments/environment-actions';
import { EnvSelect } from './env-select';

@Component({
  imports: [EnvSelect, TuiRoot],
  template: '<tui-root><app-env-select [project]="project()" /></tui-root>',
})
class Host {
  readonly project = input.required<Project>();
}

describe('EnvSelect', () => {
  let fixture: ComponentFixture<Host>;
  const states = signal<Record<string, ConnectionState>>({});
  const actions = {
    makeActive: vi.fn(() => Promise.resolve(true)),
    create: vi.fn(),
    openVariables: vi.fn(),
  };
  const announcer = { announce: vi.fn(() => Promise.resolve()) };
  const shop = project('p1', 'Shop', {
    environments: [
      environment('e3', 'Zeta', 'other'),
      environment('e1', 'Prod', 'production'),
      environment('e2', 'Dev', 'development'),
    ],
    activeEnvironmentId: 'e1',
  });
  const byId = (id: string): HTMLElement | null =>
    document.body.querySelector<HTMLElement>(`[data-testid="${id}"]`);
  const settle = async () => {
    await fixture.whenStable();
    await new Promise((r) => setTimeout(r));
    await fixture.whenStable();
  };
  const openMenu = async () => {
    byId('env-select')!.click();
    await settle();
  };

  async function setup(value: Project = shop) {
    fixture = TestBed.createComponent(Host);
    fixture.componentRef.setInput('project', value);
    await settle();
  }

  beforeEach(async () => {
    vi.clearAllMocks();
    states.set({ 'h1:e2': 'connected', 'h2:e2': 'connected', h3: 'connected' });
    await TestBed.configureTestingModule({
      imports: [Host],
      providers: [
        provideTaiga(),
        { provide: ConfigService, useValue: fakeConfig() },
        { provide: SshService, useValue: fakeSsh(states) },
        { provide: EnvironmentActions, useValue: actions },
        { provide: LiveAnnouncer, useValue: announcer },
      ],
    }).compileComponents();
  });

  it('shows the active environment, named with its kind', async () => {
    await setup();
    const button = byId('env-select')!;
    expect(button.getAttribute('aria-label')).toBe('Environment: Prod, production');
    expect(button.querySelector('[data-testid="env-marker"]')?.getAttribute('data-kind')).toBe(
      'production',
    );
  });

  it('reads No environment when none is active', async () => {
    await setup({ ...shop, activeEnvironmentId: null });
    expect(byId('env-select')?.textContent?.trim()).toBe('No environment');
    expect(byId('env-select')?.getAttribute('aria-label')).toBe('Environment: none');
  });

  it('lists none, the environments by kind, then New and Manage', async () => {
    await setup();
    await openMenu();
    const ids = [...document.body.querySelectorAll('[data-testid^="env-option-"]')].map((e) =>
      e.getAttribute('data-testid'),
    );
    expect(ids).toEqual([
      'env-option-none',
      'env-option-Dev',
      'env-option-Prod',
      'env-option-Zeta',
      'env-option-new',
      'env-option-manage',
    ]);
    expect(byId('env-option-Prod')?.getAttribute('aria-checked')).toBe('true');
    expect(byId('env-option-Dev')?.getAttribute('aria-checked')).toBe('false');
    expect(
      byId('env-option-Dev')?.querySelector('[role="img"][tuiStatus]')?.getAttribute('aria-label'),
    ).toBe('2 open connections');
    expect(byId('env-option-Prod')?.querySelector('[tuiStatus]')).toBeNull();
  });

  it('switches the active environment and announces it', async () => {
    await setup();
    await openMenu();
    byId('env-option-Dev')!.click();
    await settle();
    expect(actions.makeActive).toHaveBeenCalledWith(shop, 'e2');
    expect(announcer.announce).toHaveBeenCalledWith('Environment: Dev', 'polite');
    await openMenu();
    byId('env-option-none')!.click();
    await settle();
    expect(actions.makeActive).toHaveBeenLastCalledWith(shop, null);
    expect(announcer.announce).toHaveBeenLastCalledWith('Environment: none', 'polite');
  });

  it('does not announce a choice that was not saved, nor re-save the active one', async () => {
    actions.makeActive.mockResolvedValueOnce(false);
    await setup();
    await openMenu();
    byId('env-option-Dev')!.click();
    await settle();
    expect(announcer.announce).not.toHaveBeenCalled();
    await openMenu();
    byId('env-option-Prod')!.click();
    await settle();
    expect(actions.makeActive).toHaveBeenCalledOnce();
  });

  it('creates an environment and manages them on the Overview', async () => {
    await setup();
    await openMenu();
    byId('env-option-new')!.click();
    await settle();
    expect(actions.create).toHaveBeenCalledWith(shop);
    await openMenu();
    byId('env-option-manage')!.click();
    expect(actions.openVariables).toHaveBeenCalledWith('p1', 'overview');
  });
});
