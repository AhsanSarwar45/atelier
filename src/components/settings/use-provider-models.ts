/**
 * The models and efforts a provider account offers, read from its CLI by the
 * server (`provider.models`), the same way a chat's model picker gets them.
 * The app keeps no list of its own: a typed-in list went stale with every
 * release.
 */
'use client';

import { useCallback, useEffect, useState } from 'react';

import type { Choice } from '@/components/settings/provider-schema';
import { askProvider } from '@/workbench/ask-provider';
import type { EffortChoice, ModelChoice, Provider } from '@/workbench/protocol';
import { useModelsRevision } from '@/workbench/use-models-revision';

export interface ProviderModels {
  models: Choice[];
  efforts: Choice[];
  /** Why the list could not be loaded. */
  error: string | null;
  /** Why there is no list yet, when the server knows: asking again is no use. */
  reason: string | null;
  /** Asks for the list again. */
  retry: () => void;
}

const NONE: Omit<ProviderModels, 'retry'> = { models: [], efforts: [], error: null, reason: null };

const asChoices = (rows: (ModelChoice | EffortChoice)[] | undefined): Choice[] =>
  (rows ?? []).filter((row) => !('unavailable' in row && row.unavailable)).map((row) => ({ value: row.value, label: row.displayName || row.value }));

/**
 * `profileId` is the account; `projectPath` the project whose own settings
 * may limit the models, or nothing for an account-wide setting. The efforts
 * are those of `model`, or of the model the account starts on. Pass no
 * provider to read nothing.
 */
export function useProviderModels(
  provider: Provider | null | undefined,
  profileId?: string | null,
  projectPath?: string,
  model?: string | null,
): ProviderModels {
  const [offer, setOffer] = useState(NONE);
  const [attempt, setAttempt] = useState(0);
  const revision = useModelsRevision(provider);
  useEffect(() => {
    if (!provider) {
      setOffer(NONE);
      return;
    }
    let gone = false;
    void askProvider<{ models?: ModelChoice[]; efforts?: EffortChoice[]; reason?: string }>({
      type: 'provider.models',
      provider,
      profileId: profileId ?? null,
      ...(projectPath ? { projectPath } : {}),
      ...(model ? { model } : {}),
    })
      .then((answer) => {
        const models = asChoices(answer.models);
        const reason = answer.reason ?? null;
        // The server answers with an empty list when the provider did not give one.
        if (!gone) setOffer({ models, efforts: asChoices(answer.efforts), reason, error: models.length > 0 || reason ? null : 'The provider returned no models.' });
      })
      .catch((error: unknown) => {
        if (!gone) setOffer({ ...NONE, error: error instanceof Error ? error.message : String(error) });
      });
    return () => {
      gone = true;
    };
  }, [provider, profileId, projectPath, model, revision, attempt]);
  const retry = useCallback(() => setAttempt((n) => n + 1), []);
  return { ...offer, retry };
}
