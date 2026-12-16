import { readData } from '../helpers/app-files';
import { HOST } from '../helpers/fixture';
import { CLOSED_PORT, HTTP_BASE, clearHttpLog, httpLog } from '../helpers/http-server';
import { screenshot, screenshotThemes, setThemeMode, type Mode } from '../helpers/screenshot';
import {
  addPlainVariables,
  byId,
  clickId,
  confirmDelete,
  createProject,
  currentScope,
  enterProject,
  fillHost,
  fillName,
  goHome,
  newFromAside,
  openMenu,
  openProjectVariables,
  saveVariables,
  textOf,
  tid,
  typeInto,
  waitActiveTab,
  waitForApp,
  waitGone,
} from '../helpers/ui';

const shot = async (name: string) => console.log('screenshots', await screenshotThemes(name));

const PROJECT = 'Shop';

interface StoredRow {
  name: string;
  value: string;
  enabled: boolean;
}
interface StoredNode {
  kind: string;
  name: string;
  projectId: string | null;
  parentId: string | null;
  method?: string;
  url?: string;
  query?: StoredRow[];
}

const storedRequest = (name: string): StoredNode | undefined =>
  (readData().nodes as StoredNode[]).find((n) => n.kind === 'request' && n.name === name);

const activeTestId = () =>
  browser.execute(() => document.activeElement?.getAttribute('data-testid') ?? null);

const pageText = () => browser.execute(() => document.body.innerText);

async function waitPageText(text: string): Promise<void> {
  await browser.waitUntil(async () => (await pageText()).includes(text), {
    timeout: 10000,
    timeoutMsg: `page never showed "${text}"`,
  });
}

/** The preview line is ok and shows this resolved URL (its words and URL are separate spans). */
async function waitResolved(url: string): Promise<void> {
  const resolved = () =>
    browser.execute(
      () =>
        document
          .querySelector('[data-testid="req-preview"][data-state="ok"] .resolved')
          ?.textContent?.trim() ?? null,
    );
  await browser.waitUntil(async () => (await resolved()) === url, {
    timeout: 10000,
    timeoutMsg: `the preview never resolved to ${url}`,
  });
  await expect(byId('req-preview')).toHaveText(expect.stringContaining('Resolves to'));
}

async function waitText(id: string, text: string, timeout = 10000): Promise<void> {
  await browser.waitUntil(async () => (await textOf(id).catch(() => '')).includes(text), {
    timeout,
    timeoutMsg: `${id} never showed "${text}"`,
  });
}

const valueOf = (id: string) =>
  browser.execute(
    (sel: string) => document.querySelector<HTMLInputElement>(sel)?.value ?? null,
    tid(id),
  );

async function waitValue(id: string, value: string): Promise<void> {
  await browser.waitUntil(async () => (await valueOf(id)) === value, {
    timeout: 10000,
    timeoutMsg: `${id} never held "${value}"`,
  });
}

/** The collection a sidebar item sits in, '' at the scope root (see collections.e2e.ts). */
const parentOf = (id: string) =>
  browser.execute((value: string) => {
    const item = document.querySelector(`[data-testid="${value}"]`);
    const group = item?.closest('tui-expand')?.closest('tui-aside-group');
    const head = group?.querySelector('[data-testid^="tree-collection-"]');
    return head?.getAttribute('data-testid')?.replace('tree-collection-', '') ?? '';
  }, id);

async function waitParent(id: string, parent: string): Promise<void> {
  await browser.waitUntil(async () => (await parentOf(id)) === parent, {
    timeout: 10000,
    timeoutMsg: `${id} is not inside "${parent}"`,
  });
}

const badgeIn = (id: string) =>
  browser.execute(
    (sel: string) =>
      document.querySelector(`${sel} [data-testid="method-badge"]`)?.getAttribute('data-method') ??
      null,
    tid(id),
  );

const badgeLook = (id: string) =>
  browser.execute(
    (sel: string) =>
      document
        .querySelector(`${sel} [data-testid="method-badge"]`)
        ?.getAttribute('data-appearance') ?? null,
    tid(id),
  );

/** Elements whose own text is "Saved" outside the hidden live region: a toast would be one. */
const savedToasts = () =>
  browser.execute(
    () =>
      [...document.querySelectorAll('body *')].filter(
        (e) =>
          e.childElementCount === 0 &&
          e.textContent?.trim() === 'Saved' &&
          !e.closest('[data-testid="req-saved"]'),
      ).length,
  );

