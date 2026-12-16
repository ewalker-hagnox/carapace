import { Component, signal } from '@angular/core';
import { type ComponentFixture, TestBed } from '@angular/core/testing';
import { By } from '@angular/platform-browser';
import { TranslocoService } from '@jsverse/transloco';
import { provideTaiga, TuiHintDirective } from '@taiga-ui/core';
import type { RequestRow, VariableView } from '../../../core/ipc/config.models';
import type { VariableLayers } from '../../../shared/template';
import { MAX_ROWS } from '../request-model';
import { KvTable, type KvKind } from './kv-table';

const ROWS: RequestRow[] = [
  { name: 'page', value: '2', enabled: true },
  { name: 'sort', value: 'name', enabled: false },
];

function plain(name: string, value: string): VariableView {
  return { name, kind: 'plain', value, hasValue: true };
}

@Component({
  imports: [KvTable],
  template: `<app-kv-table
    [kind]="kind()"
    [rows]="rows()"
    [layers]="layers()"
    [envName]="envName()"
    (rowsChange)="onChange($event)"
  />`,
})
class Shell {
  readonly kind = signal<KvKind>('param');
  readonly rows = signal<RequestRow[]>(ROWS);
  readonly layers = signal<VariableLayers>({ global: [], project: [], environment: [] });
  readonly envName = signal<string | null>(null);
  readonly emitted: RequestRow[][] = [];

  onChange(rows: RequestRow[]): void {
    this.emitted.push(rows);
    this.rows.set(rows);
  }
}

