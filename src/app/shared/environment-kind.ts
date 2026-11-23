import type { EnvironmentKind, EnvironmentView, Project } from '../core/ipc/config.models';
import { uiText } from './ui-text';

/** Pipeline order, used everywhere environments are listed. */
export const ENVIRONMENT_KINDS: readonly EnvironmentKind[] = [
  'development',
  'staging',
  'production',
  'other',
];

/** Production is solid: the pale `negative` badge was unreadable on the dark chrome. */
const APPEARANCES: Record<EnvironmentKind, string> = {
  production: 'primary-destructive',
  staging: 'warning',
  development: 'positive',
  other: 'neutral',
};

const WORDS: readonly (readonly [EnvironmentKind, readonly string[]])[] = [
  ['staging', ['preprod', 'preproduction']],
  ['production', ['prod', 'production', 'live', 'prd']],
  ['staging', ['staging', 'stage', 'stg', 'uat', 'qa']],
  ['development', ['dev', 'development', 'local', 'test']],
];

const collator = new Intl.Collator(undefined, { numeric: true, sensitivity: 'base' });

function words(name: string): Set<string> {
  const tokens = name
    .toLowerCase()
    .split(/[^a-z0-9]+/)
    .map((token) => token.replace(/\d+$/, ''))
    .filter(Boolean);
  const pairs = tokens.slice(1).map((token, i) => tokens[i] + token);
  return new Set([...tokens, ...pairs]);
}

/** Only prefills the kind in the dialog: the stored kind is what the user picked. */
export function guessEnvironmentKind(name: string): EnvironmentKind {
  const found = words(name);
  for (const [kind, candidates] of WORDS) {
    if (candidates.some((word) => found.has(word))) {
      return kind;
    }
  }
  return 'other';
}

export function environmentAppearance(kind: EnvironmentKind): string {
  return APPEARANCES[kind];
}

/** Production adds a shape, so the marker never relies on colour alone. */
export function environmentIcon(kind: EnvironmentKind): string {
  return kind === 'production' ? '@tui.shield-alert' : '';
}

export function kindLabel(kind: EnvironmentKind): string {
  return uiText(`environments.kind.${kind}`);
}

/** "Prod, production environment". */
export function environmentLabel(env: Pick<EnvironmentView, 'name' | 'kind'>): string {
  return uiText('environments.marker.label', { name: env.name, kind: env.kind });
}

export function compareEnvironments(
  a: Pick<EnvironmentView, 'name' | 'kind'>,
  b: Pick<EnvironmentView, 'name' | 'kind'>,
): number {
  const byKind = ENVIRONMENT_KINDS.indexOf(a.kind) - ENVIRONMENT_KINDS.indexOf(b.kind);
  return byKind || collator.compare(a.name, b.name);
}

export function sortEnvironments<T extends Pick<EnvironmentView, 'name' | 'kind'>>(
  envs: readonly T[],
): T[] {
  return [...envs].sort(compareEnvironments);
}

export function findEnvironment(
  project: Pick<Project, 'environments'> | null | undefined,
  environmentId: string | null | undefined,
): EnvironmentView | null {
  return (environmentId && project?.environments.find((e) => e.id === environmentId)) || null;
}

export function activeEnvironment(
  project: Pick<Project, 'environments' | 'activeEnvironmentId'> | null | undefined,
): EnvironmentView | null {
  return findEnvironment(project, project?.activeEnvironmentId);
}
