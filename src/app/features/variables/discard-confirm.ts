import type { TuiDialogService } from '@taiga-ui/core';
import { confirmDestructive } from '../../shared/destructive-confirm/confirm-destructive';
import { uiText } from '../../shared/ui-text';

/** "Discard unsaved changes?" before leaving an edited variables layer; true leaves. */
export function confirmDiscard(dialogs: TuiDialogService): Promise<boolean> {
  return confirmDestructive(dialogs, uiText('variables.page.discard.label'), {
    content: uiText('variables.page.discard.content'),
    yes: uiText('variables.page.discard.yes'),
    no: uiText('variables.page.discard.no'),
  });
}
