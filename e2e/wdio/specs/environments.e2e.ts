import { readFileSync, rmSync, writeFileSync } from 'node:fs';
import { resolve } from 'node:path';
import { screenshotThemes, shotWithMenu } from '../helpers/screenshot';
import {
  addPlainVariables,
  byId,
  clickId,
  confirmDelete,
  createHost,
  createProject,
  currentScope,
  deleteNode,
  enterProject,
  openProjectVariables,
  saveVariables,
  textOf,
  tid,
  typeInto,
  waitActiveTab,
  waitForApp,
  waitGone,
} from '../helpers/ui';

/**
 * Runs on the import/export driver: its pickers return `E2E_PICKED_FILE`, which the round trip
 * reads after the export and gives back to the import.
 */
const PICKED = process.env['E2E_PICKED_FILE'] ?? '';

const shot = async (name: string) => console.log('screenshots', await screenshotThemes(name));

const PROJECT = 'Shop';
const keyPath = resolve(__dirname, '..', '..', '.work', 'id_ed25519');
const API = { name: 'api', hostname: '${host}', port: '${port}', username: '${user}', keyPath };
const DB = { name: 'db', hostname: '${db_host}', port: '${port}', username: '${user}', keyPath };

interface FileVariable {
  name: string;
  kind: string;
  value?: string;
}
interface FileEnvironment {
  name: string;
  kind: string;
  variables: FileVariable[];
}
interface FileProject {
  name: string;
  environments?: FileEnvironment[];
}

const readPicked = (): { projects: FileProject[] } => JSON.parse(readFileSync(PICKED, 'utf8'));

const varNames = () =>
  browser.execute(() =>
    [...document.querySelectorAll<HTMLInputElement>('[data-testid^="var-name-"]')].map(
      (i) => i.value,
    ),
  );

async function waitText(id: string, text: string, timeout = 10000): Promise<void> {
  await browser.waitUntil(async () => (await textOf(id).catch(() => '')).includes(text), {
    timeout,
    timeoutMsg: `${id} never showed "${text}"`,
  });
}

async function waitToast(text: string): Promise<void> {
  await $(`(//tui-root//*[contains(normalize-space(), "${text}")])[last()]`).waitForExist({
    timeout: 15000,
    timeoutMsg: `no toast "${text}"`,
  });
}

const kindChecked = (kind: string) =>
  browser.execute(
    (sel: string) => document.querySelector<HTMLInputElement>(`${sel} input`)?.checked ?? false,
    tid(`env-kind-${kind}`),
  );

/** Types the name in the open environment dialog and checks the kind it prefilled. */
async function fillEnvironment(name: string, kind: string): Promise<void> {
  await typeInto('env-name', name);
  await browser.waitUntil(() => kindChecked(kind), {
    timeout: 5000,
    timeoutMsg: `the kind ${kind} was not prefilled for ${name}`,
  });
}

async function saveEnvironment(): Promise<void> {
  await clickId('dialog-save');
  await waitGone('env-name');
}

/** The header selector; a closing menu stays in the DOM during its animation. */
async function selectEnvironment(name: string | null): Promise<void> {
  await waitGone('env-option-new');
  await clickId('env-select');
  await clickId(name ? `env-option-${name}` : 'env-option-none');
  await waitGone('env-option-new');
  await waitText('env-select', name ?? 'No environment');
}

async function showHosts(): Promise<void> {
  await enterProject(PROJECT);
  if (!(await byId('project-home').isExisting())) await clickId('crumb-project');
  await clickId('project-tab-hosts');
  await byId('card-host-api').waitForDisplayed({ timeout: 10000 });
}

async function showVariables(): Promise<void> {
  await enterProject(PROJECT);
  if (!(await byId('project-home').isExisting())) await clickId('crumb-project');
  await clickId('project-tab-variables');
  // Overview exists only once the project has an environment; "+" is always there.
  await byId('vars-env-add').waitForDisplayed({ timeout: 10000 });
}

