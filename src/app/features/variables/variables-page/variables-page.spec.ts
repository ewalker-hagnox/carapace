import { TranslocoService } from '@jsverse/transloco';
import { Component, signal } from '@angular/core';
import { type ComponentFixture, TestBed } from '@angular/core/testing';
import { provideRouter, Router, RouterOutlet, withComponentInputBinding } from '@angular/router';
import { provideTaiga, TuiNotificationService, TuiRoot } from '@taiga-ui/core';
import { of } from 'rxjs';
import { ConfigService } from '../../../core/ipc/config';
import type { VariableView } from '../../../core/ipc/config.models';
import { unsavedChangesGuard } from '../unsaved-changes-guard';
import { trackLanguage } from '../../../shared/ui-text';
import { VariablesPage } from './variables-page';

@Component({ template: '' })
class Blank {}

@Component({
  imports: [RouterOutlet, TuiRoot],
  template: '<tui-root><router-outlet /></tui-root>',
})
class Shell {}

const v = (name: string, value: string): VariableView => ({
  name,
  kind: 'plain',
  value,
  hasValue: true,
});

describe('VariablesPage', () => {
  const variables = signal<VariableView[]>([v('user', 'carapace')]);
  const loading = signal(false);
  const setVariables = vi.fn(() => Promise.resolve([]));
  let fixture: ComponentFixture<Shell>;
  let router: Router;

  const byId = <T extends HTMLElement = HTMLElement>(id: string): T | null =>
    document.body.querySelector<T>(`[data-testid="${id}"]`);
  const value = (id: string): string => byId<HTMLInputElement>(id)?.value ?? '';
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
  const type = async (id: string, text: string): Promise<void> => {
    const input = byId<HTMLInputElement>(id)!;
    input.value = text;
    input.dispatchEvent(new Event('input'));
    await settle();
  };
  const confirmButton = (text: string): HTMLElement | undefined =>
    Array.from(document.body.querySelectorAll<HTMLElement>('button')).find(
      (b) => b.textContent?.trim() === text,
    );

  beforeEach(async () => {
    await import('../../../shared/destructive-confirm/destructive-confirm');
    vi.clearAllMocks();
    TestBed.configureTestingModule({
      providers: [
        provideRouter(
          [
            { path: 'variables', component: VariablesPage, canDeactivate: [unsavedChangesGuard] },
            { path: 'elsewhere', component: Blank },
          ],
          withComponentInputBinding(),
        ),
        provideTaiga(),
        {
          provide: ConfigService,
          useValue: { variables, loading, setVariables, load: vi.fn() },
        },
        { provide: TuiNotificationService, useValue: { open: vi.fn(() => of(undefined)) } },
      ],
    });
    fixture = TestBed.createComponent(Shell);
    router = TestBed.inject(Router);
    await settle();
  });

  it('edits the global variables', async () => {
    await go('/variables');
    expect(byId('vars-title')?.textContent?.trim()).toBe('Global variables');
    expect(document.body.textContent).toContain(
      'Projects and their environments can override them.',
    );
    expect(value('var-value-0')).toBe('carapace');
    await type('var-value-0', 'deploy');
    await click('vars-save');
    expect(setVariables).toHaveBeenCalledWith({ kind: 'global' }, [
      { name: 'user', kind: 'plain', value: 'deploy' },
    ]);
  });

  it('renders in French after a language switch', async () => {
    await go('/variables');
    const transloco = TestBed.inject(TranslocoService);
    trackLanguage(transloco);
    transloco.setActiveLang('fr');
    await settle();
    expect(byId('vars-title')?.textContent?.trim()).toBe('Variables globales');
    expect(document.body.textContent).toContain(
      'Les projets et leurs environnements peuvent les redéfinir.',
    );
    transloco.setActiveLang('en');
    await settle();
  });

  it('guards navigation away with unsaved changes', async () => {
    await go('/variables');
    await router.navigateByUrl('/elsewhere');
    expect(router.url).toBe('/elsewhere');

    await go('/variables');
    await type('var-value-0', 'changed');
    const leaving = router.navigateByUrl('/elsewhere');
    await tick();
    confirmButton('Keep editing')!.click();
    expect(await leaving).toBe(false);
    expect(router.url).toBe('/variables');

    const again = router.navigateByUrl('/elsewhere');
    await tick();
    confirmButton('Discard')!.click();
    expect(await again).toBe(true);
  });
});