describe('KvTable', () => {
  let fixture: ComponentFixture<Shell>;
  const shell = () => fixture.componentInstance;
  const byId = <T extends HTMLElement = HTMLElement>(id: string): T | null =>
    (fixture.nativeElement as HTMLElement).querySelector<T>(`[data-testid="${id}"]`);
  const settle = async () => {
    await fixture.whenStable();
    await new Promise((r) => setTimeout(r));
    await fixture.whenStable();
  };
  const type = (id: string, value: string) => {
    const input = byId<HTMLInputElement>(id)!;
    input.value = value;
    input.dispatchEvent(new Event('input'));
  };
  const hint = (id: string): string | null =>
    fixture.debugElement
      .query(By.css(`[data-testid="${id}"]`))
      .injector.get(TuiHintDirective)
      .content() as string | null;

  beforeEach(async () => {
    TestBed.configureTestingModule({ imports: [Shell], providers: [provideTaiga()] });
    TestBed.inject(TranslocoService);
    fixture = TestBed.createComponent(Shell);
    await settle();
  });

  it('renders each row with its enabled, key, value and remove controls', () => {
    expect(byId('req-params')?.tagName).toBe('TABLE');
    expect(byId<HTMLInputElement>('req-param-enabled-0')!.checked).toBe(true);
    expect(byId<HTMLInputElement>('req-param-key-0')!.value).toBe('page');
    expect(byId<HTMLInputElement>('req-param-value-0')!.value).toBe('2');
    expect(byId<HTMLInputElement>('req-param-enabled-1')!.checked).toBe(false);
    expect(byId<HTMLInputElement>('req-param-key-1')!.value).toBe('sort');
    expect(byId('req-param-remove-1')?.getAttribute('aria-label')).toBe('Remove sort');
    expect(byId('req-param-key-2')).toBeNull();
    expect(shell().emitted).toEqual([]);
  });

  it('adds an empty enabled row and focuses its key', async () => {
    byId('req-params-add')!.click();
    await settle();
    expect(shell().emitted.at(-1)).toEqual([...ROWS, { name: '', value: '', enabled: true }]);
    const key = byId<HTMLInputElement>('req-param-key-2');
    expect(key?.value).toBe('');
    expect(document.activeElement).toBe(key);
  });

  it('adds a row on Enter in the last value cell only', async () => {
    byId('req-param-value-0')!.dispatchEvent(new KeyboardEvent('keydown', { key: 'Enter' }));
    await settle();
    expect(shell().emitted).toEqual([]);
    byId('req-param-value-1')!.dispatchEvent(new KeyboardEvent('keydown', { key: 'Enter' }));
    await settle();
    expect(shell().emitted.at(-1)).toHaveLength(3);
  });

  it('removes a row', async () => {
    byId('req-param-remove-0')!.click();
    await settle();
    expect(shell().emitted.at(-1)).toEqual([ROWS[1]]);
    expect(byId<HTMLInputElement>('req-param-key-0')!.value).toBe('sort');
    expect(byId('req-param-key-1')).toBeNull();
  });

  it('toggles a row on and off', async () => {
    byId('req-param-enabled-1')!.click();
    await settle();
    expect(shell().emitted.at(-1)).toEqual([ROWS[0], { ...ROWS[1], enabled: true }]);
    byId('req-param-enabled-0')!.click();
    await settle();
    expect(shell().emitted.at(-1)?.[0]).toEqual({ ...ROWS[0], enabled: false });
  });

  it('emits typed keys and values', async () => {
    type('req-param-key-0', 'limit');
    type('req-param-value-0', '50');
    await settle();
    expect(shell().emitted.at(-1)?.[0]).toEqual({ name: 'limit', value: '50', enabled: true });
  });

  it('lists a value without a key as a row error', async () => {
    type('req-param-key-0', '');
    await settle();
    expect(byId('req-param-errors')?.textContent).toContain(
      'Row 1, key: enter a key for this value',
    );
  });

  it('disables Add at the row limit', async () => {
    shell().rows.set(
      Array.from({ length: MAX_ROWS }, (_, i) => ({ name: `k${i}`, value: '', enabled: true })),
    );
    await settle();
    const add = byId<HTMLButtonElement>('req-params-add')!;
    expect(add.disabled).toBe(true);
    add.click();
    await settle();
    expect(shell().emitted).toEqual([]);
    // A hundred Taiga rows take a while to render in jsdom.
  }, 20_000);

  it('shows the empty state of each kind', async () => {
    shell().rows.set([]);
    await settle();
    expect(byId('req-params')).toBeNull();
    expect(byId('req-params-empty')?.textContent?.trim()).toBe('No query parameters.');
    expect(byId('req-params-add')?.textContent?.trim()).toBe('Add parameter');
    shell().kind.set('header');
    await settle();
    expect(byId('req-headers-empty')?.textContent?.trim()).toBe('No headers.');
    expect(byId('req-headers-add')?.textContent?.trim()).toBe('Add header');
    shell().kind.set('field');
    await settle();
    expect(byId('req-form-empty')?.textContent?.trim()).toBe('No fields.');
    expect(byId('req-form-add')?.textContent?.trim()).toBe('Add field');
  });

  it('says an enabled Content-Length or Transfer-Encoding header is set automatically', async () => {
    shell().kind.set('header');
    shell().rows.set([
      { name: 'Content-Length', value: '12', enabled: true },
      { name: 'transfer-encoding', value: 'chunked', enabled: false },
      { name: 'Content-Type', value: 'text/csv', enabled: true },
    ]);
    await settle();
    expect(byId('req-header-errors')?.textContent?.trim()).toBe(
      'Row 1, key: Content-Length is set automatically',
    );
  });

  it('uses the form ids for form fields', async () => {
    shell().kind.set('field');
    await settle();
    expect(byId('req-form')?.tagName).toBe('TABLE');
    expect(byId<HTMLInputElement>('req-form-key-0')!.value).toBe('page');
  });

  it('explains where a defined reference comes from', async () => {
    shell().layers.set({ global: [], project: [plain('base', 'api.test')], environment: [] });
    shell().rows.set([{ name: 'host', value: '${base}', enabled: true }]);
    await settle();
    expect(hint('req-param-hint-0')).toBe('base → api.test (project)');
    expect(byId('req-param-hint-0')?.classList).not.toContain('_missing');
  });

  it('names the environment a reference is missing in', async () => {
    shell().rows.set([{ name: 'id', value: '${user_id}', enabled: true }]);
    shell().envName.set('Prod');
    await settle();
    expect(hint('req-param-hint-0')).toBe('Missing in Prod: user_id');
    shell().envName.set(null);
    await settle();
    expect(hint('req-param-hint-0')).toBe('Missing: user_id');
    // A missing reference gets the alert icon in the negative status colour.
    expect(byId('req-param-hint-0')?.classList).toContain('_missing');
  });

  it('masks a secret reference in the hint', async () => {
    shell().layers.set({
      global: [{ name: 'api_token', kind: 'secret', value: null, hasValue: true }],
      project: [],
      environment: [],
    });
    shell().rows.set([{ name: 'token', value: '${api_token}', enabled: true }]);
    await settle();
    expect(hint('req-param-hint-0')).toBe('api_token → •••••• (secret, global)');
  });

  it('shows no hint for a value without references', () => {
    expect(byId('req-param-hint-0')).toBeNull();
  });
});
