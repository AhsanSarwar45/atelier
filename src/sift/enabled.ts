/**
 * Whether Sift is enabled. Every page of Atelier loads this file,
 * menu.tsx and window.tsx, and nothing else of Sift while it is disabled.
 */
'use client';

import { request } from '@/lib/api';
import { useSynced } from '@/workbench/synced';

export interface Brief {
  enabled: boolean;
  /** Why an enabled Sift does not run. */
  error: string | null;
}

async function read(): Promise<Brief> {
  const answer = await request('/api/settings/sift/enabled');
  if (!answer.ok) throw new Error(`Request failed with status ${answer.status}.`);
  return answer.json();
}

/** Whether Sift is enabled; `false` until the server says otherwise. */
export const useSift = () => useSynced<Brief>('sift:switch', (change) => change.kind === 'sift' && change.key === 'switch', read, { enabled: false, error: null }, { keep: true });
