/**
 * Everything that can need the user, in one list (server,
 * `workbench::waiting`): a task in review, a merge permission request, a task
 * proposal, a plan change, a tool permission, a question, a plan, root access.
 *
 * An item says only how important it is. One rule on the server turns that
 * into where it `shows`, and every screen reads that: the pins above the
 * composer, the chat list, the project list, the Tasks tab and the tray.
 * Nothing here or there may choose by kind, so a new kind is shown everywhere
 * the day it is added.
 *
 * It is a synced copy (synced.ts): any change that can start or end an item
 * reads the list again, however late the window hears of it.
 */
'use client';

import { useSyncExternalStore } from 'react';

import { request } from '@/lib/api';
import type { TranscriptItem } from '@/workbench/fold';
import { changes, syncedStore, type Change } from '@/workbench/synced';

export type WaitingKind = 'review' | 'amend' | 'merge' | 'proposal' | 'permission' | 'question' | 'plan' | 'root-access';

/**
 * `blocking`: an agent is stopped until the user answers. `important`:
 * finished work to decide on. `ongoing`: something live to keep in view, with
 * nothing to answer. `low`: none of these.
 */
export type Importance = 'blocking' | 'important' | 'ongoing' | 'low';

/** What a chat's agent asked, as the transcript holds it. */
export type Ask = Extract<TranscriptItem, { kind: 'ask' | 'question' | 'plan' }>;

/** One thing waiting on the user, as the server hands it over. */
export interface Waiting {
  /** One occurrence of it: a task handed in again is a new key. */
  key: string;
  kind: WaitingKind;
  importance: Importance;
  /** Where its importance shows it, decided once on the server. */
  shows: { pinned: boolean; counted: boolean; announced: boolean };
  projectId: string;
  /** The chat the answer goes back to, when one does. */
  sessionId: string | null;
  task: number | null;
  proposal: number | null;
  grid: string | null;
  row: string | null;
  col: string | null;
  /** The permission, question or plan itself. */
  ask?: Ask | null;
  /** The root grant's id. */
  grant?: string | null;
  /** A chat's own merge request, with the target branch. A task's is on the task. */
  merge?: { id: string; branch: string } | null;
  title: string;
  /** "#11 is ready for review", "Proposal: …", "Allow Bash?", … */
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

/** The changes that can start or end an item (server, `waiting::TOPICS`). */
const TOPICS: ReadonlySet<string> = new Set(['tasks', 'grids', 'asks', 'rootAccess']);
export const changesWaiting = (change: Change): boolean => TOPICS.has(change.kind) || changes.tasksSwitch()(change);

const list = syncedStore<Waiting[]>({
  matches: changesWaiting,
  read: async () => {
    const found = await readWaiting();
    // Only what reads as an item: anything else renders nothing.
    return Array.isArray(found) ? found.filter((item) => typeof item?.key === 'string' && typeof item?.shows === 'object') : NONE;
  },
  initial: NONE,
});

/** Ask again now, for a screen that has just answered one. */
export function refreshWaiting(): void {
  list.refresh();
}

/** Everything that can need the user, in every project, oldest first. */
export function useWaiting(): Waiting[] {
  return useSyncExternalStore(list.subscribe, list.get, () => NONE);
}

// The pinned requests need to distinguish an empty list from the first read.
export function useWaitingState() {
  return useSyncExternalStore(list.subscribe, list.state, list.state);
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

/** The items that wait for an answer, which every badge and count is made of. */
export const counted = (items: Waiting[]): Waiting[] => items.filter((item) => item.shows.counted);

/** Whether an item is listed on the Tasks tab: a task or a task proposal. */
export const onTasksTab = (item: Waiting): boolean => item.task !== null || item.proposal !== null;

/** How many wait in each project, by id. */
export function countsByProject(all: Waiting[]): Map<string, number> {
  const counts = new Map<string, number>();
  for (const item of counted(all)) counts.set(item.projectId, (counts.get(item.projectId) ?? 0) + 1);
  return counts;
}

/**
 * The word a chat's row says: "Review" for one review and nothing else,
 * otherwise "Needs input". Null when nothing waits.
 */
export function badgeWord(inChat: Waiting[]): string | null {
  const waits = counted(inChat);
  if (waits.length === 0) return null;
  return waits.length === 1 && waits[0].kind === 'review' ? 'Review' : 'Needs input';
}
