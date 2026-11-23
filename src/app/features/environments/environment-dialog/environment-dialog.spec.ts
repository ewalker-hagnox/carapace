import { TestBed } from '@angular/core/testing';
import { provideTaiga, TuiNotificationService } from '@taiga-ui/core';
import { POLYMORPHEUS_CONTEXT } from '@taiga-ui/polymorpheus';
import { of } from 'rxjs';
import { environment } from '../../../core/ipc/config.fixture';
import type { EnvironmentKind, EnvironmentView } from '../../../core/ipc/config.models';
import { IpcError } from '../../../core/ipc/ipc-error';
import {
  EnvironmentDialog,
  type EnvironmentDialogData,
  type EnvironmentDialogMode,
} from './environment-dialog';

describe('EnvironmentDialog', () => {
  const completeWith = vi.fn();
  const alerts = { open: vi.fn(() => of(undefined)) };
  const save = vi.fn((name: string, kind: EnvironmentKind) =>
    Promise.resolve<EnvironmentView>(environment('e1', name, kind)),
  );

  async function setup(
    mode: EnvironmentDialogMode = 'create',
    initial: EnvironmentDialogData['initial'] = null,
  ) {
    const data: EnvironmentDialogData = { mode, projectName: 'Shop', initial, save };
    await TestBed.configureTestingModule({
      imports: [EnvironmentDialog],
      providers: [
        provideTaiga(),
        { provide: TuiNotificationService, useValue: alerts },
        { provide: POLYMORPHEUS_CONTEXT, useValue: { data, completeWith, $implicit: {} } },
      ],
    }).compileComponents();
    const fixture = TestBed.createComponent(EnvironmentDialog);
    await fixture.whenStable();
    const el = fixture.nativeElement as HTMLElement;
    const byId = <T extends HTMLElement = HTMLElement>(id: string) =>
      el.querySelector<T>(`[data-testid="${id}"]`)!;
    const radio = (kind: EnvironmentKind) =>
      byId(`env-kind-${kind}`).querySelector<HTMLInputElement>('input')!;
    const type = async (value: string) => {
      const input = byId<HTMLInputElement>('env-name');
      input.value = value;
      input.dispatchEvent(new Event('input'));
      await fixture.whenStable();
    };
    const submit = async () => {
      byId('dialog-save').click();
      await fixture.whenStable();
      await new Promise((r) => setTimeout(r));
    };
    return { fixture, el, byId, radio, type, submit };
  }

  beforeEach(() => vi.clearAllMocks());

  it('guesses the kind from the name until one is picked, with the production note', async () => {
    const { fixture, el, radio, type, byId } = await setup();
    expect(byId('dialog-save').textContent?.trim()).toBe('Create');
    expect(radio('other').checked).toBe(true);
    await type('Prod');
    expect(radio('production').checked).toBe(true);
    expect(el.textContent).toContain('Production: shown in red with a shield');
    radio('staging').click();
    await fixture.whenStable();
    await type('Production EU');
    expect(radio('staging').checked).toBe(true);
    expect(el.textContent).not.toContain('Production: shown in red');
  });

  it('saves the trimmed name and kind, and completes with the saved environment', async () => {
    const { type, submit } = await setup();
    await type('  Dev  ');
    await submit();
    expect(save).toHaveBeenCalledWith('Dev', 'development');
    expect(completeWith).toHaveBeenCalledWith(environment('e1', 'Dev', 'development'));
  });

  it('keeps the stored kind when editing, and refuses an empty name', async () => {
    const { byId, radio, type, submit } = await setup('edit', { name: 'Prod', kind: 'other' });
    expect(byId('dialog-save').textContent?.trim()).toBe('Save');
    expect(byId<HTMLInputElement>('env-name').value).toBe('Prod');
    expect(radio('other').checked).toBe(true);
    await type('');
    await submit();
    expect(save).not.toHaveBeenCalled();
  });

  it('shows a name conflict under the field and stays open', async () => {
    save.mockRejectedValueOnce(new IpcError('conflict', 'taken'));
    const { el, type, submit } = await setup('duplicate', {
      name: 'Dev copy',
      kind: 'development',
    });
    await type('Dev');
    await submit();
    expect(el.textContent).toContain('An environment with this name already exists in Shop.');
    expect(completeWith).not.toHaveBeenCalled();
  });

  it('cancels with null', async () => {
    const { byId } = await setup();
    byId('dialog-cancel').click();
    expect(completeWith).toHaveBeenCalledWith(null);
  });
});
