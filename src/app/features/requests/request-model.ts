import type {
  RequestBody,
  RequestBodyKind,
  RequestDefinition,
  RequestNode,
  RequestRow,
} from '../../core/ipc/config.models';

export { HTTP_METHODS, methodAppearance, methodShort } from './http-method';

export const BODY_KINDS: readonly RequestBodyKind[] = ['none', 'raw', 'json', 'form', 'multipart'];

/** Limits of the stored definition, checked again by Rust. */
export const MAX_ROWS = 100;
export const MAX_BODY_BYTES = 1024 * 1024;
export const TIMEOUT_MIN = 1;
export const TIMEOUT_MAX = 300;

export function emptyBody(kind: RequestBodyKind): RequestBody {
  switch (kind) {
    case 'raw':
      return { kind, text: '', contentType: 'text/plain' };
    case 'json':
      return { kind, text: '' };
    case 'form':
      return { kind, fields: [] };
    case 'multipart':
      return { kind, parts: [] };
    default:
      return { kind: 'none' };
  }
}

export function definitionOf(node: RequestNode): RequestDefinition {
  const { method, url, query, headers, body, auth, settings } = node;
  return structuredClone({ method, url, query, headers, body, auth, settings });
}

export function sameDefinition(a: RequestDefinition, b: RequestDefinition): boolean {
  return JSON.stringify(a) === JSON.stringify(b);
}

export function enabledRows(rows: readonly RequestRow[]): RequestRow[] {
  return rows.filter((r) => r.enabled);
}

/** The key/value rows of the body, null for a text body or none. */
export function bodyRows(body: RequestBody): readonly RequestRow[] | null {
  if (body.kind === 'form') {
    return body.fields;
  }
  return body.kind === 'multipart' ? body.parts : null;
}

export type StatusClass = '1xx' | '2xx' | '3xx' | '4xx' | '5xx';

export function statusClass(status: number): StatusClass {
  const hundreds = Math.min(5, Math.max(1, Math.floor(status / 100)));
  return `${hundreds}xx` as StatusClass;
}

export function statusAppearance(status: number): string {
  switch (statusClass(status)) {
    case '2xx':
      return 'positive';
    case '4xx':
      return 'warning';
    case '5xx':
      return 'negative';
    default:
      return 'info';
  }
}

/** "124 ms", "1.2 s" above a second. */
export function formatDuration(ms: number, locale = 'en-US'): string {
  if (ms < 1000) {
    return `${Math.round(ms)} ms`;
  }
  const seconds = new Intl.NumberFormat(locale, {
    minimumFractionDigits: 1,
    maximumFractionDigits: 1,
  }).format(ms / 1000);
  return `${seconds} s`;
}

/** UTF-8 byte length. */
export function utf8Length(text: string): number {
  return new TextEncoder().encode(text).length;
}

/** The line of the first JSON syntax error after replacing references, null when it parses. */
export function jsonErrorLine(text: string): number | null {
  if (!text.trim()) {
    return null;
  }
  // `${id}` without quotes is common in a template body: a placeholder value keeps it parseable.
  const replaced = text.replace(/\$\{[A-Za-z_][A-Za-z0-9_.-]{0,63}\}/g, '0');
  try {
    JSON.parse(replaced);
    return null;
  } catch (err) {
    const message = err instanceof Error ? err.message : '';
    const line = /line (\d+)/.exec(message)?.[1];
    if (line) {
      return Number(line);
    }
    const position = /position (\d+)/.exec(message)?.[1];
    if (position) {
      return replaced.slice(0, Number(position)).split('\n').length;
    }
    return 1;
  }
}

/**
 * JSON formatted with two spaces, references kept: each `${name}` outside a string is swapped for a
 * unique placeholder string and put back unquoted. Null when it does not parse.
 */
export function formatJson(text: string): string | null {
  const refs: string[] = [];
  let inString = false;
  let out = '';
  for (let i = 0; i < text.length; i++) {
    const ch = text[i];
    if (inString) {
      out += ch;
      if (ch === '\\') {
        out += text[++i] ?? '';
      } else if (ch === '"') {
        inString = false;
      }
      continue;
    }
    if (ch === '"') {
      inString = true;
      out += ch;
      continue;
    }
    const ref = /^\$\{[A-Za-z_][A-Za-z0-9_.-]{0,63}\}/.exec(text.slice(i))?.[0];
    if (ref) {
      out += `"\\u0001${refs.length}\\u0001"`;
      refs.push(ref);
      i += ref.length - 1;
      continue;
    }
    out += ch;
  }
  try {
    const pretty = JSON.stringify(JSON.parse(out), null, 2);
    return pretty.replace(/"\\u0001(\d+)\\u0001"/g, (_, n: string) => refs[Number(n)]);
  } catch {
    return null;
  }
}

/** Response bodies are pretty-printed up to this size. */
export const PRETTY_LIMIT = 1024 * 1024;

export function isJsonType(contentType: string | null): boolean {
  const type = (contentType ?? '').split(';')[0].trim().toLowerCase();
  return type.endsWith('/json') || type.endsWith('+json');
}

/** Pretty JSON of a response text, null when it is not JSON. */
export function prettyResponse(text: string): string | null {
  try {
    return JSON.stringify(JSON.parse(text), null, 2);
  } catch {
    return null;
  }
}
