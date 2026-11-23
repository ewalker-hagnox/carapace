import {
  afterNextRender,
  Component,
  computed,
  effect,
  ElementRef,
  inject,
  Injector,
  input,
  output,
  signal,
  untracked,
} from '@angular/core';
import { toSignal } from '@angular/core/rxjs-interop';
import {
  type FormControl,
  type FormGroup,
  NonNullableFormBuilder,
  ReactiveFormsModule,
} from '@angular/forms';
import { TuiTable } from '@taiga-ui/addon-table';
import { type TuiStringHandler } from '@taiga-ui/cdk';
import { TranslocoPipe } from '@jsverse/transloco';
import {
  TuiButton,
  TuiDataList,
  TuiHint,
  TuiIcon,
  TuiInput,
  TuiNotification,
  TuiNotificationService,
  TuiTextfield,
} from '@taiga-ui/core';
import { TuiButtonLoading, TuiChevron, TuiSelect, TuiTooltip } from '@taiga-ui/kit';
import { ConfigService } from '../../../core/ipc/config';
import type {
  VariableInput,
  VariableKind,
  VariableScope,
  VariableView,
} from '../../../core/ipc/config.models';
import { notifyError } from '../../../shared/save-error';
import { uiText } from '../../../shared/ui-text';
import type { EnvironmentGaps, NamedKind } from '../../../shared/variable-overview';
import { validationMessage } from '../../project-tree/validators';
import {
  MAX_VARIABLES,
  variableNameValidator,
  variableValueValidator,
} from '../variable-validators';

type Row = FormGroup<{
  name: FormControl<string>;
  kind: FormControl<VariableKind>;
  /** The plain value, or a newly typed secret value (empty keeps the stored one). */
  value: FormControl<string>;
}>;

export function scopeKey(scope: VariableScope): string {
  switch (scope.kind) {
    case 'global':
      return 'global';
    case 'project':
      return `project:${scope.projectId}`;
    case 'environment':
      return `environment:${scope.projectId}:${scope.environmentId}`;
  }
}

@Component({
  imports: [
    ReactiveFormsModule,
    TuiButton,
    TuiButtonLoading,
    TuiChevron,
    TuiDataList,
    TuiHint,
    TuiIcon,
    TuiInput,
    TuiNotification,
    TuiSelect,
    TuiTable,
    TuiTextfield,
    TuiTooltip,
    TranslocoPipe,
  ],
  selector: 'app-variables-editor',
  styleUrl: './variables-editor.scss',
  templateUrl: './variables-editor.html',
})
export class VariablesEditor {
  private readonly config = inject(ConfigService);
  private readonly alerts = inject(TuiNotificationService);
  private readonly fb = inject(NonNullableFormBuilder);
  private readonly host = inject<ElementRef<HTMLElement>>(ElementRef);
  private readonly injector = inject(Injector);

  readonly scope = input.required<VariableScope>();
  readonly variables = input.required<readonly VariableView[]>();
  /** A translated hint per variable name, shown in the name cell of the row with that name. */
  readonly hints = input<ReadonlyMap<string, string>>(new Map());
  /** Names other layers expect here; listed until a row has them. */
  readonly gaps = input<EnvironmentGaps | null>(null);
  /** Rows to append once per scope and list (a deep link's `add`), unless a row has the name. */
  readonly prefill = input<readonly NamedKind[]>([]);
  readonly saved = output<void>();

  protected readonly kinds: readonly VariableKind[] = ['plain', 'secret'];
  protected readonly maxVariables = MAX_VARIABLES;
  protected readonly example = '${name}';
  protected readonly kindLabel: TuiStringHandler<VariableKind> = (kind) =>
    uiText(`variables.editor.kinds.${kind}`);

  protected readonly rows = this.fb.array<Row>([]);
  protected readonly form = this.fb.group({ rows: this.rows });
  protected readonly saving = signal(false);
  /** What each row was when loaded; secrets never carry a value here. */
  private origins = new WeakMap<Row, VariableView>();

  private readonly tick = toSignal(this.form.events, { initialValue: null });
  readonly dirty = computed(() => {
    this.tick();
    return this.form.dirty;
  });

  protected readonly rowViews = computed(() => {
    this.tick();
    return this.rows.controls.map((group, index) => {
      const { name, kind, value } = group.getRawValue();
      const origin = this.origins.get(group);
      const storedSecret = origin?.kind === 'secret' && origin.hasValue;
      const hasValue = storedSecret && kind === 'secret' && name === origin.name;
      return {
        group,
        index,
        kind,
        hasValue,
        dropsValue: storedSecret && kind === 'secret' && name !== origin.name && !value,
        hint: this.hints().get(name) ?? null,
      };
    });
  });

  /** Shown under the table so every cell keeps the height of a single textfield. */
  protected readonly errors = computed(() => {
    this.tick();
    return this.rows.controls.flatMap((group, index) =>
      (['name', 'value'] as const).flatMap((field) => {
        const control = group.controls[field];
        const message = control.touched ? validationMessage(control.errors?.['invalid']) : null;
        if (message === null) {
          return [];
        }
        return [
          uiText('variables.editor.rowError', {
            row: index + 1,
            field: uiText(`variables.editor.fields.${field}`),
            message,
          }),
        ];
      }),
    );
  });