/** Ctrl+S in the URL field: the dot clears, "Saved" is announced, and no toast shows. */
async function saveWithKeys(name: string): Promise<void> {
  await byId('req-url').click();
  await browser.keys(['Control', 's']);
  await browser.waitUntil(async () => !(await modified(name)), {
    timeout: 10000,
    timeoutMsg: `the modified dot of ${name} stayed after Ctrl+S`,
  });
  await waitText('req-saved', 'Saved');
  expect(await savedToasts()).toBe(0);
}

const state = () => byId('response').getAttribute('data-state');

/**
 * Sends and waits for the end state. The previous response may already be in the same state, so
 * a change of `data-state` / `data-code` seen after the trigger is awaited first: the trigger
 * returns before the page re-renders.
 */
async function send(trigger: () => Promise<void> = sendWithKeys): Promise<string> {
  await browser.execute(() => {
    const w = window as unknown as { e2eSendSeen?: boolean; e2eSendObserver?: MutationObserver };
    w.e2eSendObserver?.disconnect();
    w.e2eSendSeen = false;
    const region = document.querySelector('[data-testid="response"]');
    if (!region) throw new Error('no response region');
    w.e2eSendObserver = new MutationObserver(() => {
      w.e2eSendSeen = true;
      w.e2eSendObserver?.disconnect();
    });
    w.e2eSendObserver.observe(region, {
      attributes: true,
      attributeFilter: ['data-state', 'data-code'],
    });
  });
  await trigger();
  await browser.waitUntil(
    () => browser.execute(() => (window as unknown as { e2eSendSeen?: boolean }).e2eSendSeen),
    { timeout: 10000, timeoutMsg: 'the send never changed the response region' },
  );
  await browser.waitUntil(async () => (await state()) !== 'sending', {
    timeout: 30000,
    timeoutMsg: 'the send never ended',
  });
  return (await state()) ?? '';
}

/** Ctrl+Enter from the URL field. */
async function sendWithKeys(): Promise<void> {
  await byId('req-url').click();
  await browser.keys(['Control', 'Enter']);
}

async function setUrl(url: string): Promise<void> {
  await typeInto('req-url', url);
  await waitValue('req-url', url);
}

const responseBody = () =>
  browser.execute(
    () =>
      document.querySelector<HTMLElement>('[data-testid="resp-body"] .cm-content')?.innerText ?? '',
  );

/** The echo route's JSON, read back from the pretty view. */
async function echoed(): Promise<{
  method: string;
  query: Record<string, string>;
  headers: Record<string, string>;
  body: string;
}> {
  await byId('resp-body').waitForDisplayed({ timeout: 10000 });
  let text = '';
  await browser.waitUntil(
    async () => {
      text = await responseBody();
      try {
        JSON.parse(text);
        return true;
      } catch {
        return false;
      }
    },
    { timeout: 10000, timeoutMsg: 'the response body is not the echoed JSON' },
  );
  return JSON.parse(text);
}

async function statusBadge(): Promise<{ text: string; cls: string | null; look: string | null }> {
  const badge = byId('resp-status');
  await badge.waitForDisplayed({ timeout: 10000 });
  return {
    text: (await badge.getText()).trim(),
    cls: await badge.getAttribute('data-class'),
    look: await badge.getAttribute('data-appearance'),
  };
}

async function errorTitle(): Promise<string> {
  await byId('resp-error-title').waitForDisplayed({ timeout: 10000 });
  return textOf('resp-error-title');
}

async function section(name: 'params' | 'headers' | 'body' | 'auth' | 'settings') {
  await clickId(`req-tab-${name}`);
}

async function responseTab(name: 'body' | 'headers' | 'request') {
  await clickId(`resp-tab-${name}`);
}

/** Creates a request from the open New menu or row menu option; the app opens its tab. */
async function nameRequest(name: string): Promise<void> {
  await byId('name-input').waitForDisplayed({ timeout: 10000 });
  await fillName(name);
  await waitActiveTab(`tab-request-${name}`);
  await byId('req-url').waitForDisplayed({ timeout: 10000 });
}

async function openRequest(name: string): Promise<void> {
  await clickId(`open-request-${name}`);
  await waitActiveTab(`tab-request-${name}`);
  await byId('req-url').waitForDisplayed({ timeout: 10000 });
}

async function projectHome(): Promise<void> {
  await enterProject(PROJECT);
  if (!(await byId('project-home').isExisting())) await clickId('crumb-project');
  await byId('project-home').waitForDisplayed({ timeout: 10000 });
}