async function openLayer(name: string): Promise<void> {
  await clickId(`vars-scope-env-${name}`);
  await byId('vars-env-menu').waitForDisplayed({ timeout: 10000 });
  await byId('vars-add').waitForDisplayed({ timeout: 10000 });
}

async function envMenu(option: string): Promise<void> {
  await clickId('vars-env-menu');
  await clickId(option);
}

async function acceptHostKeyIfAsked(outcome: () => Promise<boolean>): Promise<void> {
  await browser.waitUntil(
    async () => {
      if (await byId('host-key-accept').isExisting()) {
        await clickId('host-key-accept');
        await waitGone('host-key-accept');
      }
      return outcome();
    },
    { timeout: 30000, timeoutMsg: 'neither a host key prompt nor an outcome appeared' },
  );
}

const cardStatus = async (name: string) => (await textOf(`card-status-${name}`)).trim();

const markerOf = (tab: string) =>
  browser.execute(
    (sel: string) =>
      document.querySelector(`${sel} [data-testid="env-marker"]`)?.getAttribute('data-kind') ??
      null,
    tid(tab),
  );

const deletedMarkerOf = (tab: string) =>
  browser.execute(
    (sel: string) =>
      document.querySelector(`${sel} [data-testid="env-marker"]`)?.getAttribute('data-deleted') ===
      'true',
    tid(tab),
  );

const tabState = (tab: string) =>
  browser.execute(
    (sel: string) =>
      document.querySelector(`${sel} [data-testid="tab-status"]`)?.getAttribute('data-state') ??
      null,
    tid(tab),
  );

