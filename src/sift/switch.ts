/**
 * Whether Sift is enabled, and everything that can be asked while it is not.
 * This file never names an address of the enabled Sift, so that a page of
 * Atelier can load it without loading Sift.
 */
'use client';

import { ask } from '@/sift/ask';
import { useSynced } from '@/workbench/synced';

const HERE = '/api/settings/sift';

/** An agent that can do a part of the work, and what Sift chooses for it. */
export interface Offer {
  provider: string;
  /** The models it is known to have, also when its own list cannot be read. */
  models: string[];
  /** Names in the IDs of models that have no effort levels. */
  withoutEffort: string[];
  model: string | null;
  effort: string | null;
  profile?: string | null;
}

export interface SwitchState {
  enabled: boolean;
  /** Why an enabled Sift does not run. */
  error: string | null;
  /** Why this computer cannot run it. */
  unsupported: string | null;
  download: { bytes: number; disk: number };
  data: { bytes: number; chats: number };
  oldApp: boolean;
  ai: { offered: Offer[]; suggested: Offer | null };
}

/** Whether Sift is enabled; `false` until the server says otherwise. */
export function useSift() {
  return useSynced(
    'sift:switch',
    (change) => change.kind === 'sift' && change.key === 'switch',
    () => ask<{ enabled: boolean; error: string | null }>('GET', `${HERE}/enabled`),
    { enabled: false, error: null },
    { keep: true },
  );
}

/** What the settings show about an enabled or disabled Sift. */
export function useSwitchState() {
  return useSynced<SwitchState | null>(
    'sift:state',
    (change) => change.kind === 'sift' && change.key === 'switch',
    () => ask<SwitchState>('GET', HERE),
    null,
  );
}

export const setEnabled = (enabled: boolean, scoring?: object): Promise<SwitchState> => ask('PUT', HERE, { enabled, scoring });
export const deleteData = (): Promise<SwitchState> => ask('DELETE', HERE);
export const downloadAgain = (): Promise<void> => ask('POST', `${HERE}/retry`);
