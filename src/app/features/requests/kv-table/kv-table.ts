import {
  afterNextRender,
  Component,
  computed,
  DestroyRef,
  effect,
  ElementRef,
  inject,
  Injector,
  input,
  output,
  untracked,
} from '@angular/core';
import { toSignal } from '@angular/core/rxjs-interop';
import { FormArray, FormControl, FormGroup, ReactiveFormsModule } from '@angular/forms';
import { TranslocoPipe } from '@jsverse/transloco';
import { TuiTable } from '@taiga-ui/addon-table';
import {
  TuiButton,
  TuiCheckbox,
  TuiDropdown,
  TuiFilterByInputPipe,
  TuiHint,
  TuiIcon,
  TuiInput,
  TuiNotification,
  TuiTextfield,
} from '@taiga-ui/core';
import { TuiDataListWrapper, TuiTooltip } from '@taiga-ui/kit';
import type { RequestRow } from '../../../core/ipc/config.models';
import { invalidReference, type VariableLayers } from '../../../shared/template';
import { uiText } from '../../../shared/ui-text';
import { MAX_ROWS } from '../request-model';
import { referenceHints } from '../request-preview';

export type KvKind = 'param' | 'header' | 'field' | 'part';

const HEADER_NAMES: readonly string[] = [
  'Accept',
  'Accept-Encoding',
  'Authorization',
  'Cache-Control',
  'Content-Type',
  'Cookie',
  'If-None-Match',
  'Origin',
  'User-Agent',
];

const RESERVED_HEADERS: ReadonlySet<string> = new Set(['content-length', 'transfer-encoding']);

const TEXTS: Readonly<Record<KvKind, { add: string; empty: string; ids: string }>> = {
  param: { add: 'requests.table.addParam', empty: 'requests.table.emptyParams', ids: 'params' },
  header: { add: 'requests.table.addHeader', empty: 'requests.table.emptyHeaders', ids: 'headers' },
  field: { add: 'requests.table.addField', empty: 'requests.table.emptyFields', ids: 'form' },
  part: { add: 'requests.table.addPart', empty: 'requests.table.emptyParts', ids: 'parts' },
};

type RowGroup = FormGroup<{
  enabled: FormControl<boolean>;
  name: FormControl<string>;
  value: FormControl<string>;
}>;

function rowGroup(row: RequestRow): RowGroup {
  return new FormGroup({
    enabled: new FormControl(row.enabled, { nonNullable: true }),
    name: new FormControl(row.name, { nonNullable: true }),
    value: new FormControl(row.value, { nonNullable: true }),
  });
}

function rowsOf(form: FormArray<RowGroup>): RequestRow[] {
  return form.getRawValue().map(({ enabled, name, value }) => ({ name, value, enabled }));
}

/** Only what the table edits: multipart parts carry a `kind` the table neither shows nor keeps. */
function same(a: readonly RequestRow[], b: readonly RequestRow[]): boolean {
  return (
    a.length === b.length &&
    a.every(
      (row, i) =>
        row.name === b[i].name && row.value === b[i].value && row.enabled === b[i].enabled,
    )
  );
}

/** Params, headers, form fields and multipart parts: Table [Editable] with an enable checkbox. */
@Component({
  imports: [
    ReactiveFormsModule,
    TranslocoPipe,
    TuiButton,
    TuiCheckbox,
    TuiDataListWrapper,
    TuiDropdown,
    TuiFilterByInputPipe,
    TuiHint,
    TuiIcon,
    TuiInput,
    TuiNotification,
    TuiTable,
    TuiTextfield,
    TuiTooltip,
  ],
  selector: 'app-kv-table',
  styleUrl: './kv-table.scss',
  templateUrl: './kv-table.html',
})
export class KvTable {
  private readonly host = inject<ElementRef<HTMLElement>>(ElementRef).nativeElement;
  private readonly injector = inject(Injector);

  readonly rows = input.required<readonly RequestRow[]>();
  readonly kind = input.required<KvKind>();
  readonly layers = input.required<VariableLayers>();
  /** The active environment's name, for "Missing in Prod: x". */
  readonly envName = input<string | null>(null);
  readonly rowsChange = output<RequestRow[]>();

