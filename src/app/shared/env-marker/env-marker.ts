import { Component, computed, input } from '@angular/core';
import { TuiHint } from '@taiga-ui/core';
import { TuiBadge, TuiFade } from '@taiga-ui/kit';
import type { EnvironmentView } from '../../core/ipc/config.models';
import { environmentAppearance, environmentIcon, environmentLabel } from '../environment-kind';
import { uiText } from '../ui-text';

/** The environment's name in a badge coloured by kind; production adds a shield. */
@Component({
  imports: [TuiBadge, TuiFade, TuiHint],
  selector: 'app-env-marker',
  styleUrl: './env-marker.scss',
  templateUrl: './env-marker.html',
})
export class EnvMarker {
  readonly environment = input.required<Pick<EnvironmentView, 'name' | 'kind'>>();
  /** 8rem instead of 12rem: tabs, cards and chips. */
  readonly compact = input(false);
  /** Off where the surrounding element already names the environment in its own hint. */
  readonly hint = input(true);
  /** A deleted environment, still named by its ended tabs: neutral, without the kind's colour. */
  readonly deleted = input(false);
  readonly size = input<'s' | 'm' | 'l'>('s');

  protected readonly appearance = computed(() =>
    this.deleted() ? 'neutral' : environmentAppearance(this.environment().kind),
  );
  protected readonly icon = computed(() =>
    this.deleted() ? '' : environmentIcon(this.environment().kind),
  );
  protected readonly label = computed(() =>
    this.deleted()
      ? uiText('environments.marker.deleted', { name: this.environment().name })
      : environmentLabel(this.environment()),
  );
}
