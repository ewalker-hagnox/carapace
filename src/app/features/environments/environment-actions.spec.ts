import { signal } from '@angular/core';
import { TestBed } from '@angular/core/testing';
import { Router } from '@angular/router';
import { TuiDialogService, TuiNotificationService } from '@taiga-ui/core';
import { from, of } from 'rxjs';
import { ConfigService } from '../../core/ipc/config';
import { environment, project } from '../../core/ipc/config.fixture';
import type { EnvironmentKind } from '../../core/ipc/config.models';
import { EditedFiles } from '../../core/ipc/edited-files';
import { type EditedFile, ExternalEditsIpc } from '../../core/ipc/external-edits';
import { editedFile } from '../../core/ipc/external-edits.fixture';
import { IpcError } from '../../core/ipc/ipc-error';
import { SshService } from '../../core/ipc/ssh';
import { fakeSsh } from '../../core/ipc/ssh.fixture';
import type { ConnectionState, EndReason } from '../../core/ipc/ssh.models';
import { DeletedEnvironments } from '../../shared/deleted-environments/deleted-environments';
import type { EnvironmentDialogData } from './environment-dialog/environment-dialog';
import { EnvironmentActions, environmentLayer } from './environment-actions';

interface Opened {
  readonly label: string;
  readonly data: EnvironmentDialogData & { content?: string };
}

