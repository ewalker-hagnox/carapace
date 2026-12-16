import type { IpcError } from '../../core/ipc/ipc-error';
import { textOf } from '../../shared/backend-text';
import { sentence } from '../../shared/save-error';
import { uiText } from '../../shared/ui-text';
import { mono, type Part, translateParts } from '../host-test/host-test-view';

export interface ResponseErrorView {
  readonly title: string;
  readonly detail: string;
  /** The same texts cut so host names render in mono. */
  readonly titleParts: readonly Part[];
  readonly detailParts: readonly Part[];
  /** A second line, such as the TLS "always verifies" note. */
  readonly note: string | null;
  /** The error is fixed in Variables: the view links to the right layer. */
  readonly variables: boolean;
}

export interface ResponseErrorContext {
  /** The environment the send went to. */
  readonly env?: string | null;
  /** Home requests see only the global variables. */
  readonly home?: boolean;
  readonly timeoutSecs?: number;
}

function text(value: unknown): string {
  if (Array.isArray(value)) {
    return value.filter((v) => typeof v === 'string').join(', ');
  }
  return typeof value === 'string' || typeof value === 'number' ? String(value) : '';
}

/** The last part of the error key: `errors.http.tls.expired` gives `expired`. */
function reason(error: IpcError): string {
  return error.key?.split('.').at(-1) ?? '';
}

function backend(error: IpcError): string {
  return sentence(textOf(error));
}

/** Title and detail of the response region's error state, by error code (spec S7 states). */
export function responseError(
  error: IpcError,
  context: ResponseErrorContext = {},
): ResponseErrorView {
  const params = error.params ?? {};
  const env = text(params['env']) || context.env || '';
  const host = text(params['host']);
  const plain = (value: string): Part[] => (value ? [{ text: value }] : []);
  const joined = (parts: readonly Part[]) => parts.map((p) => p.text).join('');
  const view = (
    title: string | readonly Part[],
    detail: string | readonly Part[],
    note: string | null = null,
    variables = false,
  ): ResponseErrorView => {
    const titleParts = typeof title === 'string' ? plain(title) : title;
    const detailParts = typeof detail === 'string' ? plain(detail) : detail;
    return {
      title: joined(titleParts),
      detail: joined(detailParts),
      titleParts,
      detailParts,
      note,
      variables,
    };
  };
  /** A sentence naming the host, with the host in mono. */
  const withHost = (key: string) => translateParts(key, { host: mono(host) });
  switch (error.code) {
    case 'missing_variables': {
      const names = text(params['names']);
      const sent = Number(params['count']);
      const count = Number.isInteger(sent) && sent > 0 ? sent : names.split(',').length;
      const body = context.home
        ? uiText('requests.error.missingBodyHome', { names, count })
        : env
          ? uiText('requests.error.missingBody', { names, count, env })
          : uiText('requests.error.missingBodyNone', { names, count });
      const title = env
        ? uiText('requests.error.missingTitle', { env })
        : uiText('requests.error.missingTitleNone');
      return view(title, names ? body : backend(error), null, true);
    }
    case 'secret_not_set': {
      const name = text(params['name']);
      const detail = !name
        ? backend(error)
        : env
          ? uiText('requests.error.secretBody', { name, env })
          : uiText('requests.error.secretBodyNone', { name });
      return view(uiText('requests.error.secretTitle'), detail, null, true);
    }
    case 'invalid_url':
    case 'secret_in_url':
      return view(
        uiText('requests.error.invalidUrl'),
        uiText('requests.error.invalidUrlBody', { reason: backend(error).replace(/[.]$/, '') }),
      );
    case 'network':
      return view(
        host ? withHost('requests.error.network') : uiText('requests.error.failed'),
        uiText('requests.error.networkBody', { detail: backend(error) }),
      );
    case 'tls': {
      const why = reason(error);
      const detail =
        why === 'untrusted' && host
          ? withHost('requests.error.tlsUntrusted')
          : why === 'expired' && host
            ? withHost('requests.error.tlsExpired')
            : why === 'nameMismatch' && host
              ? withHost('requests.error.tlsName')
              : why === 'version'
                ? uiText('requests.error.tlsVersion')
                : backend(error);
      return view(uiText('requests.error.tls'), detail, uiText('requests.error.tlsAlways'));
    }
    case 'timeout': {
      const seconds = text(params['seconds']) || String(context.timeoutSecs ?? 30);
      return view(
        uiText('requests.error.timeout', { seconds }),
        uiText('requests.error.timeoutBody'),
      );
    }
    case 'too_many_redirects':
      return view(uiText('requests.error.redirects'), uiText('requests.error.redirectsBody'));
    case 'protocol':
      return view(uiText('requests.error.protocol'), backend(error));
    default:
      return view(uiText('requests.error.failed'), backend(error));
  }
}
