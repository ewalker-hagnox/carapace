import { Component, computed, inject, viewChild } from '@angular/core';
import { TranslocoPipe } from '@jsverse/transloco';
import { TuiDialogService, TuiTitle } from '@taiga-ui/core';
import { TuiHeader } from '@taiga-ui/layout';
import { ConfigService } from '../../../core/ipc/config';
import type { VariableScope } from '../../../core/ipc/config.models';
import { monoParts } from '../../project-tree/text-parts';
import { confirmDiscard } from '../discard-confirm';
import type { LeaveGuarded } from '../unsaved-changes-guard';
import { VariablesEditor } from '../variables-editor/variables-editor';

/** `/variables`: the global variables. A project's layers live in its dashboard tab. */
@Component({
  imports: [TranslocoPipe, TuiHeader, TuiTitle, VariablesEditor],
  selector: 'app-variables-page',
  styleUrl: './variables-page.scss',
  templateUrl: './variables-page.html',
})
export class VariablesPage implements LeaveGuarded {
  private readonly config = inject(ConfigService);
  private readonly dialogs = inject(TuiDialogService);

  private readonly editor = viewChild(VariablesEditor);
  /** "Host fields use them as ${name}." and what can override them. */
  protected readonly description = computed(() =>
    monoParts('variables.page.globalOverride', { example: '${name}' }),
  );
  protected readonly scope: VariableScope = { kind: 'global' };
  protected readonly variables = this.config.variables;

  async canLeave(): Promise<boolean> {
    return !this.editor()?.dirty() || confirmDiscard(this.dialogs);
  }
}
