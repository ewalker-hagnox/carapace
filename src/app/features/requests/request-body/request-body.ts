import { Component, computed, inject, input } from '@angular/core';
import { TranslocoPipe } from '@jsverse/transloco';
import {
  TuiButton,
  TuiHint,
  TuiInput,
  TuiLabel,
  TuiNotification,
  TuiTextfield,
} from '@taiga-ui/core';
import { TuiSegmented } from '@taiga-ui/kit';
import { LanguageService } from '../../../core/i18n/language';
import type { RequestBodyKind, RequestRow } from '../../../core/ipc/config.models';
import { formatSize } from '../../files/file-list';
import { CodeFrame } from '../code-frame/code-frame';
import { KvTable } from '../kv-table/kv-table';
import type { RequestDoc } from '../request-doc';
import {
  BODY_KINDS,
  formatJson,
  jsonErrorLine,
  MAX_BODY_BYTES,
  utf8Length,
} from '../request-model';

/** The Body section: kind, then the editor or the key/value table of that kind. */
@Component({
  imports: [
    CodeFrame,
    KvTable,
    TranslocoPipe,
    TuiButton,
    TuiHint,
    TuiInput,
    TuiLabel,
    TuiNotification,
    TuiSegmented,
    TuiTextfield,
  ],
  selector: 'app-request-body',
  styleUrl: './request-body.scss',
  templateUrl: './request-body.html',
})
export class RequestBody {
  private readonly language = inject(LanguageService);

  readonly doc = input.required<RequestDoc>();

  protected readonly kinds = BODY_KINDS;
  protected readonly body = computed(() => this.doc().draft().body);
  protected readonly kindIndex = computed(() => BODY_KINDS.indexOf(this.body().kind));
  protected readonly text = computed(() => {
    const body = this.body();
    return body.kind === 'raw' || body.kind === 'json' ? body.text : '';
  });
  protected readonly bytes = computed(() => utf8Length(this.text()));
  protected readonly size = computed(() => formatSize(this.bytes(), this.language.locale()));
  protected readonly tooLarge = computed(() => this.bytes() > MAX_BODY_BYTES);
  protected readonly jsonLine = computed(() =>
    this.body().kind === 'json' ? jsonErrorLine(this.text()) : null,
  );
  protected readonly envName = computed(() => this.doc().environment()?.name ?? null);

  protected setKind(kind: RequestBodyKind): void {
    this.doc().setBodyKind(kind);
  }

  protected setText(text: string): void {
    const body = this.body();
    if (body.kind === 'raw' || body.kind === 'json') {
      this.doc().setBody({ ...body, text });
    }
  }

  protected setContentType(contentType: string): void {
    const body = this.body();
    if (body.kind === 'raw') {
      this.doc().setBody({ ...body, contentType });
    }
  }

  protected setRows(rows: RequestRow[]): void {
    const body = this.body();
    if (body.kind === 'form') {
      this.doc().setBody({ kind: 'form', fields: rows });
    } else if (body.kind === 'multipart') {
      this.doc().setBody({ kind: 'multipart', parts: rows.map((r) => ({ ...r, kind: 'text' })) });
    }
  }

  protected format(): void {
    const pretty = formatJson(this.text());
    if (pretty !== null) {
      this.setText(pretty);
    }
  }

  protected send(): void {
    void this.doc().send();
  }

  protected save(): void {
    void this.doc().save();
  }
}
