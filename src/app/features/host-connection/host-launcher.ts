import { computed, inject, Injector, Service } from '@angular/core';
import { NavigationCancel, NavigationEnd, NavigationError, Router } from '@angular/router';
import { filter, firstValueFrom } from 'rxjs';
import { ConfigService } from '../../core/ipc/config';
import type { Host } from '../../core/ipc/config.models';
import { hostTarget, type ConnectionTarget } from '../../core/ipc/connection';
import { SshService } from '../../core/ipc/ssh';
import { connectionTabStatus, terminalTabStatus } from '../workspace/tab-status';
import { tabKey, Workspace, type WorkspaceTab } from '../workspace/workspace';
import { HostConnector } from './host-connector';

/**
 * An environment id, null for none, or undefined for the active environment of the host's
 * project: what every action uses unless it starts from something showing an environment.
 */
export type EnvironmentChoice = string | null | undefined;

/**
 * The single "reach a host" entry point: host page, terminals, files and editor tabs. Callers
 * never touch the workspace or the terminal sessions directly.
 */
@Service()
export class HostLauncher {
  private readonly router = inject(Router);
  private readonly ssh = inject(SshService);
  private readonly config = inject(ConfigService);
  private readonly connector = inject(HostConnector);
  private readonly workspace = inject(Workspace);
  private readonly injector = inject(Injector);

  /** The host page. Resolves false when the navigation did not happen (e.g. kept by a guard). */
  async open(host: Host): Promise<boolean> {
    const url = this.router.serializeUrl(this.router.createUrlTree(['/hosts', host.id]));
    if (this.router.url === url) {
      return true;
    }
    // A double-click: the first click is already navigating there, possibly held by a guard.
    const pending = this.router.currentNavigation();
    if (pending && this.router.serializeUrl(pending.extractedUrl) === url) {
      await firstValueFrom(
        this.router.events.pipe(
          filter(
            (e) =>
              e instanceof NavigationEnd ||
              e instanceof NavigationCancel ||
              e instanceof NavigationError,
          ),
        ),
      );
      return this.router.url === url;
    }
    return (await this.router.navigate(['/hosts', host.id])) !== false;
  }

  /** The connection of `host` in `environment`, the active environment by default. */
  target(host: Host, environment?: EnvironmentChoice): ConnectionTarget {
    const project = host.projectId ? this.config.findProject(host.projectId) : null;
    return environment === undefined
      ? hostTarget(host, project)
      : hostTarget(host, project, environment);
  }

  /** Focus or open: the most recent running terminal, else reopen the last ended one, else a new one. */
  async openTerminal(host: Host, environment?: EnvironmentChoice): Promise<void> {
    const target = this.target(host, environment);
    const env = target.environmentId;
    const running = this.workspace.mostRecent(host.id, env, 'terminal', (t) => this.isRunning(t));
    if (running) {
      await this.workspace.activate(running);
      return;
    }
    if (!(await this.open(host)) || !(await this.ensureConnected(target))) {
      return;
    }
    const ended = this.workspace.mostRecent(host.id, env, 'terminal');
    if (ended?.terminal) {
      await this.workspace.activate(ended);
      const sessions = await this.sessions();
      await sessions.reopen(ended.terminal);
      return;
    }
    await this.addTerminal(target);
  }

  /** Always a new terminal, on the host page unless one of the host's tabs is active. */
  async newTerminal(host: Host, environment?: EnvironmentChoice): Promise<void> {
    if (this.workspace.active()?.hostId !== host.id && !(await this.open(host))) {
      return;
    }
    const target = this.target(host, environment);
    if (await this.ensureConnected(target)) {
      await this.addTerminal(target);
    }
  }

  /** Focus or open the host's Files tab; the remote pane offers Connect when needed. */
  async openFiles(host: Host, environment?: EnvironmentChoice): Promise<void> {
    const target = this.target(host, environment);
    const key = tabKey('files', host.id, target.environmentId);
    const connection = target.connectionId;
    const tab =
      this.workspace.byKey(key) ??
      this.workspace.add({
        key,
        kind: 'files',
        hostId: host.id,
        environmentId: target.environmentId,
        label: 'Files',
        status: computed(() =>
          connectionTabStatus(this.ssh.stateOf(connection), this.ssh.endReasons()[connection]),
        ),
      });
    await this.workspace.activate(tab);
  }

  /** Focus or open an editor tab on a remote file; `size` comes from the listing. */
  async openFile(
    host: Host,
    path: string,
    size: number | null,
    environment?: EnvironmentChoice,
  ): Promise<void> {
    // Lazy: the editor documents stay out of the initial bundle; CodeMirror is a further chunk.
    const { EditorDocs } = await import('../editor/editor-docs');
    await this.injector.get(EditorDocs).open(this.target(host, environment), host, path, size);
  }

  /** Open a remote file in the external editor app; `size` comes from the listing. */
  async openExternal(
    host: Host,
    path: string,
    size: number | null,
    environment?: EnvironmentChoice,
  ): Promise<boolean> {
    const { ExternalOpener } = await import('../external-editor/external-opener');
    return this.injector.get(ExternalOpener).open(this.target(host, environment), host, path, size);
  }

  private isRunning(tab: WorkspaceTab): boolean {
    return !!tab.terminal && tab.terminal.state() !== 'ended';
  }

  private async ensureConnected(target: ConnectionTarget): Promise<boolean> {
    if (this.ssh.stateOf(target.connectionId) === 'connected') {
      return true;
    }
    await this.connector.connect(target);
    return this.ssh.stateOf(target.connectionId) === 'connected';
  }

  private async addTerminal(target: ConnectionTarget): Promise<void> {
    const sessions = await this.sessions();
    const connection = target.connectionId;
    const terminal = await sessions.open(connection);
    if (!terminal) {
      return;
    }
    const tab = this.workspace.add({
      key: tabKey('terminal', target.hostId, target.environmentId, terminal.n),
      kind: 'terminal',
      hostId: target.hostId,
      environmentId: target.environmentId,
      label: `Terminal ${terminal.n}`,
      terminal,
      status: computed(() =>
        terminalTabStatus(terminal.state(), terminal.reason(), this.ssh.endReasons()[connection]),
      ),
      dispose: () => void sessions.close(terminal),
    });
    await this.workspace.activate(tab);
  }

  // Lazy: terminal sessions pull xterm's loader, which stays out of the initial bundle.
  private async sessions() {
    const { TerminalSessions } = await import('../terminal/terminal-sessions');
    return this.injector.get(TerminalSessions);
  }
}
