import type { BackendText } from './backend-text';

/** A string with `${name}` variable references; `$$` is a literal `$`. */
export type Template = string;

export type VariableKind = 'plain' | 'secret';

/** `value` is null for a secret: its value never leaves the keychain, `hasValue` tells whether one is set. */
export interface VariableView {
  name: string;
  kind: VariableKind;
  value: string | null;
  hasValue: boolean;
}

/** `secretValue` is a newly typed value; null or absent keeps the stored one. */
export interface VariableInput {
  name: string;
  kind: VariableKind;
  value?: string | null;
  secretValue?: string | null;
}

export type VariableScope =
  | { kind: 'global' }
  | { kind: 'project'; projectId: string }
  | { kind: 'environment'; projectId: string; environmentId: string };

/** Secret fields are null (saved connection secret or prompt) or a single `${name}` reference. */
export type AuthMethod =
  | { kind: 'password'; password: Template | null }
  | { kind: 'key'; keyPath: Template; passphrase: Template | null }
  | { kind: 'agent' };

export interface HostInput {
  name: string;
  hostname: Template;
  port: Template;
  username: Template;
  auth: AuthMethod;
}

/** `projectId: null` is Home; `parentId: null` is the root of the scope, else a collection id. */
export interface NodePlacement {
  projectId: string | null;
  parentId: string | null;
}

export interface Host extends HostInput, NodePlacement {
  kind: 'host';
  id: string;
}

export interface Collection extends NodePlacement {
  kind: 'collection';
  id: string;
  name: string;
}

export interface RequestRow {
  name: Template;
  value: Template;
  enabled: boolean;
}

export type RequestBody =
  | { kind: 'none' }
  | { kind: 'raw'; text: Template; contentType: Template }
  | { kind: 'json'; text: Template }
  | { kind: 'form'; fields: RequestRow[] }
  | { kind: 'multipart'; parts: (RequestRow & { kind: 'text' })[] };

export type RequestBodyKind = RequestBody['kind'];

/** Secret fields hold exactly one `${name}` of a secret variable, or null when not picked yet. */
export type RequestAuth =
  | { kind: 'none' }
  | { kind: 'basic'; username: Template; password: Template | null }
  | { kind: 'bearer'; token: Template | null };

export type RequestAuthKind = RequestAuth['kind'];

export interface RequestSettings {
  followRedirects: boolean;
  timeoutSecs: number;
}

export type HttpMethod = 'GET' | 'POST' | 'PUT' | 'PATCH' | 'DELETE' | 'HEAD' | 'OPTIONS';

/** The URL is stored without the enabled query rows; Rust appends them, encoded, at send. */
export interface RequestDefinition {
  method: HttpMethod;
  url: Template;
  query: RequestRow[];
  headers: RequestRow[];
  body: RequestBody;
  auth: RequestAuth;
  settings: RequestSettings;
}

export interface RequestNode extends RequestDefinition, NodePlacement {
  kind: 'request';
  id: string;
  name: string;
}

export type ConfigNode = Collection | Host | RequestNode;

export interface DeletedNodes {
  collectionIds: string[];
  hostIds: string[];
  /** Absent from older backends. */
  requestIds?: string[];
}

/** `nodes` is the moved node and its whole subtree after the move. */
export interface MoveResult {
  nodes: ConfigNode[];
  scopeChanged: boolean;
}

export type EnvironmentKind = 'production' | 'staging' | 'development' | 'other';

/** A named set of variable values of one project; secret values stay in the keychain. */
export interface EnvironmentView {
  id: string;
  name: string;
  kind: EnvironmentKind;
  variables: VariableView[];
}

export interface Project {
  id: string;
  name: string;
  variables: VariableView[];
  /** Any order: the frontend sorts them (`sortEnvironments`). */
  environments: EnvironmentView[];
  /** Null is "No environment". */
  activeEnvironmentId: string | null;
}

export interface ConfigView {
  variables: VariableView[];
  projects: Project[];
  nodes: ConfigNode[];
}

/** Plain fields after template resolution, null when they can't be resolved; never secret values. */
export interface ResolvedHost {
  hostname: string | null;
  port: number | string | null;
  username: string | null;
  keyPath: string | null;
  missing: string[];
  errors: BackendText[];
}

export type CommandErrorCode =
  | 'not_found'
  | 'invalid_input'
  | 'conflict'
  | 'io'
  | 'corrupt_config'
  | 'host_key_rejected'
  | 'auth_failed'
  | 'unsupported'
  | 'timeout'
  | 'network'
  | 'host_key_changed'
  | 'host_key_revoked'
  | 'secret_required'
  | 'invalid_passphrase'
  | 'keychain_unavailable'
  | 'not_connected'
  | 'busy'
  | 'permission_denied'
  | 'already_exists'
  | 'not_empty'
  | 'too_large'
  | 'missing_variables'
  | 'cancelled'
  | 'not_text'
  | 'partial_write'
  | 'channel_refused'
  | 'pty_refused'
  | 'shell_refused'
  | 'subsystem_refused'
  | 'large_file'
  | 'sensitive'
  | 'blocked_type'
  | 'app_not_found'
  | 'app_not_editor'
  | 'app_failed'
  | 'host_changed'
  | 'not_regular_file'
  | 'not_uploaded'
  | 'import_format'
  | 'import_version'
  | 'import_malformed'
  | 'import_invalid'
  | 'import_secret_value'
  | 'update_unavailable'
  | 'signature_invalid'
  | 'install_failed'
  | 'nothing_downloaded'
  | 'restart_required'
  | 'secret_not_set'
  | 'invalid_url'
  | 'secret_in_url'
  | 'tls'
  | 'too_many_redirects'
  | 'protocol';

export type IpcErrorCode = CommandErrorCode | 'unknown';

export interface CommandError extends BackendText {
  code: CommandErrorCode;
}
