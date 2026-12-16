import type { RequestDefinition, RequestRow, VariableView } from '../../core/ipc/config.models';
import {
  invalidReference,
  lookupVariable,
  parseTemplate,
  secretReferenceName,
  type VariableLayers,
} from '../../shared/template';
import { uiText } from '../../shared/ui-text';
import { bodyRows, enabledRows } from './request-model';

export const MASK = '••••••';

const LOCAL_HOSTS = new Set(['localhost', '127.0.0.1', '[::1]', '::1']);

export type PreviewState = 'ok' | 'missing' | 'error' | 'empty';

export interface RequestPreview {
  readonly state: PreviewState;
  /** Resolved URL with the enabled query rows; secret values are `MASK`. */
  readonly url: string;
  /** Names no layer defines, over every field of the draft, sorted. */
  readonly missing: readonly string[];
  /** The first problem, already translated. */
  readonly error: string | null;
  /** Secret variables the draft uses. */
  readonly secrets: readonly string[];
  /** Host a secret would go to over plain HTTP, null when none. */
  readonly plainHttpHost: string | null;
}

/** Every reference of the draft, enabled rows only. */
export function draftReferences(draft: RequestDefinition): string[] {
  const names = new Set<string>();
  for (const template of textFields(draft)) {
    for (const segment of parseTemplate(template)) {
      if ('ref' in segment) {
        names.add(segment.ref);
      }
    }
  }
  return [...names];
}

function rowTexts(rows: readonly RequestRow[]): string[] {
  return enabledRows(rows).flatMap((r) => [r.name, r.value]);
}

function textFields(draft: RequestDefinition): string[] {
  const fields = [draft.url, ...rowTexts(draft.query), ...rowTexts(draft.headers)];
  const { body, auth } = draft;
  if (body.kind === 'raw') {
    fields.push(body.text, body.contentType);
  } else if (body.kind === 'json') {
    fields.push(body.text);
  } else {
    fields.push(...rowTexts(bodyRows(body) ?? []));
  }
  if (auth.kind === 'basic') {
    fields.push(auth.username, auth.password ?? '');
  } else if (auth.kind === 'bearer') {
    fields.push(auth.token ?? '');
  }
  return fields;
}

/** Secret variable names used in an auth secret field: they count as secrets for `suggestedKind`. */
export function authSecretNames(draft: RequestDefinition): string[] {
  const { auth } = draft;
  const field = auth.kind === 'basic' ? auth.password : auth.kind === 'bearer' ? auth.token : null;
  const name = field ? secretReferenceName(field) : null;
  return name ? [name] : [];
}

/**
 * Mirrors the Rust rules for the preview line: a secret may sit in query values, headers, the
 * body and the auth fields, never in the URL itself or a query name. Rust is the authority.
 */
