import { signal, type WritableSignal } from '@angular/core';
import type { HostConnection } from './ssh';
import type { ConnectionState, EndReason } from './ssh.models';

/** Spec ids follow the app's: `host` without environment, `host:env` with one. */
function owner(connectionId: string): Omit<HostConnection, 'state'> {
  const at = connectionId.indexOf(':');
  return at < 0
    ? { connectionId, hostId: connectionId, environmentId: null }
    : {
        connectionId,
        hostId: connectionId.slice(0, at),
        environmentId: connectionId.slice(at + 1),
      };
}

/** Spec fixture: the read side of `SshService` over a states signal. */
export function fakeSsh(
  states: WritableSignal<Record<string, ConnectionState>> = signal({}),
  endReasons: WritableSignal<Record<string, EndReason>> = signal({}),
) {
  const all = (): HostConnection[] =>
    Object.entries(states()).map(([id, state]) => ({ ...owner(id), state }));
  return {
    states,
    endReasons,
    stateOf: (id: string): ConnectionState => states()[id] ?? 'idle',
    connectionsOf: (hostId: string) => all().filter((c) => c.hostId === hostId),
    connected: () => all().filter((c) => c.state === 'connected'),
    ended: (id: string, reason: EndReason) => {
      endReasons.update((r) => ({ ...r, [id]: reason }));
      states.update((s) => ({ ...s, [id]: 'idle' }));
    },
  };
}
