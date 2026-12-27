/** What the pages of Sift share and keep up to date. */
'use client';

import { api, type Settings, type SiftStatus, type Topic } from '@/sift/api';
import { useSynced, type Change } from '@/workbench/synced';

type Key = 'status' | 'videos' | 'topics' | 'settings';
export const about = (...keys: Key[]) => (change: Change): boolean => change.kind === 'sift' && (keys as string[]).includes(change.key);

export const useStatus = () => useSynced<SiftStatus | null>('sift:status', about('status'), api.status, null, { keep: true });
export const useSettings = () => useSynced<Settings | null>('sift:settings', about('settings'), api.settings, null, { keep: true });
export const useTopics = () => useSynced<Topic[] | null>('sift:topics', about('topics', 'videos'), api.topics, null, { keep: true });
