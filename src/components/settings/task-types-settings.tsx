'use client';

/**
 * The task types a project's tasks may use (docs/tasks.md, "Task types"),
 * for the install (no project) or for one project: each type with its
 * description, default items and skills, and a switch that enables it or off
 * in this scope. The user adds a skill from the library or removes one. Agents add and edit types with `atelier task types`; the user sees
 * each change as a card in the chat and can undo it there.
 */
import { useState } from 'react';

import { X } from 'lucide-react';

import { SettingsGroup } from '@/components/settings/section';
import { Badge } from '@/components/ui/badge';
import { Button } from '@/components/ui/button';
import { Picker } from '@/components/ui/picker';
import { ReadFailed } from '@/components/ui/read-failed';
import { Spinner } from '@/components/ui/spinner';
import { Switch } from '@/components/ui/switch';
import { tasks as tasksApi } from '@/lib/api';
import { cn } from '@/lib/utils';
import { failure } from '@/workbench/grids/cell-detail';
import { changes, useSynced } from '@/workbench/synced';
import type { TaskTypeInfo, TaskTypesListing } from '@/workbench/tasks/types';

/** The type every task can fall back on, which cannot be disabled. */
const ALWAYS_ON = 'general';

export function TaskTypesSettings({ projectId }: { projectId?: string | null }) {
  const scope = projectId ? 'project' : 'install';
  const read = useSynced<TaskTypesListing | null>(
    `taskTypes:${projectId ?? ''}`,
    changes.taskTypes(projectId),
    () => tasksApi.typesListing(projectId),
    null,
  );
  const listing = read.data;
  // A copy that fails to read again keeps what it had and keeps trying.
  const unread = read.error && !listing ? failure(read.error) : null;
  const reread = read.refetch;
  const [refused, setRefused] = useState<string | null>(null);
  const [busy, setBusy] = useState<string | null>(null);

  const turn = async (name: string, on: boolean) => {
    setBusy(name);
    setRefused(null);
    try {
      await tasksApi.changeTypes(projectId, { action: on ? 'enable' : 'disable', scope, name });
      reread();
    } catch (e) {
      setRefused(`Couldn't turn ${name} ${on ? 'on' : 'off'}. ${failure(e)}`);
    } finally {
      setBusy(null);
    }
  };

  const setSkills = async (name: string, skills: string[]) => {
    setBusy(name);
    setRefused(null);
    try {
      await tasksApi.changeTypes(projectId, { action: 'edit', scope, name, skills });
      reread();
    } catch (e) {
      setRefused(`Couldn't change the skills of ${name}. ${failure(e)}`);
    } finally {
      setBusy(null);
    }
  };

  if (unread) return <ReadFailed what="The task types could not be loaded." why={unread} onRetry={reread} />;
  if (!listing) return <Spinner />;
  const offInstall = new Set(listing.offInstall ?? []);
  const rows: Array<{ type: TaskTypeInfo | null; name: string; on: boolean }> = [
    ...listing.types.map((type) => ({ type, name: type.name, on: true })),
    ...(listing.off ?? []).map((name) => ({ type: null, name, on: false })),
  ];
  return (
    <SettingsGroup
      title="Task types"
      description={projectId
        ? 'The types this project\'s tasks may use. A project gets the types set for all projects, and can add its own and turn any off.'
        : 'The types every project\'s tasks may use. A project can add its own and turn any off.'}
      data-testid="task-types-settings"
    >
      {refused && <div role="alert" className="px-3 py-2 text-sm text-destructive">{refused}</div>}
      {rows.map(({ type, name, on }) => {
        const locked = name === ALWAYS_ON || (scope === 'project' && offInstall.has(name));
        const items = type?.items ?? [];
        const skills = type?.skills ?? [];
        const addable = (listing.library ?? []).filter((skill) => !skills.includes(skill.id))
          .map((skill) => ({ value: skill.id, label: skill.id, hint: skill.description }));
        return (
          <div key={name} data-testid="task-type-row" data-name={name} data-on={on ? 'yes' : 'no'} className="flex gap-3 px-3 py-3">
            <div className="min-w-0 flex-1 space-y-1">
              <div className="flex flex-wrap items-center gap-2">
                <span className={cn('font-mono text-sm', on ? 'text-t-primary' : 'text-t-tertiary')}>{name}</span>
                {type?.custom && <Badge variant="secondary" size="sm"><span>Custom</span></Badge>}
                {scope === 'project' && offInstall.has(name) && <span className="text-xs text-t-tertiary">Off for all projects</span>}
              </div>
              {type?.description && <p className="text-xs text-t-tertiary">{type.description}</p>}
              {items.length > 0 && (
                <ul className="list-disc space-y-0.5 pl-4 text-xs text-t-secondary" aria-label={`${name} default items`}>
                  {items.map((item) => <li key={item.id}>{item.text}</li>)}
                </ul>
              )}
              {type && (
                <div className="flex flex-wrap items-center gap-1.5 pt-1">
                  <span className="text-xs text-t-tertiary">Skills</span>
                  {skills.length > 0 && (
                    <ul className="flex flex-wrap gap-1.5" aria-label={`${name} skills`}>
                      {skills.map((skill) => (
                        <li key={skill}>
                          <Badge variant="secondary" size="sm" className="gap-0.5 pr-0.5">
                            <span className="font-mono">{skill}</span>
                            <Button
                              variant="ghost"
                              mode="icon"
                              size="2xs"
                              data-reach="own"
                              aria-label={`Remove ${skill} from ${name}`}
                              disabled={busy !== null}
                              onClick={() => void setSkills(name, skills.filter((kept) => kept !== skill))}
                            >
                              <X />
                            </Button>
                          </Badge>
                        </li>
                      ))}
                    </ul>
                  )}
                  {addable.length > 0 && (
                    <Picker
                      appearance="inline"
                      className="w-auto text-t-secondary"
                      label={`Add a skill to ${name}`}
                      placeholder="Add a skill"
                      searchPlaceholder="Search skills"
                      value=""
                      choices={addable}
                      disabled={busy !== null}
                      onChange={(skill) => void setSkills(name, [...skills, skill])}
                    />
                  )}
                </div>
              )}
            </div>
            <div className="flex shrink-0 items-start gap-2 pt-0.5">
              {busy === name && <Spinner size="2xs" />}
              <Switch aria-label={name} checked={on} disabled={locked || busy !== null} onCheckedChange={(next) => void turn(name, next)} />
            </div>
          </div>
        );
      })}
    </SettingsGroup>
  );
}