const modified = (name: string) =>
  browser.execute(
    (sel: string) => !!document.querySelector(`${sel} [data-testid="tab-modified"]`),
    tid(`tab-request-${name}`),
  );

const varNames = () =>
  browser.execute(() =>
    [...document.querySelectorAll<HTMLInputElement>('[data-testid^="var-name-"]')].map(
      (i) => i.value,
    ),
  );

const kindChecked = (kind: string) =>
  browser.execute(
    (sel: string) => document.querySelector<HTMLInputElement>(`${sel} input`)?.checked ?? false,
    tid(`env-kind-${kind}`),
  );

async function createEnvironment(name: string, kind: string): Promise<void> {
  await typeInto('env-name', name);
  await browser.waitUntil(() => kindChecked(kind), {
    timeout: 5000,
    timeoutMsg: `the kind ${kind} was not prefilled for ${name}`,
  });
  await clickId('dialog-save');
  await waitGone('env-name');
  await byId('vars-env-menu').waitForDisplayed({ timeout: 10000 });
}

/** The header selector; a closing menu stays in the DOM during its animation. */
async function selectEnvironment(name: string): Promise<void> {
  await waitGone('env-option-new');
  await clickId('env-select');
  await clickId(`env-option-${name}`);
  await waitGone('env-option-new');
  await waitText('env-select', name);
}

const storedMode = () =>
  browser.execute((): string => {
    try {
      return localStorage.getItem('carapace.theme') ?? 'system';
    } catch {
      return 'system';
    }
  }) as Promise<Mode>;

/**
 * A select dropdown in both themes: opened fresh in each theme (a theme switch closes it), closed
 * with Escape after each shot.
 */
async function shotDropdown(name: string, fieldId: string, optionId: string): Promise<void> {
  const previous = await storedMode();
  const files: string[] = [];
  for (const mode of ['light', 'dark'] as const) {
    await setThemeMode(mode);
    await clickId(fieldId);
    await byId(optionId).waitForDisplayed({ timeout: 10000 });
    await browser.pause(400);
    files.push(await screenshot(`${name}-${mode}`));
    await browser.keys('Escape');
    await waitGone(optionId);
  }
  await setThemeMode(previous);
  console.log('screenshots', files);
}

async function clickUndo(): Promise<void> {
  await byId('move-undo').waitForExist({ timeout: 5000 });
  // The toast closes on its own after 5 s: a JS click is immediate.
  await browser.execute(() =>
    document.querySelector<HTMLElement>('[data-testid="move-undo"]')?.click(),
  );
}

