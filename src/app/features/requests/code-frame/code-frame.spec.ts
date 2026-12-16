import { Component, signal } from '@angular/core';
import { type ComponentFixture, TestBed } from '@angular/core/testing';
import { EditorFactory } from '../../editor/editor-factory';
import { type FakeEditor, FakeEditorFactory } from '../../editor/fake-editor';
import { CodeFrame } from './code-frame';

@Component({
  imports: [CodeFrame],
  template: `<app-code-frame
    testId="req-body-editor"
    label="Request body"
    [text]="text()"
    [readOnly]="readOnly()"
    [wrap]="wrap()"
    [template]="template()"
    (textChange)="changes.push($event)"
    (send)="sends = sends + 1"
    (save)="saves = saves + 1"
  />`,
})
class Shell {
  readonly text = signal('{"id": 1}');
  readonly readOnly = signal(false);
  readonly wrap = signal(true);
  readonly template = signal(true);
  readonly changes: string[] = [];
  sends = 0;
  saves = 0;
}

describe('CodeFrame', () => {
  let fixture: ComponentFixture<Shell>;
  let factory: FakeEditorFactory;
  const shell = () => fixture.componentInstance;
  const editor = (): FakeEditor => factory.created[0];
  const settle = async () => {
    await fixture.whenStable();
    await new Promise((r) => setTimeout(r));
    await fixture.whenStable();
  };

  beforeEach(async () => {
    factory = new FakeEditorFactory();
    await TestBed.configureTestingModule({
      imports: [Shell],
      providers: [{ provide: EditorFactory, useValue: factory }],
    }).compileComponents();
    fixture = TestBed.createComponent(Shell);
    await settle();
  });

  it('creates one editor with the content test id and attaches it to the frame', () => {
    expect(factory.created).toHaveLength(1);
    const { options } = editor();
    expect(options.testId).toBe('req-body-editor-content');
    expect(options.text).toBe('{"id": 1}');
    expect(options.label).toBe('Request body');
    expect(options.references).toBe(true);
    const host = (fixture.nativeElement as HTMLElement).querySelector(
      '[data-testid="req-body-editor"]',
    );
    expect(host?.querySelector('[data-testid="req-body-editor-content"]')).toBe(editor().element);
  });

  it('pushes a new text into the editor without echoing it back', async () => {
    shell().text.set('{"id": 2}');
    await settle();
    expect(editor().text).toBe('{"id": 2}');
    expect(shell().changes).toEqual([]);
  });

  it('emits textChange when the editor content is edited', async () => {
    editor().type('{"id": 3}');
    await settle();
    expect(shell().changes).toEqual(['{"id": 3}']);
  });

  it('passes read-only and wrap to the editor, at creation and on change', async () => {
    expect(editor().readOnly).toBe(false);
    expect(editor().wrap).toBe(true);
    shell().readOnly.set(true);
    shell().wrap.set(false);
    await settle();
    expect(editor().readOnly).toBe(true);
    expect(editor().wrap).toBe(false);
  });

  it('forwards Ctrl+Enter and Ctrl+S from a template editor', () => {
    editor().options.onSend?.();
    editor().options.onSave();
    expect(shell().sends).toBe(1);
    expect(shell().saves).toBe(1);
  });

  it('destroys the editor with the component', () => {
    fixture.destroy();
    expect(editor().destroyed).toBe(true);
  });
});

describe('CodeFrame without template', () => {
  it('binds no send handler and starts read-only when asked', async () => {
    const factory = new FakeEditorFactory();
    TestBed.configureTestingModule({
      imports: [CodeFrame],
      providers: [{ provide: EditorFactory, useValue: factory }],
    });
    const fixture = TestBed.createComponent(CodeFrame);
    fixture.componentRef.setInput('text', 'plain');
    fixture.componentRef.setInput('label', 'Response body');
    fixture.componentRef.setInput('readOnly', true);
    fixture.componentRef.setInput('wrap', false);
    await fixture.whenStable();
    await new Promise((r) => setTimeout(r));
    const [editor] = factory.created;
    expect(editor.options.testId).toBe('code-frame-content');
    expect(editor.options.onSend).toBeUndefined();
    expect(editor.readOnly).toBe(true);
    expect(editor.wrap).toBe(false);
  });
});
