import type { HttpMethod } from '../../core/ipc/config.models';

/** Kept apart from the request model: the sidebar and the tab strip need only these. */
export const HTTP_METHODS: readonly HttpMethod[] = [
  'GET',
  'POST',
  'PUT',
  'PATCH',
  'DELETE',
  'HEAD',
  'OPTIONS',
];

const SHORT: Readonly<Record<HttpMethod, string>> = {
  GET: 'GET',
  POST: 'POST',
  PUT: 'PUT',
  PATCH: 'PATCH',
  DELETE: 'DEL',
  HEAD: 'HEAD',
  OPTIONS: 'OPT',
};

const APPEARANCE: Readonly<Record<HttpMethod, string>> = {
  GET: 'positive',
  POST: 'warning',
  PUT: 'info',
  PATCH: 'accent',
  DELETE: 'negative',
  HEAD: 'neutral',
  OPTIONS: 'neutral',
};

export function methodShort(method: HttpMethod): string {
  return SHORT[method];
}

/** Never `primary-destructive`: that look is the production marker's. */
export function methodAppearance(method: HttpMethod): string {
  return APPEARANCE[method];
}