  protected readonly droppedNames = computed(() =>
    this.rowViews()
      .filter((row) => row.dropsValue)
      .map((row) => this.origins.get(row.group)?.name ?? ''),
  );

  /** Gap names no row holds yet, case-insensitively like the name validator. */
  protected readonly openGaps = computed(() => {
    const gaps = this.gaps();
    if (!gaps) {
      return null;
    }
    const taken = this.rowNames();
    const others = gaps.others.filter((g) => !taken.has(g.name.toLowerCase()));
    const nowhere = gaps.nowhere.filter((g) => !taken.has(g.name.toLowerCase()));
    return others.length || nowhere.length ? { others, nowhere } : null;
  });

  private readonly rowNames = computed(
    () => new Set(this.rowViews().map((row) => row.group.controls.name.value.toLowerCase())),
  );
  private readonly key = computed(() => scopeKey(this.scope()));
  private loadedKey: string | null = null;
  private appliedPrefill = '';

  constructor() {
    effect(() => {
      const key = this.key();
      const prefill = this.prefill();
      untracked(() => {
        if (key !== this.loadedKey) {
          this.loadedKey = key;
          this.appliedPrefill = '';
          this.reset(this.variables());
        }
        const prefillKey = `${key}|${prefill.map((p) => p.name).join(',')}`;
        if (prefill.length && prefillKey !== this.appliedPrefill) {
          this.appliedPrefill = prefillKey;
          this.append(prefill);
        }
      });
    });
  }

  /** Focuses "Add variable", e.g. on a layer that was just created. */
  focusAdd(): void {
    afterNextRender(() => this.element('vars-add')?.focus(), { injector: this.injector });
  }

  protected gapNames(gaps: readonly NamedKind[]): string {
    return gaps.map((g) => g.name).join(', ');
  }

  protected addGaps(): void {
    const gaps = this.openGaps();
    if (gaps) {
      this.append([...gaps.others, ...gaps.nowhere]);
    }
  }

  add(): void {
    if (this.rows.length >= MAX_VARIABLES) {
      return;
    }
    this.rows.push(this.row({ name: '', kind: 'plain', value: '', hasValue: false }, false));
    this.rows.markAsDirty();
  }

  protected remove(index: number): void {
    this.rows.removeAt(index);
    this.rows.markAsDirty();
    this.revalidateNames();
  }

  protected revalidateNames(): void {
    for (const row of this.rows.controls) {
      row.controls.name.updateValueAndValidity({ emitEvent: false });
    }
    this.form.updateValueAndValidity();
  }

  protected cancel(): void {
    this.reset(this.variables());
  }

  protected async save(): Promise<void> {
    this.revalidateNames();
    this.form.markAllAsTouched();
    if (this.form.invalid || this.saving()) {
      return;
    }
    const inputs = this.rows.controls.map((row) => this.toInput(row));
    this.saving.set(true);
    try {
      const saved = await this.config.setVariables(this.scope(), inputs);
      this.reset(saved);
      this.saved.emit();
    } catch (err) {
      notifyError(this.alerts, err, uiText('variables.editor.saveFailed'));
      // The config may be stored even when a keychain write failed; show what was saved.
      await this.config.load().catch(() => undefined);
    } finally {
      this.saving.set(false);
    }
  }

  /** Appends one row per name no row holds yet, then focuses the first new value. */
  private append(entries: readonly NamedKind[]): void {
    const first = this.rows.length;
    const taken = new Set(this.rows.controls.map((r) => r.controls.name.value.toLowerCase()));
    for (const { name, kind } of entries) {
      if (this.rows.length >= MAX_VARIABLES || taken.has(name.toLowerCase())) {
        continue;
      }
      taken.add(name.toLowerCase());
      this.rows.push(this.row({ name, kind, value: null, hasValue: false }, false));
      this.rows.markAsDirty();
    }
    if (this.rows.length > first) {
      this.revalidateNames();
      afterNextRender(() => this.element(`var-value-${first}`)?.focus(), {
        injector: this.injector,
      });
    }
  }

  private element(testId: string): HTMLElement | null {
    return this.host.nativeElement.querySelector<HTMLElement>(`[data-testid="${testId}"]`);
  }

  private toInput(row: Row): VariableInput {
    const { name, kind, value } = row.getRawValue();
    return kind === 'plain'
      ? { name, kind, value }
      : { name, kind, secretValue: value === '' ? null : value };
  }

  /** Rebuilds the rows from saved state, which also drops any typed secret value. */
  private reset(variables: readonly VariableView[]): void {
    this.origins = new WeakMap();
    this.rows.clear({ emitEvent: false });
    for (const variable of variables) {
      this.rows.push(this.row(variable, true), { emitEvent: false });
    }
    this.form.markAsPristine();
    this.form.markAsUntouched();
    this.form.updateValueAndValidity();
  }

  private row(variable: VariableView, saved: boolean): Row {
    const row: Row = this.fb.group({
      name: [variable.name, variableNameValidator],
      kind: [variable.kind],
      value: [variable.kind === 'plain' ? (variable.value ?? '') : '', variableValueValidator],
    });
    if (saved) {
      this.origins.set(row, variable);
    }
    // A value typed for one kind must never be sent as the other.
    row.controls.kind.valueChanges.subscribe(() => row.controls.value.setValue(''));
    return row;
  }
}