describe('HTTP requests', () => {
  before(waitForApp);

  it('starts with a project whose variables give the server address', async () => {
    await createProject(PROJECT);
    await openProjectVariables(PROJECT);
    await addPlainVariables([{ name: 'base', value: HTTP_BASE }]);
    // A secret variable without a value: nothing is written to the keychain.
    const index = (await varNames()).length;
    await clickId('vars-add');
    await typeInto(`var-name-${index}`, 'api_key');
    await clickId(`var-kind-${index}`);
    await clickId('var-kind-option-secret');
    await expect(byId(`var-status-${index}`)).toHaveAttribute('aria-label', 'Not set');
    await saveVariables();
    expect(await varNames()).toEqual(['base', 'api_key']);
  });

  it('creates a request from the + menu: the tab opens with the focus in the URL', async () => {
    await newFromAside('new-request');
    await nameRequest('Echo');
    await byId('tree-request-Echo').waitForExist({ timeout: 10000 });
    expect(await badgeIn('tree-request-Echo')).toBe('GET');
    expect(await badgeIn('tab-request-Echo')).toBe('GET');
    await browser.waitUntil(async () => (await activeTestId()) === 'req-url', {
      timeout: 10000,
      timeoutMsg: 'the URL field did not get the focus',
    });
    await expect(byId('resp-idle')).toBeDisplayed();
    expect(storedRequest('Echo')).toEqual(
      expect.objectContaining({ method: 'GET', url: '', parentId: null }),
    );
    await shot('req-02-empty-tab');
  });

  it('creates a request inside a collection from its menu', async () => {
    await newFromAside('new-collection');
    await fillName('Users');
    await byId('tree-collection-Users').waitForExist({ timeout: 10000 });
    await openMenu('collection', 'Users', 'menu-add-request');
    await expect(byId('name-location')).toHaveText(expect.stringContaining('Shop / Users'));
    await nameRequest('Status');
    await waitParent('tree-request-Status', 'Users');
  });

  it('edits the method, the URL and the params, kept in step both ways', async () => {
    await openRequest('Echo');
    await clickId('req-method');
    await clickId('req-method-POST');
    await waitGone('req-method-POST');
    expect(await badgeIn('req-method')).toBe('POST');

    await setUrl('${base}/echo?a=1&b=two');
    await waitResolved(`${HTTP_BASE}/echo?a=1&b=two`);
    await expect(byId('req-preview')).toHaveAttribute('data-state', 'ok');
    await section('params');
    await waitValue('req-param-key-0', 'a');
    await waitValue('req-param-value-0', '1');
    await waitValue('req-param-key-1', 'b');
    await waitValue('req-param-value-1', 'two');

    // A disabled row leaves the URL; a new row joins it.
    await clickId('req-param-enabled-1');
    await waitValue('req-url', '${base}/echo?a=1');
    await clickId('req-params-add');
    await typeInto('req-param-key-2', 'q');
    await typeInto('req-param-value-2', 'z');
    await waitValue('req-url', '${base}/echo?a=1&q=z');
    expect(await modified('Echo')).toBe(true);
    await shot('req-03-params');
  });

  it('sends with Ctrl+Enter and shows the status, the headers and pretty JSON', async () => {
    await clearHttpLog();
    expect(await send()).toBe('done');
    const status = await statusBadge();
    expect(status.text).toContain('200');
    expect(status.cls).toBe('2xx');
    await expect(byId('resp-time')).toBeDisplayed();
    await expect(byId('resp-body')).toHaveAttribute('data-language', 'json');
    // Pretty: the echoed one-line JSON is shown indented.
    expect(await responseBody()).toContain('"method": "POST"');
    const echo = await echoed();
    expect(echo.method).toBe('POST');
    expect(echo.query).toEqual({ a: '1', q: 'z' });
    expect(echo.headers['user-agent']).toMatch(/^Carapace\//);
    expect(await httpLog()).toEqual([{ method: 'POST', path: '/echo?a=1&q=z' }]);
    await shot('req-05-json-200');

    await responseTab('headers');
    await byId('resp-headers').waitForDisplayed({ timeout: 10000 });
    await expect(byId('resp-headers')).toHaveText(expect.stringContaining('application/json'));
    await expect(byId('resp-tab-headers')).toHaveAttribute(
      'aria-label',
      expect.stringMatching(/^Headers, \d+$/),
    );
    await shot('req-05b-response-headers');
    await responseTab('body');
  });

  it('shows the modified dot, and Ctrl+S saves', async () => {
    expect(await modified('Echo')).toBe(true);
    await expect(byId('req-save')).toBeEnabled();
    await saveWithKeys('Echo');
    await expect(byId('req-save')).toBeDisabled();
    const saved = storedRequest('Echo');
    expect(saved?.method).toBe('POST');
    expect(saved?.url).toBe('${base}/echo');
    expect(saved?.query).toEqual([
      { name: 'a', value: '1', enabled: true },
      { name: 'b', value: 'two', enabled: false },
      { name: 'q', value: 'z', enabled: true },
    ]);
    await browser.waitUntil(async () => (await badgeIn('tree-request-Echo')) === 'POST', {
      timeout: 10000,
      timeoutMsg: 'the tree badge did not follow the saved method',
    });
    expect(await badgeIn('tree-request-Status')).toBe('GET');
  });

  it('shows every method badge next to a host in the tree', async () => {
    await openMenu('collection', 'Users', 'menu-add');
    await fillHost({ ...HOST, name: 'api' });
    const methods = [
      ['Replace user', 'PUT'],
      ['Patch user', 'PATCH'],
      ['Remove user', 'DELETE'],
      ['Probe', 'HEAD'],
      ['Allowed', 'OPTIONS'],
    ] as const;
    for (const [name, method] of methods) {
      await openMenu('collection', 'Users', 'menu-add-request');
      await nameRequest(name);
      await clickId('req-method');
      await clickId(`req-method-${method}`);
      await waitGone(`req-method-${method}`);
      // The tab badge follows the draft at once; the tree keeps the saved method until Save.
      await browser.waitUntil(async () => (await badgeIn(`tab-request-${name}`)) === method, {
        timeout: 10000,
        timeoutMsg: `the tab badge of ${name} did not follow the draft method`,
      });
      expect(await badgeIn(`tree-request-${name}`)).toBe('GET');
      await saveWithKeys(name);
      await browser.waitUntil(async () => (await badgeIn(`tree-request-${name}`)) === method, {
        timeout: 10000,
        timeoutMsg: `the tree badge of ${name} did not follow the saved method`,
      });
      await byId('req-url').click();
      await browser.keys(['Control', 'w']);
      await waitGone(`tab-request-${name}`);
    }
    const looks: Record<string, string> = {
      Echo: 'warning',
      Status: 'positive',
      'Replace user': 'info',
      'Patch user': 'accent',
      'Remove user': 'negative',
      Probe: 'neutral',
      Allowed: 'neutral',
    };
    for (const [name, look] of Object.entries(looks)) {
      expect(await badgeLook(`tree-request-${name}`)).toBe(look);
    }
    await byId('tree-host-api').waitForExist({ timeout: 10000 });
    await shot('req-01-tree-badges');
    // The next tests carry on in Echo.
    await clickId('tab-request-Echo');
    await waitActiveTab('tab-request-Echo');
  });

  it('sends a header, lists the automatic ones and replaces one of them', async () => {
    await section('headers');
    await clickId('req-headers-add');
    await typeInto('req-header-key-0', 'X-Trace');
    await typeInto('req-header-value-0', 'e2e');
    await clickId('req-headers-auto');
    await byId('req-header-auto-Host').waitForDisplayed({ timeout: 10000 });
    await expect(byId('req-header-auto-Host')).toHaveText(
      expect.stringContaining(`127.0.0.1:${new URL(HTTP_BASE).port}`),
    );
    await expect(byId('req-header-auto-User-Agent')).toHaveText(
      expect.stringContaining('Carapace/'),
    );
    // The rows open under the table: bring the last one into the section's view first.
    await browser.execute(() =>
      [...document.querySelectorAll('[data-testid^="req-header-auto-"]')]
        .at(-1)
        ?.scrollIntoView({ block: 'end' }),
    );
    await browser.pause(300);
    await shot('req-09-auto-headers');
    expect(await send()).toBe('done');
    expect((await echoed()).headers['x-trace']).toBe('e2e');

    await clickId('req-headers-add');
    await typeInto('req-header-key-1', 'Accept');
    await typeInto('req-header-value-1', 'application/json');
    await browser.waitUntil(
      async () => (await byId('req-header-auto-Accept').getAttribute('data-overridden')) === 'true',
      { timeout: 10000, timeoutMsg: 'the automatic Accept was not marked replaced' },
    );
    expect(await send()).toBe('done');
    expect((await echoed()).headers['accept']).toBe('application/json');
  });

  it('sends a JSON body typed in the body editor', async () => {
    await section('body');
    await clickId('req-body-kind-json');
    const editor = $(`${tid('req-body-editor')} .cm-content`);
    await editor.waitForDisplayed({ timeout: 10000 });
    await editor.click();
    await browser.keys('{"name": "carapace", "items": [1, 2]}'.split(''));
    await expect(byId('req-body-editor')).toHaveAttribute('data-language', 'json');
    await expect(byId('req-body-json-hint')).not.toExist();
    await shot('req-10-body-json');
    expect(await send()).toBe('done');
    const echo = await echoed();
    expect(echo.body).toBe('{"name": "carapace", "items": [1, 2]}');
    expect(echo.headers['content-type']).toBe('application/json');
  });

  it('asks for a secret variable in Auth, and a secret without a value sends nothing', async () => {
    await section('auth');
    await clickId('req-auth-kind-bearer');
    await waitText('req-auth-required', 'Pick a secret variable.');
    await shotDropdown('req-11-auth-secret-picker', 'req-auth-token', 'req-secret-option-api_key');
    await clickId('req-auth-token');
    await clickId('req-secret-option-api_key');
    await waitGone('req-auth-required');
    await clearHttpLog();
    expect(await send()).toBe('error');
    await expect(byId('response')).toHaveAttribute('data-code', 'secret_not_set');
    expect(await errorTitle()).toBe('Secret not set');
    await expect(byId('resp-error-detail')).toHaveText(expect.stringContaining('api_key'));
    expect(await httpLog()).toEqual([]);
  });

  it('asks before closing a request tab with unsaved changes', async () => {
    expect(await modified('Echo')).toBe(true);
    await byId('req-url').click();
    await browser.keys(['Control', 'Shift', 'w']);
    await byId('unsaved-save').waitForDisplayed({ timeout: 10000 });
    await expect($('tui-dialog')).toHaveText(expect.stringContaining('Echo'));
    await clickId('unsaved-cancel');
    await waitGone('unsaved-save');
    await expect(byId('tab-request-Echo')).toExist();
    expect(await modified('Echo')).toBe(true);

    await byId('req-url').click();
    await browser.keys(['Control', 'Shift', 'w']);
    await clickId('unsaved-discard');
    await waitGone('tab-request-Echo');
    // Reopened from the saved definition: no body, no auth, no headers.
    await openRequest('Echo');
    await waitValue('req-url', '${base}/echo?a=1&q=z');
    expect(await modified('Echo')).toBe(false);
    await section('body');
    await byId('req-body-none').waitForDisplayed({ timeout: 10000 });
  });

  it('colours 404 and 500 and follows redirects', async () => {
    await openRequest('Status');
    await setUrl('${base}/status/404');
    await saveWithKeys('Status');

    expect(await send()).toBe('done');
    let status = await statusBadge();
    expect(status.text).toContain('404');
    expect(status.cls).toBe('4xx');
    expect(status.look).toBe('warning');
    await shot('req-06-status-404');

    await setUrl('${base}/status/500');
    expect(await send()).toBe('done');
    status = await statusBadge();
    expect(status.text).toContain('500');
    expect(status.cls).toBe('5xx');
    expect(status.look).toBe('negative');
    await shot('req-07-status-500');

    await setUrl('${base}/redirect/2');
    expect(await send()).toBe('done');
    expect((await statusBadge()).cls).toBe('2xx');
    await responseTab('request');
    await waitText('resp-redirects', 'Redirected 2 times');
    await expect(byId('resp-sent-url')).toHaveText(expect.stringContaining('/redirect/2'));
    await shot('req-07b-request-as-sent');
    await responseTab('body');
  });

  it('reports a refused connection', async () => {
    await setUrl(`http://127.0.0.1:${CLOSED_PORT}/`);
    expect(await send()).toBe('error');
    await expect(byId('response')).toHaveAttribute('data-code', 'network');
    expect(await errorTitle()).toBe(`Could not reach 127.0.0.1:${CLOSED_PORT}`);
    await shot('req-12-network-error');
  });

  it('shows a binary body as a block and cuts a body over the display cap', async () => {
    await setUrl('${base}/bytes/4096');
    expect(await send()).toBe('done');
    await byId('resp-binary').waitForDisplayed({ timeout: 10000 });
    await expect(byId('resp-binary')).toHaveText(
      expect.stringContaining('application/octet-stream'),
    );
    await expect(byId('resp-body')).not.toExist();
    await shot('req-13-binary');

    await setUrl('${base}/large/6');
    expect(await send()).toBe('done');
    await byId('resp-truncated').waitForDisplayed({ timeout: 20000 });
    await expect(byId('resp-truncated')).toHaveText(expect.stringContaining('Showing the first'));
  });

  it('cancels a slow send, and a short timeout stops another', async () => {
    await setUrl('${base}/slow/30');
    await sendWithKeys();
    await browser.waitUntil(
      async () => (await byId('req-send').getAttribute('data-sending')) === 'true',
      { timeout: 10000, timeoutMsg: 'the send did not start' },
    );
    await byId('resp-elapsed').waitForDisplayed({ timeout: 10000 });
    // Ctrl+Enter while sending does nothing.
    await byId('req-url').click();
    await browser.keys(['Control', 'Enter']);
    await shot('req-04-sending');
    await clickId('req-send');
    await browser.waitUntil(async () => (await state()) === 'cancelled', {
      timeout: 10000,
      timeoutMsg: 'Cancel did not stop the send',
    });
    await expect(byId('resp-cancelled')).toHaveText('Request cancelled.');
    await expect(byId('req-send')).toHaveAttribute('data-sending', 'false');
    expect((await httpLog()).filter((r) => r.path === '/slow/30').length).toBe(1);

    await section('settings');
    await typeInto('req-timeout', '1');
    await setUrl('${base}/slow/5');
    expect(await send()).toBe('error');
    await expect(byId('response')).toHaveAttribute('data-code', 'timeout');
    expect(await errorTitle()).toBe('No response within 1 s');
  });

  it('resolves per environment, marks the response, and sends nothing when one is missing', async () => {
    await projectHome();
    await clickId('project-tab-variables');
    await byId('vars-env-add').waitForDisplayed({ timeout: 10000 });
    await clickId('vars-env-add');
    await createEnvironment('Dev', 'development');
    await addPlainVariables([
      { name: 'stage', value: 'dev' },
      { name: 'only_dev', value: '1' },
    ]);
    await saveVariables();
    await waitGone('env-option-new');
    await clickId('env-select');
    await clickId('env-option-new');
    await createEnvironment('Prod', 'production');
    await addPlainVariables([{ name: 'stage', value: 'prod' }]);
    await saveVariables();
    await waitText('env-select', 'No environment');

    await newFromAside('new-request');
    await nameRequest('Env');
    await setUrl('${base}/echo?stage=${stage}');
    await browser.waitUntil(
      async () => (await byId('req-preview').getAttribute('data-state')) === 'missing',
      { timeout: 10000, timeoutMsg: 'stage was not missing without an environment' },
    );
    await waitText('req-preview', 'Missing: stage');

    await selectEnvironment('Dev');
    await waitResolved(`${HTTP_BASE}/echo?stage=dev`);
    await waitText('req-preview-env', 'Dev');
    expect(await send()).toBe('done');
    expect((await echoed()).query).toEqual({ stage: 'dev' });
    await waitText('resp-env', 'Dev');

    await selectEnvironment('Prod');
    await waitResolved(`${HTTP_BASE}/echo?stage=prod`);
    // The response keeps the environment it was sent in.
    await waitText('resp-env', 'Dev');
    expect(await send()).toBe('done');
    expect((await echoed()).query).toEqual({ stage: 'prod' });
    await waitText('resp-env', 'Prod');
    await expect($(`${tid('resp-env')} [data-testid="env-marker"]`)).toHaveAttribute(
      'data-kind',
      'production',
    );
    await shot('req-08b-response-prod');

    await section('params');
    await clickId('req-params-add');
    await typeInto('req-param-key-1', 'flag');
    await typeInto('req-param-value-1', '${only_dev}');
    await waitText('req-preview', 'Missing in Prod: only_dev');
    await expect(byId('req-preview-add')).toHaveText('Add to Prod');
    // The problem line names the environment itself; no trailing "in [Prod]".
    await expect(byId('req-preview-env')).not.toExist();
    await clearHttpLog();
    expect(await send()).toBe('error');
    await expect(byId('response')).toHaveAttribute('data-code', 'missing_variables');
    expect(await errorTitle()).toBe('Missing variables in Prod');
    await expect(byId('resp-error-open-variables')).toHaveText('Open Prod variables');
    expect(await httpLog()).toEqual([]);
    await shot('req-08-missing-prod');

    await selectEnvironment('Dev');
    await waitResolved(`${HTTP_BASE}/echo?stage=dev&flag=1`);
    await saveWithKeys('Env');
  });

  it('filters the sidebar by URL, and Enter opens the first match', async () => {
    await openRequest('Echo');
    await expect(byId('sidebar-filter')).toHaveAttribute('placeholder', 'Filter');
    await expect(byId('sidebar-filter')).toHaveAttribute('aria-label', 'Filter hosts and requests');
    await typeInto('sidebar-filter', 'status/404');
    await waitGone('tree-request-Echo');
    await expect(byId('tree-request-Status')).toBeDisplayed();
    await expect(byId('tree-request-Env')).not.toExist();
    await browser.keys('Enter');
    await waitActiveTab('tab-request-Status');

    await typeInto('sidebar-filter', 'zzz');
    await byId('sidebar-no-match').waitForDisplayed({ timeout: 10000 });
    await expect(byId('sidebar-no-match')).toHaveText(expect.stringContaining('Nothing matches'));
    await clickId('sidebar-clear-filter');
    await byId('tree-request-Echo').waitForDisplayed({ timeout: 10000 });
  });

  it('lists the requests on the project dashboard Requests tab', async () => {
    await projectHome();
    await clickId('project-tab-requests');
    for (const name of ['Echo', 'Status', 'Env'])
      await byId(`card-request-${name}`).waitForDisplayed({ timeout: 10000 });
    await expect(byId('card-request-url-Echo')).toHaveText(expect.stringContaining('/echo'));
    expect(await badgeIn('card-request-Echo')).toBe('POST');
    await expect(byId('requests-count')).toHaveText('8 of 8 requests');
    // Env was saved while Dev was active: its card resolves in Dev.
    await expect(byId('card-request-url-Env')).toHaveText(`${HTTP_BASE}/echo?stage=dev&flag=1`);
    // Sends that ended without a response are not "Not sent yet".
    await expect(byId('card-request-status-Status')).toHaveText(
      expect.stringContaining('Failed: No response within 1 s'),
    );
    await expect(byId('card-request-status-Env')).toHaveText(
      expect.stringContaining('Failed: Missing variables in Prod'),
    );
    await shot('req-14-project-requests');
    await typeInto('requests-search', 'status');
    await waitGone('card-request-Echo');
    await expect(byId('requests-count')).toHaveText('1 of 8 requests');
    await typeInto('requests-search', 'zzz');
    await byId('requests-no-match').waitForDisplayed({ timeout: 10000 });
    await clickId('requests-clear-search');
    await byId('card-request-Echo').waitForDisplayed({ timeout: 10000 });
    await clickId('card-request-open-Env');
    await waitActiveTab('tab-request-Env');
  });

  it('shows a Home request in the Home Requests section', async () => {
    await goHome();
    await newFromAside('new-request');
    await nameRequest('Ping');
    await setUrl(`${HTTP_BASE}/echo`);
    await saveWithKeys('Ping');
    expect(storedRequest('Ping')?.projectId).toBeNull();
    expect(await send()).toBe('done');

    await clickId('home-link');
    await byId('home-requests').waitForDisplayed({ timeout: 10000 });
    await expect(byId('card-request-Ping')).toBeDisplayed();
    await expect($(`${tid('card-request-status-Ping')} [tuiBadge][tuiStatus]`)).toHaveText(
      expect.stringContaining('200'),
    );
    await expect(byId('hosts-search')).toHaveAttribute(
      'placeholder',
      'Search hosts, requests and projects',
    );
    await shot('req-15-home-requests');
  });

  it('moves a Home request into the project with an info note and no confirm, then undoes it', async () => {
    expect(await currentScope()).toBe('Home');
    await openMenu('request', 'Ping', 'menu-move');
    await byId('move-search').waitForDisplayed({ timeout: 10000 });
    await clickId(`move-target-${PROJECT}`);
    await byId('move-info').waitForDisplayed({ timeout: 10000 });
    await expect(byId('move-info')).toHaveText(
      expect.stringContaining(`Ping will use the variables of ${PROJECT}.`),
    );
    await expect(byId('move-warning')).not.toExist();
    await shot('req-16-move-info');
    await clickId('move-submit');
    await waitGone('move-submit');
    await waitGone('tree-request-Ping');
    expect(storedRequest('Ping')?.projectId).not.toBeNull();
    await clickUndo();
    await byId('tree-request-Ping').waitForExist({ timeout: 10000 });
    expect(storedRequest('Ping')?.projectId).toBeNull();
  });

  it('renames, duplicates with Undo, moves and deletes a request', async () => {
    await enterProject(PROJECT);
    await byId('tree-request-Status').waitForExist({ timeout: 10000 });
    // Status still has the unsaved URL of the timeout test.
    expect(await modified('Status')).toBe(true);
    await openMenu('request', 'Status', 'menu-edit');
    await fillName('Codes');
    await byId('tree-request-Codes').waitForExist({ timeout: 10000 });
    await byId('tab-request-Codes').waitForExist({ timeout: 10000 });
    expect(await modified('Codes')).toBe(true);

    await openMenu('request', 'Echo', 'menu-duplicate');
    await byId('tree-request-Echo copy').waitForExist({ timeout: 10000 });
    expect(storedRequest('Echo copy')?.query).toEqual(storedRequest('Echo')?.query);
    await clickUndo();
    await waitPageText('Duplicate removed');
    await waitGone('tree-request-Echo copy');

    await openMenu('request', 'Codes', 'menu-move');
    await byId('move-search').waitForDisplayed({ timeout: 10000 });
    await clickId(`move-target-${PROJECT}`);
    await expect(byId('move-info')).not.toExist();
    await expect(byId('move-warning')).not.toExist();
    await clickId('move-submit');
    await waitGone('move-submit');
    await waitParent('tree-request-Codes', '');
    await clickUndo();
    await waitParent('tree-request-Codes', 'Users');

    await openMenu('request', 'Codes', 'menu-delete');
    const dialog = $('tui-dialog');
    await browser.waitUntil(async () => (await dialog.getText()).includes('will be deleted'), {
      timeout: 10000,
      timeoutMsg: 'the delete confirm never showed',
    });
    expect(await dialog.getText()).toContain('“Codes” will be deleted.');
    expect(await dialog.getText()).toContain('Unsaved changes in Codes will be lost.');
    await confirmDelete();
    await waitGone('tree-request-Codes');
    await waitGone('tab-request-Codes');
    expect(storedRequest('Codes')).toBeUndefined();
  });
});
