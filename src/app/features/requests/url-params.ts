import type { RequestRow } from '../../core/ipc/config.models';
import { VARIABLE_NAME } from '../../shared/template';

export interface SplitUrl {
  /** The URL without its query, fragment included. */
  readonly base: string;
  /** Query rows in typed order, all enabled; empty pieces (`a=1&&b`) are left out. */
  readonly rows: readonly RequestRow[];
}

/** Index of the first `ch` outside a `${name}` reference, or -1. */
function indexOutsideReferences(text: string, ch: string, from = 0): number {
  for (let i = from; i < text.length; i++) {
    if (text[i] === '$' && text[i + 1] === '$') {
      i++;
      continue;
    }
    if (text[i] === '$' && text[i + 1] === '{') {
      const end = text.indexOf('}', i + 2);
      if (end > 0 && VARIABLE_NAME.test(text.slice(i + 2, end))) {
        i = end;
        continue;
      }
    }
    if (text[i] === ch) {
      return i;
    }
  }
  return -1;
}

/**
 * Splits what the URL field shows into the stored URL and the query rows. Values stay as typed
 * (templates, not decoded): Rust encodes them at send. Variable names cannot hold `?`, `&`, `=` or
 * `#`, so splitting a template on them never cuts a reference.
 */
export function splitUrl(text: string): SplitUrl {
  const question = indexOutsideReferences(text, '?');
  if (question < 0) {
    return { base: text, rows: [] };
  }
  const hash = indexOutsideReferences(text, '#', question);
  const query = text.slice(question + 1, hash < 0 ? undefined : hash);
  const fragment = hash < 0 ? '' : text.slice(hash);
  const rows: RequestRow[] = [];
  for (const piece of query.split('&')) {
    if (!piece) {
      continue;
    }
    const eq = piece.indexOf('=');
    rows.push(
      eq < 0
        ? { name: piece, value: '', enabled: true }
        : { name: piece.slice(0, eq), value: piece.slice(eq + 1), enabled: true },
    );
  }
  return { base: text.slice(0, question) + fragment, rows };
}

/** The URL field text: the stored URL with the enabled rows inserted before any fragment. */
export function joinUrl(base: string, rows: readonly RequestRow[]): string {
  const pieces = rows
    .filter((r) => r.enabled && (r.name || r.value))
    .map((r) => (r.value ? `${r.name}=${r.value}` : r.name));
  if (!pieces.length) {
    return base;
  }
  const hash = indexOutsideReferences(base, '#');
  const head = hash < 0 ? base : base.slice(0, hash);
  const fragment = hash < 0 ? '' : base.slice(hash);
  return `${head}?${pieces.join('&')}${fragment}`;
}

/**
 * The query rows after the URL field changed: parsed rows take the enabled rows' places in order,
 * extra ones are appended, enabled rows the field no longer has are removed. Disabled rows stay
 * where they are, since the field never shows them.
 */
export function mergeQuery(
  current: readonly RequestRow[],
  parsed: readonly RequestRow[],
): RequestRow[] {
  const next: RequestRow[] = [];
  let used = 0;
  for (const row of current) {
    if (!row.enabled) {
      next.push(row);
    } else if (used < parsed.length) {
      next.push(parsed[used++]);
    }
  }
  return [...next, ...parsed.slice(used)];
}
