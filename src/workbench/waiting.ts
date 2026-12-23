/**
 * What waits on the user besides a chat's own permission question: a task in
 * review, a task proposal and a plan change (server, `workbench::waiting`).
 * Nothing in a grid waits on the user.
 *
 * One list for the whole app, so the composer bar, the rail, the project list
 * and the Tasks tab cannot disagree about what is waiting. It is a synced copy
 * (synced.ts): any change to a task, proposal or grid, or to whether tasks are
 * on, can start or end a wait, so any of them reads the list again, however
 * late the window hears of it.
 */
'use client';

import { useSyncExternalStore } from 'react';

import { request } from '@/lib/api';
import { changes, syncedStore, type Change } from '@/workbench/synced';

export type WaitingKind = 'review' | 'proposal' | 'amend';

/** One thing waiting on the user, as the server hands it over. */
export interface Waiting {
  /** One occurrence of it: a task handed in again is a new key. */
  key: string;
  kind: WaitingKind;
  projectId: string;
  /** The chat the answer goes back to, when one does. */
  sessionId: string | null;
  task: number | null;
  proposal: number | null;
  grid: string | null;
  row: string | null;
  col: string | null;
  title: string;
  /** "#11 is ready for review", "Proposal: …", "Plan change for #4", … */
  says: string;
  /** The shorter words the tray uses beside the chat's name. */
  short: string;
  /** When it started waiting, in milliseconds. */
  since: number;
}

export async function readWaiting(projectId?: string): Promise<Waiting[]> {
  const query = projectId ? `?project=${encodeURIComponent(projectId)}` : '';
  const answer = await request(`/api/workbench/waiting${query}`);
  if (!answer.ok) throw new Error(`what is waiting could not be loaded: ${answer.status}`);
  return (await answer.json()) as Waiting[];
}

const NONE: Waiting[] = [];

/** Whether a change can have started or ended a wait. */
export const changesWaiting = (change: Change): boolean =>
  change.kind === 'tasks' || change.kind === 'grids' || changes.tasksSwitch()(change);

const list = syncedStore<Waiting[]>({
  matches: changesWaiting,
  read: async () => {
    const found = await readWaiting();
    // Only what reads as an item: anything else renders nothing.
    return Array.isArray(found) ? found.filter((item) => typeof item?.key === 'string' && typeof item?.kind === 'string') : NONE;
  },
  initial: NONE,
});

/** Ask again now, for a screen that has just answered one. */
export function refreshWaiting(): void {
  list.refresh();
}

/** Everything waiting on the user, in every project, oldest first. */
export function useWaiting(): Waiting[] {
  return useSyncExternalStore(list.subscribe, list.get, () => NONE);
}

/** For tests: start over with nothing read. */
export function resetWaitingForTests(next: Waiting[] = NONE): void {
  list.replace(next);
}

export function waitingInChat(all: Waiting[], sessionId: string | null | undefined): Waiting[] {
  return sessionId ? all.filter((item) => item.sessionId === sessionId) : NONE;
}

export function waitingInProject(all: Waiting[], projectId: string | null | undefined): Waiting[] {
  return projectId ? all.filter((item) => item.projectId === projectId) : NONE;
}

/** How many wait in each project, by id. */
export function countsByProject(all: Waiting[]): Map<string, number> {
  const counts = new Map<string, number>();
  for (const item of all) counts.set(item.projectId, (counts.get(item.projectId) ?? 0) + 1);
  return counts;
}

/**
 * The word a chat's row says: "Review" for one review and nothing else,
 * otherwise "Needs input". Null when nothing waits.
 */
export function badgeWord(inChat: Waiting[]): string | null {
  if (inChat.length === 0) return null;
  return inChat.length === 1 && inChat[0].kind === 'review' ? 'Review' : 'Needs input';
}