describe('environments', () => {
  before(waitForApp);

  after(() => {
    if (PICKED) rmSync(PICKED, { force: true });
  });

  it('builds a project whose hosts resolve from project variables', async () => {
    await createProject(PROJECT);
    await openProjectVariables(PROJECT);
    // The project port is wrong on purpose: only the environments reach the sshd.
    await addPlainVariables([
      { name: 'host', value: '127.0.0.1' },
      { name: 'port', value: '1' },
      { name: 'user', value: 'carapace' },
    ]);
    await saveVariables();
    await createHost(PROJECT, API);
    await createHost(PROJECT, DB);
    await showHosts();
    await expect(byId('card-address-api')).toHaveText('carapace@127.0.0.1:1');
    // No environment yet: the header has no selector.
    await expect(byId('env-select')).not.toExist();
  });

  it('creates Dev from the Variables tab, the kind prefilled from the name', async () => {
    await showVariables();
    await clickId('vars-env-add');
    await fillEnvironment('Dev', 'development');
    await shot('env-01-create-dialog');
    await saveEnvironment();
    await byId('vars-env-menu').waitForDisplayed({ timeout: 10000 });
    await addPlainVariables([
      { name: 'port', value: '2223' },
      { name: 'db_host', value: '127.0.0.1' },
    ]);
    await saveVariables();
    // Creating never changes the active environment.
    await waitText('env-select', 'No environment');
  });

  it('creates Prod from the header selector, with a secret variable without value', async () => {
    await waitGone('env-option-new');
    await clickId('env-select');
    await clickId('env-option-new');
    await fillEnvironment('Prod', 'production');
    await shot('env-02-create-production');
    await saveEnvironment();
    await byId('vars-env-menu').waitForDisplayed({ timeout: 10000 });
    await addPlainVariables([{ name: 'port', value: '2223' }]);
    const index = (await varNames()).length;
    await clickId('vars-add');
    await typeInto(`var-name-${index}`, 'prod_pw');
    await clickId(`var-kind-${index}`);
    await clickId('var-kind-option-secret');
    await expect(byId(`var-status-${index}`)).toHaveAttribute('aria-label', 'Not set');
    await saveVariables();
    expect(await varNames()).toEqual(['port', 'prod_pw']);
    await expect(byId('vars-scope-env-Prod').$(tid('env-marker'))).toHaveAttribute(
      'data-kind',
      'production',
    );
  });

  it('shows what each environment resolves to, with Missing and Add', async () => {
    await clickId('vars-layer-overview');
    await byId('vars-overview').waitForDisplayed({ timeout: 10000 });
    await expect(byId('vars-overview-port-Dev')).toHaveText('2223');
    await expect(byId('vars-overview-host-Prod')).toHaveText(expect.stringContaining('project'));
    await expect(byId('vars-overview-db_host-Prod')).toHaveText(expect.stringContaining('Missing'));
    await shot('env-03-overview');
    await clickId('vars-overview-add-db_host-Prod');
    await byId('vars-env-menu').waitForDisplayed({ timeout: 10000 });
    await browser.waitUntil(async () => (await varNames()).includes('db_host'), {
      timeout: 10000,
      timeoutMsg: 'Add did not append db_host to Prod',
    });
    await clickId('vars-cancel');
    await browser.waitUntil(async () => !(await varNames()).includes('db_host'), {
      timeout: 10000,
      timeoutMsg: 'Cancel kept the new row',
    });
  });

  it('switches the environment from the header, and the host cards follow', async () => {
    await shotWithMenu('env-04-selector', 'env-select', 'env-option-Prod');
    await selectEnvironment('Dev');
    await showHosts();
    // Dev overrides the project port.
    await waitText('card-address-api', 'carapace@127.0.0.1:2223');
    await selectEnvironment('Prod');
    await waitText('card-address-db', 'Missing in Prod: db_host');
    await shot('env-05-cards-prod');
  });

  it('connects the same host under Dev, then Prod, in two marked tabs', async () => {
    await selectEnvironment('Dev');
    await clickId('card-connect-api');
    await acceptHostKeyIfAsked(async () => (await cardStatus('api')) === 'Connected');
    await clickId('card-terminal-api');
    await waitActiveTab('tab-api@Dev-terminal-1');
    expect(await markerOf('tab-api@Dev-terminal-1')).toBe('development');

    await selectEnvironment('Prod');
    await showHosts();
    await browser.waitUntil(async () => (await cardStatus('api')).includes('Not connected'), {
      timeout: 10000,
      timeoutMsg: 'the Prod card still reads the Dev connection',
    });
    await expect(byId('card-also-api-Dev')).toBeDisplayed();
    await clickId('card-connect-api');
    await acceptHostKeyIfAsked(async () => (await cardStatus('api')) === 'Connected');
    await clickId('card-terminal-api');
    await waitActiveTab('tab-api@Prod-terminal-1');
    expect(await markerOf('tab-api@Prod-terminal-1')).toBe('production');
    await expect(byId('tab-api@Dev-terminal-1')).toExist();
    await showHosts();
    await expect(byId('card-also-api-Dev')).toHaveText(expect.stringContaining('Dev'));
    await shot('env-06-two-environments');
  });

  it('refuses to connect with a variable missing in Prod and links to its layer', async () => {
    await clickId('card-connect-db');
    await waitToast('Missing variables in Prod');
    // A blocking error with its next step: it must outlast Taiga's default auto-close.
    await browser.pause(6000);
    await expect(byId('missing-variables-open')).toBeDisplayed();
    await shot('env-07-missing-toast');
    await clickId('missing-variables-open');
    await byId('vars-env-menu').waitForDisplayed({ timeout: 10000 });
    await browser.waitUntil(async () => (await varNames()).includes('db_host'), {
      timeout: 10000,
      timeoutMsg: 'the toast link did not add db_host to Prod',
    });
    await expect(byId('vars-scope-env-Prod')).toHaveElementClass('_active');
    await clickId('vars-cancel');
  });

  it('duplicates Prod, secret variables by name only', async () => {
    await openLayer('Prod');
    await envMenu('vars-env-duplicate');
    await byId('env-name').waitForDisplayed({ timeout: 10000 });
    expect(await byId('env-name').getValue()).toBe('Prod copy');
    expect(await kindChecked('production')).toBe(true);
    await saveEnvironment();
    await byId('vars-dup-secrets').waitForDisplayed({ timeout: 10000 });
    await expect(byId('vars-scope-env-Prod copy')).toHaveElementClass('_active');
    expect(await varNames()).toEqual(['port', 'prod_pw']);
    await expect(byId('var-status-1')).toHaveAttribute('aria-label', 'Not set');
    await shot('env-08-duplicated');
  });

  it('deletes Prod with its open connection: the tab ends, Dev stays connected', async () => {
    await openLayer('Prod');
    await envMenu('vars-env-delete');
    const dialog = $('tui-dialog');
    await browser.waitUntil(async () => (await dialog.getText()).includes('open connection'), {
      timeout: 10000,
      timeoutMsg: 'the delete confirm never named the open connection',
    });
    expect(await dialog.getText()).toContain('1 open connection uses it: it is closed.');
    await shot('env-09-delete-confirm');
    await confirmDelete();
    await waitText('env-select', 'No environment');
    // The tab of the deleted environment keeps its place and its key, ended, still naming Prod
    // with a neutral marker; it never reconnects under Prod's scrollback.
    const prodTab = 'tab-api@Prod-terminal-1';
    await browser.waitUntil(async () => (await tabState(prodTab)) === 'ended', {
      timeout: 15000,
      timeoutMsg: 'the Prod tab did not end',
    });
    expect(await deletedMarkerOf(prodTab)).toBe(true);
    await expect(byId('tab-api-terminal-1')).not.toExist();
    expect(await tabState('tab-api@Dev-terminal-1')).toBe('connected');
    await expect(byId('vars-scope-env-Prod')).not.toExist();
    await clickId(prodTab);
    await waitActiveTab(prodTab);
    await waitText('terminal-ended', 'Session ended: environment “Prod” was deleted.');
    await expect(byId('terminal-reopen')).not.toExist();
    await expect($(`${tid('crumb-env')} [data-deleted="true"]`)).toExist();
    await shot('env-10-deleted-tab-ended');
  });

  it('exports and imports a project with its environments', async () => {
    rmSync(PICKED, { force: true });
    await enterProject(PROJECT);
    if (!(await byId('project-home').isExisting())) await clickId('crumb-project');
    await clickId('project-menu');
    await clickId('project-export');
    await byId('export-dialog').waitForDisplayed({ timeout: 10000 });
    await clickId('export-submit');
    await waitGone('export-dialog');
    await waitToast('Exported to picked.json');
    const file = readPicked();
    const exported = JSON.parse(JSON.stringify(file)) as typeof file;
    const shop = file.projects.find((p) => p.name === PROJECT)!;
    expect((shop.environments ?? []).map((e) => [e.name, e.kind])).toEqual([
      ['Dev', 'development'],
      ['Prod copy', 'production'],
    ]);
    const copy = shop.environments!.find((e) => e.name === 'Prod copy')!;
    expect(copy.variables).toEqual([
      { name: 'port', kind: 'plain', value: '2223' },
      { name: 'prod_pw', kind: 'secret' },
    ]);

    await deleteNode('project', PROJECT);
    writeFileSync(PICKED, JSON.stringify(exported, null, 2));
    await byId('welcome-import').waitForClickable({ timeout: 15000 });
    await clickId('welcome-import');
    await byId('import-dialog').waitForDisplayed({ timeout: 15000 });
    await expect(byId('import-row-environment')).toHaveText(expect.stringContaining('2'));
    await shot('env-11-import-preview');
    await clickId('import-submit');
    await byId('import-summary').waitForDisplayed({ timeout: 15000 });
    await clickId('import-done');
    await waitGone('import-dialog');

    await enterProject(PROJECT);
    expect(await currentScope()).toBe(PROJECT);
    // The active environment is a local choice: an imported project starts on none.
    await waitText('env-select', 'No environment');
    await selectEnvironment('Dev');
    await showHosts();
    await waitText('card-address-api', 'carapace@127.0.0.1:2223');
    await showVariables();
    await openLayer('Prod copy');
    expect(await varNames()).toEqual(['port', 'prod_pw']);
    await expect(byId('var-status-1')).toHaveAttribute('aria-label', 'Not set');
    await shot('env-12-imported');
  });
});
