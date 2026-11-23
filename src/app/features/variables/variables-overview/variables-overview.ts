import { NgTemplateOutlet } from '@angular/common';
import { Component, computed, input, output } from '@angular/core';
import { TranslocoPipe } from '@jsverse/transloco';
import { TuiTable } from '@taiga-ui/addon-table';
import { TuiButton, TuiHint, TuiIcon, TuiLink } from '@taiga-ui/core';
import { TuiBlockStatus } from '@taiga-ui/layout';
import type { EnvironmentView } from '../../../core/ipc/config.models';
import { EnvMarker } from '../../../shared/env-marker/env-marker';
import { uiText } from '../../../shared/ui-text';
import type {
  KindConflict,
  OverviewCell,
  VariableLayer,
  VariablesOverview as Overview,
} from '../../../shared/variable-overview';
import { environmentLayer, type VariablesLayer } from '../../environments/environment-actions';

/** A missing value to add: the name and the layer to add it to. */
export interface OverviewAdd {
  readonly name: string;
  readonly layer: VariablesLayer;
}

/** The Overview layer of a project's Variables tab: what each environment resolves to. */
@Component({
  imports: [
    EnvMarker,
    NgTemplateOutlet,
    TranslocoPipe,
    TuiBlockStatus,
    TuiButton,
    TuiHint,
    TuiIcon,
    TuiLink,
    TuiTable,
  ],
  selector: 'app-variables-overview',
  styleUrl: './variables-overview.scss',
  templateUrl: './variables-overview.html',
})
export class VariablesOverview {
  readonly overview = input.required<Overview>();
  readonly activeEnvironmentId = input<string | null>(null);
  readonly openLayer = output<VariablesLayer>();
  readonly add = output<OverviewAdd>();

  protected readonly environments = computed(() => this.overview().environments);

  protected layerOf(env: EnvironmentView): VariablesLayer {
    return environmentLayer(env.id);
  }

  protected conflictText(conflict: KindConflict): string {
    return uiText('variables.overview.conflict', {
      secret: conflict.secret.map(layerLabel).join(', '),
      plain: conflict.plain.map(layerLabel).join(', '),
    });
  }

  /** The value an inherited cell stands for, shown in its hint. */
  protected inheritedHint(cell: OverviewCell): string | null {
    if (cell.kind !== 'inherited') {
      return null;
    }
    const { variable } = cell;
    if (variable.kind === 'secret') {
      return uiText(variable.hasValue ? 'variables.overview.set' : 'variables.overview.notSet');
    }
    return variable.value ?? '';
  }
}

function layerLabel(layer: VariableLayer): string {
  switch (layer.kind) {
    case 'global':
      return uiText('variables.overview.global');
    case 'project':
      return uiText('variables.overview.project');
    case 'environment':
      return layer.environment.name;
  }
}
