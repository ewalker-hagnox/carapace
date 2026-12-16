import { Service } from '@angular/core';
import type { EnvironmentKind, RequestDefinition } from './config.models';
import { invokeCommand } from './ipc-error';

/** A header as Rust sent it; `value` is already masked where a secret was substituted. */
export interface SentHeader {
  name: string;
  value: string;
  automatic: boolean;
}

export type SecretPlace = 'query' | 'header' | 'body' | 'auth';

export type HttpBody =
  | {
      kind: 'text';
      text: string;
      contentType: string | null;
      shownBytes: number;
      totalBytes: number;
      truncated: boolean;
      stoppedAtCap: boolean;
    }
  | { kind: 'binary'; contentType: string | null; totalBytes: number; stoppedAtCap: boolean }
  | { kind: 'empty' };

/** Every string is masked by Rust: no secret value reaches the webview. */
export interface HttpResult {
  responseId: string;
  status: number;
  reason: string;
  httpVersion: string;
  durationMs: number;
  /** `body` is decoded, `received` is on the wire. */
  sizes: { headers: number; body: number; received: number };
  headers: [string, string][];
  body: HttpBody;
  redactedNames: string[];
  sent: {
    method: string;
    url: string;
    headers: SentHeader[];
    bodyPreview: string | null;
    secrets: { name: string; where: SecretPlace }[];
  };
  redirects: { status: number; url: string }[];
  droppedAuthHosts: string[];
  environment: { id: string; name: string; kind: EnvironmentKind } | null;
}

/** HTTP requests: sends a draft and manages the responses Rust keeps in memory. */
@Service()
export class HttpService {
  /** `sendId` is chosen by the caller, so a send can be cancelled before it answers. */
  send(
    requestId: string,
    draft: RequestDefinition,
    environmentId: string | null,
    sendId: string,
  ): Promise<HttpResult> {
    return invokeCommand<HttpResult>('send_request', {
      requestId,
      draft,
      environmentId,
      sendId,
    });
  }

  /** Never fails: an unknown id is a no-op. */
  async cancel(sendId: string): Promise<void> {
    await invokeCommand<null>('cancel_request', { sendId }).catch(() => undefined);
  }

  /** Rust opens the save dialog; the base name of the written file, null when cancelled. */
  saveBody(responseId: string): Promise<string | null> {
    return invokeCommand<string | null>('save_response_body', { responseId });
  }

  /** Never fails. */
  async drop(responseId: string): Promise<void> {
    await invokeCommand<null>('drop_response', { responseId }).catch(() => undefined);
  }
}
