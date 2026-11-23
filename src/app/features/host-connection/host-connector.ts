import { inject, Service } from '@angular/core';
import { TranslocoService } from '@jsverse/transloco';
import { TuiNotificationService } from '@taiga-ui/core';
import { PolymorpheusComponent } from '@taiga-ui/polymorpheus';
import { ConfigService } from '../../core/ipc/config';
import type { Host } from '../../core/ipc/config.models';
import type { ConnectionTarget } from '../../core/ipc/connection';
import { IpcError } from '../../core/ipc/ipc-error';
import { type ConnectHandlers, SshService } from '../../core/ipc/ssh';
import type { Credential, HostKeyChanged } from '../../core/ipc/ssh.models';
import type { CredentialDialogData } from '../credential-dialog/credential-dialog';
import { CredentialPrompter } from '../credential-dialog/credential-prompter';
import { HostKeyPrompter } from '../host-key-dialog/host-key-prompter';
import { environmentLayer, EnvironmentActions } from '../environments/environment-actions';
import { findEnvironment } from '../../shared/environment-kind';
import { uiText } from '../../shared/ui-text';
import type { MissingVariablesData } from './missing-variables/missing-variables';
import { missingVariableNames, notifyError } from '../../shared/save-error';

/** A blocking error the user acts on (the link opens the variables): it stays until closed. */
const MISSING_TOAST = { appearance: 'negative', autoClose: 0, closable: true } as const;

interface Subjects {
  readonly address: string;
  readonly keyPath: string;
}

/** Connect/disconnect wired to the host key dialogs and error notifications, shared by the tree and the host page. */
@Service()
export class HostConnector {
  private readonly ssh = inject(SshService);
  private readonly prompter = inject(HostKeyPrompter);
  private readonly credentials = inject(CredentialPrompter);
  private readonly config = inject(ConfigService);
  private readonly alerts = inject(TuiNotificationService);
  private readonly transloco = inject(TranslocoService);
  private readonly environments = inject(EnvironmentActions);

  async connect(target: ConnectionTarget): Promise<void> {
    const handlers: ConnectHandlers = {
      decide: (prompt) => this.prompter.ask(prompt),
      changed: (event) => void this.handleChangedKey(target.connectionId, event),
    };
    let credential: Credential | null = null;
    for (;;) {
      try {
        await (credential
          ? this.ssh.connect(target, handlers, credential)
          : this.ssh.connect(target, handlers));
        return;
      } catch (err) {
        const prompt = await this.credentialPrompt(target, err);
        if (!prompt) {
          if (!(err instanceof IpcError && err.code === 'host_key_changed')) {
            void this.notifyConnectError(target, err);
          }
          return;
        }
        credential = await this.credentials.ask(prompt.label, prompt.data);
        if (!credential) {
          return;
        }
      }
    }
  }

  private async notifyConnectError(target: ConnectionTarget, err: unknown): Promise<void> {
    const missing = missingVariableNames(err);
    const project = target.projectId ? this.config.findProject(target.projectId) : null;
    if (missing && project) {
      await this.notifyMissing(project.id, findEnvironment(project, target.environmentId), missing);
      return;
    }
    if (missing) {
      const label = this.transloco.translate('hostConnection.missingVariables');
      const body = this.transloco.translate('common.error.missingVariables', missing);
      this.alerts.open(body, { label, ...MISSING_TOAST }).subscribe();
      return;
    }
    const generic = err instanceof IpcError && err.code === 'missing_variables';
    notifyError(
      this.alerts,
      err,
      this.transloco.translate(
        generic ? 'hostConnection.missingVariables' : 'hostConnection.connectionFailed',
      ),
    );
  }

  /** The toast links to the layer the variables are missing from, with them ready to add. */
  private async notifyMissing(
    projectId: string,
    environment: { id: string; name: string } | null,
    missing: { names: string; count: number },
  ): Promise<void> {
    const names = missing.names.split(',').map((name) => name.trim());
    const env = environment?.name;
    const data: MissingVariablesData = {
      text: env
        ? uiText('environments.missing.bodyIn', { ...missing, env })
        : this.transloco.translate('common.error.missingVariables', missing),
      link: env
        ? uiText('environments.missing.openIn', { env })
        : uiText('environments.missing.openProject'),
      open: () =>
        void this.environments.openVariables(
          projectId,
          environment ? environmentLayer(environment.id) : 'project',
          names,
        ),
    };
    const { MissingVariables } = await import('./missing-variables/missing-variables');
    this.alerts
      .open(new PolymorpheusComponent(MissingVariables), {
        label: env
          ? uiText('environments.missing.titleIn', { env })
          : this.transloco.translate('hostConnection.missingVariables'),
        ...MISSING_TOAST,
        data,
      })
      .subscribe();
  }

  async disconnect(connectionId: string): Promise<void> {
    try {
      await this.ssh.disconnect(connectionId);
    } catch (err) {
      notifyError(this.alerts, err, this.transloco.translate('hostConnection.disconnectFailed'));
    }
  }

  private async credentialPrompt(
    target: ConnectionTarget,
    err: unknown,
  ): Promise<{ label: string; data: CredentialDialogData } | null> {
    const host = this.config.findHost(target.hostId)?.host;
    if (!host || !(err instanceof IpcError) || host.auth.kind === 'agent') {
      return null;
    }
    if (host.auth.kind === 'password') {
      if (err.code !== 'secret_required' && err.code !== 'auth_failed') {
        return null;
      }
      const { address } = await this.subjects(target, host);
      const error =
        err.code === 'auth_failed'
          ? this.transloco.translate('credentialDialog.error.rejected')
          : null;
      const label = this.transloco.translate('credentialDialog.title.password');
      return { label, data: { kind: 'password', subject: address, error } };
    }
    if (err.code !== 'secret_required' && err.code !== 'invalid_passphrase') {
      return null;
    }
    const { keyPath } = await this.subjects(target, host);
    const error =
      err.code === 'invalid_passphrase'
        ? this.transloco.translate('credentialDialog.error.wrongPassphrase')
        : null;
    const label = this.transloco.translate('credentialDialog.title.passphrase');
    return { label, data: { kind: 'passphrase', subject: keyPath, error } };
  }

  /** What the secret unlocks, resolved by the backend; the templates if that fails. */
  private async subjects(target: ConnectionTarget, host: Host): Promise<Subjects> {
    const keyPath = host.auth.kind === 'key' ? host.auth.keyPath : '';
    try {
      const r = await this.config.resolveHost(target.hostId, target.environmentId);
      const address = `${r.username ?? host.username}@${r.hostname ?? host.hostname}:${r.port ?? host.port}`;
      return { address, keyPath: r.keyPath ?? keyPath };
    } catch {
      return { address: `${host.username}@${host.hostname}:${host.port}`, keyPath };
    }
  }

  private async handleChangedKey(connectionId: string, event: HostKeyChanged): Promise<void> {
    try {
      if (await this.prompter.confirmReplace(event)) {
        await this.ssh.replaceHostKey(connectionId, event.fingerprint);
        this.alerts
          .open(this.transloco.translate('hostConnection.keyReplacedText'), {
            label: this.transloco.translate('hostConnection.keyReplaced'),
            appearance: 'warning',
          })
          .subscribe();
      }
    } catch (err) {
      notifyError(this.alerts, err, this.transloco.translate('hostConnection.keyNotReplaced'));
    }
  }
}