export function previewRequest(draft: RequestDefinition, layers: VariableLayers): RequestPreview {
  const missing = new Set<string>();
  const secrets = new Set<string>();
  const errors: string[] = [];
  const inUrl = new Set<string>();

  const resolve = (template: string, allowSecret: boolean): string => {
    const invalid = invalidReference(template);
    if (invalid) {
      errors.push(uiText('common.template.invalidReference', { ref: invalid }));
    }
    let value = '';
    for (const segment of parseTemplate(template)) {
      if ('text' in segment) {
        value += segment.text;
        continue;
      }
      const variable = lookupVariable(layers, segment.ref);
      if (!variable) {
        missing.add(segment.ref);
      } else if (variable.kind === 'secret') {
        secrets.add(segment.ref);
        if (!allowSecret) {
          inUrl.add(segment.ref);
        }
        value += MASK;
      } else {
        value += variable.value ?? '';
      }
    }
    return value;
  };

  const base = resolve(draft.url, false);
  const pairs = enabledRows(draft.query)
    .filter((r) => r.name || r.value)
    .map((r) => {
      const name = resolve(r.name, false);
      const value = resolve(r.value, true);
      return r.value ? `${name}=${value}` : name;
    });
  for (const row of enabledRows(draft.headers)) {
    resolve(row.name, false);
    resolve(row.value, true);
  }
  const { body, auth } = draft;
  if (body.kind === 'raw') {
    resolve(body.text, true);
    resolve(body.contentType, false);
  } else if (body.kind === 'json') {
    resolve(body.text, true);
  } else {
    for (const row of enabledRows(bodyRows(body) ?? [])) {
      resolve(row.name, false);
      resolve(row.value, true);
    }
  }
  if (auth.kind === 'basic') {
    resolve(auth.username, false);
  }
  const secretField =
    auth.kind === 'basic' ? auth.password : auth.kind === 'bearer' ? auth.token : null;
  if (secretField !== null) {
    checkSecretField(secretField, layers, missing, secrets, errors);
  }

  const hash = base.indexOf('#');
  const head = hash < 0 ? base : base.slice(0, hash);
  const url = pairs.length ? `${head}?${pairs.join('&')}${hash < 0 ? '' : base.slice(hash)}` : base;
  const sorted = [...missing].sort((a, b) => a.localeCompare(b));
  const used = [...secrets].sort((a, b) => a.localeCompare(b));
  const result = (state: PreviewState, error: string | null, host: string | null = null) => ({
    state,
    url,
    missing: sorted,
    error,
    secrets: used,
    plainHttpHost: host,
  });

  if (!draft.url.trim()) {
    return result('empty', null);
  }
  if (inUrl.size) {
    return result(
      'error',
      uiText('requests.preview.secretInUrl', { names: [...inUrl].sort().join(', ') }),
    );
  }
  if (errors.length) {
    return result('error', errors[0]);
  }
  if (sorted.length) {
    return result('missing', null);
  }
  let parsed: URL;
  try {
    parsed = new URL(url.replaceAll(MASK, 'x'));
  } catch {
    return result('error', uiText('requests.preview.invalidUrl', { reason: url }));
  }
  if (parsed.protocol !== 'http:' && parsed.protocol !== 'https:') {
    return result('error', uiText('requests.preview.invalidUrl', { reason: parsed.protocol }));
  }
  const plain =
    parsed.protocol === 'http:' && used.length && !LOCAL_HOSTS.has(parsed.hostname)
      ? parsed.hostname
      : null;
  return result('ok', null, plain);
}

/** An auth secret field holds exactly one `${name}` of a secret variable. */
function checkSecretField(
  template: string,
  layers: VariableLayers,
  missing: Set<string>,
  secrets: Set<string>,
  errors: string[],
): void {
  const name = secretReferenceName(template);
  if (!name) {
    errors.push(uiText('requests.auth.required'));
    return;
  }
  const variable = lookupVariable(layers, name);
  if (!variable) {
    missing.add(name);
  } else if (variable.kind !== 'secret') {
    errors.push(uiText('common.template.plainInSecret', { name }));
  } else {
    secrets.add(name);
  }
}

export type ReferenceLayer = 'environment' | 'project' | 'global';

export interface ReferenceHint {
  readonly name: string;
  /** Null for a secret or a missing name. */
  readonly value: string | null;
  readonly secret: boolean;
  readonly layer: ReferenceLayer | null;
}

function layerOf(layers: VariableLayers, name: string): ReferenceLayer | null {
  const has = (list: readonly VariableView[] | undefined) => !!list?.some((v) => v.name === name);
  if (has(layers.environment)) {
    return 'environment';
  }
  if (has(layers.project)) {
    return 'project';
  }
  return has(layers.global) ? 'global' : null;
}

/** What each reference of a value resolves to, for the value cell's tooltip. */
export function referenceHints(template: string, layers: VariableLayers): ReferenceHint[] {
  const seen = new Set<string>();
  const hints: ReferenceHint[] = [];
  for (const segment of parseTemplate(template)) {
    if (!('ref' in segment) || seen.has(segment.ref)) {
      continue;
    }
    seen.add(segment.ref);
    const variable = lookupVariable(layers, segment.ref);
    hints.push({
      name: segment.ref,
      value: variable && variable.kind === 'plain' ? (variable.value ?? '') : null,
      secret: variable?.kind === 'secret',
      layer: variable ? layerOf(layers, segment.ref) : null,
    });
  }
  return hints;
}
