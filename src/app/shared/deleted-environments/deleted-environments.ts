import { Service, signal } from '@angular/core';
import type { EnvironmentView } from '../../core/ipc/config.models';

export type DeletedEnvironment = Pick<EnvironmentView, 'name' | 'kind'>;

/**
 * Environments deleted while the app runs, by id. Their ended tabs keep naming them, and must not
 * reconnect or save: the same tab would then reach another target under the old scrollback or
 * buffer. In memory only, like the tabs.
 */
@Service()
export class DeletedEnvironments {
  private readonly _all = signal<ReadonlyMap<string, DeletedEnvironment>>(new Map());

  readonly all = this._all.asReadonly();

  add(id: string, env: DeletedEnvironment): void {
    this._all.update((all) => new Map(all).set(id, { name: env.name, kind: env.kind }));
  }

  find(id: string | null | undefined): DeletedEnvironment | null {
    return (id && this._all().get(id)) || null;
  }
}
