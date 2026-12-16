import type {
  EnvironmentView,
  HostInput,
  RequestDefinition,
  VariableKind,
  VariableView,
} from '../core/ipc/config.models';
import { authSecretNames, draftReferences } from '../features/requests/request-preview';
import { sortEnvironments } from './environment-kind';
import { hostReferences, type LayeredProject, parseTemplate } from './template';

/** What uses variables: hosts and HTTP requests. */
export type VariableUser = HostInput | RequestDefinition;

function isRequest(user: VariableUser): user is RequestDefinition {
  return 'method' in user;
}

/** A level a variable can be defined at; environments are those of the project. */
export type VariableLayer =
  | { readonly kind: 'global' }
  | { readonly kind: 'project' }
  | { readonly kind: 'environment'; readonly environment: EnvironmentView };

/**
 * What a host gets for one name in one column: the layer's own value, a value inherited from a
 * lower layer, nothing while something says it should exist (`missing`), or nothing (`none`).
 */
export type OverviewCell =
  | { readonly kind: 'value'; readonly variable: VariableView }
  | {
      readonly kind: 'inherited';
      readonly from: 'project' | 'global';
      readonly variable: VariableView;
    }
  | { readonly kind: 'missing' }
  | { readonly kind: 'none' };

/** Layers where the name is secret and where it is plain, when both happen. */
export interface KindConflict {
  readonly secret: readonly VariableLayer[];
  readonly plain: readonly VariableLayer[];
}

export interface OverviewRow {
  readonly name: string;
  readonly usedByHosts: boolean;
  readonly global: OverviewCell;
  /** What hosts get with No environment. */
  readonly project: OverviewCell;
  /** One per `VariablesOverview.environments`, same order. */
  readonly environments: readonly OverviewCell[];
  readonly conflict: KindConflict | null;
}

export interface VariablesOverview {
  /** Pipeline order (`sortEnvironments`). */
  readonly environments: readonly EnvironmentView[];
  readonly rows: readonly OverviewRow[];
}

const collator = new Intl.Collator(undefined, { numeric: true, sensitivity: 'base' });

function find(layer: readonly VariableView[], name: string): VariableView | null {
  return layer.find((v) => v.name === name) ?? null;
}

function names(layer: readonly VariableView[]): string[] {
  return layer.map((v) => v.name);
}

/**
 * References in password and passphrase fields, and in request auth secret fields: a variable
 * created for them must be secret.
 */
function secretFieldReferences(users: readonly VariableUser[]): Set<string> {
  const refs = new Set<string>();
  for (const host of users) {
    if (isRequest(host)) {
      authSecretNames(host).forEach((name) => refs.add(name));
      continue;
    }
    const fields =
      host.auth.kind === 'password'
        ? [host.auth.password]
        : host.auth.kind === 'key'
          ? [host.auth.passphrase]
          : [];
    for (const field of fields) {
      for (const segment of parseTemplate(field ?? '')) {
        if ('ref' in segment) {
          refs.add(segment.ref);
        }
      }
    }
  }
  return refs;
}

function referencedBy(users: readonly VariableUser[]): Set<string> {
  return new Set(
    users.flatMap((user) => (isRequest(user) ? draftReferences(user) : hostReferences(user))),
  );
}

function definedSomewhere(
  name: string,
  global: readonly VariableView[],
  project: LayeredProject,
): boolean {
  return (
    !!find(global, name) ||
    !!find(project.variables, name) ||
    (project.environments ?? []).some((e) => !!find(e.variables, name))
  );
}

function conflictOf(
  name: string,
  global: readonly VariableView[],
  project: LayeredProject,
  environments: readonly EnvironmentView[],
): KindConflict | null {
  const secret: VariableLayer[] = [];
  const plain: VariableLayer[] = [];
  const visit = (layer: VariableLayer, variables: readonly VariableView[]): void => {
    const found = find(variables, name);
    if (found) {
      (found.kind === 'secret' ? secret : plain).push(layer);
    }
  };
  visit({ kind: 'global' }, global);
  visit({ kind: 'project' }, project.variables);
  for (const environment of environments) {
    visit({ kind: 'environment', environment }, environment.variables);
  }
  return secret.length && plain.length ? { secret, plain } : null;
}

/**
 * The Overview of a project's Variables tab: one row per name defined in the project or one of
 * its environments, plus global names and undefined names its hosts and requests use.
 */
export function variablesOverview(
  global: readonly VariableView[],
  project: LayeredProject,
  hosts: readonly VariableUser[],
): VariablesOverview {
  const environments = sortEnvironments(project.environments ?? []);
  const used = referencedBy(hosts);
  const rowNames = new Set<string>([
    ...names(global).filter((name) => used.has(name)),
    ...names(project.variables),
    ...environments.flatMap((e) => names(e.variables)),
    ...used,
  ]);

  const rows = [...rowNames]
    .sort((a, b) => collator.compare(a, b))
    .map((name): OverviewRow => {
      const usedByHosts = used.has(name);
      const inGlobal = find(global, name);
      const inProject = find(project.variables, name);
      const fallback = (): OverviewCell | null =>
        inProject
          ? { kind: 'inherited', from: 'project', variable: inProject }
          : inGlobal
            ? { kind: 'inherited', from: 'global', variable: inGlobal }
            : null;
      const definedInEnvironment = environments.some((e) => !!find(e.variables, name));
      const nowhere = !definedSomewhere(name, global, project);

      const projectCell: OverviewCell = inProject
        ? { kind: 'value', variable: inProject }
        : inGlobal
          ? { kind: 'inherited', from: 'global', variable: inGlobal }
          : usedByHosts && nowhere
            ? { kind: 'missing' }
            : { kind: 'none' };

      return {
        name,
        usedByHosts,
        global: inGlobal ? { kind: 'value', variable: inGlobal } : { kind: 'none' },
        project: projectCell,
        environments: environments.map((environment): OverviewCell => {
          const own = find(environment.variables, name);
          if (own) {
            return { kind: 'value', variable: own };
          }
          return (
            fallback() ??
            (definedInEnvironment || usedByHosts ? { kind: 'missing' } : { kind: 'none' })
          );
        }),
        conflict: conflictOf(name, global, project, environments),
      };
    });
  return { environments, rows };
}

