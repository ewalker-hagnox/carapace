import { inject, Injector, Service } from '@angular/core';
import { ConfigService } from '../../core/ipc/config';
import { Workspace } from '../workspace/workspace';

/** Focus or open a request tab (spec H2). In the initial bundle; the request tab code is lazy. */
@Service()
export class RequestLauncher {
  private readonly workspace = inject(Workspace);
  private readonly config = inject(ConfigService);
  private readonly injector = inject(Injector);

  /** `focus` false keeps the focus where it is (a single click on a tree row). */
  async open(requestId: string, focus = true): Promise<boolean> {
    const existing = this.workspace.byKey(`request:${requestId}`);
    const node = this.config.findRequest(requestId);
    if (!existing && !node) {
      return false;
    }
    let tab = existing;
    if (!tab && node) {
      const { RequestDocs } = await import('./request-docs');
      tab = this.injector.get(RequestDocs).open(node);
    }
    if (!tab) {
      return false;
    }
    return this.workspace.activate(tab, focus);
  }
}
