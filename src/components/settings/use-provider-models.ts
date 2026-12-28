/**
 * The models and efforts a provider account offers, read from its CLI by the
 * server (`provider.models`), the same way a chat's model picker gets them.
 * The app keeps no list of its own: a typed-in list went stale with every
 * release.
 */
'use client';

import { useEffect, useState } from 'react';

import type { Choice } from '@/components/settings/provider-schema';
import type { EffortChoice, ModelChoice, Provider } from '@/workbench/protocol';
import { useModelsRevision } from '@/workbench/use-models-revision';
import { sendCommand } from '@/workbench/use-session';

export interface ProviderModels {
  models: Choice[];
  efforts: Choice[];
}

const NONE: ProviderModels = { models: [], efforts: [] };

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
  const [offer, setOffer] = useState<ProviderModels>(NONE);
  const revision = useModelsRevision(provider);
  useEffect(() => {
    if (!provider) {
      setOffer(NONE);
      return;
    }
    let gone = false;
    void sendCommand<{ models?: ModelChoice[]; efforts?: EffortChoice[] }>({
      type: 'provider.models',
      provider,
      profileId: profileId ?? null,
      ...(projectPath ? { projectPath } : {}),
      ...(model ? { model } : {}),
    })
      .then((answer) => {
        if (!gone) setOffer({ models: asChoices(answer.models), efforts: asChoices(answer.efforts) });
      })
      .catch(() => {
        if (!gone) setOffer(NONE);
      });
    return () => {
      gone = true;
    };
  }, [provider, profileId, projectPath, model, revision]);
  return offer;
}
