import type { ConnectionState, EndReason } from '../../core/ipc/ssh.models';
import { uiText } from '../../shared/ui-text';

/** Request tabs use `idle`, `sending` and `failed`. */
export type TabStatusKind =
  'connecting' | 'connected' | 'lost' | 'ended' | 'idle' | 'sending' | 'failed';

export interface TabStatus {
  readonly kind: TabStatusKind;
  /** English word, also the identifier `statusWord` translates. */
  readonly word: string;
  /** Why a request failed, already translated. */
  readonly reason?: string;
}

export type TerminalRunState = 'opening' | 'open' | 'ended';
export type TerminalEndReason = 'exited' | 'closed' | 'connectionLost';
export type EditorPhase = 'loading' | 'saving' | 'ready';

const LOST: TabStatus = { kind: 'lost', word: 'Connection lost' };
const CONNECTED: TabStatus = { kind: 'connected', word: 'Connected' };

function opening(state: ConnectionState): boolean {
  return state === 'connecting' || state === 'authenticating' || state === 'awaitingHostKey';
}

/** Files and editor tabs show their host's connection. */
export function connectionTabStatus(state: ConnectionState, end: EndReason | undefined): TabStatus {
  if (state === 'connected') {
    return CONNECTED;
  }
  if (opening(state)) {
    return { kind: 'connecting', word: 'Connecting…' };
  }
  return end === 'lost' ? LOST : { kind: 'ended', word: 'Disconnected' };
}

export function terminalTabStatus(
  run: TerminalRunState,
  reason: TerminalEndReason | null,
  end: EndReason | undefined,
): TabStatus {
  if (run === 'opening') {
    return { kind: 'connecting', word: 'Connecting…' };
  }
  if (run === 'open') {
    return CONNECTED;
  }
  if (reason === 'connectionLost' || (reason === 'closed' && end === 'lost')) {
    return LOST;
  }
  return { kind: 'ended', word: end === 'user' ? 'Disconnected' : 'Session ended' };
}

export function editorTabStatus(
  phase: EditorPhase,
  state: ConnectionState,
  end: EndReason | undefined,
): TabStatus {
  if (phase === 'loading') {
    return { kind: 'connecting', word: 'Loading…' };
  }
  if (phase === 'saving') {
    return { kind: 'connecting', word: 'Saving…' };
  }
  return connectionTabStatus(state, end);
}

const WORD_KEYS: Readonly<Record<string, string>> = {
  'Connecting…': 'connecting',
  Connected: 'connected',
  'Connection lost': 'lost',
  Disconnected: 'disconnected',
  'Session ended': 'ended',
  'Loading…': 'loading',
  'Saving…': 'saving',
};

export const REQUEST_IDLE: TabStatus = { kind: 'idle', word: '' };
export const REQUEST_SENDING: TabStatus = { kind: 'sending', word: 'Sending…' };

export function requestFailed(reason: string): TabStatus {
  return { kind: 'failed', word: 'Failed', reason };
}

/** The status word in the active language; `word` stays the English identifier. */
export function statusWord(status: TabStatus): string {
  if (status.kind === 'idle') {
    return '';
  }
  if (status.kind === 'sending') {
    return uiText('requests.tab.sending');
  }
  if (status.kind === 'failed') {
    return uiText('requests.tab.failed', { reason: status.reason ?? '' });
  }
  const key = WORD_KEYS[status.word];
  return key ? uiText(`workspace.status.${key}`) : status.word;
}
