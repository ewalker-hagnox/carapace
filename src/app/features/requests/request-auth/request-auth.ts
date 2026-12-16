import { Component, computed, DestroyRef, effect, inject, input, untracked } from '@angular/core';
import { FormControl, ReactiveFormsModule } from '@angular/forms';
import { TranslocoPipe } from '@jsverse/transloco';
import { type TuiStringHandler } from '@taiga-ui/cdk';
import { TuiDataList, TuiIcon, TuiInput, TuiLabel, TuiTextfield, TuiTitle } from '@taiga-ui/core';
import { TuiChevron, TuiSegmented, TuiSelect, TuiTooltip } from '@taiga-ui/kit';
import { ConfigService } from '../../../core/ipc/config';
import type { RequestAuthKind } from '../../../core/ipc/config.models';
import { secretVariableLocations } from '../../../shared/variable-overview';
import { uiText } from '../../../shared/ui-text';
import type { RequestDoc } from '../request-doc';

const AUTH_KINDS: readonly RequestAuthKind[] = ['none', 'basic', 'bearer'];

function reference(name: string): string {
  return '${' + name + '}';
}

/**
 * The Auth section. Secret fields pick a `${name}` of a secret variable, as the host dialog does:
 * no value is ever typed or held here.
 */
@Component({
  imports: [
    ReactiveFormsModule,
    TranslocoPipe,
    TuiChevron,
    TuiDataList,
    TuiIcon,
    TuiInput,
    TuiLabel,
    TuiSegmented,
    TuiSelect,
    TuiTextfield,
    TuiTitle,
    TuiTooltip,
  ],
  selector: 'app-request-auth',
  styleUrl: './request-auth.scss',
  templateUrl: './request-auth.html',
})
export class RequestAuth {
  private readonly config = inject(ConfigService);

  readonly doc = input.required<RequestDoc>();

  protected readonly kinds = AUTH_KINDS;
  protected readonly auth = computed(() => this.doc().draft().auth);
  protected readonly kindIndex = computed(() => AUTH_KINDS.indexOf(this.auth().kind));
  protected readonly secret = new FormControl<string | null>(null);
  protected readonly pickLabel: TuiStringHandler<string | null> = (value) =>
    value || uiText('requests.auth.pick');

  private readonly current = computed(() => {
    const auth = this.auth();
    return auth.kind === 'basic' ? auth.password : auth.kind === 'bearer' ? auth.token : null;
  });
  /** Only a picked `${name}` is mono; the placeholder keeps the body font. */
  protected readonly secretPicked = computed(() => this.current());
  private readonly locations = computed(() =>
    secretVariableLocations(this.config.variables(), this.doc().project()),
  );
  /** Every secret visible from the request's scope, plus the current one so a stale pick shows. */
  protected readonly references = computed(() => {
    const refs = this.locations().map((l) => reference(l.name));
    const current = this.current();
    if (current && !refs.includes(current)) {
      refs.push(current);
    }
    return refs;
  });
  /** "Global, Dev, Prod": where each offered secret is defined; nothing at Home. */
  protected readonly where = computed(() => {
    const where = new Map<string, string>();
    if (!this.doc().project()) {
      return where;
    }
    for (const location of this.locations()) {
      where.set(
        reference(location.name),
        [
          ...(location.global ? [uiText('variables.overview.global')] : []),
          ...(location.project ? [uiText('variables.overview.project')] : []),
          ...location.environments.map((e) => e.name),
        ].join(', '),
      );
    }
    return where;
  });

  constructor() {
    effect(() => {
      const current = this.current();
      untracked(() => {
        if (this.secret.value !== current) {
          this.secret.setValue(current, { emitEvent: false });
        }
      });
    });
    const sub = this.secret.valueChanges.subscribe((value) => {
      const auth = this.auth();
      if (auth.kind === 'basic') {
        this.doc().setAuth({ ...auth, password: value });
      } else if (auth.kind === 'bearer') {
        this.doc().setAuth({ kind: 'bearer', token: value });
      }
    });
    inject(DestroyRef).onDestroy(() => sub.unsubscribe());
  }

  protected optionId(ref: string): string {
    return `req-secret-option-${ref.slice(2, -1)}`;
  }

  /** The picked secret follows a switch between Basic and Bearer. */
  protected setKind(kind: RequestAuthKind): void {
    if (this.auth().kind === kind) {
      return;
    }
    const secret = this.current();
    if (kind === 'basic') {
      this.doc().setAuth({ kind, username: '', password: secret });
    } else if (kind === 'bearer') {
      this.doc().setAuth({ kind, token: secret });
    } else {
      this.doc().setAuth({ kind: 'none' });
    }
  }

  protected setUsername(username: string): void {
    const auth = this.auth();
    if (auth.kind === 'basic') {
      this.doc().setAuth({ ...auth, username });
    }
  }
}