describe('EnvironmentActions', () => {
  const prod = environment('e1', 'Prod', 'production', [
    { name: 'a', kind: 'plain', value: '1', hasValue: true },
    { name: 'b', kind: 'secret', value: null, hasValue: true },
  ]);
  const shop = project('p1', 'Shop', { environments: [prod], activeEnvironmentId: null });
  const states = signal<Record<string, ConnectionState>>({});
  const endReasons = signal<Record<string, EndReason>>({});
  let affected: EditedFile[] = [];
  const external = { affected: vi.fn(() => Promise.resolve(affected)) };
  const editedList = signal<EditedFile[]>([]);
  const edited = { files: editedList, remove: vi.fn() };
  const config = {
    createEnvironment: vi.fn((_: string, name: string, kind: EnvironmentKind) =>
      Promise.resolve(environment('e9', name, kind)),
    ),
    updateEnvironment: vi.fn(),
    duplicateEnvironment: vi.fn((_: string, __: string, name: string, kind: EnvironmentKind) =>
      Promise.resolve(environment('e8', name, kind)),
    ),
    deleteEnvironment: vi.fn(() => Promise.resolve()),
    setActiveEnvironment: vi.fn(() => Promise.resolve()),
  };
  /** What the next dialog resolves to: run the dialog's save, or answer a confirm. */
  let answer: (opened: Opened) => Promise<unknown>;
  const dialogs = { open: vi.fn((_: unknown, options: Opened) => from(answer(options))) };
  const alerts = { open: vi.fn(() => of(undefined)) };
  const router = { navigate: vi.fn(() => Promise.resolve(true)) };
  let actions: EnvironmentActions;
  const opened = (i = 0) => dialogs.open.mock.calls[i][1];

  beforeEach(() => {
    vi.clearAllMocks();
    states.set({});
    endReasons.set({});
    affected = [];
    editedList.set([]);
    answer = (o) => o.data.save('Staging', 'staging');
    TestBed.configureTestingModule({
      providers: [
        { provide: ConfigService, useValue: config },
        { provide: SshService, useValue: fakeSsh(states, endReasons) },
        { provide: ExternalEditsIpc, useValue: external },
        { provide: EditedFiles, useValue: edited },
        { provide: TuiDialogService, useValue: dialogs },
        { provide: TuiNotificationService, useValue: alerts },
        { provide: Router, useValue: router },
      ],
    });
    actions = TestBed.inject(EnvironmentActions);
  });

  it('creates an environment and opens its variables, without making it active', async () => {
    const created = await actions.create(shop);
    expect(opened().label).toBe('New environment');
    expect(opened().data).toMatchObject({ mode: 'create', projectName: 'Shop', initial: null });
    expect(config.createEnvironment).toHaveBeenCalledWith('p1', 'Staging', 'staging');
    expect(created?.id).toBe('e9');
    expect(router.navigate).toHaveBeenCalledWith(['/projects', 'p1', 'variables'], {
      queryParams: { layer: 'env:e9', add: null },
    });
    expect(config.setActiveEnvironment).not.toHaveBeenCalled();
    expect(actions.opened()).toEqual({
      environmentId: 'e9',
      focusAdd: true,
      secretsNotCopied: false,
    });
  });

  it('does nothing more when the dialog is cancelled', async () => {
    answer = () => Promise.resolve(null);
    expect(await actions.create(shop)).toBeNull();
    expect(router.navigate).not.toHaveBeenCalled();
  });

  it('duplicates under a copy name, keeping the kind', async () => {
    answer = (o) => o.data.save(o.data.initial!.name, o.data.initial!.kind);
    await actions.duplicate(shop, prod);
    expect(opened().label).toBe('Duplicate Prod');
    expect(config.duplicateEnvironment).toHaveBeenCalledWith('p1', 'e1', 'Prod copy', 'production');
    expect(router.navigate).toHaveBeenCalledWith(['/projects', 'p1', 'variables'], {
      queryParams: { layer: environmentLayer('e8'), add: null },
    });
    expect(actions.opened()).toEqual({
      environmentId: 'e8',
      focusAdd: false,
      secretsNotCopied: true,
    });
  });

  it('confirms a delete, naming the variables and the open connections it closes', async () => {
    states.set({ 'h1:e1': 'connected', 'h2:e1': 'connected', h3: 'connected' });
    answer = () => Promise.resolve(true);
    expect(await actions.delete(shop, prod)).toBe(true);
    expect(opened().label).toBe('Delete environment?');
    expect(opened().data.content).toBe(
      '“Prod” and its 2 variables will be deleted, with its secret values and the passwords saved' +
        ' for it. 2 open connections use it: they are closed.',
    );
    expect(config.deleteEnvironment).toHaveBeenCalledWith('p1', 'e1');
  });

  it('ends the connections of a deleted environment as a Disconnect, and only those', async () => {
    states.set({ 'h1:e1': 'connected', 'h1:e2': 'connected', h1: 'connected' });
    answer = () => Promise.resolve(true);
    await actions.delete(shop, prod);
    expect(states()).toEqual({ 'h1:e1': 'idle', 'h1:e2': 'connected', h1: 'connected' });
    expect(endReasons()).toEqual({ 'h1:e1': 'user' });
  });

  it('remembers a deleted environment so its ended tabs keep naming it', async () => {
    answer = () => Promise.resolve(true);
    await actions.delete(shop, prod);
    expect(TestBed.inject(DeletedEnvironments).find('e1')).toEqual({
      name: 'Prod',
      kind: 'production',
    });
  });

  it('lists the files open in an external editor under the environment in the confirm', async () => {
    affected = [
      editedFile('f1', 'h1', '/etc/nginx.conf', { environmentId: 'e1', notUploaded: true }),
      editedFile('f2', 'h2', '/srv/app.env', { environmentId: 'e1' }),
    ];
    editedList.set([...affected, editedFile('f3', 'h1', '/srv/other', { environmentId: 'e2' })]);
    answer = () => Promise.resolve(true);
    await actions.delete(shop, prod);
    expect(external.affected).toHaveBeenCalledWith({ kind: 'environment', id: 'e1' });
    expect(opened().data.content).toBe(
      '“Prod” and its 2 variables will be deleted, with its secret values and the passwords saved' +
        ' for it. 2 files open in an external editor will stop syncing. Changes not uploaded in' +
        ' nginx.conf will be lost.',
    );
    expect(edited.remove).toHaveBeenCalledWith(['f1', 'f2']);
  });

  it('confirms without the external editor line when its query fails', async () => {
    external.affected.mockRejectedValueOnce(new IpcError('io', 'gone'));
    answer = () => Promise.resolve(false);
    await actions.delete(shop, prod);
    expect(opened().data.content).toBe(
      '“Prod” and its 2 variables will be deleted, with its secret values and the passwords saved' +
        ' for it.',
    );
  });

  it('keeps the environment when the delete is declined, and reports a failed one', async () => {
    answer = () => Promise.resolve(false);
    expect(await actions.delete(shop, prod)).toBe(false);
    expect(config.deleteEnvironment).not.toHaveBeenCalled();
    answer = () => Promise.resolve(true);
    config.deleteEnvironment.mockRejectedValueOnce(new IpcError('io', 'disk full'));
    states.set({ 'h1:e1': 'connected' });
    expect(await actions.delete(shop, prod)).toBe(false);
    expect(alerts.open).toHaveBeenCalledWith(
      expect.any(String),
      expect.objectContaining({ label: 'Environment not deleted' }),
    );
    expect(states()['h1:e1']).toBe('connected');
    expect(edited.remove).not.toHaveBeenCalled();
    expect(TestBed.inject(DeletedEnvironments).find('e1')).toBeNull();
  });

  it('makes an environment active, with a toast when it was not saved', async () => {
    expect(await actions.makeActive(shop, 'e1')).toBe(true);
    expect(config.setActiveEnvironment).toHaveBeenCalledWith('p1', 'e1');
    config.setActiveEnvironment.mockRejectedValueOnce(new IpcError('io', 'disk full'));
    expect(await actions.makeActive(shop, 'e1')).toBe(false);
    expect(alerts.open).toHaveBeenCalledWith(
      expect.any(String),
      expect.objectContaining({ label: 'Environment not changed' }),
    );
    config.setActiveEnvironment.mockClear();
    expect(await actions.makeActive(shop, null)).toBe(true);
    expect(config.setActiveEnvironment).not.toHaveBeenCalled();
  });

  it('opens a layer of the Variables tab with the names to add', async () => {
    await actions.openVariables('p1', 'project', ['a', 'b']);
    expect(router.navigate).toHaveBeenCalledWith(['/projects', 'p1', 'variables'], {
      queryParams: { layer: 'project', add: 'a,b' },
    });
  });
});