export interface NamedKind {
  readonly name: string;
  readonly kind: VariableKind;
}

/** What the "missing" notification of an environment layer lists. */
export interface EnvironmentGaps {
  /** Defined in another environment, and neither the project nor the global level has it. */
  readonly others: readonly NamedKind[];
  /** Used by the project's hosts and defined at no level at all. */
  readonly nowhere: readonly NamedKind[];
}

export function environmentGaps(
  global: readonly VariableView[],
  project: LayeredProject,
  environmentId: string,
  hosts: readonly VariableUser[],
): EnvironmentGaps {
  const environments = sortEnvironments(project.environments ?? []);
  const current = environments.find((e) => e.id === environmentId);
  if (!current) {
    return { others: [], nowhere: [] };
  }
  const covered = (name: string): boolean =>
    !!find(current.variables, name) || !!find(project.variables, name) || !!find(global, name);
  const others = new Map<string, VariableKind>();
  for (const environment of environments) {
    if (environment === current) {
      continue;
    }
    for (const variable of environment.variables) {
      if (!covered(variable.name) && !others.has(variable.name)) {
        others.set(variable.name, variable.kind);
      }
    }
  }
  const secretRefs = secretFieldReferences(hosts);
  const nowhere = [...referencedBy(hosts)]
    .filter((name) => !definedSomewhere(name, global, project))
    .map((name): NamedKind => ({ name, kind: secretRefs.has(name) ? 'secret' : 'plain' }));
  const byName = (a: NamedKind, b: NamedKind): number => collator.compare(a.name, b.name);
  return {
    others: [...others].map(([name, kind]) => ({ name, kind })).sort(byName),
    nowhere: nowhere.sort(byName),
  };
}

/**
 * The kind a new row named `name` should start with: the kind it has at another level (the
 * environments in order first, then project, then global), else secret when a host uses it in a
 * password or passphrase field, or a request in an auth secret field.
 */
export function suggestedKind(
  name: string,
  global: readonly VariableView[],
  project: LayeredProject,
  hosts: readonly VariableUser[],
): VariableKind {
  const layers = [
    ...sortEnvironments(project.environments ?? []).map((e) => e.variables),
    project.variables,
    global,
  ];
  for (const layer of layers) {
    const found = find(layer, name);
    if (found) {
      return found.kind;
    }
  }
  return secretFieldReferences(hosts).has(name) ? 'secret' : 'plain';
}

/** Why a name of the edited layer matters elsewhere, shown as a hint in its row. */
export type LayerHint =
  | { readonly kind: 'overridesProject' }
  | { readonly kind: 'overridesGlobal' }
  | { readonly kind: 'overriddenIn'; readonly environments: readonly EnvironmentView[] };

/**
 * Hints by name for the rows of one layer: in an environment, the names it takes over from the
 * project or global level; in the project layer, the names environments redefine.
 */
export function layerHints(
  global: readonly VariableView[],
  project: LayeredProject,
  layer: { readonly kind: 'project' } | { readonly kind: 'environment' },
): Map<string, LayerHint> {
  const hints = new Map<string, LayerHint>();
  if (layer.kind === 'environment') {
    for (const name of names(global)) {
      hints.set(name, { kind: 'overridesGlobal' });
    }
    for (const name of names(project.variables)) {
      hints.set(name, { kind: 'overridesProject' });
    }
    return hints;
  }
  const environments = sortEnvironments(project.environments ?? []);
  for (const name of names(project.variables)) {
    const redefining = environments.filter((e) => !!find(e.variables, name));
    if (redefining.length) {
      hints.set(name, { kind: 'overriddenIn', environments: redefining });
    }
  }
  return hints;
}

/** Where a secret variable a host of the project can reference is defined. */
export interface SecretLocation {
  readonly name: string;
  readonly global: boolean;
  readonly project: boolean;
  /** Pipeline order. */
  readonly environments: readonly EnvironmentView[];
}

/** Every secret variable of the global level, the project and its environments, by name. */
export function secretVariableLocations(
  global: readonly VariableView[],
  project: LayeredProject | null,
): SecretLocation[] {
  const environments = sortEnvironments(project?.environments ?? []);
  const isSecret = (layer: readonly VariableView[], name: string): boolean =>
    find(layer, name)?.kind === 'secret';
  const all = new Set<string>();
  for (const layer of [global, project?.variables ?? [], ...environments.map((e) => e.variables)]) {
    for (const variable of layer) {
      if (variable.kind === 'secret') {
        all.add(variable.name);
      }
    }
  }
  return [...all]
    .sort((a, b) => a.localeCompare(b))
    .map((name) => ({
      name,
      global: isSecret(global, name),
      project: isSecret(project?.variables ?? [], name),
      environments: environments.filter((e) => isSecret(e.variables, name)),
    }));
}
