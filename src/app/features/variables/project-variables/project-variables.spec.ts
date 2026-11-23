import { Component, signal } from '@angular/core';
import { type ComponentFixture, TestBed } from '@angular/core/testing';
import { provideRouter, Router, RouterOutlet, withComponentInputBinding } from '@angular/router';
import { provideTaiga, TuiNotificationService, TuiRoot } from '@taiga-ui/core';
import { of } from 'rxjs';
import { ConfigService } from '../../../core/ipc/config';
import { environment, fakeConfig, host, project } from '../../../core/ipc/config.fixture';
import type { Host, VariableView } from '../../../core/ipc/config.models';
import {
  EnvironmentActions,
  type OpenedEnvironment,
  type VariablesLayer,
} from '../../environments/environment-actions';
import { unsavedChangesGuard } from '../unsaved-changes-guard';
import { ProjectVariables } from './project-variables';

@Component({ template: '' })
class Blank {}

@Component({
  imports: [RouterOutlet, TuiRoot],
  template: '<tui-root><router-outlet /></tui-root>',
})
class Shell {}

const plain = (name: string, value: string): VariableView => ({
  name,
  kind: 'plain',
  value,
  hasValue: true,
});
const secret = (name: string): VariableView => ({
  name,
  kind: 'secret',
  value: null,
  hasValue: true,
});

const dev = environment('e1', 'Dev', 'development', [plain('host', 'dev.example.com')]);
const prod = environment('e2', 'Prod', 'production', [secret('token')]);
const shop = project('p1', 'Shop', {
  variables: [plain('host', 'example.com')],
  environments: [prod, dev],
  activeEnvironmentId: 'e2',
});
const bare = project('p2', 'Bare', { variables: [plain('region', 'eu')] });