  protected readonly form = new FormArray<RowGroup>([]);
  protected readonly max = MAX_ROWS;
  protected readonly headerNames = HEADER_NAMES;
  private readonly value = toSignal(this.form.valueChanges, { initialValue: [] });
  protected readonly texts = computed(() => TEXTS[this.kind()]);
  /** `req-{id}-key-{i}`: `param`, `header`, `form`, `part`. */
  protected readonly id = computed(() => (this.kind() === 'field' ? 'form' : this.kind()));

  protected readonly views = computed(() => {
    this.value();
    const layers = this.layers();
    const env = this.envName();
    return this.form.controls.map((group, i) => {
      const { enabled, name, value } = group.getRawValue();
      const references = referenceHints(value, layers);
      const hints = references.map((hint) => {
        if (!hint.layer) {
          return env
            ? uiText('requests.table.valueHintMissing', { env, name: hint.name })
            : uiText('requests.table.valueHintMissingNone', { name: hint.name });
        }
        const layer =
          hint.layer === 'environment'
            ? (env ?? '')
            : uiText(
                hint.layer === 'project'
                  ? 'requests.table.layerProject'
                  : 'requests.table.layerGlobal',
              );
        return hint.secret
          ? uiText('requests.table.valueHintSecret', { name: hint.name, layer })
          : uiText('requests.table.valueHint', { name: hint.name, value: hint.value ?? '', layer });
      });
      return {
        group,
        enabled,
        send: name
          ? uiText('requests.table.send', { key: name })
          : uiText('requests.table.sendRow', { row: i + 1 }),
        remove: name
          ? uiText('requests.table.remove', { key: name })
          : uiText('requests.table.removeRow', { row: i + 1 }),
        hint: hints.join('\n'),
        missing: references.some((hint) => !hint.layer),
        nameError: this.nameError(name, value, enabled),
        invalid: invalidReference(name) ?? invalidReference(value),
      };
    });
  });

  protected readonly errors = computed(() =>
    this.views().flatMap((view, i) => {
      const lines: string[] = [];
      if (view.nameError) {
        lines.push(uiText('requests.table.rowError', { row: i + 1, error: view.nameError }));
      }
      if (view.invalid) {
        lines.push(
          `${uiText('requests.table.rowError', { row: i + 1, error: uiText('common.template.invalidReference', { ref: view.invalid }) })}`,
        );
      }
      return lines;
    }),
  );

  constructor() {
    effect(() => {
      const rows = this.rows();
      untracked(() => {
        if (!same(rows, rowsOf(this.form))) {
          this.form.clear({ emitEvent: false });
          rows.forEach((row) => this.form.push(rowGroup(row), { emitEvent: false }));
          this.form.updateValueAndValidity();
        }
      });
    });
    const sub = this.form.valueChanges.subscribe(() => {
      const rows = rowsOf(this.form);
      if (!same(rows, this.rows())) {
        this.rowsChange.emit(rows);
      }
    });
    inject(DestroyRef).onDestroy(() => sub.unsubscribe());
  }

  protected add(): void {
    if (this.form.length >= MAX_ROWS) {
      return;
    }
    this.form.push(rowGroup({ name: '', value: '', enabled: true }));
    const index = this.form.length - 1;
    afterNextRender(
      () =>
        this.host
          .querySelector<HTMLInputElement>(`[data-testid="req-${this.id()}-key-${index}"]`)
          ?.focus(),
      { injector: this.injector },
    );
  }

  protected remove(index: number): void {
    this.form.removeAt(index);
  }

  /** Enter in the last value cell adds a row and focuses its key (spec keyboard table). */
  protected onValueEnter(event: Event, index: number): void {
    if (index === this.form.length - 1) {
      event.preventDefault();
      this.add();
    }
  }

  private nameError(name: string, value: string, enabled: boolean): string | null {
    if (!name && value) {
      return uiText('requests.table.keyRequired');
    }
    if (this.kind() !== 'header') {
      return null;
    }
    if (/\s/.test(name)) {
      return uiText('requests.table.keySpaces');
    }
    // The send refuses these on an enabled row: the body framing is the client's alone.
    if (enabled && RESERVED_HEADERS.has(name.toLowerCase())) {
      return uiText('requests.table.keyReserved', { name });
    }
    return null;
  }
}
