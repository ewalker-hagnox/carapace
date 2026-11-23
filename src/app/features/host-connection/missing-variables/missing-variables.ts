import { Component } from '@angular/core';
import { type TuiPortalContext } from '@taiga-ui/cdk';
import { TuiLink, type TuiNotificationOptions } from '@taiga-ui/core';
import { injectContext } from '@taiga-ui/polymorpheus';

export interface MissingVariablesData {
  readonly text: string;
  /** "Open Prod variables" / "Open project variables". */
  readonly link: string;
  readonly open: () => void;
}

/** Connect toast for undefined variables, with a link to the layer to fix them in. */
@Component({
  imports: [TuiLink],
  selector: 'app-missing-variables',
  styleUrl: './missing-variables.scss',
  templateUrl: './missing-variables.html',
})
export class MissingVariables {
  protected readonly context =
    injectContext<TuiPortalContext<TuiNotificationOptions<MissingVariablesData>, void>>();

  protected open(): void {
    this.context.data.open();
    this.context.$implicit.complete();
  }
}
