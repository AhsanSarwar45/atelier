'use client';

/**
 * A number that goes up when a provider's models may have changed: its CLI was
 * updated, here or outside the app. Everything that reads a model list puts it
 * in the read's dependencies, so an open menu never keeps the older list.
 */

import { useEffect, useState } from 'react';

import { onChanges } from '@/workbench/live-wire';
import type { Provider } from '@/workbench/protocol';

export function useModelsRevision(provider: Provider | null | undefined): number {
  const [revision, setRevision] = useState(0);
  useEffect(() => {
    if (!provider) return;
    return onChanges((said) => {
      // `reset` is the server not knowing what this window missed.
      if (said.reset || said.changed?.some((change) => change.kind === 'models' && change.key === provider)) {
        setRevision((was) => was + 1);
      }
    });
  }, [provider]);
  return revision;
}
