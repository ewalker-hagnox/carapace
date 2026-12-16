import { Component, input, output } from '@angular/core';
import { type ComponentFixture, TestBed } from '@angular/core/testing';
import { By } from '@angular/platform-browser';
import { TranslocoService } from '@jsverse/transloco';
import { provideTaiga } from '@taiga-ui/core';
import { fakeConfig, type FakeConfig, project, request } from '../../../core/ipc/config.fixture';
import type { RequestBody as Body } from '../../../core/ipc/config.models';
import { CodeFrame } from '../code-frame/code-frame';
import { RequestDoc } from '../request-doc';
import { MAX_BODY_BYTES } from '../request-model';
import { RequestBody } from './request-body';

/** Stands in for the CodeMirror frame: holds what the body binds and emits what typing would. */
@Component({
  selector: 'app-code-frame',
  template: '',
  host: { '[attr.data-testid]': 'testId()', '[attr.data-language]': 'language()' },
})
class StubCodeFrame {
  readonly text = input('');
  readonly language = input('plain');
  readonly readOnly = input(false);
  readonly wrap = input(true);
  readonly label = input('');
  readonly testId = input('code-frame');
  readonly template = input(false);
  readonly textChange = output<string>();
  readonly send = output<void>();
  readonly save = output<void>();
  readonly toggleWrap = output<void>();
}

let doc: RequestDoc;

@Component({
  imports: [RequestBody],
  template: '<app-request-body [doc]="doc" />',
})
class Shell {
  protected readonly doc = doc;
}

