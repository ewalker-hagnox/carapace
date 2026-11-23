import { Component, computed, inject, signal } from '@angular/core';
import { toSignal } from '@angular/core/rxjs-interop';
import { NonNullableFormBuilder, ReactiveFormsModule } from '@angular/forms';
import { TranslocoPipe } from '@jsverse/transloco';
import { TuiAutoFocus } from '@taiga-ui/cdk';
import {
  TuiButton,
  TuiError,
  TuiInput,
  TuiNotification,
  TuiNotificationService,
  TuiTextfield,
  type TuiDialogContext,
} from '@taiga-ui/core';
import { TuiButtonLoading, TuiSegmented } from '@taiga-ui/kit';
import { TuiForm } from '@taiga-ui/layout';
import { injectContext } from '@taiga-ui/polymorpheus';
import type { EnvironmentKind, EnvironmentView } from '../../../core/ipc/config.models';
import {
  ENVIRONMENT_KINDS,
  guessEnvironmentKind,
  kindLabel,
} from '../../../shared/environment-kind';
import { ErrorLink } from '../../../shared/error-link';
import { handleSaveError } from '../../../shared/save-error';
import { uiText } from '../../../shared/ui-text';
import { nameValidator } from '../../project-tree/validators';

export type EnvironmentDialogMode = 'create' | 'edit' | 'duplicate';

export interface EnvironmentDialogData {
  readonly mode: EnvironmentDialogMode;
  /** Named in the "already exists" error. */
  readonly projectName: string;
  readonly initial: Pick<EnvironmentView, 'name' | 'kind'> | null;
  readonly save: (name: string, kind: EnvironmentKind) => Promise<EnvironmentView>;
}

export const ENVIRONMENT_NAME_MAX = 100;

/** Create, edit or duplicate an environment: a name and a kind. */
@Component({
  imports: [
    ErrorLink,
    ReactiveFormsModule,
    TranslocoPipe,
    TuiAutoFocus,
    TuiButton,
    TuiButtonLoading,
    TuiError,
    TuiForm,
    TuiInput,
    TuiNotification,
    TuiSegmented,
    TuiTextfield,
  ],
  selector: 'app-environment-dialog',
  styleUrl: './environment-dialog.scss',
  templateUrl: './environment-dialog.html',
})
export class EnvironmentDialog {
  private readonly alerts = inject(TuiNotificationService);
  protected readonly context =
    injectContext<TuiDialogContext<EnvironmentView | null, EnvironmentDialogData>>();

  protected readonly kinds = ENVIRONMENT_KINDS;
  protected readonly saving = signal(false);
  protected readonly form = inject(NonNullableFormBuilder).group({
    name: [
      this.context.data.initial?.name ?? '',
      nameValidator(() => uiText('environments.dialog.name'), ENVIRONMENT_NAME_MAX),
    ],
    kind: [this.context.data.initial?.kind ?? ('other' as EnvironmentKind)],
  });

  /** A new environment's kind follows the name until the user picks one. */
  private kindTouched = this.context.data.mode !== 'create';

  private readonly kind = toSignal(this.form.controls.kind.valueChanges, {
    initialValue: this.form.controls.kind.value,
  });
  protected readonly production = computed(() => this.kind() === 'production');
  protected readonly submitLabel = computed(
    () => `environments.dialog.submit.${this.context.data.mode}`,
  );

  constructor() {
    this.form.controls.name.valueChanges.subscribe((name) => {
      if (!this.kindTouched) {
        this.form.controls.kind.setValue(guessEnvironmentKind(name));
      }
    });
  }

  protected label(kind: EnvironmentKind): string {
    return kindLabel(kind);
  }

  protected pickKind(): void {
    this.kindTouched = true;
  }

  protected async submit(): Promise<void> {
    this.form.markAllAsTouched();
    if (this.form.invalid || this.saving()) {
      return;
    }
    const name = this.form.controls.name;
    this.saving.set(true);
    try {
      const saved = await this.context.data.save(name.value.trim(), this.form.controls.kind.value);
      this.context.completeWith(saved);
    } catch (err) {
      handleSaveError(
        this.alerts,
        err,
        name,
        'environment',
        'conflict',
        uiText('environments.dialog.nameTaken', { project: this.context.data.projectName }),
      );
    } finally {
      this.saving.set(false);
    }
  }
}