describe('ProjectVariables', () => {
  let config: ReturnType<typeof fakeConfig> & { setVariables: ReturnType<typeof vi.fn> };
  let fixture: ComponentFixture<Shell>;
  let router: Router;
  const actions = {
    opened: signal<OpenedEnvironment | null>(null),
    openVariables: vi.fn((projectId: string, layer: VariablesLayer, add: readonly string[] = []) =>
      TestBed.inject(Router).navigate(['/projects', projectId, 'variables'], {
        queryParams: { layer, add: add.length ? add.join(',') : null },
      }),
    ),
    create: vi.fn(() => Promise.resolve(null)),
    edit: vi.fn(() => Promise.resolve(null)),
    duplicate: vi.fn(() => Promise.resolve(null)),
    delete: vi.fn(() => Promise.resolve(false)),
    makeActive: vi.fn(() => Promise.resolve(true)),
  };

  const byId = <T extends HTMLElement = HTMLElement>(id: string): T | null =>
    document.body.querySelector<T>(`[data-testid="${id}"]`);
  const value = (id: string): string => byId<HTMLInputElement>(id)?.value ?? '';
  const text = (id: string): string => byId(id)?.textContent?.replace(/\s+/g, ' ').trim() ?? '';
  const settle = async (): Promise<void> => {
    await fixture.whenStable();
    await new Promise((r) => setTimeout(r));
    await fixture.whenStable();
  };
  /** `whenStable` would wait for the navigation the guard is holding. */
  const tick = async (): Promise<void> => {
    for (let i = 0; i < 3; i++) {
      await new Promise((r) => setTimeout(r));
    }
  };
  const go = async (url: string): Promise<void> => {
    await router.navigateByUrl(url);
    await settle();
  };
  const click = async (id: string): Promise<void> => {
    byId(id)!.click();
    await settle();
  };
  const type = async (id: string, typed: string): Promise<void> => {
    const input = byId<HTMLInputElement>(id)!;
    input.value = typed;
    input.dispatchEvent(new Event('input'));
    await settle();
  };
  const key = async (id: string, init: KeyboardEventInit): Promise<void> => {
    byId(id)!.dispatchEvent(new KeyboardEvent('keydown', { bubbles: true, ...init }));
    await settle();
  };
  const button = (label: string): HTMLElement | undefined =>
    Array.from(document.body.querySelectorAll<HTMLElement>('button')).find(
      (b) => b.textContent?.trim() === label,
    );
  const layerParam = (): string | null => router.parseUrl(router.url).queryParams['layer'] ?? null;

  beforeEach(async () => {
    await import('../../../shared/destructive-confirm/destructive-confirm');
    vi.clearAllMocks();
    actions.opened.set(null);
    config = Object.assign(fakeConfig(), {
      setVariables: vi.fn((_: unknown, inputs: VariableView[]) => Promise.resolve(inputs)),
    });
    config.projects.set([shop, bare]);
    config.variables.set([plain('user', 'deploy')]);
    const web: Host = { ...host('h1', 'web', 'p1'), username: '${user}', hostname: '${domain}' };
    config.nodes.set([web]);
    TestBed.configureTestingModule({
      providers: [
        provideRouter(
          [
            {
              path: 'projects/:projectId/variables',
              component: ProjectVariables,
              canDeactivate: [unsavedChangesGuard],
              runGuardsAndResolvers: 'paramsOrQueryParamsChange',
            },
            { path: 'elsewhere', component: Blank },
          ],
          withComponentInputBinding(),
        ),
        provideTaiga(),
        { provide: ConfigService, useValue: config },
        { provide: EnvironmentActions, useValue: actions },
        { provide: TuiNotificationService, useValue: { open: vi.fn(() => of(undefined)) } },
      ],
    });
    fixture = TestBed.createComponent(Shell);
    router = TestBed.inject(Router);
    await settle();
  });

  afterEach(async () => {
    document.dispatchEvent(new KeyboardEvent('keydown', { key: 'Escape', bubbles: true }));
    await settle();
  });

  it('opens on the overview when the project has environments', async () => {
    await go('/projects/p1/variables');
    expect(byId('vars-layer-overview')).not.toBeNull();
    expect(byId('vars-overview')).not.toBeNull();
    expect(byId('vars-add')).toBeNull();
    expect(text('vars-overview-host-Dev')).toBe('dev.example.com');
    expect(text('vars-overview-token-Dev')).toContain('Missing');
  });

  it('opens on the project layer, without tabs for layers it lacks, when there are no environments', async () => {
    await go('/projects/p2/variables');
    expect(byId('vars-layer-overview')).toBeNull();
    expect(byId('vars-scope-project')).not.toBeNull();
    expect(value('var-value-0')).toBe('eu');
    expect(document.body.textContent).toContain('Project variables win over global ones.');
  });

  it('picks the layer from the query param and falls back on an unknown one', async () => {
    await go('/projects/p1/variables?layer=env:e1');
    expect(text('vars-scope-env-Dev')).toContain('Dev');
    expect(value('var-value-0')).toBe('dev.example.com');
    expect(document.body.textContent).toContain('Development');

    await go('/projects/p1/variables?layer=env:gone');
    expect(byId('vars-overview')).not.toBeNull();
  });

  it('saves the environment layer through its own scope', async () => {
    await go('/projects/p1/variables?layer=env:e1');
    await type('var-value-0', 'dev2.example.com');
    await click('vars-save');
    expect(config.setVariables).toHaveBeenCalledWith(
      { kind: 'environment', projectId: 'p1', environmentId: 'e1' },
      [{ name: 'host', kind: 'plain', value: 'dev2.example.com' }],
    );
  });

  it('navigates when a tab is picked', async () => {
    await go('/projects/p1/variables');
    await click('vars-scope-project');
    expect(actions.openVariables).toHaveBeenCalledWith('p1', 'project', []);
    expect(layerParam()).toBe('project');
    expect(value('var-value-0')).toBe('example.com');
  });

  it('keeps the layer and its edits when leaving them is refused', async () => {
    await go('/projects/p1/variables?layer=project');
    await type('var-value-0', 'changed');
    byId('vars-layer-overview')!.click();
    await tick();
    button('Keep editing')!.click();
    await settle();
    expect(layerParam()).toBe('project');
    expect(value('var-value-0')).toBe('changed');
    expect(byId('vars-scope-project')!.classList).toContain('_active');

    byId('vars-layer-overview')!.click();
    await tick();
    button('Discard')!.click();
    await settle();
    expect(layerParam()).toBe('overview');
  });

  it('shows the layer header with Make active on an inactive environment only', async () => {
    await go('/projects/p1/variables?layer=env:e2');
    expect(byId('vars-env-make-active')).toBeNull();
    expect(document.body.textContent).toContain('Production · active');

    await go('/projects/p1/variables?layer=env:e1');
    await click('vars-env-make-active');
    expect(actions.makeActive).toHaveBeenCalledWith(shop, 'e1');
  });

  it('runs Edit, Duplicate and Delete from the header menu', async () => {
    await go('/projects/p1/variables?layer=env:e1');
    await click('vars-env-menu');
    await click('vars-env-edit');
    expect(actions.edit).toHaveBeenCalledWith(shop, dev);
    await click('vars-env-menu');
    await click('vars-env-duplicate');
    expect(actions.duplicate).toHaveBeenCalledWith(shop, dev);
    await click('vars-env-menu');
    await click('vars-env-delete');
    expect(actions.delete).toHaveBeenCalledWith(shop, dev);
  });

  it('edits with F2 and deletes with Delete on an environment tab', async () => {
    await go('/projects/p1/variables');
    await key('vars-scope-env-Prod', { key: 'F2' });
    expect(actions.edit).toHaveBeenCalledWith(shop, prod);
    await key('vars-scope-env-Prod', { key: 'Delete' });
    expect(actions.delete).toHaveBeenCalledWith(shop, prod);
    await key('vars-scope-env-Prod', { key: 'F2', ctrlKey: true });
    expect(actions.edit).toHaveBeenCalledTimes(1);
  });

  it('opens the tab menu with Shift+F10 on an environment tab', async () => {
    await go('/projects/p1/variables');
    await key('vars-scope-env-Dev', { key: 'F10', shiftKey: true });
    const menu = byId('context-menu');
    expect(menu?.getAttribute('data-surface')).toBe('env-tab');
    menu!.querySelector<HTMLElement>('[data-testid="vars-env-duplicate"]')!.click();
    await settle();
    expect(actions.duplicate).toHaveBeenCalledWith(shop, dev);
  });

  it('creates an environment from the + button', async () => {
    await go('/projects/p1/variables');
    await click('vars-env-add');
    expect(actions.create).toHaveBeenCalledWith(shop);
  });

  it('appends the names of the add param to the layer', async () => {
    await go('/projects/p1/variables?layer=env:e1&add=token,domain,bad%20name');
    expect(value('var-name-1')).toBe('token');
    expect(value('var-name-2')).toBe('domain');
    expect(byId('var-name-3')).toBeNull();
    expect(value('var-kind-1')).toBe('Secret');
    expect(value('var-kind-2')).toBe('Plain');
  });

  it('lists what other layers expect and adds them on request', async () => {
    await go('/projects/p1/variables?layer=env:e1');
    expect(text('vars-missing')).toContain('token');
    expect(text('vars-missing')).toContain('domain');
    await click('vars-missing-add');
    expect(value('var-name-1')).toBe('token');
    expect(value('var-name-2')).toBe('domain');
    expect(byId('vars-missing')).toBeNull();
  });

  it('marks variables that override another layer', async () => {
    await go('/projects/p1/variables?layer=env:e1');
    expect(byId('var-hint-0')).not.toBeNull();
    await go('/projects/p1/variables?layer=project');
    expect(byId('var-hint-0')).not.toBeNull();
  });

  it('follows an Add link of the overview to the layer with the name', async () => {
    await go('/projects/p1/variables');
    await click('vars-overview-add-token-Dev');
    expect(actions.openVariables).toHaveBeenCalledWith('p1', 'env:e1', ['token']);
    expect(value('var-name-1')).toBe('token');
  });

  it('notices a duplicate made without secret values until the layer is saved', async () => {
    actions.opened.set({ environmentId: 'e2', focusAdd: false, secretsNotCopied: true });
    await go('/projects/p1/variables?layer=env:e2');
    expect(byId('vars-dup-secrets')).not.toBeNull();
    expect(actions.opened()).toBeNull();
    await type('var-value-0', 'typed-token');
    await click('vars-save');
    expect(byId('vars-dup-secrets')).toBeNull();
  });

  it('focuses Add variable on a layer that was just created', async () => {
    actions.opened.set({ environmentId: 'e1', focusAdd: true, secretsNotCopied: false });
    await go('/projects/p1/variables?layer=env:e1');
    expect(document.activeElement).toBe(byId('vars-add'));
    expect(byId('vars-dup-secrets')).toBeNull();
  });

  it('shows skeletons until the config is loaded', async () => {
    config.loaded.set(false);
    await go('/projects/p1/variables');
    expect(byId('vars-layer-overview')).toBeNull();
    expect(document.body.querySelector('[tuiSkeleton]')).not.toBeNull();
  });

  it('guards navigation away with unsaved changes', async () => {
    await go('/projects/p1/variables?layer=project');
    await type('var-value-0', 'changed');
    const leaving = router.navigateByUrl('/elsewhere');
    await tick();
    button('Keep editing')!.click();
    expect(await leaving).toBe(false);
    const again = router.navigateByUrl('/elsewhere');
    await tick();
    button('Discard')!.click();
    expect(await again).toBe(true);
  });
});