describe('RequestBody', () => {
  let fixture: ComponentFixture<Shell>;
  let config: FakeConfig;
  const http = { send: vi.fn(), cancel: vi.fn(), drop: vi.fn(), saveBody: vi.fn() };
  const byId = <T extends HTMLElement = HTMLElement>(id: string): T | null =>
    (fixture.nativeElement as HTMLElement).querySelector<T>(`[data-testid="${id}"]`);
  const settle = async () => {
    await fixture.whenStable();
    await new Promise((r) => setTimeout(r));
    await fixture.whenStable();
  };
  const frame = (): StubCodeFrame =>
    fixture.debugElement.query(By.directive(StubCodeFrame)).componentInstance as StubCodeFrame;
  const kind = async (value: string) => {
    byId(`req-body-kind-${value}`)!.querySelector('input')!.click();
    await settle();
  };
  const body = () => doc.draft().body;

  async function setup(initial: Body = { kind: 'none' }): Promise<void> {
    config = fakeConfig();
    config.projects.set([project('p1', 'Payments')]);
    const node = request('r1', 'Create user', 'p1', null, { method: 'POST', body: initial });
    config.nodes.set([node]);
    doc = new RequestDoc({ config, http }, node);
    TestBed.configureTestingModule({ imports: [Shell], providers: [provideTaiga()] });
    TestBed.overrideComponent(RequestBody, {
      remove: { imports: [CodeFrame] },
      add: { imports: [StubCodeFrame] },
    });
    TestBed.inject(TranslocoService);
    fixture = TestBed.createComponent(Shell);
    await settle();
  }

  beforeEach(() => vi.clearAllMocks());

  it('starts on None and switches between the body kinds', async () => {
    await setup();
    expect(byId('req-body-none')?.textContent?.trim()).toBe('This request has no body.');
    expect(byId('req-body-editor')).toBeNull();

    await kind('json');
    expect(body()).toEqual({ kind: 'json', text: '' });
    expect(byId('req-body-editor')?.getAttribute('data-language')).toBe('json');
    expect(frame().template()).toBe(true);
    expect(byId('req-body-content-type')).toBeNull();

    await kind('raw');
    expect(body()).toEqual({ kind: 'raw', text: '', contentType: 'text/plain' });
    expect(byId('req-body-editor')?.getAttribute('data-language')).toBe('plain');
    expect(byId<HTMLInputElement>('req-body-content-type')!.value).toBe('text/plain');
    expect(byId('req-body-format')).toBeNull();

    await kind('none');
    expect(body()).toEqual({ kind: 'none' });
  });

  it('keeps what was typed in a kind when switching back to it', async () => {
    await setup({ kind: 'json', text: '{"a": 1}' });
    await kind('raw');
    await kind('json');
    expect(body()).toEqual({ kind: 'json', text: '{"a": 1}' });
    expect(frame().text()).toBe('{"a": 1}');
  });

  it('writes edits of the editor and the content type into the draft', async () => {
    await setup({ kind: 'raw', text: '', contentType: 'text/plain' });
    frame().textChange.emit('name=${user}');
    const type = byId<HTMLInputElement>('req-body-content-type')!;
    type.value = 'text/csv';
    type.dispatchEvent(new Event('input'));
    await settle();
    expect(body()).toEqual({ kind: 'raw', text: 'name=${user}', contentType: 'text/csv' });
  });

  it('formats valid JSON', async () => {
    await setup({ kind: 'json', text: '{"id":1,"tags":["a"]}' });
    expect(byId('req-body-json-hint')).toBeNull();
    const format = byId<HTMLButtonElement>('req-body-format')!;
    // Same row as the kind switch, so the editor gets the rest of the section.
    expect(format.closest('.head')?.querySelector('[data-testid="req-body-kind"]')).not.toBeNull();
    expect(format.disabled).toBe(false);
    format.click();
    await settle();
    const pretty = '{\n  "id": 1,\n  "tags": [\n    "a"\n  ]\n}';
    expect(body()).toEqual({ kind: 'json', text: pretty });
    expect(frame().text()).toBe(pretty);
  });

  it('formats JSON holding an unquoted ${name} reference and keeps the reference', async () => {
    await setup({ kind: 'json', text: '{"id":${user_id},"name":"${user}"}' });
    const format = byId<HTMLButtonElement>('req-body-format')!;
    expect(format.disabled).toBe(false);
    format.click();
    await settle();
    expect(body()).toEqual({
      kind: 'json',
      text: '{\n  "id": ${user_id},\n  "name": "${user}"\n}',
    });
  });

  it('reports the line of a JSON error and blocks Format', async () => {
    await setup({ kind: 'json', text: '{\n  "a": 1,\n}' });
    expect(byId('req-body-json-hint')?.textContent?.trim()).toBe(
      'Not valid JSON at line 3. It is sent as typed.',
    );
    expect(byId<HTMLButtonElement>('req-body-format')!.disabled).toBe(true);
  });

  it('disables Format on an empty body', async () => {
    await setup({ kind: 'json', text: '  ' });
    expect(byId<HTMLButtonElement>('req-body-format')!.disabled).toBe(true);
    expect(byId('req-body-json-hint')).toBeNull();
  });

  it('shows the UTF-8 size and the too-large message', async () => {
    await setup({ kind: 'raw', text: 'héllo', contentType: 'text/plain' });
    const size = byId('req-body-size')!;
    expect(size.textContent?.trim()).toBe('6 B');
    expect(size.classList).not.toContain('_error');

    frame().textChange.emit('x'.repeat(MAX_BODY_BYTES + 1));
    await settle();
    expect(size.textContent?.trim()).toBe('The body is larger than 1 MB.');
    expect(size.classList).toContain('_error');
  });

  it('edits form fields in the key/value table', async () => {
    await setup();
    await kind('form');
    expect(byId('req-form-empty')?.textContent?.trim()).toBe('No fields.');
    byId('req-form-add')!.click();
    await settle();
    expect(body()).toEqual({ kind: 'form', fields: [{ name: '', value: '', enabled: true }] });
    expect(byId('req-form-key-0')).not.toBeNull();
  });

  it('notes that file parts come later and starts multipart empty', async () => {
    await setup();
    await kind('multipart');
    expect(body()).toEqual({ kind: 'multipart', parts: [] });
    expect(byId('req-part-note')?.textContent?.trim()).toBe('File parts are not supported yet.');
    expect(byId('req-parts-empty')?.textContent?.trim()).toBe('No parts.');
  });

  it('edits multipart parts in the key/value table as text parts', async () => {
    await setup({
      kind: 'multipart',
      parts: [{ kind: 'text', name: 'note', value: '${note}', enabled: true }],
    });
    expect(byId<HTMLInputElement>('req-part-key-0')?.value).toBe('note');
    byId('req-parts-add')!.click();
    await settle();
    expect(body()).toEqual({
      kind: 'multipart',
      parts: [
        { kind: 'text', name: 'note', value: '${note}', enabled: true },
        { kind: 'text', name: '', value: '', enabled: true },
      ],
    });
  });

  it('sends and saves from the editor shortcuts', async () => {
    await setup({ kind: 'json', text: '{}' });
    const send = vi.spyOn(doc, 'send').mockResolvedValue();
    const save = vi.spyOn(doc, 'save').mockResolvedValue(true);
    frame().send.emit();
    frame().save.emit();
    expect(send).toHaveBeenCalledOnce();
    expect(save).toHaveBeenCalledOnce();
  });
});
