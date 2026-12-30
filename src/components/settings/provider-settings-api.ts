/**
 * The two commands that read and write a provider's settings files, and the
 * arithmetic over the layers they come back in.
 *
 * The server returns every file in the scope, parsed whole; this side decides
 * which one answers for a key (the effective value) and which one a change is
 * written to. A JSON `null` in a patch deletes the key.
 */
import type { DefaultKind, ProviderSchema } from '@/components/settings/provider-schema';
import { askProvider } from '@/workbench/ask-provider';
import type { ProviderDefaultsReply } from '@/workbench/model-rows';
import type { Provider, SettingsLayer } from '@/workbench/protocol';
import { sendCommand } from '@/workbench/use-session';

export type Layer = SettingsLayer;

export interface SettingsFile {
  layer: Layer;
  path: string;
  exists: boolean;
  writable: boolean;
  value: Record<string, unknown>;
}

export interface SettingsView {
  files: SettingsFile[];
}

/**
 * Whose settings. A project's MCP servers also need the account a chat there
 * runs on: an account may hold the folder's trust and servers of its own for
 * it, and it holds the sign-ins.
 */
export type Scope = { kind: 'account'; profileId?: string } | { kind: 'project'; projectPath: string; profileId?: string };

function wire(scope: Scope) {
  return scope.kind === 'account'
    ? { scope: 'account' as const, profileId: scope.profileId }
    : { scope: 'project' as const, projectPath: scope.projectPath };
}

export async function readSettings(provider: Provider, scope: Scope): Promise<SettingsView> {
  return sendCommand<SettingsView>({ type: 'provider-settings.read', provider, ...wire(scope) });
}

export async function writeSettings(
  provider: Provider,
  scope: Scope,
  layer: Layer,
  patch: Record<string, unknown>,
): Promise<SettingsView> {
  return sendCommand<SettingsView>({
    type: 'provider-settings.write',
    provider,
    ...wire(scope),
    layer,
    patch,
  });
}

export async function readDefaults(provider: Provider, scope: Scope): Promise<ProviderDefaultsReply> {
  return askProvider<ProviderDefaultsReply>({ type: 'provider-defaults.read', provider, profileId: scope.profileId });
}

export async function writeDefault(
  provider: Provider,
  scope: Scope,
  kind: DefaultKind,
  value: string | null,
): Promise<ProviderDefaultsReply> {
  return sendCommand<ProviderDefaultsReply>({ type: 'provider-defaults.write', provider, profileId: scope.profileId, kind, value });
}

export function getPath(value: unknown, key: string): unknown {
  let at: unknown = value;
  for (const part of key.split('.')) {
    if (!at || typeof at !== 'object') return undefined;
    at = (at as Record<string, unknown>)[part];
  }
  return at;
}

/**
 * The value a key resolves to across the files, and the file it came from.
 * `layers` is the provider's own order, the one that wins first.
 */
export function effective(
  view: SettingsView,
  layers: ProviderSchema['layers'],
  key: string,
): { value: unknown; layer: ProviderSchema['layers'][number] | null } {
  for (const layer of layers) {
    const file = view.files.find((f) => f.layer === layer.id);
    if (!file) continue;
    const value = getPath(file.value, key);
    if (value !== undefined) return { value, layer };
  }
  return { value: undefined, layer: null };
}
