/**
 * What a provider's settings files can say, as its adapter describes them.
 *
 * The screens are drawn from these tables rather than each control being
 * hand-placed: a setting's name, what it means in plain words, the control that
 * edits it and the values it takes, with the files it can stand in. The tables
 * live in the adapter's folder on the server (`settings.json`) and are read
 * when a settings screen opens.
 *
 * A setting is addressed by its dotted path in the file, which is also how the
 * server's `provider-settings.write` patch names it.
 */
import { useCallback, useEffect, useState } from 'react';

import * as api from '@/lib/api';
import type { Provider, SettingsLayer } from '@/workbench/protocol';
import { providersThatCan, type ProviderInfo } from '@/workbench/providers';

/** Whose settings a screen shows: one account's, or one project's. */
export type ScopeKind = 'account' | 'project';

export interface Choice {
  value: string;
  label: string;
  hint?: string;
  /**
   * Where this one value is honoured, when the setting itself is honoured in
   * both. A provider may ignore a value from a project's file without a word,
   * and a choice that does nothing is not offered (bw-6ecp.10).
   */
  scopes?: ScopeKind[];
}

export type Control =
  | {
      kind: 'choice';
      choices: Choice[];
      /**
       * The setting also takes a table, which this control cannot draw. When
       * the file holds one it is shown as it is, and replacing it takes a click.
       */
      table?: string;
      /** Also accept a value not in the list. */
      free?: boolean;
      /**
       * Choices read at run time and added to the list: the models or efforts
       * the account's CLI offers. They change with every release, so no schema
       * lists them.
       */
      plus?: 'models' | 'efforts';
    }
  | { kind: 'toggle' }
  | { kind: 'text'; placeholder?: string; mono?: boolean }
  | { kind: 'number'; min?: number; max?: number; step?: number }
  /** A list of strings, one per line. */
  | { kind: 'list'; placeholder?: string }
  /** A table of name → value strings. */
  | { kind: 'map' };

/** What new chats on an account start with. */
export type DefaultKind = 'model' | 'effort' | 'permission';

export interface SettingDef {
  key: string;
  label: string;
  description: string;
  control: Control;
  /** Where the setting is honoured. Both when omitted. */
  scopes?: ScopeKind[];
  /**
   * The account's default this setting is. Named when the provider's file does
   * not hold it as a value of its own, such as a model and its effort in one
   * key. It is then read and saved with the `provider-defaults` commands.
   */
  default?: DefaultKind;
}

export interface SettingGroupDef {
  id: string;
  title: string;
  description?: string;
  settings: SettingDef[];
}

/** One tab of a provider's section. */
export interface ProviderPageDef {
  id: string;
  label: string;
  /** A sentence above the settings, and the section of this app it leads to. */
  note?: { text: string; link?: { label: string; section: string; tab?: string } };
  groups: SettingGroupDef[];
}

export interface ProviderSchema {
  pages: ProviderPageDef[];
  /** Every file a value may come from, the one that wins first. */
  layers: { id: SettingsLayer; name: string }[];
  /** The files a screen may write to, the one it opens on first. */
  writes: Record<ScopeKind, { layer: SettingsLayer; label: string }[]>;
}

/** Read once a page load: a schema changes only when the app is updated. */
const read = new Map<Provider, ProviderSchema>();

/** The schemas read so far of the providers that have settings; the rest arrive one by one. A failed read leaves its provider out. */
export function useProviderSchemas(providers: readonly ProviderInfo[]): ReadonlyMap<Provider, ProviderSchema> {
  const [, drawAgain] = useState(0);
  const wanted = providersThatCan([...providers], 'settings').map((p) => p.provider).join(' ');
  useEffect(() => {
    let live = true;
    for (const provider of wanted.split(' ').filter((id) => id && !read.has(id))) {
      api.providers
        .settingsSchema(provider)
        .then((is) => {
          read.set(provider, is);
          if (live) drawAgain((n) => n + 1);
        })
        // The provider's own page says why, with a way to retry.
        .catch(() => undefined);
    }
    return () => {
      live = false;
    };
  }, [wanted]);
  return read;
}

export interface SchemaRead {
  schema: ProviderSchema | null;
  /** Why it could not be read. */
  unread: string | null;
  retry: () => void;
}

/** The settings of a provider, or nothing for one that has none to show. */
export function useProviderSchema(provider: Provider | null | undefined): SchemaRead {
  const [schema, setSchema] = useState<{ of: Provider; is: ProviderSchema } | null>(null);
  const [unread, setUnread] = useState<string | null>(null);
  const [attempt, setAttempt] = useState(0);
  useEffect(() => {
    setUnread(null);
    if (!provider || read.has(provider)) return;
    let live = true;
    api.providers
      .settingsSchema(provider)
      .then((is) => {
        read.set(provider, is);
        if (live) setSchema({ of: provider, is });
      })
      .catch((e: unknown) => live && setUnread(e instanceof Error ? e.message : String(e)));
    return () => {
      live = false;
    };
  }, [provider, attempt]);
  const retry = useCallback(() => setAttempt((n) => n + 1), []);
  const known = provider ? (read.get(provider) ?? (schema?.of === provider ? schema.is : null)) : null;
  return { schema: known, unread, retry };
}
