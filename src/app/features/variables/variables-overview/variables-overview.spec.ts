import { Component, signal } from '@angular/core';
import { type ComponentFixture, TestBed } from '@angular/core/testing';
import { provideTaiga, TuiRoot } from '@taiga-ui/core';
import { environment, host, project } from '../../../core/ipc/config.fixture';
import type { Host, VariableView } from '../../../core/ipc/config.models';
import { variablesOverview } from '../../../shared/variable-overview';
import type { VariablesLayer } from '../../environments/environment-actions';
import { type OverviewAdd, VariablesOverview } from './variables-overview';

const plain = (name: string, value: string): VariableView => ({
  name,
  kind: 'plain',
  value,
  hasValue: true,
});
const secret = (name: string, hasValue = true): VariableView => ({
  name,
  kind: 'secret',
  value: null,
  hasValue,
});

const dev = environment('e1', 'Dev', 'development', [plain('host', 'dev.example.com')]);
const prod = environment('e2', 'Prod', 'production', [
  secret('token'),
  secret('host', false),
  plain('port', '2222'),
]);
const shop = project('p1', 'Shop', {
  variables: [plain('host', 'example.com')],
  environments: [dev, prod],
});
const web: Host = { ...host('h1', 'web', 'p1'), username: '${user}', hostname: '${host}' };
const OVERVIEW = variablesOverview([plain('user', 'deploy')], shop, [web]);

@Component({
  imports: [TuiRoot, VariablesOverview],
  template: `<tui-root>
    <app-variables-overview
      [overview]="overview()"
      [activeEnvironmentId]="active()"
      (openLayer)="opened.push($event)"
      (add)="added.push($event)"
    />
  </tui-root>`,
})
class Shell {
  readonly overview = signal(OVERVIEW);
  readonly active = signal<string | null>('e2');
  readonly opened: VariablesLayer[] = [];
  readonly added: OverviewAdd[] = [];
}

describe('VariablesOverview', () => {
  let fixture: ComponentFixture<Shell>;
  const byId = <T extends HTMLElement = HTMLElement>(id: string): T | null =>
    document.body.querySelector<T>(`[data-testid="${id}"]`);
  const text = (id: string): string => byId(id)?.textContent?.replace(/\s+/g, ' ').trim() ?? '';
  const settle = async (): Promise<void> => {
    await fixture.whenStable();
    await new Promise((r) => setTimeout(r));
    await fixture.whenStable();
  };

  beforeEach(async () => {
    TestBed.configureTestingModule({ imports: [Shell], providers: [provideTaiga()] });
    fixture = TestBed.createComponent(Shell);
    await settle();
  });

  it('shows one row per name and one column per environment, in pipeline order', () => {
    const headers = Array.from(document.body.querySelectorAll('thead th')).map((th) =>
      th.textContent?.replace(/\s+/g, ' ').trim(),
    );
    expect(headers[0]).toBe('Name');
    expect(headers.slice(1, 3)).toEqual(['Global', 'Project']);
    expect(headers[3]).toContain('Dev');
    expect(headers[4]).toContain('Prod');
    const names = Array.from(document.body.querySelectorAll('tbody th')).map((th) =>
      th.textContent?.trim(),
    );
    expect(names).toEqual(['host', 'port', 'token', 'user']);
  });

  it('shows own values, inherited ones and secret status', () => {
    expect(text('vars-overview-host-project')).toBe('example.com');
    expect(text('vars-overview-host-Dev')).toBe('dev.example.com');
    expect(text('vars-overview-host-Prod')).toBe('Not set');
    expect(text('vars-overview-token-Prod')).toBe('Set');
    expect(text('vars-overview-user-global')).toBe('deploy');
    expect(text('vars-overview-user-project')).toContain('global');
    expect(text('vars-overview-user-Dev')).toContain('global');
    expect(text('vars-overview-port-project')).toBe('—');
  });

  it('flags a name that is secret in one layer and plain in another', () => {
    const icon = byId('vars-overview-conflict-host');
    expect(icon?.getAttribute('aria-label')).toContain('Prod');
    expect(byId('vars-overview-conflict-token')).toBeNull();
  });

  it('offers to add a missing value to its layer', async () => {
    expect(text('vars-overview-token-Dev')).toContain('Missing');
    const link = byId('vars-overview-add-token-Dev')!;
    expect(link.getAttribute('aria-label')).toContain('token');
    link.click();
    await settle();
    expect(fixture.componentInstance.added).toEqual([{ name: 'token', layer: 'env:e1' }]);
  });

  it('opens an environment layer from its column header and marks the active one', async () => {
    expect(
      byId('vars-overview-column-Prod')!.closest('th')!.querySelector('[icon="@tui.check"]'),
    ).not.toBeNull();
    expect(
      byId('vars-overview-column-Dev')!.closest('th')!.querySelector('[icon="@tui.check"]'),
    ).toBeNull();
    byId('vars-overview-column-Dev')!.click();
    await settle();
    expect(fixture.componentInstance.opened).toEqual(['env:e1']);
  });

  it('shows an empty state that leads to the project layer', async () => {
    const qa = environment('e3', 'QA', 'staging');
    fixture.componentInstance.overview.set(
      variablesOverview([], project('p2', 'Empty', { environments: [qa] }), []),
    );
    await settle();
    expect(byId('vars-overview')).toBeNull();
    expect(byId('vars-overview-empty')).not.toBeNull();
    byId('vars-overview-add-project')!.click();
    await settle();
    expect(fixture.componentInstance.opened).toEqual(['project']);
  });
});
