'use client';

/** The list of providers on a screen: read once, kept, and drawn again when it changes. */

import { createContext, useCallback, useContext, useSyncExternalStore } from 'react';

import { modelName, modelWords } from '@/workbench/model-names';
import { modelRow } from '@/workbench/model-rows';
import type { ModelChoice, Provider } from '@/workbench/protocol';
import {
  emptyProviderList,
  onProviderList,
  providerInfo,
  providerList,
  providerListAge,
  providerListIsShown,
  providerName,
  setProviderList,
  type ModelMaker,
  type ProviderInfo,
  type ProviderList,
  type ProviderProgram,
} from '@/workbench/provider-list';
import { sendCommand } from '@/workbench/use-session';

export * from '@/workbench/provider-list';

/** How long an answer is good for. Every icon asks for the list, so a screen of chats asks once. */
const FRESH_MS = 10_000;

let request: Promise<void> | null = null;
let retry: ReturnType<typeof setTimeout> | undefined;
let retryDelay = 100;

function loadProviders(): void {
  if (request || providerListAge() < FRESH_MS) return;
  request = sendCommand<{ providers: ProviderInfo[]; makers?: ModelMaker[]; programs?: ProviderProgram[] }>({ type: 'providers.list' })
    .then((answer) => {
      if (!Array.isArray(answer.providers)) throw new Error('providers.list returned no providers');
      setProviderList({
        providers: answer.providers,
        makers: answer.makers ?? [],
        programs: answer.programs ?? [],
        read: 'ready',
      });
      retryDelay = 100;
    })
    .catch(() => {
      if (!providerListIsShown()) return;
      if (providerList().read === 'loading') setProviderList({ read: 'failed' });
      retry = setTimeout(loadProviders, retryDelay);
      retryDelay = Math.min(retryDelay * 2, 2_000);
    })
    .finally(() => {
      request = null;
    });
}

function subscribe(listener: () => void): () => void {
  const stop = onProviderList(listener);
  loadProviders();
  return () => {
    stop();
    if (!providerListIsShown() && retry) {
      clearTimeout(retry);
      retry = undefined;
    }
  };
}

export function useProviderList(): ProviderList {
  return useSyncExternalStore(subscribe, providerList, emptyProviderList);
}

export function useProviders(): ProviderInfo[] {
  return useProviderList().providers;
}

export function useProvider(provider: Provider | null | undefined): ProviderInfo | undefined {
  return providerInfo(useProviders(), provider);
}

export function useProviderName(provider: Provider | null | undefined): string {
  return providerName(useProviders(), provider);
}

/** The models the chat on this screen can use. Its subagents and workflows say theirs by id alone. */
export const ChatModels = createContext<ModelChoice[]>([]);

/** What to call a model on this screen, from its id and the name it was announced with. */
export function useModelName(): (wire: string | null | undefined, announced?: string | null) => string | null {
  const { makers } = useProviderList();
  const models = useContext(ChatModels);
  return useCallback(
    (wire, announced) => modelName(makers, wire ?? null, announced ?? modelRow(models, wire)?.displayName),
    [makers, models],
  );
}

/** The same, for a chat whose model picker's list is at hand. */
export function useModelWords(): (model: string | null, models: ModelChoice[]) => string | null {
  const { makers } = useProviderList();
  return useCallback((model, models) => modelWords(makers, model, models), [makers]);
}
