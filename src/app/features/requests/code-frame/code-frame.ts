import {
  afterNextRender,
  Component,
  DestroyRef,
  effect,
  ElementRef,
  inject,
  input,
  output,
  signal,
  untracked,
  viewChild,
} from '@angular/core';
import { editorPhrases } from '../../editor/editor-docs';
import { type CodeEditor, EditorFactory } from '../../editor/editor-factory';
import type { LanguageId } from '../../editor/language';

/**
 * A CodeMirror editor in a bordered frame (request body, response viewers). Taiga has no code
 * editor; the frame is layout CSS around the existing lazy adapter.
 */
@Component({
  selector: 'app-code-frame',
  styleUrl: './code-frame.scss',
  templateUrl: './code-frame.html',
  host: {
    '[attr.data-testid]': 'testId()',
    '[attr.data-language]': 'language()',
  },
})
export class CodeFrame {
  private readonly factory = inject(EditorFactory);
  private readonly container = viewChild.required<ElementRef<HTMLElement>>('container');

  readonly text = input.required<string>();
  readonly language = input<LanguageId>('plain');
  readonly readOnly = input(false);
  readonly wrap = input(true);
  readonly label = input.required<string>();
  readonly testId = input<string>('code-frame');
  /** Marks `${name}` and binds Ctrl+Enter to `send`. */
  readonly template = input(false);
  readonly textChange = output<string>();
  readonly send = output<void>();
  readonly save = output<void>();
  readonly toggleWrap = output<void>();

  private readonly editor = signal<CodeEditor | null>(null);
  /** What the editor holds, so an echo of its own change is not written back. */
  private current = '';
  private destroyed = false;

  constructor() {
    const destroyRef = inject(DestroyRef);
    destroyRef.onDestroy(() => {
      this.destroyed = true;
      this.editor()?.destroy();
    });
    // Required inputs are only readable once the first change detection has set them.
    afterNextRender(() => void this.create());
    effect(() => {
      const editor = this.editor();
      const text = this.text();
      if (editor && text !== this.current) {
        this.current = text;
        editor.replace(text);
      }
    });
    effect(() => this.editor()?.setLanguage(this.language()));
    effect(() => this.editor()?.setWrap(this.wrap()));
    effect(() => this.editor()?.setReadOnly(this.readOnly()));
    effect(() => this.editor()?.setTexts(this.label(), editorPhrases()));
  }

  focus(): void {
    this.editor()?.focus();
  }

  private async create(): Promise<void> {
    const text = untracked(this.text);
    const template = untracked(this.template);
    const editor = await this.factory.create({
      text,
      language: untracked(this.language),
      readOnly: untracked(this.readOnly),
      wrap: untracked(this.wrap),
      label: untracked(this.label),
      phrases: editorPhrases(),
      references: template,
      testId: `${untracked(this.testId)}-content`,
      onChange: () => {
        const editor = this.editor();
        if (!editor) {
          return;
        }
        const next = editor.snapshot().text;
        if (next !== this.current) {
          this.current = next;
          this.textChange.emit(next);
        }
      },
      onSave: () => this.save.emit(),
      onToggleWrap: () => this.toggleWrap.emit(),
      ...(template ? { onSend: () => this.send.emit() } : {}),
    });
    if (this.destroyed) {
      editor.destroy();
      return;
    }
    this.current = editor.snapshot().text;
    editor.attach(this.container().nativeElement);
    this.editor.set(editor);
  }
}
