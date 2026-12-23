'use client';

/**
 * Whether the user's Use tasks switch is on for a project (or the app):
 * where it is off, the project shows no Tasks tab, no task waiting bar and
 * no task lines in the `@` menu (docs/tasks.md, "Turning tasks off").
 *
 * On until the server says otherwise, so the usual case never flickers.
 */
import { tasks as tasksApi } from '@/lib/api';
import { changes, useSynced } from '@/workbench/synced';

export function useTasksOn(projectId?: string | null): boolean {
  const { data } = useSynced(
    `tasksSwitch:${projectId ?? ''}`,
    changes.tasksSwitch(projectId),
    () => tasksApi.switchState(projectId).then((read) => read.enabled),
    true,
  );
  return data;
}
