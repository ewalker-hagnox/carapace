import { Component, computed, inject, input } from '@angular/core';
import { TranslocoPipe } from '@jsverse/transloco';
import { TuiTable } from '@taiga-ui/addon-table';
import { TuiItem } from '@taiga-ui/cdk';
import { TuiAccordion, TuiBadge } from '@taiga-ui/kit';
import type { RequestDefinition } from '../../../core/ipc/config.models';
import { UpdateStore } from '../../updates/update-store';
import { enabledRows } from '../request-model';

export interface AutoHeader {
  readonly name: string;
  /** Null when the value is only known at send time; `hint` says where it comes from. */
  readonly value: string | null;
  readonly hint: 'host' | 'length' | null;
  /** An enabled header of the request has the same name and replaces this one. */
  readonly overridden: boolean;
}

/** A user header with one of these names is refused at send (`headerReserved`), never used. */
const RESERVED: ReadonlySet<string> = new Set(['Content-Length']);

const BODY_TYPES: Readonly<Record<string, string>> = {
  json: 'application/json',
  form: 'application/x-www-form-urlencoded',
  multipart: 'multipart/form-data',
};

function urlHost(url: string | null): string | null {
  if (!url) {
    return null;
  }
  try {
    return new URL(url).host || null;
  } catch {
    return null;
  }
}

/**
 * The headers Rust adds at send time, in its order, unless the request sets them (`http::build`).
 * `url` is the resolved URL when the preview could resolve it. A secret never reaches this list: Authorization only shows a mask.
 */
export function automaticHeaders(
  draft: Pick<RequestDefinition, 'headers' | 'body' | 'auth'>,
  url: string | null,
  version: string | null,
): AutoHeader[] {
  const host = urlHost(url);
  const list: Omit<AutoHeader, 'overridden'>[] = [
    { name: 'Host', value: host, hint: host ? null : 'host' },
    { name: 'User-Agent', value: version ? `Carapace/${version}` : 'Carapace', hint: null },
    { name: 'Accept', value: '*/*', hint: null },
    { name: 'Accept-Encoding', value: 'gzip, deflate', hint: null },
  ];
  if (draft.auth.kind !== 'none') {
    list.push({ name: 'Authorization', value: '••••••', hint: null });
  }
  const body = draft.body;
  if (body.kind !== 'none') {
    const type =
      body.kind === 'raw' ? body.contentType.trim() || 'text/plain' : BODY_TYPES[body.kind];
    list.push({ name: 'Content-Type', value: type, hint: null });
    list.push({ name: 'Content-Length', value: null, hint: 'length' });
  }
  const own = new Set(enabledRows(draft.headers).map((row) => row.name.trim().toLowerCase()));
  return list.map((header) => ({
    ...header,
    overridden: !RESERVED.has(header.name) && own.has(header.name.toLowerCase()),
  }));
}

/** The read-only "Automatic headers" accordion under the request's own headers. */
@Component({
  imports: [TranslocoPipe, TuiAccordion, TuiBadge, TuiItem, TuiTable],
  selector: 'app-auto-headers',
  styleUrl: './auto-headers.scss',
  templateUrl: './auto-headers.html',
})
export class AutoHeaders {
  private readonly updates = inject(UpdateStore);

  readonly draft = input.required<Pick<RequestDefinition, 'headers' | 'body' | 'auth'>>();
  readonly url = input<string | null>(null);

  protected readonly headers = computed(() =>
    automaticHeaders(this.draft(), this.url(), this.updates.state()?.current ?? null),
  );
}
