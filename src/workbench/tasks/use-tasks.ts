'use client';

import { createContext, useContext, useEffect, useMemo } from 'react';

import { tasks as tasksApi } from '@/lib/api';
import { onRepository } from '@/workbench/live-wire';
import { changes, useSynced } from '@/workbench/synced';
import type { Task } from '@/workbench/tasks/types';

export interface TasksRead {
  tasks: Task[];
  /** False until the first answer, so a screen can tell "none" from "not yet". */
  loaded: boolean;
  error: Error | null;
  refetch: () => void;
}

const NO_TASKS: Task[] = [];

/**
 * A project's tasks, or one session's, kept equal to the server's by the
 * synced store (synced.ts). Given `repo`, a change to that repository reads
 * them again as well, so Merged follows a merge.
 */
export function useTasks(projectId: string | null, sessionId?: string | null, repo?: string | null): TasksRead {
  const read = useSynced<Task[]>(
    projectId ? `tasks:${projectId}:${sessionId ?? ''}` : null,
    changes.tasks(projectId ?? ''),
    () => tasksApi.list(projectId ?? '', sessionId ?? undefined),
    NO_TASKS,
  );
  const { data: tasks, loaded, error, refetch } = read;

  // Merged or not is read from git, and a merge changes no task, so the
  // change feed names nothing for it. The repository's own feed does. Each
  // read asks git about every finished task, so it is read again only while a
  // finished task is still unmerged: otherwise a commit has nothing to change.
  const waitingOnMerge = tasks.some((task) => task.status === 'done' && task.merged === false);
  useEffect(() => {
    if (!projectId || !repo || !waitingOnMerge) return;
    let timer: ReturnType<typeof setTimeout> | null = null;
    const stop = onRepository(repo, () => {
      if (timer) clearTimeout(timer);
      timer = setTimeout(refetch, 500);
    });
    return () => {
      if (timer) clearTimeout(timer);
      stop();
    };
  }, [projectId, repo, refetch, waitingOnMerge]);

  return useMemo(() => ({ tasks, loaded, error, refetch }), [tasks, loaded, error, refetch]);
}

/**
 * The project's tasks as the open chat screen knows them, so a card drawn in
 * the transcript shows the status a task has now rather than the one it had
 * when the card was printed. Absent outside a chat screen: the card then
 * draws its own snapshot.
 */
export const LiveTasksContext = createContext<ReadonlyMap<number, Task> | null>(null);

/** The task as it stands now, where the screen knows; otherwise the snapshot. */
export function useLiveTask(snapshot: Task): Task {
  const live = useContext(LiveTasksContext);
  const now = live?.get(snapshot.number);
  return now && now.projectId === snapshot.projectId ? now : snapshot;
}

/** Tasks by number, for `LiveTasksContext`. */
export function byNumber(tasks: Task[]): ReadonlyMap<number, Task> {
  return new Map(tasks.map((task) => [task.number, task]));
}
